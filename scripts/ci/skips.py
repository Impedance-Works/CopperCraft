#!/usr/bin/env python3
"""python3 scripts/ci/skips.py [--markdown] [<log file>]

Says how many tests did not run because the machine lacks something, and names them."""
import sys
from pathlib import Path


def read(path):
    """The unique skipped tests as (test, lacks), sorted. A missing file has none."""
    if path is None:
        return []
    try:
        text = Path(path).read_text(errors="replace")
    except OSError:
        return []
    found = set()
    for line in text.splitlines():
        if "\t" in line:
            found.add(tuple(line.split("\t", 1)))
    return sorted(found)


def report(entries):
    return "\n".join([f"skipped {len(entries)}", *(f"  {test}: {lacks}" for test, lacks in entries)])


def markdown(entries):
    return "\n".join([f"### skipped {len(entries)}", *(f"- {test}: {lacks}" for test, lacks in entries)])


def main(args):
    as_markdown = "--markdown" in args
    files = [arg for arg in args if arg != "--markdown"]
    entries = read(files[0] if files else None)
    print(markdown(entries) if as_markdown else report(entries))


if __name__ == "__main__":
    main(sys.argv[1:])
