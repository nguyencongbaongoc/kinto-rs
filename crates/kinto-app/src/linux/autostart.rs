//! Linux `systemd --user` autostart integration.

use std::process::Command;

pub const SERVICE_NAME: &str = "kinto-rs.service";

pub fn install() -> Result<(), String> {
    let status = Command::new("systemctl")
        .args(["--user", "enable", "--now", SERVICE_NAME])
        .status()
        .map_err(|e| format!("failed to invoke systemctl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "systemctl --user enable --now {SERVICE_NAME} failed. Install the unit first via packaging/linux/install.sh."
        ))
    }
}

pub fn uninstall() -> Result<(), String> {
    let status = Command::new("systemctl")
        .args(["--user", "disable", "--now", SERVICE_NAME])
        .status()
        .map_err(|e| format!("failed to invoke systemctl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("systemctl --user disable --now {SERVICE_NAME} failed"))
    }
}

pub fn is_installed() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-enabled", SERVICE_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
