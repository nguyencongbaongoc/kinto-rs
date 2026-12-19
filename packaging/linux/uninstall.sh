#!/bin/sh
set -eu

CONFIG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}"
SHARE_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user disable --now kinto-rs.service >/dev/null 2>&1 || true
fi

# Remove user-level install files if present
rm -f "${HOME}/.local/bin/kinto-rs"
rm -f "${CONFIG_DIR}/systemd/user/kinto-rs.service"
rm -f "${CONFIG_DIR}/autostart/kinto-rs.desktop"
rm -f "${SHARE_DIR}/applications/kinto-rs.desktop"
for sz in 16 24 32 48 128 256; do
  rm -f "${SHARE_DIR}/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
done
for variant in gui terminal paused; do
  rm -f "${SHARE_DIR}/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
done

SUDO=""
as_root() {
  if [ -n "$SUDO" ]; then
    "$SUDO" "$@"
  else
    "$@"
  fi
}

# Remove system-level install files if present
if [ -f /usr/local/bin/kinto-rs ] \
  || [ -f /etc/udev/rules.d/70-kinto-rs.rules ] \
  || [ -f /etc/udev/rules.d/99-kinto-rs.rules ] \
  || [ -f /etc/modules-load.d/kinto-rs.conf ] \
  || [ -f /usr/lib/systemd/user/kinto-rs.service ] \
  || [ -f /usr/share/applications/kinto-rs.desktop ]; then
  if [ "$(id -u)" -ne 0 ]; then
    if command -v sudo >/dev/null 2>&1; then
      SUDO="sudo"
    elif command -v doas >/dev/null 2>&1; then
      SUDO="doas"
    else
      echo "Error: root, sudo, or doas is required to remove system-level kinto-rs files." >&2
      exit 1
    fi
  fi

  as_root rm -f /usr/local/bin/kinto-rs
  as_root rm -f /etc/udev/rules.d/70-kinto-rs.rules
  as_root rm -f /etc/udev/rules.d/99-kinto-rs.rules
  as_root rm -f /etc/modules-load.d/kinto-rs.conf
  as_root rm -f /usr/lib/systemd/user/kinto-rs.service
  as_root rm -f /usr/share/applications/kinto-rs.desktop
  for sz in 16 24 32 48 128 256; do
    as_root rm -f "/usr/share/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
  done
  for variant in gui terminal paused; do
    as_root rm -f "/usr/share/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
  done
  if command -v udevadm >/dev/null 2>&1; then
    as_root udevadm control --reload-rules || true
  fi
fi

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload >/dev/null 2>&1 || true
fi

echo "kinto-rs uninstalled. Your config at ${CONFIG_DIR}/kinto-rs/config.toml was kept intact."
