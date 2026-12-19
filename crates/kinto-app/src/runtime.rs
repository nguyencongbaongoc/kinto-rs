//! Shared cross-platform runtime state and IPC request dispatcher.

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use kinto_core::config::CompiledConfig;
use kinto_core::i18n::Locale;
use kinto_core::types::{
    ActiveContext, AppCategory, AppHint, KeyboardProfile, RemoteSessionMode,
};

use crate::{config_common, logging};

/// Platform-neutral events emitted by IPC handlers toward the UI/input loops.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RuntimeSignal {
    StateChanged,
    ConfigReloaded,
    ConfigError,
    Unstick,
    ContextSync,
}

/// Callback hook installed by each platform backend (`win` / `linux`).
pub type SignalFn = Arc<dyn Fn(RuntimeSignal) + Send + Sync>;

/// Snapshot of the currently focused foreground window.
#[derive(Clone, Debug, Default)]
pub struct AppSnapshot {
    pub exe_name: String,
    pub class_name: String,
    pub category: AppCategory,
    pub hint: AppHint,
}

/// Shared lock-free + metadata runtime state accessed by all threads.
pub struct AppRuntime {
    pub config: ArcSwap<CompiledConfig>,
    pub enabled: AtomicBool,
    /// `u8::MAX` means "use config.default_profile".
    pub profile_override: AtomicU8,
    /// `u8::MAX` means "use config.language".
    pub language_override: AtomicU8,
    pub active_context: AtomicU32,
    pub is_remote_session: AtomicBool,
    pub physical_cmd_down: AtomicBool,
    pub virtual_ctrl_down: AtomicBool,
    pub trace_keys: AtomicBool,
    pub tray_hwnd: AtomicIsize,
    pub hook_thread_id: AtomicU32,
    pub current_app: Mutex<AppSnapshot>,
    pub last_user_app: Mutex<Option<String>>,
    pub last_config_error: Mutex<Option<String>>,
    pub config_path: PathBuf,
    pub log_dir: PathBuf,
    pub is_portable: bool,
    signal_cb: Mutex<Option<SignalFn>>,
}

impl AppRuntime {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_config: CompiledConfig,
        initial_remote: bool,
        trace_keys: bool,
        config_path: PathBuf,
        log_dir: PathBuf,
        is_portable: bool,
        startup_error: Option<String>,
    ) -> Self {
        let initial_enabled = initial_config.enabled;
        Self {
            config: ArcSwap::from_pointee(initial_config),
            enabled: AtomicBool::new(initial_enabled),
            profile_override: AtomicU8::new(u8::MAX),
            language_override: AtomicU8::new(u8::MAX),
            active_context: AtomicU32::new(
                ActiveContext {
                    is_remote_session: initial_remote,
                    ..ActiveContext::default()
                }
                .pack(),
            ),
            is_remote_session: AtomicBool::new(initial_remote),
            physical_cmd_down: AtomicBool::new(false),
            virtual_ctrl_down: AtomicBool::new(false),
            trace_keys: AtomicBool::new(trace_keys),
            tray_hwnd: AtomicIsize::new(0),
            hook_thread_id: AtomicU32::new(0),
            current_app: Mutex::new(AppSnapshot::default()),
            last_user_app: Mutex::new(None),
            last_config_error: Mutex::new(startup_error),
            config_path,
            log_dir,
            is_portable,
            signal_cb: Mutex::new(None),
        }
    }

    /// Registers the platform backend signal dispatcher.
    pub fn set_signal_callback(&self, cb: SignalFn) {
        if let Ok(mut slot) = self.signal_cb.lock() {
            *slot = Some(cb);
        }
    }

    /// Emits a signal to platform backend listeners (tray, hook, input loop).
    pub fn emit_signal(&self, sig: RuntimeSignal) {
        let cb = self.signal_cb.lock().ok().and_then(|g| g.clone());
        if let Some(f) = cb {
            f(sig);
        }
    }

    /// Returns the active keyboard profile accounting for tray/IPC override and
    /// `on_remote_session = "apple"`.
    pub fn effective_profile(&self) -> KeyboardProfile {
        let ov = self.profile_override.load(Ordering::Relaxed);
        if let Some(p) = KeyboardProfile::from_u8(ov) {
            return p;
        }
        let cfg = self.config.load();
        if self.is_remote_session.load(Ordering::Relaxed)
            && cfg.on_remote_session == RemoteSessionMode::Apple
        {
            return KeyboardProfile::Apple;
        }
        cfg.default_profile
    }

    /// Returns the active UI locale accounting for tray/IPC override.
    pub fn effective_locale(&self) -> Locale {
        let ov = self.language_override.load(Ordering::Relaxed);
        if let Some(loc) = Locale::from_u8(ov) {
            return loc;
        }
        self.config.load().language
    }

    /// Updates active UI locale immediately and persists it to `config.toml`.
    pub fn set_language(&self, locale: Locale, persist: bool) -> Result<(), String> {
        self.language_override.store(locale as u8, Ordering::Release);
        let mut persist_err = None;
        if persist && self.config_path.exists() {
            if let Err(err) = config_common::mutate_language(&self.config_path, locale) {
                logging::warn(&format!("Failed to persist language '{}': {err}", locale.as_code()));
                persist_err = Some(err);
            }
        }
        self.emit_signal(RuntimeSignal::StateChanged);
        match persist_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// Returns whether remapping is currently active accounting for pause state
    /// and `on_remote_session = "passthrough"`.
    pub fn effective_enabled(&self) -> bool {
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        if self.is_remote_session.load(Ordering::Relaxed) {
            let cfg = self.config.load();
            if cfg.on_remote_session == RemoteSessionMode::Passthrough {
                return false;
            }
        }
        true
    }

    /// Reads the current packed [`ActiveContext`].
    #[inline]
    pub fn load_context(&self) -> ActiveContext {
        ActiveContext::unpack(self.active_context.load(Ordering::Relaxed))
    }

    /// Formats diagnostic dump of active window, overrides, and app lists.
    pub fn dump_apps_report(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let current = self
            .current_app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let last_user = self
            .last_user_app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let ctx = self.load_context();
        let remote = self.is_remote_session.load(Ordering::Relaxed);
        let cfg = self.config.load();

        let _ = writeln!(out, "=== kinto-rs app diagnostics ===");
        let _ = writeln!(
            out,
            "Current foreground: app='{}' class='{}' category={} hint={:?} fullscreen={}",
            current.exe_name, current.class_name, current.category, current.hint, ctx.is_fullscreen
        );
        let _ = writeln!(
            out,
            "Last user app: {}",
            last_user.as_deref().unwrap_or("<none>")
        );
        let _ = writeln!(out, "Language: {}", self.effective_locale().as_code());
        let _ = writeln!(out, "Remote session: {remote}");
        let _ = writeln!(out);
        out.push_str(&cfg.describe_apps());
        out
    }
}

/// Shared IPC command dispatcher used by both Windows Named Pipe and Linux Unix Socket servers.
pub fn handle_ipc_request(raw_cmd: &str, runtime: &Arc<AppRuntime>) -> Result<String, String> {
    let trimmed = raw_cmd.trim();
    let (verb, arg) = match trimmed.split_once(' ') {
        Some((v, a)) => (v.to_ascii_lowercase(), Some(a.trim())),
        None => (trimmed.to_ascii_lowercase(), None),
    };

    match verb.as_str() {
        "pause" => {
            runtime.enabled.store(false, Ordering::Release);
            runtime.emit_signal(RuntimeSignal::Unstick);
            runtime.emit_signal(RuntimeSignal::StateChanged);
            logging::info("IPC: paused remapping");
            Ok("paused".to_string())
        }
        "resume" => {
            runtime.enabled.store(true, Ordering::Release);
            runtime.emit_signal(RuntimeSignal::ContextSync);
            runtime.emit_signal(RuntimeSignal::StateChanged);
            logging::info("IPC: resumed remapping");
            Ok("resumed".to_string())
        }
        "toggle" => {
            let next = !runtime.enabled.load(Ordering::Relaxed);
            runtime.enabled.store(next, Ordering::Release);
            if !next {
                runtime.emit_signal(RuntimeSignal::Unstick);
            } else {
                runtime.emit_signal(RuntimeSignal::ContextSync);
            }
            runtime.emit_signal(RuntimeSignal::StateChanged);
            let state = if next { "resumed" } else { "paused" };
            logging::info(&format!("IPC: toggled -> {state}"));
            Ok(state.to_string())
        }
        "reload" => match config_common::load_config_from_path(&runtime.config_path) {
            Ok(cfg) => {
                if let Some(ref w) = cfg.language_warning {
                    logging::warn(w);
                }
                runtime.language_override.store(u8::MAX, Ordering::Release);
                runtime.config.store(Arc::new(cfg));
                if let Ok(mut e) = runtime.last_config_error.lock() {
                    *e = None;
                }
                runtime.emit_signal(RuntimeSignal::ConfigReloaded);
                runtime.emit_signal(RuntimeSignal::ContextSync);
                logging::info("IPC: reloaded config.toml");
                Ok("reloaded".to_string())
            }
            Err(err) => {
                if let Ok(mut e) = runtime.last_config_error.lock() {
                    *e = Some(err.clone());
                }
                logging::error(&format!("IPC reload failed: {err}"));
                runtime.emit_signal(RuntimeSignal::ConfigError);
                Err(err)
            }
        },
        "unstick" => {
            runtime.emit_signal(RuntimeSignal::Unstick);
            logging::info("IPC: unstick modifiers requested");
            Ok("unstuck".to_string())
        }
        "profile" => {
            let name = arg.ok_or_else(|| "missing profile name".to_string())?;
            let profile = KeyboardProfile::from_str(name)?;
            runtime
                .profile_override
                .store(profile as u8, Ordering::Release);
            runtime.emit_signal(RuntimeSignal::Unstick);
            runtime.emit_signal(RuntimeSignal::ContextSync);
            runtime.emit_signal(RuntimeSignal::StateChanged);
            logging::info(&format!("IPC: profile -> {}", profile.as_str()));
            Ok(format!("profile={}", profile.as_str()))
        }
        "lang" => {
            let raw_lang = arg.ok_or_else(|| "missing language code (en, vi, zh-CN)".to_string())?;
            let locale = Locale::parse_strict(raw_lang)?;
            let _ = runtime.set_language(locale, true);
            logging::info(&format!("IPC: language -> {}", locale.as_code()));
            Ok(format!("lang={}", locale.as_code()))
        }
        "dump-apps" => Ok(runtime.dump_apps_report()),
        "status" => {
            let enabled = runtime.effective_enabled();
            let profile = runtime.effective_profile();
            let locale = runtime.effective_locale();
            let ctx = runtime.load_context();
            Ok(format!(
                "enabled={enabled} profile={} lang={} category={} remote={}",
                profile.as_str(),
                locale.as_code(),
                ctx.category.as_str(),
                runtime.is_remote_session.load(Ordering::Relaxed)
            ))
        }
        other => Err(format!("unknown IPC command '{other}'")),
    }
}
