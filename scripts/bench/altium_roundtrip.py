#!/usr/bin/env python3
"""What an Altium project loses through CopperCraft: import, save, export, compare every record.

    scripts/bench/altium_roundtrip.py [board ...] [--project X.PrjPcb ...] [--out DIR]

Boards are the folders fetch.sh makes in $COPPERCRAFT_BENCH or ~/.cache/coppercraft-bench (read only), smallest
first; default all. --project adds any other project. Each board takes three ways out:

  patched  the same process exports with the original at hand, which is patched
  copies   a new process opens the saved project and exports it with the originals moved away and unreadable, so
           from the project's own copies: should lose what `patched` does and no more
  scratch  the same, asked for new files, which start from nothing

All are compared with the original by the `compare` example of coppercraft-altium. --monkey PYTHON SCRIPT also runs
another comparison program as `PYTHON -I SCRIPT original.PrjPcb export-folder out.json`, one that reads the files
with altium_monkey (AGPL, so it is not in this repo and only ever a separate program), and shows where the two
disagree. Exports go to a temporary folder and are removed; the summaries stay in --out.

Needs release builds: cargo build --release -p coppercraft-cli, and -p coppercraft-altium --example compare."""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BENCH = Path(os.environ.get("COPPERCRAFT_BENCH", Path.home() / ".cache/coppercraft-bench"))
# altium_monkey's lists, and the kinds of ours that hold the same objects.
SAME_KINDS = {"pads": "Pad", "vias": "Via", "tracks": "Track", "arcs": "Arc", "fills": "Fill", "texts": "Text", "nets": "Net",
              "components": "Footprint", "polygons": "Polygon", "rules": "Design rule", "models": "3D model",
              "differential_pairs": "Differential pair", "component_bodies": "3D body", "regions": "Region"}


def find_project(folder):
    return next(iter(sorted(p for p in folder.rglob("*") if p.suffix.lower() == ".prjpcb")), None)


def run(args, log, env=None, timeout=None):
    """Seconds taken and None, or what went wrong. Output goes to `log`."""
    start = time.time()
    with open(log, "w") as f:
        try:
            code = subprocess.run([str(a) for a in args], stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            return time.time() - start, f"stopped after {timeout} s"
    return time.time() - start, None if code == 0 else f"exit {code}, see {log}"


def exports(name, project, work, out, tools):
    """Run each way out. Returns {way: (folder, seconds, problem)}."""
    source, away, saved = work / "original", work / "away", work / "saved"
    shutil.copytree(project.parent, source, ignore=shutil.ignore_patterns(".git"), symlinks=False)
    # HOME too: COPPERCRAFT_HOME does not move the store of Altium copies, which would otherwise be the user's own.
    base = {k: v for k, v in os.environ.items() if k != "XDG_DATA_HOME"}
    home = lambda d: {**base, "HOME": str(d), "USERPROFILE": str(d), "APPDATA": str(d), "COPPERCRAFT_HOME": str(d), "COPPERCRAFT_NO_PROMPT": "1", "COPPERCRAFT_UPDATE_CHECK": "0"}
    env = home(work / "home")
    copy = source / project.name
    ccprj = saved / f"{name}.ccprj"
    script = work / "patched.json"
    script.write_text(json.dumps([
        {"command": "project.import_altium", "params": {"path": str(copy)}},
        {"command": "project.save", "params": {"path": str(ccprj)}},
        {"command": "export.altium", "params": {"source": str(copy), "dir": str(work / "patched")}},
    ]))
    took, bad = run([tools.cli, "run", script, "--timing"], out / f"{name}.patched.log", env, tools.timeout)
    result = {"patched": (work / "patched", took, bad)}
    if not ccprj.is_file():
        return {**result, **{way: (work / way, 0, "the import was not saved") for way in ("copies", "scratch")}}
    # Nothing may read the originals now: gone from where they were, and unreadable where they are.
    source.rename(away)
    away.chmod(0)
    try:
        if copy.exists() or os.access(away, os.R_OK):
            raise SystemExit("the originals can still be read (running as root?), so this would prove nothing")
        for way, new in (("copies", False), ("scratch", True)):
            params = json.dumps({"dir": str(work / way), "new_files": new})
            took, bad = run([tools.cli, "do", "export.altium", params, "--open", ccprj], out / f"{name}.{way}.log", home(work / f"home-{way}"), tools.timeout)
            result[way] = (work / way, took, bad)
    finally:
        away.chmod(0o700)
    return result


def second_opinion(name, way, project, folder, out, tools, ours):
    """Run altium_monkey's comparison and list the kinds of object the two count differently."""
    python, script = tools.monkey
    report = out / f"{name}.{way}.monkey.json"
    took, bad = run([python, "-I", script, project, folder, report], out / f"{name}.{way}.monkey.log", timeout=tools.timeout)
    if bad:
        return [f"altium_monkey: {bad}"]
    lines = [f"altium_monkey took {took:.0f} s"]
    count = lambda kind, change: sum(g["count"] for g in ours["groups"] if g["change"] == change and not g["harmless"] and "with arcs" not in g["kind"] and g["kind"].split(" (")[0] == kind)
    for doc in json.loads(report.read_text()).values():
        for theirs, kind in SAME_KINDS.items():
            t = doc.get("design", {}).get(theirs) if isinstance(doc, dict) else None
            if t and (t["missing"], t["extra"]) != (count(kind, "missing record"), count(kind, "extra record")):
                lines.append(f"{kind}: missing {count(kind, 'missing record')} here, {t['missing']} there; extra {count(kind, 'extra record')} here, {t['extra']} there")
    return lines


def compare(name, way, project, folder, out, tools):
    exported = find_project(folder) if folder.is_dir() else None
    if not exported:
        return None, 0, f"no exported project in {folder}; check the export log for {name}.{way}"
    report = out / f"{name}.{way}.json"
    took, bad = run([tools.compare, project, exported, "--json", report], out / f"{name}.{way}.txt", timeout=tools.timeout)
    if bad:
        return None, took, f"compare: {bad}"
    return json.loads(report.read_text()), took, None


def board(name, project, out, tools):
    print(f"\n{name}", flush=True)
    work = Path(tempfile.mkdtemp(prefix=f"altium-{name}-"))
    totals = {}
    try:
        for way, (folder, took, bad) in exports(name, project, work, out, tools).items():
            found, checked, compare_bad = compare(name, way, project, folder, out, tools)
            problem = bad or compare_bad
            print(f"  {way}: {took:.0f} s{f', FAILED: {problem}' if problem else ''}", flush=True)
            totals[way] = {"seconds": round(took, 1), "problem": problem}
            if not found:
                continue
            losses = [g for g in found["groups"] if not g["harmless"]]
            kinds = found["kinds"].values()
            totals[way].update(differences=sum(g["count"] for g in losses), groups=len(losses), compare_seconds=round(checked, 1),
                               **{k: sum(t[k] for t in kinds) for k in ("before", "after", "same", "differ")})
            t = totals[way]
            print(f"    {t['before']} records, {t['after']} after: {t['same']} the same, {t['differ']} differ; {t['differences']} differences in {t['groups']} groups (compared in {checked:.0f} s)", flush=True)
            if tools.monkey:
                totals[way]["monkey"] = second_opinion(name, way, project, folder, out, tools, found)
                print("".join(f"    {line}\n" for line in totals[way]["monkey"]), end="", flush=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return totals


def main():
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "release"
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("boards", nargs="*")
    ap.add_argument("--project", action="append", default=[], type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "target/altium-roundtrip")
    ap.add_argument("--cli", type=Path, default=target / "coppercraft-cli")
    ap.add_argument("--compare", type=Path, default=target / "examples/compare")
    ap.add_argument("--monkey", nargs=2, metavar=("PYTHON", "SCRIPT"))
    ap.add_argument("--timeout", type=int, default=3600, help="seconds for one step")
    tools = ap.parse_args()
    projects = [(p.stem.replace(" ", "_"), p.resolve()) for p in tools.project]
    if tools.boards or not projects:
        folders = [BENCH / b for b in tools.boards] or [d for d in BENCH.glob("*") if (d / ".git").is_dir()]
        found = [(d.name, find_project(d)) for d in folders]
        missing = [n for n, p in found if not p]
        if missing or not found:
            sys.exit(f"no Altium project for {', '.join(missing) or 'any board'} in {BENCH}: run scripts/bench/fetch.sh")
        projects += found
    for tool in (tools.cli, tools.compare):
        if not tool.is_file():
            sys.exit(f"{tool} is not built (see --help)")
    tools.out.mkdir(parents=True, exist_ok=True)
    size = lambda p: sum(f.stat().st_size for f in p[1].parent.iterdir() if f.is_file())
    totals = {name: board(name, project, tools.out, tools) for name, project in sorted(projects, key=size)}
    (tools.out / "totals.json").write_text(json.dumps(totals, indent=1))
    print(f"\nSummaries: {tools.out}")
    if any(way["problem"] for b in totals.values() for way in b.values()):
        sys.exit(1)


if __name__ == "__main__":
    main()
