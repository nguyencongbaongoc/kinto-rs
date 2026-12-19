#!/bin/sh
set -eu

# kinto-rs multi-distro POSIX sh installer
# Supports systemd and non-systemd distros (Debian/Ubuntu/Mint/Pop!_OS, Fedora, Arch, openSUSE, Alpine, Void, Devuan).
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
MODE="system"
if [ "${1:-}" = "--user" ]; then
  MODE="user"
fi

ARCH="$(uname -m)"
if [ "$ARCH" != "x86_64" ] && [ "$ARCH" != "aarch64" ]; then
  echo "Warning: detected architecture '$ARCH'. Proceeding with provided binary." >&2
fi

BIN_SRC=""
for candidate in \
  "$SCRIPT_DIR/kinto-rs" \
  "$SCRIPT_DIR/../../target/release/kinto-rs" \
  "$SCRIPT_DIR/../../target/x86_64-unknown-linux-musl/release/kinto-rs" \
  "$SCRIPT_DIR/../../target/aarch64-unknown-linux-musl/release/kinto-rs" \
  "$SCRIPT_DIR/../../target/aarch64-unknown-linux-gnu/release/kinto-rs"
do
  if [ -f "$candidate" ]; then
    BIN_SRC="$candidate"
    break
  fi
done
if [ -z "$BIN_SRC" ]; then
  echo "Error: kinto-rs binary not found next to install.sh." >&2
  exit 1
fi

SUDO=""
as_root() {
  if [ -n "$SUDO" ]; then
    "$SUDO" "$@"
  else
    "$@"
  fi
}

CONFIG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}"
SHARE_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"

has_systemd_user() {
  command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1
}

if [ "$MODE" = "user" ]; then
  BIN_DIR="${HOME}/.local/bin"
  INSTALLED_BIN="${BIN_DIR}/kinto-rs"
  mkdir -p "$BIN_DIR" "$SHARE_DIR/applications" "$CONFIG_DIR/kinto-rs"
  install -m 0755 "$BIN_SRC" "$INSTALLED_BIN"

  if [ -f "$SCRIPT_DIR/default.toml" ] && [ ! -f "$CONFIG_DIR/kinto-rs/config.toml" ]; then
    install -m 0644 "$SCRIPT_DIR/default.toml" "$CONFIG_DIR/kinto-rs/config.toml"
  fi

  for sz in 16 24 32 48 128 256; do
    if [ -f "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" ]; then
      mkdir -p "$SHARE_DIR/icons/hicolor/${sz}x${sz}/apps"
      install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" "$SHARE_DIR/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
    fi
  done
  for variant in gui terminal paused; do
    if [ -f "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" ]; then
      mkdir -p "$SHARE_DIR/icons/hicolor/48x48/apps"
      install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" "$SHARE_DIR/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
    fi
  done

  if command -v systemctl >/dev/null 2>&1; then
    mkdir -p "$CONFIG_DIR/systemd/user"
    sed "s|^ExecStart=.*|ExecStart=${INSTALLED_BIN}|" "$SCRIPT_DIR/kinto-rs.service" > "$CONFIG_DIR/systemd/user/kinto-rs.service"
    chmod 0644 "$CONFIG_DIR/systemd/user/kinto-rs.service"
  fi

  sed "s|^Exec=.*|Exec=${INSTALLED_BIN}|" "$SCRIPT_DIR/kinto-rs.desktop" > "$SHARE_DIR/applications/kinto-rs.desktop"
  chmod 0644 "$SHARE_DIR/applications/kinto-rs.desktop"
  echo "Installed kinto-rs for current user at $INSTALLED_BIN"
else
  INSTALLED_BIN="/usr/local/bin/kinto-rs"
  if [ "$(id -u)" -ne 0 ]; then
    if command -v sudo >/dev/null 2>&1; then
      SUDO="sudo"
    elif command -v doas >/dev/null 2>&1; then
      SUDO="doas"
    else
      echo "Error: root, sudo, or doas is required for system install (or pass --user)." >&2
      exit 1
    fi
  fi

  as_root mkdir -p \
    /usr/local/bin \
    /etc/udev/rules.d \
    /etc/modules-load.d \
    /usr/lib/systemd/user \
    /usr/share/applications

  as_root install -m 0755 "$BIN_SRC" "$INSTALLED_BIN"
  as_root install -m 0644 "$SCRIPT_DIR/70-kinto-rs.rules" /etc/udev/rules.d/70-kinto-rs.rules
  if [ -f /etc/udev/rules.d/99-kinto-rs.rules ]; then
    as_root rm -f /etc/udev/rules.d/99-kinto-rs.rules
    echo "Removed legacy /etc/udev/rules.d/99-kinto-rs.rules."
  fi
  as_root install -m 0644 "$SCRIPT_DIR/kinto-rs.conf" /etc/modules-load.d/kinto-rs.conf
  as_root install -m 0644 "$SCRIPT_DIR/kinto-rs.service" /usr/lib/systemd/user/kinto-rs.service
  as_root install -m 0644 "$SCRIPT_DIR/kinto-rs.desktop" /usr/share/applications/kinto-rs.desktop

  for sz in 16 24 32 48 128 256; do
    if [ -f "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" ]; then
      as_root mkdir -p "/usr/share/icons/hicolor/${sz}x${sz}/apps"
      as_root install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" "/usr/share/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
    fi
  done
  for variant in gui terminal paused; do
    if [ -f "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" ]; then
      as_root mkdir -p /usr/share/icons/hicolor/48x48/apps
      as_root install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" "/usr/share/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
    fi
  done

  if command -v modprobe >/dev/null 2>&1; then
    as_root modprobe uinput || true
  fi
  if command -v udevadm >/dev/null 2>&1; then
    as_root udevadm control --reload-rules || true
    as_root udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
    as_root udevadm trigger --subsystem-match=input || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    as_root gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
  fi

  TARGET_USER="${SUDO_USER:-${DOAS_USER:-${USER:-}}}"
  ADDED_GROUP=0
  if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != "root" ]; then
    if ! id -nG "$TARGET_USER" 2>/dev/null | tr ' ' '\n' | grep -qx "input"; then
      if command -v usermod >/dev/null 2>&1; then
        as_root usermod -aG input "$TARGET_USER"
        ADDED_GROUP=1
        echo "Added user '$TARGET_USER' to the 'input' group."
      elif command -v addgroup >/dev/null 2>&1; then
        as_root addgroup "$TARGET_USER" input
        ADDED_GROUP=1
        echo "Added user '$TARGET_USER' to the 'input' group."
      fi
    fi
  fi

  mkdir -p "$CONFIG_DIR/kinto-rs"
  if [ -f "$SCRIPT_DIR/default.toml" ] && [ ! -f "$CONFIG_DIR/kinto-rs/config.toml" ]; then
    install -m 0644 "$SCRIPT_DIR/default.toml" "$CONFIG_DIR/kinto-rs/config.toml"
  fi

  if [ "$ADDED_GROUP" -eq 1 ]; then
    echo "NOTE: Log out and log back in (or reboot) for 'input' group membership to take effect (on systemd-logind distros, uaccess already grants immediate local access)."
  fi
fi

if has_systemd_user; then
  systemctl --user daemon-reload >/dev/null 2>&1 || true
  echo "To enable at login (runs as your user, never root):"
  echo "  systemctl --user enable --now kinto-rs.service"
else
  mkdir -p "$CONFIG_DIR/autostart"
  sed "s|^Exec=.*|Exec=${INSTALLED_BIN}|" "$SCRIPT_DIR/kinto-rs.desktop" > "$CONFIG_DIR/autostart/kinto-rs.desktop"
  chmod 0644 "$CONFIG_DIR/autostart/kinto-rs.desktop"
  echo "No active systemd --user session detected (e.g. OpenRC, runit, s6, Alpine, Void, Devuan, or WSL)."
  echo "Installed XDG autostart entry: $CONFIG_DIR/autostart/kinto-rs.desktop"
  echo "To launch manually in the background:"
  echo "  nohup ${INSTALLED_BIN} >/dev/null 2>&1 &"
fi

echo "Done! Note: On GNOME/KDE Wayland, active-window detection falls back safely to GUI mode; use hotkeys/CLI/tray to switch modes manually."
