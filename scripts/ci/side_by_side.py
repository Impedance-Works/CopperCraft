#!/usr/bin/env python3
"""side_by_side.py [--at-once N] <arguments of cargo test> [-- <options of the test programs>]

Runs the same tests as cargo test, but several test programs at once. cargo builds them and says how it would start
each one; this starts them the same way, and prints what a program said in one piece when it ends. When none has ended
for five minutes it names those still running, and again every five minutes. The tests in ALONE run one program at a
time after the others. Each program has a temporary folder of its own. Nothing is tried again: a program that fails,
crashes or stops without a result makes this fail. The options of the programs may be things like --show-output, but
not the names of tests."""
import json, os, re, shutil, signal, subprocess, sys, tempfile, time
from collections import namedtuple
from pathlib import Path

# The tests that hold a time limit themselves, or open a window, by the source file of their program. None is all of
# them. A name that is not there any more is an error, so none of these can slip back in with the others.
ALONE = {
    # Starts the app on the screen, and skips when the window takes a minute.
    "apps/coppercraft/tests/attach.rs": None,
    "apps/coppercraft/src/main.rs": [
        "shell::fp_choose::tests::fifteen_thousand_footprints_do_not_hold_up_the_window",
        "shell::jobs::tests::work_that_reports_from_every_thread_leaves_the_window_its_own",
        "shell::jobs::tests::a_job_that_panics_gives_an_error_and_does_not_wedge_the_window",
    ],
    "crates/coppercraft-agent/tests/session.rs": None,
    "crates/coppercraft-altium/src/lib.rs": ["sch::tests::a_count_is_never_more_than_the_fields_of_the_record"],
    "crates/coppercraft-altium-import/src/lib.rs": ["prj::tests::a_parameter_count_is_not_trusted"],
    "crates/coppercraft-altium-import/tests/large_export.rs": None,
    "crates/coppercraft-engine/src/lib.rs": [
        "autosave::tests::a_clean_up_during_a_write_leaves_no_autosave_files",
        "commands::libs::git::tests::a_quick_git_gives_its_output_and_its_error",
        "commands::libs::git::tests::a_silent_server_is_given_up_on",
        "commands::libs::git::tests::what_git_started_is_stopped_with_it",
        "commands::libs::tests::a_library_that_takes_too_long_is_given_up_on_and_leaves_no_half_copy",
    ],
    "crates/coppercraft-engine/tests/engine.rs": [
        "pair_random::random_auto_pairs",
        "pair_random::random_pairs_pushing_through_vias_of_other_sizes",
        "pair_random::random_pairs_that_were_slow_before",
        "pair_random::random_pairs_where_a_pushed_via_went_wrong_before",
        "pair_random::random_pairs_with_settings_changed_on_the_way",
        "pair_random::random_pairs_with_the_same_settings_throughout",
        "tuning_limits::a_long_track_is_fitted_quickly",
    ],
    "crates/coppercraft-route/src/lib.rs": ["tests::move_to_is_fast_on_a_200_track_board"],
}
# These take longest, so they start first.
FIRST = ["crates/coppercraft-engine/tests/engine.rs", "apps/coppercraft/src/main.rs", "crates/coppercraft-kicad/tests/save_edits.rs",
         "crates/coppercraft-engine/src/lib.rs"]
RECORD = "COPPERCRAFT_RECORD_TESTS"
GB = 1 << 30
QUIET = 300  # seconds without a program ending before those still running are named
RESULT = re.compile(rb"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;", re.M)
Program = namedtuple("Program", "source heading argv cwd env")
Ended = namedtuple("Ended", "program status counts seconds memory")


def record(argv):
    """What cargo runs in place of each test program. A documentation test is not one of ours, so it just runs."""
    if Path(argv[0]).parent.name != "deps":
        os.execvp(argv[0], argv)
    env = {k: v for k, v in os.environ.items() if k != RECORD}
    with open(os.environ[RECORD], "a") as f:
        f.write(json.dumps({"argv": argv, "cwd": os.getcwd(), "env": env}) + "\n")


def programs(cargo_args):
    """Builds the tests, and gives (the programs, what cargo said about the documentation tests, its exit code)."""
    here = Path(__file__).resolve()
    build = cargo_args[: cargo_args.index("--")] if "--" in cargo_args else cargo_args
    status = subprocess.run([here.with_name("cargo-retry.sh"), "cargo", "test", "--no-run", *build]).returncode
    if status:
        return [], "", status
    with tempfile.TemporaryDirectory() as temp:
        notes = Path(temp) / "programs"
        notes.touch()
        runner = f'target."cfg(all())".runner={json.dumps([sys.executable, str(here), "--record"])}'
        r = subprocess.run(["cargo", "test", "--config", runner, *cargo_args], env={**os.environ, RECORD: str(notes), "CARGO_TERM_COLOR": "never"},
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        rows = [json.loads(line) for line in notes.read_text().splitlines()]
    headings = {Path(m[2]).name: (m[0].strip(), m[1]) for m in re.finditer(r"^ *Running (?:unittests )?(\S+) \((.+)\)$", r.stdout, re.M)}
    found, root = [], Path.cwd().resolve()
    for row in rows:
        heading, source = headings[Path(row["argv"][0]).name]
        found.append(Program(str((Path(row["cwd"]).resolve() / source).relative_to(root)), heading, row["argv"], row["cwd"], row["env"]))
    docs = re.search(r"^ *Doc-tests .*", r.stdout, re.M | re.S)
    return found, docs[0] if docs else "" if found and not r.returncode else r.stdout, r.returncode


def split(found, alone):
    """The programs that run side by side, and those that run alone with the number of tests each must have."""
    together, single = [], []
    for p in found:
        names = alone.get(p.source, [])
        if names is None:
            single.append((p, None))
            continue
        if names:
            single.append((p._replace(argv=[*p.argv, "--exact", *names]), len(names)))
            p = p._replace(argv=[*p.argv, "--exact", *(a for n in names for a in ("--skip", n))])
        together.append(p)
    return sorted(together, key=lambda p: FIRST.index(p.source) if p.source in FIRST else len(FIRST)), single


def room():
    """How many programs fit: one for each two processors and each 3 GB of memory, and four at most. Each already uses several threads."""
    cpus = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    memory = []
    try:
        memory.append(int(re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text())[1]) * 1024)
        quota, period = Path("/sys/fs/cgroup/cpu.max").read_text().split()
        cpus = cpus if quota == "max" else min(cpus, int(quota) // int(period))
        memory.append(int(Path("/sys/fs/cgroup/memory.max").read_text()))
    except (OSError, ValueError):
        pass  # not Linux, or no limit is set
    return max(1, min(4, cpus // 2, *(m // (3 * GB) for m in memory)))


def run(queue, at_once, temp):
    """Runs (program, number of tests or None) pairs, `at_once` at a time, and gives each as it ends."""
    queue, going = list(queue), {}

    def still(*_):
        names = ", ".join(f"{p.source} ({time.monotonic() - began:.0f} s)" for p, _, _, _, began in going.values())
        print(f"No test program has ended for a while. Still running: {names}", flush=True)

    before = signal.signal(signal.SIGALRM, still)
    try:
        while queue or going:
            while queue and len(going) < at_once:
                p, wanted = queue.pop(0)
                own = Path(tempfile.mkdtemp(dir=temp))
                (own / "tmp").mkdir()
                with open(own / "said", "wb") as said:
                    child = subprocess.Popen(p.argv, cwd=p.cwd, env={**p.env, "TMPDIR": str(own / "tmp")}, stdin=subprocess.DEVNULL, stdout=said, stderr=said)
                going[child.pid] = (p, wanted, own, child, time.monotonic())
            signal.setitimer(signal.ITIMER_REAL, QUIET, QUIET)  # only while waiting, so a note never lands inside other output
            pid, status, used = os.wait4(-1, 0)
            signal.setitimer(signal.ITIMER_REAL, 0)
            if pid not in going:
                continue
            p, wanted, own, child, began = going.pop(pid)
            child.returncode = os.waitstatus_to_exitcode(status)
            yield finish(p, wanted, (own / "said").read_bytes(), child.returncode, time.monotonic() - began, used.ru_maxrss * (1 if sys.platform == "darwin" else 1024))
            shutil.rmtree(own, ignore_errors=True)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, before)
        for *_, child, _ in going.values():
            child.kill()


def finish(p, wanted, said, code, seconds, memory):
    """Prints all that a program said, and what went wrong with it."""
    counts = [tuple(map(int, c)) for c in RESULT.findall(said)]
    status = f"ended by {signal.Signals(-code).name}" if code < 0 else f"exit code {code}" if code else ""
    if not status and not counts:
        status = "stopped without a result"
    counts = counts[-1] if counts else (0, 0, 0)
    if not status and wanted is not None and sum(counts) != wanted:
        status = f"has {sum(counts)} of the {wanted} tests that ALONE in scripts/ci/side_by_side.py names: correct the names there"
    sys.stdout.flush()
    sys.stdout.buffer.write(f"     {p.heading}\n".encode() + said + (b"" if said.endswith(b"\n") else b"\n"))
    print(f"error: {p.source}: {status}\n" if status else "", end="", flush=True)
    return Ended(p, status, counts, seconds, memory)


def main(args, alone=ALONE):
    at_once = room()
    if args[:1] == ["--at-once"]:
        at_once, args = int(args[1]), args[2:]
    found, docs, status = programs(args)
    if status and not found:
        print(docs, end="")
        return status
    together, single = split(found, alone)
    print(f"{len(found)} test programs, {at_once} at once", flush=True)
    began = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="tests-", ignore_cleanup_errors=True) as temp:
        ended = list(run([(p, None) for p in together], at_once, temp))
        middle = time.monotonic()
        ended += run(single, 1, temp)
    print(docs, end="")
    print("\nThe slowest programs:")
    for e in sorted(ended, key=lambda e: -e.seconds)[:10]:
        print(f"  {e.seconds:6.1f} s {e.memory / GB:5.1f} GB  {e.program.source}")
    passed, failed, ignored = (sum(e.counts[i] for e in ended) for i in range(3))
    print(f"{passed} passed, {failed} failed, {ignored} ignored in {len(found)} programs: {middle - began:.0f} s side by side, {time.monotonic() - middle:.0f} s alone")
    bad = [e for e in ended if e.status]
    for e in bad:
        print(f"error: {e.program.source}: {e.status}")
    if status:
        print("error: a documentation test failed")
    return 101 if bad or status else 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--record"]:
        record(sys.argv[2:])
    else:
        sys.exit(main(sys.argv[1:]))
