#!/usr/bin/env bash
# Every test of every package, on a CI runner, with the programs that some tests check our files with.
# Several test programs run at once: side_by_side.py says how, and which run alone. Extra arguments go to cargo test.
set -euo pipefail
cd "$(dirname "$0")/../.."
scripts/ci/gate-tools.sh tests
export PATH="$HOME/test-readers/bin:$PATH"
# Whole example boards are routed again except for a merge request: route_boards.py says so in the log.
COPPERCRAFT_ROUTE_BOARDS=$(python3 scripts/ci/route_boards.py)
export COPPERCRAFT_ROUTE_BOARDS

exec xvfb-run -a python3 scripts/ci/side_by_side.py --locked --workspace --no-fail-fast "$@"
