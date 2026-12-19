<p align="center">
  <img src="docs/assets/kinto-logo.png" width="96" alt="Kinto 原始图标" />
</p>

<h1 align="center">kinto-rs</h1>

<p align="center">
  <strong>适用于 Windows 10/11 与 Linux 的纯 Rust 单文件 macOS 风格快捷键重映射工具。</strong>
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README.vi.md">Tiếng Việt</a> | <b>简体中文</b>
</p>

<p align="center">
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml"><img src="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/releases/latest"><img src="https://img.shields.io/github/v/release/nguyencongbaongoc/kinto-rs" alt="Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--2.0-blue.svg" alt="License: GPL-2.0" /></a>
  <img src="https://img.shields.io/badge/platforms-Windows%2010%2F11%20x64%20%7C%20Linux%20x86__64-informational" alt="Platforms" />
</p>

---

## 简介

`kinto-rs` 是由社区独立构建的 Rust 重写项目，灵感来源于 [`rbreaves/kinto`](https://github.com/rbreaves/kinto)。它并非官方发布版本，也与上游 Kinto 项目无隶属或背书关系。

它将熟悉的 macOS 快捷键（`Cmd+C/V/X/Z/A/T/W/Q/Tab`、按词/行导航、Emacs 键位、Finder 习惯、编辑器/浏览器/终端映射）带到 **Windows 10/11 x64** 和 **Linux x86_64**，无需安装任何脚本运行时或额外依赖。

- **Windows**：单一约 1.02 MB 原生 GUI 可执行文件（静态 CRT `+crt-static`，标准 x86-64 基线 — 无需 `VCRUNTIME140.dll`、Python、AutoHotkey 或 Strawberry Perl）。
- **Linux**：纯 Rust `evdev`/`uinput` 引擎、`x11rb` + Sway/Hyprland IPC（GNOME/KDE Wayland 安全回退）、Unix Domain Socket IPC、`inotify` 热重载以及支持无头模式回退的 `ksni` 系统托盘。
- **多语言**：默认 **English (`en`)**，可通过托盘菜单、CLI（`--lang`）或 `config.toml` 热切换为 **Tiếng Việt (`vi`)** 与 **简体中文 (`zh-CN`)**。
- **输入法与国际键盘安全**：普通字符键保持原样透传（兼容 UniKey、EVKey、Windows Telex、IBus、Fcitx5 及 CJK 输入法）；内置 AltGr 防护避免欧式布局修饰键卡死。

> 完整上游差异审计：[`docs/kinto-audit.md`](docs/kinto-audit.md) | 手动测试清单：[`docs/manual-qa.md`](docs/manual-qa.md)

---

## 原版 Kinto 与 `kinto-rs` 对比

| 对比项 | 原版 `rbreaves/kinto` | `kinto-rs` |
| :--- | :--- | :--- |
| 运行时依赖 | AutoHotkey + Strawberry Perl + Chocolatey (Windows) / Python + xkeysnail (Linux) | **无** — 单一原生 Rust 二进制 |
| Windows 体积 | 多文件脚本 + 运行时 | **~1.02 MB** 静态 CRT `.exe` |
| 配置方式 | 正则修改 `.ahk`/`.vbs` 或 Python 配置 | 结构化 `config.toml` + ~200 ms 热重载（`ArcSwap`） |
| 托盘快捷修改 | 使用 Perl 重写脚本 | `toml_edit` 保留全部注释与格式 |
| 界面语言 | 仅英文 | **English**、**Tiếng Việt**、**简体中文** |
| 只读便携目录回退 | 不适用 | 自动回退至 `%APPDATA%\kinto-rs\` / `$XDG_CONFIG_HOME/kinto-rs/` |
| `Cmd+Tab` 卡键恢复 | 基础处理 | 显式状态机 + `switcher_idle_timeout_ms` + panic 安全释放 |
| Windows 自启动 | Startup VBScript | 原生 `HighestAvailable` 计划任务（支持 Unicode/空格与 XML 转义）+ 按用户 SID 限制的管道 DACL |
| Linux 显示协议 | X11 (xkeysnail) | X11 (`x11rb`) + Sway/Hyprland IPC + Wayland 安全回退 |
| 可选鼠标钩子 | 独立工具 | 默认关闭（`enable_mouse_hook = false`，零 CPU/线程开销） |

---

## 远程桌面兼容性（如实说明）

| 场景 / 客户端 | 是否兼容 | 说明 |
| :--- | :--- | :--- |
| **Parsec** (Mac → Windows) | 支持 | 保持 `ignore_external_injected = false`。使用 `profile = "apple"` 时请在 Parsec 中**关闭** *"Map Command to Ctrl"*，避免双重重映射。 |
| **Moonlight** (Mac → Windows) | 支持 | 保持 `ignore_external_injected = false`。使用 `profile = "apple"` 时关闭客户端 Command→Ctrl 映射。 |
| **Jump Desktop** (Mac → Windows RDP) | 支持 | 设置 `on_remote_session = "apple"`，开启 *"Send macOS Shortcuts"* 并**关闭** *"Key Conversions"*。 |
| **官方 Microsoft RDP / Windows App** (macOS / iOS → Windows) | 受限于客户端 | 官方客户端**不会**通过 RDP 转发独立的 `Command` 键事件，Windows 端无法修复从未到达的按键。 |
| **Deskflow / Barrier / Synergy** | 支持 | 保持 `ignore_external_injected = false` 并避免发送端重复映射。 |
| **主动远控客户端** (`mstsc.exe`, `msrdc.exe`, `anydesk.exe`, `vncviewer.exe`, `remmina` 等) | 自动绕过 | 已列入 `[apps].remote_bypass`。 |

---

## Windows 安装说明（10 1809+ / 11 x64）

1. 从 [Releases](https://github.com/nguyencongbaongoc/kinto-rs/releases/latest) 下载 **`kinto-rs-x86_64-pc-windows-msvc.exe`**（可重命名为 `kinto-rs.exe`）。
2. 开启自启动前，请先放到**固定目录**（例如 `C:\Tools\kinto-rs\kinto-rs.exe`，避免直接放在 `Downloads`）。
3. 核对 `SHA256SUMS.txt` 校验值：
   ```powershell
   Get-FileHash .\kinto-rs.exe -Algorithm SHA256
   ```
4. 运行 `kinto-rs.exe`，系统托盘将显示原始 Kinto 图标。
   - **便携模式**：在 `kinto-rs.exe` 同级目录放置可写 `config.toml`（配置与 `logs/` 均保存在同目录）。
   - **只读回退**：若目录或 `config.toml` 只读（例如 `C:\Program Files\kinto-rs\`），程序会自动回退到 `%APPDATA%\kinto-rs\` 并记录日志，不会崩溃。
   - **SmartScreen 提示**：未签名的社区二进制首次启动可能触发 SmartScreen。校验 SHA-256 无误后，点击 *更多信息 → 仍要运行*。
   - **管理员窗口与自启动**：通过托盘开启 *开机自启动*（或 `--install-autostart`）会创建 `HighestAvailable` 计划任务。普通权限 CLI 依然可以通过按用户 SID 授权的 Named Pipe DACL 控制正在运行的实例。

---

## Linux 安装说明（x86_64）

### 方式 1 — 便携压缩包 + `install.sh`（Ubuntu、Debian、Fedora、Arch、Mint、openSUSE、Alpine）

```bash
tar -xzf kinto-rs-x86_64-linux.tar.gz
cd kinto-rs
./install.sh
```

`install.sh` 与 `uninstall.sh` 均为严格 POSIX `sh` 脚本（同时支持 systemd 与 Alpine、Void、OpenRC 等非 systemd 发行版，无需 `bash`/`jq`/`python3`）。脚本会检测架构，安装二进制至 `/usr/local/bin/kinto-rs`，部署 `70-kinto-rs.rules`（`/etc/udev/rules.d/`，通过 `TAG+="uaccess"` 提供即时本地会话访问并保留 `GROUP="input"` 回退，同时自动清理旧版 `99-kinto-rs.rules`）、`kinto-rs.conf`（`/etc/modules-load.d/`）、`kinto-rs.service`（`systemd --user`）、桌面快捷方式与 hicolor PNG 图标，加载 `uinput` 模块并通过 `usermod` 或 BusyBox `addgroup` 将当前用户加入 `input` 用户组。在无 `systemd --user` 的系统上会自动部署 `~/.config/autostart/kinto-rs.desktop` 并提示手动后台启动命令。（传入 `--user` 可免 `sudo`/`doas` 安装到 `~/.local/bin`。）

> 在 `systemd-logind` 发行版上，`TAG+="uaccess"` 会立即授权，无需强制注销。在非 systemd 发行版上（或脚本刚将账户加入 `input` 组作为回退时），请**注销并重新登录**（或重启）后再启动。

### 方式 2 — Debian / Ubuntu / Mint / Pop!_OS（`.deb`）

```bash
sudo dpkg -i kinto-rs_*_amd64.deb
sudo usermod -aG input "$USER"   # 随后注销并重新登录
```

### 以普通用户服务启动（切勿以 root 运行）

```bash
systemctl --user enable --now kinto-rs.service
```

### Wayland 说明（GNOME / KDE）

- **X11**：通过纯 Rust `x11rb` 自动检测活动窗口与全屏状态。
- **Wayland（Sway 与 Hyprland）**：通过 `SWAYSOCK` 与 `HYPRLAND_INSTANCE_SIGNATURE` 自动检测活动窗口。
- **Wayland（GNOME / KDE）**：在限制窗口标题查询的合成器上会安全回退为 `GUI` 模式（不崩溃）；全局热键、托盘与 CLI 控制仍可正常使用。

### 卸载

```bash
./uninstall.sh
```

位于 `~/.config/kinto-rs/config.toml` 的用户配置会被保留。

---

## 配置、全局热键与多语言

首次启动会自动生成默认英文（`language = "en"`）的 `config.toml`：

- **Windows 便携模式**：`<exe_dir>\config.toml`（可写时）
- **Windows 默认 / 回退**：`%APPDATA%\kinto-rs\config.toml`
- **Linux 便携模式**：`<bin_dir>/config.toml`（可写时）
- **Linux 默认**：`$XDG_CONFIG_HOME/kinto-rs/config.toml`（或 `~/.config/kinto-rs/config.toml`）

```toml
[general]
language = "en"              # "en" | "vi" | "zh-CN"
profile = "windows"          # "windows" | "apple" | "chromebook"
enabled = true
ignore_external_injected = false
switcher_idle_timeout_ms = 4000
bypass_fullscreen = true
on_remote_session = "keep"   # "keep" | "apple" | "passthrough"
tray_theme = "auto"          # "auto" | "dark" | "light" | "native"（仅 Windows；Linux 静默忽略）

[mouse]
enable_mouse_hook = false    # 默认关闭，零 CPU/线程开销
```

> **Windows 托盘菜单主题（`general.tray_theme`）**：使用 Direct2D 软件绘制弹出菜单（`"auto"` 跟随系统浅色/深色主题、`"dark"`、`"light"` 或 `"native"`），支持高对比度模式并在需要时自动回退到原生 `TrackPopupMenuEx`。在 Linux 上会静默忽略。

### 默认全局热键

| 热键 | 功能 |
| :--- | :--- |
| `Ctrl+Alt+Shift+K` | 启用 / 暂停 `kinto-rs` |
| `Ctrl+Alt+Shift+P` | 循环切换物理键盘布局（`Windows` → `Apple` → `Chromebook`） |
| `Ctrl+Alt+Shift+U` | 紧急释放所有卡住的虚拟修饰键 |

### 热切换语言

随时在 **English**、**Tiếng Việt**、**简体中文** 之间切换：
- 托盘菜单：**语言 (ZH)**（随当前语言显示为 **Language (EN)** / **Ngôn ngữ (VI)**）
- 命令行：`kinto-rs --lang zh-cn`（或 `en`、`vi`）
- 编辑 `config.toml` 中的 `general.language`

---

## 命令行参数 (CLI)

| 参数 | 说明 |
| :--- | :--- |
| *(无参数)* | 后台运行并显示系统托盘图标 |
| `--trace-keys` | 在日志中启用按键诊断跟踪 |
| `--lang <en\|vi\|zh-cn>` | 切换运行中实例语言或临时覆盖 CLI 输出语言 |
| `--check` | 校验内置默认配置与解析出的配置文件路径 |
| `--validate <path>` | 校验指定 TOML 配置文件 |
| `--print-default-config` | 输出内置 `default.toml` 到 stdout（Windows 重定向安全） |
| `--status` | 通过 IPC 查询运行状态 |
| `--pause` / `--resume` / `--toggle` | 通过 IPC 暂停 / 恢复 / 切换 |
| `--reload` | 重新加载 `config.toml` |
| `--unstick` | 释放所有卡住的虚拟修饰键 |
| `--profile <windows\|apple\|chromebook>` | 通过 IPC 切换键盘配置 |
| `--install-autostart` / `--uninstall-autostart` / `--autostart-status` | 管理登录自启动（Task Scheduler / `systemd --user`） |
| `--dump-apps` | 查看应用列表、覆盖规则与当前活动窗口信息 |
| `--version` / `--help` | 打印版本或当前语言帮助 |

---

## 从源码构建

需要 Rust stable（`1.80+`）：

```bash
git clone https://github.com/nguyencongbaongoc/kinto-rs.git
cd kinto-rs

# Windows（.cargo/config.toml 已启用静态 CRT）
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release

# Linux 静态 musl 二进制
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

---

## 实机截图

> 由于当前自动化执行环境不具备可交互桌面窗口，暂未伪造或嵌入 Windows 托盘弹出菜单（`tray-menu-en.png`、`tray-menu-i18n.png`）与终端输出（`cli-windows.png`）截图。欢迎在实机桌面截取真实画面提交至 `docs/screenshots/`。

---

## 致谢与许可证

- 衷心感谢 **Ben Reaves (`rbreaves`)** 及所有 **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)** 贡献者提供的原始理念、快捷键设计与参考配置。
- 本仓库是位于 **[`nguyencongbaongoc/kinto-rs`](https://github.com/nguyencongbaongoc/kinto-rs)** 的独立纯 Rust 重写项目，与上游 Kinto 项目无隶属或背书关系。
- 基于 **GNU General Public License v2.0 (`GPL-2.0-only`)** 开源 — 详见 [`LICENSE`](LICENSE)。
- **图标说明**：应用图标基于 `rbreaves/kinto` 的 GPL-2.0 资源衍生。如原作者希望 `kinto-rs` 更换为独立图标以避免品牌混淆，我们会在收到 [GitHub Issues](https://github.com/nguyencongbaongoc/kinto-rs/issues) 反馈后立即替换。

---

## 支持 / 赞助

如需先了解或支持 **原版 Kinto 项目及其作者**，请访问 **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)**。

以下渠道为完全自愿的赞助，用于支持独立 Rust 重写项目 `kinto-rs` 的持续维护：

<table>
  <tr>
    <td align="center" width="50%">
      <strong>Techcombank（越南 — VietQR / napas 247）</strong><br /><br />
      <img src="docs/assets/donate-techcombank-qr.png" width="200" alt="Techcombank VietQR 二维码" /><br /><br />
      <strong>银行：</strong> Techcombank (Vietnam)<br />
      <strong>户名：</strong> <code>NGUYEN CONG BAO NGOC</code><br />
      <strong>账号：</strong> <code>999332266053</code>（<code>9993 3226 6053</code>）
    </td>
    <td align="center" width="50%">
      <strong>USDT（BNB Smart Chain — BEP20）</strong><br /><br />
      <img src="docs/assets/donate-usdt-bep20-qr.png" width="200" alt="USDT BEP20 二维码" /><br /><br />
      <strong>网络：</strong> BNB Smart Chain (BEP20)<br />
      <strong>最低充值：</strong> <code>0.001 USDT</code><br />
      <strong>地址：</strong><br />
      <code>0x358d1560e9ff0a4ad08ff0d504cf7531442edd9c</code>
    </td>
  </tr>
</table>

> **重要警告**：请**仅**通过 **BNB Smart Chain (BEP20)** 网络转入 USDT。选错网络可能导致资产永久丢失。
