# Upstream `rbreaves/kinto` Windows Audit & `kinto-rs` Parity Matrix

> **Audit Basis**: Verified directly against the read-only upstream `rbreaves/kinto` repository (commit `4a3bfe7`, branch `master`):
> `windows/kinto.ahk` (1215 lines), `windows/detectUSB.ahk` (38 lines), `windows/usb.vbs` (73 lines), `windows/toggle_kb.bat` (65 lines), `windows/kinto-start.vbs` (7 lines), `windows/NoShell.vbs` (14 lines), `windows/autohotkey.ps1` (22 lines), `windows/theme_ubuntu.reg` (28 lines), `setup.py` (139 lines), `README.md` (661 lines), and `assets/*.ico` (10 files).

## Legend

| Status | Meaning |
| :--- | :--- |
| `Supported` | Implemented with full behavioral parity to upstream `rbreaves/kinto` (Windows). |
| `Adapted` | Implemented cleanly in Rust/Win32 with deliberate architectural or UX improvements over upstream's AHK/VBScript/Perl hacks. |
| `Skipped` | Intentionally omitted from `kinto-rs`; rationale documented in the table and in [Skipped Upstream Features](#skipped-upstream-features). |
| `EXTRA` | Added in `kinto-rs` beyond upstream `rbreaves/kinto` (Windows). Clearly flagged here and in `config/default.toml`. |

---

## 1. Keyboard Profiles & Core Modifier Remapping

Upstream defines four keyboard profiles via comment-toggling markers (`; WinModifiers`, `; MacModifiers`, `; Chromebook`, `; IBM`, `; CB/IBM`, `; Default`) rewritten in place by Strawberry Perl in `windows/toggle_kb.bat`. `kinto-rs` models profiles declaratively in Rust without mutating files.

| Feature / Profile | Upstream Source | Upstream Behavior | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Windows keyboard profile (`win`) | `windows/kinto.ahk:39,48-49,355-359`; `setup.py:38-40`; `windows/toggle_kb.bat:17-26` | `LAlt→LCtrl`, `RAlt→RCtrl`, `RCtrl→RAlt`, `LWin→LAlt`, `LCtrl→LWin` | `Supported` | Default `profile = "windows"` in `config/default.toml`. |
| Apple keyboard profile (`mac`) | `windows/kinto.ahk:40,46-47,361-363`; `setup.py:35-37`; `windows/toggle_kb.bat:28-37` | `LWin→LCtrl`, `RWin→RCtrl`, `LCtrl→LWin` (`Alt`/`Option` stays `Alt`) | `Supported` | `profile = "apple"`; also usable via `on_remote_session = "apple"` for macOS→Windows RDP. |
| Chromebook profile (`chrome`) | `windows/kinto.ahk:41,50-51,349,351,353,368-370,458-500`; `setup.py:53-59`; `windows/toggle_kb.bat:39-49` | `LAlt→LCtrl`, `RCtrl→RAlt`, `LCtrl→LAlt`, disables `LWin`/`RWin`/`RAlt`, CapsLock Off, `LWin`/`RAlt`+letter sends `Win+<key>` and `Space→Ctrl+Esc` | `Adapted` | `profile = "chromebook"` remaps `LAlt→LCtrl`/`RCtrl`, `LCtrl→LAlt`, `RCtrl→RAlt` natively (leaves `LWin`/`RWin`/`CapsLock` pass-through in v0.1). |
| IBM (No Super/Win key) profile (`ibm`) | `windows/kinto.ahk:42,52-53,349-353,198`; `setup.py:57-62`; `windows/toggle_kb.bat:51-62` | `LAlt→LCtrl`, `RAlt→RCtrl`, `RCtrl→RAlt`, `CapsLock→LWin`, `LCtrl→LAlt`, `SetCapsLockState, AlwaysOff` | `Skipped` | Rare legacy hardware lacking a Super/Win key; hijacking `CapsLock` globally causes confusion and layout breakage. |
| Base GUI modifier map | `README.md:249-254`; `windows/kinto.ahk:345-347` | Physical `Ctrl→Win`, `Win/Alt→Alt`, `Alt/Cmd→Ctrl` | `Supported` | Handled by pure-Rust `kinto-core` state machine. |
| Base Terminal modifier map | `README.md:256-261` | Physical `Ctrl→LCtrl`, `Win/Alt→Alt`, `Alt/Cmd→RCtrl` (+Shift where terminal expects it) | `Supported` | Driven by `AppCategory::Terminal` and `AppHint` (`PosixTerminal`/`ConEmu`/`Cmd`/`Mintty`). |
| `Alt+Tab` / `Cmd+Tab` & `Ctrl+Tab` switcher fix | `windows/kinto.ahk:294-341` | Custom `*tab::` handler translating physical `Cmd+Tab` to `Alt+Tab` while keeping `Ctrl+Tab` usable across apps | `Adapted` | Tracked via explicit switcher modifier state + `switcher_idle_timeout_ms = 4000` safety auto-release (`EXTRA`). |
| `ReleaseModifiers` helper | `windows/kinto.ahk:102,126,911-920` | Sends key-up for all 8 L/R modifiers on suspend/exit | `Supported` | Upgraded with manual hotkey (`unstick`) and panic-hook release (`EXTRA`). |
| Start Menu suppression on Win key | `windows/kinto.ahk:365-367` | Commented-out `$LCtrl up::Send {Ctrl down}{LWin up}{Ctrl up}` | `Adapted` | Replaced by unassigned Menu Mask Key `0xE8` (`menu_mask_vk = "0xE8"`, `EXTRA`). |
| Disable `Win+Up`/`Win+Down` | `windows/kinto.ahk:372-374` | `#Down::return` / `#Up::return` (avoid Sublime multi-cursor conflict) | `Adapted` | Handled per-context in editor/wordwise rules without blindly breaking Windows Snap everywhere. |
| `Alt+Enter` / `RAlt+Enter→Insert` | `windows/kinto.ahk:383-392` | Sends `Insert` if `RAlt` held, else `Alt+Enter` | `Adapted` | Preserves `Alt+Enter`; avoids brittle physical `RAlt` check on AltGr keyboards. |
| `Opt+Esc→Pause` (`!Esc`) | `windows/kinto.ahk:394-395` | `!Esc::SendInput, {Pause}` | `Supported` | Enabled under `features.window_shortcuts`. |
| Commented media key remaps (Insert/Home/PgUp/Del/End/PgDn) | `windows/kinto.ahk:200-210` | Disabled example block for keyboards without media keys | `Skipped` | Disabled in upstream; destructive to navigation keys if enabled. |
| `nxplayer.bin` TotalSpaces2 hack | `windows/kinto.ahk:212-221` | `+F8::Send !+-`, `+F6::Send !+=` (comment says `Shift-F9`!) | `Skipped` | Hardcoded user-specific NoMachine/TotalSpaces2 workaround; `nxplayer.bin` itself stays in `remote_bypass`. |

---

## 2. Application Groups & Classification

Upstream uses AutoHotkey `GroupAdd` (`windows/kinto.ahk:135-196`). `kinto-rs` classifies foreground windows by **lowercase `.exe` basename** only (no directory paths) in `config/default.toml` under `[apps]`.

| App Group | Upstream Source | Upstream Matchers | `kinto-rs` Config Key | Status | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `terminals` | `windows/kinto.ahk:135-147` | `ubuntu.exe`, `ubuntu2004.exe`, `ConEmu.exe`, `ConEmu64.exe`, `powershell.exe`, `WindowsTerminal.exe`, `Hyper.exe`, `mintty.exe`, `Cmd.exe`, `box.exe`, `Terminus.exe`, `Fluent Terminal ahk_class ApplicationFrameWindow`, `ahk_class Console_2_Main` | `[apps].terminals` | `Adapted` | All 11 `.exe` names lowercased + modern `wt.exe`, `pwsh.exe`, `alacritty.exe`, `wezterm-gui.exe`, `kitty.exe` (`EXTRA`). Non-exe class matchers (`Fluent Terminal`, `Console_2_Main`) are omitted from `.exe` list; can be mapped if running as a dedicated `.exe`. |
| `posix` | `windows/kinto.ahk:149-158` | `ubuntu.exe`, `ubuntu2004.exe`, `ConEmu.exe`, `ConEmu64.exe`, `Hyper.exe`, `mintty.exe`, `Terminus.exe`, `WindowsTerminal.exe`, `Fluent Terminal`, `Console_2_Main` | `AppHint::PosixTerminal` | `Supported` | Derived automatically from terminal classification (with `ConEmu`, `Cmd`, `Mintty` hints). |
| `ConEmu` | `windows/kinto.ahk:160-161` | `ConEmu.exe`, `ConEmu64.exe` | `AppHint::ConEmu` | `Supported` | Distinguishes `Ctrl+T` / `Ctrl+W` behavior vs POSIX terminals. |
| `ExcPaste` | `windows/kinto.ahk:163-164` | `Cmd.exe`, `mintty.exe` | `AppHint::Cmd` / `AppHint::Mintty` | `Supported` | Special copy/paste sequences for CMD (`Enter` / `Ctrl+V`) and mintty (`Ctrl+Ins` / `Shift+Ins`). |
| `editors` | `windows/kinto.ahk:166-168` | `sublime_text.exe`, `VSCodium.exe`, `Code.exe` | `[apps].editors` | `Adapted` | Lowercased + includes `devenv.exe`, `idea.exe`, `idea64.exe`, plus modern `cursor.exe`, `windsurf.exe` (`EXTRA`). |
| `vscode` | `windows/kinto.ahk:190-191` | `VSCodium.exe`, `Code.exe` | `AppHint::VsCode` | `Adapted` | Extended to cover `cursor.exe` and `windsurf.exe` (`EXTRA`). |
| `vstudio` | `windows/kinto.ahk:193` | `devenv.exe` | `[apps].editors` | `Skipped` (group rules) | Upstream defines `GroupAdd, vstudio, ahk_exe devenv.exe` but **never uses it** in any `#IfWinActive` block. `devenv.exe` is still listed in `[apps].editors` so `page_nav_alt_arrows` respects editor exclusion. |
| `intellij` | `windows/kinto.ahk:195-196` | `idea.exe`, `idea64.exe` | `AppHint::IntelliJ` | `Supported` | Included in `[apps].editors` and matched with `AppHint::IntelliJ`. |
| `browsers` | `windows/kinto.ahk:170-173,187-188` | `chrome.exe`, `opera.exe`, `firefox.exe`, `msedge.exe` (legacy UWP Edge commented out) | `[apps].browsers` | `Adapted` | All 4 `.exe` names + modern `brave.exe`, `vivaldi.exe`, `arc.exe` (`EXTRA`). |
| `remotes` | `windows/kinto.ahk:175-185` | `VirtualBoxVM.exe`, `mstsc.exe`, `anydesk.exe`, `msrdc.exe`, `nxplayer.bin`, `vmconnect.exe`, `RemoteDesktopManagerFree.exe`, `vncviewer.exe`, `Remote Desktop ahk_class ApplicationFrameWindow` | `[apps].remote_bypass` | `Adapted` | All 8 executable names lowercased (keeping `nxplayer.bin` verbatim) + modern `parsecd.exe`, `parsec.exe`, `moonlight.exe`, `teamviewer.exe`, `rustdesk.exe`, `deskflow.exe`, `barrier.exe`, `synergy.exe` (`EXTRA`). Legacy UWP `Remote Desktop` class matcher skipped. |
| `game_bypass` | — | — | `[apps].game_bypass` | `EXTRA` | User-configurable `.exe` list to bypass remapping for games (empty by default). |
| `ignored` | — | — | `[apps].ignored` | `EXTRA` | User-configurable `.exe` list to disable remapping unconditionally (empty by default). |
| `[apps.overrides]` | — | — | `[apps.overrides]` | `EXTRA` | Per-`.exe` override map (`"foo.exe" = "terminal"` / `"ignored"`, etc.) editable via TOML or tray quick-overrides. |
| `[[custom_rules]]` | `README.md:346-370` (manual AHK edit) | Editing `~/.kinto/kinto.ahk` directly | `[[custom_rules]]` | `EXTRA` | Declarative TOML rule overrides (`profile`, `category`, `from`, `to`, `description`) without code edits. |

---

## 3. Window, System & Navigation Shortcuts

| Shortcut (Logical Mac / Upstream AHK) | Upstream Source | Upstream Action | `kinto-rs` Feature / Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Wordwise: `Cmd+Up/Down` (`^Up`/`^Down`) & `+Shift` | `windows/kinto.ahk:275-279` | `Ctrl+Home` / `Ctrl+End` (+Shift) | `wordwise` — `Supported` | Enabled by default. |
| Wordwise: `Cmd+Backspace` (`$^Backspace`) | `windows/kinto.ahk:280` | `Shift+Home`, `Delete` (delete to line start) | `wordwise` — `Supported` | Enabled by default. |
| Wordwise: `Opt+Backspace` (`!Backspace`) | `windows/kinto.ahk:281` | `Ctrl+Backspace` (delete word left) | `wordwise` — `Supported` | Enabled by default. |
| Wordwise: `Opt+Left/Right` & `+Shift` | `windows/kinto.ahk:282-285` | `Ctrl+Left/Right` (+Shift) | `wordwise` — `Supported` | Enabled by default. |
| Wordwise: `Cmd+Left/Right` & `+Shift` | `windows/kinto.ahk:286-289` | `Home` / `End` (+Shift) | `wordwise` — `Supported` | Enabled by default. |
| Page Nav: `Opt+Up/Down` (`$!Up`/`$!Down`) | `windows/kinto.ahk:397-401` | `PgUp` / `PgDn` (excluded in `editors`) | `page_nav_alt_arrows` — `Supported` | Enabled by default. |
| `Cmd+Q` (`^q`) | `windows/kinto.ahk:403-404` | `Alt+F4` (close app) | `window_shortcuts` — `Supported` | Uses `Alt+F4` globally (browser `Alt+F, X` exit-all override deferred). |
| `Cmd+M` (`^m`) | `windows/kinto.ahk:406-407` | `WinMinimize, A` | `window_shortcuts` — `Supported` | Dispatched via `EngineCommand::MinimizeActiveWindow`. |
| `Cmd+Opt+M` (`!^m`) | `windows/kinto.ahk:409-414` | Minimize all except active window | `Skipped` | Not implemented in v0.1 (avoids minimizing unrelated multi-monitor windows). |
| `Cmd+H` (`^h`) | `windows/kinto.ahk:416-426` | Hide/minimize all windows of active class | `window_shortcuts` — `Supported` | Dispatched via `EngineCommand::HideActiveApp`. |
| `Cmd+Opt+H` (`!^h`) | `windows/kinto.ahk:428-439` | Hide/minimize all except active app class | `Skipped` | Not implemented in v0.1 (avoids slow window-enumeration side effects on tool windows). |
| `Cmd+F3` (`^F3`) | `windows/kinto.ahk:441-442` | `Win+D` (Show Desktop) | `window_shortcuts` — `Supported` | Enabled by default. |
| `Cmd+Shift+3` (`^+3`) | `windows/kinto.ahk:448-449` | `PrintScreen` (full screenshot) | `mac_screenshot_shortcut` — `Supported` | Gated by config toggle (`true` by default). |
| `Cmd+Shift+4` (`^+4`) | `windows/kinto.ahk:451-452` | `Win+Shift+S` (region screenshot) | `mac_screenshot_shortcut` — `Supported` | Gated by config toggle (`true` by default). |
| `Cmd+Shift+5` | — | Not in upstream `windows/kinto.ahk` | `mac_screenshot_shortcut` — `EXTRA` | Maps to `Win+Shift+S` (Snipping Tool capture UI). |
| `Cmd+Space` (`$^Space`) | `windows/kinto.ahk:515-516` | `Ctrl+Esc` (Start Menu) | `mac_launcher_shortcut` + `launcher_target` — `EXTRA` | Upstream hardcodes `Ctrl+Esc`; `kinto-rs` adds toggle + customizable `launcher_target` (e.g. `"Ctrl+Esc"`, `"Alt+Space"` for PowerToys Run / Flow Launcher). |
| Emoji panel (`Ctrl+Cmd+Space`) | `windows/kinto.ahk:444-446` | Commented out (`Win+;`) | `Skipped` | Commented out in upstream; Windows `Win+.` / `Win+;` works natively with physical Super. |
| Open File Browser (`Cmd+Opt+Space`) | `windows/kinto.ahk:454-456` | Commented out (`Win+E`) | `Skipped` | Commented out in upstream. |
| `Cmd+.` (`^.`) outside terminals/remotes | `windows/kinto.ahk:502-503` | `Esc` | `emacs_keys` — `Supported` | In terminals, sends `Ctrl+C` (SIGINT) instead (`kinto.ahk:776`). |
| Emacs keys (`Ctrl+N/P/F/B/A/E/D/K`) | `windows/kinto.ahk:504-513` | `Down`/`Up`/`Right`/`Left`/`Home`/`End`/`Delete`/`Shift+End, Backspace` (outside `terminals` & `remotes`) | `emacs_keys` — `Supported` | Enabled by default. |

---

## 4. File Explorer (Finder Mods)

Scoped to `ahk_class CabinetWClass ahk_exe explorer.exe` (`windows/kinto.ahk:227-269`), controlled by `finder_mods = true`.

| Shortcut (Logical Mac / Upstream AHK) | Upstream Source | Upstream Action | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `Cmd+I` (`^i`) | `windows/kinto.ahk:228` | `Alt+Enter` (Properties) | `Supported` | `finder_mods`. |
| `Cmd+R` (`^r`) | `windows/kinto.ahk:229` | `F5` (Refresh) | `Supported` | `finder_mods`. |
| `Cmd+1`..`Cmd+4` (`^1`..`^4`) | `windows/kinto.ahk:230-233` | `Ctrl+Shift+2` / `6` / `5` / `1` (View modes) | `Supported` | `finder_mods`. |
| `Cmd+Up` (`^Up`) | `windows/kinto.ahk:234` | `Alt+Up` (Parent folder) | `Supported` | `finder_mods`. |
| `Cmd+Left` / `Cmd+Right` (`^Left`/`^Right`) | `windows/kinto.ahk:235-236` | `Alt+Left` / `Alt+Right` (History Back/Forward) | `Supported` | `finder_mods`. |
| `Cmd+[` / `Cmd+]` (`^[`/`^]`) | `windows/kinto.ahk:245-246` | `Alt+Left` / `Alt+Right` (History Back/Forward) | `Supported` | `finder_mods`. |
| `Cmd+Shift+O` (`^+o`) | `windows/kinto.ahk:247` | `Ctrl+Enter` (Open in new window) | `Supported` | `finder_mods`. |
| `Cmd+Delete` / `Cmd+Backspace` | `windows/kinto.ahk:248-249` | `Delete` (Send to Recycle Bin) | `Supported` | `finder_mods`. |
| Block `Cmd+D` (`^d`) | `windows/kinto.ahk:250` | Suppress Explorer's unusual `Ctrl+D` delete | `Supported` | Note upstream syntax quirk: trailing comma `^d::return,`. |
| `Cmd+Down` (`^Down`) via COM `Shell.Application` | `windows/kinto.ahk:237-244` | Iterates `ComObjCreate("Shell.Application").Windows` to call `window.Navigate(item.Path)` | `Skipped` | Blocking cross-process COM automation inside a low-level keyboard hook risks hook timeout/eviction and freezes Explorer; `Enter` opens selected items natively. |
| `$Enter` → `F2` rename (unless focus in `Edit`/`Search`/etc.) | `windows/kinto.ahk:251-256` | `ControlGetFocus` heuristic to rename instead of open | `Skipped` | `ControlGetFocus` is unreliable on Win11 XAML/WinUI File Explorer (`Microsoft.UI.Content.DesktopChildSiteBridge`), breaking normal `Enter` in address/search bars and dialogs. |
| `$BackSpace` / `$Delete` → `SoundBeep, 600, 300` | `windows/kinto.ahk:257-268` | Blocks plain Backspace/Delete and plays error beep unless in text control | `Skipped` | Same Win11 XAML focus detection failure risk; silently swallowing `Delete`/`Backspace` or beeping in file dialogs is disruptive. |

---

## 5. Browser Shortcuts

Scoped to `[apps].browsers` (`windows/kinto.ahk:611-640`).

| Shortcut (Logical Mac / Upstream AHK) | Upstream Source | Upstream Action | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `Cmd+[` / `Cmd+]` (`^[`/`^]`) | `windows/kinto.ahk:613-614` | `Alt+Left` / `Alt+Right` (Back/Forward) | `mac_browser_nav` — `EXTRA` (toggle) | Behavior matches upstream; the dedicated `mac_browser_nav` config toggle is `EXTRA`. |
| `Cmd+Shift+[` / `Cmd+Shift+]` (`^+[`/`^+]`) | `windows/kinto.ahk:616-617` | `Ctrl+PgUp` / `Ctrl+PgDn` (Previous/Next tab) | `mac_browser_nav` — `EXTRA` (toggle) | Behavior matches upstream; toggle is `EXTRA`. |
| `Cmd+Opt+Left/Right` (`^!Left`/`^!Right`) | `windows/kinto.ahk:618-619` | `Ctrl+PgUp` / `Ctrl+PgDn` | `mac_browser_nav` — `Supported` | Gated by `features.mac_browser_nav`. |
| `Ctrl+Left/Right` (`#Left`/`#Right`) in browsers | `windows/kinto.ahk:620-621` | `Ctrl+PgUp` / `Ctrl+PgDn` | `Skipped` (browser tab) | Replaced by optional `mac_desktop_gestures` (Virtual Desktop, default `false`); use `Cmd+Shift+[`/`]` or `Cmd+Opt+Left/Right` for tabs. |
| `Cmd+Q` (`^q`) | `windows/kinto.ahk:622` | `Alt+F`, `X` (Exit all browser windows) | `Adapted` | Falls back to global `window_shortcuts` `Alt+F4` in v0.1. |
| `Cmd+Opt+I` / `Cmd+Opt+J` (`!^i`/`!^j`) | `windows/kinto.ahk:624-625` | `Ctrl+Shift+I` / `Ctrl+Shift+J` (DevTools) | `mac_browser_nav` — `Supported` | Gated by `features.mac_browser_nav`. |
| `Cmd+,` (`^,`) Firefox / Chrome / Edge / Opera | `windows/kinto.ahk:627-639` | Opens preferences (`about:preferences`, `Alt+E S Enter`, `Ctrl+F12`) | `Skipped` | Not implemented in v0.1 (`AppHint::Firefox`/`Chromium`/`Opera` classified for future rules). |
| `Cmd+Shift+N` (`^+n`) Firefox | `windows/kinto.ahk:629` | `Ctrl+Shift+P` (New Private Window) | `Skipped` | Not implemented in v0.1; can be added via `[[custom_rules]]`. |

---

## 6. Terminal Shortcuts

Scoped to `[apps].terminals` (`windows/kinto.ahk:733-908`), controlled by `terminal_shortcuts = true`.

| Shortcut (Logical Mac / Upstream AHK) | Upstream Source | Upstream Action | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Copy `Cmd+C` (`^c`) | `windows/kinto.ahk:748-771` | `cmd.exe`/`box.exe`: `Enter`; `mintty.exe`: `Ctrl+Ins`; others: `Ctrl+Shift+C` | `Supported` | Fixes upstream's broken `ahk_group cmd.exe` bug at line 767. |
| Interrupt `Ctrl+C` (physical Ctrl) & `Cmd+.` (`^.`) | `windows/kinto.ahk:773-776` | Sends `Ctrl+C` (SIGINT) | `Supported` | Physical `Ctrl` passes through as `LCtrl` in terminals. |
| Paste `Cmd+V` (`$^v`) | `windows/kinto.ahk:785-798` | `mintty.exe`: `Shift+Ins`; `posix`: `Ctrl+Shift+V`; `box.exe`: `RButton`; others: `Ctrl+V` | `Supported` | `terminal_shortcuts`. |
| Windows Terminal `$#+c::return` | `windows/kinto.ahk:778-782` | Intended to no-op `Ctrl+Shift+C` in WT (buggy AHK syntax) | `Skipped` | Upstream's runtime `if WinActive(...)` around a `::` hotkey is invalid in AHK v1 and actually runs globally. Modern Windows Terminal handles copy natively. |
| New Tab `Cmd+T` (`$^t`) (`posix`) | `windows/kinto.ahk:803-813` | `ConEmu`: `Ctrl+T`; `Console_2_Main`: `F1`; others: `Ctrl+Shift+T` | `Supported` | Scoped via `AppHint::PosixTerminal` / `AppHint::ConEmu`. |
| Close Tab `Cmd+W` (`$^w`) (`posix`) | `windows/kinto.ahk:816-823` | `ConEmu`: `Ctrl+W`; others: `Ctrl+Shift+W` | `Supported` | Scoped via `AppHint::PosixTerminal` / `AppHint::ConEmu`. |
| `Cmd+X/A/Z/F` in terminals | — | — | `EXTRA` | Maps to `Ctrl+Shift+X/A/F` and `Ctrl+Z` under `terminal_shortcuts`. |
| Clear `Cmd+L` (`^l`) (`posix`) | `windows/kinto.ahk:825` | Types `clear{Enter}` | `Skipped` | Not implemented in v0.1 (avoids injecting raw text while inside `vim`/`less`/interactive TUIs). |
| Clear + Scrollback `Cmd+K` (`^k`) (`posix`) | `windows/kinto.ahk:828` | Types `clear && printf '\e[3J'{Enter}` | `Skipped` | Not implemented in v0.1 for the same TUI safety reason; customizable via terminal profile. |
| Dead `Send {End}` / `Send {Home}` lines | `windows/kinto.ahk:736-745` | Commented `#e`/`!e`/`#a`/`!a` leaving orphaned `Send` lines | `Skipped` | Upstream dead code bug. |
| Commented `#0..#z` / `!0..!z` pass-through | `windows/kinto.ahk:829-907` | Remaps physical `Ctrl` back to `LCtrl` in POSIX terminals | `Supported` | Handled natively by the `AppCategory::Terminal` modifier rule (`physical Ctrl → LCtrl`). |

---

## 7. Editor & IDE Shortcuts

Controlled by `editor_mods = true`.

| Editor / Group | Upstream Source | Upstream Bindings | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| VS Code / VSCodium (`vscode`) | `windows/kinto.ahk:643-663` | `Ctrl+P`→`Up`, `Ctrl+N`→`Down`, `Opt+Shift+G`→`Ctrl+Shift+G` (Source Control). Note: ST2CODE lines (`648-654`) & SIGINT (`656-659`) are commented out by default. | `Adapted` | Extended to `cursor.exe` and `windsurf.exe` (`EXTRA`). |
| Sublime Text (`sublime_text.exe`) | `windows/kinto.ahk:665-731` | Switch file, Fullscreen, Paste history, Scroll lines, Tab switch, Overwrite, Case sensitive, Replace, Find next/prev/under, Go to line, Swap lines, Sort, Layouts | `Adapted` | Core subset implemented in v0.1 (`Cmd+G`, `Cmd+Shift+G`, `Ctrl+G`, `Cmd+Shift+[`, `Cmd+Shift+]`); fixes upstream inverted tab order (`616-617` vs `686-687`). |
| IntelliJ (`idea.exe`, `idea64.exe`) | `windows/kinto.ahk:518-608` | Tool windows (`^0..9`), Settings, Project structure, Find, Navigation, Delete line, Word del, Close tab, Selection, etc. | `Adapted` | Core subset implemented in v0.1 (11 rule families: `Cmd+,`, `Cmd+;`, `Cmd+G`, `Cmd+Shift+G`, `Cmd+N`, `Cmd+O`, `Cmd+Shift+O`, `Cmd+W`, `Cmd+Backspace`, `Opt+Up/Down`, `Cmd+0..9`). |

---

## 8. Tray Menu, Hotkeys, Installer & Helper Features

| Feature | Upstream Source | Upstream Behavior | `kinto-rs` Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Tray left/double-click menu | `windows/kinto.ahk:8-24,70` | Opens tray menu on single left-click (`0x202`) or double-click (`0x203`) | `Supported` | Native Win32 tray icon. |
| Tray: Keyboard Types submenu | `windows/kinto.ahk:39-42,60,72-86` | `Windows`, `Apple`, `Chromebook`, `IBM` → invokes `NoShell.vbs toggle_kb.bat <type>` | `Adapted` | In-process switch for `Windows`, `Apple`, `Chromebook` (no Perl, no restart). `IBM` skipped. |
| Tray: Suspend Kinto | `windows/kinto.ahk:64,99-123` | Suspends hook, releases modifiers, swaps icon to `kinto-white.ico`, kills `detectUSB.ahk`, sends `Alt+Tab` | `Adapted` | Clean in-process enable/disable toggle with icon update; no spurious `Alt+Tab` refocus hack. |
| Tray: Autodetect Keyboards | `windows/kinto.ahk:61-63,88-92`; `windows/detectUSB.ahk:1-38`; `windows/usb.vbs:1-73` | Spawns `cmd.exe` + `cscript //nologo usb.vbs` on every `WM_DEVICECHANGE` (0x219) querying WMI `Win32_PnPEntity WHERE Service='kbdhid'` | `Skipped` | See [Skipped Upstream Features](#skipped-upstream-features). |
| Tray: `OptSpecialChars Shift+Opt+Cmd+O` | `windows/kinto.ahk:66,922-1215` | Toggles Unicode symbol & dead-key insertion on `Alt+<key>` with modal `MsgBox` alerts (including `apple_logo_alert`) | `Skipped` | See [Skipped Upstream Features](#skipped-upstream-features). |
| Tray: Close / Exit | `windows/kinto.ahk:69,125-131` | Releases modifiers, closes `detectUSB.ahk`, exits | `Supported` | Releases all modifiers cleanly before exit. |
| Tray: `toml_edit` quick-overrides | — | — | `EXTRA` | Mutates `config/default.toml` (or user config) preserving comments & formatting for quick profile/feature/app toggles. |
| Strawberry Perl self-modifying `toggle_kb.bat` | `windows/toggle_kb.bat:1-65` | Runs `C:\Strawberry\perl\bin\perl.exe -pi -e` regexes over `kinto.ahk` and `kinto-start.vbs` | `Skipped` | Replaced by declarative TOML config + in-memory state. |
| Chocolatey / AHK / Strawberry Perl installer | `windows/autohotkey.ps1:1-22`; `setup.py:27-30` | Downloads Chocolatey, installs `autohotkey.install` and `strawberryperl` | `Skipped` | `kinto-rs` compiles to a single self-contained native binary with zero runtime dependencies. |
| Ubuntu Terminal Registry theme | `windows/theme_ubuntu.reg:1-28`; `setup.py:65-66` | Runs `regedit` to overwrite `HKCU\Console\ColorTable00..15` globally | `Skipped` | Unrelated cosmetic side effect that alters every user console window globally. |
| `kinto-start.vbs` / `NoShell.vbs` UAC launchers | `windows/kinto-start.vbs:1-7`; `windows/NoShell.vbs:1-14`; `setup.py:72-76` | Hardcoded `C:\Program Files\AutoHotkey\AutoHotkey.exe` launched with `"runas"` via Startup folder symlink | `Skipped` | Replaced by Task Scheduler `HighestAvailable` autostart (`EXTRA`). |
| Global hotkey: `toggle` | — | — | `EXTRA` | Default `Ctrl+Alt+Shift+K`. |
| Global hotkey: `cycle_profile` | — | — | `EXTRA` | Default `Ctrl+Alt+Shift+P` (honors `cycle_includes_paused = false`). |
| Global hotkey: `unstick` | — | — | `EXTRA` | Default `Ctrl+Alt+Shift+U` (releases all stuck modifiers immediately). |

---

## 9. Complete List of `EXTRA` Features Beyond Upstream

Every capability added in `kinto-rs` that does not exist in `rbreaves/kinto` (Windows):

1. **`mac_browser_nav` toggle** — Dedicated boolean in `[features]` to enable/disable `Cmd+[`/`]` (Back/Forward) and `Cmd+Shift+[`/`]` (Tab switch) independently of other shortcuts.
2. **`mac_desktop_gestures`** — Optional `Ctrl+Left`/`Right` → Virtual Desktop switching (`Win+Ctrl+Left/Right`) and `Ctrl+Up` → Task View (`Win+Tab`). Defaults to `false` and is scoped to `Gui`/`Browser` only (see [dedicated section below](#why-mac_desktop_gestures-defaults-to-false)).
3. **`mac_launcher_shortcut` + customizable `launcher_target`** — Toggle for `Cmd+Space` plus configurable target (e.g. `"Ctrl+Esc"` for Start Menu, `"Alt+Space"` for PowerToys Run / Flow Launcher), instead of upstream's hardcoded `Ctrl+Esc`.
4. **`mac_screenshot_shortcut` (including `Cmd+Shift+5`)** — Toggle covering `Cmd+Shift+3` → `PrintScreen`, `Cmd+Shift+4` → `Win+Shift+S`, **and** `Cmd+Shift+5` → `Win+Shift+S` (upstream only had `+3` and `+4`).
5. **`on_remote_session`** — `"keep"` | `"apple"` | `"passthrough"` policy triggered when running inside a Windows Remote Desktop (RDP) session. Particularly useful for macOS→Windows RDP (`on_remote_session = "apple"`).
6. **`switcher_idle_timeout_ms`** — Default `4000` ms (`0` = disable); auto-releases sticky `Cmd+Tab` / `Alt+Tab` modifier state if the physical key-up event is dropped (e.g. across UAC prompts, lock screens, or remote disconnects).
7. **`ignore_external_injected`** — Controls whether `LLKHF_INJECTED` events **not** tagged with `KINTO_EXTRA_INFO` (`0x4B49_4E54_4F5F_5253`) are ignored. Defaults to `false` because Parsec, Moonlight, RDP, and Deskflow inject keystrokes from remote Mac clients.
8. **Optional lazy `WH_MOUSE_LL` hook** (`enable_mouse_hook`, `natural_scroll`, `natural_hscroll`, `cmd_scroll_zoom`) — Off by default (`enable_mouse_hook = false`, zero CPU/thread overhead when disabled). When enabled, supports macOS natural vertical/horizontal scrolling and `Cmd+Scroll` zoom.
9. **Tray `toml_edit` quick-overrides** — Safe, comment-preserving TOML updates from the system tray without destroying user formatting.
10. **Hot-reload config watcher** — Watches the config file and reloads rules/app classifications automatically without restarting the process.
11. **Task Scheduler `HighestAvailable` autostart** — Clean, silent startup registration that avoids UAC prompts on login and handles elevated foreground windows (unlike upstream's `kinto-start.vbs` Startup symlink).
12. **IPC / CLI flags** — Programmatic control and single-instance coordination (e.g. status, toggle, profile switch, reload, exit).
13. **Rolling log** — Diagnostic rotating log file for troubleshooting hooks, foreground classification, and remote session behavior.
14. **Menu Mask Key `0xE8`** (`menu_mask_vk = "0xE8"`) — Unassigned VK sent to suppress stray Windows Start Menu / menu-bar activation flashes on bare `Alt`/`Win` releases.
15. **AltGr heuristic** — Detects synthetic `LCtrl+RAlt` AltGr sequences on international keyboard layouts so non-US characters are not corrupted by modifier remapping.
16. **Fullscreen bypass** (`bypass_fullscreen = true`) — Automatically bypasses remapping when a fullscreen app/game owns the foreground.
17. **Panic-hook key release** — Installs a panic hook that releases all synthesized/tracked modifier keys so a crash cannot leave `Ctrl`/`Alt`/`Win`/`Shift` stuck down.
18. **Additional modern config ergonomics** — `cycle_includes_paused`, modern terminal/editor/browser/remote `.exe` defaults, `game_bypass`, `ignored`, `[apps.overrides]`, declarative `[[custom_rules]]`, and global hotkeys (`toggle`, `cycle_profile`, `unstick`).

---

## 10. Why `mac_desktop_gestures` Defaults to `false`

`mac_desktop_gestures` maps:
- `Ctrl+Left` / `Ctrl+Right` → Switch Virtual Desktop (`Win+Ctrl+Left` / `Win+Ctrl+Right`)
- `Ctrl+Up` → Task View (`Win+Tab`)

It defaults to **`false`** and, even when enabled, is **strictly scoped to `Gui` and `Browser` categories only** for three reasons:

1. **Upstream does not map these globally**: In `windows/kinto.ahk`, `Ctrl+Left`/`Right` (`#Left`/`#Right`) is only bound inside `browsers` (`lines 620-621`, to switch tabs), `intellij` (`lines 572-573`, to switch editor tabs), and commented out for `nxplayer.bin` (`lines 220-221`). There is no global Mission Control / Spaces mapping in upstream Windows Kinto.
2. **Severe shortcut conflicts in Editors & Terminals**:
   - In **VS Code / Cursor / Windsurf / Sublime / IntelliJ**, `Ctrl+Left`/`Right` and `Ctrl+Up` are heavily used for editor tab/method navigation, terminal/word movement, and multi-cursor/pane workflows.
   - In **Terminals** (POSIX shells, `tmux`, `vim`/`neovim`), physical `Ctrl+Left`/`Right` sends word-motion escape sequences (`^[[1;5D` / `^[[1;5C`). Intercepting them breaks CLI editing immediately.
3. **Browser tab-navigation overlap**: Even inside `Browser`, enabling `mac_desktop_gestures` takes precedence over upstream's `Ctrl+Left`/`Right` tab-switching binding (`windows/kinto.ahk:620-621`). Keeping it off by default preserves upstream compatibility and avoids surprising users who expect macOS-style `Ctrl+Tab` or `Cmd+Shift+[`/`]` tab navigation.

---

## 11. Skipped Upstream Features

| Skipped Feature | Upstream Location | Reason for Skipping |
| :--- | :--- | :--- |
| Strawberry Perl self-modifying regexes (`toggle_kb.bat`) | `windows/toggle_kb.bat:12-62`; `setup.py:34-73` | Mutates `kinto.ahk` and `kinto-start.vbs` on disk using regexes; requires installing Strawberry Perl (`C:\Strawberry\perl\bin\perl.exe`), fragile across upgrades, and suffers from regex bugs (e.g. unescaped slash in `setup.py:71`). Replaced by typed TOML config. |
| Chocolatey / AutoHotkey / Perl installer | `windows/autohotkey.ps1:1-22`; `setup.py:27-30` | `kinto-rs` is a standalone compiled Rust binary requiring no external runtime or package manager. |
| `Option` special chars & dead-key table + Apple logo `MsgBox` | `windows/kinto.ahk:66,922-1215` | Intercepts almost every `Alt+<key>` and `Alt+Shift+<key>` globally (breaking international AltGr layouts and standard `Alt` shortcuts), triggers `Win+L` lock on `Option+L` (`lines 1155-1159`) and Xbox Game Bar on `Option+G` (`lines 1124-1129`), and pops a modal `MsgBox` inserting Private Use Area glyph `{U+F000}` on `Option+Shift+K` (`lines 1139-1153`). Use Windows Emoji/Symbols picker (`Win+.`), WinCompose, or PowerToys Quick Accent instead. |
| IBM (No Super/Win key) profile | `windows/kinto.ahk:42,52-53,198,349-353` | Targets legacy keyboards without a Win/Super key by remapping `CapsLock→LWin` and forcing `CapsLock AlwaysOff`. Rare edge case; conflicts with modern CapsLock usages. |
| Ubuntu Terminal Registry theme | `windows/theme_ubuntu.reg:1-28`; `setup.py:65-66` | Unconditionally modifies `HKCU\Console\ColorTable00..15` for all Windows console applications—unrelated to key remapping and destructive to user terminal colors. |
| WMI USB keyboard autodetect via `cscript` | `windows/detectUSB.ahk:1-38`; `windows/usb.vbs:1-73` | Spawns hidden `cmd.exe` + `cscript` processes invoking WMI on every `WM_DEVICECHANGE` (high latency/flicker/AV noise). Also contains a real bug at `usb.vbs:61`: `StrComp(deviceVID(i), "05AC") = -1` only flags VIDs lexicographically *less* than `"05AC"`, misclassifying VIDs `> "05AC"` as Apple keyboards! Use explicit profile switching, `cycle_profile`, or `on_remote_session`. |
| `kinto-start.vbs` / `NoShell.vbs` `"runas"` launchers | `windows/kinto-start.vbs:1-7`; `windows/NoShell.vbs:1-14` | Hardcodes `C:\Program Files\AutoHotkey\AutoHotkey.exe` and triggers Startup-folder UAC prompts. Replaced by Task Scheduler `HighestAvailable`. |
| Explorer COM `Cmd+Down`, `$Enter→F2`, `$BackSpace`/`$Delete` beep | `windows/kinto.ahk:237-268` | COM automation blocks low-level hooks; `ControlGetFocus` fails on Win11 XAML File Explorer controls. |
| `nxplayer.bin` TotalSpaces2 hack | `windows/kinto.ahk:212-221` | Personal macOS TotalSpaces2 hotkey workaround (`+F8`/`+F6`). |
| Commented media keys, unused `vstudio` group | `windows/kinto.ahk:193,200-210` | Disabled/unused upstream definitions | Disabled/unused in upstream. |

---

## 12. Upstream Bugs & Quirks Discovered During Audit

For traceability, the following defects were verified directly in upstream `rbreaves/kinto`:

- **`windows/kinto.ahk:214-218`**: Comment says `Shift-F9 on Right Swipe`, code binds `+F6::Send !+=`.
- **`windows/kinto.ahk:250`**: Trailing comma typo `^d::return,`.
- **`windows/kinto.ahk:398,502,518,611,627-639,643,665,733,801`**: Nested `#If` / `#IfWinActive` blocks—AHK v1 does not nest `#If` directives; each `#If` replaces the previous context globally.
- **`windows/kinto.ahk:616-617` vs `686-687`**: Browser tab switching maps `^+[`→`Ctrl+PgUp` (prev) / `^+]`→`Ctrl+PgDn` (next), whereas Sublime Text reverses them (`^+{`→`Ctrl+PgDn` next / `^+}`→`Ctrl+PgUp` prev).
- **`windows/kinto.ahk:736-745`**: Commented-out `#e`/`!e`/`#a`/`!a` labels leave dangling `Send {End}` / `Send {Home}` / `return` lines.
- **`windows/kinto.ahk:767`**: `If not WinActive("ahk_group cmd.exe")` references a nonexistent group (should be `ahk_exe cmd.exe`).
- **`windows/kinto.ahk:780-782`**: Runtime `If WinActive(...)` wraps `$#+c::return` hotkey label, which AHK v1 ignores when registering hotkeys.
- **`windows/kinto.ahk:1139-1141`**: Hardcodes `apple_logo_alert:=1` inside the hotkey body and sends `{U+F000}` (instead of `{U+F8FF}`).
- **`windows/usb.vbs:61`**: `StrComp(deviceVID(i), "05AC") = -1` should be `<> 0`; any vendor ID sorting after `"05AC"` (e.g. `1038`, `1532`, `258A`, `3434`) is misidentified as Apple.
- **`setup.py:68`**: `(stvscode and (default > 0 or default < 3))` is always true for any integer (intended `and`).
- **`setup.py:71`**: Unescaped `/` in `s/(; )(.*)(; CB/IBM - ST2CODE)/$2$3/gm` causes a Perl syntax error for Chromebook/IBM + Sublime VS Code keymap selection.

---

## 13. Icon Assets Audit (`assets/*.ico`)

Upstream `rbreaves/kinto` `assets/` contains **10 `.ico` files**:

1. `assets/kinto-black-invert.ico`
2. `assets/kinto-black.ico`
3. `assets/kinto-color-black-invert.ico`
4. `assets/kinto-color-black.ico`
5. `assets/kinto-color-invert-border.ico`
6. `assets/kinto-color-invert.ico`
7. `assets/kinto-color-white-invert.ico`
8. `assets/kinto-color.ico`
9. `assets/kinto-white-invert.ico` *(referenced in `windows/kinto.ahk:27,32,112-113` for active state)*
10. `assets/kinto-white.ico` *(referenced in `windows/kinto.ahk:104` for suspended state)*

**`kinto-rs` decision**: `kinto-rs` preserves the **original `rbreaves/kinto` color logo** (`assets/kinto-color.ico`, highest-resolution 256×256 RGBA frame) and exports crisp multi-DPI assets for both platforms:
- **Windows (`crates/kinto-app/assets/`)**: `app.ico` (16/20/24/32/48/256 px PNG-in-ICO), `tray_gui.ico` (16/20/24/32/48 px), `tray_terminal.ico` (with `>_` badge), and `tray_paused.ico` (desaturated with `||` pause badge).
- **Linux (`packaging/linux/icons/`)**: `kinto-rs.png` (256 px), hicolor sizes (16/24/32/48/128/256 px), plus status variants (`gui`, `terminal`, `paused`), and embedded 32×32 ARGB32 pixmaps for StatusNotifierItem (`ksni`).

---

## 14. Remote Desktop Guidance Summary (`README.md:146-210`)

- **macOS → Windows via Parsec / Moonlight / Deskflow**: Keep `ignore_external_injected = false` so remotely injected key events are processed by `kinto-rs`. If you set `profile = "apple"` on the Windows host, **disable** "Map Command to Ctrl" / key conversions in the remote client to prevent double remapping.
- **macOS → Windows via RDP (`mstsc` / Jump Desktop)**: Set `on_remote_session = "apple"` (or switch profile to `"apple"`) and in Jump Desktop disable *"Key Conversions"* while enabling *"Send macOS Shortcuts"* (`README.md:164`).
- **Windows → Remote (`mstsc`, `msrdc`, `anydesk`, `vncviewer`, `VirtualBoxVM`, `vmconnect`, etc.)**: Listed in `[apps].remote_bypass` so local `kinto-rs` passes all physical keys straight through to the remote session.
