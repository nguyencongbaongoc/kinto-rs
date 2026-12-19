//! Cross-platform configuration loading, comment-preserving TOML updates,
//! and atomic file writes.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use kinto_core::config::CompiledConfig;
use kinto_core::i18n::Locale;
use toml_edit::{value, DocumentMut, Item, Table};

/// Embedded default configuration written on first run.
pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../../config/default.toml");

/// Ensures `path` exists, copying from `seed_source` (if readable) or writing
/// [`DEFAULT_CONFIG_TOML`] otherwise.
///
/// Returns `Ok(true)` when a new config file was created.
pub fn ensure_config_exists(path: &Path, seed_source: Option<&Path>) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create config directory '{}': {e}",
                    parent.display()
                )
            })?;
        }
    }
    let content = seed_source
        .and_then(|src| fs::read_to_string(src).ok())
        .unwrap_or_else(|| DEFAULT_CONFIG_TOML.to_string());
    atomic_write_text(path, &content)?;
    Ok(true)
}

/// Reads a UTF-8 TOML file and compiles it into a [`CompiledConfig`].
pub fn load_config_from_path(path: &Path) -> Result<CompiledConfig, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read config '{}': {e}", path.display()))?;
    CompiledConfig::from_toml_str(&text).map_err(|e| e.to_string())
}

/// Retries config reads briefly to ride out non-atomic editor saves.
pub fn load_config_with_retry(path: &Path) -> Result<CompiledConfig, String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        match fs::read_to_string(path) {
            Ok(text) => return CompiledConfig::from_toml_str(&text).map_err(|e| e.to_string()),
            Err(e) => {
                last_err = format!("failed to read config '{}': {e}", path.display());
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
    }
    Err(last_err)
}

/// Updates `[general].language` while preserving all comments and formatting.
pub fn mutate_language(config_path: &Path, locale: Locale) -> Result<(), String> {
    let raw = fs::read_to_string(config_path)
        .map_err(|e| format!("failed to read config '{}': {e}", config_path.display()))?;
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|e| format!("failed to parse config TOML for editing: {e}"))?;

    if !doc.as_table().contains_key("general") {
        let mut general = Table::new();
        general.set_implicit(false);
        doc["general"] = Item::Table(general);
    }

    let general = doc["general"]
        .as_table_mut()
        .ok_or_else(|| "[general] in config.toml is not a table".to_string())?;
    general.insert("language", value(locale.as_code()));

    atomic_write_text(config_path, &doc.to_string())
}

/// Updates or removes `[apps.overrides]."<exe_lower>"` while preserving all comments
/// and formatting using `toml_edit`. Writes atomically to avoid partial reads.
pub fn mutate_app_override(config_path: &Path, exe: &str, mode: Option<&str>) -> Result<(), String> {
    let exe_lower = exe.trim().to_ascii_lowercase();
    if exe_lower.is_empty() {
        return Err("application name cannot be empty".to_string());
    }

    let raw = fs::read_to_string(config_path)
        .map_err(|e| format!("failed to read config '{}': {e}", config_path.display()))?;
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|e| format!("failed to parse config TOML for editing: {e}"))?;

    if !doc.as_table().contains_key("apps") {
        let mut apps = Table::new();
        apps.set_implicit(true);
        doc["apps"] = Item::Table(apps);
    }

    let apps_table = doc["apps"]
        .as_table_mut()
        .ok_or_else(|| "[apps] in config.toml is not a table".to_string())?;

    if mode.is_some() && !apps_table.contains_key("overrides") {
        apps_table.insert("overrides", Item::Table(Table::new()));
    }

    match mode {
        Some(category) => {
            let overrides = apps_table["overrides"]
                .as_table_mut()
                .ok_or_else(|| "[apps.overrides] in config.toml is not a table".to_string())?;
            overrides.insert(&exe_lower, value(category));
        }
        None => {
            if let Some(overrides) = apps_table
                .get_mut("overrides")
                .and_then(Item::as_table_mut)
            {
                overrides.remove(&exe_lower);
            }
        }
    }

    atomic_write_text(config_path, &doc.to_string())
}

/// Atomically writes UTF-8 text via temp file + OS replace/rename.
pub fn atomic_write_text(target: &Path, content: &str) -> Result<(), String> {
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)
        .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;

    let ts_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_name = format!(
        ".kinto-config-tmp-{}-{ts_nanos}.toml",
        std::process::id(),
    );
    let temp_path = parent.join(temp_name);

    let write_res = (|| -> Result<(), String> {
        let mut file = File::create(&temp_path)
            .map_err(|e| format!("failed to create temp file '{}': {e}", temp_path.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("failed to write temp file '{}': {e}", temp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("failed to flush temp file '{}': {e}", temp_path.display()))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    replace_file(&temp_path, target).inspect_err(|_| {
        let _ = fs::remove_file(&temp_path);
    })
}

#[cfg(target_os = "windows")]
fn replace_file(src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: Valid null-terminated UTF-16 source and destination paths.
    let moved = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        fs::rename(src, dst).map_err(|e| {
            format!(
                "failed to replace config file '{}': {e}",
                dst.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn replace_file(src: &Path, dst: &Path) -> Result<(), String> {
    fs::rename(src, dst).map_err(|e| {
        format!(
            "failed to replace config file '{}': {e}",
            dst.display()
        )
    })
}
