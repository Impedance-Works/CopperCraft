#!/usr/bin/env python3
"""python3 scripts/ci/skips.py <log file>

Says how many tests did not run because the machine lacks something, and names them."""
import sys
from pathlib import Path


def read(path):
    """The unique skipped tests as (test, lacks), sorted. A missing file has none."""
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


if __name__ == "__main__":
    print(report(read(sys.argv[1])))
