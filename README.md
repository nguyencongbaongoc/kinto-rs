<p align="center">
  <img src="docs/assets/kinto-logo.png" width="96" alt="Kinto logo" />
</p>

<h1 align="center">kinto-rs</h1>

<p align="center">
  <strong>Single-binary macOS-style keyboard shortcut remapper for Windows 10/11 &amp; Linux, written in pure Rust.</strong>
</p>

<p align="center">
  <b>English</b> | <a href="README.vi.md">Tiếng Việt</a> | <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml"><img src="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/releases/latest"><img src="https://img.shields.io/github/v/release/nguyencongbaongoc/kinto-rs" alt="Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--2.0-blue.svg" alt="License: GPL-2.0" /></a>
  <img src="https://img.shields.io/badge/platforms-Windows%2010%2F11%20x64%20%7C%20Linux%20x86__64-informational" alt="Platforms" />
</p>

---

## Overview

`kinto-rs` is an independent, community-built Rust reimplementation inspired by [`rbreaves/kinto`](https://github.com/rbreaves/kinto). It is not an official release and is not affiliated with or endorsed by the upstream Kinto project.

It brings familiar macOS shortcuts (`Cmd+C/V/X/Z/A/T/W/Q/Tab`, wordwise navigation, Emacs keys, Finder mods, editor/browser/terminal bindings) to **Windows 10/11 x64** and **Linux x86_64** with zero scripting runtimes or dynamic VC++ dependencies.

- **Windows**: Single ~1 MB native GUI executable (`+crt-static`, baseline x86-64 — no `VCRUNTIME140.dll`, Python, AutoHotkey, or Strawberry Perl required).
- **Linux**: Pure-Rust `evdev`/`uinput` engine, `x11rb` + Sway/Hyprland IPC (with safe GNOME/KDE Wayland fallback), Unix domain socket IPC, `inotify` hot-reload, and StatusNotifierItem tray (`ksni`) with headless fallback.
- **Multilingual**: Default **English (`en`)**, hot-switchable to **Tiếng Việt (`vi`)** and **简体中文 (`zh-CN`)** from the tray menu, CLI (`--lang`), or `config.toml`.
- **IME & international layout safe**: Plain typing keys pass through untouched with original scan codes; built-in AltGr guard prevents stuck modifiers on European/Vietnamese/CJK layouts.

> Full upstream parity audit: [`docs/kinto-audit.md`](docs/kinto-audit.md) | Manual QA checklist: [`docs/manual-qa.md`](docs/manual-qa.md)

---

## Upstream Kinto vs `kinto-rs`

| Aspect | Upstream `rbreaves/kinto` | `kinto-rs` |
| :--- | :--- | :--- |
| Runtime dependencies | AutoHotkey + Strawberry Perl + Chocolatey (Windows) / Python + xkeysnail (Linux) | **None** — single native Rust binary |
| Windows binary size | Multi-file scripts + runtimes | **~1.02 MB** static-CRT `.exe` |
| Configuration | Regex-mutated `.ahk`/`.vbs` or Python config | Typed `config.toml` + live ~200 ms hot-reload (`ArcSwap`) |
| Comment-preserving UI toggles | Rewrites scripts with Perl | `toml_edit` keeps all comments & formatting |
| Languages | English only | **English**, **Tiếng Việt**, **简体中文** |
| Read-only portable safety | Not applicable | Automatic fallback to `%APPDATA%\kinto-rs\` / `$XDG_CONFIG_HOME/kinto-rs/` |
| Sticky `Cmd+Tab` recovery | Basic handler | Explicit state tracking + `switcher_idle_timeout_ms` + panic-safe release |
| Windows Task Scheduler autostart | Startup VBScript launcher | Native `HighestAvailable` XML task (Unicode/space safe) + SID-scoped pipe DACL |
| Linux display servers | X11 (xkeysnail) | X11 (`x11rb`) + Sway/Hyprland IPC + safe Wayland fallback |
| Optional mouse hook | Separate tools | Lazy opt-in (`enable_mouse_hook = false` by default, 0 overhead) |

---

## Remote Desktop Compatibility

Honest matrix for controlling Windows from macOS/iOS or connecting outbound from Windows/Linux:

| Scenario / Client | Works with `kinto-rs`? | Notes |
| :--- | :--- | :--- |
| **Parsec** (macOS → Windows) | Yes | Keep `ignore_external_injected = false`. With `profile = "apple"`, **disable** *"Map Command to Ctrl"* in Parsec to avoid double remapping. |
| **Moonlight** (macOS → Windows) | Yes | Keep `ignore_external_injected = false`. Disable client-side Command→Ctrl mapping when using `profile = "apple"`. |
| **Jump Desktop** (macOS → Windows RDP) | Yes | Set `on_remote_session = "apple"`, enable *"Send macOS Shortcuts"*, and **disable** *"Key Conversions"*. |
| **Official Microsoft RDP / Windows App** (macOS / iOS → Windows) | Limited (client limitation) | The official client does **not** transmit bare `Command` key events over RDP; a Windows-side remapper cannot reconstruct key events it never receives. |
| **Deskflow / Barrier / Synergy** | Yes | Keep `ignore_external_injected = false` and avoid double remapping on the sender side. |
| **Outbound clients** (`mstsc.exe`, `msrdc.exe`, `anydesk.exe`, `vncviewer.exe`, `remmina`, etc.) | Auto-bypass | Listed in `[apps].remote_bypass` so local keys pass straight through. |

---

## Windows Installation (10 1809+ / 11 x64)

1. Download **`kinto-rs-x86_64-pc-windows-msvc.exe`** from the [Releases](https://github.com/nguyencongbaongoc/kinto-rs/releases/latest) page (optionally rename it to `kinto-rs.exe`).
2. Move it to a **permanent folder** before enabling Autostart (for example `C:\Tools\kinto-rs\kinto-rs.exe` — avoid running Autostart straight from `Downloads`).
3. Verify integrity against `SHA256SUMS.txt`:
   ```powershell
   Get-FileHash .\kinto-rs.exe -Algorithm SHA256
   ```
4. Launch `kinto-rs.exe`. The original Kinto logo appears in the System Tray.
   - **Portable mode**: Place a writable `config.toml` next to `kinto-rs.exe` (configs and `logs/` stay beside the exe).
   - **Read-only fallback**: If the folder or `config.toml` is read-only (e.g. `C:\Program Files\kinto-rs\`), `kinto-rs` automatically falls back to `%APPDATA%\kinto-rs\` and logs the reason without crashing.
   - **SmartScreen note**: Unsigned community binaries may trigger Windows SmartScreen on first launch. Verify the SHA-256 checksum first, then click *More info → Run anyway*.
   - **Elevated windows & Autostart**: Enable *Start at Login* from the tray (or `--install-autostart`) to create a `HighestAvailable` Task Scheduler logon task so shortcuts work in elevated windows too. Non-elevated CLI commands still communicate via a user-SID-restricted Named Pipe DACL.

---

## Linux Installation (x86_64)

Three distribution options are provided in [Releases](https://github.com/nguyencongbaongoc/kinto-rs/releases/latest) and `packaging/linux/`:

### Option 1 — Portable tarball + `install.sh` (Ubuntu, Debian, Fedora, Arch, Mint, openSUSE, Alpine)

```bash
tar -xzf kinto-rs-x86_64-linux.tar.gz
cd kinto-rs
./install.sh
```

`install.sh` and `uninstall.sh` are strict POSIX `sh` scripts (supporting systemd and non-systemd distros such as Alpine, Void, and OpenRC, with no `bash`/`jq`/`python3` dependency). `install.sh` checks your architecture, installs the binary to `/usr/local/bin/kinto-rs`, deploys `70-kinto-rs.rules` (`/etc/udev/rules.d/`, using `TAG+="uaccess"` for immediate local-session access plus `GROUP="input"` fallback, and removing any legacy `99-kinto-rs.rules`), `kinto-rs.conf` (`/etc/modules-load.d/`), `kinto-rs.service` (`systemd --user`), desktop entry and hicolor PNG icons, loads `uinput`, and adds your user to the `input` group (via `usermod` or BusyBox `addgroup`). On non-systemd systems without `systemd --user`, it installs an XDG autostart entry at `~/.config/autostart/kinto-rs.desktop` and prints manual background launch instructions. (Pass `--user` for a `~/.local/bin` install without `sudo`/`doas`.)

> On systemd-logind distros, `TAG+="uaccess"` grants immediate access without requiring a relogin. On non-systemd distros (or if `install.sh` newly added your user to the `input` group as fallback), **log out and log back in** (or reboot) before starting.

### Option 2 — Debian / Ubuntu / Mint / Pop!_OS (`.deb`)

```bash
sudo dpkg -i kinto-rs_*_amd64.deb
sudo usermod -aG input "$USER"   # then log out and back in
```

### Start as a user service (never root)

```bash
systemctl --user enable --now kinto-rs.service
```

### Wayland Notes (GNOME / KDE)

- **X11**: Automatic active-window & fullscreen detection via pure-Rust `x11rb`.
- **Wayland (Sway & Hyprland)**: Automatic active-window detection via `SWAYSOCK` and `HYPRLAND_INSTANCE_SIGNATURE`.
- **Wayland (GNOME / KDE / locked compositors)**: Compositors that restrict window-title introspection fall back safely to the `GUI` category without crashing. Global hotkeys, tray switching, and CLI controls remain fully functional.

### Uninstall

```bash
./uninstall.sh
```

Your user configuration at `~/.config/kinto-rs/config.toml` is preserved.

---

## Configuration, Hotkeys & Languages

On first run, `kinto-rs` writes a well-commented `config.toml` (defaults to **English**):

- **Windows portable**: `<exe_dir>\config.toml` (if writable)
- **Windows standard / fallback**: `%APPDATA%\kinto-rs\config.toml`
- **Linux portable**: `<bin_dir>/config.toml` (if writable)
- **Linux standard**: `$XDG_CONFIG_HOME/kinto-rs/config.toml` (or `~/.config/kinto-rs/config.toml`)

```toml
[general]
language = "en"              # "en" | "vi" | "zh-CN"
profile = "windows"          # "windows" | "apple" | "chromebook"
enabled = true
ignore_external_injected = false
switcher_idle_timeout_ms = 4000
bypass_fullscreen = true
on_remote_session = "keep"   # "keep" | "apple" | "passthrough"
tray_theme = "auto"          # "auto" | "dark" | "light" | "native" (Windows-only; ignored on Linux)

[mouse]
enable_mouse_hook = false    # Lazy WH_MOUSE_LL on Windows (0 overhead when false)
```

> **Windows tray menu theme (`general.tray_theme`)**: Renders a Direct2D software-drawn popup menu matching your selected theme (`"auto"` follows Windows light/dark mode, `"dark"`, `"light"`, or `"native"`). Respects Windows High Contrast mode and automatically falls back to native `TrackPopupMenuEx` if needed. Ignored silently on Linux.

### Default Global Hotkeys

| Hotkey | Action |
| :--- | :--- |
| `Ctrl+Alt+Shift+K` | Toggle `kinto-rs` Enabled / Paused |
| `Ctrl+Alt+Shift+P` | Cycle Physical Keyboard Profile (`Windows` → `Apple` → `Chromebook`) |
| `Ctrl+Alt+Shift+U` | Emergency Unstick (release all virtual modifiers) |

### Hot Language Switching

Switch between **English**, **Tiếng Việt**, and **简体中文** anytime via:
- Tray menu: **Language (EN)** (labeled **Ngôn ngữ (VI)** / **语言 (ZH)** when switched)
- CLI: `kinto-rs --lang vi` (or `en`, `zh-cn`)
- Editing `general.language` in `config.toml`

---

## CLI Reference

| Flag | Description |
| :--- | :--- |
| *(none)* | Run in background with System Tray |
| `--trace-keys` | Enable diagnostic key tracing in log file |
| `--lang <en\|vi\|zh-cn>` | Switch running instance language or override CLI output language |
| `--check` | Validate embedded defaults & resolved config path |
| `--validate <path>` | Validate a specific TOML config file |
| `--print-default-config` | Print embedded `default.toml` to stdout (redirect-safe on Windows) |
| `--status` | Query running instance status via IPC |
| `--pause` / `--resume` / `--toggle` | Control running instance via IPC |
| `--reload` | Reload `config.toml` in running instance |
| `--unstick` | Release all stuck virtual modifiers |
| `--profile <windows\|apple\|chromebook>` | Switch active keyboard profile via IPC |
| `--install-autostart` / `--uninstall-autostart` / `--autostart-status` | Manage Task Scheduler (Windows) or `systemd --user` (Linux) |
| `--dump-apps` | Show configured app lists, overrides, and active window info |
| `--version` / `--help` | Print version or localized help |

---

## Build from Source

Requires Rust stable (`1.80+`):

```bash
git clone https://github.com/nguyencongbaongoc/kinto-rs.git
cd kinto-rs

# Windows (static CRT configured in .cargo/config.toml)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release

# Linux static musl binary
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

---

## Screenshots

> Real desktop screenshots of the Windows System Tray popup menus (`tray-menu-en.png`, `tray-menu-i18n.png`) and terminal CLI output (`cli-windows.png`) are intentionally omitted here until captured on an interactive desktop session (no mockups are used). Contributions with real screenshots are welcome under `docs/screenshots/`.

---

## Credits & License

- Sincere thanks to **Ben Reaves (`rbreaves`)** and all contributors to **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)** for the original concept, shortcut mappings, and reference configuration.
- This repository is an independent pure-Rust reimplementation maintained at **[`nguyencongbaongoc/kinto-rs`](https://github.com/nguyencongbaongoc/kinto-rs)**. It is not affiliated with or endorsed by the upstream Kinto project.
- Licensed under the **GNU General Public License v2.0 (`GPL-2.0-only`)** — see [`LICENSE`](LICENSE).
- **Icon attribution**: The application icon is derived from the GPL-2.0 assets in `rbreaves/kinto`. If the upstream author prefers `kinto-rs` to use a separate icon set to avoid any brand confusion, we will gladly replace it promptly upon request via [GitHub Issues](https://github.com/nguyencongbaongoc/kinto-rs/issues).

---

## Support / Donate

If you would like to support the **original Kinto project and its author** first or alongside this project, please visit **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)**.

The options below are purely voluntary donations to help maintain the independent Rust rewrite `kinto-rs`:

<table>
  <tr>
    <td align="center" width="50%">
      <strong>Techcombank (Vietnam — VietQR / napas 247)</strong><br /><br />
      <img src="docs/assets/donate-techcombank-qr.png" width="200" alt="Techcombank VietQR code" /><br /><br />
      <strong>Bank:</strong> Techcombank (Vietnam)<br />
      <strong>Account Holder:</strong> <code>NGUYEN CONG BAO NGOC</code><br />
      <strong>Account Number:</strong> <code>999332266053</code> (<code>9993 3226 6053</code>)
    </td>
    <td align="center" width="50%">
      <strong>USDT (BNB Smart Chain — BEP20)</strong><br /><br />
      <img src="docs/assets/donate-usdt-bep20-qr.png" width="200" alt="USDT BEP20 QR code" /><br /><br />
      <strong>Network:</strong> BNB Smart Chain (BEP20)<br />
      <strong>Minimum Deposit:</strong> <code>0.001 USDT</code><br />
      <strong>Address:</strong><br />
      <code>0x358d1560e9ff0a4ad08ff0d504cf7531442edd9c</code>
    </td>
  </tr>
</table>

> **Warning**: Send USDT **only** over the **BNB Smart Chain (BEP20)** network. Sending funds on the wrong network may result in permanent loss.
