#!/usr/bin/env bash
# Builds the Debian package into dist/, installs it and opens it once, on Ubuntu 24.04.
#   COPPERCRAFT_VERSION=0.2.1 COPPERCRAFT_BUILD=YYYY.MM.DD.RUN scripts/ci/package-linux.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p dist
scripts/ci/cargo-retry.sh cargo build --locked --release -p coppercraft
package=$(mktemp -d)
trap 'rm -rf "$package"' EXIT
install -Dm755 target/release/coppercraft "$package/usr/bin/coppercraft"
ln -s coppercraft "$package/usr/bin/coppercraft-cli" # the app is the command line by this name
for size in 16 24 32 48 64 128 256; do
  install -Dm644 "apps/coppercraft/assets/brand/png/logo-$size.png" \
    "$package/usr/share/icons/hicolor/${size}x$size/apps/coppercraft.png"
done
mkdir -p "$package/usr/share/applications" "$package/DEBIAN"
name=CopperCraft
if [ -n "${BETA_DATE:-}" ]; then name="CopperCraft Beta"; fi
cat > "$package/usr/share/applications/coppercraft.desktop" <<DESKTOP
[Desktop Entry]
Name=$name
Type=Application
Exec=coppercraft %f
Icon=coppercraft
Categories=Development;Electronics;
Terminal=false
DESKTOP
libc=$(getconf GNU_LIBC_VERSION | awk '{print $2}')
number=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')
cat > "$package/DEBIAN/control" <<CONTROL
Package: coppercraft
Version: $COPPERCRAFT_BUILD
CopperCraft-Version: $number
Architecture: amd64
Maintainer: CopperCraft contributors
Depends: libc6 (>= $libc), libgcc-s1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libudev1, libvulkan1, poppler-utils, curl
Recommends: mesa-vulkan-drivers, pkexec | policykit-1
Description: CopperCraft schematic and PCB editor
 Includes the desktop application and command-line client.
CONTROL
packaging/linux/apt-source.sh "$package"
python3 scripts/third_party.py "$package/usr/share/doc/coppercraft" x86_64-unknown-linux-gnu
mv "$package/usr/share/doc/coppercraft/COPYRIGHT.txt" "$package/usr/share/doc/coppercraft/copyright" # Debian's name for it
artifact="dist/CopperCraft-$COPPERCRAFT_VERSION-linux-amd64.deb"
dpkg-deb -Zxz -z9 --build --root-owner-group "$package" "$artifact"
dpkg-deb --info "$artifact"
"$package/usr/bin/coppercraft-cli" commands --json >/dev/null
objdump -p "$package/usr/bin/coppercraft" | grep NEEDED
apt=(apt-get); test "$(id -u)" -eq 0 || apt=(sudo apt-get)
"${apt[@]}" install -y --no-install-recommends "./$artifact"
/usr/bin/coppercraft-cli commands --json >/dev/null
# The window libraries are loaded at run time, so open the installed app to prove the package names them all.
"${apt[@]}" install -y --no-install-recommends mesa-vulkan-drivers
ldconfig -p | grep -E 'libX11-xcb|libXcursor|libXi\.|libxkbcommon-x11'
"${apt[@]}" install -y --no-install-recommends xvfb imagemagick x11-utils
Xvfb :77 -screen 0 2000x1400x24 >/dev/null 2>&1 & display=$!
sleep 2
# Opened as a person would: an automated run keeps its window off screen, and X11 never draws one there.
DISPLAY=:77 /usr/bin/coppercraft & app=$!
colours=0
for _ in $(seq 1 30); do
  sleep 3
  kill -0 "$app" || { echo "::error::the installed app closed by itself"; exit 1; }
  DISPLAY=:77 import -window root linux-window.png
  colours=$(identify -format %k linux-window.png)
  # The editor's title starts with the project's name, so find the window by the end of it.
  window=$(DISPLAY=:77 xwininfo -root -tree | awk '/CopperCraft"/ {print $1; exit}')
  hints=$(DISPLAY=:77 xprop -id "${window:-0}" WM_NORMAL_HINTS 2>&1 || true)
  # The splash has colours too: wait for the editor, which can be any size over its minimum.
  [[ "$colours" -lt 1000 || "$hints" != *"minimum size: 800 by 500"* || "$hints" == *"maximum size"* ]] || break
done
echo "The window shows $colours colours. $hints"
kill "$app" "$display"
test "$colours" -ge 1000 || { echo "::error::the installed app drew nothing in its window"; exit 1; }
[[ "$hints" == *"minimum size: 800 by 500"* && "$hints" != *"maximum size"* ]] || { echo "::error::the editor window cannot grow past the splash"; exit 1; }
