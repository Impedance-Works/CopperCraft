#!/usr/bin/env bash
# The programs that the checks need on Ubuntu 24.04, for a CI job and for the image CI jobs run in.
#   gate-tools.sh native   what the workspace needs to compile
#   gate-tools.sh tests    the programs that some tests check our files with, because those tests pass without
#                          checking anything when their program is missing: KiCad 10 opens the exported projects,
#                          gerbonara reads the Gerbers, openpyxl reads the spreadsheets, and the virtual display
#                          lets the app open its window. NO_KICAD=1 leaves KiCad out: its comparisons then skip.
# What is already there, as in that image, is not installed again.
set -euo pipefail
cd "$(dirname "$0")/../.."
apt=(apt-get); root=(); test "$(id -u)" -eq 0 || { apt=(sudo apt-get); root=(sudo); }

native() {
  local packages=(build-essential ca-certificates cmake curl git libdbus-1-dev libfontconfig1-dev
    libudev-dev libx11-dev libxkbcommon-dev lld pkg-config poppler-utils)
  if dpkg -s "${packages[@]}" >/dev/null 2>&1; then return; fi
  "${apt[@]}" update -qq
  "${apt[@]}" install -y --no-install-recommends "${packages[@]}"
}

tests() {
  local readers="$HOME/test-readers" packages=(xvfb xauth mesa-vulkan-drivers python3-venv)
  local versions=(gerbonara==1.6.3 openpyxl==3.1.5)
  if test -n "${NO_KICAD:-}"; then
    if ! dpkg -s "${packages[@]}" >/dev/null 2>&1; then
      "${apt[@]}" update -qq
      "${apt[@]}" install -y -qq --no-install-recommends "${packages[@]}" >/dev/null
    fi
  elif ! { dpkg -s "${packages[@]}" kicad && kicad-cli --version | grep '^10\.'; } >/dev/null 2>&1; then
    packages+=(kicad)
    # Ubuntu's own KiCad is older than the files we write, so it comes from the KiCad team's archive.
    # shellcheck source=/dev/null
    release=$(. /etc/os-release && echo "$VERSION_CODENAME")
    "${root[@]}" install -Dm644 scripts/ci/kicad-ppa.asc /etc/apt/keyrings/kicad.asc
    echo "deb [signed-by=/etc/apt/keyrings/kicad.asc] https://ppa.launchpadcontent.net/kicad/kicad-10.0-releases/ubuntu $release main" |
      "${root[@]}" tee /etc/apt/sources.list.d/kicad.list >/dev/null
    # When that archive does not answer, apt only warns and would install Ubuntu's KiCad, so look before installing.
    for wait in 15 30 60 120 0; do
      "${apt[@]}" update -qq || true
      if apt-cache policy kicad | grep -E 'Candidate: ([0-9]+:)?10\.' >/dev/null; then break; fi
      test "$wait" -ne 0 || { echo "::error::KiCad 10 could not be fetched from the KiCad team's archive. This is not a fault in the code: run the job again later."; exit 1; }
      echo "::warning::KiCad 10 is not available yet, trying again in $wait seconds"
      sleep "$wait"
    done
    "${apt[@]}" install -y -qq --no-install-recommends "${packages[@]}" >/dev/null
  fi
  test -x "$readers/bin/pip" || python3 -m venv "$readers"
  # Looks at what is installed first, so with the right versions there it fetches nothing.
  "$readers/bin/pip" install --quiet --disable-pip-version-check "${versions[@]}"
  test -n "${NO_KICAD:-}" || echo "KiCad $(kicad-cli --version)"
  "$readers/bin/python3" -c 'import gerbonara, openpyxl'
}

case "${1:-}" in
  native | tests) "$1" ;;
  *) sed -n '2,9s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
