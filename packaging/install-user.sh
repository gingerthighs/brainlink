#!/bin/sh
# Installs the Linux package into ~/.local, without root and for any distribution.
#   packaging/install-user.sh dist/brainlink-*.pkg.tar.zst
#   packaging/install-user.sh --remove      (notes and keys stay)
set -eu
bin=$HOME/.local/bin share=$HOME/.local/share units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

if [ "${1:-}" = --remove ]; then
  [ -x "$bin/brainlink" ] && "$bin/brainlink" setup --remove
  systemctl --user disable --now brainlink 2>/dev/null || true
  rm -f "$bin/brainlink" "$bin/brainlink-app" "$units/brainlink.service" \
    "$share/applications/brainlink.desktop" "$share/icons/hicolor/256x256/apps/brainlink.png"
  systemctl --user daemon-reload
  exit
fi

[ -f "${1:-}" ] || { echo "usage: $0 PACKAGE | --remove" >&2; exit 1; }
if [ -e /usr/bin/brainlink ]; then
  echo "BrainLink is already installed with the package manager." >&2
  exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xf "$1" -C "$tmp" usr
cd "$tmp/usr"
install -Dm755 -t "$bin" bin/brainlink bin/brainlink-app
install -Dm644 -t "$share/icons/hicolor/256x256/apps" share/icons/hicolor/256x256/apps/brainlink.png
sed "s|^Exec=.*|Exec=$bin/brainlink-app|" share/applications/brainlink.desktop > "$tmp/brainlink.desktop"
sed "s|/usr/bin/|%h/.local/bin/|" lib/systemd/user/brainlink.service > "$tmp/brainlink.service"
install -Dm644 -t "$share/applications" "$tmp/brainlink.desktop"
install -Dm644 -t "$units" "$tmp/brainlink.service"
systemctl --user daemon-reload
systemctl --user enable brainlink
systemctl --user restart brainlink
echo "BrainLink is installed in ~/.local and starts when you log in."
if ldd "$bin/brainlink-app" | grep -q 'not found'; then
  echo "The window also needs WebKitGTK 4.1. Arch: sudo pacman -S webkit2gtk-4.1" >&2
  echo "Debian, Ubuntu: sudo apt install libwebkit2gtk-4.1-0  Fedora: sudo dnf install webkit2gtk4.1" >&2
fi
