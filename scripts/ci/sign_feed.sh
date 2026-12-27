#!/usr/bin/env bash
# Sign the packages in a folder and write two signed feeds that name them, because an installed copy only
# takes packages from the address it knows: feed.xml with links to DOWNLOADS_ADDRESS, and appcast.xml for
# copies from before 0.2 with links to the repository itself, DOWNLOADS_URL.
#   SPARKLE_SIGNING_KEY=... DOWNLOADS_ADDRESS=... DOWNLOADS_URL=... TAG=v0.1.2 scripts/ci/sign_feed.sh dist
set -euo pipefail
dist="${1:?name the folder with the packages}"
: "${SPARKLE_SIGNING_KEY:?the signing key is missing}" "${DOWNLOADS_ADDRESS:?}" "${DOWNLOADS_URL:?}" "${TAG:?}"
key="$SPARKLE_SIGNING_KEY"
unset SPARKLE_SIGNING_KEY
scripts="$(cd "$(dirname "$0")/.." && pwd)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
umask 077
printf '%s' "$key" >"$work/key"
umask 022

shopt -s nullglob
macs=("$dist"/*-macos-{universal,arm64}.zip)
if [ "${#macs[@]}" != 1 ]; then
  echo "$dist must hold one Mac archive, whose app says which key and build this is" >&2
  exit 1
fi
unzip -p "${macs[0]}" '*.app/Contents/Info.plist' -x '*/Frameworks/*' >"$work/Info.plist"
public=$(python3 -c 'import plistlib, sys; print(plistlib.load(open(sys.argv[1], "rb"))["SUPublicEDKey"])' "$work/Info.plist")

# Sparkle's own tool on a Mac. Elsewhere ours writes the same signatures, so that a finished beta does not
# wait for a Mac.
if [ "$(uname)" = Darwin ]; then
  sparkle="${SPARKLE_DIR:-}"
  if [ -z "$sparkle" ]; then
    sparkle="$work/sparkle"
    bash "$scripts/fetch-sparkle.sh" "$sparkle"
  fi
  xcrun swift "$scripts/verify-sparkle-key.swift" "$work/key" "$public"
  sign() {
    local signature
    signature=$("$sparkle/bin/sign_update" --ed-key-file "$work/key" -p "$1") &&
      "$sparkle/bin/sign_update" --verify --ed-key-file "$work/key" "$1" "$signature" >&2 &&
      echo "$signature"
  }
  sign_feed() {
    "$sparkle/bin/sign_update" --ed-key-file "$work/key" "$1"
    "$sparkle/bin/sign_update" --verify --ed-key-file "$work/key" "$1"
  }
else
  python3 "$scripts/ci/sparkle_sign.py" check "$work/key" "$public"
  sign() { python3 "$scripts/ci/sparkle_sign.py" sign "$work/key" "$1"; }
  sign_feed() { python3 "$scripts/ci/sparkle_sign.py" feed "$work/key" "$1"; }
fi

packages=()
for file in "${macs[0]}" "$dist"/*-windows-x64-Setup.exe "$dist"/*-linux-amd64.deb; do
  signature=$(sign "$file")
  packages+=("$file=$signature")
done
feed() { # name address
  python3 "$scripts/sparkle-appcast.py" "$work/Info.plist" "$2/releases/download/$TAG" "$dist/$1" "${packages[@]}"
  sign_feed "$dist/$1"
}
feed feed.xml "$DOWNLOADS_ADDRESS"
feed appcast.xml "$DOWNLOADS_URL"
