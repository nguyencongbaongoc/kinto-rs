//! Low-level keyboard hook (`WH_KEYBOARD_LL`) engine host.
//!
//! Runs a dedicated OS thread with a Win32 message queue, a 250ms timer for
//! `Engine::tick`, and a lock-free hot path using `ArcSwap::load` and atomics.
//! No `Mutex`, heap allocation, or string formatting occurs in the hook
//! callback unless `runtime.trace_keys` is enabled.

use std::cell::RefCell;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use kinto_core::mapper::Engine;
use kinto_core::types::{
    is_extended_vk, vk, ActionList, KeyEvent, SynthEvent, VkCode, KINTO_EXTRA_INFO,
};
use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW,
    SetTimer, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT,
    WM_SYSKEYDOWN, WM_TIMER,
};

use crate::logging;
use crate::runtime::AppRuntime;
use super::{post_to_tray, WM_KINTO_COMMAND, WM_KINTO_CONTEXT_SYNC, WM_KINTO_UNSTICK};

/// Periodic tick interval for stuck-modifier / switcher idle timeouts.
const TICK_INTERVAL_MS: u32 = 250;

/// Minimum interval between `SendInput` failure warning logs (10 seconds).
const SEND_WARN_INTERVAL_MS: u64 = 10_000;

/// Timestamp (from `GetTickCount64`) of the last rate-limited `SendInput` warning.
static LAST_SEND_WARN_MS: AtomicU64 = AtomicU64::new(0);

/// All 8 left/right modifier VKs released by [`release_all_virtual_modifiers`].
const ALL_MODIFIER_VKS: [VkCode; 8] = [
    vk::LCTRL,
    vk::RCTRL,
    vk::LALT,
    vk::RALT,
    vk::LSHIFT,
    vk::RSHIFT,
    vk::LWIN,
    vk::RWIN,
];

struct HookState {
    runtime: Arc<AppRuntime>,
    engine: Engine,
    last_enabled: bool,
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

/// Handle owning the dedicated `WH_KEYBOARD_LL` OS thread.
pub struct HookHandle {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl HookHandle {
    /// Spawns the dedicated keyboard hook thread, installs `WH_KEYBOARD_LL`,
    /// starts the 250ms tick timer, and returns once the hook is live.
    pub fn start(runtime: Arc<AppRuntime>) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let thread_rt = Arc::clone(&runtime);

        let handle = thread::Builder::new()
            .name("kinto-kbd-hook".to_string())
            .spawn(move || hook_thread_main(thread_rt, ready_tx))
            .map_err(|e| format!("failed to spawn keyboard hook thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err("keyboard hook thread exited unexpectedly during startup".to_string())
            }
        }
    }

    /// Requests that the hook thread release any latched/stuck modifiers.
    pub fn request_unstick(&self) {
        if self.thread_id != 0 {
            // SAFETY: posting a custom WM_APP message to the live hook thread.
            unsafe {
                PostThreadMessageW(self.thread_id, WM_KINTO_UNSTICK, 0, 0);
            }
        }
    }

    /// Requests that the hook thread reconcile engine state with the active context.
    pub fn request_context_sync(&self) {
        if self.thread_id != 0 {
            // SAFETY: posting a custom WM_APP message to the live hook thread.
            unsafe {
                PostThreadMessageW(self.thread_id, WM_KINTO_CONTEXT_SYNC, 0, 0);
            }
        }
    }

    /// Posts `WM_QUIT` to the hook thread and waits for clean unhooking and exit.
    pub fn stop(&mut self) {
        if let Some(handle) = self.thread.take() {
            if self.thread_id != 0 {
                // SAFETY: sending WM_QUIT to exit the hook thread's message loop.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
                }
            }
            let _ = handle.join();
            self.thread_id = 0;
        }
    }
}

impl Drop for HookHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Immediately sends `KEYEVENTF_KEYUP` for all 8 modifier keys in one atomic
/// `SendInput` batch tagged with [`KINTO_EXTRA_INFO`].
///
/// Safe to call from panic hooks: performs no heap allocation, no locking, and
/// no logging.
pub fn release_all_virtual_modifiers() {
    let mut inputs: [INPUT; 8] = [make_key_input(0, false, false); 8];
    for (slot, &code) in inputs.iter_mut().zip(ALL_MODIFIER_VKS.iter()) {
        *slot = make_key_input(code, false, is_extended_vk(code));
    }

    // SAFETY: `inputs` is a valid contiguous array of 8 initialized `INPUT` structs.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            mem::size_of::<INPUT>() as i32,
        );
    }
}

fn hook_thread_main(runtime: Arc<AppRuntime>, ready_tx: mpsc::SyncSender<Result<u32, String>>) {
    let tid = unsafe { GetCurrentThreadId() };

    // Ensure the OS message queue exists before publishing `tid` so callers
    // using `PostThreadMessageW` never hit ERROR_INVALID_THREAD_ID.
    let mut msg: MSG = unsafe { mem::zeroed() };
    unsafe {
        PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
    }

    let hhk = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), ptr::null_mut(), 0) };
    if hhk.is_null() {
        let err = unsafe { GetLastError() };
        let _ = ready_tx.send(Err(format!(
            "SetWindowsHookExW(WH_KEYBOARD_LL) failed (error {err})"
        )));
        return;
    }

    let timer_id = unsafe { SetTimer(ptr::null_mut(), 0, TICK_INTERVAL_MS, None) };
    if timer_id == 0 {
        let err = unsafe { GetLastError() };
        logging::warn(&format!(
            "SetTimer({TICK_INTERVAL_MS}ms) failed on keyboard hook thread (error {err})"
        ));
    }

    let initial_enabled = runtime.effective_enabled();
    runtime.hook_thread_id.store(tid, Ordering::Release);

    HOOK_STATE.with(|cell| {
        *cell.borrow_mut() = Some(HookState {
            runtime: Arc::clone(&runtime),
            engine: Engine::new(),
            last_enabled: initial_enabled,
        });
    });

    logging::info("keyboard hook installed (WH_KEYBOARD_LL)");
    let _ = ready_tx.send(Ok(tid));

    // Standard Win32 message loop for WH_KEYBOARD_LL + timer + control messages.
    loop {
        let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == -1 {
                let err = unsafe { GetLastError() };
                logging::error(&format!("GetMessageW error on keyboard hook thread: {err}"));
            }
            break;
        }

        match msg.message {
            WM_TIMER => {
                handle_timer_tick();
            }
            WM_KINTO_UNSTICK => {
                handle_unstick();
            }
            WM_KINTO_CONTEXT_SYNC => {
                handle_context_sync();
            }
            _ => unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }

    // Release any active virtual modifiers before removing the hook.
    HOOK_STATE.with(|cell| {
        if let Some(mut state) = cell.borrow_mut().take() {
            let cfg = state.runtime.config.load();
            let actions = state.engine.reset_modifiers(cfg.menu_mask_vk);
            dispatch_actions(&actions, &state.runtime);
            update_modifier_atomics(&state.engine, &state.runtime);
        }
    });

    if timer_id != 0 {
        unsafe {
            KillTimer(ptr::null_mut(), timer_id);
        }
    }

    unsafe {
        UnhookWindowsHookEx(hhk);
    }

    // Only clear hook_thread_id if it still refers to this thread.
    let _ = runtime
        .hook_thread_id
        .compare_exchange(tid, 0, Ordering::Release, Ordering::Relaxed);

    logging::info("keyboard hook removed");
}

fn handle_timer_tick() {
    let now_ms = unsafe { GetTickCount64() };
    HOOK_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };
        let cfg = state.runtime.config.load();
        let actions = state.engine.tick(now_ms, &cfg);
        if !actions.is_empty() {
            dispatch_actions(&actions, &state.runtime);
            update_modifier_atomics(&state.engine, &state.runtime);
        }
    });
}

fn handle_unstick() {
    HOOK_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };
        let cfg = state.runtime.config.load();
        let actions = state.engine.reset_modifiers(cfg.menu_mask_vk);
        dispatch_actions(&actions, &state.runtime);
        update_modifier_atomics(&state.engine, &state.runtime);
    });
    // Also force OS-level modifier key-ups in case a key-up was dropped during lock/sleep.
    release_all_virtual_modifiers();
}

fn handle_context_sync() {
    HOOK_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };
        let cfg = state.runtime.config.load();
        let ctx = state.runtime.load_context();
        let profile = state.runtime.effective_profile();
        let actions = state.engine.on_context_change(ctx, profile, &cfg);
        if !actions.is_empty() {
            dispatch_actions(&actions, &state.runtime);
        }
        state
            .runtime
            .physical_cmd_down
            .store(state.engine.is_physical_cmd_down(profile), Ordering::Release);
        state
            .runtime
            .virtual_ctrl_down
            .store(state.engine.is_virtual_ctrl_down(), Ordering::Release);
    });
}

unsafe extern "system" fn ll_keyboard_proc(n_code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if n_code < 0 || lparam == 0 {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    let kb = &*(lparam as *const KBDLLHOOKSTRUCT);

    // Recursion guard: skip events synthesized by kinto-rs itself.
    if kb.dwExtraInfo == KINTO_EXTRA_INFO {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    if kb.vkCode > u8::MAX as u32 {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    let pass_through = HOOK_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return true;
        };
        let Some(state) = guard.as_mut() else {
            return true;
        };

        let enabled = state.runtime.effective_enabled();
        let cfg = state.runtime.config.load();

        if !enabled {
            if state.last_enabled {
                state.last_enabled = false;
                let reset_actions = state.engine.reset_modifiers(cfg.menu_mask_vk);
                dispatch_actions(&reset_actions, &state.runtime);
                update_modifier_atomics(&state.engine, &state.runtime);
            }
            return true;
        }
        state.last_enabled = true;

        let msg = wparam as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_extended = (kb.flags & LLKHF_EXTENDED) != 0;
        let is_injected = (kb.flags & LLKHF_INJECTED) != 0;

        let event = KeyEvent {
            vk: kb.vkCode as VkCode,
            scan_code: kb.scanCode as u16,
            is_down,
            is_extended,
            is_injected,
            extra_info: kb.dwExtraInfo,
            timestamp_ms: GetTickCount64(),
        };

        let ctx = state.runtime.load_context();
        let profile = state.runtime.effective_profile();
        let actions = state.engine.process_key(event, ctx, profile, &cfg);

        state
            .runtime
            .physical_cmd_down
            .store(state.engine.is_physical_cmd_down(profile), Ordering::Release);
        state
            .runtime
            .virtual_ctrl_down
            .store(state.engine.is_virtual_ctrl_down(), Ordering::Release);

        // Zero formatting/allocation unless trace_keys is explicitly enabled.
        if state.runtime.trace_keys.load(Ordering::Relaxed) {
            log_trace(&event, kb.flags, &actions);
        }

        if actions.is_empty()
            || (actions.len() == 1 && matches!(actions[0], SynthEvent::PassThrough))
            || actions.iter().all(|a| matches!(a, SynthEvent::PassThrough))
        {
            return true;
        }

        dispatch_actions(&actions, &state.runtime);
        false
    });

    if pass_through {
        CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam)
    } else {
        1
    }
}

#[inline]
fn update_modifier_atomics(engine: &Engine, runtime: &AppRuntime) {
    let profile = runtime.effective_profile();
    runtime
        .physical_cmd_down
        .store(engine.is_physical_cmd_down(profile), Ordering::Release);
    runtime
        .virtual_ctrl_down
        .store(engine.is_virtual_ctrl_down(), Ordering::Release);
}

/// Emits synthesized keystrokes in atomic stack batches of up to 16 `INPUT`
/// structs and posts any `SynthEvent::Command` messages asynchronously to the
/// tray window.
fn dispatch_actions(actions: &ActionList, runtime: &AppRuntime) {
    let mut buf: [INPUT; 16] = [make_key_input(0, false, false); 16];
    let mut count = 0usize;

    for action in actions.iter() {
        match *action {
            SynthEvent::Key {
                vk,
                is_down,
                is_extended,
            } => {
                buf[count] = make_key_input(vk, is_down, is_extended);
                count += 1;
                if count == buf.len() {
                    send_input_batch(&buf[..count]);
                    count = 0;
                }
            }
            SynthEvent::Command(cmd) => {
                post_to_tray(runtime, WM_KINTO_COMMAND, cmd as usize, 0);
            }
            SynthEvent::PassThrough | SynthEvent::Suppress => {}
        }
    }

    if count > 0 {
        send_input_batch(&buf[..count]);
    }
}

#[inline]
fn make_key_input(vk: VkCode, is_down: bool, is_extended: bool) -> INPUT {
    let scan = if vk == 0 {
        0
    } else {
        // SAFETY: pure lookup of scan code for virtual-key code.
        unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16 }
    };
    let mut flags = 0u32;
    if !is_down {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk as u16,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: KINTO_EXTRA_INFO,
            },
        },
    }
}

#[inline]
fn send_input_batch(inputs: &[INPUT]) {
    // SAFETY: `inputs` contains initialized `INPUT` structs.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            mem::size_of::<INPUT>() as i32,
        )
    };
    if (sent as usize) < inputs.len() {
        log_send_input_failure(sent, inputs.len());
    }
}

#[cold]
#[inline(never)]
fn log_send_input_failure(sent: u32, requested: usize) {
    let now = unsafe { GetTickCount64() };
    let prev = LAST_SEND_WARN_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < SEND_WARN_INTERVAL_MS {
        return;
    }
    if LAST_SEND_WARN_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        let err = unsafe { GetLastError() };
        logging::warn(&format!(
            "SendInput sent {sent}/{requested} events (last_error={err}; foreground window may be elevated / UIPI blocked)"
        ));
    }
}

#[cold]
#[inline(never)]
fn log_trace(event: &KeyEvent, flags: u32, actions: &ActionList) {
    logging::info(&format!(
        "trace vk=0x{:02X} scan=0x{:02X} down={} ext={} inj={} flags=0x{:02X} -> {:?}",
        event.vk, event.scan_code, event.is_down, event.is_extended, event.is_injected, flags, actions
    ));
}
