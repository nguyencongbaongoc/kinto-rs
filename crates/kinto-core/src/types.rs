//! Core domain types for `kinto-rs`.
//!
//! This module is strictly pure Rust (no Win32 dependencies) and defines the
//! frozen contract shared between `kinto-core` and `kinto-app`.

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::fmt;
use std::str::FromStr;

/// Marker placed into `dwExtraInfo` of every synthesized input event so the
/// low-level hooks can reliably skip self-generated events without ignoring
/// externally injected events from remote desktop clients (Parsec/Moonlight/RDP).
pub const KINTO_EXTRA_INFO: usize = 0x4B49_4E54_4F5F_5253; // "KINTO_RS"

/// Windows virtual-key code (0..=255).
pub type VkCode = u8;

/// Windows Virtual-Key (VK_*) constants used across `kinto-core` and `kinto-app`.
pub mod vk {
    use super::VkCode;

    pub const BACK: VkCode = 0x08;
    pub const TAB: VkCode = 0x09;
    pub const RETURN: VkCode = 0x0D;
    pub const SHIFT: VkCode = 0x10;
    pub const CONTROL: VkCode = 0x11;
    pub const MENU: VkCode = 0x12;
    pub const PAUSE: VkCode = 0x13;
    pub const CAPITAL: VkCode = 0x14;
    pub const ESCAPE: VkCode = 0x1B;
    pub const SPACE: VkCode = 0x20;
    pub const PRIOR: VkCode = 0x21; // Page Up
    pub const NEXT: VkCode = 0x22; // Page Down
    pub const END: VkCode = 0x23;
    pub const HOME: VkCode = 0x24;
    pub const LEFT: VkCode = 0x25;
    pub const UP: VkCode = 0x26;
    pub const RIGHT: VkCode = 0x27;
    pub const DOWN: VkCode = 0x28;
    pub const SNAPSHOT: VkCode = 0x2C; // PrintScreen
    pub const INSERT: VkCode = 0x2D;
    pub const DELETE: VkCode = 0x2E;

    pub const KEY_0: VkCode = 0x30;
    pub const KEY_1: VkCode = 0x31;
    pub const KEY_2: VkCode = 0x32;
    pub const KEY_3: VkCode = 0x33;
    pub const KEY_4: VkCode = 0x34;
    pub const KEY_5: VkCode = 0x35;
    pub const KEY_6: VkCode = 0x36;
    pub const KEY_7: VkCode = 0x37;
    pub const KEY_8: VkCode = 0x38;
    pub const KEY_9: VkCode = 0x39;

    pub const KEY_A: VkCode = 0x41;
    pub const KEY_B: VkCode = 0x42;
    pub const KEY_C: VkCode = 0x43;
    pub const KEY_D: VkCode = 0x44;
    pub const KEY_E: VkCode = 0x45;
    pub const KEY_F: VkCode = 0x46;
    pub const KEY_G: VkCode = 0x47;
    pub const KEY_H: VkCode = 0x48;
    pub const KEY_I: VkCode = 0x49;
    pub const KEY_J: VkCode = 0x4A;
    pub const KEY_K: VkCode = 0x4B;
    pub const KEY_L: VkCode = 0x4C;
    pub const KEY_M: VkCode = 0x4D;
    pub const KEY_N: VkCode = 0x4E;
    pub const KEY_O: VkCode = 0x4F;
    pub const KEY_P: VkCode = 0x50;
    pub const KEY_Q: VkCode = 0x51;
    pub const KEY_R: VkCode = 0x52;
    pub const KEY_S: VkCode = 0x53;
    pub const KEY_T: VkCode = 0x54;
    pub const KEY_U: VkCode = 0x55;
    pub const KEY_V: VkCode = 0x56;
    pub const KEY_W: VkCode = 0x57;
    pub const KEY_X: VkCode = 0x58;
    pub const KEY_Y: VkCode = 0x59;
    pub const KEY_Z: VkCode = 0x5A;

    pub const LWIN: VkCode = 0x5B;
    pub const RWIN: VkCode = 0x5C;
    pub const APPS: VkCode = 0x5D;

    pub const NUMPAD_ADD: VkCode = 0x6B;
    pub const NUMPAD_SUB: VkCode = 0x6D;
    pub const DIVIDE: VkCode = 0x6F;

    pub const F1: VkCode = 0x70;
    pub const F2: VkCode = 0x71;
    pub const F3: VkCode = 0x72;
    pub const F4: VkCode = 0x73;
    pub const F5: VkCode = 0x74;
    pub const F6: VkCode = 0x75;
    pub const F7: VkCode = 0x76;
    pub const F8: VkCode = 0x77;
    pub const F9: VkCode = 0x78;
    pub const F10: VkCode = 0x79;
    pub const F11: VkCode = 0x7A;
    pub const F12: VkCode = 0x7B;
    pub const F13: VkCode = 0x7C;
    pub const F14: VkCode = 0x7D;
    pub const F15: VkCode = 0x7E;
    pub const F16: VkCode = 0x7F;
    pub const F17: VkCode = 0x80;
    pub const F18: VkCode = 0x81;
    pub const F19: VkCode = 0x82;
    pub const F20: VkCode = 0x83;
    pub const F21: VkCode = 0x84;
    pub const F22: VkCode = 0x85;
    pub const F23: VkCode = 0x86;
    pub const F24: VkCode = 0x87;

    pub const NUMLOCK: VkCode = 0x90;

    pub const LSHIFT: VkCode = 0xA0;
    pub const RSHIFT: VkCode = 0xA1;
    pub const LCTRL: VkCode = 0xA2;
    pub const RCTRL: VkCode = 0xA3;
    pub const LALT: VkCode = 0xA4;
    pub const RALT: VkCode = 0xA5;

    pub const OEM_1: VkCode = 0xBA; // ;:
    pub const OEM_PLUS: VkCode = 0xBB; // =+
    pub const OEM_COMMA: VkCode = 0xBC; // ,<
    pub const OEM_MINUS: VkCode = 0xBD; // -_
    pub const OEM_PERIOD: VkCode = 0xBE; // .>
    pub const OEM_2: VkCode = 0xBF; // /?
    pub const OEM_3: VkCode = 0xC0; // `~
    pub const OEM_4: VkCode = 0xDB; // [{
    pub const OEM_5: VkCode = 0xDC; // \|
    pub const OEM_6: VkCode = 0xDD; // ]}
    pub const OEM_7: VkCode = 0xDE; // '"

    /// Default unassigned VK used as menu mask key (matches AHK `#MenuMaskKey` approach).
    pub const DEFAULT_MENU_MASK: VkCode = 0xE8;
}

/// Returns `true` for keys that require `KEYEVENTF_EXTENDEDKEY` when synthesized.
#[inline]
pub const fn is_extended_vk(code: VkCode) -> bool {
    matches!(
        code,
        vk::LEFT
            | vk::RIGHT
            | vk::UP
            | vk::DOWN
            | vk::HOME
            | vk::END
            | vk::PRIOR
            | vk::NEXT
            | vk::INSERT
            | vk::DELETE
            | vk::RCTRL
            | vk::RALT
            | vk::LWIN
            | vk::RWIN
            | vk::APPS
            | vk::NUMLOCK
            | vk::DIVIDE
            | vk::SNAPSHOT
    )
}

/// Returns `true` if `code` is one of the eight left/right modifier VKs.
#[inline]
pub const fn is_modifier_vk(code: VkCode) -> bool {
    matches!(
        code,
        vk::LCTRL
            | vk::RCTRL
            | vk::LALT
            | vk::RALT
            | vk::LSHIFT
            | vk::RSHIFT
            | vk::LWIN
            | vk::RWIN
    )
}

/// Parses a human-readable VK name or hex code (`"0xE8"`) into a [`VkCode`].
pub fn parse_vk_name(raw: &str) -> Option<VkCode> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() || hex.len() > 2 {
            return None;
        }
        let val = u8::from_str_radix(hex, 16).ok()?;
        return if val == 0 { None } else { Some(val) };
    }

    if s.len() == 1 {
        let b = s.as_bytes()[0];
        return match b {
            b'a'..=b'z' => Some(b.to_ascii_uppercase()),
            b'A'..=b'Z' | b'0'..=b'9' => Some(b),
            b'[' | b'{' => Some(vk::OEM_4),
            b']' | b'}' => Some(vk::OEM_6),
            b'`' | b'~' => Some(vk::OEM_3),
            b'.' | b'>' => Some(vk::OEM_PERIOD),
            b',' | b'<' => Some(vk::OEM_COMMA),
            b';' | b':' => Some(vk::OEM_1),
            b'\'' | b'"' => Some(vk::OEM_7),
            b'-' | b'_' => Some(vk::OEM_MINUS),
            b'=' | b'+' => Some(vk::OEM_PLUS),
            b'/' | b'?' => Some(vk::OEM_2),
            b'\\' | b'|' => Some(vk::OEM_5),
            _ => None,
        };
    }

    match s.to_ascii_lowercase().as_str() {
        "space" => Some(vk::SPACE),
        "tab" => Some(vk::TAB),
        "enter" | "return" => Some(vk::RETURN),
        "esc" | "escape" => Some(vk::ESCAPE),
        "backspace" | "back" | "bs" => Some(vk::BACK),
        "delete" | "del" => Some(vk::DELETE),
        "insert" | "ins" => Some(vk::INSERT),
        "home" => Some(vk::HOME),
        "end" => Some(vk::END),
        "pgup" | "pageup" | "prior" => Some(vk::PRIOR),
        "pgdn" | "pagedown" | "next" => Some(vk::NEXT),
        "left" => Some(vk::LEFT),
        "right" => Some(vk::RIGHT),
        "up" => Some(vk::UP),
        "down" => Some(vk::DOWN),
        "printscreen" | "prtsc" | "prtscr" | "snapshot" => Some(vk::SNAPSHOT),
        "pause" | "break" => Some(vk::PAUSE),
        "capslock" | "capital" | "caps" => Some(vk::CAPITAL),
        "apps" | "menu" => Some(vk::APPS),
        "numlock" => Some(vk::NUMLOCK),
        "numpadadd" => Some(vk::NUMPAD_ADD),
        "numpadsub" => Some(vk::NUMPAD_SUB),
        "divide" | "numpaddiv" => Some(vk::DIVIDE),
        "lctrl" | "leftctrl" | "lcontrol" => Some(vk::LCTRL),
        "rctrl" | "rightctrl" | "rcontrol" => Some(vk::RCTRL),
        "lalt" | "leftalt" | "lmenu" => Some(vk::LALT),
        "ralt" | "rightalt" | "rmenu" => Some(vk::RALT),
        "lshift" | "leftshift" => Some(vk::LSHIFT),
        "rshift" | "rightshift" => Some(vk::RSHIFT),
        "lwin" | "leftwin" | "lsuper" | "lcmd" => Some(vk::LWIN),
        "rwin" | "rightwin" | "rsuper" | "rcmd" => Some(vk::RWIN),
        "f1" => Some(vk::F1),
        "f2" => Some(vk::F2),
        "f3" => Some(vk::F3),
        "f4" => Some(vk::F4),
        "f5" => Some(vk::F5),
        "f6" => Some(vk::F6),
        "f7" => Some(vk::F7),
        "f8" => Some(vk::F8),
        "f9" => Some(vk::F9),
        "f10" => Some(vk::F10),
        "f11" => Some(vk::F11),
        "f12" => Some(vk::F12),
        "f13" => Some(vk::F13),
        "f14" => Some(vk::F14),
        "f15" => Some(vk::F15),
        "f16" => Some(vk::F16),
        "f17" => Some(vk::F17),
        "f18" => Some(vk::F18),
        "f19" => Some(vk::F19),
        "f20" => Some(vk::F20),
        "f21" => Some(vk::F21),
        "f22" => Some(vk::F22),
        "f23" => Some(vk::F23),
        "f24" => Some(vk::F24),
        "grave" | "backtick" | "tilde" => Some(vk::OEM_3),
        "lbracket" => Some(vk::OEM_4),
        "rbracket" => Some(vk::OEM_6),
        "semicolon" => Some(vk::OEM_1),
        "quote" | "apostrophe" => Some(vk::OEM_7),
        "comma" => Some(vk::OEM_COMMA),
        "period" | "dot" => Some(vk::OEM_PERIOD),
        "minus" | "hyphen" => Some(vk::OEM_MINUS),
        "plus" | "equal" | "equals" => Some(vk::OEM_PLUS),
        "slash" => Some(vk::OEM_2),
        "backslash" => Some(vk::OEM_5),
        _ => None,
    }
}

/// Returns a display name for common Windows VK codes.
pub fn vk_name(code: VkCode) -> &'static str {
    match code {
        vk::BACK => "Backspace",
        vk::TAB => "Tab",
        vk::RETURN => "Enter",
        vk::PAUSE => "Pause",
        vk::CAPITAL => "CapsLock",
        vk::ESCAPE => "Esc",
        vk::SPACE => "Space",
        vk::PRIOR => "PgUp",
        vk::NEXT => "PgDn",
        vk::END => "End",
        vk::HOME => "Home",
        vk::LEFT => "Left",
        vk::UP => "Up",
        vk::RIGHT => "Right",
        vk::DOWN => "Down",
        vk::SNAPSHOT => "PrintScreen",
        vk::INSERT => "Insert",
        vk::DELETE => "Delete",
        vk::KEY_0 => "0",
        vk::KEY_1 => "1",
        vk::KEY_2 => "2",
        vk::KEY_3 => "3",
        vk::KEY_4 => "4",
        vk::KEY_5 => "5",
        vk::KEY_6 => "6",
        vk::KEY_7 => "7",
        vk::KEY_8 => "8",
        vk::KEY_9 => "9",
        vk::KEY_A => "A",
        vk::KEY_B => "B",
        vk::KEY_C => "C",
        vk::KEY_D => "D",
        vk::KEY_E => "E",
        vk::KEY_F => "F",
        vk::KEY_G => "G",
        vk::KEY_H => "H",
        vk::KEY_I => "I",
        vk::KEY_J => "J",
        vk::KEY_K => "K",
        vk::KEY_L => "L",
        vk::KEY_M => "M",
        vk::KEY_N => "N",
        vk::KEY_O => "O",
        vk::KEY_P => "P",
        vk::KEY_Q => "Q",
        vk::KEY_R => "R",
        vk::KEY_S => "S",
        vk::KEY_T => "T",
        vk::KEY_U => "U",
        vk::KEY_V => "V",
        vk::KEY_W => "W",
        vk::KEY_X => "X",
        vk::KEY_Y => "Y",
        vk::KEY_Z => "Z",
        vk::LWIN => "LWin",
        vk::RWIN => "RWin",
        vk::APPS => "Apps",
        vk::NUMPAD_ADD => "NumpadAdd",
        vk::NUMPAD_SUB => "NumpadSub",
        vk::DIVIDE => "NumpadDivide",
        vk::F1 => "F1",
        vk::F2 => "F2",
        vk::F3 => "F3",
        vk::F4 => "F4",
        vk::F5 => "F5",
        vk::F6 => "F6",
        vk::F7 => "F7",
        vk::F8 => "F8",
        vk::F9 => "F9",
        vk::F10 => "F10",
        vk::F11 => "F11",
        vk::F12 => "F12",
        vk::F13 => "F13",
        vk::F14 => "F14",
        vk::F15 => "F15",
        vk::F16 => "F16",
        vk::F17 => "F17",
        vk::F18 => "F18",
        vk::F19 => "F19",
        vk::F20 => "F20",
        vk::F21 => "F21",
        vk::F22 => "F22",
        vk::F23 => "F23",
        vk::F24 => "F24",
        vk::NUMLOCK => "NumLock",
        vk::LSHIFT => "LShift",
        vk::RSHIFT => "RShift",
        vk::LCTRL => "LCtrl",
        vk::RCTRL => "RCtrl",
        vk::LALT => "LAlt",
        vk::RALT => "RAlt",
        vk::OEM_1 => ";",
        vk::OEM_PLUS => "=",
        vk::OEM_COMMA => ",",
        vk::OEM_MINUS => "-",
        vk::OEM_PERIOD => ".",
        vk::OEM_2 => "/",
        vk::OEM_3 => "`",
        vk::OEM_4 => "[",
        vk::OEM_5 => "\\",
        vk::OEM_6 => "]",
        vk::OEM_7 => "'",
        vk::DEFAULT_MENU_MASK => "MenuMask",
        _ => "Unknown",
    }
}

/// Bitmask tracking the eight individual left/right modifier keys.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct ModMask(pub u16);

impl ModMask {
    pub const NONE: Self = Self(0);
    pub const LCTRL: Self = Self(1 << 0);
    pub const RCTRL: Self = Self(1 << 1);
    pub const LALT: Self = Self(1 << 2);
    pub const RALT: Self = Self(1 << 3);
    pub const LSHIFT: Self = Self(1 << 4);
    pub const RSHIFT: Self = Self(1 << 5);
    pub const LWIN: Self = Self(1 << 6);
    pub const RWIN: Self = Self(1 << 7);

    pub const ANY_CTRL: Self = Self(Self::LCTRL.0 | Self::RCTRL.0);
    pub const ANY_ALT: Self = Self(Self::LALT.0 | Self::RALT.0);
    pub const ANY_SHIFT: Self = Self(Self::LSHIFT.0 | Self::RSHIFT.0);
    pub const ANY_WIN: Self = Self(Self::LWIN.0 | Self::RWIN.0);

    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    #[inline]
    pub const fn has_ctrl(self) -> bool {
        self.intersects(Self::ANY_CTRL)
    }

    #[inline]
    pub const fn has_alt(self) -> bool {
        self.intersects(Self::ANY_ALT)
    }

    #[inline]
    pub const fn has_shift(self) -> bool {
        self.intersects(Self::ANY_SHIFT)
    }

    #[inline]
    pub const fn has_win(self) -> bool {
        self.intersects(Self::ANY_WIN)
    }

    #[inline]
    pub const fn from_vk(code: VkCode) -> Self {
        match code {
            vk::LCTRL => Self::LCTRL,
            vk::RCTRL => Self::RCTRL,
            vk::LALT => Self::LALT,
            vk::RALT => Self::RALT,
            vk::LSHIFT => Self::LSHIFT,
            vk::RSHIFT => Self::RSHIFT,
            vk::LWIN => Self::LWIN,
            vk::RWIN => Self::RWIN,
            _ => Self::NONE,
        }
    }

    /// Returns the concrete modifier VKs set in this bitmask in deterministic order.
    pub fn to_vks(self) -> SmallVec<[VkCode; 8]> {
        let mut out = SmallVec::new();
        for (bit, code) in [
            (Self::LCTRL, vk::LCTRL),
            (Self::RCTRL, vk::RCTRL),
            (Self::LALT, vk::LALT),
            (Self::RALT, vk::RALT),
            (Self::LSHIFT, vk::LSHIFT),
            (Self::RSHIFT, vk::RSHIFT),
            (Self::LWIN, vk::LWIN),
            (Self::RWIN, vk::RWIN),
        ] {
            if self.contains(bit) {
                out.push(code);
            }
        }
        out
    }
}

/// Physical keyboard layout profile.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyboardProfile {
    #[default]
    Windows = 0,
    Apple = 1,
    Chromebook = 2,
}

impl KeyboardProfile {
    pub const COUNT: usize = 3;

    #[inline]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Windows),
            1 => Some(Self::Apple),
            2 => Some(Self::Chromebook),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Apple => "apple",
            Self::Chromebook => "chromebook",
        }
    }

    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Apple => "Apple",
            Self::Chromebook => "Chromebook",
        }
    }

    #[inline]
    pub const fn next_profile(self) -> Self {
        match self {
            Self::Windows => Self::Apple,
            Self::Apple => Self::Chromebook,
            Self::Chromebook => Self::Windows,
        }
    }
}

impl FromStr for KeyboardProfile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "windows" | "win" => Ok(Self::Windows),
            "apple" | "mac" | "macos" => Ok(Self::Apple),
            "chromebook" | "chrome" | "cb" => Ok(Self::Chromebook),
            other => Err(format!(
                "unknown keyboard profile '{other}' (expected: windows, apple, chromebook)"
            )),
        }
    }
}

impl fmt::Display for KeyboardProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Active foreground application classification.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    #[default]
    Gui = 0,
    Terminal = 1,
    Editor = 2,
    Browser = 3,
    RemoteBypass = 4,
    GameBypass = 5,
    Ignored = 6,
}

impl AppCategory {
    pub const COUNT: usize = 7;

    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Gui,
            1 => Self::Terminal,
            2 => Self::Editor,
            3 => Self::Browser,
            4 => Self::RemoteBypass,
            5 => Self::GameBypass,
            6 => Self::Ignored,
            _ => Self::Gui,
        }
    }

    #[inline]
    pub const fn is_bypass(self) -> bool {
        matches!(self, Self::RemoteBypass | Self::GameBypass | Self::Ignored)
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gui => "GUI",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Browser => "Browser",
            Self::RemoteBypass => "RemoteBypass",
            Self::GameBypass => "GameBypass",
            Self::Ignored => "Ignored",
        }
    }
}

impl fmt::Display for AppCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fine-grained app hint used by rule matching without heap allocations.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum AppHint {
    #[default]
    None = 0,
    PosixTerminal = 1,
    ConEmu = 2,
    Cmd = 3,
    Mintty = 4,
    VsCode = 5,
    Sublime = 6,
    IntelliJ = 7,
    Explorer = 8,
    Firefox = 9,
    Chromium = 10,
    Opera = 11,
}

impl AppHint {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::PosixTerminal,
            2 => Self::ConEmu,
            3 => Self::Cmd,
            4 => Self::Mintty,
            5 => Self::VsCode,
            6 => Self::Sublime,
            7 => Self::IntelliJ,
            8 => Self::Explorer,
            9 => Self::Firefox,
            10 => Self::Chromium,
            11 => Self::Opera,
            _ => Self::None,
        }
    }
}

/// Compact context snapshot passed lock-free into the keyboard hook via `AtomicU32`.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ActiveContext {
    pub category: AppCategory,
    pub hint: AppHint,
    pub is_fullscreen: bool,
    pub is_remote_session: bool,
}

impl ActiveContext {
    #[inline]
    pub const fn pack(self) -> u32 {
        (self.category as u32)
            | ((self.hint as u32) << 8)
            | ((self.is_fullscreen as u32) << 16)
            | ((self.is_remote_session as u32) << 17)
    }

    #[inline]
    pub const fn unpack(bits: u32) -> Self {
        Self {
            category: AppCategory::from_u8((bits & 0xFF) as u8),
            hint: AppHint::from_u8(((bits >> 8) & 0xFF) as u8),
            is_fullscreen: ((bits >> 16) & 1) != 0,
            is_remote_session: ((bits >> 17) & 1) != 0,
        }
    }
}

/// Behavior when running inside a Windows Remote Desktop (RDP) session.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteSessionMode {
    #[default]
    Keep,
    Apple,
    Passthrough,
}

impl RemoteSessionMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Apple => "apple",
            Self::Passthrough => "passthrough",
        }
    }
}

/// System Tray popup theme preference on Windows (ignored silently on Linux).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum TrayTheme {
    #[default]
    Auto,
    Dark,
    Light,
    Native,
}

impl TrayTheme {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Native => "native",
        }
    }
}

impl FromStr for TrayTheme {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "dark" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            "native" => Ok(Self::Native),
            other => Err(format!(
                "invalid tray_theme '{other}' (expected: auto, dark, light, native)"
            )),
        }
    }
}

impl fmt::Display for TrayTheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Incoming keyboard event from `WH_KEYBOARD_LL` (or unit tests).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct KeyEvent {
    pub vk: VkCode,
    pub scan_code: u16,
    pub is_down: bool,
    pub is_extended: bool,
    pub is_injected: bool,
    pub extra_info: usize,
    pub timestamp_ms: u64,
}

/// High-level action requested by the mapper for the Win32 host to perform.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum EngineCommand {
    ToggleEnabled = 0,
    CycleProfile = 1,
    UnstickModifiers = 2,
    MinimizeActiveWindow = 3,
    HideActiveApp = 4,
}

impl EngineCommand {
    #[inline]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::ToggleEnabled),
            1 => Some(Self::CycleProfile),
            2 => Some(Self::UnstickModifiers),
            3 => Some(Self::MinimizeActiveWindow),
            4 => Some(Self::HideActiveApp),
            _ => None,
        }
    }
}

/// Output instruction produced by `kinto-core::Engine::process_key`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SynthEvent {
    PassThrough,
    Suppress,
    Key {
        vk: VkCode,
        is_down: bool,
        is_extended: bool,
    },
    Command(EngineCommand),
}

/// Inline action buffer (zero heap allocation on the hot path).
pub type ActionList = SmallVec<[SynthEvent; 16]>;

/// Parsed hotkey combination (e.g. `Ctrl+Alt+Shift+K`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct HotkeySpec {
    pub mods: ModMask,
    pub vk: VkCode,
}

impl HotkeySpec {
    /// Parses `"Ctrl+Alt+Shift+K"` style specification.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("hotkey specification cannot be empty".to_string());
        }

        let mut mods = ModMask::NONE;
        let mut main_vk: Option<VkCode> = None;

        for part in trimmed.split('+') {
            let token = part.trim();
            if token.is_empty() {
                return Err(format!("empty token in hotkey '{trimmed}'"));
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods.insert(ModMask::LCTRL),
                "lctrl" | "leftctrl" => mods.insert(ModMask::LCTRL),
                "rctrl" | "rightctrl" => mods.insert(ModMask::RCTRL),
                "alt" | "opt" | "option" => mods.insert(ModMask::LALT),
                "lalt" | "leftalt" => mods.insert(ModMask::LALT),
                "ralt" | "rightalt" => mods.insert(ModMask::RALT),
                "shift" => mods.insert(ModMask::LSHIFT),
                "lshift" | "leftshift" => mods.insert(ModMask::LSHIFT),
                "rshift" | "rightshift" => mods.insert(ModMask::RSHIFT),
                "win" | "super" | "cmd" | "meta" | "lwin" => mods.insert(ModMask::LWIN),
                "rwin" | "rcmd" => mods.insert(ModMask::RWIN),
                _ => {
                    let parsed = parse_vk_name(token)
                        .ok_or_else(|| format!("invalid key '{token}' in hotkey '{trimmed}'"))?;
                    if main_vk.is_some() {
                        return Err(format!(
                            "multiple non-modifier keys in hotkey '{trimmed}'"
                        ));
                    }
                    main_vk = Some(parsed);
                }
            }
        }

        let vk = main_vk
            .ok_or_else(|| format!("hotkey '{trimmed}' is missing a trigger key"))?;
        Ok(Self { mods, vk })
    }

    /// Formats the hotkey for tray menu display.
    pub fn format_display(&self) -> String {
        let mut parts: SmallVec<[&str; 5]> = SmallVec::new();
        if self.mods.has_ctrl() {
            parts.push("Ctrl");
        }
        if self.mods.has_alt() {
            parts.push("Alt");
        }
        if self.mods.has_shift() {
            parts.push("Shift");
        }
        if self.mods.has_win() {
            parts.push("Win");
        }
        parts.push(vk_name(self.vk));
        parts.join("+")
    }
}

/// Optional lazy mouse hook configuration.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseConfig {
    pub enable_mouse_hook: bool,
    pub natural_scroll: bool,
    pub natural_hscroll: bool,
    pub cmd_scroll_zoom: bool,
}

impl Default for MouseConfig {
    fn default() -> Self {
        Self {
            enable_mouse_hook: false,
            natural_scroll: true,
            natural_hscroll: false,
            cmd_scroll_zoom: true,
        }
    }
}

/// Configurable feature toggles under `[features]`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureFlags {
    pub wordwise: bool,
    pub emacs_keys: bool,
    pub window_shortcuts: bool,
    pub terminal_shortcuts: bool,
    pub finder_mods: bool,
    pub editor_mods: bool,
    pub page_nav_alt_arrows: bool,
    pub mac_browser_nav: bool,
    pub mac_desktop_gestures: bool,
    pub mac_launcher_shortcut: bool,
    pub launcher_target: String,
    pub mac_screenshot_shortcut: bool,
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            wordwise: true,
            emacs_keys: true,
            window_shortcuts: true,
            terminal_shortcuts: true,
            finder_mods: true,
            editor_mods: true,
            page_nav_alt_arrows: true,
            mac_browser_nav: true,
            mac_desktop_gestures: false,
            mac_launcher_shortcut: true,
            launcher_target: "Ctrl+Esc".to_string(),
            mac_screenshot_shortcut: true,
        }
    }
}
