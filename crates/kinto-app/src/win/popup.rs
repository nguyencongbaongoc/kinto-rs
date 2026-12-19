//! Pure-Win32 Direct2D Software + DirectWrite System Tray popup menu.
//!
//! Design goals for maximum cross-machine compatibility:
//! - Uses `D2D1_RENDER_TARGET_TYPE_SOFTWARE` with an opaque solid background
//!   (no GPU driver dependency, no transparent DWM glass, no Acrylic/Mica).
//! - Dynamically loads `d2d1.dll`, `dwrite.dll`, `dwmapi.dll`, `shcore.dll`,
//!   and resolves `RtlGetVersion` from `ntdll.dll` (zero static DLL imports,
//!   zero unofficial `uxtheme.dll` ordinals).
//! - Respects Windows High Contrast (`SPI_GETHIGHCONTRAST` + `GetSysColor`),
//!   `general.tray_theme` (`auto`/`dark`/`light`), Windows 11 rounded corners
//!   (build >= 22000) vs crisp Windows 10 square 1px border (build < 22000).
//! - Measures all strings dynamically via `IDWriteTextLayout`, scales cleanly
//!   across 100%-250% DPI and multi-monitor `rcWork` bounds (including negative
//!   coordinates and any taskbar edge), and supports full mouse + keyboard nav.
//! - Releases all COM render targets and destroys popup HWNDs immediately on
//!   close so background RAM stays minimal.

use std::cell::RefCell;
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};

use kinto_core::types::TrayTheme;
use windows::core::{Interface, GUID};
use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_ROUNDED_RECT, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_sys::Win32::Foundation::{
    COLORREF, ERROR_SUCCESS, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetDC, GetDeviceCaps, GetMonitorInfoW, GetSysColor, MonitorFromPoint,
    ReleaseDC, COLOR_3DFACE, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_MENU,
    COLOR_MENUTEXT, HMONITOR, LOGPIXELSX, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_UP, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer,
    KillTimer, SetWindowLongPtrW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, NONCLIENTMETRICSW, SPI_GETHIGHCONTRAST,
    SPI_GETNONCLIENTMETRICS, SW_SHOWNA, WA_INACTIVE, WM_ACTIVATE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT,
    WM_SETCURSOR, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

// Layout metrics in DIPs (1/96 inch, automatically scaled by Direct2D DPI).
const OUTER_PAD: f32 = 6.0;
const HEADER_HEIGHT: f32 = 46.0;
const ITEM_HEIGHT: f32 = 32.0;
const SEP_HEIGHT: f32 = 11.0;
const HOVER_RADIUS: f32 = 5.0;
const MIN_WIDTH: f32 = 248.0;
const CHECK_COL_WIDTH: f32 = 30.0;
const RIGHT_PAD: f32 = 14.0;
const SHORTCUT_GAP: f32 = 24.0;
const CHEVRON_COL_WIDTH: f32 = 22.0;
const HEADER_PAD_X: f32 = 14.0;
const DOT_DIAMETER: f32 = 7.0;

// Timer IDs for hover submenu opening.
const TIMER_SUBMENU_OPEN: usize = 1;
const SUBMENU_DELAY_MS: u32 = 150;

// DWM attribute constants (Windows 10/11).
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_ROUND: i32 = 2;

const POPUP_CLASS_NAME: &str = "kinto_rs_d2d_popup";

/// Header status indicator dot color.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum StatusDot {
    ActiveGui,
    ActiveTerminal,
    Warning,
}

/// Two-line non-clickable status header displayed at the top of the main popup.
#[derive(Clone, Debug)]
pub struct PopupHeader {
    pub dot: StatusDot,
    pub primary: String,
    pub secondary: String,
}

/// Declarative menu item for the popup.
#[derive(Clone, Debug)]
pub enum PopupItem {
    Separator,
    Action {
        id: u32,
        label: String,
        shortcut: Option<String>,
        checked: bool,
        radio: bool,
        enabled: bool,
        danger: bool,
    },
    Submenu {
        label: String,
        enabled: bool,
        items: Vec<PopupItem>,
    },
}

/// Full popup menu model passed from `tray.rs`.
#[derive(Clone, Debug)]
pub struct PopupModel {
    pub header: PopupHeader,
    pub items: Vec<PopupItem>,
}

#[derive(Copy, Clone, Debug)]
struct PopupPalette {
    is_dark: bool,
    high_contrast: bool,
    bg: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    border_ref: COLORREF,
    text: D2D1_COLOR_F,
    subtext: D2D1_COLOR_F,
    disabled: D2D1_COLOR_F,
    hover_bg: D2D1_COLOR_F,
    hover_text: D2D1_COLOR_F,
    separator: D2D1_COLOR_F,
    danger: D2D1_COLOR_F,
    dot_gui: D2D1_COLOR_F,
    dot_terminal: D2D1_COLOR_F,
    dot_warning: D2D1_COLOR_F,
}

impl PopupPalette {
    fn dark() -> Self {
        Self {
            is_dark: true,
            high_contrast: false,
            bg: hex_color(0x24, 0x24, 0x28),
            border: hex_color(0x3D, 0x3D, 0x3D),
            border_ref: rgb_ref(0x3D, 0x3D, 0x3D),
            text: hex_color(0xF3, 0xF4, 0xF6),
            subtext: hex_color(0x9C, 0xA3, 0xAF),
            disabled: hex_color(0x6B, 0x72, 0x80),
            hover_bg: hex_color(0x35, 0x35, 0x3C),
            hover_text: hex_color(0xF3, 0xF4, 0xF6),
            separator: hex_color(0x3A, 0x3A, 0x42),
            danger: hex_color(0xF8, 0x71, 0x71),
            dot_gui: hex_color(0x3F, 0xB9, 0x50),
            dot_terminal: hex_color(0x58, 0xA6, 0xFF),
            dot_warning: hex_color(0xD2, 0x99, 0x22),
        }
    }

    fn light() -> Self {
        Self {
            is_dark: false,
            high_contrast: false,
            bg: hex_color(0xF9, 0xF9, 0xF9),
            border: hex_color(0xDF, 0xDF, 0xDF),
            border_ref: rgb_ref(0xDF, 0xDF, 0xDF),
            text: hex_color(0x1F, 0x23, 0x28),
            subtext: hex_color(0x57, 0x60, 0x6A),
            disabled: hex_color(0x9E, 0xA7, 0xB3),
            hover_bg: hex_color(0xEC, 0xEE, 0xF2),
            hover_text: hex_color(0x1F, 0x23, 0x28),
            separator: hex_color(0xE5, 0xE7, 0xEB),
            danger: hex_color(0xCF, 0x22, 0x2E),
            dot_gui: hex_color(0x3F, 0xB9, 0x50),
            dot_terminal: hex_color(0x58, 0xA6, 0xFF),
            dot_warning: hex_color(0xD2, 0x99, 0x22),
        }
    }

    fn from_high_contrast() -> Self {
        let menu_bg = unsafe { GetSysColor(COLOR_MENU) };
        let menu_text = unsafe { GetSysColor(COLOR_MENUTEXT) };
        let hl_bg = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
        let hl_text = unsafe { GetSysColor(COLOR_HIGHLIGHTTEXT) };
        let gray = unsafe { GetSysColor(COLOR_GRAYTEXT) };
        let face = unsafe { GetSysColor(COLOR_3DFACE) };
        let luma = 0.299 * ((menu_bg & 0xFF) as f32)
            + 0.587 * (((menu_bg >> 8) & 0xFF) as f32)
            + 0.114 * (((menu_bg >> 16) & 0xFF) as f32);
        Self {
            is_dark: luma < 128.0,
            high_contrast: true,
            bg: colorref_to_d2d(menu_bg),
            border: colorref_to_d2d(menu_text),
            border_ref: menu_text,
            text: colorref_to_d2d(menu_text),
            subtext: colorref_to_d2d(menu_text),
            disabled: colorref_to_d2d(gray),
            hover_bg: colorref_to_d2d(hl_bg),
            hover_text: colorref_to_d2d(hl_text),
            separator: colorref_to_d2d(face),
            danger: colorref_to_d2d(menu_text),
            dot_gui: colorref_to_d2d(menu_text),
            dot_terminal: colorref_to_d2d(menu_text),
            dot_warning: colorref_to_d2d(menu_text),
        }
    }
}

#[inline]
fn hex_color(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a: 1.0,
    }
}

#[inline]
fn rgb_ref(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[inline]
fn colorref_to_d2d(c: COLORREF) -> D2D1_COLOR_F {
    hex_color((c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8)
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn to_wide_no_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().collect()
}

fn read_high_contrast_on() -> bool {
    let mut hc: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    ok != 0 && (hc.dwFlags & HCF_HIGHCONTRASTON) != 0
}

fn read_personalize_dword(name: &str) -> Option<u32> {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value_name = to_wide(name);
    let mut data: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

fn resolve_palette(theme: TrayTheme) -> PopupPalette {
    if read_high_contrast_on() {
        return PopupPalette::from_high_contrast();
    }
    match theme {
        TrayTheme::Dark => PopupPalette::dark(),
        TrayTheme::Light => PopupPalette::light(),
        TrayTheme::Auto | TrayTheme::Native => {
            // Prefer SystemUsesLightTheme (matches taskbar / tray area), then AppsUseLightTheme.
            let is_light = read_personalize_dword("SystemUsesLightTheme")
                .or_else(|| read_personalize_dword("AppsUseLightTheme"))
                .map(|v| v != 0)
                .unwrap_or(true);
            if is_light {
                PopupPalette::light()
            } else {
                PopupPalette::dark()
            }
        }
    }
}

// --- Dynamic OS version & DLL loaders (zero static imports) ---

#[repr(C)]
struct OsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

type RtlGetVersionFn = unsafe extern "system" fn(*mut OsVersionInfoW) -> i32;
type DwmIsCompositionEnabledFn = unsafe extern "system" fn(*mut i32) -> i32;
type DwmSetWindowAttributeFn = unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;
type D2D1CreateFactoryFn =
    unsafe extern "system" fn(i32, *const GUID, *const D2D1_FACTORY_OPTIONS, *mut *mut c_void) -> i32;
type DWriteCreateFactoryFn = unsafe extern "system" fn(i32, *const GUID, *mut *mut c_void) -> i32;
type GetDpiForMonitorFn = unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> i32;

fn load_module_dynamic(name: &str) -> HMODULE {
    let wide = to_wide(name);
    unsafe {
        let existing = GetModuleHandleW(wide.as_ptr());
        if !existing.is_null() {
            existing
        } else {
            LoadLibraryW(wide.as_ptr())
        }
    }
}

fn rtl_get_windows_build() -> u32 {
    let ntdll = load_module_dynamic("ntdll.dll");
    if ntdll.is_null() {
        return 0;
    }
    let sym = unsafe { GetProcAddress(ntdll, c"RtlGetVersion".as_ptr().cast()) };
    let Some(proc_ptr) = sym else {
        return 0;
    };
    let func: RtlGetVersionFn = unsafe { std::mem::transmute(proc_ptr) };
    let mut info: OsVersionInfoW = unsafe { std::mem::zeroed() };
    info.dw_os_version_info_size = std::mem::size_of::<OsVersionInfoW>() as u32;
    if unsafe { func(&mut info) } == 0 {
        info.dw_build_number
    } else {
        0
    }
}

fn apply_dwm_frame(hwnd: HWND, palette: &PopupPalette, build: u32) {
    if build < 22000 || palette.high_contrast {
        return;
    }
    let dwm = load_module_dynamic("dwmapi.dll");
    if dwm.is_null() {
        return;
    }
    let is_enabled_fn: Option<DwmIsCompositionEnabledFn> = unsafe {
        GetProcAddress(dwm, c"DwmIsCompositionEnabled".as_ptr().cast())
            .map(|p| std::mem::transmute(p))
    };
    if let Some(check) = is_enabled_fn {
        let mut enabled = 0i32;
        if unsafe { check(&mut enabled) } < 0 || enabled == 0 {
            return;
        }
    }
    let set_attr_fn: Option<DwmSetWindowAttributeFn> = unsafe {
        GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr().cast())
            .map(|p| std::mem::transmute(p))
    };
    let Some(set_attr) = set_attr_fn else {
        return;
    };

    let corner: i32 = DWMWCP_ROUND;
    let dark: i32 = if palette.is_dark { 1 } else { 0 };
    let border: COLORREF = palette.border_ref;
    unsafe {
        let _ = set_attr(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = set_attr(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = set_attr(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border as *const COLORREF).cast(),
            std::mem::size_of::<COLORREF>() as u32,
        );
    }
}

fn create_d2d_factory() -> Result<ID2D1Factory, String> {
    let dll = load_module_dynamic("d2d1.dll");
    if dll.is_null() {
        return Err("d2d1.dll unavailable".to_string());
    }
    let proc_ptr = unsafe { GetProcAddress(dll, c"D2D1CreateFactory".as_ptr().cast()) }
        .ok_or_else(|| "D2D1CreateFactory export missing".to_string())?;
    let func: D2D1CreateFactoryFn = unsafe { std::mem::transmute(proc_ptr) };
    let opts = D2D1_FACTORY_OPTIONS::default();
    let mut raw: *mut c_void = null_mut();
    let hr = unsafe { func(D2D1_FACTORY_TYPE_SINGLE_THREADED.0, &ID2D1Factory::IID, &opts, &mut raw) };
    if hr < 0 || raw.is_null() {
        return Err(format!("D2D1CreateFactory failed (0x{:08X})", hr as u32));
    }
    // SAFETY: D2D1CreateFactory returned S_OK with an owning COM interface pointer.
    Ok(unsafe { ID2D1Factory::from_raw(raw) })
}

fn create_dwrite_factory() -> Result<IDWriteFactory, String> {
    let dll = load_module_dynamic("dwrite.dll");
    if dll.is_null() {
        return Err("dwrite.dll unavailable".to_string());
    }
    let proc_ptr = unsafe { GetProcAddress(dll, c"DWriteCreateFactory".as_ptr().cast()) }
        .ok_or_else(|| "DWriteCreateFactory export missing".to_string())?;
    let func: DWriteCreateFactoryFn = unsafe { std::mem::transmute(proc_ptr) };
    let mut raw: *mut c_void = null_mut();
    let hr = unsafe { func(DWRITE_FACTORY_TYPE_SHARED.0, &IDWriteFactory::IID, &mut raw) };
    if hr < 0 || raw.is_null() {
        return Err(format!("DWriteCreateFactory failed (0x{:08X})", hr as u32));
    }
    // SAFETY: DWriteCreateFactory returned S_OK with an owning COM interface pointer.
    Ok(unsafe { IDWriteFactory::from_raw(raw) })
}

fn get_monitor_dpi_at_point(pt: POINT) -> u32 {
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if !mon.is_null() {
        let shcore = load_module_dynamic("shcore.dll");
        if !shcore.is_null() {
            if let Some(proc_ptr) = unsafe { GetProcAddress(shcore, c"GetDpiForMonitor".as_ptr().cast()) } {
                let func: GetDpiForMonitorFn = unsafe { std::mem::transmute(proc_ptr) };
                let mut dx = 0u32;
                let mut dy = 0u32;
                if unsafe { func(mon, 0, &mut dx, &mut dy) } >= 0 && dx > 0 {
                    return dx;
                }
            }
        }
    }
    let sys_dpi = unsafe { GetDpiForSystem() };
    if sys_dpi > 0 {
        return sys_dpi;
    }
    let hdc = unsafe { GetDC(null_mut()) };
    if !hdc.is_null() {
        let dpi = unsafe { GetDeviceCaps(hdc, LOGPIXELSX as i32) };
        unsafe { ReleaseDC(null_mut(), hdc) };
        if dpi > 0 {
            return dpi as u32;
        }
    }
    96
}

fn get_monitor_work_area(pt: POINT) -> RECT {
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if !mon.is_null() {
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(mon, &mut mi) } != 0 {
            return mi.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1024,
        bottom: 768,
    }
}

fn system_menu_font_name(dpi: u32) -> Option<String> {
    let mut ncm: NONCLIENTMETRICSW = unsafe { std::mem::zeroed() };
    ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let ok = unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            (&mut ncm as *mut NONCLIENTMETRICSW).cast(),
            0,
            dpi,
        )
    };
    let ok = if ok != 0 {
        ok
    } else {
        unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                ncm.cbSize,
                (&mut ncm as *mut NONCLIENTMETRICSW).cast(),
                0,
            )
        }
    };
    if ok == 0 {
        return None;
    }
    let raw = &ncm.lfMenuFont.lfFaceName;
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    if len == 0 {
        None
    } else {
        Some(String::from_utf16_lossy(&raw[..len]))
    }
}

fn pick_font_family(dwrite: &IDWriteFactory, dpi: u32) -> String {
    let mut collection: Option<IDWriteFontCollection> = None;
    let _ = unsafe { dwrite.GetSystemFontCollection(&mut collection, false) };
    let fallback_name = system_menu_font_name(dpi);

    if let Some(col) = collection {
        let mut candidates: Vec<&str> = vec!["Segoe UI Variable Text", "Segoe UI"];
        if let Some(ref sys_name) = fallback_name {
            candidates.push(sys_name.as_str());
        }
        for name in candidates {
            let wide = to_wide(name);
            let mut idx = 0u32;
            let mut exists = windows::Win32::Foundation::BOOL(0);
            let res = unsafe {
                col.FindFamilyName(windows::core::PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
            };
            if res.is_ok() && exists.as_bool() {
                return name.to_string();
            }
        }
    }
    fallback_name.unwrap_or_else(|| "Segoe UI".to_string())
}

struct PopupFonts {
    header_primary: IDWriteTextFormat,
    header_secondary: IDWriteTextFormat,
    item_label: IDWriteTextFormat,
    item_shortcut: IDWriteTextFormat,
}

impl PopupFonts {
    fn create(dwrite: &IDWriteFactory, dpi: u32) -> Result<Self, String> {
        let family = pick_font_family(dwrite, dpi);
        let family_w = to_wide(&family);
        let locale_w = to_wide("");

        let make = |size: f32, weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT, align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT| -> Result<IDWriteTextFormat, String> {
            let fmt = unsafe {
                dwrite.CreateTextFormat(
                    windows::core::PCWSTR(family_w.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    windows::core::PCWSTR(locale_w.as_ptr()),
                )
            }
            .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
            unsafe {
                let _ = fmt.SetTextAlignment(align);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let _ = fmt.SetTrimming(&trimming, &sign);
                }
            }
            Ok(fmt)
        };

        Ok(Self {
            header_primary: make(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?,
            header_secondary: make(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?,
            item_label: make(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?,
            item_shortcut: make(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
        })
    }
}

fn measure_text_width(dwrite: &IDWriteFactory, fmt: &IDWriteTextFormat, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let wide = to_wide_no_nul(text);
    let Ok(layout) = (unsafe { dwrite.CreateTextLayout(&wide, fmt, 4096.0, 64.0) }) else {
        return 0.0;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        metrics.widthIncludingTrailingWhitespace
    } else {
        0.0
    }
}

fn make_layout(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    max_w: f32,
    max_h: f32,
) -> Option<IDWriteTextLayout> {
    let wide = to_wide_no_nul(text);
    unsafe { dwrite.CreateTextLayout(&wide, fmt, max_w.max(1.0), max_h.max(1.0)).ok() }
}

// --- Window geometry & layout ---

#[derive(Clone, Debug)]
struct ItemRect {
    top_dip: f32,
    bottom_dip: f32,
}

struct MenuWindow {
    hwnd: HWND,
    header: Option<PopupHeader>,
    items: Vec<PopupItem>,
    rects: Vec<ItemRect>,
    width_dip: f32,
    height_dip: f32,
    dpi: u32,
    hovered: Option<usize>,
    tracking_leave: bool,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
}

impl MenuWindow {
    fn new(
        dwrite: &IDWriteFactory,
        fonts: &PopupFonts,
        header: Option<PopupHeader>,
        items: Vec<PopupItem>,
        dpi: u32,
        work_area: RECT,
        is_submenu: bool,
    ) -> Self {
        let scale = (dpi as f32) / 96.0;
        let max_work_dip = ((work_area.right - work_area.left) as f32 / scale - 16.0).max(160.0);

        let mut content_w = if is_submenu { 196.0 } else { MIN_WIDTH };

        if let Some(ref hdr) = header {
            let w1 = HEADER_PAD_X + DOT_DIAMETER + 8.0 + measure_text_width(dwrite, &fonts.header_primary, &hdr.primary) + HEADER_PAD_X;
            let w2 = HEADER_PAD_X + DOT_DIAMETER + 8.0 + measure_text_width(dwrite, &fonts.header_secondary, &hdr.secondary) + HEADER_PAD_X;
            content_w = content_w.max(w1).max(w2);
        }

        let mut y = OUTER_PAD;
        if header.is_some() {
            y += HEADER_HEIGHT;
        }

        let mut rects = Vec::with_capacity(items.len());
        for item in &items {
            match item {
                PopupItem::Separator => {
                    rects.push(ItemRect {
                        top_dip: y,
                        bottom_dip: y + SEP_HEIGHT,
                    });
                    y += SEP_HEIGHT;
                }
                PopupItem::Action { label, shortcut, .. } => {
                    let lw = measure_text_width(dwrite, &fonts.item_label, label);
                    let sw = shortcut
                        .as_deref()
                        .map(|sc| measure_text_width(dwrite, &fonts.item_shortcut, sc) + SHORTCUT_GAP)
                        .unwrap_or(0.0);
                    let row_w = OUTER_PAD + CHECK_COL_WIDTH + lw + sw + RIGHT_PAD + OUTER_PAD;
                    content_w = content_w.max(row_w);
                    rects.push(ItemRect {
                        top_dip: y,
                        bottom_dip: y + ITEM_HEIGHT,
                    });
                    y += ITEM_HEIGHT;
                }
                PopupItem::Submenu { label, .. } => {
                    let lw = measure_text_width(dwrite, &fonts.item_label, label);
                    let row_w = OUTER_PAD + CHECK_COL_WIDTH + lw + CHEVRON_COL_WIDTH + RIGHT_PAD + OUTER_PAD;
                    content_w = content_w.max(row_w);
                    rects.push(ItemRect {
                        top_dip: y,
                        bottom_dip: y + ITEM_HEIGHT,
                    });
                    y += ITEM_HEIGHT;
                }
            }
        }
        y += OUTER_PAD;

        let width_dip = content_w.min(max_work_dip).ceil();
        let max_h_dip = ((work_area.bottom - work_area.top) as f32 / scale - 16.0).max(80.0);
        let height_dip = y.min(max_h_dip).ceil();

        Self {
            hwnd: null_mut(),
            header,
            items,
            rects,
            width_dip,
            height_dip,
            dpi,
            hovered: None,
            tracking_leave: false,
            rt: None,
            brush: None,
        }
    }

    #[inline]
    fn pixel_size(&self) -> (i32, i32) {
        let scale = (self.dpi as f32) / 96.0;
        (
            (self.width_dip * scale).round().max(1.0) as i32,
            (self.height_dip * scale).round().max(1.0) as i32,
        )
    }

    fn hit_test(&self, y_px: i32) -> Option<usize> {
        let scale = (self.dpi as f32) / 96.0;
        let y_dip = (y_px as f32) / scale;
        for (idx, rect) in self.rects.iter().enumerate() {
            if y_dip >= rect.top_dip && y_dip < rect.bottom_dip {
                return match &self.items[idx] {
                    PopupItem::Separator => None,
                    PopupItem::Action { enabled: true, .. } => Some(idx),
                    PopupItem::Submenu { enabled: true, .. } => Some(idx),
                    _ => None,
                };
            }
        }
        None
    }

    fn is_selectable(&self, idx: usize) -> bool {
        matches!(
            self.items.get(idx),
            Some(PopupItem::Action { enabled: true, .. })
                | Some(PopupItem::Submenu { enabled: true, .. })
        )
    }

    fn first_selectable(&self) -> Option<usize> {
        (0..self.items.len()).find(|&i| self.is_selectable(i))
    }

    fn last_selectable(&self) -> Option<usize> {
        (0..self.items.len()).rev().find(|&i| self.is_selectable(i))
    }

    fn step_selection(&self, dir: i32) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let len = self.items.len() as i32;
        let start = match self.hovered {
            Some(i) => i as i32,
            None => return if dir > 0 { self.first_selectable() } else { self.last_selectable() },
        };
        for step in 1..=len {
            let idx = (start + dir * step).rem_euclid(len) as usize;
            if self.is_selectable(idx) {
                return Some(idx);
            }
        }
        None
    }

    fn ensure_rt(&mut self, d2d: &ID2D1Factory) -> Result<(), String> {
        if self.rt.is_some() && self.brush.is_some() {
            return Ok(());
        }
        let (pw, ph) = self.pixel_size();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi as f32,
            dpiY: self.dpi as f32,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: WinHwnd(self.hwnd),
            pixelSize: D2D_SIZE_U {
                width: pw as u32,
                height: ph as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe { d2d.CreateHwndRenderTarget(&props, &hwnd_props) }
            .map_err(|e| format!("CreateHwndRenderTarget failed: {e}"))?;
        let brush = unsafe { rt.CreateSolidColorBrush(&hex_color(0, 0, 0), None) }
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        self.rt = Some(rt);
        self.brush = Some(brush);
        Ok(())
    }

    fn release_rt(&mut self) {
        self.brush = None;
        self.rt = None;
    }

    fn render(
        &mut self,
        d2d: &ID2D1Factory,
        dwrite: &IDWriteFactory,
        fonts: &PopupFonts,
        palette: &PopupPalette,
        draw_square_border: bool,
        active_submenu_parent_idx: Option<usize>,
    ) {
        if self.hwnd.is_null() {
            return;
        }
        if self.ensure_rt(d2d).is_err() {
            return;
        }
        let Some(rt) = self.rt.as_ref() else { return };
        let Some(brush) = self.brush.as_ref() else { return };

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&palette.bg));
        }

        let w = self.width_dip;
        let h = self.height_dip;

        // Header (2 lines, high contrast, non-clickable)
        if let Some(ref hdr) = self.header {
            let dot_color = match hdr.dot {
                StatusDot::ActiveGui => palette.dot_gui,
                StatusDot::ActiveTerminal => palette.dot_terminal,
                StatusDot::Warning => palette.dot_warning,
            };
            let line1_y = OUTER_PAD + 4.0;
            let line1_h = 20.0;
            let dot_cx = HEADER_PAD_X + DOT_DIAMETER * 0.5;
            let dot_cy = line1_y + line1_h * 0.5;

            unsafe {
                brush.SetColor(&dot_color);
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                        radiusX: DOT_DIAMETER * 0.5,
                        radiusY: DOT_DIAMETER * 0.5,
                    },
                    brush,
                );
            }

            let text_x = HEADER_PAD_X + DOT_DIAMETER + 8.0;
            let text_w = (w - text_x - HEADER_PAD_X).max(16.0);
            if let Some(layout) = make_layout(dwrite, &fonts.header_primary, &hdr.primary, text_w, line1_h) {
                unsafe {
                    brush.SetColor(&palette.text);
                    rt.DrawTextLayout(
                        D2D_POINT_2F { x: text_x, y: line1_y },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }
            }
            if let Some(layout) = make_layout(dwrite, &fonts.header_secondary, &hdr.secondary, text_w, 16.0) {
                unsafe {
                    brush.SetColor(&palette.subtext);
                    rt.DrawTextLayout(
                        D2D_POINT_2F { x: text_x, y: OUTER_PAD + 24.0 },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }
            }
        }

        // Menu items
        for (idx, (item, rect)) in self.items.iter().zip(self.rects.iter()).enumerate() {
            match item {
                PopupItem::Separator => {
                    let mid_y = ((rect.top_dip + rect.bottom_dip) * 0.5).floor() + 0.5;
                    unsafe {
                        brush.SetColor(&palette.separator);
                        rt.DrawLine(
                            D2D_POINT_2F { x: OUTER_PAD + 8.0, y: mid_y },
                            D2D_POINT_2F { x: w - OUTER_PAD - 8.0, y: mid_y },
                            brush,
                            1.0,
                            None,
                        );
                    }
                }
                PopupItem::Action {
                    label,
                    shortcut,
                    checked,
                    radio,
                    enabled,
                    danger,
                    ..
                } => {
                    let is_hovered = self.hovered == Some(idx) && *enabled;
                    if is_hovered {
                        unsafe {
                            brush.SetColor(&palette.hover_bg);
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: OUTER_PAD,
                                        top: rect.top_dip + 1.0,
                                        right: w - OUTER_PAD,
                                        bottom: rect.bottom_dip - 1.0,
                                    },
                                    radiusX: HOVER_RADIUS,
                                    radiusY: HOVER_RADIUS,
                                },
                                brush,
                            );
                        }
                    }

                    let fg = if !*enabled {
                        palette.disabled
                    } else if is_hovered && *danger {
                        palette.danger
                    } else if is_hovered {
                        palette.hover_text
                    } else {
                        palette.text
                    };

                    if *checked {
                        let cx = OUTER_PAD + CHECK_COL_WIDTH * 0.5;
                        let cy = (rect.top_dip + rect.bottom_dip) * 0.5;
                        unsafe {
                            brush.SetColor(&fg);
                            if *radio {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: cx, y: cy },
                                        radiusX: 2.8,
                                        radiusY: 2.8,
                                    },
                                    brush,
                                );
                            } else {
                                rt.DrawLine(
                                    D2D_POINT_2F { x: cx - 4.5, y: cy + 0.2 },
                                    D2D_POINT_2F { x: cx - 1.2, y: cy + 3.5 },
                                    brush,
                                    1.6,
                                    None,
                                );
                                rt.DrawLine(
                                    D2D_POINT_2F { x: cx - 1.2, y: cy + 3.5 },
                                    D2D_POINT_2F { x: cx + 4.8, y: cy - 3.5 },
                                    brush,
                                    1.6,
                                    None,
                                );
                            }
                        }
                    }

                    let sc_width = shortcut
                        .as_deref()
                        .map(|sc| measure_text_width(dwrite, &fonts.item_shortcut, sc))
                        .unwrap_or(0.0);
                    let label_x = OUTER_PAD + CHECK_COL_WIDTH;
                    let label_w = (w - label_x - RIGHT_PAD - OUTER_PAD - if sc_width > 0.0 { sc_width + SHORTCUT_GAP } else { 0.0 }).max(16.0);
                    let row_h = rect.bottom_dip - rect.top_dip;

                    if let Some(layout) = make_layout(dwrite, &fonts.item_label, label, label_w, row_h) {
                        unsafe {
                            brush.SetColor(&fg);
                            rt.DrawTextLayout(
                                D2D_POINT_2F { x: label_x, y: rect.top_dip },
                                &layout,
                                brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }

                    if let Some(ref sc) = shortcut {
                        let sc_box_w = sc_width + 4.0;
                        let sc_x = w - OUTER_PAD - RIGHT_PAD - sc_box_w;
                        let sc_color = if !*enabled {
                            palette.disabled
                        } else if is_hovered && palette.high_contrast {
                            palette.hover_text
                        } else {
                            palette.subtext
                        };
                        if let Some(layout) = make_layout(dwrite, &fonts.item_shortcut, sc, sc_box_w, row_h) {
                            unsafe {
                                brush.SetColor(&sc_color);
                                rt.DrawTextLayout(
                                    D2D_POINT_2F { x: sc_x, y: rect.top_dip },
                                    &layout,
                                    brush,
                                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                );
                            }
                        }
                    }
                }
                PopupItem::Submenu { label, enabled, .. } => {
                    let is_hovered = (self.hovered == Some(idx) || active_submenu_parent_idx == Some(idx)) && *enabled;
                    if is_hovered {
                        unsafe {
                            brush.SetColor(&palette.hover_bg);
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: OUTER_PAD,
                                        top: rect.top_dip + 1.0,
                                        right: w - OUTER_PAD,
                                        bottom: rect.bottom_dip - 1.0,
                                    },
                                    radiusX: HOVER_RADIUS,
                                    radiusY: HOVER_RADIUS,
                                },
                                brush,
                            );
                        }
                    }

                    let fg = if !*enabled {
                        palette.disabled
                    } else if is_hovered {
                        palette.hover_text
                    } else {
                        palette.text
                    };

                    let label_x = OUTER_PAD + CHECK_COL_WIDTH;
                    let label_w = (w - label_x - RIGHT_PAD - CHEVRON_COL_WIDTH - OUTER_PAD).max(16.0);
                    let row_h = rect.bottom_dip - rect.top_dip;

                    if let Some(layout) = make_layout(dwrite, &fonts.item_label, label, label_w, row_h) {
                        unsafe {
                            brush.SetColor(&fg);
                            rt.DrawTextLayout(
                                D2D_POINT_2F { x: label_x, y: rect.top_dip },
                                &layout,
                                brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }

                    // Vector chevron ›
                    let cx = w - OUTER_PAD - RIGHT_PAD - 3.0;
                    let cy = (rect.top_dip + rect.bottom_dip) * 0.5;
                    let chev_color = if !*enabled {
                        palette.disabled
                    } else if is_hovered && palette.high_contrast {
                        palette.hover_text
                    } else {
                        palette.subtext
                    };
                    unsafe {
                        brush.SetColor(&chev_color);
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - 3.0, y: cy - 4.0 },
                            D2D_POINT_2F { x: cx + 1.5, y: cy },
                            brush,
                            1.3,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx + 1.5, y: cy },
                            D2D_POINT_2F { x: cx - 3.0, y: cy + 4.0 },
                            brush,
                            1.3,
                            None,
                        );
                    }
                }
            }
        }

        // Crisp 1px border for Windows 10 / Server / Wine / High Contrast.
        if draw_square_border {
            unsafe {
                brush.SetColor(&palette.border);
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: 0.5,
                        top: 0.5,
                        right: w - 0.5,
                        bottom: h - 0.5,
                    },
                    brush,
                    1.0,
                    None,
                );
            }
        }

        let _ = unsafe { rt.EndDraw(None, None) };
        let _ = DWRITE_MEASURING_MODE_NATURAL;
    }
}

struct PopupSession {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    fonts: PopupFonts,
    palette: PopupPalette,
    build_number: u32,
    hinst: HINSTANCE,
    work_area: RECT,
    main: MenuWindow,
    submenu: Option<MenuWindow>,
    open_submenu_parent_idx: Option<usize>,
    pending_submenu_idx: Option<usize>,
    selected_cmd: u32,
    done: bool,
}

impl PopupSession {
    fn is_own_hwnd(&self, hwnd: HWND) -> bool {
        if hwnd.is_null() {
            return false;
        }
        if hwnd == self.main.hwnd {
            return true;
        }
        self.submenu.as_ref().is_some_and(|s| s.hwnd == hwnd)
    }

    fn close_submenu(&mut self) {
        if !self.main.hwnd.is_null() {
            unsafe {
                KillTimer(self.main.hwnd, TIMER_SUBMENU_OPEN);
            }
        }
        self.pending_submenu_idx = None;
        if let Some(mut sub) = self.submenu.take() {
            sub.release_rt();
            if !sub.hwnd.is_null() {
                unsafe {
                    SetWindowLongPtrW(sub.hwnd, GWLP_USERDATA, 0);
                    DestroyWindow(sub.hwnd);
                }
                sub.hwnd = null_mut();
            }
        }
        self.open_submenu_parent_idx = None;
    }

    fn finish(&mut self, cmd: u32) {
        if self.done {
            return;
        }
        self.selected_cmd = cmd;
        self.done = true;
        self.close_submenu();
        self.main.release_rt();
        if !self.main.hwnd.is_null() {
            unsafe {
                SetWindowLongPtrW(self.main.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.main.hwnd);
            }
            self.main.hwnd = null_mut();
        }
    }

    fn draw_square_border(&self) -> bool {
        self.build_number < 22000 || self.palette.high_contrast
    }

    fn repaint_main(&mut self) {
        if !self.main.hwnd.is_null() {
            let sq = self.draw_square_border();
            let sub_idx = self.open_submenu_parent_idx;
            self.main.render(&self.d2d, &self.dwrite, &self.fonts, &self.palette, sq, sub_idx);
        }
    }

    fn repaint_sub(&mut self) {
        let sq = self.draw_square_border();
        if let Some(ref mut sub) = self.submenu {
            sub.render(&self.d2d, &self.dwrite, &self.fonts, &self.palette, sq, None);
        }
    }

    fn open_submenu_for(&mut self, parent_idx: usize, focus_first: bool, state_ptr: *const RefCell<PopupSession>) {
        if self.open_submenu_parent_idx == Some(parent_idx) {
            if focus_first {
                if let Some(ref mut sub) = self.submenu {
                    sub.hovered = sub.first_selectable();
                }
                self.repaint_sub();
            }
            return;
        }

        let items = match self.main.items.get(parent_idx) {
            Some(PopupItem::Submenu { enabled: true, items, .. }) => items.clone(),
            _ => {
                self.close_submenu();
                self.repaint_main();
                return;
            }
        };

        self.close_submenu();

        let mut sub = MenuWindow::new(
            &self.dwrite,
            &self.fonts,
            None,
            items,
            self.main.dpi,
            self.work_area,
            true,
        );
        if focus_first {
            sub.hovered = sub.first_selectable();
        }

        let mut main_rect: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(self.main.hwnd, &mut main_rect);
        }
        let scale = (self.main.dpi as f32) / 96.0;
        let (sw, sh) = sub.pixel_size();
        let row_top_px = main_rect.top + (self.main.rects[parent_idx].top_dip * scale).round() as i32;
        let overlap = (2.0 * scale).round() as i32;

        let x = if main_rect.right - overlap + sw <= self.work_area.right {
            main_rect.right - overlap
        } else if main_rect.left + overlap - sw >= self.work_area.left {
            main_rect.left + overlap - sw
        } else {
            (self.work_area.right - sw).max(self.work_area.left)
        };
        let mut y = row_top_px - (OUTER_PAD * scale).round() as i32;
        if y + sh > self.work_area.bottom {
            y = self.work_area.bottom - sh;
        }
        if y < self.work_area.top {
            y = self.work_area.top;
        }

        let class_w = to_wide(POPUP_CLASS_NAME);
        let title_w = to_wide("");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP,
                x,
                y,
                sw,
                sh,
                self.main.hwnd,
                null_mut(),
                self.hinst,
                state_ptr.cast(),
            )
        };
        if hwnd.is_null() {
            return;
        }
        sub.hwnd = hwnd;
        apply_dwm_frame(hwnd, &self.palette, self.build_number);
        unsafe {
            ShowWindow(hwnd, SW_SHOWNA);
        }
        self.submenu = Some(sub);
        self.open_submenu_parent_idx = Some(parent_idx);
        self.repaint_main();
        self.repaint_sub();
    }
}

fn ensure_popup_class(hinst: HINSTANCE) -> Result<(), String> {
    let class_w = to_wide(POPUP_CLASS_NAME);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(popup_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_w.as_ptr(),
        hIconSm: null_mut(),
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        if err != 1410 {
            return Err(format!("RegisterClassExW(popup) failed: {err}"));
        }
    }
    Ok(())
}

#[inline]
fn lparam_y(lparam: LPARAM) -> i32 {
    ((lparam >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn popup_wnd_proc(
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

    let user_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<PopupSession>;
    if user_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*user_ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            1
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            BeginPaint(hwnd, &mut ps);
            if let Ok(mut s) = cell.try_borrow_mut() {
                if hwnd == s.main.hwnd {
                    s.repaint_main();
                } else {
                    s.repaint_sub();
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            let y_px = lparam_y(lparam);
            if let Ok(mut s) = cell.try_borrow_mut() {
                let is_main = hwnd == s.main.hwnd;
                if is_main {
                    if !s.main.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut tme);
                        s.main.tracking_leave = true;
                    }
                    let hit = s.main.hit_test(y_px);
                    if hit != s.main.hovered {
                        s.main.hovered = hit;
                        KillTimer(s.main.hwnd, TIMER_SUBMENU_OPEN);
                        s.pending_submenu_idx = None;
                        match hit.and_then(|i| s.main.items.get(i).map(|it| (i, it))) {
                            Some((i, PopupItem::Submenu { enabled: true, .. })) => {
                                if s.open_submenu_parent_idx != Some(i) {
                                    s.pending_submenu_idx = Some(i);
                                    SetTimer(s.main.hwnd, TIMER_SUBMENU_OPEN, SUBMENU_DELAY_MS, None);
                                }
                            }
                            _ => {
                                if s.open_submenu_parent_idx.is_some() {
                                    s.close_submenu();
                                }
                            }
                        }
                        s.repaint_main();
                    }
                } else if let Some(ref mut sub) = s.submenu {
                    if !sub.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut tme);
                        sub.tracking_leave = true;
                    }
                    let hit = sub.hit_test(y_px);
                    if hit != sub.hovered {
                        sub.hovered = hit;
                        s.repaint_sub();
                    }
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                if hwnd == s.main.hwnd {
                    s.main.tracking_leave = false;
                    // Keep parent submenu item highlighted while pointer moves into the submenu.
                    if s.open_submenu_parent_idx.is_none() && s.main.hovered.is_some() {
                        s.main.hovered = None;
                        s.repaint_main();
                    }
                } else if let Some(ref mut sub) = s.submenu {
                    sub.tracking_leave = false;
                    if sub.hovered.is_some() {
                        sub.hovered = None;
                        s.repaint_sub();
                    }
                }
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_SUBMENU_OPEN {
                KillTimer(hwnd, TIMER_SUBMENU_OPEN);
                if let Ok(mut s) = cell.try_borrow_mut() {
                    if let Some(idx) = s.pending_submenu_idx.take() {
                        if s.main.hovered == Some(idx) {
                            s.open_submenu_for(idx, false, user_ptr);
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONDOWN => 0,
        WM_LBUTTONUP => {
            let y_px = lparam_y(lparam);
            if let Ok(mut s) = cell.try_borrow_mut() {
                if hwnd == s.main.hwnd {
                    if let Some(idx) = s.main.hit_test(y_px) {
                        match s.main.items.get(idx).cloned() {
                            Some(PopupItem::Action { id, enabled: true, .. }) => {
                                s.finish(id);
                            }
                            Some(PopupItem::Submenu { enabled: true, .. }) => {
                                s.open_submenu_for(idx, false, user_ptr);
                            }
                            _ => {}
                        }
                    }
                } else if let Some(hit) = s.submenu.as_ref().and_then(|sub| sub.hit_test(y_px)) {
                    if let Some(PopupItem::Action { id, enabled: true, .. }) =
                        s.submenu.as_ref().and_then(|sub| sub.items.get(hit)).cloned()
                    {
                        s.finish(id);
                    }
                }
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if let Ok(mut s) = cell.try_borrow_mut() {
                let sub_open = s.submenu.is_some();
                match vk {
                    VK_ESCAPE => {
                        if sub_open {
                            let parent = s.open_submenu_parent_idx;
                            s.close_submenu();
                            s.main.hovered = parent;
                            s.repaint_main();
                        } else {
                            s.finish(0);
                        }
                    }
                    VK_LEFT => {
                        if sub_open {
                            let parent = s.open_submenu_parent_idx;
                            s.close_submenu();
                            s.main.hovered = parent;
                            s.repaint_main();
                        }
                    }
                    VK_RIGHT => {
                        if !sub_open {
                            if let Some(idx) = s.main.hovered {
                                if matches!(
                                    s.main.items.get(idx),
                                    Some(PopupItem::Submenu { enabled: true, .. })
                                ) {
                                    s.open_submenu_for(idx, true, user_ptr);
                                }
                            }
                        }
                    }
                    VK_UP | VK_DOWN => {
                        let dir = if vk == VK_DOWN { 1 } else { -1 };
                        if sub_open {
                            if let Some(ref mut sub) = s.submenu {
                                sub.hovered = sub.step_selection(dir);
                            }
                            s.repaint_sub();
                        } else {
                            s.main.hovered = s.main.step_selection(dir);
                            s.repaint_main();
                        }
                    }
                    VK_HOME => {
                        if sub_open {
                            if let Some(ref mut sub) = s.submenu {
                                sub.hovered = sub.first_selectable();
                            }
                            s.repaint_sub();
                        } else {
                            s.main.hovered = s.main.first_selectable();
                            s.repaint_main();
                        }
                    }
                    VK_END => {
                        if sub_open {
                            if let Some(ref mut sub) = s.submenu {
                                sub.hovered = sub.last_selectable();
                            }
                            s.repaint_sub();
                        } else {
                            s.main.hovered = s.main.last_selectable();
                            s.repaint_main();
                        }
                    }
                    VK_RETURN | VK_SPACE => {
                        if sub_open {
                            let chosen = s
                                .submenu
                                .as_ref()
                                .and_then(|sub| sub.hovered.and_then(|i| sub.items.get(i).cloned()));
                            if let Some(PopupItem::Action { id, enabled: true, .. }) = chosen {
                                s.finish(id);
                            }
                        } else if let Some(idx) = s.main.hovered {
                            match s.main.items.get(idx).cloned() {
                                Some(PopupItem::Action { id, enabled: true, .. }) => {
                                    s.finish(id);
                                }
                                Some(PopupItem::Submenu { enabled: true, .. }) => {
                                    s.open_submenu_for(idx, true, user_ptr);
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                let other = lparam as HWND;
                if let Ok(mut s) = cell.try_borrow_mut() {
                    if !s.is_own_hwnd(other) {
                        s.finish(0);
                    }
                }
            }
            0
        }
        WM_DPICHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.finish(0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Shows the Direct2D Software + DirectWrite tray popup near the cursor.
/// Returns `Ok(command_id)` (`0` if dismissed) or `Err(reason)` if Direct2D/DirectWrite
/// or popup creation fails so the caller can fall back to standard `TrackPopupMenuEx`.
pub fn show_tray_popup(
    owner_hwnd_raw: isize,
    model: &PopupModel,
    theme: TrayTheme,
) -> Result<u32, String> {
    let owner_hwnd = owner_hwnd_raw as HWND;
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(null()) };
    ensure_popup_class(hinst)?;

    let d2d = create_d2d_factory()?;
    let dwrite = create_dwrite_factory()?;

    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut pt);
    }
    let dpi = get_monitor_dpi_at_point(pt);
    let work_area = get_monitor_work_area(pt);
    let palette = resolve_palette(theme);
    let build_number = rtl_get_windows_build();
    let fonts = PopupFonts::create(&dwrite, dpi)?;

    let main_win = MenuWindow::new(
        &dwrite,
        &fonts,
        Some(model.header.clone()),
        model.items.clone(),
        dpi,
        work_area,
        false,
    );
    let (pw, ph) = main_win.pixel_size();

    let mut x = pt.x;
    let mut y = pt.y - ph;
    if x + pw > work_area.right {
        x = work_area.right - pw;
    }
    if x < work_area.left {
        x = work_area.left;
    }
    if y < work_area.top {
        y = pt.y;
    }
    if y + ph > work_area.bottom {
        y = work_area.bottom - ph;
    }
    if y < work_area.top {
        y = work_area.top;
    }

    let session = Box::new(RefCell::new(PopupSession {
        d2d,
        dwrite,
        fonts,
        palette,
        build_number,
        hinst,
        work_area,
        main: main_win,
        submenu: None,
        open_submenu_parent_idx: None,
        pending_submenu_idx: None,
        selected_cmd: 0,
        done: false,
    }));
    let session_ptr: *const RefCell<PopupSession> = &*session;

    let class_w = to_wide(POPUP_CLASS_NAME);
    let title_w = to_wide("");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            x,
            y,
            pw,
            ph,
            owner_hwnd,
            null_mut(),
            hinst,
            session_ptr.cast(),
        )
    };
    if hwnd.is_null() {
        return Err("CreateWindowExW(popup) returned null".to_string());
    }

    {
        let mut s = session.borrow_mut();
        s.main.hwnd = hwnd;
        apply_dwm_frame(hwnd, &s.palette, s.build_number);
    }

    unsafe {
        SetForegroundWindow(hwnd);
        ShowWindow(hwnd, SW_SHOWNA);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
    }
    session.borrow_mut().repaint_main();

    let mut msg = unsafe { std::mem::zeroed() };
    loop {
        if session.borrow().done {
            break;
        }
        let ret = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if ret == 0 || ret == -1 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let cmd = {
        let mut s = session.borrow_mut();
        let c = s.selected_cmd;
        s.finish(c);
        c
    };
    Ok(cmd)
}
