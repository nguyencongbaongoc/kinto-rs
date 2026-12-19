<p align="center">
  <img src="docs/assets/kinto-logo.png" width="96" alt="Logo Kinto gốc" />
</p>

<h1 align="center">kinto-rs</h1>

<p align="center">
  <strong>Trình remap phím tắt kiểu macOS gọn nhẹ, viết bằng Rust thuần cho Windows 10/11 &amp; Linux.</strong>
</p>

<p align="center">
  <a href="README.md">English</a> | <b>Tiếng Việt</b> | <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml"><img src="https://github.com/nguyencongbaongoc/kinto-rs/actions/workflows/release.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/nguyencongbaongoc/kinto-rs/releases/latest"><img src="https://img.shields.io/github/v/release/nguyencongbaongoc/kinto-rs" alt="Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--2.0-blue.svg" alt="License: GPL-2.0" /></a>
  <img src="https://img.shields.io/badge/platforms-Windows%2010%2F11%20x64%20%7C%20Linux%20x86__64-informational" alt="Platforms" />
</p>

---

## Giới thiệu

`kinto-rs` là bản viết lại độc lập bằng Rust do cộng đồng xây dựng, lấy cảm hứng từ [`rbreaves/kinto`](https://github.com/rbreaves/kinto). Đây không phải bản phát hành chính thức và không trực thuộc hay được bảo chứng bởi dự án Kinto gốc.

Công cụ mang trải nghiệm phím tắt macOS (`Cmd+C/V/X/Z/A/T/W/Q/Tab`, di chuyển theo từ/dòng, phím Emacs, Finder mods, editor/browser/terminal) lên **Windows 10/11 x64** và **Linux x86_64** mà không cần cài runtime lập trình hay thư viện phụ thuộc thừa.

- **Windows**: Chỉ 1 file `.exe` duy nhất (~1.02 MB, static CRT `+crt-static`, baseline x86-64 — không báo thiếu `VCRUNTIME140.dll`, không cần Python, AutoHotkey hay Strawberry Perl).
- **Linux**: Engine `evdev`/`uinput` thuần Rust, nhận diện cửa sổ X11 (`x11rb`) + Sway/Hyprland IPC (fallback an toàn trên GNOME/KDE Wayland), IPC qua Unix Domain Socket, hot-reload `inotify` và tray StatusNotifierItem (`ksni`) tự động fallback headless.
- **Đa ngôn ngữ**: Mặc định **English (`en`)**, đổi nóng sang **Tiếng Việt (`vi`)** và **简体中文 (`zh-CN`)** ngay từ menu Tray, CLI (`--lang`) hoặc `config.toml`.
- **An toàn bộ gõ & layout quốc tế**: Phím chữ thuần pass-through giữ nguyên `scanCode`/flags gốc (tương thích UniKey, EVKey, Windows Telex, IBus-Bamboo, Fcitx5); có AltGr guard chống kẹt phím trên layout châu Âu.

> Bảng đối chiếu đầy đủ với upstream: [`docs/kinto-audit.md`](docs/kinto-audit.md) | Checklist kiểm thử thủ công: [`docs/manual-qa.md`](docs/manual-qa.md)

---

## So sánh Kinto gốc vs `kinto-rs`

| Tiêu chí | `rbreaves/kinto` gốc | `kinto-rs` |
| :--- | :--- | :--- |
| Phụ thuộc runtime | AutoHotkey + Strawberry Perl + Chocolatey (Windows) / Python + xkeysnail (Linux) | **Không** — 1 binary Rust duy nhất |
| Dung lượng bản Windows | Nhiều script + runtime | **~1.02 MB** `.exe` static CRT |
| Cấu hình | Regex tự sửa `.ahk`/`.vbs` hoặc Python | `config.toml` có kiểm tra lỗi + hot-reload ~200 ms (`ArcSwap`) |
| Sửa nhanh từ Tray | Dùng Perl ghi đè script | `toml_edit` giữ nguyên toàn bộ comment & định dạng |
| Ngôn ngữ giao diện | Chỉ tiếng Anh | **English**, **Tiếng Việt**, **简体中文** |
| An toàn quyền ghi portable | Không có | Tự fallback sang `%APPDATA%\kinto-rs\` / `$XDG_CONFIG_HOME/kinto-rs/` nếu thư mục chỉ đọc |
| Phục hồi kẹt `Cmd+Tab` | Cơ bản | Quản lý trạng thái tường minh + `switcher_idle_timeout_ms` + panic hook nhả phím |
| Autostart Elevated (Windows) | Startup VBScript | Task Scheduler `HighestAvailable` (escape XML, hỗ trợ Unicode/khoảng trắng) + DACL Named Pipe theo SID |
| Display server Linux | X11 (xkeysnail) | X11 (`x11rb`) + Sway/Hyprland IPC + fallback Wayland an toàn |
| Hook chuột tùy chọn | Công cụ riêng | Mặc định tắt (`enable_mouse_hook = false`, 0 tốn CPU/thread) |

---

## Tương thích Remote Desktop (Trung thực)

| Kịch bản / Client | Hỗ trợ? | Ghi chú |
| :--- | :--- | :--- |
| **Parsec** (Mac → Windows) | Có | Giữ `ignore_external_injected = false`. Khi dùng `profile = "apple"`, hãy **TẮT** *"Map Command to Ctrl"* ở Parsec để tránh remap 2 lớp. |
| **Moonlight** (Mac → Windows) | Có | Giữ `ignore_external_injected = false`. Tắt mapping Command→Ctrl ở client khi dùng `profile = "apple"`. |
| **Jump Desktop** (Mac → Windows RDP) | Có | Đặt `on_remote_session = "apple"`, bật *"Send macOS Shortcuts"* và **TẮT** *"Key Conversions"*. |
| **Official MS RDP / Windows App** (macOS / iOS → Windows) | Hạn chế từ client | Client chính chủ **không gửi** phím `Command` đơn lẻ qua RDP; app phía Windows không thể tự sửa phím chưa từng tới máy. |
| **Deskflow / Barrier / Synergy** | Có | Giữ `ignore_external_injected = false` và tránh remap trùng ở máy gửi. |
| **Client điều khiển từ xa** (`mstsc.exe`, `msrdc.exe`, `anydesk.exe`, `vncviewer.exe`, `remmina`, ...) | Tự động Bypass | Nằm sẵn trong `[apps].remote_bypass`. |

---

## Cài đặt trên Windows (10 1809+ / 11 x64)

1. Tải **`kinto-rs-x86_64-pc-windows-msvc.exe`** từ trang [Releases](https://github.com/nguyencongbaongoc/kinto-rs/releases/latest) (có thể đổi tên thành `kinto-rs.exe`).
2. **Đặt file ở thư mục cố định** trước khi bật Autostart (ví dụ `C:\Tools\kinto-rs\kinto-rs.exe`, tránh để trong `Downloads`).
3. Xác minh mã băm với `SHA256SUMS.txt`:
   ```powershell
   Get-FileHash .\kinto-rs.exe -Algorithm SHA256
   ```
4. Mở `kinto-rs.exe`. Logo Kinto gốc sẽ xuất hiện trên System Tray.
   - **Chế độ Portable**: Đặt `config.toml` có quyền ghi cạnh `kinto-rs.exe` (lưu config + `logs/` tại chỗ).
   - **Tự fallback khi chỉ đọc**: Nếu đặt trong thư mục chỉ đọc (như `C:\Program Files\kinto-rs\`), app tự chuyển sang lưu tại `%APPDATA%\kinto-rs\` và ghi log rõ ràng, không crash.
   - **Lưu ý SmartScreen**: Binary cộng đồng chưa ký số có thể hiện cảnh báo SmartScreen lần đầu. Hãy kiểm tra SHA-256 trước, rồi chọn *More info → Run anyway*.
   - **Cửa sổ Admin & Autostart**: Bật *Khởi động cùng hệ thống* từ menu Tray (hoặc `--install-autostart`) để tạo task `HighestAvailable` trong Task Scheduler. CLI quyền thường vẫn gửi lệnh IPC được nhờ DACL tường minh theo user SID.

---

## Cài đặt trên Linux (x86_64)

### Cách 1 — Gói portable `.tar.gz` + `install.sh` (Ubuntu, Debian, Fedora, Arch, Mint, openSUSE, Alpine)

```bash
tar -xzf kinto-rs-x86_64-linux.tar.gz
cd kinto-rs
./install.sh
```

`install.sh` và `uninstall.sh` được viết theo chuẩn POSIX `sh` thuần (hỗ trợ cả distro dùng systemd lẫn non-systemd như Alpine, Void, OpenRC; không cần `bash`/`jq`/`python3`). Script kiểm tra `uname -m`, cài binary vào `/usr/local/bin/kinto-rs`, cài rule `70-kinto-rs.rules` (`/etc/udev/rules.d/`, dùng `TAG+="uaccess"` cấp quyền ngay trên phiên local kèm fallback `GROUP="input"`, đồng thời tự dọn rule cũ `99-kinto-rs.rules` nếu còn), `kinto-rs.conf` (`/etc/modules-load.d/`), `kinto-rs.service` (`systemd --user`), file `.desktop` và icon hicolor PNG, nạp module `uinput`, và thêm user vào nhóm `input` (qua `usermod` hoặc `addgroup` của BusyBox). Trên hệ thống không có `systemd --user`, script cài file XDG autostart tại `~/.config/autostart/kinto-rs.desktop` và hướng dẫn chạy nền thủ công. (Thêm `--user` để cài vào `~/.local/bin` không cần `sudo`/`doas`.)

> Trên distro dùng `systemd-logind`, `TAG+="uaccess"` cấp quyền ngay mà không bắt buộc đăng xuất. Trên hệ thống non-systemd (hoặc nếu script vừa thêm bạn vào nhóm `input` làm fallback), hãy **đăng xuất rồi đăng nhập lại** (hoặc khởi động lại máy) trước khi chạy.

### Cách 2 — Gói `.deb` (Ubuntu / Debian / Mint / Pop!_OS)

```bash
sudo dpkg -i kinto-rs_*_amd64.deb
sudo usermod -aG input "$USER"   # sau đó logout / login lại
```

### Kích hoạt dịch vụ user (không chạy bằng root)

```bash
systemctl --user enable --now kinto-rs.service
```

### Ghi chú Wayland (GNOME / KDE)

- **X11**: Tự nhận diện cửa sổ active & fullscreen qua `x11rb` thuần Rust.
- **Wayland (Sway & Hyprland)**: Tự nhận diện qua `SWAYSOCK` và `HYPRLAND_INSTANCE_SIGNATURE`.
- **Wayland (GNOME / KDE)**: Khi compositor khóa quyền đọc cửa sổ active, `kinto-rs` fallback an toàn về chế độ `GUI` (không crash); phím tắt điều khiển, menu Tray và CLI vẫn hoạt động bình thường.

### Gỡ cài đặt

```bash
./uninstall.sh
```

File cấu hình cá nhân tại `~/.config/kinto-rs/config.toml` được giữ nguyên.

---

## Cấu hình, Phím tắt & Đa ngôn ngữ

Lần chạy đầu tiên sẽ tự tạo `config.toml` (mặc định tiếng Anh `language = "en"`):

- **Windows portable**: `<exe_dir>\config.toml` (nếu ghi được)
- **Windows chuẩn / fallback**: `%APPDATA%\kinto-rs\config.toml`
- **Linux portable**: `<bin_dir>/config.toml` (nếu ghi được)
- **Linux chuẩn**: `$XDG_CONFIG_HOME/kinto-rs/config.toml` (hoặc `~/.config/kinto-rs/config.toml`)

```toml
[general]
language = "en"              # "en" | "vi" | "zh-CN"
profile = "windows"          # "windows" | "apple" | "chromebook"
enabled = true
ignore_external_injected = false
switcher_idle_timeout_ms = 4000
bypass_fullscreen = true
on_remote_session = "keep"   # "keep" | "apple" | "passthrough"
tray_theme = "auto"          # "auto" | "dark" | "light" | "native" (chỉ Windows; bỏ qua trên Linux)

[mouse]
enable_mouse_hook = false    # Mặc định tắt để không tốn CPU/thread
```

> **Giao diện menu khay hệ thống Windows (`general.tray_theme`)**: Vẽ popup bằng Direct2D software theo theme (`"auto"` theo chế độ sáng/tối Windows, `"dark"`, `"light"`, hoặc `"native"`). Tôn trọng chế độ High Contrast của Windows và tự động fallback về `TrackPopupMenuEx` gốc nếu cần. Tùy chọn này được bỏ qua lặng lẽ trên Linux.

### Phím tắt điều khiển mặc định

| Phím tắt | Chức năng |
| :--- | :--- |
| `Ctrl+Alt+Shift+K` | Bật / Tạm dừng `kinto-rs` |
| `Ctrl+Alt+Shift+P` | Chuyển profile bàn phím (`Windows` → `Apple` → `Chromebook`) |
| `Ctrl+Alt+Shift+U` | Nhả khẩn cấp toàn bộ phím modifier ảo bị kẹt |

### Đổi ngôn ngữ nóng

Chuyển nhanh giữa **English**, **Tiếng Việt**, **简体中文** qua:
- Menu Tray: **Ngôn ngữ (VI)** (**Language (EN)** / **语言 (ZH)** tùy ngôn ngữ đang chọn)
- CLI: `kinto-rs --lang vi` (hoặc `en`, `zh-cn`)
- Sửa `general.language` trong `config.toml`

---

## Bảng cờ dòng lệnh (CLI)

| Cờ | Mô tả |
| :--- | :--- |
| *(không tham số)* | Chạy nền với biểu tượng khay hệ thống |
| `--trace-keys` | Ghi log chẩn đoán phím |
| `--lang <en\|vi\|zh-cn>` | Đổi ngôn ngữ tiến trình đang chạy hoặc ghi đè tạm khi dùng CLI |
| `--check` | Kiểm tra cấu hình mặc định & đường dẫn cấu hình đang dùng |
| `--validate <path>` | Kiểm tra tệp cấu hình TOML bất kỳ |
| `--print-default-config` | In `default.toml` ra stdout (an toàn redirect trên Windows) |
| `--status` | Xem trạng thái tiến trình đang chạy qua IPC |
| `--pause` / `--resume` / `--toggle` | Tạm dừng / tiếp tục / đảo trạng thái qua IPC |
| `--reload` | Tải lại `config.toml` nóng |
| `--unstick` | Nhả toàn bộ phím modifier bị kẹt |
| `--profile <windows\|apple\|chromebook>` | Chuyển profile bàn phím qua IPC |
| `--install-autostart` / `--uninstall-autostart` / `--autostart-status` | Quản lý tự khởi động (Task Scheduler / `systemd --user`) |
| `--dump-apps` | Hiện danh sách app, override và cửa sổ hiện tại |
| `--version` / `--help` | In phiên bản hoặc hướng dẫn sử dụng |

---

## Tự biên dịch từ mã nguồn

Yêu cầu Rust stable (`1.80+`):

```bash
git clone https://github.com/nguyencongbaongoc/kinto-rs.git
cd kinto-rs

# Windows (đã bật static CRT trong .cargo/config.toml)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release

# Linux static musl binary
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

---

## Ảnh chụp màn hình

> Ảnh chụp thật của popup menu System Tray Windows (`tray-menu-en.png`, `tray-menu-i18n.png`) và output CLI (`cli-windows.png`) tạm chưa được nhúng vì phiên tự động hóa hiện tại không giữ được desktop tương tác (tuyệt đối không dựng ảnh giả thay thế). Bạn có thể mở app/menu thật để chụp và thêm vào `docs/screenshots/`.

---

## Ghi công & Giấy phép

- Trân trọng cảm ơn **Ben Reaves (`rbreaves`)** và toàn bộ cộng đồng đóng góp cho **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)** vì ý tưởng gốc, thiết kế phím tắt và cấu hình tham chiếu.
- Đây là bản viết lại độc lập bằng Rust thuần tại **[`nguyencongbaongoc/kinto-rs`](https://github.com/nguyencongbaongoc/kinto-rs)**, không trực thuộc hay được bảo chứng bởi dự án Kinto gốc.
- Phát hành theo đúng giấy phép **GNU General Public License v2.0 (`GPL-2.0-only`)** — xem [`LICENSE`](LICENSE).
- **Ghi chú về logo**: Icon ứng dụng được kế thừa từ tài nguyên GPL-2.0 của `rbreaves/kinto`. Nếu tác giả gốc muốn `kinto-rs` chuyển sang bộ icon riêng để tránh nhầm lẫn thương hiệu, dự án sẵn sàng thay thế ngay khi được yêu cầu qua [GitHub Issues](https://github.com/nguyencongbaongoc/kinto-rs/issues).

---

## Ủng hộ / Donate

Để tìm hiểu hoặc ủng hộ **dự án Kinto gốc và tác giả gốc** trước/song song, vui lòng truy cập **[`rbreaves/kinto`](https://github.com/rbreaves/kinto)**.

Thông tin bên dưới là khoản ủng hộ hoàn toàn tự nguyện nhằm duy trì bản viết lại Rust độc lập `kinto-rs`:

<table>
  <tr>
    <td align="center" width="50%">
      <strong>Techcombank (Việt Nam — VietQR / napas 247)</strong><br /><br />
      <img src="docs/assets/donate-techcombank-qr.png" width="200" alt="Mã QR Techcombank VietQR" /><br /><br />
      <strong>Ngân hàng:</strong> Techcombank (Việt Nam)<br />
      <strong>Chủ tài khoản:</strong> <code>NGUYEN CONG BAO NGOC</code><br />
      <strong>Số tài khoản:</strong> <code>999332266053</code> (<code>9993 3226 6053</code>)
    </td>
    <td align="center" width="50%">
      <strong>USDT (BNB Smart Chain — BEP20)</strong><br /><br />
      <img src="docs/assets/donate-usdt-bep20-qr.png" width="200" alt="Mã QR USDT BEP20" /><br /><br />
      <strong>Mạng lưới:</strong> BNB Smart Chain (BEP20)<br />
      <strong>Nạp tối thiểu:</strong> <code>0.001 USDT</code><br />
      <strong>Địa chỉ ví:</strong><br />
      <code>0x358d1560e9ff0a4ad08ff0d504cf7531442edd9c</code>
    </td>
  </tr>
</table>

> **Cảnh báo quan trọng**: Chỉ gửi USDT qua đúng mạng **BNB Smart Chain (BEP20)**. Gửi sai mạng lưới có thể dẫn đến mất tài sản vĩnh viễn.
