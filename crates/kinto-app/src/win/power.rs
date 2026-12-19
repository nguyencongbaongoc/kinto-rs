//! Power/session event handling and panic-safe modifier release.
//!
//! IMPORTANT: `WTSRegisterSessionNotification` MUST be registered against a
//! hidden top-level window (never `HWND_MESSAGE`), otherwise Windows will not
//! deliver `WM_WTSSESSION_CHANGE` messages.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{GetLastError, HWND};
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WM_ENDSESSION,
    WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_WTSSESSION_CHANGE, WTS_REMOTE_CONNECT,
    WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::logging;
use crate::runtime::AppRuntime;
use super::hook;

/// Installs a global panic hook that:
/// 1. Immediately releases all 8 virtual modifiers via `SendInput` (lock-free, alloc-free).
/// 2. Best-effort appends a short timestamped line directly to `<log_dir>/kinto-rs.log`
///    without touching the logger mutex or performing large heap allocations.
pub fn install_panic_hook(log_dir: PathBuf) {
    let default_hook = std::panic::take_hook();
    let log_path = log_dir.join("kinto-rs.log");
    std::panic::set_hook(Box::new(move |info| {
        // Step 1: ALWAYS unstick modifiers first (lock-free, alloc-free).
        hook::release_all_virtual_modifiers();

        // Step 2: Best-effort append to log file without locking global logger mutex.
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(file, "[{ts}] [PANIC] {info}");
            let _ = file.flush();
        } else {
            let _ = fs::create_dir_all(&log_dir);
        }

        default_hook(info);
    }));
}

/// Registers a hidden top-level window (never `HWND_MESSAGE`) to receive
/// `WM_WTSSESSION_CHANGE` notifications for the current session.
///
/// # Safety
/// `hwnd` must be null or a valid top-level window handle belonging to the caller.
pub unsafe fn register_session_notifications(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        logging::warn("register_session_notifications called with null HWND");
        return false;
    }
    // SAFETY: valid top-level HWND owned by the tray message loop thread.
    let ok = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        logging::warn(&format!(
            "WTSRegisterSessionNotification failed (error {err})"
        ));
        false
    } else {
        true
    }
}

/// Unregisters a window previously registered via [`register_session_notifications`].
///
/// # Safety
/// `hwnd` must be null or a valid window handle previously registered for WTS notifications.
pub unsafe fn unregister_session_notifications(hwnd: HWND) {
    if !hwnd.is_null() {
        // SAFETY: paired cleanup before window destruction.
        unsafe {
            WTSUnRegisterSessionNotification(hwnd);
        }
    }
}

/// Handles Win32 power, WTS session lock/unlock/RDP, and shutdown messages.
///
/// Returns `Some(lresult)` when the message was handled, or `None` to fall
/// through to `DefWindowProcW`.
pub fn handle_power_session_msg(
    msg: u32,
    wparam: usize,
    runtime: &AppRuntime,
    on_unstick: &dyn Fn(),
    on_state_changed: &dyn Fn(),
) -> Option<isize> {
    match msg {
        WM_POWERBROADCAST => match wparam as u32 {
            PBT_APMSUSPEND => {
                logging::info("power event: system suspending (releasing modifiers)");
                on_unstick();
                Some(1)
            }
            PBT_APMRESUMEAUTOMATIC => {
                logging::info("power event: system resumed automatically (releasing modifiers)");
                on_unstick();
                Some(1)
            }
            PBT_APMRESUMESUSPEND => {
                logging::info("power event: system resumed from suspend (releasing modifiers)");
                on_unstick();
                Some(1)
            }
            _ => None,
        },
        WM_WTSSESSION_CHANGE => match wparam as u32 {
            WTS_SESSION_LOCK => {
                logging::info("session event: locked (releasing modifiers)");
                on_unstick();
                on_state_changed();
                Some(0)
            }
            WTS_SESSION_UNLOCK => {
                logging::info("session event: unlocked (releasing modifiers)");
                on_unstick();
                on_state_changed();
                Some(0)
            }
            WTS_REMOTE_CONNECT => {
                logging::info("session event: remote desktop connected");
                runtime.is_remote_session.store(true, Ordering::Release);
                on_unstick();
                on_state_changed();
                Some(0)
            }
            WTS_REMOTE_DISCONNECT => {
                logging::info("session event: remote desktop disconnected");
                runtime.is_remote_session.store(false, Ordering::Release);
                on_unstick();
                on_state_changed();
                Some(0)
            }
            _ => None,
        },
        WM_QUERYENDSESSION => Some(1),
        WM_ENDSESSION => {
            if wparam != 0 {
                logging::info("session event: ending (releasing modifiers)");
                on_unstick();
            }
            Some(0)
        }
        _ => None,
    }
}
