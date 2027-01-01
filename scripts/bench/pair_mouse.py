#!/usr/bin/env python3
"""Do the same mouse jobs on examples/pair-test and print one row of results for each.

    python3 scripts/bench/pair_mouse.py <coppercraft> <coppercraft-cli> [--only NAME]... [--keep DIR]

The app runs headless (a hidden window, its own HOME, no prompts), once per job, on a fresh copy
of the board. "wait" is the time the window was busy over all the job's steps and "worst" the
longest single step, from COPPERCRAFT_SLOW_FRAME_MS. "joined", "new faults" and "skew" are read
from the saved board with pcb.drc and design.check. Compare runs from the same computer only."""
import argparse, collections, json, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "..", "..", "examples", "pair-test", "design.json")

# Points are mm on the board. A step is ("click", x, y), ("move", x, y) or ("key", "k:+").
def click(x, y):
    return ("click", x, y)

def move(x, y):
    return ("move", x, y)

def route(start, end):
    """Start a pair, steer to the far end, finish."""
    return [click(*start), move((start[0] + end[0]) / 2, (start[1] + end[1]) / 2), move(*end), click(*end)]

def tune(x0, x1, y):
    """Start a tuning pattern on a straight track, drag along it, finish."""
    return [click(x0, y), move((x0 + x1) / 2, y), move(x1, y), click(x1, y)]

# name, tool keys, pairs, nets that each gain one connection (None: every connection of the pairs), steps
JOBS = [
    ("hub-up", "P,I", ["UP_D"], 1, route((40.5, 30.815), (46.05, 39.845))),
    ("hub-dn1", "P,I", ["DN1_D"], 1, route((37.185, 29.5), (16.655, 45.55))),
    ("turned-90", "P,I", ["TURN"], None, route((72, 51.4), (86, 46))),
    ("swapped", "P,I", ["SWAP"], None, route((72, 44.8), (86, 40))),
    ("bga-4-pairs", "P,I", ["C2", "C1", "C3", "C0"], None,
     [click(75.2, 24), move(77.5, 22.5), click(77.5, 22.5), move(92, 22.5), click(92, 22.5)]  # a corner to get clear of the balls
     + route((76, 25.6), (92, 24)) + route((76, 28), (92, 25.5)) + route((75.2, 28), (92, 26.5))),
    ("via-pair", "P,I", ["VIA"], None,
     [click(72, 16.4), move(84, 16), ("key", "k:+"), click(84, 16), move(94, 16.4), click(94, 16.4)]),
    ("from-vias", "P,I", ["VS"], None, route((72, 12.4), (94, 12.4))),
    ("long", "P,I", ["LONG"], None, route((72, 5.4), (136, 5.4))),
    ("series", "P,I", ["SER", "SER_OUT"], None, route((106, 50.4), (116, 50.4)) + route((117.6, 50.4), (134, 50.4))),
    ("ground-gap", "P,I", ["GAP"], None, route((106, 42.4), (136, 42.4))),
    ("half-rule-gap", "P,I", ["HALF"], None, route((120, 36.254), (136, 36.4))),
    ("half-6mil-gap", "P,I", ["NARROW"], None, route((120, 31.678), (136, 31.9))),
    ("match-m2", "T,I", ["M2"], None, tune(108, 134, 18.684)),
    ("skew", "T,R", ["SK"], None, tune(108, 134, 9.684)),
]

def cli_json(cli, command, project):
    out = subprocess.run([cli, "do", command, '{"board":0,"limit":0}', "--open", project], capture_output=True, text=True).stdout
    return json.loads(out[out.index("{"):])

def unrouted(drc):
    """Missing connections per net."""
    return collections.Counter(m for v in drc["violations"] if v["kind"] == "unrouted" for m in re.findall(r"net (\S+):", v["message"]))

def faults(drc):
    return collections.Counter((v["kind"], v["message"]) for v in drc["violations"] if v["kind"] != "unrouted")

def mils(mm):
    return round(mm / 0.0254, 1)

def click_steps(steps, save):
    points = [s[1:] for s in steps if s[0] != "key"]
    xs, ys = [mils(x) for x, _ in points], [mils(y) for _, y in points]
    zoom = min(2.5, 1400 / max(max(xs) - min(xs), 1.6 * (max(ys) - min(ys)), 200))
    out = [f"view:{(max(xs) + min(xs)) / 2:.0f},{(max(ys) + min(ys)) / 2:.0f},{zoom:.2f}"]
    for s in steps:
        out.append(s[1] if s[0] == "key" else ("@" if s[0] == "move" else "") + f"{mils(s[1])},{mils(s[2])}")
    # A key nothing is bound to, so every step gets a frame of its own.
    return ";".join(p for step in out for p in (step, "press:F20")) + f";save:{save}"

def waits(log):
    """How long each step held the window, in ms, from the shot run's named steps and frames."""
    events = []
    for line in log.splitlines():
        m = re.match(r"COPPERCRAFT_SHOT: frame \d+ (runs step (.*)|came .*), ([\d.]+) s into the run$", line)
        if m:
            events.append((m.group(2), float(m.group(3))))
    own = []
    for i, (step, at) in enumerate(events):
        if step is None or step.startswith(("view:", "save:", "press:")):
            continue
        # Up to the next step that does something: the frames that draw this one are part of it.
        until = next((t for s, t in events[i + 1:] if s is not None and not s.startswith("press:")), events[-1][1])
        own.append((until - at) * 1000)
    return own

def run(app, cli, base, work, base_drc, job):
    name, keys, pairs, gains, steps = job
    folder = os.path.join(work, name)
    shutil.copytree(base, os.path.join(folder, "pair-test"))
    os.makedirs(os.path.join(folder, "home"))
    saved = os.path.join(folder, "pair-test", "pair-test.ccprj")
    env = dict(os.environ, HOME=os.path.join(folder, "home"), COPPERCRAFT_NO_PROMPT="1", COPPERCRAFT_DOC="1",
               COPPERCRAFT_SHOT=os.path.join(folder, "after.png"), COPPERCRAFT_KEYS=keys,
               COPPERCRAFT_CLICKS=click_steps(steps, saved), COPPERCRAFT_SLOW_FRAME_MS="1", COPPERCRAFT_SHOT_DEADLINE="120")
    done = subprocess.run([app, os.path.join(folder, "pair-test", "Pair Test.ccpcb")], env=env, capture_output=True, text=True, timeout=300)
    with open(os.path.join(folder, "app.log"), "w") as f:
        f.write(done.stderr)
    if done.returncode:
        return [name, "app failed: " + done.stderr.strip().splitlines()[-1]]
    # New vias leave the planes out of date, which would read as shorts.
    subprocess.run([cli, "do", "pcb.pour.repour", '{"board":0}', "--open", saved, "--save", saved, "--overwrite"], capture_output=True, check=True)
    drc, check = cli_json(cli, "pcb.drc", saved), cli_json(cli, "design.check", saved)
    nets = [f"{p}{'' if p.endswith('_D') else '_'}{leg}" for p in pairs for leg in (("+", "-") if p.endswith("_D") else "PN")]
    before, after = unrouted(base_drc), unrouted(drc)
    joined = [n for n in nets if before[n] - after[n] >= (gains or before[n])]
    new = faults(drc) - faults(base_drc)
    kinds = collections.Counter()
    for (kind, _), n in new.items():
        kinds[kind] += n
    skews = {d["pair"]: d["mismatch"] / 1e6 for d in check["diff_pairs"]}
    skew = " ".join(f"{skews[p]:.2f}" for p in pairs if p in skews) or "-"
    # A tuning job joins nothing: say what is still short of its rule instead.
    if keys.startswith("T"):
        short = [re.search(r"([\d.]+) mm shorter", m) for k, m in faults(drc) if k == "matched_length" and any(n in m.split(" is ")[0] for n in nets)]
        result = f"short {max(float(s.group(1)) for s in short if s):.2f} mm" if any(short) else "in tolerance"
    else:
        result = f"{len(joined) // 2}/{len(pairs)}"
    own = waits(done.stderr)
    return [name, result, ", ".join(f"{n} {k}" for k, n in sorted(kinds.items())) or "none", skew,
            str(sum(s[0] == "click" for s in steps)), f"{sum(own):.0f}", f"{max(own, default=0):.0f}"]

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("app")
    ap.add_argument("cli")
    ap.add_argument("--only", action="append", help="run this job only (may be given again)")
    ap.add_argument("--keep", help="a folder to leave the saved boards, logs and screenshots in")
    a = ap.parse_args()
    jobs = [j for j in JOBS if not a.only or j[0] in a.only]
    if not jobs:
        sys.exit("no such job; the jobs are: " + ", ".join(j[0] for j in JOBS))
    app, cli = os.path.abspath(a.app), os.path.abspath(a.cli)
    with tempfile.TemporaryDirectory() as temp:
        work = os.path.abspath(a.keep) if a.keep else temp
        build = os.path.join(work, "board")
        os.makedirs(build)
        subprocess.run([cli, "run", os.path.abspath(SCRIPT)], cwd=build, check=True, capture_output=True,
                       env=dict(os.environ, HOME=build))
        base = os.path.join(build, "pair-test")
        base_drc = cli_json(cli, "pcb.drc", os.path.join(base, "pair-test.ccprj"))
        rows = [["job", "joined", "new faults", "skew mm", "clicks", "wait ms", "worst ms"]]
        for job in jobs:
            rows.append(run(app, cli, base, work, base_drc, job))
            print(".", end="", file=sys.stderr, flush=True)
    print(file=sys.stderr)
    for i, row in enumerate(rows):
        print("| " + " | ".join(row + [""] * (7 - len(row))) + " |")
        if i == 0:
            print("|" + " --- |" * 7)

if __name__ == "__main__":
    main()
