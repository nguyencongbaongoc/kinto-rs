//! Pure-Rust Linux StatusNotifierItem tray via `ksni` (zbus), with headless fallback.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kinto_core::i18n::Locale;
use kinto_core::types::{AppCategory, KeyboardProfile};
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, Tray};

use crate::config_common;
use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

const ICON_GUI_24: &[u8] = include_bytes!("../../assets/tray_gui_24.argb");
const ICON_GUI_32: &[u8] = include_bytes!("../../assets/tray_gui_32.argb");
const ICON_GUI_48: &[u8] = include_bytes!("../../assets/tray_gui_48.argb");

const ICON_TERM_24: &[u8] = include_bytes!("../../assets/tray_terminal_24.argb");
const ICON_TERM_32: &[u8] = include_bytes!("../../assets/tray_terminal_32.argb");
const ICON_TERM_48: &[u8] = include_bytes!("../../assets/tray_terminal_48.argb");

const ICON_PAUSED_24: &[u8] = include_bytes!("../../assets/tray_paused_24.argb");
const ICON_PAUSED_32: &[u8] = include_bytes!("../../assets/tray_paused_32.argb");
const ICON_PAUSED_48: &[u8] = include_bytes!("../../assets/tray_paused_48.argb");

pub struct KintoTray {
    runtime: Arc<AppRuntime>,
    stop_flag: Arc<AtomicBool>,
}

impl KintoTray {
    fn open_path(target: &str) {
        let _ = Command::new("xdg-open").arg(target).spawn();
    }

    fn apply_override(runtime: &Arc<AppRuntime>, app: &str, mode: Option<&str>) {
        match config_common::mutate_app_override(&runtime.config_path, app, mode) {
            Ok(()) => {
                logging::info(&format!(
                    "Updated app override for '{app}' -> {}",
                    mode.unwrap_or("removed")
                ));
                let _ = crate::runtime::handle_ipc_request("reload", runtime);
            }
            Err(err) => {
                logging::error(&format!("Failed to update app override for '{app}': {err}"));
            }
        }
    }

    fn icon_set(p24: &[u8], p32: &[u8], p48: &[u8]) -> Vec<Icon> {
        vec![
            Icon {
                width: 24,
                height: 24,
                data: p24.to_vec(),
            },
            Icon {
                width: 32,
                height: 32,
                data: p32.to_vec(),
            },
            Icon {
                width: 48,
                height: 48,
                data: p48.to_vec(),
            },
        ]
    }
}

impl Tray for KintoTray {
    fn id(&self) -> String {
        "kinto-rs".to_string()
    }

    fn title(&self) -> String {
        "kinto-rs".to_string()
    }

    fn icon_name(&self) -> String {
        let ctx = self.runtime.load_context();
        if !self.runtime.effective_enabled() || ctx.category.is_bypass() {
            "kinto-rs-paused".to_string()
        } else if ctx.category == AppCategory::Terminal {
            "kinto-rs-terminal".to_string()
        } else {
            "kinto-rs".to_string()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let ctx = self.runtime.load_context();
        if !self.runtime.effective_enabled() || ctx.category.is_bypass() {
            Self::icon_set(ICON_PAUSED_24, ICON_PAUSED_32, ICON_PAUSED_48)
        } else if ctx.category == AppCategory::Terminal {
            Self::icon_set(ICON_TERM_24, ICON_TERM_32, ICON_TERM_48)
        } else {
            Self::icon_set(ICON_GUI_24, ICON_GUI_32, ICON_GUI_48)
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let ctx = self.runtime.load_context();
        let profile = self.runtime.effective_profile().display_name();
        let s = self.runtime.effective_locale().strings();
        let status = if !self.runtime.effective_enabled() {
            s.tooltip_paused
        } else if ctx.category.is_bypass() {
            s.tooltip_bypass
        } else {
            ctx.category.as_str()
        };
        ksni::ToolTip {
            title: "kinto-rs".to_string(),
            description: format!("{profile} · {status}"),
            icon_name: self.icon_name(),
            icon_pixmap: Vec::new(),
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let rt = &self.runtime;
        let cfg = rt.config.load();
        let ctx = rt.load_context();
        let enabled = rt.enabled.load(Ordering::Relaxed);
        let eff_enabled = rt.effective_enabled();
        let profile = rt.effective_profile();
        let locale = rt.effective_locale();
        let s = locale.strings();

        let exe = rt
            .current_app
            .lock()
            .ok()
            .map(|g| g.exe_name.clone())
            .unwrap_or_default();
        let last_user_app = rt.last_user_app.lock().ok().and_then(|g| g.clone());

        let state_word = if !eff_enabled {
            s.status_paused
        } else if ctx.category.is_bypass() {
            s.status_bypass
        } else {
            s.status_active
        };
        let mut status_label = format!(
            "{state_word} · {} · {}",
            ctx.category.as_str(),
            profile.display_name()
        );
        if !exe.is_empty() {
            status_label.push_str(&format!(" ({exe})"));
        }

        let selected_profile = match profile {
            KeyboardProfile::Windows => 0,
            KeyboardProfile::Apple => 1,
            KeyboardProfile::Chromebook => 2,
        };
        let selected_lang = match locale {
            Locale::En => 0,
            Locale::Vi => 1,
            Locale::ZhCn => 2,
        };

        let current_app_item: MenuItem<Self> = match last_user_app {
            Some(app_exe) => {
                let explicit_ov = cfg.overrides.get(&app_exe).copied();
                let has_override = explicit_ov.is_some();
                let already_terminal = matches!(explicit_ov, Some(AppCategory::Terminal))
                    || (!has_override && cfg.terminals.iter().any(|x| x == &app_exe));
                let already_bypass = matches!(
                    explicit_ov,
                    Some(AppCategory::Ignored | AppCategory::RemoteBypass | AppCategory::GameBypass)
                ) || (!has_override
                    && (cfg.ignored.iter().any(|x| x == &app_exe)
                        || cfg.remote_bypass.iter().any(|x| x == &app_exe)
                        || cfg.game_bypass.iter().any(|x| x == &app_exe)));

                let app_term = app_exe.clone();
                let app_bypass = app_exe.clone();
                let app_remove = app_exe.clone();

                SubMenu {
                    label: s.format_current_app(&app_exe),
                    enabled: true,
                    submenu: vec![
                        CheckmarkItem {
                            label: s.menu_add_to_terminals.to_string(),
                            checked: already_terminal,
                            enabled: !already_terminal,
                            activate: Box::new(move |this: &mut Self| {
                                Self::apply_override(&this.runtime, &app_term, Some("terminal"));
                            }),
                            ..Default::default()
                        }
                        .into(),
                        CheckmarkItem {
                            label: s.menu_add_to_bypass.to_string(),
                            checked: already_bypass,
                            enabled: !already_bypass,
                            activate: Box::new(move |this: &mut Self| {
                                Self::apply_override(&this.runtime, &app_bypass, Some("ignored"));
                            }),
                            ..Default::default()
                        }
                        .into(),
                        MenuItem::Separator,
                        StandardItem {
                            label: s.menu_remove_override.to_string(),
                            enabled: has_override,
                            activate: Box::new(move |this: &mut Self| {
                                Self::apply_override(&this.runtime, &app_remove, None);
                            }),
                            ..Default::default()
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into()
            }
            None => StandardItem {
                label: s.menu_current_app_none.to_string(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        };

        let autostart_available = super::autostart::is_available();
        let autostart_installed = autostart_available && super::autostart::is_installed();

        vec![
            StandardItem {
                label: status_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: s
                    .toggle_entry(cfg.hotkeys.toggle.format_display())
                    .format_paren(),
                checked: enabled,
                enabled: true,
                activate: Box::new(|this: &mut Self| {
                    let next = !this.runtime.enabled.load(Ordering::Relaxed);
                    this.runtime.enabled.store(next, Ordering::Release);
                    if !next {
                        this.runtime.emit_signal(RuntimeSignal::Unstick);
                    } else {
                        this.runtime.emit_signal(RuntimeSignal::ContextSync);
                    }
                    this.runtime.emit_signal(RuntimeSignal::StateChanged);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: s
                    .unstick_entry(cfg.hotkeys.unstick.format_display())
                    .format_paren(),
                activate: Box::new(|this: &mut Self| {
                    this.runtime.emit_signal(RuntimeSignal::Unstick);
                }),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: s.menu_physical_keyboard.to_string(),
                enabled: true,
                submenu: vec![MenuItem::RadioGroup(RadioGroup {
                    selected: selected_profile,
                    select: Box::new(|this: &mut Self, idx| {
                        let next = match idx {
                            1 => KeyboardProfile::Apple,
                            2 => KeyboardProfile::Chromebook,
                            _ => KeyboardProfile::Windows,
                        };
                        this.runtime
                            .profile_override
                            .store(next as u8, Ordering::Release);
                        this.runtime.emit_signal(RuntimeSignal::Unstick);
                        this.runtime.emit_signal(RuntimeSignal::ContextSync);
                        this.runtime.emit_signal(RuntimeSignal::StateChanged);
                    }),
                    options: vec![
                        RadioItem {
                            label: s.menu_profile_windows.to_string(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: s.menu_profile_apple.to_string(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: s.menu_profile_chromebook.to_string(),
                            ..Default::default()
                        },
                    ],
                })],
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: s.menu_language.to_string(),
                enabled: true,
                submenu: vec![MenuItem::RadioGroup(RadioGroup {
                    selected: selected_lang,
                    select: Box::new(|this: &mut Self, idx| {
                        let next = match idx {
                            1 => Locale::Vi,
                            2 => Locale::ZhCn,
                            _ => Locale::En,
                        };
                        let _ = this.runtime.set_language(next, true);
                    }),
                    options: vec![
                        RadioItem {
                            label: Locale::En.native_name().to_string(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: Locale::Vi.native_name().to_string(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: Locale::ZhCn.native_name().to_string(),
                            ..Default::default()
                        },
                    ],
                })],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            current_app_item,
            MenuItem::Separator,
            StandardItem {
                label: s.menu_open_config.to_string(),
                activate: Box::new(|this: &mut Self| {
                    Self::open_path(&this.runtime.config_path.to_string_lossy());
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: s.menu_reload_config.to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = crate::runtime::handle_ipc_request("reload", &this.runtime);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: s.menu_open_log.to_string(),
                activate: Box::new(|this: &mut Self| {
                    let log_path = logging::log_file_path()
                        .unwrap_or_else(|| this.runtime.log_dir.join("kinto-rs.log"));
                    let target = if log_path.exists() {
                        log_path
                    } else {
                        this.runtime.log_dir.clone()
                    };
                    Self::open_path(&target.to_string_lossy());
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: s.menu_autostart.to_string(),
                checked: autostart_installed,
                enabled: autostart_available,
                activate: Box::new(|this: &mut Self| {
                    let res = if super::autostart::is_installed() {
                        super::autostart::uninstall().map(|()| "Autostart disabled")
                    } else {
                        super::autostart::install().map(|()| "Autostart enabled")
                    };
                    match res {
                        Ok(msg) => logging::info(msg),
                        Err(err) => logging::error(&format!("Autostart toggle failed: {err}")),
                    }
                    this.runtime.emit_signal(RuntimeSignal::StateChanged);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: s.menu_exit.to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.stop_flag.store(true, Ordering::Release);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Spawns the StatusNotifierItem tray if a D-Bus tray host is available.
/// Returns `None` cleanly when running headless (e.g. TTY or minimal WM without tray host).
pub fn try_spawn_tray(
    runtime: Arc<AppRuntime>,
    stop_flag: Arc<AtomicBool>,
) -> Option<ksni::blocking::Handle<KintoTray>> {
    let has_dbus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|v| !v.is_empty());
    if !has_dbus {
        logging::info(
            "No D-Bus session bus (DBUS_SESSION_BUS_ADDRESS unset); running in headless daemon mode",
        );
        return None;
    }

    let tray = KintoTray { runtime, stop_flag };
    match tray.spawn() {
        Ok(handle) => {
            logging::info("Linux StatusNotifierItem tray started");
            Some(handle)
        }
        Err(err) => {
            logging::info(&format!(
                "System tray unavailable ({err}); continuing in headless daemon mode"
            ));
            None
        }
    }
}

/// Triggers a tray refresh without blocking if active.
pub fn refresh_tray(handle: Option<&ksni::blocking::Handle<KintoTray>>) {
    if let Some(h) = handle {
        h.update(|_| {});
    }
}
