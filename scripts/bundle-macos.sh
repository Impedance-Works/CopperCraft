#!/usr/bin/env bash
# Build Coppercraft in release and package it as target/Coppercraft.app,
# ad-hoc signed, then install a copy in ~/Applications.
#
#   scripts/bundle-macos.sh            build, bundle, sign, install
#   NO_INSTALL=1 scripts/bundle-macos.sh   skip the ~/Applications copy
#   UNIVERSAL=1 scripts/bundle-macos.sh    build for Apple Silicon and Intel
#   ONLY_OTHER=<file> scripts/bundle-macos.sh  compile for the other processor into <file>, no bundle
#   UNIVERSAL=1 OTHER_BINARY=<file> scripts/bundle-macos.sh  use that instead of compiling both
#   UNIVERSAL=1 OWN_BINARY=<file> OTHER_BINARY=<file> scripts/bundle-macos.sh  compile nothing
#   ARM_BINARY=<file> scripts/bundle-macos.sh  package that program, for Apple Silicon only; compile nothing
#   RELEASE=1 scripts/bundle-macos.sh      plain app icon, no version stamp
#   BETA_DATE=2026.12.21 scripts/bundle-macos.sh   dated beta bundle and icon
#   COPPERCRAFT_CHANNEL=staging|main SPARKLE_DIR=... SPARKLE_PUBLIC_KEY=... COPPERCRAFT_BUILD=2026.12.21.3100
#                                          an app that updates itself, for the packaging job
#
# The menus, keymap and splash art are compiled into the binary, so the bundle
# needs no data files at run time. Resources holds the app and document icons.
#
# Opening a document: the app opens the path given as its first argument, so
# `open -a Coppercraft --args board.ccprj` works. Finder double-click sends an
# Apple event that winit does not pass on, so it starts the app without the file.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# Keep the build's date, clock time and monotonically ordered CI version separate.
read -r local_date local_time <<< "$(date -u '+%Y.%m.%d %H%M')"
version="${COPPERCRAFT_VERSION:-${BETA_DATE:-$local_date}}"
build_time="${COPPERCRAFT_BUILD_TIME:-$local_time}"
export COPPERCRAFT_VERSION="$version"
export COPPERCRAFT_BUILD_TIME="$build_time"

display_name=CopperCraft
bundle_name=Coppercraft
# What people are shown: the version in Cargo.toml, in numbers only as macOS wants it.
short_version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([0-9.]*\).*"/\1/p' Cargo.toml)"
bundle_version="$version"
channel="${COPPERCRAFT_CHANNEL:-}"
if [ -n "${BETA_DATE:-}" ]; then
  if [[ ! "$BETA_DATE" =~ ^[0-9]{4}\.[0-9]{2}\.[0-9]{2}$ ]]; then
    echo "BETA_DATE must be YYYY.MM.DD" >&2
    exit 1
  fi
  display_name="CopperCraft Beta"
  bundle_name="$display_name $version"
  bundle_version="$BETA_DATE"
fi

# The updater compares only this number. It comes from the run for betas and releases alike, so any
# later build is newer, whichever channel it is on.
if [[ "${COPPERCRAFT_BUILD:-$version}" =~ ^[0-9]{4}\.[0-9]{2}\.[0-9]{2}\.([1-9][0-9]*)$ ]]; then
  build_id="${BASH_REMATCH[1]}"
  bundle_version="$((build_id / 10000 + 1)).$((build_id / 100 % 100)).$((build_id % 100))"
elif [ -n "$channel" ]; then
  echo "An app that updates itself needs COPPERCRAFT_BUILD as YYYY.MM.DD.RUN" >&2
  exit 1
fi

# Sparkle uses the bundle identifier and filename to replace the installed app.
if [ -n "$channel" ]; then
  if [[ "$channel" != staging && "$channel" != main ]]; then
    echo "COPPERCRAFT_CHANNEL must be staging or main" >&2
    exit 1
  fi
  if [ -z "${ONLY_OTHER:-}" ]; then
    test -n "${SPARKLE_PUBLIC_KEY:-}"
    test -d "${SPARKLE_DIR:?set the verified Sparkle directory}/Sparkle.framework"
  fi
  bundle_name=Coppercraft
fi

target="${CARGO_TARGET_DIR:-$root/target}"
build=(cargo build --locked --release -p coppercraft)
if [ "${UNIVERSAL:-0}" = 1 ] || [ -n "${ONLY_OTHER:-}" ]; then
  case "$(uname -m)" in
    x86_64) other=aarch64-apple-darwin ;;
    arm64) other=x86_64-apple-darwin ;;
    *) echo "Universal packaging requires a Mac" >&2; exit 1 ;;
  esac
  other_binary="${OTHER_BINARY:-}"
  if [ -z "$other_binary" ]; then
    rustup target add "$other"
    "${build[@]}" --target "$other"
    other_binary="$target/$other/release/coppercraft"
  fi
  if [ -n "${ONLY_OTHER:-}" ]; then
    mkdir -p "$(dirname "$ONLY_OTHER")"
    cp "$other_binary" "$ONLY_OTHER"
    exit 0
  fi
fi
[ -n "${ARM_BINARY:-}${OWN_BINARY:-}" ] || "${build[@]}"
app="${BUNDLE_OUTPUT_DIR:-$target}/$bundle_name.app"
brand="$root/apps/coppercraft/assets/brand"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
executable="$app/Contents/MacOS/coppercraft"
if [ "${UNIVERSAL:-0}" = 1 ]; then
  lipo -create "${OWN_BINARY:-$target/release/coppercraft}" "$other_binary" -output "$executable"
  chmod 755 "$executable"
  archs=" $(lipo -archs "$executable") "
  if [[ "$archs" != *" arm64 "* || "$archs" != *" x86_64 "* ]]; then
    echo "macOS binary must contain arm64 and x86_64. Found:$archs" >&2
    exit 1
  fi
else
  cp "${ARM_BINARY:-$target/release/coppercraft}" "$executable"
  chmod 755 "$executable"
fi
ln -s coppercraft "$app/Contents/MacOS/coppercraft-cli" # the app is the command line by this name
# Dev builds have a blueprint icon and betas a label, both with the build date, so
# installed copies can be told apart; releases use the committed icon as is.
stamped=""
if [ -z "${RELEASE:-}" ] || [ -n "${BETA_DATE:-}" ]; then
  iconset="$(mktemp -d)/Coppercraft.iconset"
  if [ -n "${BETA_DATE:-}" ]; then
    icon_args=("$brand/Coppercraft.icns" "$BETA_DATE.$build_time" "$iconset" --beta)
  else
    icon_args=("$brand/Staging.icns" "$local_date.$build_time" "$iconset")
  fi
  if "${PYTHON:-python3}" scripts/stamp_icon.py "${icon_args[@]}" &&
     iconutil -c icns "$iconset" -o "$app/Contents/Resources/Coppercraft.icns"; then
    stamped=1
  fi
  rm -rf "$(dirname "$iconset")"
  if [ -z "$stamped" ]; then
    if [ -n "${BETA_DATE:-}" ]; then
      echo "the beta icon could not be generated" >&2
      exit 1
    fi
    echo "icon stamp failed, using the plain icon" >&2
  fi
fi
[ -n "$stamped" ] || cp "$brand/Coppercraft.icns" "$app/Contents/Resources/"
# One Finder icon per document type, made by scripts/doctype_icons.py.
cp "$root"/apps/coppercraft/assets/doctypes/icns/*.icns "$app/Contents/Resources/"
"${PYTHON:-python3}" scripts/third_party.py "$app/Contents/Resources" aarch64-apple-darwin x86_64-apple-darwin

doctype() { # ext name uti icon
  cat <<EOF
    <dict>
      <key>CFBundleTypeName</key><string>$2</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>CFBundleTypeIconFile</key><string>$4</string>
      <key>LSHandlerRank</key><string>Owner</string>
      <key>LSItemContentTypes</key><array><string>$3</string></array>
      <key>CFBundleTypeExtensions</key><array><string>$1</string></array>
    </dict>
EOF
}
utitype() { # ext name uti icon
  cat <<EOF
    <dict>
      <key>UTTypeIdentifier</key><string>$3</string>
      <key>UTTypeDescription</key><string>$2</string>
      <key>UTTypeIconFile</key><string>$4</string>
      <key>UTTypeConformsTo</key><array><string>public.text</string><string>public.data</string></array>
      <key>UTTypeTagSpecification</key><dict><key>public.filename-extension</key><array><string>$1</string></array></dict>
    </dict>
EOF
}
types=("ccprj|CopperCraft Project|com.coppercraft.project|project"
       "ccsch|CopperCraft Schematic|com.coppercraft.schematic|schematic"
       "ccpcb|CopperCraft PCB|com.coppercraft.pcb|pcb"
       "ccoutjob|CopperCraft Output Job|com.coppercraft.outjob|outjob"
       "ccrules|CopperCraft Design Rules|com.coppercraft.rules|rules"
       "ccsheet|CopperCraft Sheet Template|com.coppercraft.sheet-template|sheet"
       "cclib|CopperCraft Library|com.coppercraft.library|library")
docs=""; utis=""
for t in "${types[@]}"; do
  IFS='|' read -r ext name uti icon <<<"$t"
  docs+="$(doctype "$ext" "$name" "$uti" "$icon")"$'\n'
  utis+="$(utitype "$ext" "$name" "$uti" "$icon")"$'\n'
done

cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$display_name</string>
  <key>CFBundleDisplayName</key><string>$display_name</string>
  <key>CFBundleIdentifier</key><string>com.coppercraft.app</string>
  <key>CFBundleExecutable</key><string>coppercraft</string>
  <key>CFBundleIconFile</key><string>Coppercraft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>$short_version</string>
  <key>CFBundleVersion</key><string>$bundle_version</string>
  <key>CopperCraftBuildVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright 2026 the CopperCraft contributors. GPL-3.0-or-later.</string>
  <key>CFBundleDocumentTypes</key>
  <array>
$docs  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
$utis  </array>
</dict>
</plist>
EOF
if [ -n "$channel" ]; then
  mkdir -p "$app/Contents/Frameworks"
  ditto "$SPARKLE_DIR/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
  plist="$app/Contents/Info.plist"
  plutil -insert SUPublicEDKey -string "$SPARKLE_PUBLIC_KEY" "$plist"
  plutil -insert SUVerifyUpdateBeforeExtraction -bool YES "$plist"
  plutil -insert SURequireSignedFeed -bool YES "$plist"
  # Sparkle would accept a badly signed feed after it has failed for some weeks. Never do.
  plutil -insert SUSignedFeedFailureExpirationInterval -integer 0 "$plist"
  plutil -insert SUScheduledCheckInterval -integer 3600 "$plist"
  plutil -insert SUEnableAutomaticChecks -bool YES "$plist"
  # CopperCraft starts the download itself, as Sparkle's own would not tell how far it is.
  plutil -insert SUAllowsAutomaticUpdates -bool NO "$plist"
fi
plutil -lint "$app/Contents/Info.plist" >/dev/null

codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "built $app ($version)"

if [ -z "${NO_INSTALL:-}" ]; then
  dest="$HOME/Applications/$bundle_name.app"
  mkdir -p "$HOME/Applications"
  rm -rf "$dest"
  ditto "$app" "$dest"
  touch "$dest" # Finder and the Dock cache icons by bundle date
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$dest" || true
  echo "installed $dest"
fi
