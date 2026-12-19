//! Windows Task Scheduler autostart management (`HighestAvailable` logon task).

use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

/// Task Scheduler entry name.
pub const TASK_NAME: &str = "kinto-rs";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn system32_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: valid writable UTF-16 buffer of size `buf.len()`.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    if len > 0 && (len as usize) < buf.len() {
        return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
    }
    env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32"))
}

fn system_tool_path(tool_name: &str) -> PathBuf {
    if let Some(sys32) = system32_dir() {
        let candidate = sys32.join(tool_name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(tool_name)
}

fn schtasks_path() -> PathBuf {
    system_tool_path("schtasks.exe")
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn current_user_id() -> Option<String> {
    if let Ok(output) = Command::new(system_tool_path("whoami.exe"))
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }

    let user = env::var("USERNAME").ok().filter(|s| !s.is_empty())?;
    match env::var("USERDOMAIN").ok().filter(|s| !s.is_empty()) {
        Some(domain) => Some(format!(r"{domain}\{user}")),
        None => Some(user),
    }
}

fn encode_utf16le_bom(text: &str) -> Vec<u8> {
    let normalized = text.replace('\n', "\r\n");
    let mut bytes = Vec::with_capacity(2 + normalized.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in normalized.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn build_task_xml(exe_path: &Path, user_id: Option<&str>) -> String {
    let exe_str = exe_path.to_string_lossy();
    let escaped_exe = xml_escape(&exe_str);
    let command = if exe_str.chars().any(char::is_whitespace) {
        format!("&quot;{escaped_exe}&quot;")
    } else {
        escaped_exe
    };
    let work_dir = exe_path
        .parent()
        .map(|p| xml_escape(&p.to_string_lossy()))
        .unwrap_or_default();

    let trigger_user = match user_id {
        Some(uid) => format!("\n      <UserId>{}</UserId>", xml_escape(uid)),
        None => String::new(),
    };
    let principal_user = match user_id {
        Some(uid) => format!("\n      <UserId>{}</UserId>", xml_escape(uid)),
        None => String::new(),
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>kinto-rs - Mac-style shortcuts for Windows</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>{trigger_user}
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{principal_user}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <WorkingDirectory>{work_dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn format_process_error(action: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if detail.is_empty() {
        format!("{action} failed with exit code {:?}", output.status.code())
    } else {
        format!("{action} failed: {detail}")
    }
}

/// Installs or updates the `kinto-rs` logon task with `RunLevel=HighestAvailable`.
pub fn install() -> Result<(), String> {
    let exe_path =
        env::current_exe().map_err(|e| format!("failed to resolve current executable: {e}"))?;
    let user_id = current_user_id();
    let xml = build_task_xml(&exe_path, user_id.as_deref());
    let utf16_bytes = encode_utf16le_bom(&xml);

    let temp_path = env::temp_dir().join(format!("kinto-rs-task-{}.xml", std::process::id()));
    fs::write(&temp_path, utf16_bytes)
        .map_err(|e| format!("failed to write temporary task XML: {e}"))?;
    let _guard = TempFileGuard {
        path: temp_path.clone(),
    };

    let output = Command::new(schtasks_path())
        .args(["/Create", "/TN", TASK_NAME, "/XML"])
        .arg(&temp_path)
        .arg("/F")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("failed to invoke schtasks.exe: {e}"))?;

    if !output.status.success() {
        return Err(format_process_error("schtasks /Create", &output));
    }

    Ok(())
}

/// Removes the `kinto-rs` logon task if present.
pub fn uninstall() -> Result<(), String> {
    if !is_installed() {
        return Ok(());
    }

    let output = Command::new(schtasks_path())
        .args(["/Delete", "/TN", TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("failed to invoke schtasks.exe: {e}"))?;

    if !output.status.success() {
        return Err(format_process_error("schtasks /Delete", &output));
    }

    Ok(())
}

/// Checks whether the `kinto-rs` Task Scheduler entry currently exists.
pub fn is_installed() -> bool {
    Command::new(schtasks_path())
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_xml_escape_and_unicode_space_paths() {
        let exe = Path::new(r"C:\Program Files\Tiếng Việt & 测试目录\kinto-rs.exe");
        let xml = build_task_xml(exe, Some(r"DOMAIN\user&name<1>"));
        assert!(xml.contains(
            "<Command>&quot;C:\\Program Files\\Tiếng Việt &amp; 测试目录\\kinto-rs.exe&quot;</Command>"
        ));
        assert!(xml.contains(
            "<WorkingDirectory>C:\\Program Files\\Tiếng Việt &amp; 测试目录</WorkingDirectory>"
        ));
        assert!(xml.contains("<UserId>DOMAIN\\user&amp;name&lt;1&gt;</UserId>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
    }
}
