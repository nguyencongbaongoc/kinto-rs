#!/usr/bin/env bash
set -euo pipefail

# kinto-rs multi-distro Linux installer (Debian/Ubuntu/Mint/Pop!_OS, Fedora, Arch, openSUSE, Alpine)
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE="system"
if [[ "${1:-}" == "--user" ]]; then
  MODE="user"
fi

ARCH="$(uname -m)"
if [[ "$ARCH" != "x86_64" && "$ARCH" != "aarch64" ]]; then
  echo "Warning: detected architecture '$ARCH'. Proceeding with provided binary."
fi

BIN_SRC=""
for candidate in "$SCRIPT_DIR/kinto-rs" "$SCRIPT_DIR/../../target/release/kinto-rs" "$SCRIPT_DIR/../../target/x86_64-unknown-linux-musl/release/kinto-rs"; do
  if [[ -f "$candidate" ]]; then
    BIN_SRC="$candidate"
    break
  fi
done
if [[ -z "$BIN_SRC" ]]; then
  echo "Error: kinto-rs binary not found next to install.sh." >&2
  exit 1
fi

if [[ "$MODE" == "user" ]]; then
  BIN_DIR="${HOME}/.local/bin"
  SHARE_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"
  mkdir -p "$BIN_DIR" "$SHARE_DIR/applications" "$HOME/.config/systemd/user" "$HOME/.config/kinto-rs"
  install -m 0755 "$BIN_SRC" "$BIN_DIR/kinto-rs"
  if [[ -f "$SCRIPT_DIR/default.toml" && ! -f "$HOME/.config/kinto-rs/config.toml" ]]; then
    install -m 0644 "$SCRIPT_DIR/default.toml" "$HOME/.config/kinto-rs/config.toml"
  fi
  for sz in 16 24 32 48 128 256; do
    if [[ -f "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" ]]; then
      mkdir -p "$SHARE_DIR/icons/hicolor/${sz}x${sz}/apps"
      install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" "$SHARE_DIR/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
    fi
  done
  sed "s|^ExecStart=.*|ExecStart=${BIN_DIR}/kinto-rs|" "$SCRIPT_DIR/kinto-rs.service" > "$HOME/.config/systemd/user/kinto-rs.service"
  sed "s|^Exec=.*|Exec=${BIN_DIR}/kinto-rs|" "$SCRIPT_DIR/kinto-rs.desktop" > "$SHARE_DIR/applications/kinto-rs.desktop"
  echo "Installed kinto-rs for current user at $BIN_DIR/kinto-rs"
else
  SUDO=""
  if [[ "${EUID:-$(id -u)}" -ne 0 ]]; then
    if command -v sudo >/dev/null 2>&1; then
      SUDO="sudo"
    else
      echo "Error: root or sudo is required for system install (or pass --user)." >&2
      exit 1
    fi
  fi

  $SUDO install -Dm 0755 "$BIN_SRC" /usr/local/bin/kinto-rs
  $SUDO install -Dm 0644 "$SCRIPT_DIR/99-kinto-rs.rules" /etc/udev/rules.d/99-kinto-rs.rules
  $SUDO install -Dm 0644 "$SCRIPT_DIR/kinto-rs.conf" /etc/modules-load.d/kinto-rs.conf
  $SUDO install -Dm 0644 "$SCRIPT_DIR/kinto-rs.service" /usr/lib/systemd/user/kinto-rs.service
  $SUDO install -Dm 0644 "$SCRIPT_DIR/kinto-rs.desktop" /usr/share/applications/kinto-rs.desktop

  for sz in 16 24 32 48 128 256; do
    if [[ -f "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" ]]; then
      $SUDO install -Dm 0644 "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" "/usr/share/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
    fi
  done
  for variant in gui terminal paused; do
    if [[ -f "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" ]]; then
      $SUDO install -Dm 0644 "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" "/usr/share/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
    fi
  done

  if command -v modprobe >/dev/null 2>&1; then
    $SUDO modprobe uinput || true
  fi
  if command -v udevadm >/dev/null 2>&1; then
    $SUDO udevadm control --reload-rules || true
    $SUDO udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    $SUDO gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
  fi

  TARGET_USER="${SUDO_USER:-$USER}"
  ADDED_GROUP=0
  if [[ "$TARGET_USER" != "root" ]] && command -v usermod >/dev/null 2>&1; then
    if ! id -nG "$TARGET_USER" | tr ' ' '\n' | grep -qx "input"; then
      $SUDO usermod -aG input "$TARGET_USER"
      ADDED_GROUP=1
      echo "Added user '$TARGET_USER' to the 'input' group."
    fi
  fi

  mkdir -p "$HOME/.config/kinto-rs"
  if [[ -f "$SCRIPT_DIR/default.toml" && ! -f "$HOME/.config/kinto-rs/config.toml" ]]; then
    install -m 0644 "$SCRIPT_DIR/default.toml" "$HOME/.config/kinto-rs/config.toml"
  fi

  if [[ "$ADDED_GROUP" -eq 1 ]]; then
    echo "IMPORTANT: Log out and log back in (or reboot) for 'input' group permissions to take effect!"
  fi
fi

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload >/dev/null 2>&1 || true
  echo "To enable at login (runs as your user, never root):"
  echo "  systemctl --user enable --now kinto-rs.service"
fi

echo "Done! Note: On GNOME/KDE Wayland, active-window detection falls back safely to GUI mode; use hotkeys/CLI/tray to switch modes manually."
