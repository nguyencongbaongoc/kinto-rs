# `kinto-rs` Manual QA Checklist (Windows & Linux)

> Use this checklist to verify `kinto-rs` after building release binaries on Windows 10/11 x64 or Linux x86_64.
> Default modifier mapping (`profile = "windows"`):
> - **`Cmd`** = physical left/right `Alt` (sends virtual `Ctrl` in GUI, `RCtrl` in Terminal)
> - **`Option` (`Opt`)** = physical `Win`/`Super` or `RCtrl` (sends virtual `Alt`)
> - **`Ctrl`** = physical `LCtrl` (sends virtual `Win`/`Super` in GUI, stays `LCtrl` in Terminal)
>
> Under `profile = "apple"`: **`Cmd`** = physical `Win/Command`, **`Opt`** = `Alt/Option`, **`Ctrl`** = `LCtrl`.

---

## 0. Pre-flight & Portability

- [ ] Confirm release binary exists (`target\release\kinto-rs.exe` on Windows or `kinto-rs` on Linux).
- [ ] **Portable vs User Config**:
  - Writable `config.toml` next to binary -> **Portable mode**, logs in `<exe_dir>/logs/kinto-rs.log`.
  - Read-only `config.toml` or read-only directory (e.g. `C:\Program Files\kinto-rs\`) -> automatic **fallback** to `%APPDATA%\kinto-rs\` (Windows) or `$XDG_CONFIG_HOME/kinto-rs/` (Linux), no crash, fallback logged clearly.
  - Paths containing spaces and Unicode characters (Vietnamese / Chinese) load config, write logs, and register autostart XML cleanly.
- [ ] Verify stdout redirection works on Windows (`kinto-rs.exe --print-default-config > out.toml`) and produces a non-empty valid TOML file (`kinto-rs.exe --validate out.toml` exits `0`).
- [ ] Run `kinto-rs --check` -> exit code `0`.
- [ ] Start `kinto-rs` with no args -> verify the original Kinto logo appears in the System Tray (or clean headless fallback log on Linux desktops without a StatusNotifierItem host).

---

## 1. Windows Terminal / PowerShell / WSL & Linux Terminals

- [ ] Tray icon switches to the **Terminal** (`>_`) badge when focusing `wt.exe`, `pwsh.exe`, `gnome-terminal`, `konsole`, `kitty`, `alacritty`, etc.
- [ ] **`Cmd+T`** / **`Cmd+W`**: New tab / Close tab (`Ctrl+Shift+T/W` in POSIX/WT; `Ctrl+T/W` in ConEmu).
- [ ] **`Cmd+C`** / **`Cmd+V`**: Copy / Paste (`Ctrl+Shift+C/V` in POSIX/WT; `Enter`/`Ctrl+V` in `cmd.exe`; `Ctrl+Ins`/`Shift+Ins` in `mintty.exe`).
- [ ] Physical **`Ctrl+C`** sends `SIGINT` (`^C`), NOT `Win+C` or Copy.
- [ ] **`Cmd+.`** in Terminal sends `SIGINT` (`Ctrl+C`).

---

## 2. Editors, IDEs & Browsers

- [ ] **Wordwise & linewise navigation** (`Opt+Left/Right/Backspace/Delete`, `Cmd+Left/Right/Up/Down/Backspace`).
- [ ] **`Opt+Up/Down`** acts as `PgUp`/`PgDn` outside editors and passes through untouched inside editors.
- [ ] **VS Code / VSCodium / Cursor / Windsurf**: `Ctrl+P/N` -> `Up/Down`, `Opt+Shift+G` -> Source Control.
- [ ] **Sublime Text**: `Cmd+Shift+[/]` -> previous/next tab (`Ctrl+PgUp/PgDn`), `Cmd+G`/`Cmd+Shift+G` -> find next/prev.
- [ ] **IntelliJ**: `Cmd+,` Settings, `Cmd+;` Project Structure, `Cmd+O`/`Cmd+Shift+O`, `Cmd+W`, `Cmd+0..9`.
- [ ] **Browsers**: `Cmd+[/]` Back/Forward, `Cmd+Shift+[/]` Prev/Next tab, `Cmd+Opt+I/J` DevTools.
- [ ] **`mac_desktop_gestures = false` default**: Verify `Ctrl+Left/Right` is NOT stolen in editors or terminals.

---

## 3. Multilingual Support (`en` / `vi` / `zh-CN`)

- [ ] Default language on fresh install is **English (`"en"`)**.
- [ ] Switch via Tray submenu **Language / 语言 / Ngôn ngữ** -> `Tiếng Việt` -> `简体中文` -> `English`:
  - Menu labels, status header, tooltip, and About dialog update immediately without restart.
  - `[general].language` is updated in `config.toml` while preserving all comments.
- [ ] Run `kinto-rs --lang vi --help`, `kinto-rs --lang zh-cn --help`, `kinto-rs --lang en --help`.
- [ ] Tooltip stays under 127 UTF-16 code units with no broken surrogate pairs for Vietnamese and Chinese strings.

---

## 4. IME & International Layouts

- [ ] Test Vietnamese typing (UniKey, EVKey, Windows Telex, Linux IBus-Bamboo / Fcitx5): plain characters pass through untouched (`tieengs vieetj` -> `tiếng việt`).
- [ ] Verify AltGr (`LCtrl+RAlt` heuristic / scan code `0x21D`) does not stick `LWin` or `RCtrl` on European layouts (AZERTY/QWERTZ/UK).
- [ ] Verify bare `Alt`/`Ctrl` tap+release does not flash the Windows Start Menu (`menu_mask_vk = "0xE8"`).

---

## 5. Mac → Windows Remote Desktop & Bypass

- [ ] **Parsec / Moonlight / Deskflow**: Keep `ignore_external_injected = false`; when using `profile = "apple"` on Windows host, disable *"Map Command to Ctrl"* / *"Key Conversions"* on the Mac client.
- [ ] **Jump Desktop (RDP)**: Set `on_remote_session = "apple"`, disable *"Key Conversions"*, enable *"Send macOS Shortcuts"*.
- [ ] **Official Microsoft RDP (macOS/iOS)**: Note limitation — bare `Command` key events are not forwarded over RDP; Windows host cannot reconstruct keys that never arrive.
- [ ] Outbound remote clients (`mstsc.exe`, `msrdc.exe`, `anydesk.exe`, `parsec.exe`, `moonlight.exe`, `remmina`, etc.) automatically enter `Bypass`.

---

## 6. Windows Technical Resilience

- [ ] **IPC across integrity levels**: With `kinto-rs.exe` running elevated via Task Scheduler (`HighestAvailable`), confirm a **non-elevated** terminal can run `kinto-rs.exe --status`, `--pause`, `--resume`, `--lang vi`, `--dump-apps`.
- [ ] **Sticky `Cmd+Tab`**: Hold `Cmd`, tap `Tab` 3 times, verify switcher stays open and releases cleanly (or auto-releases after `switcher_idle_timeout_ms = 4000`).
- [ ] **Emergency Unstick**: `Ctrl+Alt+Shift+U` releases all 8 virtual modifiers.
- [ ] **Sleep / Wake / Lock / Unlock**: Verify modifiers are released via `WTSRegisterSessionNotification` on the hidden top-level window (never `HWND_MESSAGE`).
- [ ] **`explorer.exe` restart**: Verify tray icon recovers automatically via `TaskbarCreated`.
- [ ] **Optional Mouse Hook (`enable_mouse_hook = false`)**: Verify zero mouse hook thread when disabled; live enable/disable toggles thread cleanly.
- [ ] **Config Hot-Reload**: Valid edits reload in ~200 ms; invalid TOML shows error balloon with line number and keeps previous config.
- [ ] **Task Scheduler Autostart**: Move `kinto-rs.exe` to a permanent folder first, then test `--install-autostart`, `--autostart-status`, and `--uninstall-autostart` (including paths with spaces/Unicode).

---

## 7. Linux-Specific Checks

- [ ] Install via `packaging/linux/install.sh` (or `.deb`), verify `uinput` module, `/etc/udev/rules.d/70-kinto-rs.rules`, `uaccess` / `input` group access, and `systemctl --user enable --now kinto-rs.service` (or `~/.config/autostart/kinto-rs.desktop` on non-systemd distros; runs as user, never root).
- [ ] Confirm `kinto-rs` does not grab its own `kinto-rs virtual keyboard`, mice, or power buttons.
- [ ] Plug/unplug a USB keyboard and verify hotplug detection.
- [ ] Verify active window detection on X11 (`x11rb`), Sway (`SWAYSOCK`), and Hyprland (`HYPRLAND_INSTANCE_SIGNATURE`).
- [ ] On GNOME/KDE Wayland without window-title IPC: confirm safe GUI fallback with informative log and working hotkeys/CLI/tray.
- [ ] Send `SIGINT`/`SIGTERM` -> confirm physical keyboards are ungrabbed cleanly and no modifiers remain stuck.
- [ ] Verify `packaging/linux/uninstall.sh` removes installed files while preserving `~/.config/kinto-rs/config.toml`.
