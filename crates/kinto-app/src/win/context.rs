//! Foreground window context monitor (`SetWinEventHook`).
//!
//! Tracks the active foreground executable, class name, fullscreen state, and
//! remote session state, packing the resulting [`ActiveContext`] into
//! `AppRuntime::active_context` for lock-free consumption by the keyboard hook.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::mem;
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use kinto_core::types::{ActiveContext, AppCategory, AppHint};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    PeekMessageW, PostThreadMessageW, ShowWindow, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
    GWL_STYLE, MSG, PM_NOREMOVE, SM_REMOTESESSION, SW_MINIMIZE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_QUIT, WS_CAPTION,
};

use crate::logging;
use crate::runtime::AppRuntime;
use super::{post_to_hook, post_to_tray, WM_KINTO_CONTEXT_SYNC, WM_KINTO_STATE_CHANGED};

/// Maximum number of cached PID -> lowercase executable entries before clearing.
const MAX_PID_CACHE_LEN: usize = 256;

struct ContextState {
    runtime: Arc<AppRuntime>,
    own_pid: u32,
    pid_cache: HashMap<u32, String>,
    last_exe: String,
    last_category: AppCategory,
    last_hint: AppHint,
    last_fullscreen: bool,
    last_remote: bool,
}

thread_local! {
    static CTX_STATE: RefCell<Option<ContextState>> = const { RefCell::new(None) };
}

/// Handle owning the dedicated `SetWinEventHook` OS thread.
pub struct ContextMonitor {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl ContextMonitor {
    /// Spawns the context monitor thread and evaluates the initial foreground window.
    pub fn start(runtime: Arc<AppRuntime>) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let thread_rt = Arc::clone(&runtime);

        let handle = thread::Builder::new()
            .name("kinto-ctx-monitor".to_string())
            .spawn(move || context_thread_main(thread_rt, ready_tx))
            .map_err(|e| format!("failed to spawn context monitor thread: {e}"))?;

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
                Err("context monitor thread exited unexpectedly during startup".to_string())
            }
        }
    }

    /// Forces the context monitor thread to re-classify the current foreground window
    /// (for example after a configuration reload).
    pub fn request_sync(&self) {
        if self.thread_id != 0 {
            // SAFETY: posting custom WM_APP message to live context thread.
            unsafe {
                PostThreadMessageW(self.thread_id, WM_KINTO_CONTEXT_SYNC, 0, 0);
            }
        }
    }

    /// Posts `WM_QUIT` to the monitor thread and waits for clean unhooking and exit.
    pub fn stop(&mut self) {
        if let Some(handle) = self.thread.take() {
            if self.thread_id != 0 {
                // SAFETY: sending WM_QUIT exits the monitor thread message loop.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
                }
            }
            let _ = handle.join();
            self.thread_id = 0;
        }
    }
}

impl Drop for ContextMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Returns `true` if the current process is running inside a Windows RDP session.
pub fn is_remote_session() -> bool {
    // SAFETY: stateless Win32 system metric query.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

/// Minimizes the currently focused top-level window (macOS `Cmd+M` semantics).
pub fn minimize_active_window() {
    // SAFETY: standard Win32 foreground window lookup and minimize request.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return;
        }
        let class_name = get_window_class(hwnd);
        if is_shell_class(&class_name) {
            return;
        }
        ShowWindow(hwnd, SW_MINIMIZE);
    }
}

struct HideAppCtx {
    target_pid: u32,
    target_class: String,
    match_class: bool,
}

/// Minimizes all visible top-level windows belonging to the active application
/// (same PID, or same non-shared window class) — macOS `Cmd+H` semantics.
pub fn hide_active_app() {
    // SAFETY: querying the foreground window and enumerating top-level windows.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return;
        }
        let target_class = get_window_class(hwnd);
        if is_shell_class(&target_class) {
            return;
        }
        let mut target_pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut target_pid);
        if target_pid == 0 && target_class.is_empty() {
            return;
        }

        let match_class = !target_class.is_empty() && !is_shared_window_class(&target_class);
        let mut ctx = HideAppCtx {
            target_pid,
            target_class,
            match_class,
        };
        EnumWindows(
            Some(hide_app_enum_proc),
            (&mut ctx as *mut HideAppCtx) as LPARAM,
        );
    }
}

unsafe extern "system" fn hide_app_enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let ctx = &*(lparam as *const HideAppCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);

    let same_pid = ctx.target_pid != 0 && pid == ctx.target_pid;
    let same_class = if !same_pid && ctx.match_class {
        get_window_class(hwnd) == ctx.target_class
    } else {
        false
    };

    if same_pid || same_class {
        let class_name = get_window_class(hwnd);
        if !is_shell_class(&class_name) {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
    }
    1
}

/// Formats a human-readable diagnostic report of the active app, last user app,
/// remote session status, and configured app classification rules.
pub fn dump_apps_report(runtime: &AppRuntime) -> String {
    let mut out = String::new();
    let current = runtime
        .current_app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let last_user = runtime
        .last_user_app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let ctx = runtime.load_context();
    let remote = runtime.is_remote_session.load(Ordering::Relaxed);
    let cfg = runtime.config.load();

    let _ = writeln!(out, "=== kinto-rs app diagnostics ===");
    let _ = writeln!(
        out,
        "Current foreground: exe='{}' class='{}' category={} hint={:?} fullscreen={}",
        current.exe_name, current.class_name, current.category, current.hint, ctx.is_fullscreen
    );
    let _ = writeln!(
        out,
        "Last user app: {}",
        last_user.as_deref().unwrap_or("<none>")
    );
    let _ = writeln!(out, "Remote session: {remote}");
    let _ = writeln!(out);
    out.push_str(&cfg.describe_apps());
    out
}

fn context_thread_main(runtime: Arc<AppRuntime>, ready_tx: mpsc::SyncSender<Result<u32, String>>) {
    let tid = unsafe { GetCurrentThreadId() };
    let own_pid = unsafe { GetCurrentProcessId() };

    // Ensure the OS message queue exists before publishing `tid`.
    let mut msg: MSG = unsafe { mem::zeroed() };
    unsafe {
        PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
    }

    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            ptr::null_mut(),
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_null() {
        let err = unsafe { GetLastError() };
        let _ = ready_tx.send(Err(format!(
            "SetWinEventHook(EVENT_SYSTEM_FOREGROUND) failed (error {err})"
        )));
        return;
    }

    runtime
        .is_remote_session
        .store(is_remote_session(), Ordering::Release);

    CTX_STATE.with(|cell| {
        *cell.borrow_mut() = Some(ContextState {
            runtime,
            own_pid,
            pid_cache: HashMap::new(),
            last_exe: String::new(),
            last_category: AppCategory::Gui,
            last_hint: AppHint::None,
            last_fullscreen: false,
            last_remote: false,
        });
    });

    // Classify the initial foreground window immediately.
    let initial_hwnd = unsafe { GetForegroundWindow() };
    evaluate_foreground(initial_hwnd, true);

    logging::info("context monitor installed (EVENT_SYSTEM_FOREGROUND)");
    let _ = ready_tx.send(Ok(tid));

    loop {
        let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == -1 {
                let err = unsafe { GetLastError() };
                logging::error(&format!("GetMessageW error on context monitor thread: {err}"));
            }
            break;
        }
        if msg.message == WM_KINTO_CONTEXT_SYNC {
            // Re-classify on config reload / session change; clear PID cache to stay fresh.
            CTX_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        state.pid_cache.clear();
                    }
                }
            });
            let hwnd = unsafe { GetForegroundWindow() };
            evaluate_foreground(hwnd, true);
        } else {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe {
        UnhookWinEvent(hook);
    }

    CTX_STATE.with(|cell| {
        cell.borrow_mut().take();
    });

    logging::info("context monitor removed");
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND && !hwnd.is_null() {
        evaluate_foreground(hwnd, false);
    }
}

fn evaluate_foreground(hwnd: HWND, force: bool) {
    if hwnd.is_null() {
        return;
    }

    CTX_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };

        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        let class_name = get_window_class(hwnd);
        let is_shell = pid == state.own_pid || is_shell_class(&class_name);

        let exe_lower = if pid == 0 {
            String::new()
        } else {
            resolve_exe_lower(pid, &mut state.pid_cache)
        };

        let is_fullscreen = if is_shell {
            false
        } else {
            is_window_fullscreen(hwnd, &class_name)
        };
        let is_remote = state.runtime.is_remote_session.load(Ordering::Acquire);

        let cfg = state.runtime.config.load();
        let (category, hint) = cfg.classify_app(&exe_lower, &class_name, is_fullscreen);

        let ctx = ActiveContext {
            category,
            hint,
            is_fullscreen,
            is_remote_session: is_remote,
        };
        state
            .runtime
            .active_context
            .store(ctx.pack(), Ordering::Release);

        {
            let mut cur = state
                .runtime
                .current_app
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cur.exe_name.clone_from(&exe_lower);
            cur.class_name.clone_from(&class_name);
            cur.category = category;
            cur.hint = hint;
        }

        if !is_shell && !exe_lower.is_empty() {
            let mut last = state
                .runtime
                .last_user_app
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *last = Some(exe_lower.clone());
        }

        let context_changed = force
            || category != state.last_category
            || hint != state.last_hint
            || is_fullscreen != state.last_fullscreen
            || is_remote != state.last_remote;
        let tray_changed = force || exe_lower != state.last_exe || category != state.last_category;

        state.last_exe = exe_lower;
        state.last_category = category;
        state.last_hint = hint;
        state.last_fullscreen = is_fullscreen;
        state.last_remote = is_remote;

        if context_changed {
            post_to_hook(&state.runtime, WM_KINTO_CONTEXT_SYNC);
        }
        if tray_changed {
            post_to_tray(&state.runtime, WM_KINTO_STATE_CHANGED, 0, 0);
        }
    });
}

fn resolve_exe_lower(pid: u32, cache: &mut HashMap<u32, String>) -> String {
    if let Some(cached) = cache.get(&pid) {
        return cached.clone();
    }

    // SAFETY: read-only limited process query with handle guaranteed closed.
    let exe = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);

        if ok == 0 || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
        base.to_lowercase()
    };

    if cache.len() >= MAX_PID_CACHE_LEN {
        cache.clear();
    }
    cache.insert(pid, exe.clone());
    exe
}

fn get_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is valid writable UTF-16 storage of length `buf.len()`.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn is_shell_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Progman"
            | "WorkerW"
    )
}

/// Classes shared across many unrelated apps (Chromium/Electron, UWP hosts,
/// standard dialogs) where `hide_active_app` should match strictly by PID.
fn is_shared_window_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Chrome_WidgetWin_1" | "Chrome_WidgetWin_0" | "ApplicationFrameWindow" | "#32770"
    )
}

fn is_window_fullscreen(hwnd: HWND, class_name: &str) -> bool {
    if hwnd.is_null() || is_shell_class(class_name) {
        return false;
    }

    // 1. OS user notification state (covers D3D exclusive fullscreen, presentation, busy).
    let mut quns = 0i32;
    let hr = unsafe { SHQueryUserNotificationState(&mut quns) };
    if hr >= 0
        && matches!(
            quns,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
    {
        return true;
    }

    // 2. Borderless window covering its entire monitor (exclude normal titled maximized windows).
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
    if (style & WS_CAPTION) == WS_CAPTION {
        return false;
    }

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return false;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_null() {
        return false;
    }

    let mut mi: MONITORINFO = unsafe { mem::zeroed() };
    mi.cbSize = mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } == 0 {
        return false;
    }

    let m = mi.rcMonitor;
    rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
}
