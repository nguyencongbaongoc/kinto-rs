//! Pure-Rust core engine for `kinto-rs` (zero OS-specific dependencies).

pub mod config;
pub mod i18n;
pub mod mapper;
pub mod matcher;
pub mod state;
pub mod types;

pub use config::{
    is_dir_writable, is_file_writable, resolve_config_paths, CompiledConfig, CompiledHotkeys,
    ConfigError, ResolvedPaths,
};
pub use i18n::{Locale, Strings};
pub use mapper::Engine;
pub use matcher::{CompiledMatcher, CompiledRule, LogicalMod, RuleAction};
pub use state::EngineState;
pub use types::*;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const DEFAULT_TOML: &str = include_str!("../../../config/default.toml");

    fn default_config() -> CompiledConfig {
        CompiledConfig::from_toml_str(DEFAULT_TOML).expect("default.toml should parse cleanly")
    }

    fn key(vk_code: VkCode, is_down: bool, ts: u64) -> KeyEvent {
        KeyEvent {
            vk: vk_code,
            scan_code: 0,
            is_down,
            is_extended: is_extended_vk(vk_code),
            is_injected: false,
            extra_info: 0,
            timestamp_ms: ts,
        }
    }

    fn ctx(category: AppCategory, hint: AppHint) -> ActiveContext {
        ActiveContext {
            category,
            hint,
            is_fullscreen: false,
            is_remote_session: false,
        }
    }

    fn gui_ctx() -> ActiveContext {
        ctx(AppCategory::Gui, AppHint::None)
    }

    fn term_ctx(hint: AppHint) -> ActiveContext {
        ctx(AppCategory::Terminal, hint)
    }

    fn editor_ctx(hint: AppHint) -> ActiveContext {
        ctx(AppCategory::Editor, hint)
    }

    fn browser_ctx() -> ActiveContext {
        ctx(AppCategory::Browser, AppHint::Chromium)
    }

    fn key_events(actions: &ActionList) -> Vec<(VkCode, bool)> {
        actions
            .iter()
            .filter_map(|a| match *a {
                SynthEvent::Key { vk, is_down, .. } => Some((vk, is_down)),
                _ => None,
            })
            .collect()
    }

    fn has_key(actions: &ActionList, target_vk: VkCode, is_down: bool) -> bool {
        actions
            .iter()
            .any(|a| matches!(*a, SynthEvent::Key { vk, is_down: d, .. } if vk == target_vk && d == is_down))
    }

    #[test]
    fn test_01_sticky_cmd_tab_three_taps_and_release() {
        let cfg = default_config();
        let mut engine = Engine::new();
        let gui = gui_ctx();

        // Hold physical Cmd (LAlt on Windows profile) -> emits virtual LCtrl down.
        let a = engine.process_key(key(vk::LALT, true, 10), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a), vec![(vk::LCTRL, true)]);

        // Tap Tab #1: releases LCtrl, presses LAlt, presses Tab.
        let a1d = engine.process_key(key(vk::TAB, true, 20), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&a1d),
            vec![(vk::LCTRL, false), (vk::LALT, true), (vk::TAB, true)]
        );
        assert!(engine.state.switcher_active);
        assert!(engine.state.synth_mods.contains(ModMask::LALT));

        let a1u = engine.process_key(key(vk::TAB, false, 30), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a1u), vec![(vk::TAB, false)]);
        assert!(engine.state.switcher_active);

        // Simulated transient foreground change during Alt+Tab must NOT drop LAlt.
        let ctx_evt = engine.on_context_change(term_ctx(AppHint::PosixTerminal), KeyboardProfile::Windows, &cfg);
        assert!(ctx_evt.is_empty());
        assert!(engine.state.synth_mods.contains(ModMask::LALT));

        // Tap Tab #2: LAlt stays held.
        let a2d = engine.process_key(key(vk::TAB, true, 50), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a2d), vec![(vk::TAB, true)]);
        let a2u = engine.process_key(key(vk::TAB, false, 60), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a2u), vec![(vk::TAB, false)]);

        // Tap Tab #3: LAlt stays held.
        let a3d = engine.process_key(key(vk::TAB, true, 80), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a3d), vec![(vk::TAB, true)]);
        let a3u = engine.process_key(key(vk::TAB, false, 90), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&a3u), vec![(vk::TAB, false)]);

        // Release physical Cmd: emits MenuMask down/up then LAlt up, clears switcher_active.
        let rel = engine.process_key(key(vk::LALT, false, 120), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&rel),
            vec![
                (vk::DEFAULT_MENU_MASK, true),
                (vk::DEFAULT_MENU_MASK, false),
                (vk::LALT, false),
            ]
        );
        assert!(!engine.state.switcher_active);
        assert!(engine.state.synth_mods.is_empty());
        assert!(engine.state.physical_mods.is_empty());
    }

    #[test]
    fn test_02_switcher_idle_timeout_auto_release() {
        let cfg = default_config();
        assert!(cfg.switcher_idle_timeout_ms > 0);
        let mut engine = Engine::new();
        let gui = gui_ctx();

        engine.process_key(key(vk::LALT, true, 1000), gui, KeyboardProfile::Windows, &cfg);
        engine.process_key(key(vk::TAB, true, 1010), gui, KeyboardProfile::Windows, &cfg);
        assert!(engine.state.switcher_active);

        // Before timeout -> still active.
        let early = engine.tick(1010 + cfg.switcher_idle_timeout_ms - 1, &cfg);
        assert!(early.is_empty());
        assert!(engine.state.switcher_active);

        // At/past timeout -> releases Tab + MenuMask + LAlt and clears state.
        let expired = engine.tick(1010 + cfg.switcher_idle_timeout_ms, &cfg);
        assert_eq!(
            key_events(&expired),
            vec![
                (vk::TAB, false),
                (vk::DEFAULT_MENU_MASK, true),
                (vk::DEFAULT_MENU_MASK, false),
                (vk::LALT, false),
            ]
        );
        assert!(!engine.state.switcher_active);
        assert!(engine.state.synth_mods.is_empty());
        assert!(engine.state.physical_mods.is_empty());
    }

    #[test]
    fn test_03_cmd_cvxaz_gui_vs_terminal_and_physical_ctrl_c() {
        let cfg = default_config();
        let gui = gui_ctx();

        // In GUI: Cmd down -> LCtrl down; C/V/X/A/Z pass through so OS sees LCtrl+<key>.
        let mut engine = Engine::new();
        let cmd_down = engine.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&cmd_down), vec![(vk::LCTRL, true)]);
        for k in [vk::KEY_C, vk::KEY_V, vk::KEY_X, vk::KEY_A, vk::KEY_Z] {
            let d = engine.process_key(key(k, true, 2), gui, KeyboardProfile::Windows, &cfg);
            assert_eq!(d.as_slice(), &[SynthEvent::PassThrough]);
            let u = engine.process_key(key(k, false, 3), gui, KeyboardProfile::Windows, &cfg);
            assert_eq!(u.as_slice(), &[SynthEvent::PassThrough]);
        }
        let cmd_up = engine.process_key(key(vk::LALT, false, 4), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&cmd_up), vec![(vk::LCTRL, false)]);

        // POSIX Terminal: Cmd+C -> Ctrl+Shift+C, Cmd+V -> Ctrl+Shift+V.
        let mut engine = Engine::new();
        let posix = term_ctx(AppHint::PosixTerminal);
        let cmd_down = engine.process_key(key(vk::LALT, true, 1), posix, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&cmd_down), vec![(vk::RCTRL, true)]);
        let c_down = engine.process_key(key(vk::KEY_C, true, 2), posix, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&c_down),
            vec![
                (vk::RCTRL, false),
                (vk::LCTRL, true),
                (vk::LSHIFT, true),
                (vk::KEY_C, true),
                (vk::KEY_C, false),
                (vk::LCTRL, false),
                (vk::LSHIFT, false),
                (vk::RCTRL, true),
            ]
        );
        let c_up = engine.process_key(key(vk::KEY_C, false, 3), posix, KeyboardProfile::Windows, &cfg);
        assert_eq!(c_up.as_slice(), &[SynthEvent::Suppress]);

        let v_down = engine.process_key(key(vk::KEY_V, true, 4), posix, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&v_down, vk::LCTRL, true));
        assert!(has_key(&v_down, vk::LSHIFT, true));
        assert!(has_key(&v_down, vk::KEY_V, true));
        engine.process_key(key(vk::KEY_V, false, 5), posix, KeyboardProfile::Windows, &cfg);
        engine.process_key(key(vk::LALT, false, 6), posix, KeyboardProfile::Windows, &cfg);

        // CMD hint: Cmd+C -> Enter.
        let mut engine = Engine::new();
        let cmd_term = term_ctx(AppHint::Cmd);
        engine.process_key(key(vk::LALT, true, 1), cmd_term, KeyboardProfile::Windows, &cfg);
        let c_down = engine.process_key(key(vk::KEY_C, true, 2), cmd_term, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&c_down),
            vec![
                (vk::RCTRL, false),
                (vk::RETURN, true),
                (vk::RETURN, false),
                (vk::RCTRL, true),
            ]
        );

        // Mintty hint: Cmd+C -> Ctrl+Insert, Cmd+V -> Shift+Insert.
        let mut engine = Engine::new();
        let mintty = term_ctx(AppHint::Mintty);
        engine.process_key(key(vk::LALT, true, 1), mintty, KeyboardProfile::Windows, &cfg);
        let mc = engine.process_key(key(vk::KEY_C, true, 2), mintty, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&mc, vk::LCTRL, true));
        assert!(has_key(&mc, vk::INSERT, true));
        engine.process_key(key(vk::KEY_C, false, 3), mintty, KeyboardProfile::Windows, &cfg);
        let mv = engine.process_key(key(vk::KEY_V, true, 4), mintty, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&mv, vk::LSHIFT, true));
        assert!(has_key(&mv, vk::INSERT, true));

        // Physical Ctrl+C in Terminal passes through as LCtrl+C (SIGINT), NOT LWin+C.
        let mut engine = Engine::new();
        let ctrl_d = engine.process_key(key(vk::LCTRL, true, 1), posix, KeyboardProfile::Windows, &cfg);
        assert_eq!(ctrl_d.as_slice(), &[SynthEvent::PassThrough]);
        let c_d = engine.process_key(key(vk::KEY_C, true, 2), posix, KeyboardProfile::Windows, &cfg);
        assert_eq!(c_d.as_slice(), &[SynthEvent::PassThrough]);
        assert!(!engine.state.synth_mods.contains(ModMask::LWIN));
    }

    #[test]
    fn test_04_context_switch_while_holding_ctrl_and_cmd() {
        let cfg = default_config();
        let gui = gui_ctx();
        let term = term_ctx(AppHint::PosixTerminal);

        // Hold physical LCtrl: Gui -> Terminal -> Gui.
        let mut engine = Engine::new();
        let down = engine.process_key(key(vk::LCTRL, true, 1), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&down), vec![(vk::LWIN, true)]);

        let sw_to_term = engine.on_context_change(term, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&sw_to_term),
            vec![
                (vk::DEFAULT_MENU_MASK, true),
                (vk::DEFAULT_MENU_MASK, false),
                (vk::LWIN, false),
                (vk::LCTRL, true),
            ]
        );
        assert_eq!(engine.state.synth_mods, ModMask::LCTRL);

        let sw_to_gui = engine.on_context_change(gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&sw_to_gui), vec![(vk::LCTRL, false), (vk::LWIN, true)]);
        assert_eq!(engine.state.synth_mods, ModMask::LWIN);

        // Hold physical Cmd (LAlt on Windows): Gui -> Terminal -> Gui.
        let mut engine = Engine::new();
        let down = engine.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&down), vec![(vk::LCTRL, true)]);

        let sw_to_term = engine.on_context_change(term, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&sw_to_term), vec![(vk::LCTRL, false), (vk::RCTRL, true)]);
        assert_eq!(engine.state.synth_mods, ModMask::RCTRL);

        let sw_to_gui = engine.on_context_change(gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&sw_to_gui), vec![(vk::RCTRL, false), (vk::LCTRL, true)]);
        assert_eq!(engine.state.synth_mods, ModMask::LCTRL);
    }

    #[test]
    fn test_05_wordwise_and_linewise_navigation() {
        let cfg = default_config();
        let gui = gui_ctx();

        // Option+Left -> Ctrl+Left, Option+Right -> Ctrl+Right, Option+Backspace -> Ctrl+Backspace.
        let mut engine = Engine::new();
        engine.process_key(key(vk::LWIN, true, 1), gui, KeyboardProfile::Windows, &cfg);
        let opt_left = engine.process_key(key(vk::LEFT, true, 2), gui, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&opt_left, vk::LCTRL, true));
        assert!(has_key(&opt_left, vk::LEFT, true));
        engine.process_key(key(vk::LEFT, false, 3), gui, KeyboardProfile::Windows, &cfg);

        let opt_right = engine.process_key(key(vk::RIGHT, true, 4), gui, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&opt_right, vk::LCTRL, true));
        assert!(has_key(&opt_right, vk::RIGHT, true));
        engine.process_key(key(vk::RIGHT, false, 5), gui, KeyboardProfile::Windows, &cfg);

        let opt_bs = engine.process_key(key(vk::BACK, true, 6), gui, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&opt_bs, vk::LCTRL, true));
        assert!(has_key(&opt_bs, vk::BACK, true));
        engine.process_key(key(vk::BACK, false, 7), gui, KeyboardProfile::Windows, &cfg);
        engine.process_key(key(vk::LWIN, false, 8), gui, KeyboardProfile::Windows, &cfg);

        // Cmd+Left -> Home, Cmd+Right -> End, Cmd+Up -> Ctrl+Home, Cmd+Down -> Ctrl+End,
        // Cmd+Backspace -> Shift+Home then Delete.
        let mut engine = Engine::new();
        engine.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg);

        let cmd_left = engine.process_key(key(vk::LEFT, true, 2), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&cmd_left),
            vec![(vk::LCTRL, false), (vk::HOME, true), (vk::HOME, false), (vk::LCTRL, true)]
        );
        engine.process_key(key(vk::LEFT, false, 3), gui, KeyboardProfile::Windows, &cfg);

        let cmd_right = engine.process_key(key(vk::RIGHT, true, 4), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&cmd_right),
            vec![(vk::LCTRL, false), (vk::END, true), (vk::END, false), (vk::LCTRL, true)]
        );
        engine.process_key(key(vk::RIGHT, false, 5), gui, KeyboardProfile::Windows, &cfg);

        let cmd_up = engine.process_key(key(vk::UP, true, 6), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&cmd_up), vec![(vk::HOME, true), (vk::HOME, false)]);
        engine.process_key(key(vk::UP, false, 7), gui, KeyboardProfile::Windows, &cfg);

        let cmd_down = engine.process_key(key(vk::DOWN, true, 8), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&cmd_down), vec![(vk::END, true), (vk::END, false)]);
        engine.process_key(key(vk::DOWN, false, 9), gui, KeyboardProfile::Windows, &cfg);

        let cmd_bs = engine.process_key(key(vk::BACK, true, 10), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&cmd_bs),
            vec![
                (vk::LCTRL, false),
                (vk::LSHIFT, true),
                (vk::HOME, true),
                (vk::HOME, false),
                (vk::LSHIFT, false),
                (vk::DELETE, true),
                (vk::DELETE, false),
                (vk::LCTRL, true),
            ]
        );
    }

    #[test]
    fn test_06_menu_mask_key_default_and_custom_vk() {
        let gui = gui_ctx();

        // Default 0xE8.
        let cfg = default_config();
        let mut engine = Engine::new();
        engine.process_key(key(vk::LCTRL, true, 1), gui, KeyboardProfile::Windows, &cfg);
        let rel = engine.process_key(key(vk::LCTRL, false, 2), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(
            key_events(&rel),
            vec![
                (0xE8, true),
                (0xE8, false),
                (vk::LWIN, false),
            ]
        );

        // Custom VK (0xFC).
        let custom_toml = "[general]\nmenu_mask_vk = \"0xFC\"\n";
        let custom_cfg = CompiledConfig::from_toml_str(custom_toml).unwrap();
        assert_eq!(custom_cfg.menu_mask_vk, 0xFC);

        let mut engine = Engine::new();
        engine.process_key(key(vk::LWIN, true, 1), gui, KeyboardProfile::Windows, &custom_cfg);
        let rel = engine.process_key(key(vk::LWIN, false, 2), gui, KeyboardProfile::Windows, &custom_cfg);
        assert_eq!(
            key_events(&rel),
            vec![
                (0xFC, true),
                (0xFC, false),
                (vk::LALT, false),
            ]
        );
    }

    #[test]
    fn test_07_plain_typing_keys_pass_through_for_ime_safety() {
        let cfg = default_config();
        let gui = gui_ctx();
        let mut engine = Engine::new();

        for code in (vk::KEY_A..=vk::KEY_Z)
            .chain(vk::KEY_0..=vk::KEY_9)
            .chain([
                vk::SPACE,
                vk::RETURN,
                vk::BACK,
                vk::OEM_COMMA,
                vk::OEM_PERIOD,
                vk::OEM_1,
                vk::OEM_2,
                vk::OEM_3,
                vk::OEM_4,
                vk::OEM_5,
                vk::OEM_6,
                vk::OEM_7,
                vk::OEM_MINUS,
                vk::OEM_PLUS,
            ])
        {
            let d = engine.process_key(key(code, true, 1), gui, KeyboardProfile::Windows, &cfg);
            assert_eq!(d.as_slice(), &[SynthEvent::PassThrough]);
            let u = engine.process_key(key(code, false, 2), gui, KeyboardProfile::Windows, &cfg);
            assert_eq!(u.as_slice(), &[SynthEvent::PassThrough]);
        }
    }

    #[test]
    fn test_08_injected_events_and_kinto_extra_info() {
        let cfg_accept = default_config();
        assert!(!cfg_accept.ignore_external_injected);

        let cfg_ignore =
            CompiledConfig::from_toml_str("[general]\nignore_external_injected = true\n").unwrap();
        let gui = gui_ctx();

        let ext_injected = KeyEvent {
            vk: vk::LALT,
            scan_code: 0,
            is_down: true,
            is_extended: false,
            is_injected: true,
            extra_info: 0,
            timestamp_ms: 1,
        };

        // ignore_external_injected = false -> remapped normally.
        let mut e1 = Engine::new();
        let a1 = e1.process_key(ext_injected, gui, KeyboardProfile::Windows, &cfg_accept);
        assert_eq!(key_events(&a1), vec![(vk::LCTRL, true)]);

        // ignore_external_injected = true -> passed through.
        let mut e2 = Engine::new();
        let a2 = e2.process_key(ext_injected, gui, KeyboardProfile::Windows, &cfg_ignore);
        assert_eq!(a2.as_slice(), &[SynthEvent::PassThrough]);

        // KINTO_EXTRA_INFO -> ALWAYS passed through regardless of ignore_external_injected.
        let self_event = KeyEvent {
            extra_info: KINTO_EXTRA_INFO,
            ..ext_injected
        };
        let mut e3 = Engine::new();
        let a3 = e3.process_key(self_event, gui, KeyboardProfile::Windows, &cfg_accept);
        assert_eq!(a3.as_slice(), &[SynthEvent::PassThrough]);
    }

    #[test]
    fn test_09_profiles_and_extra_feature_toggles() {
        let cfg_default = default_config();
        let gui = gui_ctx();
        let browser = browser_ctx();
        let term = term_ctx(AppHint::PosixTerminal);
        let editor = editor_ctx(AppHint::VsCode);

        // Apple profile: LWin (Cmd) -> LCtrl.
        let mut e = Engine::new();
        let a = e.process_key(key(vk::LWIN, true, 1), gui, KeyboardProfile::Apple, &cfg_default);
        assert_eq!(key_events(&a), vec![(vk::LCTRL, true)]);

        // Chromebook profile: LAlt (Cmd) -> LCtrl, LCtrl -> LAlt.
        let mut e = Engine::new();
        let a = e.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Chromebook, &cfg_default);
        assert_eq!(key_events(&a), vec![(vk::LCTRL, true)]);
        e.process_key(key(vk::LALT, false, 2), gui, KeyboardProfile::Chromebook, &cfg_default);
        let a2 = e.process_key(key(vk::LCTRL, true, 3), gui, KeyboardProfile::Chromebook, &cfg_default);
        assert_eq!(key_events(&a2), vec![(vk::LALT, true)]);

        // Browser nav enabled by default: Cmd+[ -> Alt+Left.
        let mut e = Engine::new();
        e.process_key(key(vk::LALT, true, 1), browser, KeyboardProfile::Windows, &cfg_default);
        let nav = e.process_key(key(vk::OEM_4, true, 2), browser, KeyboardProfile::Windows, &cfg_default);
        assert!(has_key(&nav, vk::LALT, true));
        assert!(has_key(&nav, vk::LEFT, true));

        // mac_desktop_gestures OFF by default: Ctrl+Left in Gui passes through as LWin+Left.
        let mut e = Engine::new();
        e.process_key(key(vk::LCTRL, true, 1), gui, KeyboardProfile::Windows, &cfg_default);
        let off = e.process_key(key(vk::LEFT, true, 2), gui, KeyboardProfile::Windows, &cfg_default);
        assert_eq!(off.as_slice(), &[SynthEvent::PassThrough]);

        // mac_desktop_gestures ON: active in Gui & Browser, NEVER in Terminal or Editor.
        let cfg_gest =
            CompiledConfig::from_toml_str("[features]\nmac_desktop_gestures = true\n").unwrap();
        for active_ctx in [gui, browser] {
            let mut e = Engine::new();
            e.process_key(key(vk::LCTRL, true, 1), active_ctx, KeyboardProfile::Windows, &cfg_gest);
            assert!(e.state.synth_mods.contains(ModMask::LWIN));
            let left = e.process_key(key(vk::LEFT, true, 2), active_ctx, KeyboardProfile::Windows, &cfg_gest);
            assert!(has_key(&left, vk::LCTRL, true));
            assert!(has_key(&left, vk::LEFT, true));
            assert!(!has_key(&left, vk::LWIN, false));
            e.process_key(key(vk::LEFT, false, 3), active_ctx, KeyboardProfile::Windows, &cfg_gest);
            let up = e.process_key(key(vk::UP, true, 4), active_ctx, KeyboardProfile::Windows, &cfg_gest);
            assert!(has_key(&up, vk::TAB, true));
            assert!(!has_key(&up, vk::LWIN, false));
        }
        for blocked_ctx in [term, editor] {
            let mut e = Engine::new();
            e.process_key(key(vk::LCTRL, true, 1), blocked_ctx, KeyboardProfile::Windows, &cfg_gest);
            let left = e.process_key(key(vk::LEFT, true, 2), blocked_ctx, KeyboardProfile::Windows, &cfg_gest);
            assert_eq!(left.as_slice(), &[SynthEvent::PassThrough]);
        }

        // mac_launcher_shortcut: Cmd+Space -> configured launcher_target (Alt+Space).
        let cfg_launch = CompiledConfig::from_toml_str(
            "[features]\nmac_launcher_shortcut = true\nlauncher_target = \"Alt+Space\"\n",
        )
        .unwrap();
        let mut e = Engine::new();
        e.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg_launch);
        let sp = e.process_key(key(vk::SPACE, true, 2), gui, KeyboardProfile::Windows, &cfg_launch);
        assert!(has_key(&sp, vk::LALT, true));
        assert!(has_key(&sp, vk::SPACE, true));

        // mac_screenshot_shortcut: Cmd+Shift+3 -> PrintScreen, Cmd+Shift+4/5 -> Win+Shift+S.
        let mut e = Engine::new();
        e.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg_default);
        e.process_key(key(vk::LSHIFT, true, 2), gui, KeyboardProfile::Windows, &cfg_default);
        let s3 = e.process_key(key(vk::KEY_3, true, 3), gui, KeyboardProfile::Windows, &cfg_default);
        assert!(has_key(&s3, vk::SNAPSHOT, true));
        e.process_key(key(vk::KEY_3, false, 4), gui, KeyboardProfile::Windows, &cfg_default);
        let s4 = e.process_key(key(vk::KEY_4, true, 5), gui, KeyboardProfile::Windows, &cfg_default);
        assert!(has_key(&s4, vk::LWIN, true));
        assert!(has_key(&s4, vk::KEY_S, true));
        e.process_key(key(vk::KEY_4, false, 6), gui, KeyboardProfile::Windows, &cfg_default);
        let s5 = e.process_key(key(vk::KEY_5, true, 7), gui, KeyboardProfile::Windows, &cfg_default);
        assert!(has_key(&s5, vk::LWIN, true));
        assert!(has_key(&s5, vk::KEY_S, true));

        // Custom rule overrides built-in rule.
        let cfg_custom = CompiledConfig::from_toml_str(
            r#"
[[custom_rules]]
profile = "any"
category = "gui"
from = "Cmd+Q"
to = ["Ctrl+Shift+Q"]
description = "Override Cmd+Q"
"#,
        )
        .unwrap();
        let mut e = Engine::new();
        e.process_key(key(vk::LALT, true, 1), gui, KeyboardProfile::Windows, &cfg_custom);
        let q = e.process_key(key(vk::KEY_Q, true, 2), gui, KeyboardProfile::Windows, &cfg_custom);
        assert!(has_key(&q, vk::LSHIFT, true));
        assert!(has_key(&q, vk::KEY_Q, true));
        assert!(!has_key(&q, vk::F4, true));
    }

    #[test]
    fn test_10_default_toml_and_config_error_reporting() {
        let cfg = default_config();
        assert!(!cfg.mouse.enable_mouse_hook);
        assert!(!cfg.features.mac_desktop_gestures);
        assert!(!cfg.ignore_external_injected);
        assert_eq!(cfg.classify_app("wt.exe", "", false), (AppCategory::Terminal, AppHint::PosixTerminal));
        assert_eq!(cfg.classify_app("cmd.exe", "", false), (AppCategory::Terminal, AppHint::Cmd));
        assert_eq!(cfg.classify_app("mintty.exe", "", false), (AppCategory::Terminal, AppHint::Mintty));
        assert_eq!(cfg.classify_app("conemu64.exe", "", false), (AppCategory::Terminal, AppHint::ConEmu));
        assert_eq!(cfg.classify_app("code.exe", "", false), (AppCategory::Editor, AppHint::VsCode));
        assert_eq!(cfg.classify_app("sublime_text.exe", "", false), (AppCategory::Editor, AppHint::Sublime));
        assert_eq!(cfg.classify_app("idea64.exe", "", false), (AppCategory::Editor, AppHint::IntelliJ));
        assert_eq!(cfg.classify_app("firefox.exe", "", false), (AppCategory::Browser, AppHint::Firefox));
        assert_eq!(cfg.classify_app("opera.exe", "", false), (AppCategory::Browser, AppHint::Opera));
        assert_eq!(cfg.classify_app("chrome.exe", "", false), (AppCategory::Browser, AppHint::Chromium));
        assert_eq!(
            cfg.classify_app("explorer.exe", "CabinetWClass", false),
            (AppCategory::Gui, AppHint::Explorer)
        );
        assert_eq!(
            cfg.classify_app("game.exe", "", true),
            (AppCategory::GameBypass, AppHint::None)
        );
        assert!(cfg.describe_apps().contains("terminals"));

        // Invalid TOML syntax returns exact 1-based line number without panic.
        let bad_toml = "[general]\nprofile = \"windows\"\nbroken = [1, 2";
        let err = CompiledConfig::from_toml_str(bad_toml).unwrap_err();
        assert_eq!(err.line, Some(3));
        assert!(err.column.is_some());

        let bad_toml2 = "[general]\nprofile = \"windows\"\nenabled = notabool\n";
        let err2 = CompiledConfig::from_toml_str(bad_toml2).unwrap_err();
        assert_eq!(err2.line, Some(3));

        // Invalid VK name returns clear error.
        let bad_vk = "[general]\nmenu_mask_vk = \"NOT_A_VK\"\n";
        let err = CompiledConfig::from_toml_str(bad_vk).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("general.menu_mask_vk"));

        // Executable containing path separator returns clear error.
        let bad_exe = "[apps]\nterminals = [\"C:\\\\Windows\\\\cmd.exe\"]\n";
        let err = CompiledConfig::from_toml_str(bad_exe).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("apps.terminals"));
    }

    #[test]
    fn test_11_altgr_heuristic_prevents_stuck_lwin_and_rctrl() {
        let cfg = default_config();
        let gui = gui_ctx();
        let mut engine = Engine::new();

        // LCtrl down followed within 10ms by RAlt down -> AltGr pair detected.
        let d1 = engine.process_key(key(vk::LCTRL, true, 100), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(key_events(&d1), vec![(vk::LWIN, true)]);

        let d2 = engine.process_key(key(vk::RALT, true, 110), gui, KeyboardProfile::Windows, &cfg);
        assert!(has_key(&d2, vk::LWIN, false));
        assert!(has_key(&d2, vk::LCTRL, true));
        assert!(has_key(&d2, vk::RALT, true));
        assert!(!has_key(&d2, vk::RCTRL, true));
        assert!(engine.state.altgr_active);

        // Character key passes through untouched while AltGr is held.
        let ch = engine.process_key(key(vk::KEY_Q, true, 120), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(ch.as_slice(), &[SynthEvent::PassThrough]);

        // Release both keys -> zero stuck modifiers.
        let u1 = engine.process_key(key(vk::RALT, false, 150), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(u1.as_slice(), &[SynthEvent::PassThrough]);
        let u2 = engine.process_key(key(vk::LCTRL, false, 155), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(u2.as_slice(), &[SynthEvent::PassThrough]);
        assert!(!engine.state.altgr_active);
        assert!(engine.state.synth_mods.is_empty());
        assert!(engine.state.physical_mods.is_empty());
        assert!(engine.state.passthrough_mods.is_empty());

        // Explicit fake LCtrl scan code 0x21D suppresses remap immediately.
        let mut e2 = Engine::new();
        let fake_lctrl = KeyEvent {
            scan_code: 0x21D,
            ..key(vk::LCTRL, true, 200)
        };
        let f1 = e2.process_key(fake_lctrl, gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(f1.as_slice(), &[SynthEvent::PassThrough]);
        let f2 = e2.process_key(key(vk::RALT, true, 200), gui, KeyboardProfile::Windows, &cfg);
        assert_eq!(f2.as_slice(), &[SynthEvent::PassThrough]);
        assert!(e2.state.synth_mods.is_empty());
    }

    #[test]
    fn test_12_resolve_config_paths_portable_vs_appdata() {
        let base = std::env::temp_dir().join(format!(
            "kinto_core_paths_test_{}",
            std::process::id()
        ));
        let exe_dir = base.join("bin");
        let appdata_dir = base.join("appdata");
        std::fs::create_dir_all(&exe_dir).unwrap();

        // No config.toml next to exe -> AppData mode.
        let p_appdata = resolve_config_paths(&exe_dir, Some(&appdata_dir));
        assert!(!p_appdata.is_portable);
        assert_eq!(p_appdata.config_path, appdata_dir.join("kinto-rs").join("config.toml"));
        assert_eq!(p_appdata.log_dir, appdata_dir.join("kinto-rs").join("logs"));

        // Fallback when appdata_dir is None.
        let p_fallback = resolve_config_paths(&exe_dir, None);
        assert!(!p_fallback.is_portable);
        assert_eq!(p_fallback.config_path, Path::new(&exe_dir).join("config.toml"));

        // config.toml next to exe -> portable mode.
        std::fs::write(exe_dir.join("config.toml"), "").unwrap();
        let p_portable = resolve_config_paths(&exe_dir, Some(&appdata_dir));
        assert!(p_portable.is_portable);
        assert_eq!(p_portable.config_path, exe_dir.join("config.toml"));
        assert_eq!(p_portable.log_dir, exe_dir.join("logs"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_13_i18n_locale_parsing_and_strings() {
        assert_eq!(Locale::default(), Locale::En);
        assert_eq!(Locale::parse_with_fallback(""), (Locale::En, false));
        assert_eq!(Locale::parse_with_fallback("en"), (Locale::En, false));
        assert_eq!(Locale::parse_with_fallback("english"), (Locale::En, false));
        assert_eq!(Locale::parse_with_fallback("vi"), (Locale::Vi, false));
        assert_eq!(Locale::parse_with_fallback("vietnamese"), (Locale::Vi, false));
        assert_eq!(Locale::parse_with_fallback("zh-CN"), (Locale::ZhCn, false));
        assert_eq!(Locale::parse_with_fallback("zh_CN"), (Locale::ZhCn, false));
        assert_eq!(Locale::parse_with_fallback("zh"), (Locale::ZhCn, false));
        assert_eq!(Locale::parse_with_fallback("chinese"), (Locale::ZhCn, false));
        assert_eq!(Locale::parse_with_fallback("fr-FR"), (Locale::En, true));

        assert!(Locale::parse_strict("vi").is_ok());
        assert!(Locale::parse_strict("xx-unknown").is_err());

        for locale in Locale::ALL {
            let s = locale.strings();
            assert!(!s.status_active.is_empty());
            assert!(!s.menu_toggle.is_empty());
            assert!(!s.menu_language.is_empty());
            assert!(!s.cli_help_body.is_empty());
            assert!(s.format_current_app("wt.exe").contains("wt.exe"));
            assert!(!s.menu_add_to_terminals.is_empty());
            assert!(!s.menu_add_to_bypass.is_empty());
            assert!(!s.menu_remove_override.is_empty());
        }

        let cfg = CompiledConfig::from_toml_str("[general]\nlanguage = \"unknown-lang\"\n").unwrap();
        assert_eq!(cfg.language, Locale::En);
        assert!(cfg.language_warning.is_some());

        let cfg_default = default_config();
        assert_eq!(cfg_default.language, Locale::En);
        assert!(cfg_default.language_warning.is_none());
    }

    #[test]
    fn test_14_resolve_config_paths_readonly_portable_fallback_and_unicode() {
        let base = std::env::temp_dir().join(format!(
            "kinto_unicode_测试_Tiếng Việt_{}",
            std::process::id()
        ));
        let exe_dir = base.join("Program Dir");
        let appdata_dir = base.join("User Data");
        std::fs::create_dir_all(&exe_dir).unwrap();
        let cfg_file = exe_dir.join("config.toml");
        std::fs::write(&cfg_file, "[general]\nlanguage = \"en\"\n").unwrap();

        // Writable Unicode path with spaces -> portable mode.
        let p_ok = resolve_config_paths(&exe_dir, Some(&appdata_dir));
        assert!(p_ok.is_portable);
        assert!(p_ok.fallback_reason.is_none());
        assert_eq!(p_ok.config_path, cfg_file);

        // Read-only portable config -> graceful fallback to user config dir.
        let mut perms = std::fs::metadata(&cfg_file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&cfg_file, perms).unwrap();

        let p_ro = resolve_config_paths(&exe_dir, Some(&appdata_dir));
        assert!(!p_ro.is_portable);
        assert!(p_ro.fallback_reason.is_some());
        assert_eq!(p_ro.config_path, appdata_dir.join("kinto-rs").join("config.toml"));

        // Restore write permission so cleanup succeeds cleanly on Windows.
        let mut perms = std::fs::metadata(&cfg_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&cfg_file, perms).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_15_i18n_menu_strings_have_no_tabs_or_newlines() {
        for locale in Locale::ALL {
            let s = locale.strings();
            let fields = [
                s.status_active,
                s.status_paused,
                s.status_bypass,
                s.status_no_active_app,
                s.rdp_badge,
                s.tooltip_paused,
                s.tooltip_bypass,
                s.menu_toggle,
                s.menu_unstick,
                s.menu_physical_keyboard,
                s.menu_profile_windows,
                s.menu_profile_apple,
                s.menu_profile_chromebook,
                s.menu_language,
                s.menu_current_app_prefix,
                s.menu_current_app_suffix,
                s.menu_current_app_none,
                s.menu_add_to_terminals,
                s.menu_add_to_bypass,
                s.menu_remove_override,
                s.menu_open_config,
                s.menu_reload_config,
                s.menu_open_log,
                s.menu_autostart,
                s.menu_about,
                s.menu_exit,
            ];
            for field in fields {
                assert!(
                    !field.contains('\t') && !field.contains('\n'),
                    "locale {locale} field {field:?} must not contain tab or newline"
                );
            }
            let toggle = s.toggle_entry("Ctrl+Alt+Shift+K".to_string());
            assert_eq!(toggle.label, s.menu_toggle);
            assert_eq!(toggle.format_win32_tab(), format!("{}\tCtrl+Alt+Shift+K", s.menu_toggle));
            assert_eq!(toggle.format_paren(), format!("{} (Ctrl+Alt+Shift+K)", s.menu_toggle));

            let unstick = s.unstick_entry("Ctrl+Alt+Shift+U".to_string());
            assert_eq!(unstick.label, s.menu_unstick);
            assert_eq!(unstick.format_win32_tab(), format!("{}\tCtrl+Alt+Shift+U", s.menu_unstick));
            assert_eq!(unstick.format_paren(), format!("{} (Ctrl+Alt+Shift+U)", s.menu_unstick));
        }
    }

    #[test]
    fn test_16_tray_theme_parse_and_validation() {
        use crate::types::TrayTheme;

        let cfg_default = default_config();
        assert_eq!(cfg_default.tray_theme, TrayTheme::Auto);

        let cfg_omitted = CompiledConfig::from_toml_str("[general]\nlanguage = \"en\"\n").unwrap();
        assert_eq!(cfg_omitted.tray_theme, TrayTheme::Auto);

        for (raw, expected) in [
            ("auto", TrayTheme::Auto),
            ("DARK", TrayTheme::Dark),
            ("  Light ", TrayTheme::Light),
            ("native", TrayTheme::Native),
        ] {
            let toml = format!("[general]\ntray_theme = \"{raw}\"\n");
            let cfg = CompiledConfig::from_toml_str(&toml).unwrap();
            assert_eq!(cfg.tray_theme, expected);
        }

        let err = CompiledConfig::from_toml_str("[general]\nlanguage = \"en\"\ntray_theme = \"acrylic\"\n")
            .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("general.tray_theme"));
        assert_eq!(err.line, Some(3));
        assert!(err.message.contains("tray_theme"));
    }
}
