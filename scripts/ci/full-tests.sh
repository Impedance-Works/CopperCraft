#!/usr/bin/env bash
# Every test of every package, on a CI runner, with the programs that some tests check our files with.
# Extra arguments go to cargo test.
set -euo pipefail
cd "$(dirname "$0")/../.."
scripts/ci/gate-tools.sh tests
export PATH="$HOME/test-readers/bin:$PATH"

exec scripts/ci/cargo-retry.sh xvfb-run -a cargo test --locked --workspace --no-fail-fast "$@"
