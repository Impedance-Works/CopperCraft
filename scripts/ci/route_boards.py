"""route_boards.py: says whether this test run routes the whole example boards again.

A merge request does not: its router checks are the small cases in crates/coppercraft-route. Every other run of
full-tests.sh does (nightly, a Full run before a release, a developer running the script). Prints "all" or "none"
for COPPERCRAFT_ROUTE_BOARDS, and says which in the log and the job summary.
"""
import os, sys


def decide(event):
    """("all" or "none", why), from GITHUB_EVENT_NAME."""
    if event.startswith("pull_request"):
        return "none", "this is a merge request"
    return "all", f"{event or 'a run by hand'} is not a merge request"


if __name__ == "__main__":
    boards, why = decide(os.environ.get("GITHUB_EVENT_NAME", ""))
    said = f"Example boards re-routed: {'all' if boards == 'all' else 'NONE'} ({why})."
    print(said, file=sys.stderr)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
            f.write(said + "\n")
    print(boards)
