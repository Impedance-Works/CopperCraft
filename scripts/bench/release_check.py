"""Compare the speed of two builds of CopperCraft, and fail when the new one is too slow.

    python3 scripts/bench/release_check.py --old <last release> --new <this build> [--out table.md]

A build is a Mac release zip as downloaded (this also gives the download and installed size, and the
sizes of the Linux and Windows installers beside it), a .app, or a coppercraft binary such as
target/release/coppercraft. Both builds do the same steps in turn on the same Mac, so whatever else the
Mac is doing slows both. Every step runs --rounds times for each build and the best round counts: other
programs only ever add time. While a step does not pass, both builds get up to as many rounds again.
The table goes to stdout and --out, and every measured number to --json.

limits.json beside this file holds the limits. A step fails when the new build is more than `slower` over
the old one and also more than the step's `floor`, or is over the step's `budget`. A `known` miss is a
budget we do not meet yet: the step may stay near that value but not pass it by more than the floor.
Exit: 0 all passed, 1 a step failed, 2 no step failed but a budget cannot be judged, because the
old build is over it too (a busy or slower Mac: run again when it is quiet).

The boards are the open ones in docs/benchmarks.md; fetch them with scripts/bench/fetch.sh afc-v3
limesdr-pcie. Windows stay off screen, and each build gets its own home folder, so your settings, recent
files and open CopperCraft are not touched."""
import argparse, json, os, platform, re, shutil, signal, subprocess, sys, tempfile, threading, time
from pathlib import Path

import bench, sch_bench

LIMITS = Path(__file__).resolve().parent / "limits.json"
BOARDS = {"large": "afc-v3/circuit_board/AMC_FMC_Carrier.PrjPcb", "dense": "limesdr-pcie/hardware/1v3/EDA/LimeSDR-PCIe_1v3.PrjPcb"}
CACHE = Path(os.environ.get("COPPERCRAFT_BENCH") or Path.home() / ".cache/coppercraft-bench")
NM_PER_MIL = 25400
ORBIT = 28  # 3D frames to time: a timing run rebuilds the scene at the 30th


class Build:
    """One build under test: its app, its command line, its sizes and a folder of its own."""

    def __init__(self, given, work):
        self.given, self.work, self.sizes = Path(given).expanduser().resolve(), work, {}
        work.mkdir()
        app = self.given
        if app.suffix == ".zip":
            subprocess.run(["ditto", "-x", "-k", str(app), str(work / "app")], check=True)
            self.sizes["Download, Mac"] = app.stat().st_size / 1e6
            for name, end in (("Linux", "linux-amd64.deb"), ("Windows", "windows-x64-Setup.exe")):
                other = app.with_name(re.sub("macos-(universal|arm64).zip$", end, app.name))
                if other != app and other.exists():
                    self.sizes[f"Download, {name}"] = other.stat().st_size / 1e6
            app = next((work / "app").glob("*.app"))
        if app.suffix == ".app":
            self.sizes["Installed, Mac"] = sum(f.stat().st_size for f in app.rglob("*") if f.is_file() and not f.is_symlink()) / 1e6
            app = app / "Contents/MacOS/coppercraft"
        if app.name == "coppercraft-cli" and app.with_name("coppercraft").exists():
            app = app.with_name("coppercraft")
        if not app.is_file():
            sys.exit(f"{given}: no CopperCraft here. Give a release zip, a .app or a coppercraft binary")
        self.app = str(app)
        cli = app.with_name("coppercraft-cli")
        if not cli.exists():  # the app is the command line by this name
            cli = work / "coppercraft-cli"
            cli.symlink_to(app)
        self.cli = str(cli)
        (work / "home").mkdir()

    def env(self, **more):
        """The environment of a run: no settings of the person's, and never a window on screen."""
        clean = {k: v for k, v in os.environ.items() if not k.startswith("COPPERCRAFT_")}
        return {**clean, "HOME": str(self.work / "home"), "COPPERCRAFT_HOME": "0", "COPPERCRAFT_NO_PROMPT": "1",
                "COPPERCRAFT_MESH_CACHE": str(self.work / "meshes"), **{f"COPPERCRAFT_{k}": str(v) for k, v in more.items()}}

    def run(self, project=None, until=None, limit=180, **env):
        """Run the app; return its stderr lines as (seconds since it was started, line).
        With `until`, stop it after the first line that holds that text."""
        cmd = [*bench.TIME, self.app, *([str(project)] if project else [])]
        start, lines = time.monotonic(), []
        p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, errors="replace", env=self.env(**env), start_new_session=True)

        def stop():
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):  # it has ended: macOS says the second of a dead group
                pass

        timer = threading.Timer(limit, stop)
        timer.start()
        try:
            for line in p.stderr:
                lines.append((time.monotonic() - start, line.rstrip()))
                if until and until in line:
                    return lines
        finally:
            if until:
                stop()
            timer.cancel()
            p.wait()
        if p.returncode or until:
            tail = "\n".join(text for _, text in lines[-5:])
            sys.exit(f"{self.given.name}: the app did not finish {env} (limit {limit} s)\n{tail}")
        return lines


def fps(build, project, mode, frames, **env):
    """A COPPERCRAFT_FPS run: {"frame": {mean, p50, p95, max}, "canvas": ..., "op": ..., "stages": {name: mean ms},
    "opened": ms, "peak": MB, "cpu": seconds, "instructions": count}. Stages only from builds that say them."""
    lines = build.run(project, FPS=frames, FPS_MODE=mode, **env)
    text = "\n".join(line for _, line in lines)
    at, line = next(((t, s) for t, s in lines if s.startswith(f"fps {mode} ")), (0, ""))
    out = {what: {k: float(v) for k, v in re.findall(r"(mean|p50|p95|max) ([\d.]+)", part)}
           for what, part in re.findall(r"(frame|canvas|op) ms ((?:(?:mean|p50|p95|max) [\d.]+ ?)+)", line)}
    if "frame" not in out or "nothing to drag" in text:
        sys.exit(f"{build.given.name}: a {mode} run timed nothing\n{text}")
    count = int(re.search(r"frames (\d+)", line).group(1))
    # The run counts frames once the document is drawn, so what came before them is the opening.
    out["opened"] = at * 1e3 - out["frame"]["mean"] * count
    out["peak"] = bench.usage(text)[1]
    out.update(bench.counters(text))
    stages = re.search(r"^fps stages ms (.*)$", text, re.M)
    out["stages"] = {k: float(v) for k, v in re.findall(r"(\w+) ([\d.]+)", stages[1])} if stages else {}
    return out


def start(build):
    """From starting the program to its third drawn frame, the first two being the slow ones."""
    return next(t for t, line in build.run(FPS=1, TIMING=1) if "shell frame 3 " in line) * 1e3


def played(lines):
    """What a run with SLOW_FRAME_MS said: [(frame, step, seconds in)] for each step, and {frame: ms
    since the frame before}."""
    done = [(int(m[1]), m[2], float(m[3])) for m in (re.search(r"frame (\d+) runs step (.*), ([\d.]+) s into", s) for s in lines) if m]
    gaps = {int(m[1]): float(m[2]) * 1e3 for m in (re.search(r"frame (\d+) came ([\d.]+) s", s) for s in lines) if m}
    return done, gaps


def switches(build, project, board):
    """Go from a sheet to the board for the first time, then back and forth. Returns ms: until the
    board was first drawn, and the longest frame of a later switch each way."""
    steps = [board, 0, board, 1, board]
    clicks = ";".join(f"doc:{d};press:F20" for d in steps) + ";press:F20"
    lines = [s for _, s in build.run(project, DOC=0, SHOT=build.work / "switch.png", SLOW_FRAME_MS=1, CLICKS=clicks)]
    done, gaps = played(lines)
    docs = [i for i, d in enumerate(done) if d[1].startswith("doc:")]
    if len(docs) != len(steps):
        sys.exit(f"{build.given.name}: the tab switch run did not play its steps\n" + "\n".join(lines[-5:]))
    # A frame's gap is the work of the frame before it, so a switch owns the gaps up to the next one.
    ends = [done[i][0] for i in docs[1:]] + [max(gaps)]
    longest = lambda n: max(gaps.get(f, 0.0) for f in range(done[docs[n]][0] + 1, ends[n] + 1))
    # The step after the first switch waits until the board is on screen.
    first = done[docs[1]][2] - done[docs[0]][2]
    return first * 1e3, longest(2), max(longest(1), longest(3))


def view3d(build, project):
    """Open the 3D view and turn it: ms until it is drawn, ms until it has every model, and each
    frame's time after that.
    The run is stopped by us: on a board heavy enough to open in the background it never ends."""
    lines = build.run(project, until=f"gpu frame {ORBIT} ", FPS=200, **{"3D_TIMING": 1})
    said = {m[1]: float(m[2]) for m in (re.search(r"(first frame|models ready) ([\d.]+) ms", s) for _, s in lines) if m}
    if len(said) != 2:
        sys.exit(f"{build.given.name}: this build does not time its 3D view. Compare with one from 23 December 2026 or later")
    at = [t * 1e3 for t, s in lines if "gpu frame" in s][2:]
    return said["first frame"], said["models ready"], sorted(b - a for a, b in zip(at, at[1:]))


def part_point(prj, sheet):
    """A point on the part with the most pins on a sheet, in mils, for the drag."""
    parts = [o["kind"] for o in sch_bench.items(prj, sheet) if o["kind"]["type"] == "component"]
    upright = [c for c in parts if not c["placement"]["rotation"] and not c["placement"]["mirror"]]
    big = max(upright or parts, key=lambda c: len(sch_bench.pins(c)))
    at, pin = big["placement"]["at"], sch_bench.pins(big)[0]["at"]
    return f"{(at['x'] + pin['x']) / NM_PER_MIL:.0f},{(at['y'] + pin['y']) / NM_PER_MIL:.0f}"


def commands(build, prj, steps, work):
    """Run command steps [(name, {command, params})] and return each name's mean ms."""
    return {name: sum(v) / len(v) for name, v in sch_bench.run(prj, steps, 1, work).items()}


def measure(build, boards, sheet, work):
    """Every step once, as {step name in limits.json: value}."""
    out = {}
    large, dense = boards["large"], boards["dense"]
    sheets, index, name, point = sheet

    def frames(what, r, *stats):
        for stat, label in (("p50", "median frame"), ("p95", "95% of frames under"), ("max", "longest")):
            if stat in stats:
                out[f"{what}, {label}"] = r["frame"][stat]

    out["Start the app"] = start(build)
    pan = fps(build, large, "pan", 100)
    out["Open a large project"], out["Peak memory, large board open"] = pan["opened"], pan["peak"]
    frames("Board: pan and zoom", pan, "p50", "p95")
    frames("Board: click", fps(build, large, "select", 50), "p50", "p95", "max")
    frames("Board: drag", fps(build, dense, "drag", 12), "p50", "p95")
    frames("Sheet: pan and zoom", fps(build, large, "pan", 150, DOC=index), "p50", "p95")
    frames("Sheet: click", fps(build, large, "select", 100, DOC=index), "p50", "p95", "max")
    frames("Sheet: drag a part", fps(build, large, "drag", 100, DOC=index, FPS_AT=point), "p50", "p95")
    out["Switch sheet to sheet, longest"] = fps(build, large, "tabs", 150, DOC=0)["op"]["max"]
    out["First switch to the board"], out["Switch sheet to board"], out["Switch board to sheet"] = switches(build, large, sheets)
    out["3D: first view"], _, turn = view3d(build, dense)
    out["3D: turn, median frame"], out["3D: turn, 95% of frames under"] = turn[len(turn) // 2], turn[int((len(turn) - 1) * 0.95)]

    # The command line steps run through the other two scripts, which pass on our own environment.
    os.environ.update(build.env())
    sch_bench.CLI = build.cli
    edits = commands(build, large, sch_bench.script(index, sch_bench.items(large, name), work / "saved"), work)
    for step in ("place wire", "drag part, wires follow", "undo", "compile", "ERC", "save"):
        out[f"Schematic: {step}"] = edits[step]
    steps = [("repour", "pcb.pour.repour", {}), ("DRC", "pcb.drc", {}), ("KiCad", "export.kicad", {"dir": str(build.work / "kicad")})]
    board = commands(build, dense, [(step, {"command": c, "params": p}) for step, c, p in steps], work)
    out["Board: repour"], out["Board: DRC"], out["Export to KiCad"] = board["repour"], board["DRC"], board["KiCad"]
    ok, secs, mb, _ = bench.timed([build.cli, "convert", str(source("large")), str(build.work / "import"), "--overwrite"])
    if not ok:
        sys.exit(f"{build.given.name}: the Altium import failed")
    out["Import from Altium"], out["Peak memory, Altium import"] = secs * 1e3, mb
    return out


def repour_memory(build, project):
    """The peak MB of repouring every pour of a board, in a process that does only that."""
    ok, _, mb, _ = bench.timed([build.cli, "do", "pcb.pour.repour", "{}", "--open", str(project)])
    if not ok:
        sys.exit(f"{build.given.name}: the repour failed or took over {bench.LIMIT} s")
    return mb


def source(which):
    f = CACHE / BOARDS[which]
    if not f.exists():
        sys.exit(f"{f} is missing. Fetch it with scripts/bench/fetch.sh {BOARDS[which].split('/')[0]}")
    return f


def judge(old, new, lim, slower):
    """(verdict, the limit that decides) for one step. `old` is None when only the new build has it."""
    ceiling = lim["known"] + lim["floor"] if "known" in lim else lim.get("budget")
    allowed = max(old * (1 + slower), old + lim["floor"]) if old is not None else None
    limit = min(x for x in (ceiling, allowed, float("inf")) if x is not None)
    if allowed is not None and new > allowed:
        return "FAIL: slower" if lim.get("unit", "ms") == "ms" else "FAIL: bigger", limit
    if ceiling is not None and new > ceiling:
        return ("UNSURE: old build too" if old is not None and old > ceiling else "FAIL: over budget"), limit
    return ("pass, known miss" if "known" in lim and new > lim["budget"] else "pass"), limit


def table(old, new, limits):
    """The markdown table and the verdicts. A step without limits is an error, so none is forgotten."""
    rows, verdicts = ["| Step | Old | New | Change | Limit | Result |", "|---|---:|---:|---:|---:|---|"], []
    for step, value in new.items():
        lim, before = limits["steps"][step], old.get(step)
        verdict, limit = judge(before, value, lim, limits["slower"])
        verdicts.append(verdict)
        unit = lim.get("unit", "ms")
        show = lambda v: "" if v is None or v == float("inf") else f"{v:,.{1 if v < 100 else 0}f} {unit}"
        change = f"{(value / before - 1) * 100:+.0f}%" if before else ""
        rows.append(f"| {step} | {show(before)} | {show(value)} | {change} | {show(limit)} | {verdict} |")
    return "\n".join(rows), verdicts


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--old", required=True, help="the last release: a Mac release zip, a .app or a binary")
    ap.add_argument("--new", required=True, help="this build, in the same form")
    ap.add_argument("--rounds", type=int, default=3, help="rounds for each build; twice as many if a step does not pass")
    ap.add_argument("--out", help="also write the table to this file")
    ap.add_argument("--json", help="write every round's numbers to this file")
    a = ap.parse_args()
    if platform.system() != "Darwin":
        sys.exit("The speed check runs on a Mac: the timings and limits are for one")
    limits, began, load = json.loads(LIMITS.read_text()), time.monotonic(), os.getloadavg()[0]
    say = lambda s: print(f"{time.monotonic() - began:4.0f} s  {s}", file=sys.stderr, flush=True)
    with tempfile.TemporaryDirectory(prefix="ccrelease-") as t:
        work = Path(t)
        builds = {"old": Build(a.old, work / "old"), "new": Build(a.new, work / "new")}
        # Both builds open the same files, written by the old one so that it can read them.
        boards = {}
        for which in BOARDS:
            r = bench.timed([builds["old"].cli, "convert", str(source(which)), str(work / which)])
            if not r[0]:
                sys.exit(f"{a.old}: could not convert {source(which)}")
            boards[which] = Path(r[3].strip().splitlines()[-1])
        sch_bench.CLI = builds["old"].cli
        sheets = sch_bench.sheets(boards["large"])
        index, name, _ = max(sheets, key=lambda s: s[2])
        sheet = (len(sheets), index, name, part_point(boards["large"], name))
        rounds = {"old": [], "new": []}
        # Each build reads the board's 3D models once and keeps them, as a person's first look does.
        # A full repour of the large board is slow and its memory hardly varies, so once is enough too.
        once = {}
        for which, b in builds.items():
            say(f"{which}: reading 3D models")
            once[which] = {"3D: every model read, first time": view3d(b, boards["dense"])[1]}
            say(f"{which}: repouring the large board")
            once[which]["Peak memory, large board repour"] = repour_memory(b, boards["large"])
        for n in range(2 * a.rounds):
            for which in (("old", "new"), ("new", "old"))[n % 2]:
                say(f"{which}: round {n + 1}")
                rounds[which].append(measure(builds[which], boards, sheet, work))
            best = {w: {**{k: min(r[k] for r in rounds[w]) for k in rounds[w][0]}, **once[w], **builds[w].sizes} for w in rounds}
            text, verdicts = table(best["old"], best["new"], limits)
            # A busy Mac can spoil every round of one build. More rounds clear that, but not a real slowdown.
            if n + 1 >= a.rounds and all(v.startswith("pass") for v in verdicts):
                break
        say("done")
    chip = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip()
    text = (f"Old: {Path(a.old).name}. New: {Path(a.new).name}. {chip}, best of {n + 1} rounds, {time.monotonic() - began:.0f} s, "
            f"load {load:.0f} at the start and {os.getloadavg()[0]:.0f} at the end.\n\n{text}")
    print(text)
    if a.out:
        Path(a.out).write_text(text + "\n")
    if a.json:
        Path(a.json).write_text(json.dumps({"rounds": rounds, "best": best}, indent=1))
    failed, unsure = (sum(v.startswith(w) for v in verdicts) for w in ("FAIL", "UNSURE"))
    print(f"\n{failed} failed, {unsure} unsure, {len(verdicts) - failed - unsure} passed", file=sys.stderr)
    sys.exit(1 if failed else 2 if unsure else 0)


if __name__ == "__main__":
    main()
