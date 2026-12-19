//! Linux platform backend (evdev/uinput, X11 + Sway/Hyprland IPC, Unix socket IPC, ksni tray).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use kinto_core::config::{CompiledConfig, ResolvedPaths};
use kinto_core::i18n::Locale;

use crate::config_common;
use crate::logging;
use crate::runtime::{handle_ipc_request, AppRuntime, RuntimeSignal};

pub mod autostart;
pub mod config_watch;
pub mod context;
pub mod input;
pub mod ipc;
pub mod keymap;
pub mod tray;

/// No-op on Linux (stdout is already attached to terminal/pipe).
pub fn attach_parent_console() {}

/// User config base directory (`$XDG_CONFIG_HOME` or `~/.config`).
pub fn user_config_base() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg));
        }
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
}

/// Runs the Linux daemon lifecycle.
pub fn run(resolved: ResolvedPaths, exe_dir: PathBuf, trace_keys: bool) {
    let _instance_guard = match ipc::SingleInstanceGuard::try_acquire() {
        Ok(Some(g)) => g,
        Ok(None) => {
            eprintln!("{}", Locale::En.strings().cli_already_running);
            std::process::exit(0);
        }
        Err(err) => {
            eprintln!("Failed to acquire single-instance lock: {err}");
            std::process::exit(1);
        }
    };

    logging::init(resolved.log_dir.clone());
    input::install_panic_hook(resolved.log_dir.clone());

    logging::info(&format!(
        "Starting kinto-rs v{} (mode={}, config={}, trace_keys={})",
        env!("CARGO_PKG_VERSION"),
        if resolved.is_portable {
            "portable"
        } else {
            "xdg"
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
            CompiledConfig::from_toml_str(config_common::DEFAULT_CONFIG_TOML)
                .expect("embedded default.toml must always be valid")
        }
    };

    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let sf = Arc::clone(&stop_flag);
        let _ = ctrlc::set_handler(move || {
            sf.store(true, Ordering::Release);
            input::emergency_ungrab_all();
        });
    }

    let runtime = Arc::new(AppRuntime::new(
        initial_config,
        false,
        trace_keys,
        resolved.config_path,
        resolved.log_dir,
        resolved.is_portable,
        startup_error,
    ));

    let input_handle = match input::InputEngineHandle::start(Arc::clone(&runtime), Arc::clone(&stop_flag)) {
        Ok(h) => Arc::new(std::sync::Mutex::new(Some(h))),
        Err(err) => {
            logging::error(&format!("Failed to start Linux input engine: {err}"));
            eprintln!("kinto-rs error: {err}");
            std::process::exit(1);
        }
    };

    let tray_handle = tray::try_spawn_tray(Arc::clone(&runtime), Arc::clone(&stop_flag));
    let tray_slot = Arc::new(std::sync::Mutex::new(tray_handle));

    {
        let ih = Arc::clone(&input_handle);
        let ts = Arc::clone(&tray_slot);
        runtime.set_signal_callback(Arc::new(move |sig| match sig {
            RuntimeSignal::Unstick => {
                if let Ok(guard) = ih.lock() {
                    if let Some(ref h) = *guard {
                        h.request_unstick();
                    }
                }
            }
            RuntimeSignal::ContextSync | RuntimeSignal::ConfigReloaded => {
                if let Ok(guard) = ih.lock() {
                    if let Some(ref h) = *guard {
                        h.request_context_sync();
                    }
                }
                if let Ok(guard) = ts.lock() {
                    tray::refresh_tray(guard.as_ref());
                }
            }
            RuntimeSignal::StateChanged | RuntimeSignal::ConfigError => {
                if let Ok(guard) = ts.lock() {
                    tray::refresh_tray(guard.as_ref());
                }
            }
        }));
    }

    let mut context_monitor =
        context::ContextMonitor::start(Arc::clone(&runtime), Arc::clone(&stop_flag));
    let mut config_watcher =
        config_watch::ConfigWatcher::start(Arc::clone(&runtime), Arc::clone(&stop_flag)).ok();

    let ipc_rt = Arc::clone(&runtime);
    let mut ipc_server = ipc::IpcServerHandle::start(Arc::new(move |cmd| {
        handle_ipc_request(cmd, &ipc_rt)
    }))
    .ok();

    while !stop_flag.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(200));
    }

    // Graceful reverse-order shutdown.
    if let Some(ref mut s) = ipc_server {
        s.stop();
    }
    if let Some(ref mut w) = config_watcher {
        w.stop();
    }
    context_monitor.stop();
    if let Ok(mut guard) = input_handle.lock() {
        if let Some(mut h) = guard.take() {
            h.stop();
        }
    }
    input::emergency_ungrab_all();
    logging::info("kinto-rs exited cleanly");
}
