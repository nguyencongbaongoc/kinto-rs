//! Static zero-allocation localization tables for `kinto-rs`.
//!
//! Supported locales:
//! - `en` (default): English
//! - `vi`: Tiếng Việt
//! - `zh-CN`: 简体中文

use std::fmt;

/// Supported UI & CLI locales.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum Locale {
    #[default]
    En = 0,
    Vi = 1,
    ZhCn = 2,
}

impl Locale {
    pub const ALL: [Self; 3] = [Self::En, Self::Vi, Self::ZhCn];

    #[inline]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::En),
            1 => Some(Self::Vi),
            2 => Some(Self::ZhCn),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Vi => "vi",
            Self::ZhCn => "zh-CN",
        }
    }

    #[inline]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Vi => "Tiếng Việt",
            Self::ZhCn => "简体中文",
        }
    }

    /// Parses a locale code or alias. Unknown non-empty values fall back to
    /// [`Locale::En`] and return `true` as the second tuple element so callers
    /// can emit a non-fatal warning.
    pub fn parse_with_fallback(raw: &str) -> (Self, bool) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return (Self::En, false);
        }
        match Self::parse_strict(trimmed) {
            Ok(locale) => (locale, false),
            Err(_) => (Self::En, true),
        }
    }

    /// Strict locale parser used by CLI `--lang` and IPC `lang` commands.
    pub fn parse_strict(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en_us" | "en-gb" | "en_gb" | "english" => Ok(Self::En),
            "vi" | "vi-vn" | "vi_vn" | "vietnamese" | "tieng-viet" => Ok(Self::Vi),
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh_hans" | "chinese" | "cn" => Ok(Self::ZhCn),
            other => Err(format!(
                "unknown language '{other}' (expected: en, vi, zh-CN)"
            )),
        }
    }

    #[inline]
    pub const fn strings(self) -> &'static Strings {
        match self {
            Self::En => &EN_STRINGS,
            Self::Vi => &VI_STRINGS,
            Self::ZhCn => &ZH_CN_STRINGS,
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_code())
    }
}

/// Static string bundle for one locale (zero heap allocations for lookups).
#[derive(Copy, Clone, Debug)]
pub struct Strings {
    pub status_active: &'static str,
    pub status_paused: &'static str,
    pub status_bypass: &'static str,
    pub status_no_active_app: &'static str,
    pub rdp_badge: &'static str,
    pub tooltip_paused: &'static str,
    pub tooltip_bypass: &'static str,

    pub menu_toggle: &'static str,
    pub menu_unstick: &'static str,
    pub menu_physical_keyboard: &'static str,
    pub menu_profile_windows: &'static str,
    pub menu_profile_apple: &'static str,
    pub menu_profile_chromebook: &'static str,
    pub menu_language: &'static str,
    pub menu_current_app_prefix: &'static str,
    pub menu_current_app_suffix: &'static str,
    pub menu_current_app_none: &'static str,
    pub menu_add_to_terminals: &'static str,
    pub menu_add_to_bypass: &'static str,
    pub menu_remove_override: &'static str,
    pub menu_open_config: &'static str,
    pub menu_reload_config: &'static str,
    pub menu_open_log: &'static str,
    pub menu_autostart: &'static str,
    pub menu_about: &'static str,
    pub menu_exit: &'static str,

    pub about_title: &'static str,
    pub about_mode: &'static str,
    pub mode_portable: &'static str,
    pub mode_appdata: &'static str,
    pub mode_xdg: &'static str,
    pub about_config: &'static str,
    pub about_log: &'static str,
    pub about_language: &'static str,

    pub config_error_title: &'static str,
    pub config_invalid_fallback: &'static str,
    pub autostart_error_title: &'static str,
    pub autostart_installed: &'static str,
    pub autostart_removed: &'static str,
    pub language_updated: &'static str,

    pub cli_help_body: &'static str,
    pub cli_already_running: &'static str,
    pub cli_autostart_installed: &'static str,
    pub cli_autostart_not_installed: &'static str,
    pub cli_unknown_option_prefix: &'static str,
    pub cli_run_help_hint: &'static str,
}

/// Separated menu label and optional shortcut string (never embeds `\t` or `\n`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuEntry {
    pub label: &'static str,
    pub shortcut: Option<String>,
}

impl MenuEntry {
    pub fn new(label: &'static str, shortcut: Option<String>) -> Self {
        Self { label, shortcut }
    }

    /// Formats for native Win32 `TrackPopupMenuEx` (`"{label}\t{shortcut}"`).
    pub fn format_win32_tab(&self) -> String {
        match &self.shortcut {
            Some(sc) if !sc.is_empty() => format!("{}\t{sc}", self.label),
            _ => self.label.to_string(),
        }
    }

    /// Formats for Linux `ksni` / DBusMenu (`"{label} ({shortcut})"`).
    pub fn format_paren(&self) -> String {
        match &self.shortcut {
            Some(sc) if !sc.is_empty() => format!("{} ({sc})", self.label),
            _ => self.label.to_string(),
        }
    }
}

impl Strings {
    pub fn format_current_app(&self, app: &str) -> String {
        format!(
            "{}{app}{}",
            self.menu_current_app_prefix, self.menu_current_app_suffix
        )
    }

    pub fn toggle_entry(&self, shortcut: String) -> MenuEntry {
        MenuEntry::new(self.menu_toggle, Some(shortcut))
    }

    pub fn unstick_entry(&self, shortcut: String) -> MenuEntry {
        MenuEntry::new(self.menu_unstick, Some(shortcut))
    }
}

pub const EN_STRINGS: Strings = Strings {
    status_active: "Active",
    status_paused: "Paused",
    status_bypass: "Bypass",
    status_no_active_app: "No Active App",
    rdp_badge: "[RDP]",
    tooltip_paused: "Paused",
    tooltip_bypass: "Bypass",

    menu_toggle: "Enabled",
    menu_unstick: "Release Stuck Modifiers",
    menu_physical_keyboard: "Physical Keyboard",
    menu_profile_windows: "Windows",
    menu_profile_apple: "Apple / Mac",
    menu_profile_chromebook: "Chromebook",
    menu_language: "Language (EN)",
    menu_current_app_prefix: "Current App (",
    menu_current_app_suffix: ")",
    menu_current_app_none: "Current App (None)",
    menu_add_to_terminals: "Add to Terminals",
    menu_add_to_bypass: "Add to Bypass",
    menu_remove_override: "Remove Override",
    menu_open_config: "Open Config File",
    menu_reload_config: "Reload Config",
    menu_open_log: "Open Log File",
    menu_autostart: "Start at Login",
    menu_about: "About & Config Path",
    menu_exit: "Exit",

    about_title: "About kinto-rs",
    about_mode: "Mode",
    mode_portable: "Portable",
    mode_appdata: "AppData",
    mode_xdg: "XDG Config",
    about_config: "Config",
    about_log: "Log",
    about_language: "Language",

    config_error_title: "kinto-rs config error",
    config_invalid_fallback: "Invalid config.toml (keeping previous config)",
    autostart_error_title: "kinto-rs autostart error",
    autostart_installed: "Autostart enabled",
    autostart_removed: "Autostart disabled",
    language_updated: "Language updated",

    cli_help_body: "Pure Rust Mac-style key remapper for Windows 10/11 & Linux\n\
\n\
USAGE:\n\
  kinto-rs [OPTION]\n\
\n\
OPTIONS:\n\
  (none)                              Run in background with System Tray\n\
  --trace-keys                        Run with diagnostic key tracing in log\n\
  --lang <en|vi|zh-cn>                Set display language (or override CLI output)\n\
  --check                             Validate embedded defaults & resolved config\n\
  --validate <path>                   Validate a TOML config file and exit\n\
  --print-default-config              Print embedded default.toml to stdout\n\
  --status                            Query running instance status via IPC\n\
  --pause                             Pause running instance via IPC\n\
  --resume                            Resume running instance via IPC\n\
  --toggle                            Toggle enabled state of running instance\n\
  --reload                            Reload config.toml in running instance\n\
  --unstick                           Release all stuck virtual modifiers\n\
  --profile <windows|apple|chromebook>\n\
                                      Switch active keyboard profile via IPC\n\
  --install-autostart                 Install login autostart (Task Scheduler / systemd --user)\n\
  --uninstall-autostart               Remove login autostart\n\
  --autostart-status                  Query login autostart status\n\
  --dump-apps                         Show app lists, overrides, and active window info\n\
  --version                           Print version and exit\n\
  --help                              Print this help and exit",
    cli_already_running: "kinto-rs is already running.",
    cli_autostart_installed: "installed",
    cli_autostart_not_installed: "not installed",
    cli_unknown_option_prefix: "Unknown option:",
    cli_run_help_hint: "Run with --help for usage.",
};

pub const VI_STRINGS: Strings = Strings {
    status_active: "Đang bật",
    status_paused: "Tạm dừng",
    status_bypass: "Bỏ qua",
    status_no_active_app: "Chưa có ứng dụng",
    rdp_badge: "[RDP]",
    tooltip_paused: "Tạm dừng",
    tooltip_bypass: "Bỏ qua",

    menu_toggle: "Đang bật",
    menu_unstick: "Nhả phím kẹt",
    menu_physical_keyboard: "Bàn phím vật lý",
    menu_profile_windows: "Windows",
    menu_profile_apple: "Apple / Mac",
    menu_profile_chromebook: "Chromebook",
    menu_language: "Ngôn ngữ (VI)",
    menu_current_app_prefix: "Ứng dụng hiện tại (",
    menu_current_app_suffix: ")",
    menu_current_app_none: "Ứng dụng hiện tại (Trống)",
    menu_add_to_terminals: "Thêm vào Terminals",
    menu_add_to_bypass: "Thêm vào Bypass",
    menu_remove_override: "Xóa ghi đè riêng",
    menu_open_config: "Mở tệp cấu hình",
    menu_reload_config: "Tải lại cấu hình",
    menu_open_log: "Mở tệp nhật ký",
    menu_autostart: "Khởi động cùng hệ thống",
    menu_about: "Thông tin & đường dẫn",
    menu_exit: "Thoát",

    about_title: "Thông tin kinto-rs",
    about_mode: "Chế độ",
    mode_portable: "Portable",
    mode_appdata: "AppData",
    mode_xdg: "XDG Config",
    about_config: "Cấu hình",
    about_log: "Nhật ký",
    about_language: "Ngôn ngữ",

    config_error_title: "Lỗi cấu hình kinto-rs",
    config_invalid_fallback: "config.toml không hợp lệ (giữ cấu hình cũ)",
    autostart_error_title: "Lỗi khởi động cùng hệ thống",
    autostart_installed: "Đã bật khởi động cùng hệ thống",
    autostart_removed: "Đã tắt khởi động cùng hệ thống",
    language_updated: "Đã cập nhật ngôn ngữ",

    cli_help_body: "Trình remap phím tắt kiểu macOS viết bằng Rust thuần cho Windows 10/11 & Linux\n\
\n\
CÁCH DÙNG:\n\
  kinto-rs [TÙY CHỌN]\n\
\n\
TÙY CHỌN:\n\
  (không tham số)                     Chạy nền với biểu tượng khay hệ thống\n\
  --trace-keys                        Bật ghi log chẩn đoán phím\n\
  --lang <en|vi|zh-cn>                Đổi ngôn ngữ hiển thị (hoặc ghi đè tạm khi dùng CLI)\n\
  --check                             Kiểm tra cấu hình mặc định & cấu hình đang dùng\n\
  --validate <path>                   Kiểm tra tệp TOML cấu hình và thoát\n\
  --print-default-config              In default.toml mặc định ra stdout\n\
  --status                            Xem trạng thái tiến trình đang chạy qua IPC\n\
  --pause                             Tạm dừng tiến trình đang chạy qua IPC\n\
  --resume                            Tiếp tục tiến trình đang chạy qua IPC\n\
  --toggle                            Bật/tắt tiến trình đang chạy\n\
  --reload                            Tải lại config.toml trong tiến trình đang chạy\n\
  --unstick                           Nhả toàn bộ phím modifier ảo bị kẹt\n\
  --profile <windows|apple|chromebook>\n\
                                      Chuyển profile bàn phím qua IPC\n\
  --install-autostart                 Cài đặt tự khởi động (Task Scheduler / systemd --user)\n\
  --uninstall-autostart               Gỡ bỏ tự khởi động\n\
  --autostart-status                  Kiểm tra trạng thái tự khởi động\n\
  --dump-apps                         Hiển thị danh sách app, override và cửa sổ hiện tại\n\
  --version                           In phiên bản và thoát\n\
  --help                              In hướng dẫn này và thoát",
    cli_already_running: "kinto-rs đang chạy rồi.",
    cli_autostart_installed: "đã cài đặt",
    cli_autostart_not_installed: "chưa cài đặt",
    cli_unknown_option_prefix: "Tùy chọn không hợp lệ:",
    cli_run_help_hint: "Chạy với --help để xem hướng dẫn.",
};

pub const ZH_CN_STRINGS: Strings = Strings {
    status_active: "运行中",
    status_paused: "已暂停",
    status_bypass: "已绕过",
    status_no_active_app: "无活动应用",
    rdp_badge: "[RDP]",
    tooltip_paused: "已暂停",
    tooltip_bypass: "已绕过",

    menu_toggle: "已启用",
    menu_unstick: "释放卡住的修饰键",
    menu_physical_keyboard: "物理键盘",
    menu_profile_windows: "Windows",
    menu_profile_apple: "Apple / Mac",
    menu_profile_chromebook: "Chromebook",
    menu_language: "语言 (ZH)",
    menu_current_app_prefix: "当前应用 (",
    menu_current_app_suffix: ")",
    menu_current_app_none: "当前应用 (无)",
    menu_add_to_terminals: "添加到终端列表",
    menu_add_to_bypass: "添加到绕过列表",
    menu_remove_override: "移除应用覆盖",
    menu_open_config: "打开配置文件",
    menu_reload_config: "重新加载配置",
    menu_open_log: "打开日志文件",
    menu_autostart: "开机自启动",
    menu_about: "关于与配置路径",
    menu_exit: "退出",

    about_title: "关于 kinto-rs",
    about_mode: "模式",
    mode_portable: "便携模式",
    mode_appdata: "AppData",
    mode_xdg: "XDG 配置",
    about_config: "配置文件",
    about_log: "日志",
    about_language: "语言",

    config_error_title: "kinto-rs 配置错误",
    config_invalid_fallback: "config.toml 无效（保留先前配置）",
    autostart_error_title: "kinto-rs 自启动错误",
    autostart_installed: "已启用开机自启动",
    autostart_removed: "已禁用开机自启动",
    language_updated: "语言已更新",

    cli_help_body: "适用于 Windows 10/11 与 Linux 的纯 Rust macOS 风格快捷键重映射工具\n\
\n\
用法:\n\
  kinto-rs [选项]\n\
\n\
选项:\n\
  (无参数)                            在后台运行并显示系统托盘图标\n\
  --trace-keys                        在日志中启用按键诊断跟踪\n\
  --lang <en|vi|zh-cn>                设置显示语言（或临时覆盖 CLI 输出语言）\n\
  --check                             校验内置默认配置与当前解析的配置\n\
  --validate <path>                   校验指定 TOML 配置文件并退出\n\
  --print-default-config              将内置 default.toml 输出到 stdout\n\
  --status                            通过 IPC 查询运行中实例状态\n\
  --pause                             通过 IPC 暂停运行中实例\n\
  --resume                            通过 IPC 恢复运行中实例\n\
  --toggle                            切换运行中实例的启用状态\n\
  --reload                            通过 IPC 重新加载 config.toml\n\
  --unstick                           释放所有卡住的虚拟修饰键\n\
  --profile <windows|apple|chromebook>\n\
                                      通过 IPC 切换物理键盘配置文件\n\
  --install-autostart                 安装登录自启动（Task Scheduler / systemd --user）\n\
  --uninstall-autostart               卸载登录自启动\n\
  --autostart-status                  查询登录自启动状态\n\
  --dump-apps                         显示应用列表、覆盖项和当前活动窗口信息\n\
  --version                           显示版本号并退出\n\
  --help                              显示此帮助信息并退出",
    cli_already_running: "kinto-rs 已在运行。",
    cli_autostart_installed: "已安装",
    cli_autostart_not_installed: "未安装",
    cli_unknown_option_prefix: "未知选项:",
    cli_run_help_hint: "运行 --help 查看用法。",
};
