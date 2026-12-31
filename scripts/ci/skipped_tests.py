#!/usr/bin/env python3
"""python3 scripts/ci/skipped_tests.py <log of `cargo test ... -- --show-output`>

Says how many tests passed without checking everything, because a program or a file they need is not
there. Such a test counts as passed, so without this the log would not show it."""
import re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SAID = re.compile(r"\bskipping\b|[;,] skipped$|^skipped:|^SKIPPED |^SKIP |only our own file is checked", re.M)
# Private design files are never in the repository. Most tests that need them return without a word.
NEEDS_FILES = re.compile(r'\b(corpus|projects)\(\)|"COPPERCRAFT_CORPUS"')


def said(log):
    """The tests whose own output says that they skipped something."""
    parts = re.split(r"^---- (\S+) stdout ----$", log, flags=re.M)
    return [name for name, out in zip(parts[1::2], parts[2::2]) if SAID.search(out.split("\nsuccesses:")[0])]


def silent(root):
    """The test files that look for private design files, with the number of tests in each that do."""
    found = {}
    for path in sorted(p for top in ("crates", "apps") for p in (root / top).rglob("*.rs")):
        tests = re.split(r"^\s*#\[test\]", path.read_text(encoding="utf-8"), flags=re.M)[1:]
        count = sum(bool(NEEDS_FILES.search(re.split(r"^\}|^    \}", t, maxsplit=1, flags=re.M)[0])) for t in tests)
        if count:
            found[str(path.relative_to(root))] = count
    return found


if __name__ == "__main__":
    names = said(Path(sys.argv[1]).read_text(errors="replace"))
    files = silent(ROOT)
    print(f"{len(names)} tests said that they skipped something:", *names, sep="\n  ")
    print(f"At least {sum(files.values())} tests need private design files, which are not here:",
          *(f"{n:3} {f}" for f, n in files.items()), sep="\n  ")
