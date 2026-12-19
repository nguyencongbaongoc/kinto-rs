//! Win32 system tray icon, global hotkeys, Explorer restart recovery, and context menu.

use std::cell::RefCell;
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kinto_core::i18n::Locale;
use kinto_core::types::{AppCategory, EngineCommand, HotkeySpec, KeyboardProfile, ModMask, TrayTheme};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR,
    NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, LoadImageW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenuEx,
    TranslateMessage, CREATESTRUCTW, GWLP_USERDATA, HICON, IMAGE_ICON, LR_DEFAULTCOLOR,
    MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY,
    WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPED,
};

use crate::config_common;
use crate::logging;
use crate::runtime::AppRuntime;
use super::popup::{self, PopupHeader, PopupItem, PopupModel, StatusDot};
use super::{
    autostart, post_to_hook, post_to_tray, power, WM_KINTO_COMMAND, WM_KINTO_CONFIG_ERROR,
    WM_KINTO_CONFIG_RELOADED, WM_KINTO_CONTEXT_SYNC, WM_KINTO_IPC_ACTION, WM_KINTO_STATE_CHANGED,
    WM_KINTO_TRAY,
};

const TRAY_ICON_UID: u32 = 1;

// Resource IDs embedded by build.rs
const IDI_APP: usize = 1;
const IDI_TRAY_GUI: usize = 2;
const IDI_TRAY_TERMINAL: usize = 3;
const IDI_TRAY_PAUSED: usize = 4;

// Global hotkey IDs
const HOTKEY_ID_TOGGLE: i32 = 1;
const HOTKEY_ID_CYCLE: i32 = 2;
const HOTKEY_ID_UNSTICK: i32 = 3;

// Context menu command IDs
const CMD_STATUS: u32 = 100;
const CMD_TOGGLE: u32 = 101;
const CMD_UNSTICK: u32 = 102;
const CMD_PROFILE_WINDOWS: u32 = 110;
const CMD_PROFILE_APPLE: u32 = 111;
const CMD_PROFILE_CHROMEBOOK: u32 = 112;
const CMD_LANG_EN: u32 = 115;
const CMD_LANG_VI: u32 = 116;
const CMD_LANG_ZH_CN: u32 = 117;
const CMD_OVERRIDE_TERMINAL: u32 = 120;
const CMD_OVERRIDE_IGNORED: u32 = 121;
const CMD_OVERRIDE_REMOVE: u32 = 122;
const CMD_OPEN_CONFIG: u32 = 130;
const CMD_RELOAD_CONFIG: u32 = 131;
const CMD_OPEN_LOG: u32 = 132;
const CMD_AUTOSTART: u32 = 140;
const CMD_ABOUT: u32 = 150;
const CMD_EXIT: u32 = 160;

/// Host callbacks invoked on the tray UI thread.
pub struct TrayCallbacks {
    pub on_config_reloaded: Box<dyn FnMut()>,
    pub on_unstick: Box<dyn FnMut()>,
    pub on_command: Box<dyn FnMut(EngineCommand)>,
    pub on_ipc_action: Box<dyn FnMut(usize, isize)>,
}

struct TrayIcons {
    gui: HICON,
    terminal: HICON,
    paused: HICON,
}

impl TrayIcons {
    fn load(hinst: HINSTANCE) -> Self {
        let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

        let load_one = |id: usize| -> HICON {
            // SAFETY: Resource IDs 1..=4 are embedded as RT_ICON by build.rs.
            let icon = unsafe { LoadImageW(hinst, id as *const u16, IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR) };
            icon as HICON
        };

        let mut gui = load_one(IDI_TRAY_GUI);
        if gui.is_null() {
            gui = load_one(IDI_APP);
        }
        let mut terminal = load_one(IDI_TRAY_TERMINAL);
        if terminal.is_null() {
            terminal = gui;
        }
        let mut paused = load_one(IDI_TRAY_PAUSED);
        if paused.is_null() {
            paused = gui;
        }
        Self {
            gui,
            terminal,
            paused,
        }
    }

    fn destroy(&mut self) {
        let gui = self.gui;
        let term = self.terminal;
        let paused = self.paused;
        unsafe {
            if !gui.is_null() {
                DestroyIcon(gui);
            }
            if !term.is_null() && term != gui {
                DestroyIcon(term);
            }
            if !paused.is_null() && paused != gui && paused != term {
                DestroyIcon(paused);
            }
        }
        self.gui = null_mut();
        self.terminal = null_mut();
        self.paused = null_mut();
    }
}

struct TrayState {
    runtime: Arc<AppRuntime>,
    callbacks: TrayCallbacks,
    icons: TrayIcons,
    taskbar_created_msg: u32,
    hwnd: HWND,
    icon_added: bool,
}

static POPUP_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Copies UTF-8 text into a fixed UTF-16 buffer without splitting surrogate pairs,
/// always leaving room for a trailing null terminator.
fn copy_utf16_trunc(dst: &mut [u16], text: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let max_units = dst.len() - 1;
    let mut pos = 0usize;
    for ch in text.chars() {
        let needed = ch.len_utf16();
        if pos + needed > max_units {
            break;
        }
        let mut enc = [0u16; 2];
        let written = ch.encode_utf16(&mut enc);
        dst[pos..pos + written.len()].copy_from_slice(written);
        pos += written.len();
    }
    dst[pos] = 0;
}

fn mods_to_win32(mods: ModMask) -> u32 {
    let mut flags = MOD_NOREPEAT;
    if mods.has_ctrl() {
        flags |= MOD_CONTROL;
    }
    if mods.has_alt() {
        flags |= MOD_ALT;
    }
    if mods.has_shift() {
        flags |= MOD_SHIFT;
    }
    if mods.has_win() {
        flags |= MOD_WIN;
    }
    flags
}

fn register_hotkeys(hwnd: HWND, runtime: &AppRuntime) {
    unregister_hotkeys(hwnd);
    let cfg = runtime.config.load();
    let specs: [(i32, &str, &HotkeySpec); 3] = [
        (HOTKEY_ID_TOGGLE, "toggle", &cfg.hotkeys.toggle),
        (HOTKEY_ID_CYCLE, "cycle_profile", &cfg.hotkeys.cycle_profile),
        (HOTKEY_ID_UNSTICK, "unstick", &cfg.hotkeys.unstick),
    ];

    for (id, label, spec) in specs {
        let ok = unsafe { RegisterHotKey(hwnd, id, mods_to_win32(spec.mods), spec.vk as u32) };
        if ok == 0 {
            logging::warn(&format!(
                "Failed to register global hotkey '{label}' ({})",
                spec.format_display()
            ));
        }
    }
}

fn unregister_hotkeys(hwnd: HWND) {
    unsafe {
        UnregisterHotKey(hwnd, HOTKEY_ID_TOGGLE);
        UnregisterHotKey(hwnd, HOTKEY_ID_CYCLE);
        UnregisterHotKey(hwnd, HOTKEY_ID_UNSTICK);
    }
}

fn pick_icon(runtime: &AppRuntime, icons: &TrayIcons) -> HICON {
    let ctx = runtime.load_context();
    if !runtime.effective_enabled() || ctx.category.is_bypass() {
        icons.paused
    } else if ctx.category == AppCategory::Terminal {
        icons.terminal
    } else {
        icons.gui
    }
}

fn current_app_exe(runtime: &AppRuntime) -> String {
    runtime
        .current_app
        .lock()
        .ok()
        .map(|s| s.exe_name.clone())
        .unwrap_or_default()
}

fn format_tooltip(runtime: &AppRuntime) -> String {
    let ctx = runtime.load_context();
    let profile = runtime.effective_profile().display_name();
    let s = runtime.effective_locale().strings();
    let exe = current_app_exe(runtime);

    let mut tip = if !runtime.effective_enabled() {
        format!("kinto-rs · {} · {profile}", s.tooltip_paused)
    } else if ctx.category.is_bypass() {
        format!("kinto-rs · {} · {profile}", s.tooltip_bypass)
    } else {
        format!("kinto-rs · {profile} · {}", ctx.category.as_str())
    };

    if !exe.is_empty() {
        tip.push_str(" · ");
        tip.push_str(&exe);
    }
    if ctx.is_remote_session {
        tip.push(' ');
        tip.push_str(s.rdp_badge);
    }
    tip
}

fn build_nid(hwnd: HWND, flags: u32, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = flags;
    nid.uCallbackMessage = WM_KINTO_TRAY;
    nid.hIcon = icon;
    copy_utf16_trunc(&mut nid.szTip, tip);
    nid
}

fn add_or_update_tray_icon(state: &mut TrayState, force_add: bool) {
    if state.hwnd.is_null() {
        return;
    }
    let icon = pick_icon(&state.runtime, &state.icons);
    let tip = format_tooltip(&state.runtime);
    let nid = build_nid(state.hwnd, NIF_ICON | NIF_MESSAGE | NIF_TIP, icon, &tip);

    if force_add || !state.icon_added {
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        state.icon_added = ok != 0;
    } else {
        let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        if ok == 0 {
            let readd = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
            state.icon_added = readd != 0;
        }
    }
}

fn remove_tray_icon(state: &mut TrayState) {
    if !state.icon_added || state.hwnd.is_null() {
        return;
    }
    let nid = build_nid(state.hwnd, 0, null_mut(), "");
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
    state.icon_added = false;
}

/// Shows a Windows toast/balloon notification attached to the tray icon.
pub fn show_balloon(hwnd: HWND, title: &str, body: &str, info_flags: u32) {
    if hwnd.is_null() {
        return;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = info_flags;
    copy_utf16_trunc(&mut nid.szInfoTitle, title);
    copy_utf16_trunc(&mut nid.szInfo, body);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn shell_open(target: &str) {
    let verb = to_wide("open");
    let path = to_wide(target);
    unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

fn append_str(menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU, flags: u32, id: usize, label: &str) {
    let wide = to_wide(label);
    unsafe {
        AppendMenuW(menu, flags, id, wide.as_ptr());
    }
}

fn toggle_enabled(runtime: &AppRuntime) {
    let prev = runtime.enabled.load(Ordering::Relaxed);
    let next = !prev;
    runtime.enabled.store(next, Ordering::Relaxed);
    post_to_hook(runtime, WM_KINTO_CONTEXT_SYNC);
    post_to_tray(runtime, WM_KINTO_STATE_CHANGED, 0, 0);
    logging::info(if next {
        "kinto-rs enabled"
    } else {
        "kinto-rs paused"
    });
}

fn cycle_profile(runtime: &AppRuntime) {
    let cfg = runtime.config.load();
    let enabled = runtime.enabled.load(Ordering::Relaxed);
    let cur = runtime.effective_profile();

    if cfg.cycle_includes_paused {
        if !enabled {
            runtime.enabled.store(true, Ordering::Relaxed);
            runtime
                .profile_override
                .store(KeyboardProfile::Windows as u8, Ordering::Relaxed);
        } else if cur == KeyboardProfile::Chromebook {
            runtime.enabled.store(false, Ordering::Relaxed);
        } else {
            runtime
                .profile_override
                .store(cur.next_profile() as u8, Ordering::Relaxed);
        }
    } else {
        let next = cur.next_profile();
        runtime.profile_override.store(next as u8, Ordering::Relaxed);
        if !enabled {
            runtime.enabled.store(true, Ordering::Relaxed);
        }
    }

    post_to_hook(runtime, WM_KINTO_CONTEXT_SYNC);
    post_to_tray(runtime, WM_KINTO_STATE_CHANGED, 0, 0);
}

fn build_popup_model(runtime: &AppRuntime) -> PopupModel {
    let cfg = runtime.config.load();
    let ctx = runtime.load_context();
    let enabled = runtime.enabled.load(Ordering::Relaxed);
    let eff_enabled = runtime.effective_enabled();
    let profile = runtime.effective_profile();
    let exe = current_app_exe(runtime);
    let last_user_app = runtime
        .last_user_app
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let locale = runtime.effective_locale();
    let s = locale.strings();
    let installed = autostart::is_installed();

    let (dot, state_word) = if !eff_enabled {
        (StatusDot::Warning, s.status_paused)
    } else if ctx.category.is_bypass() {
        (StatusDot::Warning, s.status_bypass)
    } else if ctx.category == AppCategory::Terminal {
        (StatusDot::ActiveTerminal, s.status_active)
    } else if ctx.is_remote_session {
        (StatusDot::Warning, s.status_active)
    } else {
        (StatusDot::ActiveGui, s.status_active)
    };

    let mut primary = format!(
        "{state_word} · {} · {}",
        ctx.category.as_str(),
        profile.display_name()
    );
    if ctx.is_remote_session {
        primary.push(' ');
        primary.push_str(s.rdp_badge);
    }
    let secondary = if !exe.is_empty() {
        exe
    } else if let Some(ref last) = last_user_app {
        last.clone()
    } else {
        s.status_no_active_app.to_string()
    };

    let toggle_entry = s.toggle_entry(cfg.hotkeys.toggle.format_display());
    let unstick_entry = s.unstick_entry(cfg.hotkeys.unstick.format_display());

    let app_item = match last_user_app {
        Some(ref app_exe) => {
            let explicit_ov = cfg.overrides.get(app_exe).copied();
            let has_override = explicit_ov.is_some();
            let already_terminal = matches!(explicit_ov, Some(AppCategory::Terminal))
                || (!has_override && cfg.terminals.iter().any(|x| x == app_exe));
            let already_bypass = matches!(
                explicit_ov,
                Some(AppCategory::Ignored | AppCategory::RemoteBypass | AppCategory::GameBypass)
            ) || (!has_override
                && (cfg.ignored.iter().any(|x| x == app_exe)
                    || cfg.remote_bypass.iter().any(|x| x == app_exe)
                    || cfg.game_bypass.iter().any(|x| x == app_exe)));

            PopupItem::Submenu {
                label: s.format_current_app(app_exe),
                enabled: true,
                items: vec![
                    PopupItem::Action {
                        id: CMD_OVERRIDE_TERMINAL,
                        label: s.menu_add_to_terminals.to_string(),
                        shortcut: None,
                        checked: already_terminal,
                        radio: false,
                        enabled: !already_terminal,
                        danger: false,
                    },
                    PopupItem::Action {
                        id: CMD_OVERRIDE_IGNORED,
                        label: s.menu_add_to_bypass.to_string(),
                        shortcut: None,
                        checked: already_bypass,
                        radio: false,
                        enabled: !already_bypass,
                        danger: false,
                    },
                    PopupItem::Separator,
                    PopupItem::Action {
                        id: CMD_OVERRIDE_REMOVE,
                        label: s.menu_remove_override.to_string(),
                        shortcut: None,
                        checked: false,
                        radio: false,
                        enabled: has_override,
                        danger: false,
                    },
                ],
            }
        }
        None => PopupItem::Action {
            id: 0,
            label: s.menu_current_app_none.to_string(),
            shortcut: None,
            checked: false,
            radio: false,
            enabled: false,
            danger: false,
        },
    };

    PopupModel {
        header: PopupHeader {
            dot,
            primary,
            secondary,
        },
        items: vec![
            PopupItem::Action {
                id: CMD_TOGGLE,
                label: toggle_entry.label.to_string(),
                shortcut: toggle_entry.shortcut,
                checked: enabled,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Action {
                id: CMD_UNSTICK,
                label: unstick_entry.label.to_string(),
                shortcut: unstick_entry.shortcut,
                checked: false,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Submenu {
                label: s.menu_physical_keyboard.to_string(),
                enabled: true,
                items: vec![
                    PopupItem::Action {
                        id: CMD_PROFILE_WINDOWS,
                        label: s.menu_profile_windows.to_string(),
                        shortcut: None,
                        checked: profile == KeyboardProfile::Windows,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                    PopupItem::Action {
                        id: CMD_PROFILE_APPLE,
                        label: s.menu_profile_apple.to_string(),
                        shortcut: None,
                        checked: profile == KeyboardProfile::Apple,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                    PopupItem::Action {
                        id: CMD_PROFILE_CHROMEBOOK,
                        label: s.menu_profile_chromebook.to_string(),
                        shortcut: None,
                        checked: profile == KeyboardProfile::Chromebook,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                ],
            },
            PopupItem::Submenu {
                label: s.menu_language.to_string(),
                enabled: true,
                items: vec![
                    PopupItem::Action {
                        id: CMD_LANG_EN,
                        label: Locale::En.native_name().to_string(),
                        shortcut: None,
                        checked: locale == Locale::En,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                    PopupItem::Action {
                        id: CMD_LANG_VI,
                        label: Locale::Vi.native_name().to_string(),
                        shortcut: None,
                        checked: locale == Locale::Vi,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                    PopupItem::Action {
                        id: CMD_LANG_ZH_CN,
                        label: Locale::ZhCn.native_name().to_string(),
                        shortcut: None,
                        checked: locale == Locale::ZhCn,
                        radio: true,
                        enabled: true,
                        danger: false,
                    },
                ],
            },
            PopupItem::Separator,
            app_item,
            PopupItem::Separator,
            PopupItem::Action {
                id: CMD_OPEN_CONFIG,
                label: s.menu_open_config.to_string(),
                shortcut: None,
                checked: false,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Action {
                id: CMD_RELOAD_CONFIG,
                label: s.menu_reload_config.to_string(),
                shortcut: None,
                checked: false,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Action {
                id: CMD_OPEN_LOG,
                label: s.menu_open_log.to_string(),
                shortcut: None,
                checked: false,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Separator,
            PopupItem::Action {
                id: CMD_AUTOSTART,
                label: s.menu_autostart.to_string(),
                shortcut: None,
                checked: installed,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Separator,
            PopupItem::Action {
                id: CMD_ABOUT,
                label: s.menu_about.to_string(),
                shortcut: None,
                checked: false,
                radio: false,
                enabled: true,
                danger: false,
            },
            PopupItem::Action {
                id: CMD_EXIT,
                label: s.menu_exit.to_string(),
                shortcut: None,
                checked: false,
                radio: false,
                enabled: true,
                danger: true,
            },
        ],
    }
}

/// Pure standard `TrackPopupMenuEx` menu (no owner-draw, no unofficial `uxtheme` hacks).
/// Used when `general.tray_theme = "native"` or when Direct2D/DirectWrite initialization fails.
fn build_and_track_native_menu(hwnd: HWND, runtime: &AppRuntime) -> u32 {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return 0;
    }

    let cfg = runtime.config.load();
    let ctx = runtime.load_context();
    let enabled = runtime.enabled.load(Ordering::Relaxed);
    let eff_enabled = runtime.effective_enabled();
    let profile = runtime.effective_profile();
    let exe = current_app_exe(runtime);
    let last_user_app = runtime
        .last_user_app
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let locale = runtime.effective_locale();
    let s = locale.strings();
    let installed = autostart::is_installed();

    let state_word = if !eff_enabled {
        s.status_paused
    } else if ctx.category.is_bypass() {
        s.status_bypass
    } else {
        s.status_active
    };
    let mut status = format!(
        "{state_word} · {} · {}",
        ctx.category.as_str(),
        profile.display_name()
    );
    if !exe.is_empty() {
        status.push_str(&format!(" ({exe})"));
    }
    if ctx.is_remote_session {
        status.push(' ');
        status.push_str(s.rdp_badge);
    }
    append_str(menu, MF_STRING | MF_GRAYED, CMD_STATUS as usize, &status);
    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }

    let toggle_label = s
        .toggle_entry(cfg.hotkeys.toggle.format_display())
        .format_win32_tab();
    append_str(
        menu,
        MF_STRING | if enabled { MF_CHECKED } else { MF_UNCHECKED },
        CMD_TOGGLE as usize,
        &toggle_label,
    );

    let unstick_label = s
        .unstick_entry(cfg.hotkeys.unstick.format_display())
        .format_win32_tab();
    append_str(menu, MF_STRING, CMD_UNSTICK as usize, &unstick_label);

    // 3. Profile radio submenu
    let profile_menu = unsafe { CreatePopupMenu() };
    if !profile_menu.is_null() {
        append_str(
            profile_menu,
            MF_STRING,
            CMD_PROFILE_WINDOWS as usize,
            s.menu_profile_windows,
        );
        append_str(
            profile_menu,
            MF_STRING,
            CMD_PROFILE_APPLE as usize,
            s.menu_profile_apple,
        );
        append_str(
            profile_menu,
            MF_STRING,
            CMD_PROFILE_CHROMEBOOK as usize,
            s.menu_profile_chromebook,
        );
        let checked_id = match profile {
            KeyboardProfile::Windows => CMD_PROFILE_WINDOWS,
            KeyboardProfile::Apple => CMD_PROFILE_APPLE,
            KeyboardProfile::Chromebook => CMD_PROFILE_CHROMEBOOK,
        };
        unsafe {
            CheckMenuRadioItem(
                profile_menu,
                CMD_PROFILE_WINDOWS,
                CMD_PROFILE_CHROMEBOOK,
                checked_id,
                0,
            );
            let label = to_wide(s.menu_physical_keyboard);
            AppendMenuW(menu, MF_POPUP, profile_menu as usize, label.as_ptr());
        }
    }

    // 3b. Language radio submenu (single-script label avoids CJK font-fallback mismatch)
    let lang_menu = unsafe { CreatePopupMenu() };
    if !lang_menu.is_null() {
        append_str(lang_menu, MF_STRING, CMD_LANG_EN as usize, Locale::En.native_name());
        append_str(lang_menu, MF_STRING, CMD_LANG_VI as usize, Locale::Vi.native_name());
        append_str(
            lang_menu,
            MF_STRING,
            CMD_LANG_ZH_CN as usize,
            Locale::ZhCn.native_name(),
        );
        let lang_checked = match locale {
            Locale::En => CMD_LANG_EN,
            Locale::Vi => CMD_LANG_VI,
            Locale::ZhCn => CMD_LANG_ZH_CN,
        };
        unsafe {
            CheckMenuRadioItem(lang_menu, CMD_LANG_EN, CMD_LANG_ZH_CN, lang_checked, 0);
            let label = to_wide(s.menu_language);
            AppendMenuW(menu, MF_POPUP, lang_menu as usize, label.as_ptr());
        }
    }

    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }

    // 4. Grouped "Current App (<exe>)" submenu (no repeated exe names)
    match last_user_app {
        Some(ref app_exe) => {
            let app_menu = unsafe { CreatePopupMenu() };
            if !app_menu.is_null() {
                let explicit_ov = cfg.overrides.get(app_exe).copied();
                let has_override = explicit_ov.is_some();
                let already_terminal = matches!(explicit_ov, Some(AppCategory::Terminal))
                    || (!has_override && cfg.terminals.iter().any(|x| x == app_exe));
                let already_bypass = matches!(
                    explicit_ov,
                    Some(AppCategory::Ignored | AppCategory::RemoteBypass | AppCategory::GameBypass)
                ) || (!has_override
                    && (cfg.ignored.iter().any(|x| x == app_exe)
                        || cfg.remote_bypass.iter().any(|x| x == app_exe)
                        || cfg.game_bypass.iter().any(|x| x == app_exe)));

                append_str(
                    app_menu,
                    MF_STRING
                        | if already_terminal {
                            MF_CHECKED | MF_GRAYED
                        } else {
                            MF_UNCHECKED
                        },
                    CMD_OVERRIDE_TERMINAL as usize,
                    s.menu_add_to_terminals,
                );
                append_str(
                    app_menu,
                    MF_STRING
                        | if already_bypass {
                            MF_CHECKED | MF_GRAYED
                        } else {
                            MF_UNCHECKED
                        },
                    CMD_OVERRIDE_IGNORED as usize,
                    s.menu_add_to_bypass,
                );
                unsafe {
                    AppendMenuW(app_menu, MF_SEPARATOR, 0, null());
                }
                append_str(
                    app_menu,
                    MF_STRING | if has_override { 0 } else { MF_GRAYED },
                    CMD_OVERRIDE_REMOVE as usize,
                    s.menu_remove_override,
                );

                let submenu_label = to_wide(&s.format_current_app(app_exe));
                unsafe {
                    AppendMenuW(menu, MF_POPUP, app_menu as usize, submenu_label.as_ptr());
                }
            }
        }
        None => {
            append_str(
                menu,
                MF_STRING | MF_GRAYED,
                CMD_OVERRIDE_REMOVE as usize,
                s.menu_current_app_none,
            );
        }
    }

    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }

    // 5. Config & log utilities
    append_str(menu, MF_STRING, CMD_OPEN_CONFIG as usize, s.menu_open_config);
    append_str(menu, MF_STRING, CMD_RELOAD_CONFIG as usize, s.menu_reload_config);
    append_str(menu, MF_STRING, CMD_OPEN_LOG as usize, s.menu_open_log);

    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }

    // 6. Autostart toggle
    append_str(
        menu,
        MF_STRING | if installed { MF_CHECKED } else { MF_UNCHECKED },
        CMD_AUTOSTART as usize,
        s.menu_autostart,
    );

    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }

    // 7. About & Exit
    append_str(menu, MF_STRING, CMD_ABOUT as usize, s.menu_about);
    append_str(menu, MF_STRING, CMD_EXIT as usize, s.menu_exit);

    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
    }

    let cmd = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            hwnd,
            null(),
        )
    };

    unsafe {
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }

    cmd as u32
}

fn show_context_menu(hwnd: HWND, state_cell: &RefCell<TrayState>) -> u32 {
    let runtime = state_cell.borrow().runtime.clone();
    let theme = runtime.config.load().tray_theme;
    if theme == TrayTheme::Native {
        return build_and_track_native_menu(hwnd, &runtime);
    }

    let model = build_popup_model(&runtime);
    match popup::show_tray_popup(hwnd as isize, &model, theme) {
        Ok(cmd) => cmd,
        Err(err) => {
            if !POPUP_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
                logging::warn(&format!(
                    "Direct2D tray popup unavailable ({err}); falling back to native TrackPopupMenuEx"
                ));
            }
            build_and_track_native_menu(hwnd, &runtime)
        }
    }
}

fn handle_menu_command(hwnd: HWND, cmd: u32, state_cell: &RefCell<TrayState>) {
    let runtime = state_cell.borrow().runtime.clone();

    match cmd {
        0 => {}
        CMD_TOGGLE => toggle_enabled(&runtime),
        CMD_UNSTICK => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                (st.callbacks.on_unstick)();
            }
        }
        CMD_PROFILE_WINDOWS => {
            runtime
                .profile_override
                .store(KeyboardProfile::Windows as u8, Ordering::Relaxed);
            post_to_hook(&runtime, WM_KINTO_CONTEXT_SYNC);
            post_to_tray(&runtime, WM_KINTO_STATE_CHANGED, 0, 0);
        }
        CMD_PROFILE_APPLE => {
            runtime
                .profile_override
                .store(KeyboardProfile::Apple as u8, Ordering::Relaxed);
            post_to_hook(&runtime, WM_KINTO_CONTEXT_SYNC);
            post_to_tray(&runtime, WM_KINTO_STATE_CHANGED, 0, 0);
        }
        CMD_PROFILE_CHROMEBOOK => {
            runtime
                .profile_override
                .store(KeyboardProfile::Chromebook as u8, Ordering::Relaxed);
            post_to_hook(&runtime, WM_KINTO_CONTEXT_SYNC);
            post_to_tray(&runtime, WM_KINTO_STATE_CHANGED, 0, 0);
        }
        CMD_LANG_EN | CMD_LANG_VI | CMD_LANG_ZH_CN => {
            let next_locale = match cmd {
                CMD_LANG_VI => Locale::Vi,
                CMD_LANG_ZH_CN => Locale::ZhCn,
                _ => Locale::En,
            };
            let res = runtime.set_language(next_locale, true);
            let s = next_locale.strings();
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                add_or_update_tray_icon(&mut st, false);
            }
            match res {
                Ok(()) => {
                    logging::info(&format!("Tray: language -> {}", next_locale.as_code()));
                    show_balloon(
                        hwnd,
                        "kinto-rs",
                        &format!("{}: {}", s.language_updated, next_locale.native_name()),
                        NIIF_INFO,
                    );
                }
                Err(err) => {
                    show_balloon(hwnd, s.config_error_title, &err, NIIF_ERROR);
                }
            }
        }
        CMD_OVERRIDE_TERMINAL | CMD_OVERRIDE_IGNORED | CMD_OVERRIDE_REMOVE => {
            let s = runtime.effective_locale().strings();
            let app_opt = runtime.last_user_app.lock().ok().and_then(|g| g.clone());
            if let Some(app_exe) = app_opt {
                let mode = match cmd {
                    CMD_OVERRIDE_TERMINAL => Some("terminal"),
                    CMD_OVERRIDE_IGNORED => Some("ignored"),
                    _ => None,
                };
                match config_common::mutate_app_override(&runtime.config_path, &app_exe, mode) {
                    Ok(()) => {
                        logging::info(&format!(
                            "Updated app override for '{app_exe}' -> {:?}",
                            mode.unwrap_or("removed")
                        ));
                        reload_config_now(hwnd, &runtime, state_cell);
                    }
                    Err(err) => {
                        logging::error(&format!("Failed to update override: {err}"));
                        show_balloon(hwnd, s.config_error_title, &err, NIIF_ERROR);
                    }
                }
            }
        }
        CMD_OPEN_CONFIG => {
            let path = runtime.config_path.to_string_lossy().to_string();
            shell_open(&path);
        }
        CMD_RELOAD_CONFIG => reload_config_now(hwnd, &runtime, state_cell),
        CMD_OPEN_LOG => {
            let log_path = logging::log_file_path()
                .unwrap_or_else(|| runtime.log_dir.join("kinto-rs.log"));
            let target = if log_path.exists() {
                log_path
            } else {
                runtime.log_dir.clone()
            };
            shell_open(&target.to_string_lossy());
        }
        CMD_AUTOSTART => {
            let s = runtime.effective_locale().strings();
            let result = if autostart::is_installed() {
                autostart::uninstall().map(|()| s.autostart_removed)
            } else {
                autostart::install().map(|()| s.autostart_installed)
            };
            match result {
                Ok(msg) => {
                    logging::info(msg);
                    show_balloon(hwnd, "kinto-rs", msg, NIIF_INFO);
                }
                Err(err) => {
                    logging::error(&format!("Autostart update failed: {err}"));
                    show_balloon(hwnd, s.autostart_error_title, &err, NIIF_ERROR);
                }
            }
        }
        CMD_ABOUT => {
            // No RefCell borrow is held across the modal MessageBoxW call.
            let locale = runtime.effective_locale();
            let s = locale.strings();
            let mode = if runtime.is_portable {
                s.mode_portable
            } else {
                s.mode_appdata
            };
            let log_str = logging::log_file_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| runtime.log_dir.display().to_string());
            let body = format!(
                "kinto-rs v{}\n{}: {mode}\n{}: {}\n{}: {}\n{}: {}",
                env!("CARGO_PKG_VERSION"),
                s.about_mode,
                s.about_language,
                locale.native_name(),
                s.about_config,
                runtime.config_path.display(),
                s.about_log,
                log_str
            );
            let title_w = to_wide(s.about_title);
            let body_w = to_wide(&body);
            unsafe {
                MessageBoxW(hwnd, body_w.as_ptr(), title_w.as_ptr(), MB_OK | MB_ICONINFORMATION);
            }
        }
        CMD_EXIT => {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}

fn reload_config_now(hwnd: HWND, runtime: &AppRuntime, state_cell: &RefCell<TrayState>) {
    match config_common::load_config_from_path(&runtime.config_path) {
        Ok(compiled) => {
            if let Some(ref w) = compiled.language_warning {
                logging::warn(w);
            }
            runtime.language_override.store(u8::MAX, Ordering::Release);
            runtime.config.store(Arc::new(compiled));
            if let Ok(mut err_slot) = runtime.last_config_error.lock() {
                *err_slot = None;
            }
            logging::info("Config reloaded manually");
            register_hotkeys(hwnd, runtime);
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                (st.callbacks.on_config_reloaded)();
                add_or_update_tray_icon(&mut st, false);
            }
            post_to_hook(runtime, WM_KINTO_CONTEXT_SYNC);
        }
        Err(err) => {
            let s = runtime.effective_locale().strings();
            if let Ok(mut err_slot) = runtime.last_config_error.lock() {
                *err_slot = Some(err.clone());
            }
            logging::error(&format!("Manual config reload failed: {err}"));
            show_balloon(hwnd, s.config_error_title, &err, NIIF_ERROR);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        if !cs.lpCreateParams.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let user_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<TrayState>;
    if user_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state_cell = &*user_ptr;

    let taskbar_msg = state_cell
        .try_borrow()
        .map(|s| s.taskbar_created_msg)
        .unwrap_or(0);
    if taskbar_msg != 0 && msg == taskbar_msg {
        if let Ok(mut st) = state_cell.try_borrow_mut() {
            add_or_update_tray_icon(&mut st, true);
        }
        return 0;
    }

    match msg {
        WM_KINTO_TRAY => {
            let event = (lparam & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                let cmd = show_context_menu(hwnd, state_cell);
                handle_menu_command(hwnd, cmd, state_cell);
            }
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                add_or_update_tray_icon(&mut st, false);
            }
            0
        }
        WM_HOTKEY => {
            let runtime = state_cell.borrow().runtime.clone();
            match wparam as i32 {
                HOTKEY_ID_TOGGLE => toggle_enabled(&runtime),
                HOTKEY_ID_CYCLE => cycle_profile(&runtime),
                HOTKEY_ID_UNSTICK => {
                    if let Ok(mut st) = state_cell.try_borrow_mut() {
                        (st.callbacks.on_unstick)();
                    }
                }
                _ => {}
            }
            0
        }
        WM_KINTO_STATE_CHANGED => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                add_or_update_tray_icon(&mut st, false);
            }
            0
        }
        WM_KINTO_CONFIG_RELOADED => {
            let runtime = state_cell.borrow().runtime.clone();
            register_hotkeys(hwnd, &runtime);
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                (st.callbacks.on_config_reloaded)();
                add_or_update_tray_icon(&mut st, false);
            }
            0
        }
        WM_KINTO_CONFIG_ERROR => {
            let runtime = state_cell.borrow().runtime.clone();
            let s = runtime.effective_locale().strings();
            let err_msg = runtime
                .last_config_error
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .unwrap_or_else(|| s.config_invalid_fallback.to_string());
            show_balloon(hwnd, s.config_error_title, &err_msg, NIIF_ERROR);
            0
        }
        WM_KINTO_COMMAND => {
            if let Some(cmd) = EngineCommand::from_u8(wparam as u8) {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    (st.callbacks.on_command)(cmd);
                }
            }
            0
        }
        WM_KINTO_IPC_ACTION => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                (st.callbacks.on_ipc_action)(wparam, lparam);
            }
            0
        }
        WM_POWERBROADCAST | WM_WTSSESSION_CHANGE | WM_QUERYENDSESSION | WM_ENDSESSION => {
            let runtime = state_cell.borrow().runtime.clone();
            let on_unstick = || {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    (st.callbacks.on_unstick)();
                }
            };
            let on_state_changed = || {
                post_to_hook(&runtime, WM_KINTO_CONTEXT_SYNC);
                post_to_tray(&runtime, WM_KINTO_STATE_CHANGED, 0, 0);
            };
            if let Some(res) = power::handle_power_session_msg(
                msg,
                wparam,
                &runtime,
                &on_unstick,
                &on_state_changed,
            ) {
                return res;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                st.runtime.tray_hwnd.store(0, Ordering::Release);
                unregister_hotkeys(hwnd);
                power::unregister_session_notifications(hwnd);
                remove_tray_icon(&mut st);
                st.icons.destroy();
                st.hwnd = null_mut();
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Creates the hidden top-level tray window, registers global hotkeys and session
/// notifications, and runs the Win32 message loop until exit.
pub fn run_tray_loop(
    runtime: Arc<AppRuntime>,
    callbacks: TrayCallbacks,
    startup_error: Option<String>,
) -> Result<(), String> {
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide("kinto_rs_tray_window");
    let window_title = to_wide("kinto-rs");

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: null_mut(),
    };

    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        // Class already registered (e.g. second run in-process tests) is harmless.
        if err != 1410 {
            return Err(format!("RegisterClassExW failed with error {err}"));
        }
    }

    let taskbar_created_msg = unsafe {
        let name = to_wide("TaskbarCreated");
        RegisterWindowMessageW(name.as_ptr())
    };

    let icons = TrayIcons::load(hinst);
    let state = Rc::new(RefCell::new(TrayState {
        runtime: Arc::clone(&runtime),
        callbacks,
        icons,
        taskbar_created_msg,
        hwnd: null_mut(),
        icon_added: false,
    }));

    // Hidden TOP-LEVEL window (never HWND_MESSAGE) so WTSRegisterSessionNotification
    // and broadcast messages like TaskbarCreated are delivered properly.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            Rc::as_ptr(&state) as *const c_void,
        )
    };

    if hwnd.is_null() {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        state.borrow_mut().icons.destroy();
        return Err(format!("CreateWindowExW failed with error {err}"));
    }

    {
        let mut st = state.borrow_mut();
        st.hwnd = hwnd;
        runtime.tray_hwnd.store(hwnd as isize, Ordering::Release);
        unsafe { power::register_session_notifications(hwnd); }
        add_or_update_tray_icon(&mut st, true);
        register_hotkeys(hwnd, &runtime);
    }

    if let Some(err_text) = startup_error {
        let s = runtime.effective_locale().strings();
        show_balloon(hwnd, s.config_error_title, &err_text, NIIF_ERROR);
    }

    let mut msg = unsafe { std::mem::zeroed() };
    loop {
        let ret = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if ret == 0 || ret == -1 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Defensive cleanup in case the loop exited without WM_DESTROY.
    runtime.tray_hwnd.store(0, Ordering::Release);
    let mut st = state.borrow_mut();
    if !st.hwnd.is_null() {
        unregister_hotkeys(st.hwnd);
        unsafe { power::unregister_session_notifications(st.hwnd); }
        remove_tray_icon(&mut st);
        st.icons.destroy();
        st.hwnd = null_mut();
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tooltip_utf16_truncation_unicode_safe() {
        let mut buf = [0u16; 128];
        let long_vi = "kinto-rs · Tạm dừng · Windows · ứng-dụng-tiếng-việt-rất-dài-".repeat(4);
        copy_utf16_trunc(&mut buf, &long_vi);
        assert_eq!(buf[127], 0);
        let len = buf.iter().position(|&c| c == 0).unwrap();
        assert!(len <= 127);
        assert!(String::from_utf16(&buf[..len]).is_ok());

        let long_zh = "kinto-rs · 已暂停 · 测试长标题应用程序名称🚀".repeat(6);
        copy_utf16_trunc(&mut buf, &long_zh);
        assert_eq!(buf[127], 0);
        let len_zh = buf.iter().position(|&c| c == 0).unwrap();
        assert!(len_zh <= 127);
        // No split UTF-16 surrogate pair.
        assert!(String::from_utf16(&buf[..len_zh]).is_ok());
    }
}
