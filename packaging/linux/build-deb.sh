#!/bin/sh
set -eu

# Build a Debian/Ubuntu/Mint/Pop!_OS .deb package for kinto-rs.
# Usage: ./packaging/linux/build-deb.sh <path-to-binary> <version> [arch] [out-dir]
BIN_PATH="${1:?missing path to kinto-rs binary}"
VERSION="${2:?missing version}"
ARCH="${3:-amd64}"
OUT_DIR="${4:-.}"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"
PKG_NAME="kinto-rs_${VERSION}_${ARCH}"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir -p \
  "$STAGE/DEBIAN" \
  "$STAGE/usr/local/bin" \
  "$STAGE/etc/udev/rules.d" \
  "$STAGE/etc/modules-load.d" \
  "$STAGE/usr/lib/systemd/user" \
  "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/doc/kinto-rs"

install -m 0755 "$BIN_PATH" "$STAGE/usr/local/bin/kinto-rs"
install -m 0644 "$SCRIPT_DIR/70-kinto-rs.rules" "$STAGE/etc/udev/rules.d/70-kinto-rs.rules"
install -m 0644 "$SCRIPT_DIR/kinto-rs.conf" "$STAGE/etc/modules-load.d/kinto-rs.conf"
install -m 0644 "$SCRIPT_DIR/kinto-rs.service" "$STAGE/usr/lib/systemd/user/kinto-rs.service"
install -m 0644 "$SCRIPT_DIR/kinto-rs.desktop" "$STAGE/usr/share/applications/kinto-rs.desktop"
install -m 0644 "$ROOT_DIR/config/default.toml" "$STAGE/usr/share/doc/kinto-rs/default.toml"
install -m 0644 "$ROOT_DIR/LICENSE" "$STAGE/usr/share/doc/kinto-rs/LICENSE"

for sz in 16 24 32 48 128 256; do
  mkdir -p "$STAGE/usr/share/icons/hicolor/${sz}x${sz}/apps"
  install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${sz}.png" "$STAGE/usr/share/icons/hicolor/${sz}x${sz}/apps/kinto-rs.png"
done
for variant in gui terminal paused; do
  mkdir -p "$STAGE/usr/share/icons/hicolor/48x48/apps"
  install -m 0644 "$SCRIPT_DIR/icons/kinto-rs-${variant}.png" "$STAGE/usr/share/icons/hicolor/48x48/apps/kinto-rs-${variant}.png"
done

cat > "$STAGE/DEBIAN/control" <<EOF
Package: kinto-rs
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Homepage: https://github.com/nguyencongbaongoc/kinto-rs
Maintainer: nguyencongbaongoc <https://github.com/nguyencongbaongoc/kinto-rs>
Description: Pure Rust macOS-style keyboard shortcut remapper for Linux
 Single-binary keyboard remapper inspired by rbreaves/kinto with X11 and
 Wayland (Sway/Hyprland + safe GNOME/KDE fallback) support, i18n (en/vi/zh-CN),
 and zero runtime dependencies.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
rm -f /etc/udev/rules.d/99-kinto-rs.rules
if command -v modprobe >/dev/null 2>&1; then
  modprobe uinput || true
fi
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
  udevadm trigger --subsystem-match=input || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
echo "kinto-rs installed. uaccess udev rules grant immediate access on systemd-logind systems."
echo "On non-systemd distros (or as fallback), ensure your user is in the 'input' group:"
echo "  sudo usermod -aG input \$USER  (then log out and back in)"
echo "Then start as your user (never root):"
echo "  systemctl --user enable --now kinto-rs.service"
EOF
chmod 0755 "$STAGE/DEBIAN/postinst"

cat > "$STAGE/DEBIAN/prerm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "remove" ]; then
  rm -f /etc/udev/rules.d/99-kinto-rs.rules
  if command -v systemctl >/dev/null 2>&1; then
    systemctl --global disable kinto-rs.service >/dev/null 2>&1 || true
  fi
fi
EOF
chmod 0755 "$STAGE/DEBIAN/prerm"

mkdir -p "$OUT_DIR"
dpkg-deb --build --root-owner-group "$STAGE" "${OUT_DIR}/${PKG_NAME}.deb"
echo "Built ${OUT_DIR}/${PKG_NAME}.deb"
