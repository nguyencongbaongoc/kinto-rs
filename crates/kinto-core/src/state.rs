//! Hot-path engine state tracking (zero heap allocation).

use crate::types::{is_extended_vk, vk, ActionList, AppCategory, KeyboardProfile, ModMask, SynthEvent, VkCode};

/// Fixed-size 256-bit set tracking suppressed non-modifier VKs.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct VkBitset(pub [u64; 4]);

impl VkBitset {
    #[inline]
    pub const fn new() -> Self {
        Self([0; 4])
    }

    #[inline]
    pub fn insert(&mut self, code: VkCode) {
        let idx = (code >> 6) as usize;
        let bit = code & 63;
        self.0[idx] |= 1u64 << bit;
    }

    #[inline]
    pub fn remove(&mut self, code: VkCode) -> bool {
        let idx = (code >> 6) as usize;
        let bit = code & 63;
        let mask = 1u64 << bit;
        let was_set = (self.0[idx] & mask) != 0;
        self.0[idx] &= !mask;
        was_set
    }

    #[inline]
    pub const fn contains(&self, code: VkCode) -> bool {
        let idx = (code >> 6) as usize;
        let bit = code & 63;
        (self.0[idx] & (1u64 << bit)) != 0
    }

    #[inline]
    pub fn clear(&mut self) {
        self.0 = [0; 4];
    }
}

/// Pure-Rust state tracked across keyboard events.
#[derive(Clone, Debug, Default)]
pub struct EngineState {
    /// Physical modifier keys currently held down.
    pub physical_mods: ModMask,
    /// Virtual modifier keys currently held down via *synthesized* key-down events.
    pub synth_mods: ModMask,
    /// Physical modifier keys passed directly through to the OS (not remapped).
    pub passthrough_mods: ModMask,
    /// Modifiers that were involved in a remapped combo and should emit a Menu Mask Key on release.
    pub remapped_mods_used: ModMask,
    /// Active sticky switcher state (`Cmd+Tab`, `Cmd+Shift+Tab`, `Cmd+~`).
    pub switcher_active: bool,
    pub switcher_vk: VkCode,
    pub switcher_trigger_down: bool,
    pub switcher_last_activity_ms: u64,
    /// AltGr fake `LCtrl`+`RAlt` heuristic state.
    pub last_lctrl_down_ms: Option<u64>,
    pub lctrl_used_with_key: bool,
    pub altgr_active: bool,
    /// Non-modifier VKs whose key-down was suppressed/remapped so key-up is suppressed too.
    pub suppressed_keys: VkBitset,
}

impl EngineState {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Modifiers the OS currently considers held down (`synth_mods | passthrough_mods`).
    #[inline]
    pub const fn os_mods(&self) -> ModMask {
        self.synth_mods.union(self.passthrough_mods)
    }

    /// Clears all state without emitting events (used by tests or after hard reset).
    #[inline]
    pub fn clear_all(&mut self) {
        *self = Self::default();
    }
}

/// Returns `true` when releasing a Win/Alt modifier should be preceded by the Menu Mask Key.
#[inline]
pub const fn needs_menu_mask(code: VkCode) -> bool {
    matches!(code, vk::LWIN | vk::RWIN | vk::LALT | vk::RALT)
}

/// Emits a `menu_mask_vk` down+up pair if `menu_mask_vk != 0`.
#[inline]
pub fn emit_menu_mask(actions: &mut ActionList, menu_mask_vk: VkCode) {
    if menu_mask_vk != 0 {
        let ext = is_extended_vk(menu_mask_vk);
        actions.push(SynthEvent::Key {
            vk: menu_mask_vk,
            is_down: true,
            is_extended: ext,
        });
        actions.push(SynthEvent::Key {
            vk: menu_mask_vk,
            is_down: false,
            is_extended: ext,
        });
    }
}

/// Emits a modifier key-down event.
#[inline]
pub fn emit_key(actions: &mut ActionList, code: VkCode, is_down: bool) {
    actions.push(SynthEvent::Key {
        vk: code,
        is_down,
        is_extended: is_extended_vk(code),
    });
}

/// Emits key-up for a modifier, inserting the Menu Mask Key when `mask` is `true` and
/// the key is `LWin`/`RWin`/`LAlt`/`RAlt`.
#[inline]
pub fn emit_mod_up(actions: &mut ActionList, code: VkCode, menu_mask_vk: VkCode, mask: bool) {
    if mask && needs_menu_mask(code) {
        emit_menu_mask(actions, menu_mask_vk);
    }
    emit_key(actions, code, false);
}

/// Maps a single physical modifier VK to its target virtual modifier VK for `(profile, category)`.
#[inline]
pub const fn map_modifier_vk(
    profile: KeyboardProfile,
    category: AppCategory,
    phys_vk: VkCode,
) -> VkCode {
    if category.is_bypass() {
        return phys_vk;
    }
    let is_term = matches!(category, AppCategory::Terminal);

    match profile {
        KeyboardProfile::Windows => match phys_vk {
            vk::LALT => {
                if is_term {
                    vk::RCTRL
                } else {
                    vk::LCTRL
                }
            }
            vk::RALT => vk::RCTRL,
            vk::LWIN => vk::LALT,
            vk::LCTRL => {
                if is_term {
                    vk::LCTRL
                } else {
                    vk::LWIN
                }
            }
            vk::RCTRL => vk::RALT,
            other => other,
        },
        KeyboardProfile::Apple => match phys_vk {
            vk::LWIN => {
                if is_term {
                    vk::RCTRL
                } else {
                    vk::LCTRL
                }
            }
            vk::RWIN => vk::RCTRL,
            vk::LALT => vk::LALT,
            vk::RALT => vk::RALT,
            vk::LCTRL => {
                if is_term {
                    vk::LCTRL
                } else {
                    vk::LWIN
                }
            }
            other => other,
        },
        KeyboardProfile::Chromebook => match phys_vk {
            vk::LALT => {
                if is_term {
                    vk::RCTRL
                } else {
                    vk::LCTRL
                }
            }
            vk::LCTRL => vk::LALT,
            vk::RCTRL => vk::RALT,
            other => other,
        },
    }
}

/// Deterministic order for releasing/pressing virtual modifiers.
pub const MOD_ORDER: [VkCode; 8] = [
    vk::LCTRL,
    vk::RCTRL,
    vk::LALT,
    vk::RALT,
    vk::LWIN,
    vk::RWIN,
    vk::LSHIFT,
    vk::RSHIFT,
];

/// Computes the target virtual modifier bitmask for all currently held physical modifiers.
#[inline]
pub fn compute_target_virtual_mods(
    profile: KeyboardProfile,
    category: AppCategory,
    physical_mods: ModMask,
) -> ModMask {
    let mut target = ModMask::NONE;
    for &phys_vk in &MOD_ORDER {
        let bit = ModMask::from_vk(phys_vk);
        if physical_mods.contains(bit) {
            let virt_vk = map_modifier_vk(profile, category, phys_vk);
            target.insert(ModMask::from_vk(virt_vk));
        }
    }
    target
}
