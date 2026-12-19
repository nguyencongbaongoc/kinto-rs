//! Pure-Rust keyboard remapping engine (`kinto-core`).
//!
//! Hot-path methods (`process_key`, `tick`, `on_context_change`, `reset_modifiers`)
//! perform zero heap allocations and use a flat O(1) lookup table.

use crate::config::CompiledConfig;
use crate::matcher::{physical_to_logical, LogicalMod, RuleAction};
use crate::state::{
    compute_target_virtual_mods, emit_key, emit_mod_up, map_modifier_vk, EngineState, MOD_ORDER,
};
use crate::types::{
    is_modifier_vk, vk, ActionList, ActiveContext, EngineCommand, HotkeySpec, KeyEvent,
    KeyboardProfile, ModMask, SynthEvent, VkCode, KINTO_EXTRA_INFO,
};

/// Scan code emitted by Windows for the synthetic `LCtrl` half of `AltGr`.
const ALTGR_FAKE_LCTRL_SCAN: u16 = 0x21D;

/// Maximum interval (ms) between `LCtrl` down and `RAlt` down to treat as `AltGr`.
const ALTGR_PAIR_WINDOW_MS: u64 = 25;

/// Stateful, pure-Rust keyboard remapping engine.
#[derive(Clone, Debug, Default)]
pub struct Engine {
    pub state: EngineState,
}

impl Engine {
    /// Creates a new engine with empty modifier and switcher state.
    pub fn new() -> Self {
        Self {
            state: EngineState::new(),
        }
    }

    /// Processes one incoming keyboard event and returns synthesized actions.
    ///
    /// Strictly zero heap allocations on the hot path.
    pub fn process_key(
        &mut self,
        event: KeyEvent,
        ctx: ActiveContext,
        profile: KeyboardProfile,
        config: &CompiledConfig,
    ) -> ActionList {
        let mut actions = ActionList::new();

        // 1. Always pass through our own synthesized events (no feedback loop).
        if event.extra_info == KINTO_EXTRA_INFO {
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        // 2. Optionally pass through externally injected events (default false so
        //    Parsec / Moonlight / RDP / Deskflow coming from Mac work out of the box).
        if event.is_injected && config.ignore_external_injected {
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        let mask_vk = config.menu_mask_vk;

        // 3. Handle modifier keys (physical tracking, AltGr heuristic, sticky switcher release).
        if is_modifier_vk(event.vk) {
            return self.handle_modifier(event, ctx, profile, config, mask_vk);
        }

        // Non-modifier key pressed -> breaks any pending AltGr LCtrl-only window.
        if event.is_down {
            self.state.last_lctrl_down_ms = None;
            if self.state.physical_mods.contains(ModMask::LCTRL) {
                self.state.lctrl_used_with_key = true;
            }
        }

        // 4. Global hotkeys (`toggle`, `cycle_profile`, `unstick`) work in every context.
        if event.is_down {
            if let Some(cmd) = match_global_hotkey(self.state.physical_mods, event.vk, config) {
                self.state.suppressed_keys.insert(event.vk);
                if cmd == EngineCommand::UnstickModifiers {
                    self.release_all_synth_mods(&mut actions, mask_vk);
                }
                actions.push(SynthEvent::Command(cmd));
                return actions;
            }
        } else if self.state.suppressed_keys.remove(event.vk) {
            // Matching key-up for a previously remapped/suppressed key.
            if self.state.switcher_active && event.vk == self.state.switcher_vk {
                self.state.switcher_trigger_down = false;
                self.state.switcher_last_activity_ms = event.timestamp_ms;
                emit_key(&mut actions, event.vk, false);
                return actions;
            }
            actions.push(SynthEvent::Suppress);
            return actions;
        }

        // 5. Bypass apps pass all non-global-hotkey events straight through.
        if ctx.category.is_bypass() {
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        // 6. Active sticky switcher (`Cmd+Tab`, `Cmd+Shift+Tab`, `Cmd+~`) follow-up events.
        if self.state.switcher_active {
            if event.vk == self.state.switcher_vk {
                self.state.switcher_last_activity_ms = event.timestamp_ms;
                self.state.switcher_trigger_down = event.is_down;
                emit_key(&mut actions, event.vk, event.is_down);
                return actions;
            }
            // Any other non-modifier key down while switcher is active passes through
            // (and refreshes idle timer so typing in switcher search/filter keeps it alive).
            if event.is_down {
                self.state.switcher_last_activity_ms = event.timestamp_ms;
            }
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        // Do not remap key-up if its key-down was not suppressed.
        if !event.is_down {
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        // While AltGr is active, let the character key pass through untouched.
        if self.state.altgr_active {
            actions.push(SynthEvent::PassThrough);
            return actions;
        }

        let logical = physical_to_logical(profile, self.state.physical_mods);

        // 7. Start sticky switcher on `Cmd+Tab` / `Cmd+Shift+Tab` / `Cmd+~`.
        if matches!(event.vk, vk::TAB | vk::OEM_3)
            && logical.contains(LogicalMod::CMD)
            && !logical.contains(LogicalMod::OPT)
            && !logical.contains(LogicalMod::CTRL)
        {
            self.start_switcher(&mut actions, event, mask_vk);
            return actions;
        }

        // 8. Flat O(1) rule lookup (zero allocations, no HashMap/Regex).
        if let Some(rule) =
            config
                .matcher
                .lookup(profile, ctx.category, event.vk, logical, ctx.hint)
        {
            self.state.suppressed_keys.insert(event.vk);
            self.state.remapped_mods_used.insert(self.state.os_mods());
            self.emit_rule_action(&mut actions, rule.action, mask_vk);
            return actions;
        }

        // 9. Plain typing keys and standard GUI combos (e.g. Cmd+C where virtual LCtrl is
        //    already held) pass through untouched for IME / scan-code / key-repeat fidelity.
        actions.push(SynthEvent::PassThrough);
        actions
    }

    /// Periodic timer hook for auto-releasing a stuck sticky switcher after idle timeout.
    pub fn tick(&mut self, now_ms: u64, config: &CompiledConfig) -> ActionList {
        let mut actions = ActionList::new();
        if self.state.switcher_active
            && config.switcher_idle_timeout_ms > 0
            && now_ms.saturating_sub(self.state.switcher_last_activity_ms)
                >= config.switcher_idle_timeout_ms
        {
            self.release_all_synth_mods(&mut actions, config.menu_mask_vk);
        }
        actions
    }

    /// Reconciles held virtual modifiers when foreground window context changes.
    ///
    /// Never disrupts an active sticky `Cmd+Tab` switcher.
    pub fn on_context_change(
        &mut self,
        new_ctx: ActiveContext,
        profile: KeyboardProfile,
        config: &CompiledConfig,
    ) -> ActionList {
        let mut actions = ActionList::new();

        // Keep LAlt held during transient Alt+Tab foreground window changes.
        if self.state.switcher_active {
            return actions;
        }

        if self.state.altgr_active {
            return actions;
        }

        let mask_vk = config.menu_mask_vk;

        // Entering bypass: release synthesized virtual modifiers so target app sees clean state.
        if new_ctx.category.is_bypass() {
            for &code in &MOD_ORDER {
                let bit = ModMask::from_vk(code);
                if self.state.synth_mods.contains(bit) {
                    emit_mod_up(&mut actions, code, mask_vk, true);
                    self.state.synth_mods.remove(bit);
                }
            }
            return actions;
        }

        let desired = compute_target_virtual_mods(profile, new_ctx.category, self.state.physical_mods);
        let current = self.state.os_mods();

        if desired == current {
            return actions;
        }

        let to_release = current.difference(desired);
        let to_press = desired.difference(current);

        for &code in &MOD_ORDER {
            let bit = ModMask::from_vk(code);
            if to_release.contains(bit) {
                emit_mod_up(&mut actions, code, mask_vk, true);
                self.state.synth_mods.remove(bit);
                self.state.passthrough_mods.remove(bit);
                self.state.remapped_mods_used.remove(bit);
            }
        }

        for &code in &MOD_ORDER {
            let bit = ModMask::from_vk(code);
            if to_press.contains(bit) {
                emit_key(&mut actions, code, true);
                self.state.synth_mods.insert(bit);
            }
        }

        actions
    }

    /// Releases all synthesized modifiers and clears internal state cleanly.
    pub fn reset_modifiers(&mut self, menu_mask_vk: VkCode) -> ActionList {
        let mut actions = ActionList::new();
        self.release_all_synth_mods(&mut actions, menu_mask_vk);
        actions
    }

    /// Returns `true` if a physical key mapped to logical `Cmd` is currently held
    /// for the given keyboard profile (used by `mouse.rs` for `Cmd+Scroll` zoom).
    #[inline]
    pub fn is_physical_cmd_down(&self, profile: KeyboardProfile) -> bool {
        let phys = self.state.physical_mods;
        match profile {
            KeyboardProfile::Windows => phys.has_alt(),
            KeyboardProfile::Apple => phys.has_win(),
            KeyboardProfile::Chromebook => phys.contains(ModMask::LALT),
        }
    }

    /// Returns `true` if the OS currently considers `LCtrl` or `RCtrl` held down.
    #[inline]
    pub fn is_virtual_ctrl_down(&self) -> bool {
        self.state.os_mods().has_ctrl()
    }

    fn handle_modifier(
        &mut self,
        event: KeyEvent,
        ctx: ActiveContext,
        profile: KeyboardProfile,
        _config: &CompiledConfig,
        mask_vk: VkCode,
    ) -> ActionList {
        let mut actions = ActionList::new();
        let phys_bit = ModMask::from_vk(event.vk);

        if event.is_down {
            // Avoid double-tracking key repeats of the same modifier.
            let was_down = self.state.physical_mods.contains(phys_bit);
            self.state.physical_mods.insert(phys_bit);

            // AltGr heuristic: explicit fake LCtrl scan code (0x21D).
            if event.vk == vk::LCTRL && event.scan_code == ALTGR_FAKE_LCTRL_SCAN {
                self.state.altgr_active = true;
                self.state.last_lctrl_down_ms = None;
                self.state.passthrough_mods.insert(ModMask::LCTRL);
                actions.push(SynthEvent::PassThrough);
                return actions;
            }

            // AltGr heuristic: RAlt arriving shortly after an unused LCtrl down.
            if event.vk == vk::RALT && !was_down {
                if self.state.altgr_active {
                    self.state.passthrough_mods.insert(ModMask::RALT);
                    actions.push(SynthEvent::PassThrough);
                    return actions;
                }
                if let Some(t) = self.state.last_lctrl_down_ms {
                    if !self.state.lctrl_used_with_key
                        && event.timestamp_ms.saturating_sub(t) <= ALTGR_PAIR_WINDOW_MS
                    {
                        self.state.altgr_active = true;
                        self.state.last_lctrl_down_ms = None;

                        // Undo any remapping of the preceding LCtrl so Windows sees clean LCtrl+RAlt.
                        let lctrl_virt = map_modifier_vk(profile, ctx.category, vk::LCTRL);
                        let lctrl_virt_bit = ModMask::from_vk(lctrl_virt);
                        if lctrl_virt != vk::LCTRL && self.state.synth_mods.contains(lctrl_virt_bit)
                        {
                            emit_mod_up(&mut actions, lctrl_virt, mask_vk, true);
                            self.state.synth_mods.remove(lctrl_virt_bit);
                            emit_key(&mut actions, vk::LCTRL, true);
                            self.state.passthrough_mods.insert(ModMask::LCTRL);
                        } else if self.state.synth_mods.contains(ModMask::LCTRL) {
                            self.state.synth_mods.remove(ModMask::LCTRL);
                            self.state.passthrough_mods.insert(ModMask::LCTRL);
                        }

                        emit_key(&mut actions, vk::RALT, true);
                        self.state.passthrough_mods.insert(ModMask::RALT);
                        return actions;
                    }
                }
            }

            // Track fresh LCtrl down timestamp for AltGr pair detection.
            if event.vk == vk::LCTRL && !was_down {
                self.state.last_lctrl_down_ms = Some(event.timestamp_ms);
                self.state.lctrl_used_with_key = false;
            }

            // During active sticky switcher, keep LAlt held and pass Shift/other mods through.
            if self.state.switcher_active {
                let logical_cmd = physical_to_logical(profile, phys_bit).contains(LogicalMod::CMD);
                if logical_cmd {
                    actions.push(SynthEvent::Suppress);
                    return actions;
                }
                self.state.passthrough_mods.insert(phys_bit);
                actions.push(SynthEvent::PassThrough);
                return actions;
            }

            if ctx.category.is_bypass() {
                self.state.passthrough_mods.insert(phys_bit);
                actions.push(SynthEvent::PassThrough);
                return actions;
            }

            let virt_vk = map_modifier_vk(profile, ctx.category, event.vk);
            if virt_vk == event.vk {
                self.state.passthrough_mods.insert(phys_bit);
                actions.push(SynthEvent::PassThrough);
                return actions;
            }

            if !was_down {
                let virt_bit = ModMask::from_vk(virt_vk);
                if !self.state.synth_mods.contains(virt_bit) {
                    emit_key(&mut actions, virt_vk, true);
                    self.state.synth_mods.insert(virt_bit);
                } else {
                    actions.push(SynthEvent::Suppress);
                }
            } else {
                actions.push(SynthEvent::Suppress);
            }
            actions
        } else {
            // Modifier key UP.
            self.state.physical_mods.remove(phys_bit);

            if event.vk == vk::LCTRL {
                self.state.last_lctrl_down_ms = None;
                self.state.lctrl_used_with_key = false;
            }

            // AltGr pair release.
            if self.state.altgr_active && matches!(event.vk, vk::LCTRL | vk::RALT) {
                self.state.passthrough_mods.remove(phys_bit);
                if !self.state.physical_mods.contains(ModMask::LCTRL)
                    && !self.state.physical_mods.contains(ModMask::RALT)
                {
                    self.state.altgr_active = false;
                }
                actions.push(SynthEvent::PassThrough);
                return actions;
            }

            // If sticky switcher is active and the final physical Cmd key was just released,
            // finish the switcher sequence cleanly with Menu Mask Key.
            if self.state.switcher_active {
                let remaining_logical = physical_to_logical(profile, self.state.physical_mods);
                if !remaining_logical.contains(LogicalMod::CMD) {
                    self.finish_switcher(&mut actions, mask_vk);
                    return actions;
                }
                if physical_to_logical(profile, phys_bit).contains(LogicalMod::CMD) {
                    actions.push(SynthEvent::Suppress);
                    return actions;
                }
            }

            // Release synthesized virtual modifier mapped from this physical modifier if no
            // other held physical modifier maps to the same virtual modifier.
            let virt_vk = map_modifier_vk(profile, ctx.category, event.vk);
            let virt_bit = ModMask::from_vk(virt_vk);

            if self.state.synth_mods.contains(virt_bit) {
                let still_needed = compute_target_virtual_mods(
                    profile,
                    ctx.category,
                    self.state.physical_mods,
                )
                .contains(virt_bit);
                if !still_needed {
                    emit_mod_up(&mut actions, virt_vk, mask_vk, true);
                    self.state.synth_mods.remove(virt_bit);
                    self.state.remapped_mods_used.remove(virt_bit);
                } else {
                    actions.push(SynthEvent::Suppress);
                }
                return actions;
            }

            // Pass-through modifier release (emit Menu Mask Key if it participated in a remap).
            self.state.passthrough_mods.remove(phys_bit);
            if self.state.remapped_mods_used.contains(phys_bit) {
                self.state.remapped_mods_used.remove(phys_bit);
                emit_mod_up(&mut actions, event.vk, mask_vk, true);
                return actions;
            }

            actions.push(SynthEvent::PassThrough);
            actions
        }
    }

    fn start_switcher(&mut self, actions: &mut ActionList, event: KeyEvent, mask_vk: VkCode) {
        // Release any virtual Ctrl/Win mods so only LAlt (plus optional Shift) is held.
        for &code in &[vk::LCTRL, vk::RCTRL, vk::LWIN, vk::RWIN, vk::RALT] {
            let bit = ModMask::from_vk(code);
            if self.state.synth_mods.contains(bit) {
                emit_mod_up(actions, code, mask_vk, true);
                self.state.synth_mods.remove(bit);
            }
        }

        if !self.state.synth_mods.contains(ModMask::LALT)
            && !self.state.passthrough_mods.contains(ModMask::LALT)
        {
            emit_key(actions, vk::LALT, true);
            self.state.synth_mods.insert(ModMask::LALT);
        }

        self.state.switcher_active = true;
        self.state.switcher_vk = event.vk;
        self.state.switcher_trigger_down = true;
        self.state.switcher_last_activity_ms = event.timestamp_ms;
        self.state.suppressed_keys.insert(event.vk);

        emit_key(actions, event.vk, true);
    }

    fn finish_switcher(&mut self, actions: &mut ActionList, mask_vk: VkCode) {
        if self.state.switcher_trigger_down {
            emit_key(actions, self.state.switcher_vk, false);
            self.state.switcher_trigger_down = false;
            self.state.suppressed_keys.remove(self.state.switcher_vk);
        }
        if self.state.synth_mods.contains(ModMask::LALT) {
            emit_mod_up(actions, vk::LALT, mask_vk, true);
            self.state.synth_mods.remove(ModMask::LALT);
        } else if self.state.passthrough_mods.contains(ModMask::LALT) {
            emit_mod_up(actions, vk::LALT, mask_vk, true);
            self.state.passthrough_mods.remove(ModMask::LALT);
        }
        self.state.switcher_active = false;
        self.state.remapped_mods_used.remove(ModMask::LALT);
    }

    fn emit_rule_action(&mut self, actions: &mut ActionList, action: RuleAction, mask_vk: VkCode) {
        match action {
            RuleAction::Suppress => {
                actions.push(SynthEvent::Suppress);
            }
            RuleAction::Command(cmd) => {
                actions.push(SynthEvent::Command(cmd));
            }
            RuleAction::Keys { steps, len } => {
                let saved_os = self.state.os_mods();
                let mut current_os = saved_os;

                for step in RuleAction::as_steps(&steps, len) {
                    let target = step.mods;
                    let to_release = current_os.difference(target);
                    let to_press = target.difference(current_os);

                    for &code in &MOD_ORDER {
                        let bit = ModMask::from_vk(code);
                        if to_release.contains(bit) {
                            emit_mod_up(actions, code, mask_vk, true);
                            current_os.remove(bit);
                        }
                    }

                    for &code in &MOD_ORDER {
                        let bit = ModMask::from_vk(code);
                        if to_press.contains(bit) {
                            emit_key(actions, code, true);
                            current_os.insert(bit);
                        }
                    }

                    emit_key(actions, step.vk, true);
                    emit_key(actions, step.vk, false);
                }

                // Restore exact modifier state that existed before the rule ran.
                let restore_release = current_os.difference(saved_os);
                let restore_press = saved_os.difference(current_os);

                for &code in &MOD_ORDER {
                    let bit = ModMask::from_vk(code);
                    if restore_release.contains(bit) {
                        emit_mod_up(actions, code, mask_vk, true);
                    }
                }

                for &code in &MOD_ORDER {
                    let bit = ModMask::from_vk(code);
                    if restore_press.contains(bit) {
                        emit_key(actions, code, true);
                    }
                }
            }
        }
    }

    fn release_all_synth_mods(&mut self, actions: &mut ActionList, mask_vk: VkCode) {
        if self.state.switcher_active && self.state.switcher_trigger_down {
            emit_key(actions, self.state.switcher_vk, false);
        }
        for &code in &MOD_ORDER {
            let bit = ModMask::from_vk(code);
            if self.state.synth_mods.contains(bit) {
                emit_mod_up(actions, code, mask_vk, true);
            }
        }
        self.state.clear_all();
    }
}

#[inline]
fn hotkey_matches(physical_mods: ModMask, trigger_vk: VkCode, spec: HotkeySpec) -> bool {
    if trigger_vk != spec.vk {
        return false;
    }
    let want_ctrl = spec.mods.has_ctrl();
    let want_alt = spec.mods.has_alt();
    let want_shift = spec.mods.has_shift();
    let want_win = spec.mods.has_win();

    physical_mods.has_ctrl() == want_ctrl
        && physical_mods.has_alt() == want_alt
        && physical_mods.has_shift() == want_shift
        && physical_mods.has_win() == want_win
}

#[inline]
fn match_global_hotkey(
    physical_mods: ModMask,
    trigger_vk: VkCode,
    config: &CompiledConfig,
) -> Option<EngineCommand> {
    if hotkey_matches(physical_mods, trigger_vk, config.hotkeys.toggle) {
        return Some(EngineCommand::ToggleEnabled);
    }
    if hotkey_matches(physical_mods, trigger_vk, config.hotkeys.cycle_profile) {
        return Some(EngineCommand::CycleProfile);
    }
    if hotkey_matches(physical_mods, trigger_vk, config.hotkeys.unstick) {
        return Some(EngineCommand::UnstickModifiers);
    }
    None
}
