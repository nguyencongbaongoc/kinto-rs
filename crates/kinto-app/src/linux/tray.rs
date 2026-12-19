//! Pure-Rust Linux StatusNotifierItem tray via `ksni` (zbus), with headless fallback.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kinto_core::i18n::Locale;
use kinto_core::types::{AppCategory, KeyboardProfile};
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem};
use ksni::{Icon, Tray};

use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

const ICON_GUI_ARGB: &[u8] = include_bytes!("../../assets/tray_gui_32.argb");
const ICON_TERM_ARGB: &[u8] = include_bytes!("../../assets/tray_terminal_32.argb");
const ICON_PAUSED_ARGB: &[u8] = include_bytes!("../../assets/tray_paused_32.argb");

pub struct KintoTray {
    runtime: Arc<AppRuntime>,
    stop_flag: Arc<AtomicBool>,
}

impl KintoTray {
    fn open_path(target: &str) {
        let _ = Command::new("xdg-open").arg(target).spawn();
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
        let data = if !self.runtime.effective_enabled() || ctx.category.is_bypass() {
            ICON_PAUSED_ARGB
        } else if ctx.category == AppCategory::Terminal {
            ICON_TERM_ARGB
        } else {
            ICON_GUI_ARGB
        };
        vec![Icon {
            width: 32,
            height: 32,
            data: data.to_vec(),
        }]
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
        let ctx = rt.load_context();
        let eff_enabled = rt.effective_enabled();
        let profile = rt.effective_profile();
        let locale = rt.effective_locale();
        let s = locale.strings();

        let status_label = if !eff_enabled {
            format!(
                "⏸ {} [{} · {}]",
                s.status_paused,
                ctx.category.as_str(),
                profile.display_name()
            )
        } else if ctx.category.is_bypass() {
            format!(
                "● {} [{} · {}]",
                s.status_bypass,
                ctx.category.as_str(),
                profile.display_name()
            )
        } else {
            format!(
                "● {} [{} · {}]",
                s.status_active,
                ctx.category.as_str(),
                profile.display_name()
            )
        };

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

        vec![
            MenuItem::Standard(StandardItem {
                label: status_label,
                enabled: false,
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: s.menu_toggle.to_string(),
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
            }),
            MenuItem::Standard(StandardItem {
                label: s.menu_unstick.to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.runtime.emit_signal(RuntimeSignal::Unstick);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::RadioGroup(RadioGroup {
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
            }),
            MenuItem::Separator,
            MenuItem::RadioGroup(RadioGroup {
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
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: s.menu_open_config.to_string(),
                activate: Box::new(|this: &mut Self| {
                    Self::open_path(&this.runtime.config_path.to_string_lossy());
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: s.menu_reload_config.to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = crate::runtime::handle_ipc_request("reload", &this.runtime);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: s.menu_exit.to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.stop_flag.store(true, Ordering::Release);
                }),
                ..Default::default()
            }),
        ]
    }
}

/// Spawns the StatusNotifierItem tray if a D-Bus tray host is available.
/// Returns `None` cleanly when running headless (e.g. TTY or minimal WM without tray host).
pub fn try_spawn_tray(
    runtime: Arc<AppRuntime>,
    stop_flag: Arc<AtomicBool>,
) -> Option<ksni::blocking::Handle<KintoTray>> {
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
