//! Pure-Rust flat O(1) rule matcher for `kinto-core`.
//!
//! All rules are pre-compiled into a contiguous slice indexed by a flat lookup
//! table `[KeyboardProfile][AppCategory][VkCode]`. Hot-path lookups perform zero
//! heap allocations, no hashing, and no regex matching.

use crate::types::{
    vk, AppCategory, AppHint, EngineCommand, FeatureFlags, HotkeySpec, KeyboardProfile, ModMask,
    VkCode,
};

/// Number of possible Windows virtual-key codes (0..=255).
pub const VK_COUNT: usize = 256;

/// Total number of slots in the flat lookup table.
pub const SLOT_COUNT: usize = KeyboardProfile::COUNT * AppCategory::COUNT * VK_COUNT;

/// Logical macOS-style modifier flags decoupled from physical keyboard layout.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct LogicalMod(pub u8);

impl LogicalMod {
    pub const NONE: Self = Self(0);
    pub const CMD: Self = Self(1 << 0);
    pub const OPT: Self = Self(1 << 1);
    pub const CTRL: Self = Self(1 << 2);
    pub const SHIFT: Self = Self(1 << 3);

    #[inline]
    pub const fn bits(self) -> u8 {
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
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }
}

/// Bitmask helper for matching a specific [`AppHint`].
#[inline]
pub const fn hint_bit(hint: AppHint) -> u16 {
    1u16 << (hint as u8)
}

/// Parses a logical hotkey spec such as `"Cmd+Shift+Left"` or `"Opt+Backspace"`.
///
/// Modifier tokens accepted: `Cmd`/`Super`/`Win`/`Meta`, `Opt`/`Option`/`Alt`,
/// `Ctrl`/`Control`, `Shift`.
pub fn parse_logical_hotkey(raw: &str) -> Result<(LogicalMod, VkCode), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("rule 'from' specification cannot be empty".to_string());
    }

    let mut mods = LogicalMod::NONE;
    let mut main_vk: Option<VkCode> = None;

    for part in trimmed.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err(format!("empty token in rule trigger '{trimmed}'"));
        }
        match token.to_ascii_lowercase().as_str() {
            "cmd" | "super" | "win" | "meta" | "lcmd" | "rcmd" | "lwin" | "rwin" => {
                mods.insert(LogicalMod::CMD);
            }
            "opt" | "option" | "alt" | "lalt" | "ralt" => {
                mods.insert(LogicalMod::OPT);
            }
            "ctrl" | "control" | "lctrl" | "rctrl" => {
                mods.insert(LogicalMod::CTRL);
            }
            "shift" | "lshift" | "rshift" => {
                mods.insert(LogicalMod::SHIFT);
            }
            _ => {
                let parsed = crate::types::parse_vk_name(token).ok_or_else(|| {
                    format!("invalid key '{token}' in rule trigger '{trimmed}'")
                })?;
                if main_vk.is_some() {
                    return Err(format!(
                        "multiple non-modifier keys in rule trigger '{trimmed}'"
                    ));
                }
                main_vk = Some(parsed);
            }
        }
    }

    let trigger_vk = main_vk
        .ok_or_else(|| format!("rule trigger '{trimmed}' is missing a trigger key"))?;
    Ok((mods, trigger_vk))
}

/// Converts physical held modifiers into logical modifiers for a given profile.
#[inline]
pub const fn physical_to_logical(profile: KeyboardProfile, physical: ModMask) -> LogicalMod {
    let mut logical = 0u8;
    if physical.intersects(ModMask::ANY_SHIFT) {
        logical |= LogicalMod::SHIFT.0;
    }

    match profile {
        KeyboardProfile::Windows => {
            if physical.intersects(ModMask::ANY_ALT) {
                logical |= LogicalMod::CMD.0;
            }
            if physical.intersects(ModMask::ANY_WIN) || physical.contains(ModMask::RCTRL) {
                logical |= LogicalMod::OPT.0;
            }
            if physical.contains(ModMask::LCTRL) {
                logical |= LogicalMod::CTRL.0;
            }
        }
        KeyboardProfile::Apple => {
            if physical.intersects(ModMask::ANY_WIN) {
                logical |= LogicalMod::CMD.0;
            }
            if physical.intersects(ModMask::ANY_ALT) {
                logical |= LogicalMod::OPT.0;
            }
            if physical.intersects(ModMask::ANY_CTRL) {
                logical |= LogicalMod::CTRL.0;
            }
        }
        KeyboardProfile::Chromebook => {
            if physical.contains(ModMask::LALT) {
                logical |= LogicalMod::CMD.0;
            }
            if physical.intersects(ModMask::ANY_CTRL) {
                logical |= LogicalMod::OPT.0;
            }
        }
    }

    LogicalMod(logical)
}

/// One output chord step within a compiled rule.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct KeyStep {
    pub mods: ModMask,
    pub vk: VkCode,
}

impl KeyStep {
    #[inline]
    pub const fn new(mods: ModMask, vk: VkCode) -> Self {
        Self { mods, vk }
    }

    #[inline]
    pub const fn plain(vk: VkCode) -> Self {
        Self {
            mods: ModMask::NONE,
            vk,
        }
    }
}

/// Maximum number of sequential key chords in a single compiled rule.
pub const MAX_RULE_STEPS: usize = 4;

/// Action executed when a compiled rule matches.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RuleAction {
    Keys {
        steps: [KeyStep; MAX_RULE_STEPS],
        len: u8,
    },
    Command(EngineCommand),
    Suppress,
}

impl RuleAction {
    #[inline]
    pub const fn single(mods: ModMask, vk: VkCode) -> Self {
        let empty = KeyStep::plain(0);
        Self::Keys {
            steps: [KeyStep::new(mods, vk), empty, empty, empty],
            len: 1,
        }
    }

    #[inline]
    pub const fn pair(a: KeyStep, b: KeyStep) -> Self {
        let empty = KeyStep::plain(0);
        Self::Keys {
            steps: [a, b, empty, empty],
            len: 2,
        }
    }

    pub fn from_steps(slice: &[KeyStep]) -> Result<Self, String> {
        if slice.is_empty() {
            return Err("rule action must contain at least one key step".to_string());
        }
        if slice.len() > MAX_RULE_STEPS {
            return Err(format!(
                "rule action supports at most {MAX_RULE_STEPS} key steps (got {})",
                slice.len()
            ));
        }
        let mut steps = [KeyStep::plain(0); MAX_RULE_STEPS];
        for (i, step) in slice.iter().enumerate() {
            steps[i] = *step;
        }
        Ok(Self::Keys {
            steps,
            len: slice.len() as u8,
        })
    }

    #[inline]
    pub fn as_steps(steps: &[KeyStep; MAX_RULE_STEPS], len: u8) -> &[KeyStep] {
        &steps[..(len as usize).min(MAX_RULE_STEPS)]
    }
}

/// A single pre-compiled key remap rule stored inside the flat rule array.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct CompiledRule {
    pub required_mods: LogicalMod,
    /// Zero matches any [`AppHint`]; otherwise bitmask of `1 << (hint as u8)`.
    pub hint_mask: u16,
    pub is_custom: bool,
    pub action: RuleAction,
}

impl CompiledRule {
    #[inline]
    pub const fn matches(&self, logical_mods: LogicalMod, hint: AppHint) -> bool {
        if self.required_mods.0 != logical_mods.0 {
            return false;
        }
        if self.hint_mask != 0 && (self.hint_mask & hint_bit(hint)) == 0 {
            return false;
        }
        true
    }
}

/// Slice bounds into [`CompiledMatcher::rules`] for a `(profile, category, vk)` slot.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct SlotRange {
    pub start: u32,
    pub len: u16,
}

/// Pre-validated custom rule ready for compilation into [`CompiledMatcher`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomRuleSpec {
    pub profile: Option<KeyboardProfile>,
    pub category: Option<AppCategory>,
    pub required_mods: LogicalMod,
    pub trigger_vk: VkCode,
    pub action: RuleAction,
}

/// Pre-compiled flat O(1) lookup matcher.
#[derive(Clone, Debug)]
pub struct CompiledMatcher {
    slots: Box<[SlotRange; SLOT_COUNT]>,
    rules: Box<[CompiledRule]>,
}

impl Default for CompiledMatcher {
    fn default() -> Self {
        Self::compile(&FeatureFlags::default(), HotkeySpec { mods: ModMask::LCTRL, vk: vk::ESCAPE }, &[])
    }
}

#[inline]
const fn slot_index(profile: KeyboardProfile, category: AppCategory, key_vk: VkCode) -> usize {
    ((profile as usize) * AppCategory::COUNT + (category as usize)) * VK_COUNT + (key_vk as usize)
}

impl CompiledMatcher {
    /// Compiles built-in rules (respecting feature flags) plus higher-priority custom rules.
    pub fn compile(
        features: &FeatureFlags,
        launcher_target: HotkeySpec,
        custom_rules: &[CustomRuleSpec],
    ) -> Self {
        let mut buckets: Vec<Vec<CompiledRule>> = vec![Vec::new(); SLOT_COUNT];

        let mut push_rule = |profile_filter: Option<KeyboardProfile>,
                             category_filter: Option<AppCategory>,
                             trigger_vk: VkCode,
                             rule: CompiledRule| {
            let profiles: &[KeyboardProfile] = match profile_filter {
                Some(ref p) => std::slice::from_ref(p),
                None => &[
                    KeyboardProfile::Windows,
                    KeyboardProfile::Apple,
                    KeyboardProfile::Chromebook,
                ],
            };
            let categories: &[AppCategory] = match category_filter {
                Some(ref c) => std::slice::from_ref(c),
                None => &[
                    AppCategory::Gui,
                    AppCategory::Terminal,
                    AppCategory::Editor,
                    AppCategory::Browser,
                ],
            };

            for &p in profiles {
                for &c in categories {
                    if c.is_bypass() {
                        continue;
                    }
                    buckets[slot_index(p, c, trigger_vk)].push(rule);
                }
            }
        };

        let active_cats = [
            AppCategory::Gui,
            AppCategory::Terminal,
            AppCategory::Editor,
            AppCategory::Browser,
        ];
        let non_terminal_cats = [AppCategory::Gui, AppCategory::Editor, AppCategory::Browser];
        let non_editor_cats = [AppCategory::Gui, AppCategory::Terminal, AppCategory::Browser];

        let cmd = LogicalMod::CMD;
        let opt = LogicalMod::OPT;
        let ctrl = LogicalMod::CTRL;
        let shift = LogicalMod::SHIFT;

        let cmd_shift = cmd.union(shift);
        let opt_shift = opt.union(shift);
        let cmd_opt = cmd.union(opt);

        let lctrl = ModMask::LCTRL;
        let lalt = ModMask::LALT;
        let lshift = ModMask::LSHIFT;
        let lwin = ModMask::LWIN;
        let lctrl_shift = lctrl.union(lshift);
        let lctrl_alt = lctrl.union(lalt);
        let lctrl_alt_shift = lctrl.union(lalt).union(lshift);
        let lctrl_win = lctrl.union(lwin);
        let lwin_shift = lwin.union(lshift);

        let mk = |required_mods: LogicalMod, hint_mask: u16, action: RuleAction| CompiledRule {
            required_mods,
            hint_mask,
            is_custom: false,
            action,
        };

        // --- Word-wise / line-wise navigation (`features.wordwise`) ---
        if features.wordwise {
            for &cat in &active_cats {
                let c = Some(cat);
                push_rule(None, c, vk::LEFT, mk(opt, 0, RuleAction::single(lctrl, vk::LEFT)));
                push_rule(None, c, vk::LEFT, mk(opt_shift, 0, RuleAction::single(lctrl_shift, vk::LEFT)));
                push_rule(None, c, vk::RIGHT, mk(opt, 0, RuleAction::single(lctrl, vk::RIGHT)));
                push_rule(None, c, vk::RIGHT, mk(opt_shift, 0, RuleAction::single(lctrl_shift, vk::RIGHT)));
                push_rule(None, c, vk::BACK, mk(opt, 0, RuleAction::single(lctrl, vk::BACK)));
                push_rule(None, c, vk::DELETE, mk(opt, 0, RuleAction::single(lctrl, vk::DELETE)));

                push_rule(None, c, vk::LEFT, mk(cmd, 0, RuleAction::single(ModMask::NONE, vk::HOME)));
                push_rule(None, c, vk::LEFT, mk(cmd_shift, 0, RuleAction::single(lshift, vk::HOME)));
                push_rule(None, c, vk::RIGHT, mk(cmd, 0, RuleAction::single(ModMask::NONE, vk::END)));
                push_rule(None, c, vk::RIGHT, mk(cmd_shift, 0, RuleAction::single(lshift, vk::END)));

                push_rule(None, c, vk::UP, mk(cmd, 0, RuleAction::single(lctrl, vk::HOME)));
                push_rule(None, c, vk::UP, mk(cmd_shift, 0, RuleAction::single(lctrl_shift, vk::HOME)));
                push_rule(None, c, vk::DOWN, mk(cmd, 0, RuleAction::single(lctrl, vk::END)));
                push_rule(None, c, vk::DOWN, mk(cmd_shift, 0, RuleAction::single(lctrl_shift, vk::END)));

                push_rule(
                    None,
                    c,
                    vk::BACK,
                    mk(
                        cmd,
                        0,
                        RuleAction::pair(KeyStep::new(lshift, vk::HOME), KeyStep::plain(vk::DELETE)),
                    ),
                );
            }
        }

        // --- Page nav Alt+Up/Down (`features.page_nav_alt_arrows`, non-editor) ---
        if features.page_nav_alt_arrows {
            for &cat in &non_editor_cats {
                let c = Some(cat);
                push_rule(None, c, vk::UP, mk(opt, 0, RuleAction::single(ModMask::NONE, vk::PRIOR)));
                push_rule(None, c, vk::DOWN, mk(opt, 0, RuleAction::single(ModMask::NONE, vk::NEXT)));
            }
        }

        // --- Emacs navigation keys (`features.emacs_keys`, non-terminal) ---
        if features.emacs_keys {
            for &cat in &non_terminal_cats {
                let c = Some(cat);
                push_rule(None, c, vk::KEY_A, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::HOME)));
                push_rule(None, c, vk::KEY_E, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::END)));
                push_rule(None, c, vk::KEY_F, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::RIGHT)));
                push_rule(None, c, vk::KEY_B, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::LEFT)));
                push_rule(None, c, vk::KEY_N, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::DOWN)));
                push_rule(None, c, vk::KEY_P, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::UP)));
                push_rule(None, c, vk::KEY_D, mk(ctrl, 0, RuleAction::single(ModMask::NONE, vk::DELETE)));
                push_rule(
                    None,
                    c,
                    vk::KEY_K,
                    mk(
                        ctrl,
                        0,
                        RuleAction::pair(KeyStep::new(lshift, vk::END), KeyStep::plain(vk::BACK)),
                    ),
                );
            }
        }

        // --- Window shortcuts (`features.window_shortcuts`, non-bypass) ---
        if features.window_shortcuts {
            push_rule(None, None, vk::KEY_Q, mk(cmd, 0, RuleAction::single(lalt, vk::F4)));
            push_rule(
                None,
                None,
                vk::KEY_M,
                mk(cmd, 0, RuleAction::Command(EngineCommand::MinimizeActiveWindow)),
            );
            push_rule(
                None,
                None,
                vk::KEY_H,
                mk(cmd, 0, RuleAction::Command(EngineCommand::HideActiveApp)),
            );
            push_rule(None, None, vk::F3, mk(cmd, 0, RuleAction::single(lwin, vk::KEY_D)));
            push_rule(None, None, vk::ESCAPE, mk(opt, 0, RuleAction::single(ModMask::NONE, vk::PAUSE)));

            for &cat in &non_terminal_cats {
                push_rule(
                    None,
                    Some(cat),
                    vk::OEM_PERIOD,
                    mk(cmd, 0, RuleAction::single(ModMask::NONE, vk::ESCAPE)),
                );
            }
        }

        // --- Terminal shortcuts (`features.terminal_shortcuts`) ---
        if features.terminal_shortcuts {
            let t = Some(AppCategory::Terminal);
            let h_cmd = hint_bit(AppHint::Cmd);
            let h_mintty = hint_bit(AppHint::Mintty);
            let h_posix = hint_bit(AppHint::PosixTerminal);

            // Cmd+C
            push_rule(None, t, vk::KEY_C, mk(cmd, h_cmd, RuleAction::single(ModMask::NONE, vk::RETURN)));
            push_rule(None, t, vk::KEY_C, mk(cmd, h_mintty, RuleAction::single(lctrl, vk::INSERT)));
            push_rule(None, t, vk::KEY_C, mk(cmd, 0, RuleAction::single(lctrl_shift, vk::KEY_C)));

            // Cmd+V
            push_rule(None, t, vk::KEY_V, mk(cmd, h_mintty, RuleAction::single(lshift, vk::INSERT)));
            push_rule(None, t, vk::KEY_V, mk(cmd, h_posix, RuleAction::single(lctrl_shift, vk::KEY_V)));
            push_rule(None, t, vk::KEY_V, mk(cmd, 0, RuleAction::single(lctrl, vk::KEY_V)));

            // Cmd+X/A/Z/F
            push_rule(None, t, vk::KEY_X, mk(cmd, 0, RuleAction::single(lctrl_shift, vk::KEY_X)));
            push_rule(None, t, vk::KEY_A, mk(cmd, 0, RuleAction::single(lctrl_shift, vk::KEY_A)));
            push_rule(None, t, vk::KEY_Z, mk(cmd, 0, RuleAction::single(lctrl, vk::KEY_Z)));
            push_rule(None, t, vk::KEY_F, mk(cmd, 0, RuleAction::single(lctrl_shift, vk::KEY_F)));

            // Cmd+T / Cmd+W
            push_rule(None, t, vk::KEY_T, mk(cmd, h_posix, RuleAction::single(lctrl_shift, vk::KEY_T)));
            push_rule(None, t, vk::KEY_T, mk(cmd, 0, RuleAction::single(lctrl, vk::KEY_T)));
            push_rule(None, t, vk::KEY_W, mk(cmd, h_posix, RuleAction::single(lctrl_shift, vk::KEY_W)));
            push_rule(None, t, vk::KEY_W, mk(cmd, 0, RuleAction::single(lctrl, vk::KEY_W)));

            // Cmd+. -> Ctrl+C (SIGINT)
            push_rule(None, t, vk::OEM_PERIOD, mk(cmd, 0, RuleAction::single(lctrl, vk::KEY_C)));
        }

        // --- Finder mods (`features.finder_mods`, Explorer hint in Gui) ---
        if features.finder_mods {
            let g = Some(AppCategory::Gui);
            let h_exp = hint_bit(AppHint::Explorer);

            push_rule(None, g, vk::KEY_I, mk(cmd, h_exp, RuleAction::single(lalt, vk::RETURN)));
            push_rule(None, g, vk::KEY_R, mk(cmd, h_exp, RuleAction::single(ModMask::NONE, vk::F5)));
            push_rule(None, g, vk::KEY_1, mk(cmd, h_exp, RuleAction::single(lctrl_shift, vk::KEY_2)));
            push_rule(None, g, vk::KEY_2, mk(cmd, h_exp, RuleAction::single(lctrl_shift, vk::KEY_6)));
            push_rule(None, g, vk::KEY_3, mk(cmd, h_exp, RuleAction::single(lctrl_shift, vk::KEY_5)));
            push_rule(None, g, vk::KEY_4, mk(cmd, h_exp, RuleAction::single(lctrl_shift, vk::KEY_1)));
            push_rule(None, g, vk::UP, mk(cmd, h_exp, RuleAction::single(lalt, vk::UP)));
            push_rule(None, g, vk::LEFT, mk(cmd, h_exp, RuleAction::single(lalt, vk::LEFT)));
            push_rule(None, g, vk::RIGHT, mk(cmd, h_exp, RuleAction::single(lalt, vk::RIGHT)));
            push_rule(None, g, vk::OEM_4, mk(cmd, h_exp, RuleAction::single(lalt, vk::LEFT)));
            push_rule(None, g, vk::OEM_6, mk(cmd, h_exp, RuleAction::single(lalt, vk::RIGHT)));
            push_rule(None, g, vk::KEY_O, mk(cmd_shift, h_exp, RuleAction::single(lctrl, vk::RETURN)));
            push_rule(None, g, vk::BACK, mk(cmd, h_exp, RuleAction::single(ModMask::NONE, vk::DELETE)));
            push_rule(None, g, vk::DELETE, mk(cmd, h_exp, RuleAction::single(ModMask::NONE, vk::DELETE)));
            push_rule(None, g, vk::KEY_D, mk(cmd, h_exp, RuleAction::Suppress));
        }

        // --- Editor mods (`features.editor_mods`) ---
        if features.editor_mods {
            let e = Some(AppCategory::Editor);
            let h_ij = hint_bit(AppHint::IntelliJ);
            let h_sub = hint_bit(AppHint::Sublime);
            let h_vsc = hint_bit(AppHint::VsCode);

            // IntelliJ
            push_rule(None, e, vk::OEM_COMMA, mk(cmd, h_ij, RuleAction::single(lctrl_alt, vk::KEY_S)));
            push_rule(None, e, vk::OEM_1, mk(cmd, h_ij, RuleAction::single(lctrl_alt_shift, vk::KEY_S)));
            push_rule(None, e, vk::KEY_G, mk(cmd, h_ij, RuleAction::single(ModMask::NONE, vk::F3)));
            push_rule(None, e, vk::KEY_G, mk(cmd_shift, h_ij, RuleAction::single(lshift, vk::F3)));
            push_rule(None, e, vk::KEY_N, mk(cmd, h_ij, RuleAction::single(lalt, vk::INSERT)));
            push_rule(None, e, vk::KEY_O, mk(cmd, h_ij, RuleAction::single(lctrl, vk::KEY_N)));
            push_rule(None, e, vk::KEY_O, mk(cmd_shift, h_ij, RuleAction::single(lctrl_shift, vk::KEY_N)));
            push_rule(None, e, vk::KEY_W, mk(cmd, h_ij, RuleAction::single(lctrl, vk::F4)));
            push_rule(None, e, vk::BACK, mk(cmd, h_ij, RuleAction::single(lctrl, vk::KEY_Y)));
            push_rule(None, e, vk::UP, mk(opt, h_ij, RuleAction::single(lctrl, vk::KEY_W)));
            push_rule(None, e, vk::DOWN, mk(opt, h_ij, RuleAction::single(lctrl_shift, vk::KEY_W)));
            for digit in vk::KEY_0..=vk::KEY_9 {
                push_rule(None, e, digit, mk(cmd, h_ij, RuleAction::single(lalt, digit)));
            }

            // Sublime (fixes upstream inverted tab switching order)
            push_rule(None, e, vk::KEY_G, mk(cmd, h_sub, RuleAction::single(ModMask::NONE, vk::F3)));
            push_rule(None, e, vk::KEY_G, mk(cmd_shift, h_sub, RuleAction::single(lshift, vk::F3)));
            push_rule(None, e, vk::KEY_G, mk(ctrl, h_sub, RuleAction::single(lctrl, vk::KEY_G)));
            push_rule(None, e, vk::OEM_4, mk(cmd_shift, h_sub, RuleAction::single(lctrl, vk::PRIOR)));
            push_rule(None, e, vk::OEM_6, mk(cmd_shift, h_sub, RuleAction::single(lctrl, vk::NEXT)));

            // VS Code / VSCodium / Cursor / Windsurf
            push_rule(None, e, vk::KEY_P, mk(ctrl, h_vsc, RuleAction::single(ModMask::NONE, vk::UP)));
            push_rule(None, e, vk::KEY_N, mk(ctrl, h_vsc, RuleAction::single(ModMask::NONE, vk::DOWN)));
            push_rule(None, e, vk::KEY_G, mk(opt_shift, h_vsc, RuleAction::single(lctrl_shift, vk::KEY_G)));
        }

        // --- Browser nav (`features.mac_browser_nav`) ---
        if features.mac_browser_nav {
            let b = Some(AppCategory::Browser);
            push_rule(None, b, vk::OEM_4, mk(cmd, 0, RuleAction::single(lalt, vk::LEFT)));
            push_rule(None, b, vk::OEM_6, mk(cmd, 0, RuleAction::single(lalt, vk::RIGHT)));
            push_rule(None, b, vk::OEM_4, mk(cmd_shift, 0, RuleAction::single(lctrl, vk::PRIOR)));
            push_rule(None, b, vk::OEM_6, mk(cmd_shift, 0, RuleAction::single(lctrl, vk::NEXT)));
            push_rule(None, b, vk::LEFT, mk(cmd_opt, 0, RuleAction::single(lctrl, vk::PRIOR)));
            push_rule(None, b, vk::RIGHT, mk(cmd_opt, 0, RuleAction::single(lctrl, vk::NEXT)));
            push_rule(None, b, vk::KEY_I, mk(cmd_opt, 0, RuleAction::single(lctrl_shift, vk::KEY_I)));
            push_rule(None, b, vk::KEY_J, mk(cmd_opt, 0, RuleAction::single(lctrl_shift, vk::KEY_J)));
        }

        // --- EXTRA: mac_desktop_gestures (Gui and Browser ONLY; never Terminal/Editor) ---
        if features.mac_desktop_gestures {
            for cat in [AppCategory::Gui, AppCategory::Browser] {
                let c = Some(cat);
                push_rule(None, c, vk::LEFT, mk(ctrl, 0, RuleAction::single(lctrl_win, vk::LEFT)));
                push_rule(None, c, vk::RIGHT, mk(ctrl, 0, RuleAction::single(lctrl_win, vk::RIGHT)));
                push_rule(None, c, vk::UP, mk(ctrl, 0, RuleAction::single(lwin, vk::TAB)));
            }
        }

        // --- EXTRA: mac_launcher_shortcut ---
        if features.mac_launcher_shortcut {
            push_rule(
                None,
                None,
                vk::SPACE,
                mk(cmd, 0, RuleAction::single(launcher_target.mods, launcher_target.vk)),
            );
        }

        // --- EXTRA: mac_screenshot_shortcut ---
        if features.mac_screenshot_shortcut {
            push_rule(
                None,
                None,
                vk::KEY_3,
                mk(cmd_shift, 0, RuleAction::single(ModMask::NONE, vk::SNAPSHOT)),
            );
            push_rule(
                None,
                None,
                vk::KEY_4,
                mk(cmd_shift, 0, RuleAction::single(lwin_shift, vk::KEY_S)),
            );
            push_rule(
                None,
                None,
                vk::KEY_5,
                mk(cmd_shift, 0, RuleAction::single(lwin_shift, vk::KEY_S)),
            );
        }

        // --- Custom rules (highest priority) ---
        for spec in custom_rules {
            let rule = CompiledRule {
                required_mods: spec.required_mods,
                hint_mask: 0,
                is_custom: true,
                action: spec.action,
            };
            push_rule(spec.profile, spec.category, spec.trigger_vk, rule);
        }

        let mut slots = Box::new([SlotRange::default(); SLOT_COUNT]);
        let mut flat_rules = Vec::new();

        for (idx, bucket) in buckets.iter_mut().enumerate() {
            if bucket.is_empty() {
                continue;
            }
            // Most-specific first: custom > hint-specific > narrower hint mask > more mods.
            bucket.sort_by(|a, b| {
                b.is_custom
                    .cmp(&a.is_custom)
                    .then_with(|| (b.hint_mask != 0).cmp(&(a.hint_mask != 0)))
                    .then_with(|| {
                        let a_bits = if a.hint_mask == 0 {
                            u32::MAX
                        } else {
                            a.hint_mask.count_ones()
                        };
                        let b_bits = if b.hint_mask == 0 {
                            u32::MAX
                        } else {
                            b.hint_mask.count_ones()
                        };
                        a_bits.cmp(&b_bits)
                    })
                    .then_with(|| b.required_mods.count().cmp(&a.required_mods.count()))
            });

            let start = flat_rules.len() as u32;
            let len = bucket.len().min(u16::MAX as usize) as u16;
            slots[idx] = SlotRange { start, len };
            flat_rules.extend_from_slice(&bucket[..len as usize]);
        }

        Self {
            slots,
            rules: flat_rules.into_boxed_slice(),
        }
    }

    /// O(1) allocation-free lookup into the flat `[profile][category][vk]` table.
    #[inline]
    pub fn lookup(
        &self,
        profile: KeyboardProfile,
        category: AppCategory,
        key_vk: VkCode,
        logical_mods: LogicalMod,
        hint: AppHint,
    ) -> Option<&CompiledRule> {
        let range = self.slots[slot_index(profile, category, key_vk)];
        if range.len == 0 {
            return None;
        }
        let start = range.start as usize;
        let end = start + range.len as usize;
        let slice = &self.rules[start..end];
        slice.iter().find(|r| r.matches(logical_mods, hint))
    }

    /// Total number of compiled rules across all slots.
    #[inline]
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }
}
