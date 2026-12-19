//! Optional, strictly lazy low-level mouse hook (`WH_MOUSE_LL`).
//!
//! Zero OS thread and zero hook exist when `mouse.enable_mouse_hook == false`.
//! Transitioning from `true -> false` posts `WM_QUIT` and joins the thread,
//! ensuring `UnhookWindowsHookEx` completes cleanly.

use std::cell::RefCell;
use std::mem;
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use kinto_core::types::{vk, MouseConfig, KINTO_EXTRA_INFO};
use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    WH_MOUSE_LL, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT,
};

use crate::logging;
use crate::runtime::AppRuntime;

struct MouseThread {
    thread_id: u32,
    handle: JoinHandle<()>,
}

thread_local! {
    static MOUSE_RUNTIME: RefCell<Option<Arc<AppRuntime>>> = const { RefCell::new(None) };
}

/// Controller managing the lifecycle of the lazy `WH_MOUSE_LL` thread.
pub struct MouseHookController {
    runtime: Arc<AppRuntime>,
    thread: Option<MouseThread>,
}

impl MouseHookController {
    /// Creates a new controller without spawning any thread or installing any hook.
    pub fn new(runtime: Arc<AppRuntime>) -> Self {
        Self {
            runtime,
            thread: None,
        }
    }

    /// Starts or stops the mouse hook thread to match `cfg.enable_mouse_hook`.
    pub fn sync_with_config(&mut self, cfg: &MouseConfig) {
        if cfg.enable_mouse_hook && self.thread.is_none() {
            match self.spawn_hook_thread() {
                Ok(mt) => {
                    self.thread = Some(mt);
                    logging::info("mouse hook enabled (WH_MOUSE_LL)");
                }
                Err(err) => {
                    logging::error(&format!("failed to enable mouse hook: {err}"));
                }
            }
        } else if !cfg.enable_mouse_hook && self.thread.is_some() {
            self.stop();
            logging::info("mouse hook disabled");
        }
    }

    /// Returns `true` if the mouse hook thread is currently active.
    pub fn is_running(&self) -> bool {
        self.thread.is_some()
    }

    /// Stops the mouse hook thread and joins it so `UnhookWindowsHookEx` completes.
    pub fn stop(&mut self) {
        if let Some(mt) = self.thread.take() {
            if mt.thread_id != 0 {
                // SAFETY: sending WM_QUIT exits the mouse thread message loop.
                unsafe {
                    PostThreadMessageW(mt.thread_id, WM_QUIT, 0, 0);
                }
            }
            let _ = mt.handle.join();
        }
    }

    fn spawn_hook_thread(&self) -> Result<MouseThread, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let rt = Arc::clone(&self.runtime);

        let handle = thread::Builder::new()
            .name("kinto-mouse-hook".to_string())
            .spawn(move || mouse_thread_main(rt, ready_tx))
            .map_err(|e| format!("failed to spawn mouse hook thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(MouseThread { thread_id, handle }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err("mouse hook thread exited unexpectedly during startup".to_string())
            }
        }
    }
}

impl Drop for MouseHookController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn mouse_thread_main(runtime: Arc<AppRuntime>, ready_tx: mpsc::SyncSender<Result<u32, String>>) {
    let tid = unsafe { GetCurrentThreadId() };

    // Ensure the OS message queue exists before publishing `tid`.
    let mut msg: MSG = unsafe { mem::zeroed() };
    unsafe {
        PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
    }

    let hhk = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), ptr::null_mut(), 0) };
    if hhk.is_null() {
        let err = unsafe { GetLastError() };
        let _ = ready_tx.send(Err(format!(
            "SetWindowsHookExW(WH_MOUSE_LL) failed (error {err})"
        )));
        return;
    }

    MOUSE_RUNTIME.with(|cell| {
        *cell.borrow_mut() = Some(runtime);
    });

    let _ = ready_tx.send(Ok(tid));

    loop {
        let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == -1 {
                let err = unsafe { GetLastError() };
                logging::error(&format!("GetMessageW error on mouse hook thread: {err}"));
            }
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        UnhookWindowsHookEx(hhk);
    }

    MOUSE_RUNTIME.with(|cell| {
        cell.borrow_mut().take();
    });
}

unsafe extern "system" fn ll_mouse_proc(n_code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if n_code < 0 || lparam == 0 {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    let msg = wparam as u32;
    if msg != WM_MOUSEWHEEL && msg != WM_MOUSEHWHEEL {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    let ms = &*(lparam as *const MSLLHOOKSTRUCT);

    // Recursion guard: skip wheel events synthesized by kinto-rs itself.
    if ms.dwExtraInfo == KINTO_EXTRA_INFO {
        return CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam);
    }

    let handled = MOUSE_RUNTIME.with(|cell| {
        let Ok(guard) = cell.try_borrow() else {
            return false;
        };
        let Some(runtime) = guard.as_ref() else {
            return false;
        };

        if !runtime.effective_enabled() || runtime.load_context().category.is_bypass() {
            return false;
        }

        let delta = ((ms.mouseData >> 16) as i16) as i32;
        if delta == 0 {
            return false;
        }

        let cfg = runtime.config.load();
        let invert = if msg == WM_MOUSEWHEEL {
            cfg.mouse.natural_scroll
        } else {
            cfg.mouse.natural_hscroll
        };
        let zoom = msg == WM_MOUSEWHEEL
            && cfg.mouse.cmd_scroll_zoom
            && runtime.physical_cmd_down.load(Ordering::Relaxed);

        if !invert && !zoom {
            return false;
        }

        let out_delta = if invert { delta.wrapping_neg() } else { delta };
        let mouse_flags = if msg == WM_MOUSEWHEEL {
            MOUSEEVENTF_WHEEL
        } else {
            MOUSEEVENTF_HWHEEL
        };

        let need_ctrl = zoom && !runtime.virtual_ctrl_down.load(Ordering::Relaxed);
        let zero_input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: KINTO_EXTRA_INFO,
                },
            },
        };
        let mut inputs: [INPUT; 3] = [zero_input; 3];
        let mut count = 0usize;

        if need_ctrl {
            inputs[count] = make_ctrl_input(true);
            count += 1;
        }

        inputs[count] = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: out_delta as u32,
                    dwFlags: mouse_flags,
                    time: 0,
                    dwExtraInfo: KINTO_EXTRA_INFO,
                },
            },
        };
        count += 1;

        if need_ctrl {
            inputs[count] = make_ctrl_input(false);
            count += 1;
        }

        SendInput(
            count as u32,
            inputs.as_ptr(),
            mem::size_of::<INPUT>() as i32,
        );
        true
    });

    if handled {
        1
    } else {
        CallNextHookEx(ptr::null_mut(), n_code, wparam, lparam)
    }
}

#[inline]
fn make_ctrl_input(is_down: bool) -> INPUT {
    // SAFETY: pure virtual-key to scan-code lookup.
    let scan = unsafe { MapVirtualKeyW(vk::LCTRL as u32, MAPVK_VK_TO_VSC) as u16 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk::LCTRL as u16,
                wScan: scan,
                dwFlags: if is_down { 0 } else { KEYEVENTF_KEYUP },
                time: 0,
                dwExtraInfo: KINTO_EXTRA_INFO,
            },
        },
    }
}
