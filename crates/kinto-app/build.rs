use std::env;
#[cfg(target_os = "windows")]
use std::fs;
#[cfg(target_os = "windows")]
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "windows")]
fn escape_rc_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(target_os = "windows")]
fn parse_version_quad(version: &str) -> (u16, u16, u16, u16) {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u16>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(1);
    let patch = parts.next().unwrap_or(0);
    let build = parts.next().unwrap_or(0);
    (major, minor, patch, build)
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let assets_dir = manifest_dir.join("assets");

    let app_ico = assets_dir.join("app.ico");
    let tray_gui_ico = assets_dir.join("tray_gui.ico");
    let tray_terminal_ico = assets_dir.join("tray_terminal.ico");
    let tray_paused_ico = assets_dir.join("tray_paused.ico");

    for asset in [&app_ico, &tray_gui_ico, &tray_terminal_ico, &tray_paused_ico] {
        println!("cargo:rerun-if-changed={}", asset.display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(target_os = "windows")]
    {
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
        let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        if target_os == "windows" {
            compile_windows_resources(
                &out_dir,
                &app_ico,
                &tray_gui_ico,
                &tray_terminal_ico,
                &tray_paused_ico,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn compile_windows_resources(
    out_dir: &Path,
    app_ico: &Path,
    tray_gui_ico: &Path,
    tray_terminal_ico: &Path,
    tray_paused_ico: &Path,
) {
    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let (v1, v2, v3, v4) = parse_version_quad(&pkg_version);
    let ver_comma = format!("{v1},{v2},{v3},{v4}");
    let ver_dot = format!("{v1}.{v2}.{v3}.{v4}");

    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
      version="{ver_dot}"
      processorArchitecture="*"
      name="kinto-rs.app"
      type="win32"/>
  <description>kinto-rs - Mac-style shortcuts for Windows &amp; Linux</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 -->
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#
    );

    let manifest_path = out_dir.join("kinto-rs.manifest");
    fs::write(&manifest_path, manifest_xml).expect("failed to write kinto-rs.manifest");

    let rc_content = format!(
        r#"#pragma code_page(65001)

1 24 "{manifest}"
1 ICON "{app_ico}"
2 ICON "{tray_gui_ico}"
3 ICON "{tray_terminal_ico}"
4 ICON "{tray_paused_ico}"

1 VERSIONINFO
FILEVERSION {ver_comma}
PRODUCTVERSION {ver_comma}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x00040004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "kinto-rs"
            VALUE "FileDescription", "kinto-rs - Mac-style shortcuts for Windows & Linux"
            VALUE "FileVersion", "{pkg_version}"
            VALUE "InternalName", "kinto-rs"
            VALUE "LegalCopyright", "GPL-2.0-only"
            VALUE "OriginalFilename", "kinto-rs.exe"
            VALUE "ProductName", "kinto-rs"
            VALUE "ProductVersion", "{pkg_version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        manifest = escape_rc_path(&manifest_path),
        app_ico = escape_rc_path(app_ico),
        tray_gui_ico = escape_rc_path(tray_gui_ico),
        tray_terminal_ico = escape_rc_path(tray_terminal_ico),
        tray_paused_ico = escape_rc_path(tray_paused_ico),
        ver_comma = ver_comma,
        pkg_version = pkg_version,
    );

    let rc_path = out_dir.join("kinto-rs.rc");
    fs::write(&rc_path, rc_content).expect("failed to write kinto-rs.rc");

    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
