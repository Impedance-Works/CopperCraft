#!/bin/sh
# Regenerates the Home page example pictures (apps/coppercraft/assets/home/*.png) from the boards
# in examples/. Needs a built coppercraft-cli and python3 with Pillow. No window opens: the pictures come from the
# headless 3D renderer behind the MCP screenshot tool.
#   scripts/home-images.sh [path/to/coppercraft-cli]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cli=${1:-${COPPERCRAFT_CLI:-$root/target/debug/coppercraft-cli}}
[ -x "$cli" ] || { echo "no coppercraft-cli at $cli: pass its path or set COPPERCRAFT_CLI" >&2; exit 1; }
exec python3 "$root/scripts/home_images.py" "$cli" "$root"
