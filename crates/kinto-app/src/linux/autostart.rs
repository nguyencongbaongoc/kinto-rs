//! Linux autostart integration (`systemd --user` with XDG `.desktop` fallback).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const SERVICE_NAME: &str = "kinto-rs.service";
const DESKTOP_FILENAME: &str = "kinto-rs.desktop";

fn systemd_unit_exists() -> bool {
    if let Some(base) = super::user_config_base() {
        if base.join("systemd").join("user").join(SERVICE_NAME).is_file() {
            return true;
        }
    }
    PathBuf::from("/usr/lib/systemd/user")
        .join(SERVICE_NAME)
        .is_file()
        || PathBuf::from("/etc/systemd/user")
            .join(SERVICE_NAME)
            .is_file()
}

fn systemctl_user_available() -> bool {
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn systemd_ready() -> bool {
    systemctl_user_available() && systemd_unit_exists()
}

fn systemd_is_enabled() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-enabled", SERVICE_NAME])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn desktop_autostart_path() -> Option<PathBuf> {
    super::user_config_base().map(|base| base.join("autostart").join(DESKTOP_FILENAME))
}

fn escape_desktop_exec(path: &str) -> String {
    // Escape '%' field codes per freedesktop Desktop Entry Specification.
    let field_escaped = path.replace('%', "%%");
    let needs_quote = field_escaped.chars().any(|c| {
        matches!(
            c,
            ' ' | '\t'
                | '\n'
                | '"'
                | '\''
                | '\\'
                | '>'
                | '<'
                | '~'
                | '|'
                | '&'
                | ';'
                | '$'
                | '*'
                | '?'
                | '#'
                | '('
                | ')'
                | '`'
        )
    });
    if !needs_quote {
        return field_escaped;
    }
    let mut quoted = String::with_capacity(field_escaped.len() + 2);
    quoted.push('"');
    for ch in field_escaped.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

pub fn is_available() -> bool {
    systemd_ready() || desktop_autostart_path().is_some()
}

pub fn is_installed() -> bool {
    if systemd_ready() {
        systemd_is_enabled()
    } else {
        desktop_autostart_path().is_some_and(|p| p.is_file())
    }
}

pub fn install() -> Result<(), String> {
    if systemd_ready() {
        let status = Command::new("systemctl")
            .args(["--user", "enable", "--now", SERVICE_NAME])
            .status()
            .map_err(|e| format!("failed to invoke systemctl: {e}"))?;
        if status.success() {
            return Ok(());
        }
        return Err(format!(
            "systemctl --user enable --now {SERVICE_NAME} failed. Install the unit first via packaging/linux/install.sh."
        ));
    }

    let desktop_path = desktop_autostart_path()
        .ok_or_else(|| "cannot resolve XDG autostart directory (HOME unset)".to_string())?;
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("failed to determine current executable path: {e}"))?;
    let exec_line = escape_desktop_exec(&exe_path.to_string_lossy());

    if let Some(parent) = desktop_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "failed to create autostart directory '{}': {e}",
                parent.display()
            )
        })?;
    }

    let contents = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=kinto-rs\n\
         Comment=macOS-style key remapper for Linux\n\
         Exec={exec_line}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    );
    fs::write(&desktop_path, contents).map_err(|e| {
        format!(
            "failed to write XDG autostart file '{}': {e}",
            desktop_path.display()
        )
    })
}

pub fn uninstall() -> Result<(), String> {
    let mut errors: Vec<String> = Vec::new();

    if systemd_ready() && systemd_is_enabled() {
        match Command::new("systemctl")
            .args(["--user", "disable", "--now", SERVICE_NAME])
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(_) => errors.push(format!(
                "systemctl --user disable --now {SERVICE_NAME} failed"
            )),
            Err(e) => errors.push(format!("failed to invoke systemctl: {e}")),
        }
    }

    if let Some(desktop_path) = desktop_autostart_path() {
        if desktop_path.exists() {
            if let Err(e) = fs::remove_file(&desktop_path) {
                errors.push(format!(
                    "failed to remove XDG autostart file '{}': {e}",
                    desktop_path.display()
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}
