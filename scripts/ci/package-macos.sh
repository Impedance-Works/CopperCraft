#!/usr/bin/env bash
# Packages the universal Mac app into dist/. OTHER_BINARY is the Apple Silicon program, built on the
# Intel Mac with ONLY_OTHER=<file> scripts/bundle-macos.sh. With OWN_BINARY, the Intel one, nothing is compiled here.
#   COPPERCRAFT_VERSION=0.2.1 OTHER_BINARY=<file> scripts/ci/package-macos.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
python3 -m venv "$stage/venv"
"$stage/venv/bin/python" -m pip install --only-binary=:all: 'Pillow==11.3.0'
app="$stage/Coppercraft.app"
if [ -n "${COPPERCRAFT_CHANNEL:-}" ]; then
  test -n "$SPARKLE_PUBLIC_KEY"
  export SPARKLE_DIR="$stage/sparkle"
  bash scripts/fetch-sparkle.sh "$SPARKLE_DIR"
fi
RELEASE=1 UNIVERSAL=1 NO_INSTALL=1 BUNDLE_OUTPUT_DIR="$stage" PYTHON="$stage/venv/bin/python" bash scripts/bundle-macos.sh
codesign --verify --deep --strict "$app"
archs=$(lipo -archs "$app/Contents/MacOS/coppercraft")
"$app/Contents/MacOS/coppercraft-cli" commands --json >/dev/null
case "$archs" in
  "x86_64 arm64" | "arm64 x86_64") ;;
  *) echo "The universal package holds a program for: $archs" >&2; exit 1 ;;
esac
mkdir -p dist
archive="dist/CopperCraft-$COPPERCRAFT_VERSION-macos-universal.zip"
ditto -c -k --keepParent "$app" "$archive"
