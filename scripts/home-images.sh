#!/bin/sh
# Makes the Home page pictures (apps/coppercraft/assets/home) of the example boards again, or only
# of the ones named. Needs python3 with Pillow. No window opens.
#   scripts/home-images.sh [led-board ...]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
studio=${STUDIO:-}
if [ -z "$studio" ]; then
    cargo build --manifest-path "$root/Cargo.toml" -p coppercraft-3d --example studio
    studio=${CARGO_TARGET_DIR:-$root/target}/debug/examples/studio
fi
exec python3 "$root/scripts/home_images.py" "$studio" "$root" "$@"
