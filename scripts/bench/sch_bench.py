"""Time the schematic editor on large designs: open, save, compile, ERC and common edits on the densest sheet.

    python3 scripts/bench/sch_bench.py --cli target/release/coppercraft-cli [--repeat 5] project.ccprj ...

Give converted projects (`coppercraft-cli convert x.PrjPcb out/` first; bench.py times the import).
For each project the script picks the sheet with the most items and writes one command script that:
compiles and checks the design, selects the part with the most pins, drags it (wires follow) and
undoes and redoes the drags, places wires, selects everything on the sheet, runs Find Similar on a
net label, selects a wire's connection, and saves. It runs that script under `coppercraft-cli run
--timing` `--repeat` times, each in a new process, and prints the median time of each step kind
(the first run included, so a cold start shows in the max). Output is a markdown table on stdout.

The benchmark projects are open hardware fetched outside the repo; see docs/benchmarks.md."""
import argparse, bench, json, re, statistics, subprocess, tempfile
from collections import defaultdict
from pathlib import Path


def sheets(prj):
    """The project's sheets as (index, name, items) in the order the project opens them."""
    out = subprocess.run([CLI, "do", "project.summary", "--open", str(prj)], capture_output=True, text=True, check=True).stdout
    return [(i, s["name"], s["items"]) for i, s in enumerate(json.loads(out)["sheets"])]


def items(prj, name):
    """The top-level objects of a sheet's .ccsch file."""
    f = Path(prj).parent / f"{name}.ccsch"
    return [json.loads(line)["item"] for line in f.read_text().splitlines()[1:] if '"item"' in line[:10]]


def pins(c):
    """The pins a part shows (a multi-part symbol shows only its own part's pins)."""
    return [q for q in c["symbol"].get("pins", []) if q.get("part", 0) in (0, c.get("part", 0))]


def script(index, objs, save_to):
    sel = lambda i: {"id": i, "in": "sheet", "sheet": index}
    big = max((o for o in objs if o["kind"]["type"] == "component"), key=lambda o: len(pins(o["kind"])))
    label = next((o for o in objs if o["kind"]["type"] == "net_label"), None)
    wire = next((o for o in objs if o["kind"]["type"] == "wire"), None)
    steps = [("compile", "design.netlist", {}), ("compile again", "design.netlist", {}), ("ERC", "sch.erc", {})]
    steps.append(("select one", "edit.select", {"items": [sel(big["id"])]}))
    steps += [("drag part, wires follow", "sch.drag", {"dx": "100mil", "dy": 0})] * 5
    steps += [("undo", "edit.undo", {})] * 5 + [("redo", "edit.redo", {})] * 5
    for k in range(5):
        y = f"{200 + 100 * k}mil"
        steps.append(("place wire", "sch.place.wire", {"points": [["200mil", y], ["600mil", y]], "sheet": index}))
    steps.append(("select all", "edit.select", {"items": [sel(o["id"]) for o in objs]}))
    if label:
        steps.append(("select one", "edit.select", {"items": [sel(label["id"])]}))
        steps.append(("find similar", "edit.find_similar", {"same": ["kind"], "select": True}))
    if wire:
        steps.append(("select connection", "edit.select.connection", {"item": sel(wire["id"]), "sheet": index}))
    steps.append(("compile after edits", "design.netlist", {}))
    steps.append(("save", "project.save", {"path": str(save_to), "overwrite": True}))
    return [(name, {"command": c, "params": p}) for name, c, p in steps]


def run(prj, steps, repeat, work):
    path = work / "script.json"
    path.write_text(json.dumps([s for _, s in steps]))
    times = defaultdict(list)
    for _ in range(repeat):
        p = subprocess.run(["nice", *bench.TIME, CLI, "run", str(path), "--open", str(prj), "--timing"], capture_output=True, text=True)
        if p.returncode:
            raise SystemExit(f"{prj}: " + next((l for l in p.stderr.splitlines() if l.startswith("error")), p.stderr))
        times["peak MB"].append(bench.usage(p.stderr)[1])
        for line in p.stderr.splitlines():
            m = re.match(r"timing ([\d.]+) (?:step (\d+) .*|(open))$", line)
            if m:
                name = "open" if m.group(3) else steps[int(m.group(2)) - 1][0]
                times[name].append(float(m.group(1)))
    return times


def main():
    global CLI
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", default="target/release/coppercraft-cli")
    ap.add_argument("--repeat", type=int, default=5)
    ap.add_argument("projects", nargs="+")
    a = ap.parse_args()
    CLI = a.cli
    print("| design | sheet (items) | step | median ms | max ms |\n|---|---|---|---|---|")
    with tempfile.TemporaryDirectory(prefix="ccschbench-") as t:
        work = Path(t)
        for prj in a.projects:
            index, name, n = max(sheets(prj), key=lambda s: s[2])
            steps = script(index, items(prj, name), work / "saved")
            for step, v in run(prj, steps, a.repeat, work).items():
                # Per run, the steps of one kind are summed for the median over runs: a row is one
                # step's time when the kind runs once, else the kind's per-step mean.
                per = len(v) // a.repeat or 1
                runs = [sum(v[r * per:(r + 1) * per]) / per for r in range(a.repeat)] if step != "peak MB" else v
                print(f"| {Path(prj).stem} | {name} ({n}) | {step} | {statistics.median(runs):.2f} | {max(v):.2f} |", flush=True)


CLI = ""
if __name__ == "__main__":
    main()
