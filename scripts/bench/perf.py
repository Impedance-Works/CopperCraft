"""Find where CopperCraft is slow, and prove a fix: time one action on one public board, with one build
or two builds in turn. The steps around it are in docs/performance.md.

    python3 scripts/bench/perf.py drag --old <before> --new <after> [--out report.md]
    python3 scripts/bench/perf.py drag --new <build> --profile

Actions: drag, click, pan, zoom (the wheel, from the whole board to a pad and back in 120 frames), hover,
route and pair (the pointer moving, with nothing, a track or a pair in hand), all frames in the app; open (start to the board drawn), steps (any
COPPERCRAFT_CLICKS steps, timed one by one), via, repour, drc and script (command line).
A build is what release_check.py takes: a coppercraft binary, a .app or a release zip. Build it with
CARGO_PROFILE_RELEASE_STRIP=false, or a profile has no function names.

Runs of the two builds alternate. Trust instructions and CPU time most: they move least when the Mac is
busy. For frames they are what N frames cost over a run of 2 frames, so opening the board is left out.
A difference counts only when no run of one build reaches into the runs of the other and the medians are
apart by more than the floor in FLOORS. The same runs prove the result: pictures, or the violations,
Gerbers and saved files, compared after showing what one build gives twice over.
Exit: 0, or 1 when the two builds' results differ."""
import argparse, json, os, re, shutil, signal, statistics, subprocess, sys, tempfile, time
from pathlib import Path

import bench, release_check as rc, sch_bench

# The actions timed by the frame, and the pointer moving: over the board, routing a track and routing a pair.
MOVES = {"hover": "", "route": "pcb.route.interactive", "pair": "pcb.route.differential_pair"}
FRAMES = ("drag", "click", "pan", "zoom", *MOVES)
GUI = (*FRAMES, "open", "steps")
ACTIONS = (*GUI, "via", "repour", "drc", "script")
# The smallest change of a median worth calling one, as a share of it. Anything else is time: 5%.
FLOORS = {"instructions": 0.02, "memory": 0.03}
STAMP = re.compile(rb"CreationDate|G04 .*(date|Date)|\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2})?")


def summary(values):
    return statistics.median(values), min(values), max(values)


def verdict(old, new, metric):
    """What a metric's runs of two builds show: "faster", "slower" (or "less", "more") or "noise"."""
    if len(old) < 3 or len(new) < 3:
        return "too few runs"
    floor = next((v for k, v in FLOORS.items() if k in metric), 0.05)
    a, b = statistics.median(old), statistics.median(new)
    apart = max(new) < min(old) or min(new) > max(old)
    if not apart or a <= 0 or abs(b / a - 1) <= floor:
        return "noise"
    words = ("less", "more") if "memory" in metric or "instructions" in metric else ("faster", "slower")
    return words[b > a]


def number(v):
    return f"{v:,.0f}" if abs(v) >= 100 else f"{v:.1f}" if abs(v) >= 10 else f"{v:.2f}"


def table(runs):
    """The markdown table of {"old": [{metric: value}], "new": [...]}, or of "new" alone."""
    two = "old" in runs
    head = ["Measure", *(["Old: median (range)"] if two else []), "New: median (range)" if two else "Median (range)",
            *(["Change", "Verdict"] if two else [])]
    rows = ["| " + " | ".join(head) + " |", "|---|" + "---:|" * (len(head) - 2) + "---|"]
    for metric in runs["new"][0]:
        cells, values = [metric], {w: [r[metric] for r in runs[w] if metric in r] for w in runs}
        for w in (["old", "new"] if two else ["new"]):
            if values[w]:
                mid, low, high = summary(values[w])
                cells.append(f"{number(mid)} ({number(low)} to {number(high)})")
            else:
                cells.append("")
        if two:
            old, new = values["old"], values["new"]
            a = statistics.median(old) if old else 0
            cells.append(f"{(statistics.median(new) / a - 1) * 100:+.0f}%" if a else "")
            # The single longest frame is shown, but one bad frame proves nothing.
            cells.append(verdict(old, new, metric) if a and "longest" not in metric else "")
        rows.append("| " + " | ".join(cells) + " |")
    return "\n".join(rows)


def stage_table(stages, frames):
    """Mean ms a frame by stage, {"old": [{stage: ms}], ...}; "rest" is what no stage covers."""
    names = list(dict.fromkeys(k for w in stages for s in stages[w] for k in s))
    whos = [w for w in ("old", "new") if w in stages]
    if not names:
        return "No stages: these builds do not say them (stages.rs). Use --profile."
    mid = lambda w, k: statistics.median([s.get(k, 0.0) for s in stages[w]]) if any(stages[w]) else None
    rows = ["| Stage (mean ms a frame) | " + " | ".join(whos) + " |", "|---|" + "---:|" * len(whos)]
    for name in [*names, "rest", "whole frame"]:
        cells = []
        for w in whos:
            whole = statistics.median(frames[w])
            if not any(stages[w]):
                v = whole if name == "whole frame" else None
            elif name == "whole frame":
                v = whole
            elif name == "rest":
                v = whole - sum(mid(w, k) for k in names)
            else:
                v = mid(w, name)
            cells.append("" if v is None else number(v))
        rows.append(f"| {name} | " + " | ".join(cells) + " |")
    return "\n".join(rows)


def busy(name):
    """Whether a sampled function is doing something, not waiting for something to do."""
    return not re.match(r"(__psynch_|__ulock_wait|__workq_kernreturn|mach_msg|semaphore_wait|__semwait|kevent|poll$|__select|__wait4|read$|start_wqthread|__sigsuspend)", name)


def sampled(text):
    """(samples at work, {function: self}, {function: with what it calls}) of a `sample` report."""
    nodes, stack, inside = [], [], False
    for line in text.splitlines():
        if line.startswith("Call graph:"):
            inside = True
            continue
        m = re.match(r"([ +!:|]*)(\d+) (.*)$", line) if inside else None
        if inside and not m:
            break
        if not m:
            continue
        depth, count, rest = len(m[1]), int(m[2]), m[3]
        name = re.sub(r"::h[0-9a-f]{16}$", "", rest.split("  (in ")[0].strip())
        while stack and stack[-1][0] >= depth:
            stack.pop()
        node = {"name": name, "count": count, "below": 0, "above": {n["name"] for _, n in stack}, "thread": not stack}
        if stack:
            stack[-1][1]["below"] += count
        stack.append((depth, node))
        nodes.append(node)
    self_, total, work = {}, {}, 0
    for n in nodes:
        if n["thread"]:
            continue
        own = n["count"] - n["below"]
        if own > 0 and busy(n["name"]):
            self_[n["name"]] = self_.get(n["name"], 0) + own
            work += own
            for name in {n["name"], *n["above"]}:
                total[name] = total.get(name, 0) + own
    return work, self_, total


def profile_table(text, top=15):
    work, self_, total = sampled(text)
    if not work:
        return "The profile holds no samples at work."
    ours = {k: v for k, v in total.items() if re.search(r"coppercraft|solidcraft|solidcore|^<?cc_", k)}
    if not ours:
        return f"{work} samples at work, but no CopperCraft names: build with CARGO_PROFILE_RELEASE_STRIP=false."
    out = [f"{work} samples at work, about 1 ms each, all threads; waiting is left out."]
    for title, found in (("Time in the function itself", self_), ("Our functions, with all they call", ours)):
        out += ["", f"| {title} | Share |", "|---|---:|"]
        out += [f"| `{k[:110].replace('|', '/')}` | {v / work:.0%} |" for k, v in sorted(found.items(), key=lambda kv: -kv[1])[:top]]
    return "\n".join(out)


def find_board(name):
    """The project file of a public board, by release_check's short name or its folder in the cache."""
    if name in rc.BOARDS:
        return rc.source(name)
    found = sorted((rc.CACHE / name).rglob("*.PrjPcb"))
    if not found:
        sys.exit(f"No board {name} in {rc.CACHE}. Fetch it with scripts/bench/fetch.sh {name}")
    return found[0]


def component_near_middle(prj):
    """A part near the middle of the board, in mils: what the drag's picture drags."""
    at = []
    for f in Path(prj).parent.glob("*.ccpcb"):
        for line in f.read_text().splitlines()[1:]:
            o = json.loads(line)
            c = o.get("component")
            if c:
                p = c["placement"]["at"]
                at.append((p["x"] / rc.NM_PER_MIL, p["y"] / rc.NM_PER_MIL))
    if not at:
        sys.exit("No part found to drag for the picture: give --at x,y in mils")
    mx, my = (min(a[i] for a in at) / 2 + max(a[i] for a in at) / 2 for i in (0, 1))
    x, y = min(at, key=lambda a: (a[0] - mx) ** 2 + (a[1] - my) ** 2)
    return f"{x:.0f},{y:.0f}"


class Action:
    """One action on one board: how a build does it, is profiled doing it, and shows its result."""

    def __init__(self, a, prj, work):
        self.a, self.prj, self.work, self.n = a, prj, work, 0

    def env(self):
        more = {}
        if self.a.doc is not None:
            more["DOC"] = self.a.doc
        if self.a.at:
            more["FPS_AT"] = self.a.at
        if self.a.window:
            more["WINDOW"] = self.a.window
        clicks = [self.a.steps] if self.a.steps and self.a.action != "steps" else []
        if self.a.zoom:
            clicks.append(f"view:{self.a.at},{self.a.zoom}")
        if MOVES.get(self.a.action):
            clicks += [f"cmd:{MOVES[self.a.action]}", self.a.at]
        if clicks:
            more["CLICKS"] = ";".join(clicks)
        return more

    def doc(self):
        """The tab a shot run opens: the one asked for, else the board, which comes after the sheets."""
        return self.a.doc if self.a.doc is not None else len(sch_bench.sheets(self.prj))

    def mode(self):
        return {"click": "select", "open": "pan", **dict.fromkeys(MOVES, "move")}.get(self.a.action, self.a.action)

    def commands(self, build):
        if self.a.action == "script":
            return json.loads(Path(self.a.script).read_text())
        if self.a.action == "repour":
            return [{"command": "pcb.pour.repour", "params": {}}]
        if self.a.action == "drc":
            return [{"command": "pcb.drc", "params": {}}]
        at = [f"{v}mil" for v in (self.a.at or component_near_middle(self.prj)).split(",")]
        return [{"command": "pcb.place.via", "params": {"board": 0, "at": at, "diameter": "0.6mm", "hole": "0.3mm", "net": ""}}]

    def cli(self, build, steps, extra=()):
        """Run command steps under /usr/bin/time: ({step: ms}, stderr, stdout)."""
        path = self.work / "script.json"
        path.write_text(json.dumps([*steps, *extra]))
        p = subprocess.run([*bench.TIME, build.cli, "run", str(path), "--open", str(self.prj), "--timing"], capture_output=True, text=True, env=build.env(), timeout=900)
        ms = {int(m[2]): float(m[1]) for m in re.finditer(r"^timing ([\d.]+) step (\d+) ", p.stderr, re.M)}
        # A check that found something ends with an error status; a step that did not run is the failure.
        if len(ms) < len(steps) + len(extra):
            sys.exit(f"{build.given.name}: the script did not finish\n" + "\n".join(p.stderr.splitlines()[:8]))
        return ms, p.stderr, p.stdout

    def measure(self, build):
        """One round: ({metric: value}, {stage: mean ms}, mean frame ms)."""
        a, out, stages, mean = self.a, {}, {}, 0.0
        if a.action in FRAMES:
            base = rc.fps(build, self.prj, self.mode(), 2, **self.env())
            full = rc.fps(build, self.prj, self.mode(), a.frames, **self.env())
            per = a.frames - 2
            out = {"frame median ms": full["frame"]["p50"], "frame p95 ms": full["frame"]["p95"], "longest frame ms": full["frame"]["max"]}
            if "op" in full:
                out[f"{a.action} step median ms"] = full["op"]["p50"]
            if "canvas" in full:
                out["canvas median ms"] = full["canvas"]["p50"]
            out["CPU per frame ms"] = (full["cpu"] - base["cpu"]) * 1e3 / per
            out["instructions per frame M"] = (full["instructions"] - base["instructions"]) / 1e6 / per
            out["peak memory MB"] = full["peak"]
            stages, mean = full["stages"], full["frame"]["mean"]
        elif a.action == "open":
            r = rc.fps(build, self.prj, "pan", 2, **self.env())
            out = {"open ms": r["opened"], "CPU s": r["cpu"], "instructions G": r["instructions"] / 1e9, "peak memory MB": r["peak"]}
        elif a.action == "steps":
            self.n += 1
            lines = build.run(self.prj, SHOT=self.work / "steps.png", SLOW_FRAME_MS=1, CLICKS=a.steps, DOC=self.doc())
            text = "\n".join(s for _, s in lines)
            done, gaps = rc.played([s for _, s in lines])
            if not done:
                sys.exit(f"{build.given.name}: no step was played\n{text[-600:]}")
            ends = [d[0] for d in done[1:]] + [max(gaps, default=0)]
            for i, ((frame, step, _), end) in enumerate(zip(done, ends), 1):
                # A frame's gap is the work of the frame before it, so a step owns the gaps up to the next one.
                out[f"step {i} {step[:40]}: longest ms"] = max((gaps.get(f, 0.0) for f in range(frame + 1, end + 1)), default=0.0)
            cost = bench.counters(text)
            out.update({"CPU s, whole run": cost["cpu"], "instructions G, whole run": cost["instructions"] / 1e9, "peak memory MB": bench.usage(text)[1]})
        else:
            steps = self.commands(build)
            empty, ran = self.cli(build, []), self.cli(build, steps)
            costs = [bench.counters(r[1]) for r in (empty, ran)]
            out = {"action ms": sum(ran[0].values())}
            if len(steps) > 1:
                out.update({f"step {i} {s['command']} ms": ran[0][i] for i, s in enumerate(steps, 1)})
            out["CPU ms"] = (costs[1]["cpu"] - costs[0]["cpu"]) * 1e3
            out["instructions M"] = (costs[1]["instructions"] - costs[0]["instructions"]) / 1e6
            out["peak memory MB"] = bench.usage(ran[1])[1]
        return out, stages, mean

    def profile(self, build, took):
        """Sample the build doing the action, for `took` seconds: the text of the sample report."""
        a, report = self.a, self.work / "sample.txt"
        env, seconds, wait = self.env(), a.seconds, 0.0
        if a.action in FRAMES:
            opened = rc.fps(build, self.prj, self.mode(), 2, **env)["opened"] / 1e3
            frames = max(a.frames, int((seconds + 5) * 1000 / max(took, 1)))
            cmd, env, wait = [build.app, str(self.prj)], {**env, "FPS": frames, "FPS_MODE": self.mode()}, opened + 1.0
        elif a.action in ("open", "steps"):
            cmd, env = [build.app, str(self.prj)], {**env, "DOC": self.doc(), "SHOT": self.work / "profile.png", **({"CLICKS": a.steps} if a.steps else {})}
        else:
            path = self.work / "profile.json"
            path.write_text(json.dumps(self.commands(build) * 3))
            cmd = [build.cli, "run", str(path), "--open", str(self.prj)]
        p = subprocess.Popen(cmd, env=build.env(**env), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            time.sleep(wait)
            subprocess.run(["sample", str(p.pid), str(seconds), "-mayDie", "-file", str(report)], capture_output=True, timeout=seconds + 120)
        finally:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
            p.wait()
        if not report.exists():
            sys.exit("`sample` wrote nothing: the run ended before it could be looked at")
        return report.read_text(errors="replace")

    def result(self, build, out):
        """Do the action and keep what it made in `out`: a picture, or violations, Gerbers and files."""
        a = self.a
        out.mkdir(parents=True)
        shot = lambda name, **env: build.run(self.prj, SHOT=out / name, DOC=self.doc(), **env)
        if a.action == "drag":
            x, y = (a.at or component_near_middle(self.prj)).split(",")
            shot("held.png", CLICKS=f"hold:{x},{y}>{float(x) + 500:.0f},{y}")
            shot("still.png")
            if (out / "held.png").read_bytes() == (out / "still.png").read_bytes():
                sys.exit(f"The picture's drag at {x},{y} moved nothing: give --at x,y on something")
        elif a.action in FRAMES:
            rc.fps(build, self.prj, self.mode(), a.frames, SHOT=out / "end.png", **self.env())
        elif a.action == "open":
            shot("opened.png")
        elif a.action == "steps":
            shot("end.png", CLICKS=a.steps)
        else:
            # Gerbers are refused while a pour is out of date, as after placing a via.
            checks = [("pcb.drc", {}), ("pcb.pour.repour", {}), ("export.gerbers", {"dir": str(out / "gerbers")}), ("project.save", {"path": str(out / "saved"), "overwrite": True})]
            stdout = self.cli(build, self.commands(build), [{"command": c, "params": p} for c, p in checks])[2]
            (out / "results.json").write_text(stdout)
        return files(out)


def files(out):
    """{name: bytes} of what a run made, without what differs by the clock or the folder."""
    return {str(f.relative_to(out)): STAMP.sub(b"", f.read_bytes().replace(str(out).encode(), b"OUT")) for f in sorted(out.rglob("*")) if f.is_file()}


def differing(a, b):
    return sorted(k for k in {*a, *b} if a.get(k) != b.get(k))


def judge_same(make):
    """(whether the results differ, what to say). `make(build)` does one run and returns its files."""
    old = [make("old"), make("old")]
    new = [make("new")]
    wobble = differing(*old)
    if not wobble:
        other = differing(old[0], new[0])
        if not other:
            return False, f"Same result: the old build gave the same {len(old[0])} file(s) twice, and the new build gives them too."
        return True, f"DIFFERENT result: the old build repeats itself, and the new build differs in {', '.join(other[:8])}."
    old += [make("old") for _ in range(3)]
    new += [make("new") for _ in range(2)]
    matched = sum(any(not differing(n, o) for o in old) for n in new)
    said = f"The old build is not repeatable ({', '.join(wobble[:8])} changes between its own runs). "
    if matched == len(new):
        return False, said + f"Each of {len(new)} runs of the new build equals one of {len(old)} runs of the old."
    return True, said + f"Only {matched} of {len(new)} runs of the new build equal a run of the old: look at them (--keep)."


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("action", choices=ACTIONS)
    ap.add_argument("--new", "--build", required=True, help="the build to measure")
    ap.add_argument("--old", help="the build to compare it with")
    ap.add_argument("--board", default="dense", help="dense (LimeSDR-PCIe, the default), large (AFC v3.1) or a folder in the benchmark cache")
    ap.add_argument("--rounds", type=int, default=5, help="runs of each build (default 5; 3 is the fewest that can show a difference)")
    ap.add_argument("--frames", type=int, default=30, help="frames to time (give zoom 121: 60 in and 60 out)")
    ap.add_argument("--at", help="x,y in mils: what drag drags, what zoom ends at, where route and via start")
    ap.add_argument("--zoom", type=float, help="look at --at this close first, in pixels per mil: 1 shows a few parts")
    ap.add_argument("--window", default="1600x1000", help="the size of the window in points; the pixels are twice that on a Retina screen")
    ap.add_argument("--doc", type=int, help="the tab to time, 0 the first sheet (default: the board)")
    ap.add_argument("--steps", help="COPPERCRAFT_CLICKS steps: what `steps` times, or what sets up drag, click or pan")
    ap.add_argument("--script", help="the command script `script` times")
    ap.add_argument("--profile", action="store_true", help="also sample the new build and list its top functions")
    ap.add_argument("--seconds", type=int, default=8, help="how long the profile samples")
    ap.add_argument("--no-same", action="store_true", help="do not compare the two builds' results")
    ap.add_argument("--keep", help="a folder to keep the results, and the profile, in")
    ap.add_argument("--out", help="also write the report to this file")
    a = ap.parse_args()
    if not bench.MAC:
        sys.exit("perf.py runs on a Mac: it reads instructions from /usr/bin/time -l and profiles with sample")
    if a.action == "steps" and not a.steps:
        ap.error("steps needs --steps")
    if a.action == "script" and not a.script:
        ap.error("script needs --script")
    if a.action == "drag" and a.doc is not None and not a.at:
        ap.error("drag on a sheet needs --at x,y on a part")
    if (a.action in ("route", "pair") or a.zoom) and not a.at:
        ap.error("route, pair and --zoom need --at x,y: for a route, a pad to start from")
    if a.frames < 3:
        ap.error("--frames: give 3 or more, 2 of them are the run that is taken off")
    began, load = time.monotonic(), os.getloadavg()[0]
    say = lambda s: print(f"{time.monotonic() - began:4.0f} s  {s}", file=sys.stderr, flush=True)
    keep = Path(a.keep).resolve() if a.keep else None
    with tempfile.TemporaryDirectory(prefix="ccperf-") as t:
        work = Path(t)
        given = {"old": a.old, "new": a.new} if a.old else {"new": a.new}
        builds = {w: rc.Build(b, work / w) for w, b in given.items()}
        # Both builds open the same files, written by the first so that it can read them.
        first = next(iter(builds.values()))
        ok, _, _, out = bench.timed([first.cli, "convert", str(find_board(a.board)), str(work / "board")])
        if not ok:
            sys.exit(f"{first.given}: could not convert the board")
        sch_bench.CLI = first.cli
        action = Action(a, Path(out.strip().splitlines()[-1]), work)
        runs, stages, means, loads = ({w: [] for w in builds} for _ in range(4))
        for n in range(a.rounds):
            for w in list(builds)[::-1 if n % 2 else 1]:
                loads[w].append(os.getloadavg()[0])
                say(f"round {n + 1} of {a.rounds}: {w}, load {loads[w][-1]:.0f}")
                metrics, stage, mean = action.measure(builds[w])
                runs[w].append(metrics)
                stages[w].append(stage)
                means[w].append(mean)
        board = a.board if a.board not in rc.BOARDS else rc.BOARDS[a.board].split("/")[0]
        text = [f"## {a.action} on {board}", "",
                ", ".join(f"{w}: {Path(b).expanduser().resolve()}" for w, b in given.items()) + f". {a.rounds} runs each, in turn. "
                f"Load {load:.0f} at the start, {min(map(min, loads.values())):.0f} to {max(map(max, loads.values())):.0f} during the runs.",
                "", table(runs)]
        if a.old:
            told = [f"{m}: {verdict([r[m] for r in runs['old']], [r[m] for r in runs['new']], m)}" for m in runs["new"][0]
                    if ("instructions" in m or "CPU" in m or m in ("frame median ms", "action ms", "open ms")) and m in runs["old"][0]]
            real = [s for s in told if not s.endswith(("noise", "too few runs"))]
            text += ["", "**" + ("Difference: " + "; ".join(real) if real else "No difference beyond the noise.") + "**"]
        if a.action in FRAMES:
            text += ["", stage_table(stages, means)]
        if a.profile:
            say("profiling the new build")
            took = statistics.median([r.get("frame median ms", 0) for r in runs["new"]])
            sample = action.profile(builds["new"], took)
            if keep:
                keep.mkdir(parents=True, exist_ok=True)
                (keep / "sample.txt").write_text(sample)
            text += ["", profile_table(sample)]
        differs = False
        if a.old and not a.no_same:
            say("comparing results")
            made = []

            def make(w):
                made.append(w)
                return action.result(builds[w], work / "results" / f"{len(made)}-{w}")

            differs, said = judge_same(make)
            text += ["", said]
            if keep:
                shutil.copytree(work / "results", keep / "results", dirs_exist_ok=True)
    report = "\n".join(text)
    print(report)
    if a.out:
        Path(a.out).write_text(report + "\n")
    say("done")
    sys.exit(1 if differs else 0)


if __name__ == "__main__":
    main()
