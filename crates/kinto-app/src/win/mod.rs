//! Windows platform backend (`WH_KEYBOARD_LL`, Win32 tray, Named Pipe IPC, Task Scheduler).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use kinto_core::config::ResolvedPaths;
use kinto_core::types::{EngineCommand, KeyboardProfile};
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK, FILE_TYPE_PIPE};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, PostThreadMessageW, WM_APP};

use crate::config_common;
use crate::logging;
use crate::runtime::{handle_ipc_request, AppRuntime, RuntimeSignal};

pub mod autostart;
pub mod config_watch;
pub mod context;
pub mod hook;
pub mod ipc;
pub mod mouse;
pub mod popup;
pub mod power;
pub mod tray;

// Custom Win32 messages posted to the tray window or hook thread.
pub const WM_KINTO_TRAY: u32 = WM_APP + 1;
pub const WM_KINTO_STATE_CHANGED: u32 = WM_APP + 2;
pub const WM_KINTO_CONFIG_RELOADED: u32 = WM_APP + 3;
pub const WM_KINTO_CONFIG_ERROR: u32 = WM_APP + 4;
pub const WM_KINTO_COMMAND: u32 = WM_APP + 5;
pub const WM_KINTO_UNSTICK: u32 = WM_APP + 6;
pub const WM_KINTO_CONTEXT_SYNC: u32 = WM_APP + 7;
pub const WM_KINTO_IPC_ACTION: u32 = WM_APP + 8;

/// Posts a message to the hidden tray window if initialized.
pub fn post_to_tray(runtime: &AppRuntime, msg: u32, wparam: usize, lparam: isize) {
    let raw = runtime.tray_hwnd.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: tray_hwnd is cleared before the window is destroyed.
        unsafe {
            PostMessageW(raw as HWND, msg, wparam, lparam);
        }
    }
}

/// Posts a thread message to the keyboard hook thread if initialized.
pub fn post_to_hook(runtime: &AppRuntime, msg: u32) {
    let tid = runtime.hook_thread_id.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: posting a custom WM_APP message to a live hook thread.
        unsafe {
            PostThreadMessageW(tid, msg, 0, 0);
        }
    }
}

fn is_redirected_handle(h: HANDLE) -> bool {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return false;
    }
    // SAFETY: stateless handle type query.
    let ftype = unsafe { GetFileType(h) };
    ftype == FILE_TYPE_DISK || ftype == FILE_TYPE_PIPE
}

/// Attaches to the parent console for GUI-subsystem CLI invocations ONLY when
/// stdout is NOT already redirected to a file or pipe (preserving e.g.
/// `kinto-rs.exe --print-default-config > out.toml`).
pub fn attach_parent_console() {
    #[cfg(not(debug_assertions))]
    unsafe {
        let orig_out = GetStdHandle(STD_OUTPUT_HANDLE);
        let orig_err = GetStdHandle(STD_ERROR_HANDLE);
        let out_redirected = is_redirected_handle(orig_out);
        let err_redirected = is_redirected_handle(orig_err);

        if out_redirected {
            // Do NOT touch parent console — stdout redirection already works cleanly.
            return;
        }
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        if err_redirected {
            let _ = SetStdHandle(STD_ERROR_HANDLE, orig_err);
        }
    }
    #[cfg(debug_assertions)]
    {
        let _ = (
            AttachConsole,
            GetStdHandle,
            SetStdHandle,
            ATTACH_PARENT_PROCESS,
            STD_OUTPUT_HANDLE,
            STD_ERROR_HANDLE,
            is_redirected_handle,
        );
    }
}

/// User config base directory (`%APPDATA%`).
pub fn user_config_base() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(std::path::PathBuf::from)
}

/// Runs the Windows daemon lifecycle (hooks, tray, IPC pipe, config watcher).
pub fn run(resolved: ResolvedPaths, exe_dir: std::path::PathBuf, trace_keys: bool) {
    let locale_hint = kinto_core::i18n::Locale::En;
    let _instance_guard = match ipc::SingleInstanceGuard::try_acquire() {
        Ok(Some(g)) => g,
        Ok(None) => {
            attach_parent_console();
            eprintln!("{}", locale_hint.strings().cli_already_running);
            std::process::exit(0);
        }
        Err(err) => {
            attach_parent_console();
            eprintln!("Failed to acquire single-instance mutex: {err}");
            std::process::exit(1);
        }
    };

    logging::init(resolved.log_dir.clone());
    power::install_panic_hook(resolved.log_dir.clone());

    logging::info(&format!(
        "Starting kinto-rs v{} (mode={}, config={}, trace_keys={})",
        env!("CARGO_PKG_VERSION"),
        if resolved.is_portable {
            "portable"
        } else {
            "appdata"
        },
        resolved.config_path.display(),
        trace_keys
    ));

    if let Some(ref reason) = resolved.fallback_reason {
        logging::warn(&format!("Config path fallback: {reason}"));
    }

    let seed = if resolved.fallback_reason.is_some() {
        let p = exe_dir.join("config.toml");
        p.is_file().then_some(p)
    } else {
        None
    };

    match config_common::ensure_config_exists(&resolved.config_path, seed.as_deref()) {
        Ok(true) => logging::info("Created config.toml"),
        Ok(false) => {}
        Err(err) => logging::warn(&format!("Could not ensure config.toml exists: {err}")),
    }

    let mut startup_error: Option<String> = None;
    let initial_config = match config_common::load_config_from_path(&resolved.config_path) {
        Ok(cfg) => {
            if let Some(ref w) = cfg.language_warning {
                logging::warn(w);
            }
            cfg
        }
        Err(err) => {
            let msg = format!("Startup config error (using defaults): {err}");
            logging::error(&msg);
            startup_error = Some(msg);
            kinto_core::config::CompiledConfig::from_toml_str(config_common::DEFAULT_CONFIG_TOML)
                .expect("embedded default.toml must always be valid")
        }
    };

    let initial_mouse = initial_config.mouse.clone();
    let initial_remote = context::is_remote_session();

    let runtime = Arc::new(AppRuntime::new(
        initial_config,
        initial_remote,
        trace_keys,
        resolved.config_path,
        resolved.log_dir,
        resolved.is_portable,
        startup_error.clone(),
    ));

    // Wire platform signal dispatcher so shared IPC/watcher code stays OS-agnostic.
    {
        let rt_sig = Arc::clone(&runtime);
        runtime.set_signal_callback(Arc::new(move |sig| match sig {
            RuntimeSignal::StateChanged => {
                post_to_tray(&rt_sig, WM_KINTO_STATE_CHANGED, 0, 0);
            }
            RuntimeSignal::ConfigReloaded => {
                post_to_tray(&rt_sig, WM_KINTO_CONFIG_RELOADED, 0, 0);
            }
            RuntimeSignal::ConfigError => {
                post_to_tray(&rt_sig, WM_KINTO_CONFIG_ERROR, 0, 0);
            }
            RuntimeSignal::Unstick => {
                post_to_hook(&rt_sig, WM_KINTO_UNSTICK);
                hook::release_all_virtual_modifiers();
            }
            RuntimeSignal::ContextSync => {
                post_to_hook(&rt_sig, WM_KINTO_CONTEXT_SYNC);
            }
        }));
    }

    if initial_remote {
        logging::info("Detected active RDP remote session at startup");
    }

    let context_monitor = match context::ContextMonitor::start(runtime.clone()) {
        Ok(m) => Some(m),
        Err(err) => {
            logging::error(&format!("Failed to start context monitor: {err}"));
            None
        }
    };

    let hook_handle = match hook::HookHandle::start(runtime.clone()) {
        Ok(h) => Some(h),
        Err(err) => {
            logging::error(&format!("Failed to start keyboard hook: {err}"));
            None
        }
    };

    let mut mouse_controller = mouse::MouseHookController::new(runtime.clone());
    mouse_controller.sync_with_config(&initial_mouse);

    let context_monitor_rc = Rc::new(RefCell::new(context_monitor));
    let hook_handle_rc = Rc::new(RefCell::new(hook_handle));
    let mouse_controller_rc = Rc::new(RefCell::new(mouse_controller));

    let config_watcher = match config_watch::ConfigWatcher::start(runtime.clone()) {
        Ok(w) => Some(w),
        Err(err) => {
            logging::warn(&format!("Config hot-reload watcher disabled: {err}"));
            None
        }
    };

    let ipc_runtime = runtime.clone();
    let ipc_server = match ipc::IpcServerHandle::start(Arc::new(move |cmd| {
        handle_ipc_request(cmd, &ipc_runtime)
    })) {
        Ok(s) => Some(s),
        Err(err) => {
            logging::warn(&format!("IPC pipe server disabled: {err}"));
            None
        }
    };

    let callbacks = tray::TrayCallbacks {
        on_config_reloaded: {
            let rt = runtime.clone();
            let mc = mouse_controller_rc.clone();
            let cm = context_monitor_rc.clone();
            let hh = hook_handle_rc.clone();
            Box::new(move || {
                let cfg = rt.config.load();
                mc.borrow_mut().sync_with_config(&cfg.mouse);
                if let Some(m) = cm.borrow().as_ref() {
                    m.request_sync();
                }
                if let Some(h) = hh.borrow().as_ref() {
                    h.request_context_sync();
                }
            })
        },
        on_unstick: {
            let hh = hook_handle_rc.clone();
            Box::new(move || {
                if let Some(h) = hh.borrow().as_ref() {
                    h.request_unstick();
                } else {
                    hook::release_all_virtual_modifiers();
                }
            })
        },
        on_command: {
            let rt = runtime.clone();
            let hh = hook_handle_rc.clone();
            Box::new(move |cmd| match cmd {
                EngineCommand::ToggleEnabled => {
                    let next = !rt.enabled.load(Ordering::Relaxed);
                    rt.enabled.store(next, Ordering::Release);
                    if !next {
                        if let Some(h) = hh.borrow().as_ref() {
                            h.request_unstick();
                        }
                    } else if let Some(h) = hh.borrow().as_ref() {
                        h.request_context_sync();
                    }
                    post_to_tray(&rt, WM_KINTO_STATE_CHANGED, 0, 0);
                }
                EngineCommand::CycleProfile => {
                    let cfg = rt.config.load();
                    let enabled = rt.enabled.load(Ordering::Relaxed);
                    let cur = rt.effective_profile();
                    if cfg.cycle_includes_paused {
                        if !enabled {
                            rt.enabled.store(true, Ordering::Release);
                            rt.profile_override
                                .store(KeyboardProfile::Windows as u8, Ordering::Release);
                        } else if cur == KeyboardProfile::Chromebook {
                            rt.enabled.store(false, Ordering::Release);
                        } else {
                            rt.profile_override
                                .store(cur.next_profile() as u8, Ordering::Release);
                        }
                    } else {
                        rt.profile_override
                            .store(cur.next_profile() as u8, Ordering::Release);
                        if !enabled {
                            rt.enabled.store(true, Ordering::Release);
                        }
                    }
                    if let Some(h) = hh.borrow().as_ref() {
                        h.request_unstick();
                        h.request_context_sync();
                    }
                    post_to_tray(&rt, WM_KINTO_STATE_CHANGED, 0, 0);
                }
                EngineCommand::UnstickModifiers => {
                    if let Some(h) = hh.borrow().as_ref() {
                        h.request_unstick();
                    } else {
                        hook::release_all_virtual_modifiers();
                    }
                }
                EngineCommand::MinimizeActiveWindow => {
                    context::minimize_active_window();
                }
                EngineCommand::HideActiveApp => {
                    context::hide_active_app();
                }
            })
        },
        on_ipc_action: Box::new(|_w, _l| {}),
    };

    if let Err(err) = tray::run_tray_loop(runtime.clone(), callbacks, startup_error) {
        logging::error(&format!("Tray loop exited with error: {err}"));
    }

    // Graceful reverse-order shutdown.
    drop(ipc_server);
    drop(config_watcher);
    mouse_controller_rc.borrow_mut().stop();
    if let Some(mut m) = context_monitor_rc.borrow_mut().take() {
        m.stop();
    }
    if let Some(mut h) = hook_handle_rc.borrow_mut().take() {
        h.stop();
    }
    hook::release_all_virtual_modifiers();
    logging::info("kinto-rs exited cleanly");
}
