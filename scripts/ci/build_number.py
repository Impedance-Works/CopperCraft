"""Prints the build of the packages made now, as YYYY.MM.DD.N in UTC.

Releases and betas come from two workflows, and installed copies take a build only when N is higher than theirs,
so N comes from the clock and not from a workflow's run number: 100000 plus the minutes since 2026 began.
Packages from before 2027 are numbered far below that.
"""
from datetime import datetime, timezone

START = datetime(2026, 1, 1, tzinfo=timezone.utc)


def build(now):
    return f"{now:%Y.%m.%d}.{100000 + int((now - START).total_seconds() // 60)}"


if __name__ == "__main__":
    print(build(datetime.now(timezone.utc)))
