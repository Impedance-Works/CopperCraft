#!/usr/bin/env bash
# Clippy as CI runs it: cargo's JSON findings go to target/clippy.jsonl, and the counts go to $1 (default: target/clippy.json).
# Lints that are errors by default only warn here, so one of them cannot stop the count.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${1:-target/clippy.json}
mkdir -p "$(dirname "$out")" target
cargo clippy --locked --workspace --message-format=json-diagnostic-rendered-ansi -- --cap-lints warn \
  -W clippy::todo -W clippy::unimplemented -W clippy::dbg_macro -W clippy::unwrap_used \
  -W clippy::cognitive_complexity -W clippy::needless_pass_by_value -W clippy::redundant_clone \
  > target/clippy.jsonl || true
python3 scripts/quality/quality.py clippy < target/clippy.jsonl > "$out" || {
  jq -r 'select(.reason == "compiler-message" and .message.level == "error") | .message.rendered' target/clippy.jsonl
  exit 1
}
python3 -c 'import json, sys; [print(f"{n:6} {k}") for k, n in json.load(open(sys.argv[1]))["counts"].items()]' "$out"
