"""Time CopperCraft on large designs: open, netlist, ERC, DRC, PDF and Gerbers, plus long edit scripts.

    python3 scripts/bench/bench.py --cli target/release/coppercraft-cli [--edits] [project.PrjPcb|project.ccprj ...]

Each phase runs in its own coppercraft-cli process under /usr/bin/time, so the table shows wall time and
peak memory per phase. An Altium project is converted first (that row is the import). `--edits` also
builds the synthetic schematic from gen_schematic.py at three sizes and runs it as one script, which
shows how the cost of an edit (undo snapshot included) grows with the design.

The benchmark projects are open hardware fetched outside the repo; see docs/benchmarks.md for the
list, pinned commits and licences. Output is a markdown table on stdout."""
import argparse, json, os, platform, re, signal, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

LIMIT = 300  # seconds a phase may take before it is reported as a timeout

MAC = platform.system() == "Darwin"
TIME = ["/usr/bin/time", "-l" if MAC else "-v"]

def usage(err):
    """The seconds and the peak MB that /usr/bin/time wrote to a command's stderr."""
    if MAC:
        secs = float(re.search(r"([\d.]+) real", err).group(1))
        mb = int(re.search(r"(\d+)\s+maximum resident set size", err).group(1)) / 1e6
    else:
        m = re.search(r"Elapsed \(wall clock\) time.*: (?:(\d+):)?(\d+):([\d.]+)", err)
        secs = int(m.group(1) or 0) * 3600 + int(m.group(2)) * 60 + float(m.group(3))
        mb = int(re.search(r"Maximum resident set size \(kbytes\): (\d+)", err).group(1)) / 1e3
    return secs, mb

def counters(err):
    """The CPU seconds and the instructions retired (macOS only) that /usr/bin/time -l wrote."""
    cpu = re.search(r"([\d.]+) user\s+([\d.]+) sys", err)
    done = re.search(r"(\d+)\s+instructions retired", err)
    return {"cpu": float(cpu[1]) + float(cpu[2]) if cpu else 0.0, "instructions": int(done[1]) if done else 0}

def timed(cmd):
    """Run cmd under /usr/bin/time; return (ok, seconds, peak MB, stdout); ok is None on a timeout."""
    full = [*TIME, *cmd]
    # Its own process group, so a timeout kills time and the command it runs, not just time.
    p = subprocess.Popen(full, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        out, err = p.communicate(timeout=LIMIT)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.communicate()  # reap it and close the pipes
        return None, float(LIMIT), 0.0, ""
    secs, mb = usage(err)
    return p.returncode == 0, secs, mb, out

def findings(out):
    """ERC and DRC counts from the command's JSON result, whatever the CLI's exit status was."""
    count = re.search(r'"count"\s*:\s*(\d+)', out)
    errors = re.search(r'"errors"\s*:\s*(\d+)', out)
    return f"{count.group(1)} ({errors.group(1) if errors else '?'} errors)" if count else ""

def row(name, phase, r, base=None, counts=False):
    ok, secs, mb, out = r
    net = f"{secs - base:.2f}" if base is not None and ok is not None else ""
    found = findings(out) if counts else ""
    # A check that ran and reported problems is a result, not a failure: the counts say what it found.
    result = {True: "ok", False: "ran, problems" if found else "FAILED", None: f"over {LIMIT} s"}[ok]
    print(f"| {name} | {phase} | {result} | {found} | {secs:.2f} | {net} | {mb:.0f} |", flush=True)

def project(cli, src, work):
    name = Path(src).stem
    if src.lower().endswith(".prjpcb"):
        out = work / name
        r = timed([cli, "convert", src, str(out), "--overwrite"])
        row(name, "import Altium + save", r)
        if not r[0]:
            return
        prj = r[3].strip().splitlines()[-1]
    else:
        prj = src
    do = lambda cmd, params="{}": timed([cli, "do", cmd, params, "--open", prj])
    base = do("sch.erc.options")
    row(name, "open", base)
    b = base[1]
    pdf = str(work / f"{name}.pdf")
    for phase, cmd, params in [
        ("netlist", "design.netlist", "{}"),
        ("ERC", "sch.erc", "{}"),
        ("schematic PDF", "export.pdf.schematic", json.dumps({"path": pdf})),
        ("DRC, board 0", "pcb.drc", "{}"),
        ("Gerbers, board 0", "export.gerbers", json.dumps({"dir": str(work / f"{name}-gerbers")})),
    ]:
        row(name, phase, do(cmd, params), b, counts=phase.startswith(("ERC", "DRC")))

def edits(cli, work):
    for sheets in (1, 2, 4, 8, 16):
        script = work / f"edits-{sheets}.json"
        n = subprocess.run([sys.executable, "-I", str(HERE / "gen_schematic.py"), str(sheets), "60", "240", str(script)],
                           capture_output=True, text=True, check=True).stdout.split()[0]
        row(f"synthetic {sheets} sheets", f"{n} edit steps", timed([cli, "run", str(script)]))

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", default="target/release/coppercraft-cli")
    ap.add_argument("--edits", action="store_true")
    ap.add_argument("projects", nargs="*")
    a = ap.parse_args()
    print("| design | phase | result | findings | wall s | minus open s | peak MB |\n|---|---|---|---|---|---|---|")
    with tempfile.TemporaryDirectory(prefix="ccbench-") as t:
        work = Path(t)
        for p in a.projects:
            project(a.cli, p, work)
        if a.edits:
            edits(a.cli, work)

if __name__ == "__main__":
    main()
