#!/usr/bin/env bash
# Cross-builds the Windows installer into dist/, on Ubuntu 24.04.
#   COPPERCRAFT_VERSION=0.2.1 scripts/ci/package-windows.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p dist
if test "$(id -u)" -eq 0; then
  apt=(apt-get)
else
  apt=(sudo apt-get)
fi
"${apt[@]}" install -y --no-install-recommends gcc-mingw-w64-x86-64 nsis python3-pil
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
rustup target add x86_64-pc-windows-gnu
scripts/ci/cargo-retry.sh cargo build --locked --release --target x86_64-pc-windows-gnu -p coppercraft
binaries="$PWD/target/x86_64-pc-windows-gnu/release"
test -s "$binaries/coppercraft.exe"
installer="$PWD/dist/CopperCraft-$COPPERCRAFT_VERSION-windows-x64-Setup.exe"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
icon="$work/CopperCraft.ico"
/usr/bin/python3 - "$icon" <<'PYTHON'
import sys
from PIL import Image
sizes = (256, 128, 64, 48, 32, 24, 16)
large, *small = [Image.open(f"apps/coppercraft/assets/brand/png/logo-{s}.png") for s in sizes]
large.save(sys.argv[1], format="ICO", sizes=[(s, s) for s in sizes], append_images=small)
PYTHON
python3 scripts/third_party.py "$work/licences" x86_64-pc-windows-gnu
name=CopperCraft
if [ -n "${BETA_DATE:-}" ]; then name="CopperCraft Beta"; fi
# Windows lists the version in Cargo.toml, not the name of the build.
number=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([0-9.]*\).*"/\1/p' Cargo.toml)
# A build without its version resource must not go out.
x86_64-w64-mingw32-windres -J coff -O rc "$binaries/coppercraft.exe" | grep -F "\"ProductVersion\", \"$number\"" >/dev/null
makensis -V2 "-DLICENCES=$work/licences" "-DNAME=$name" "-DVERSION=$number" "-DBINARIES=$binaries" "-DOUTPUT=$installer" "-DICON=$icon" \
  packaging/windows/coppercraft.nsi
x86_64-w64-mingw32-objdump -f "$installer" | grep -F 'file format pei-'
