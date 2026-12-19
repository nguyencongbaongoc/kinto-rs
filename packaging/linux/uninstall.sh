#!/usr/bin/env bash
set -euo pipefail

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user disable --now kinto-rs.service >/dev/null 2>&1 || true
fi

# Remove user-level install files if present
rm -f "${HOME}/.local/bin/kinto-rs"
rm -f "${HOME}/.config/systemd/user/kinto-rs.service"
rm -f "${XDG_DATA_HOME:-${HOME}/.local/share}/applications/kinto-rs.desktop"
for sz in 16 24 32 48 128 256; do
  rm -f "${XDG_DATA_HOME:-${HOME}/.local/share}/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
done

# Remove system-level install files if present
if [[ -f /usr/local/bin/kinto-rs || -f /etc/udev/rules.d/99-kinto-rs.rules || -f /usr/lib/systemd/user/kinto-rs.service ]]; then
  SUDO=""
  if [[ "${EUID:-$(id -u)}" -ne 0 ]] && command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
  fi
  $SUDO rm -f /usr/local/bin/kinto-rs
  $SUDO rm -f /etc/udev/rules.d/99-kinto-rs.rules
  $SUDO rm -f /etc/modules-load.d/kinto-rs.conf
  $SUDO rm -f /usr/lib/systemd/user/kinto-rs.service
  $SUDO rm -f /usr/share/applications/kinto-rs.desktop
  for sz in 16 24 32 48 128 256; do
    $SUDO rm -f "/usr/share/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
  done
  for variant in gui terminal paused; do
    $SUDO rm -f "/usr/share/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
  done
  if command -v udevadm >/dev/null 2>&1; then
    $SUDO udevadm control --reload-rules || true
  fi
fi

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload >/dev/null 2>&1 || true
fi

echo "kinto-rs uninstalled. Your config at ~/.config/kinto-rs/config.toml was kept intact."
