#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::str::FromStr;

use kinto_core::config::{resolve_config_paths, CompiledConfig};
use kinto_core::i18n::Locale;
use kinto_core::types::KeyboardProfile;

pub mod config_common;
pub mod logging;
pub mod runtime;

#[cfg(target_os = "windows")]
pub mod win;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
use win as platform;
#[cfg(target_os = "linux")]
use linux as platform;

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn resolve_cli_locale(override_lang: Option<Locale>) -> Locale {
    if let Some(loc) = override_lang {
        return loc;
    }
    let resolved = resolve_config_paths(&exe_dir(), platform::user_config_base().as_deref());
    if resolved.config_path.exists() {
        if let Ok(cfg) = config_common::load_config_from_path(&resolved.config_path) {
            return cfg.language;
        }
    }
    Locale::En
}

fn extract_lang_flag(args: &[String]) -> Result<(Option<Locale>, Vec<String>), String> {
    let mut lang: Option<Locale> = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--lang" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| "usage: kinto-rs --lang <en|vi|zh-cn>".to_string())?;
            lang = Some(Locale::parse_strict(val)?);
            i += 2;
        } else if let Some(val) = args[i].strip_prefix("--lang=") {
            lang = Some(Locale::parse_strict(val)?);
            i += 1;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    Ok((lang, rest))
}

fn print_help(locale: Locale) {
    let s = locale.strings();
    println!(
        "kinto-rs v{} — {}",
        env!("CARGO_PKG_VERSION"),
        s.cli_help_body
    );
}

fn try_cli_mode(args: &[String]) -> Option<i32> {
    if args.is_empty() {
        return None;
    }

    let (lang_override, remaining) = match extract_lang_flag(args) {
        Ok(res) => res,
        Err(err) => {
            platform::attach_parent_console();
            eprintln!("{err}");
            return Some(2);
        }
    };

    if remaining.is_empty() {
        if let Some(locale) = lang_override {
            platform::attach_parent_console();
            match platform::ipc::send_command(&format!("lang {}", locale.as_code())) {
                Ok(resp) => {
                    println!("{resp}");
                    return Some(0);
                }
                Err(err) => {
                    eprintln!("IPC error: {err}");
                    return Some(1);
                }
            }
        }
        return None;
    }

    let first = remaining[0].as_str();
    if first == "--trace-keys" {
        return None;
    }

    platform::attach_parent_console();
    let locale = resolve_cli_locale(lang_override);
    let s = locale.strings();

    match first {
        "--help" | "-h" => {
            print_help(locale);
            Some(0)
        }
        "--version" | "-V" => {
            println!("kinto-rs {}", env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        "--print-default-config" => {
            print!("{}", config_common::DEFAULT_CONFIG_TOML);
            Some(0)
        }
        "--check" => {
            if let Err(err) = CompiledConfig::from_toml_str(config_common::DEFAULT_CONFIG_TOML) {
                eprintln!("embedded default config INVALID: {err}");
                return Some(1);
            }
            let resolved =
                resolve_config_paths(&exe_dir(), platform::user_config_base().as_deref());
            let mode = if resolved.is_portable {
                "portable"
            } else if cfg!(target_os = "windows") {
                "appdata"
            } else {
                "xdg"
            };
            println!(
                "kinto-rs {} check OK (mode={mode}, lang={}, config={})",
                env!("CARGO_PKG_VERSION"),
                locale.as_code(),
                resolved.config_path.display()
            );
            if let Some(ref reason) = resolved.fallback_reason {
                println!("note: {reason}");
            }
            if resolved.config_path.exists() {
                match config_common::load_config_from_path(&resolved.config_path) {
                    Ok(cfg) => {
                        if let Some(ref w) = cfg.language_warning {
                            eprintln!("warning: {w}");
                        }
                        println!(
                            "resolved config OK (profile={}, lang={}, mouse_hook={}, ignore_external_injected={})",
                            cfg.default_profile.as_str(),
                            cfg.language.as_code(),
                            cfg.mouse.enable_mouse_hook,
                            cfg.ignore_external_injected
                        );
                    }
                    Err(err) => {
                        eprintln!("resolved config INVALID: {err}");
                        return Some(1);
                    }
                }
            }
            Some(0)
        }
        "--validate" => {
            let Some(path_str) = remaining.get(1) else {
                eprintln!("usage: kinto-rs --validate <path>");
                return Some(2);
            };
            match config_common::load_config_from_path(Path::new(path_str)) {
                Ok(cfg) => {
                    if let Some(ref w) = cfg.language_warning {
                        eprintln!("warning: {w}");
                    }
                    println!(
                        "OK: {path_str} (profile={}, lang={}, mouse_hook={}, mac_desktop_gestures={})",
                        cfg.default_profile.as_str(),
                        cfg.language.as_code(),
                        cfg.mouse.enable_mouse_hook,
                        cfg.features.mac_desktop_gestures
                    );
                    Some(0)
                }
                Err(err) => {
                    eprintln!("INVALID: {err}");
                    Some(1)
                }
            }
        }
        "--install-autostart" => match platform::autostart::install() {
            Ok(()) => {
                println!("{}", s.autostart_installed);
                Some(0)
            }
            Err(err) => {
                eprintln!("{}: {err}", s.autostart_error_title);
                Some(1)
            }
        },
        "--uninstall-autostart" => match platform::autostart::uninstall() {
            Ok(()) => {
                println!("{}", s.autostart_removed);
                Some(0)
            }
            Err(err) => {
                eprintln!("{}: {err}", s.autostart_error_title);
                Some(1)
            }
        },
        "--autostart-status" => {
            if platform::autostart::is_installed() {
                println!("{}", s.cli_autostart_installed);
            } else {
                println!("{}", s.cli_autostart_not_installed);
            }
            Some(0)
        }
        "--status" | "--pause" | "--resume" | "--toggle" | "--reload" | "--unstick" => {
            let cmd = first.trim_start_matches("--");
            match platform::ipc::send_command(cmd) {
                Ok(resp) => {
                    println!("{resp}");
                    Some(0)
                }
                Err(err) => {
                    eprintln!("IPC error: {err}");
                    Some(1)
                }
            }
        }
        "--profile" => {
            let Some(name) = remaining.get(1) else {
                eprintln!("usage: kinto-rs --profile <windows|apple|chromebook>");
                return Some(2);
            };
            if let Err(err) = KeyboardProfile::from_str(name) {
                eprintln!("{err}");
                return Some(2);
            }
            match platform::ipc::send_command(&format!("profile {name}")) {
                Ok(resp) => {
                    println!("{resp}");
                    Some(0)
                }
                Err(err) => {
                    eprintln!("IPC error: {err}");
                    Some(1)
                }
            }
        }
        "--dump-apps" => match platform::ipc::send_command("dump-apps") {
            Ok(resp) => {
                println!("{resp}");
                Some(0)
            }
            Err(_) => {
                let resolved =
                    resolve_config_paths(&exe_dir(), platform::user_config_base().as_deref());
                let cfg = config_common::load_config_from_path(&resolved.config_path).or_else(
                    |_| {
                        CompiledConfig::from_toml_str(config_common::DEFAULT_CONFIG_TOML)
                            .map_err(|e| e.to_string())
                    },
                );
                match cfg {
                    Ok(c) => {
                        println!("{}", c.describe_apps());
                        Some(0)
                    }
                    Err(err) => {
                        eprintln!("Failed to load config: {err}");
                        Some(1)
                    }
                }
            }
        },
        other => {
            eprintln!(
                "{} {other}\n{}",
                s.cli_unknown_option_prefix, s.cli_run_help_hint
            );
            Some(2)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = try_cli_mode(&args) {
        std::process::exit(code);
    }
    let trace_keys = args.iter().any(|a| a == "--trace-keys");
    let exe_directory = exe_dir();
    let resolved = resolve_config_paths(&exe_directory, platform::user_config_base().as_deref());
    platform::run(resolved, exe_directory, trace_keys);
}
