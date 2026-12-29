#!/usr/bin/env bash
# Makes the AppImage from the Debian package: one file that runs on Linux systems without apt.
#   scripts/ci/package-appimage.sh dist/CopperCraft-0.2.1-linux-amd64.deb dist/CopperCraft-0.2.1-linux-x86_64.AppImage
# Needs dpkg-deb, curl and mksquashfs. The program inside is the package's own, byte for byte.
set -euo pipefail
deb=$(realpath "$1") image=$(realpath -m "$2")
# The start of the file: it mounts the rest and runs AppRun. A fixed version, checked before use.
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 3 -o "$work/runtime" "$runtime_url"
echo "$runtime_sha256  $work/runtime" | sha256sum --check --quiet
dpkg-deb -x "$deb" "$work/app"
cd "$work/app"
# Updates through apt belong to the package only.
rm -rf usr/lib/coppercraft usr/share/polkit-1 usr/share/keyrings usr/share/coppercraft
cp usr/share/applications/coppercraft.desktop usr/share/icons/hicolor/256x256/apps/coppercraft.png .
ln -s coppercraft.png .DirIcon
cat >AppRun <<'RUN'
#!/bin/sh
# Opens the app. With --cli first, or through a link named coppercraft-cli, it is the command line.
here=$(dirname "$(readlink -f "$0")")
case "${ARGV0##*/}" in coppercraft-cli*) exec "$here/usr/bin/coppercraft-cli" "$@" ;; esac
if [ "${1:-}" = --cli ]; then
  shift
  exec "$here/usr/bin/coppercraft-cli" "$@"
fi
exec "$here/usr/bin/coppercraft" "$@"
RUN
chmod 755 AppRun
mksquashfs . "$work/files" -quiet -no-progress -root-owned -noappend -comp zstd -Xcompression-level 19
mkdir -p "$(dirname "$image")"
cat "$work/runtime" "$work/files" >"$image"
chmod 755 "$image"
# It must start, both as a file of its own and as the command line.
export APPIMAGE_EXTRACT_AND_RUN=1
"$image" --cli commands --json >/dev/null
ln -s "$image" "$work/coppercraft-cli"
"$work/coppercraft-cli" commands --json >/dev/null
ls -l "$image"
