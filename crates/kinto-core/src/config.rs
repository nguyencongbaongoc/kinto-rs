//! Pure-Rust TOML configuration parsing, validation, and app classification.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;

use crate::i18n::Locale;
use crate::matcher::{parse_logical_hotkey, CompiledMatcher, CustomRuleSpec, KeyStep, RuleAction};
use crate::types::{
    parse_vk_name, vk, AppCategory, AppHint, FeatureFlags, HotkeySpec, KeyboardProfile, MouseConfig,
    RemoteSessionMode, TrayTheme, VkCode,
};

/// Configuration parsing or validation error with optional 1-based line/column.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub field: Option<String>,
    pub message: String,
}

impl ConfigError {
    fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            line: None,
            column: None,
            field: Some(field.into()),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(col)) => write!(f, "config error at line {line}, column {col}: ")?,
            (Some(line), None) => write!(f, "config error at line {line}: ")?,
            _ => write!(f, "config error: ")?,
        }
        if let Some(ref field) = self.field {
            write!(f, "[{field}] ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolved config and log file paths for portable vs AppData/XDG installs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedPaths {
    pub config_path: PathBuf,
    pub log_dir: PathBuf,
    pub is_portable: bool,
    pub fallback_reason: Option<String>,
}

/// Checks whether a directory exists and allows creating/removing a temporary file.
pub fn is_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let id = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".kinto-write-probe-{}-{id}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Checks whether an existing file is not marked read-only.
pub fn is_file_writable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false)
}

/// Resolves config and log paths:
/// - If `exe_dir/config.toml` exists AND both `exe_dir` and `config.toml` are writable,
///   runs in portable mode (`config.toml` + `logs/` next to executable).
/// - If `exe_dir/config.toml` exists but the directory/file is read-only (e.g. under
///   `C:\Program Files\kinto-rs\` or `/usr/local/bin`), falls back cleanly to
///   `user_config_base/kinto-rs/` (or temp dir as last resort) and records `fallback_reason`.
/// - Otherwise uses `user_config_base/kinto-rs/` (falling back to writable `exe_dir` or temp dir).
pub fn resolve_config_paths(exe_dir: &Path, user_config_base: Option<&Path>) -> ResolvedPaths {
    let portable_config = exe_dir.join("config.toml");
    let user_base = user_config_base.map(|dir| dir.join("kinto-rs"));

    if portable_config.exists() {
        let dir_ok = is_dir_writable(exe_dir);
        let file_ok = is_file_writable(&portable_config);
        if dir_ok && file_ok {
            return ResolvedPaths {
                config_path: portable_config,
                log_dir: exe_dir.join("logs"),
                is_portable: true,
                fallback_reason: None,
            };
        }
        let reason = format!(
            "portable path '{}' is not writable (dir_writable={dir_ok}, file_writable={file_ok}); falling back to user config directory",
            exe_dir.display()
        );
        let base = user_base.unwrap_or_else(|| std::env::temp_dir().join("kinto-rs"));
        return ResolvedPaths {
            config_path: base.join("config.toml"),
            log_dir: base.join("logs"),
            is_portable: false,
            fallback_reason: Some(reason),
        };
    }

    if let Some(base) = user_base {
        return ResolvedPaths {
            config_path: base.join("config.toml"),
            log_dir: base.join("logs"),
            is_portable: false,
            fallback_reason: None,
        };
    }

    if is_dir_writable(exe_dir) {
        ResolvedPaths {
            config_path: exe_dir.join("config.toml"),
            log_dir: exe_dir.join("logs"),
            is_portable: false,
            fallback_reason: None,
        }
    } else {
        let temp_base = std::env::temp_dir().join("kinto-rs");
        ResolvedPaths {
            config_path: temp_base.join("config.toml"),
            log_dir: temp_base.join("logs"),
            is_portable: false,
            fallback_reason: Some(format!(
                "no user config directory set and '{}' is not writable; falling back to temp directory",
                exe_dir.display()
            )),
        }
    }
}

/// Parsed and validated global hotkeys.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct CompiledHotkeys {
    pub toggle: HotkeySpec,
    pub cycle_profile: HotkeySpec,
    pub unstick: HotkeySpec,
}

/// Immutable runtime configuration compiled for lock-free hot-path reads via `ArcSwap`.
#[derive(Clone, Debug)]
pub struct CompiledConfig {
    pub language: Locale,
    pub language_warning: Option<String>,
    pub tray_theme: TrayTheme,
    pub default_profile: KeyboardProfile,
    pub enabled: bool,
    pub ignore_external_injected: bool,
    pub menu_mask_vk: VkCode,
    pub switcher_idle_timeout_ms: u64,
    pub bypass_fullscreen: bool,
    pub on_remote_session: RemoteSessionMode,
    pub cycle_includes_paused: bool,
    pub features: FeatureFlags,
    pub hotkeys: CompiledHotkeys,
    pub mouse: MouseConfig,
    pub terminals: Vec<String>,
    pub editors: Vec<String>,
    pub browsers: Vec<String>,
    pub remote_bypass: Vec<String>,
    pub game_bypass: Vec<String>,
    pub ignored: Vec<String>,
    pub overrides: HashMap<String, AppCategory>,
    pub matcher: CompiledMatcher,
}

impl CompiledConfig {
    /// Parses and validates a TOML configuration string into a ready-to-use [`CompiledConfig`].
    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let raw: RawConfig = toml::from_str(input).map_err(|err| {
            let (line, column) = match err.span() {
                Some(span) => {
                    let (l, c) = offset_to_line_col(input, span.start);
                    (Some(l), Some(c))
                }
                None => (None, None),
            };
            ConfigError {
                line,
                column,
                field: None,
                message: err.message().to_string(),
            }
        })?;

        let menu_mask_vk = parse_vk_name(&raw.general.menu_mask_vk).ok_or_else(|| {
            ConfigError::validation(
                "general.menu_mask_vk",
                format!(
                    "invalid VK code or name '{}' (expected e.g. \"0xE8\")",
                    raw.general.menu_mask_vk
                ),
            )
        })?;

        let toggle = HotkeySpec::parse(&raw.hotkeys.toggle)
            .map_err(|m| ConfigError::validation("hotkeys.toggle", m))?;
        let cycle_profile = HotkeySpec::parse(&raw.hotkeys.cycle_profile)
            .map_err(|m| ConfigError::validation("hotkeys.cycle_profile", m))?;
        let unstick = HotkeySpec::parse(&raw.hotkeys.unstick)
            .map_err(|m| ConfigError::validation("hotkeys.unstick", m))?;

        let launcher_target = HotkeySpec::parse(&raw.features.launcher_target)
            .map_err(|m| ConfigError::validation("features.launcher_target", m))?;

        let terminals = normalize_exe_list("apps.terminals", &raw.apps.terminals)?;
        let editors = normalize_exe_list("apps.editors", &raw.apps.editors)?;
        let browsers = normalize_exe_list("apps.browsers", &raw.apps.browsers)?;
        let remote_bypass = normalize_exe_list("apps.remote_bypass", &raw.apps.remote_bypass)?;
        let game_bypass = normalize_exe_list("apps.game_bypass", &raw.apps.game_bypass)?;
        let ignored = normalize_exe_list("apps.ignored", &raw.apps.ignored)?;

        let mut overrides = HashMap::with_capacity(raw.apps.overrides.len());
        for (exe, cat_str) in &raw.apps.overrides {
            let norm_exe = validate_and_normalize_exe("apps.overrides", exe)?;
            let cat = parse_override_category(cat_str).ok_or_else(|| {
                ConfigError::validation(
                    format!("apps.overrides.{norm_exe}"),
                    format!(
                        "invalid category '{cat_str}' (expected: gui, terminal, editor, browser, bypass, remote_bypass, game_bypass, ignored)"
                    ),
                )
            })?;
            overrides.insert(norm_exe, cat);
        }

        let mut custom_specs = Vec::with_capacity(raw.custom_rules.len());
        for (idx, rule) in raw.custom_rules.iter().enumerate() {
            let prefix = format!("custom_rules[{idx}]");
            let profile = parse_rule_profile(&rule.profile).map_err(|m| {
                ConfigError::validation(format!("{prefix}.profile"), m)
            })?;
            let category = parse_rule_category(&rule.category).map_err(|m| {
                ConfigError::validation(format!("{prefix}.category"), m)
            })?;
            let (required_mods, trigger_vk) = parse_logical_hotkey(&rule.from)
                .map_err(|m| ConfigError::validation(format!("{prefix}.from"), m))?;
            if rule.to.is_empty() {
                return Err(ConfigError::validation(
                    format!("{prefix}.to"),
                    "custom rule 'to' list cannot be empty",
                ));
            }
            let mut steps = Vec::with_capacity(rule.to.len());
            for (step_idx, step_str) in rule.to.iter().enumerate() {
                let parsed = HotkeySpec::parse(step_str).map_err(|m| {
                    ConfigError::validation(format!("{prefix}.to[{step_idx}]"), m)
                })?;
                steps.push(KeyStep::new(parsed.mods, parsed.vk));
            }
            let action = RuleAction::from_steps(&steps)
                .map_err(|m| ConfigError::validation(format!("{prefix}.to"), m))?;

            custom_specs.push(CustomRuleSpec {
                profile,
                category,
                required_mods,
                trigger_vk,
                action,
            });
        }

        let (language, unknown_lang) = Locale::parse_with_fallback(&raw.general.language);
        let language_warning = if unknown_lang {
            Some(format!(
                "unknown general.language '{}' in config.toml; falling back to 'en'",
                raw.general.language
            ))
        } else {
            None
        };

        let tray_theme = TrayTheme::from_str(&raw.general.tray_theme).map_err(|message| {
            let (line, column) = find_key_line_col(input, "tray_theme")
                .map(|(l, c)| (Some(l), Some(c)))
                .unwrap_or((None, None));
            ConfigError {
                line,
                column,
                field: Some("general.tray_theme".to_string()),
                message,
            }
        })?;

        let matcher = CompiledMatcher::compile(&raw.features, launcher_target, &custom_specs);

        Ok(Self {
            language,
            language_warning,
            tray_theme,
            default_profile: raw.general.profile,
            enabled: raw.general.enabled,
            ignore_external_injected: raw.general.ignore_external_injected,
            menu_mask_vk,
            switcher_idle_timeout_ms: raw.general.switcher_idle_timeout_ms,
            bypass_fullscreen: raw.general.bypass_fullscreen,
            on_remote_session: raw.general.on_remote_session,
            cycle_includes_paused: raw.general.cycle_includes_paused,
            features: raw.features,
            hotkeys: CompiledHotkeys {
                toggle,
                cycle_profile,
                unstick,
            },
            mouse: raw.mouse,
            terminals,
            editors,
            browsers,
            remote_bypass,
            game_bypass,
            ignored,
            overrides,
            matcher,
        })
    }

    /// Classifies a foreground window into `(AppCategory, AppHint)`.
    ///
    /// Precedence order: `overrides` -> `ignored` -> `remote_bypass` -> `game_bypass` ->
    /// fullscreen check -> `terminals` -> `editors` -> `browsers` -> `Gui`.
    pub fn classify_app(
        &self,
        exe_lower: &str,
        class_name: &str,
        is_fullscreen: bool,
    ) -> (AppCategory, AppHint) {
        if let Some(&cat) = self.overrides.get(exe_lower) {
            let hint = match cat {
                AppCategory::Terminal => terminal_hint(exe_lower),
                AppCategory::Editor => editor_hint(exe_lower),
                AppCategory::Browser => browser_hint(exe_lower),
                AppCategory::Gui => gui_hint(exe_lower, class_name),
                _ => AppHint::None,
            };
            return (cat, hint);
        }

        if contains_exe(&self.ignored, exe_lower) {
            return (AppCategory::Ignored, AppHint::None);
        }
        if contains_exe(&self.remote_bypass, exe_lower) {
            return (AppCategory::RemoteBypass, AppHint::None);
        }
        if contains_exe(&self.game_bypass, exe_lower) {
            return (AppCategory::GameBypass, AppHint::None);
        }

        if is_fullscreen && self.bypass_fullscreen && !is_shell_or_explorer(exe_lower, class_name) {
            return (AppCategory::GameBypass, AppHint::None);
        }

        if contains_exe(&self.terminals, exe_lower) {
            return (AppCategory::Terminal, terminal_hint(exe_lower));
        }
        if contains_exe(&self.editors, exe_lower) {
            return (AppCategory::Editor, editor_hint(exe_lower));
        }
        if contains_exe(&self.browsers, exe_lower) {
            return (AppCategory::Browser, browser_hint(exe_lower));
        }

        (AppCategory::Gui, gui_hint(exe_lower, class_name))
    }

    /// Formats configured app lists and overrides for `--dump-apps`.
    pub fn describe_apps(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("terminals ({}): {}\n", self.terminals.len(), self.terminals.join(", ")));
        out.push_str(&format!("editors ({}): {}\n", self.editors.len(), self.editors.join(", ")));
        out.push_str(&format!("browsers ({}): {}\n", self.browsers.len(), self.browsers.join(", ")));
        out.push_str(&format!(
            "remote_bypass ({}): {}\n",
            self.remote_bypass.len(),
            self.remote_bypass.join(", ")
        ));
        out.push_str(&format!(
            "game_bypass ({}): {}\n",
            self.game_bypass.len(),
            self.game_bypass.join(", ")
        ));
        out.push_str(&format!("ignored ({}): {}\n", self.ignored.len(), self.ignored.join(", ")));

        let mut ov_keys: Vec<(&String, &AppCategory)> = self.overrides.iter().collect();
        ov_keys.sort_by(|a, b| a.0.cmp(b.0));
        out.push_str(&format!("overrides ({}):", ov_keys.len()));
        if ov_keys.is_empty() {
            out.push_str(" (none)\n");
        } else {
            out.push('\n');
            for (k, v) in ov_keys {
                out.push_str(&format!("  {k} = {v}\n"));
            }
        }
        out
    }
}

#[inline]
fn contains_exe(list: &[String], exe_lower: &str) -> bool {
    list.iter().any(|item| item == exe_lower)
}

#[inline]
fn is_shell_or_explorer(exe_lower: &str, class_name: &str) -> bool {
    matches!(
        exe_lower,
        "explorer.exe"
            | "shellexperiencehost.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "searchui.exe"
            | "lockapp.exe"
    ) || class_name.eq_ignore_ascii_case("Shell_TrayWnd")
        || class_name.eq_ignore_ascii_case("Progman")
        || class_name.eq_ignore_ascii_case("WorkerW")
}

#[inline]
fn terminal_hint(exe_lower: &str) -> AppHint {
    match exe_lower {
        "wt.exe"
        | "windowsterminal.exe"
        | "ubuntu.exe"
        | "ubuntu2004.exe"
        | "hyper.exe"
        | "terminus.exe"
        | "alacritty.exe"
        | "wezterm-gui.exe"
        | "kitty.exe"
        | "pwsh.exe"
        | "powershell.exe"
        // Linux WM_CLASS / binary names
        | "gnome-terminal-server"
        | "gnome-terminal"
        | "konsole"
        | "kitty"
        | "alacritty"
        | "wezterm"
        | "wezterm-gui"
        | "org.wezfurlong.wezterm"
        | "foot"
        | "tilix"
        | "xfce4-terminal"
        | "xterm"
        | "urxvt"
        | "rxvt-unicode"
        | "ghostty"
        | "com.mitchellh.ghostty"
        | "terminator"
        | "st"
        | "hyper"
        | "tabby"
        | "warp"
        | "dev.warp.warp"
        | "rio" => AppHint::PosixTerminal,
        "conemu.exe" | "conemu64.exe" => AppHint::ConEmu,
        "cmd.exe" | "box.exe" => AppHint::Cmd,
        "mintty.exe" => AppHint::Mintty,
        _ => AppHint::None,
    }
}

#[inline]
fn editor_hint(exe_lower: &str) -> AppHint {
    match exe_lower {
        "code.exe"
        | "vscodium.exe"
        | "cursor.exe"
        | "windsurf.exe"
        | "code"
        | "code-oss"
        | "codium"
        | "vscodium"
        | "cursor"
        | "windsurf" => AppHint::VsCode,
        "sublime_text.exe" | "sublime_text" | "subl" => AppHint::Sublime,
        "idea.exe" | "idea64.exe" | "jetbrains-idea" | "jetbrains-idea-ce" => AppHint::IntelliJ,
        _ => AppHint::None,
    }
}

#[inline]
fn browser_hint(exe_lower: &str) -> AppHint {
    match exe_lower {
        "firefox.exe" | "firefox" | "firefox-esr" | "librewolf" | "zen" => AppHint::Firefox,
        "opera.exe" | "opera" => AppHint::Opera,
        "chrome.exe"
        | "msedge.exe"
        | "brave.exe"
        | "vivaldi.exe"
        | "arc.exe"
        | "google-chrome"
        | "chromium"
        | "chromium-browser"
        | "brave-browser"
        | "microsoft-edge"
        | "vivaldi-stable"
        | "vivaldi" => AppHint::Chromium,
        _ => AppHint::None,
    }
}

#[inline]
fn gui_hint(exe_lower: &str, class_name: &str) -> AppHint {
    if exe_lower == "explorer.exe" && class_name.eq_ignore_ascii_case("CabinetWClass") {
        AppHint::Explorer
    } else {
        AppHint::None
    }
}

fn validate_and_normalize_exe(field: &str, raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::validation(
            field,
            "executable name cannot be empty",
        ));
    }
    if trimmed.contains('\\') || trimmed.contains('/') || trimmed.contains(':') {
        return Err(ConfigError::validation(
            field,
            format!(
                "invalid executable name '{trimmed}': must be a basename only (no '\\', '/', or ':')"
            ),
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn normalize_exe_list(field: &str, raw: &[String]) -> Result<Vec<String>, ConfigError> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        out.push(validate_and_normalize_exe(field, entry)?);
    }
    Ok(out)
}

fn parse_override_category(raw: &str) -> Option<AppCategory> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gui" => Some(AppCategory::Gui),
        "terminal" => Some(AppCategory::Terminal),
        "editor" => Some(AppCategory::Editor),
        "browser" => Some(AppCategory::Browser),
        "bypass" | "remote_bypass" => Some(AppCategory::RemoteBypass),
        "game_bypass" => Some(AppCategory::GameBypass),
        "ignored" => Some(AppCategory::Ignored),
        _ => None,
    }
}

fn parse_rule_profile(raw: &str) -> Result<Option<KeyboardProfile>, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "any" || lower == "*" {
        return Ok(None);
    }
    KeyboardProfile::from_str(&lower).map(Some)
}

fn parse_rule_category(raw: &str) -> Result<Option<AppCategory>, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "any" | "*" => Ok(None),
        "gui" => Ok(Some(AppCategory::Gui)),
        "terminal" => Ok(Some(AppCategory::Terminal)),
        "editor" => Ok(Some(AppCategory::Editor)),
        "browser" => Ok(Some(AppCategory::Browser)),
        other => Err(format!(
            "invalid custom rule category '{other}' (expected: any, gui, terminal, editor, browser)"
        )),
    }
}

fn offset_to_line_col(input: &str, offset: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for (idx, ch) in input.char_indices() {
        if idx >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else if ch != '\r' {
            col += 1;
        }
    }
    (line, col)
}

fn find_key_line_col(input: &str, key: &str) -> Option<(usize, usize)> {
    for (idx, line) in input.lines().enumerate() {
        let trimmed_start = line.trim_start();
        if trimmed_start.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed_start.strip_prefix(key) {
            if rest.trim_start().starts_with('=') {
                let col = line.len().saturating_sub(trimmed_start.len()) + 1;
                return Some((idx + 1, col));
            }
        }
    }
    None
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawConfig {
    general: RawGeneral,
    features: FeatureFlags,
    hotkeys: RawHotkeys,
    mouse: MouseConfig,
    apps: RawApps,
    custom_rules: Vec<RawCustomRule>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
struct RawGeneral {
    language: String,
    tray_theme: String,
    profile: KeyboardProfile,
    enabled: bool,
    ignore_external_injected: bool,
    menu_mask_vk: String,
    switcher_idle_timeout_ms: u64,
    bypass_fullscreen: bool,
    on_remote_session: RemoteSessionMode,
    cycle_includes_paused: bool,
}

impl Default for RawGeneral {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            tray_theme: "auto".to_string(),
            profile: KeyboardProfile::Windows,
            enabled: true,
            ignore_external_injected: false,
            menu_mask_vk: format!("0x{:02X}", vk::DEFAULT_MENU_MASK),
            switcher_idle_timeout_ms: 4000,
            bypass_fullscreen: true,
            on_remote_session: RemoteSessionMode::Keep,
            cycle_includes_paused: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
struct RawHotkeys {
    toggle: String,
    cycle_profile: String,
    unstick: String,
}

impl Default for RawHotkeys {
    fn default() -> Self {
        Self {
            toggle: "Ctrl+Alt+Shift+K".to_string(),
            cycle_profile: "Ctrl+Alt+Shift+P".to_string(),
            unstick: "Ctrl+Alt+Shift+U".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawApps {
    terminals: Vec<String>,
    editors: Vec<String>,
    browsers: Vec<String>,
    remote_bypass: Vec<String>,
    game_bypass: Vec<String>,
    ignored: Vec<String>,
    overrides: HashMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RawCustomRule {
    profile: String,
    category: String,
    from: String,
    to: Vec<String>,
    #[allow(dead_code)]
    description: String,
}
