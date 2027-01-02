import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import bench, perf, release_check as rc

SAMPLE = """Analysis of sampling coppercraft (pid 1) every 1 millisecond
Call graph:
    100 Thread_1   DispatchQueue_1: com.apple.main-thread  (serial)
    + 100 start  (in dyld) + 6992  [0x1]
    +   60 coppercraft_view::draw::h0123456789abcdef  (in coppercraft) + 36  [0x2]
    +   ! 45 memcpy  (in libsystem_platform.dylib) + 4  [0x3]
    +   30 mach_msg2_trap  (in libsystem_kernel.dylib) + 8  [0x4]
    20 Thread_2
      20 <coppercraft_drc::Live as Clone>::clone  (in coppercraft) + 1  [0x5]
        5 <coppercraft_drc::Live as Clone>::clone  (in coppercraft) + 1  [0x5]

Total number in stack (recursive counted multiple, when >=5):
    100 start
"""


class Verdict(unittest.TestCase):
    def test_runs_that_reach_into_each_other_are_noise(self):
        self.assertEqual(perf.verdict([230, 250, 400], [200, 210, 231], "frame median ms"), "noise")
        self.assertEqual(perf.verdict([227, 230, 238], [52, 55, 56], "frame median ms"), "faster")
        self.assertEqual(perf.verdict([52, 55, 56], [227, 230, 238], "frame median ms"), "slower")

    def test_a_small_change_is_noise_even_when_apart(self):
        self.assertEqual(perf.verdict([100, 101, 102], [103, 104, 105], "frame median ms"), "noise")
        self.assertEqual(perf.verdict([100, 101, 102], [103, 104, 105], "instructions per frame M"), "more")
        self.assertEqual(perf.verdict([100, 100, 100], [90, 90, 90], "peak memory MB"), "less")

    def test_two_runs_prove_nothing(self):
        self.assertEqual(perf.verdict([100, 100], [1, 1], "frame median ms"), "too few runs")


class Report(unittest.TestCase):
    def test_a_table_of_two_builds_and_of_one(self):
        old = [{"frame median ms": v, "longest frame ms": v} for v in (200.0, 210.0, 220.0)]
        new = [{"frame median ms": v, "longest frame ms": v} for v in (50.0, 55.0, 60.0)]
        text = perf.table({"old": old, "new": new})
        self.assertIn("| frame median ms | 210 (200 to 220) | 55.0 (50.0 to 60.0) | -74% | faster |", text)
        self.assertIn("| -74% |  |", text)  # the longest frame gets no verdict
        self.assertIn("| frame median ms | 55.0 (50.0 to 60.0) |", perf.table({"new": new}))

    def test_stages_and_what_they_do_not_cover(self):
        text = perf.stage_table({"old": [{}], "new": [{"view": 4.0, "drawing": 1.0}]}, {"old": [30.0], "new": [8.0]})
        self.assertIn("| view |  | 4.00 |", text)
        self.assertIn("| rest |  | 3.00 |", text)
        self.assertIn("| whole frame | 30.0 | 8.00 |", text)
        self.assertIn("No stages", perf.stage_table({"new": [{}]}, {"new": [8.0]}))


class Profile(unittest.TestCase):
    def test_waiting_is_left_out_and_recursion_counted_once(self):
        work, own, total = perf.sampled(SAMPLE)
        clone = "<coppercraft_drc::Live as Clone>::clone"
        self.assertEqual(own, {"start": 10, "coppercraft_view::draw": 15, "memcpy": 45, clone: 20})
        self.assertEqual(work, 90)
        self.assertEqual((total["coppercraft_view::draw"], total[clone]), (60, 20))
        self.assertIn("| `coppercraft_view::draw` | 67% |", perf.profile_table(SAMPLE))
        self.assertIn("STRIP=false", perf.profile_table(SAMPLE.replace("coppercraft_", "x_")))


class Same(unittest.TestCase):
    def judge(self, old, new):
        given = {"old": iter(old), "new": iter(new)}
        return perf.judge_same(lambda w: {"a": next(given[w])})

    def test_a_build_that_repeats_itself(self):
        self.assertEqual(self.judge([b"1", b"1"], [b"1"])[0], False)
        differs, said = self.judge([b"1", b"1"], [b"2"])
        self.assertTrue(differs and "DIFFERENT" in said)

    def test_a_build_that_does_not(self):
        differs, said = self.judge([b"1", b"2", b"1", b"2", b"1"], [b"2", b"1", b"2"])
        self.assertTrue(not differs and "not repeatable" in said)
        self.assertTrue(self.judge([b"1", b"2", b"1", b"2", b"1"], [b"2", b"3", b"1"])[0])

    def test_dates_are_not_a_difference(self):
        stamp = lambda t: perf.STAMP.sub(b"", b"%TF.CreationDate," + t)
        self.assertEqual(stamp(b"2026-01-01T10:00:00"), stamp(b"2027-02-02T11:11:11"))


class Parsing(unittest.TestCase):
    def test_what_time_says(self):
        err = "  2.50 real  3.10 user  0.40 sys\n  123456  maximum resident set size\n  987654321  instructions retired\n"
        self.assertEqual(bench.counters(err), {"cpu": 3.5, "instructions": 987654321})

    def test_an_fps_run_with_stages(self):
        lines = [(2.0, "fps drag Pcb frames 2 frame ms mean 10.00 p50 9.00 p95 11.00 max 12.00 canvas ms mean 3.00 p50 3.00 p95 3.00 max 3.00 op ms none"),
                 (2.0, "fps stages ms view 4.00 command 2.50"), (2.1, " 2.1 real 1.0 user 0.1 sys\n 5000000 maximum resident set size\n 7 instructions retired")]
        with mock.patch.object(bench, "MAC", True):  # the Linux checks read a Mac's report here
            r = rc.fps(SimpleNamespace(run=lambda *a, **k: lines, given=None), "p", "drag", 3)
        self.assertEqual((r["frame"]["p50"], r["canvas"]["p50"], r["stages"], r["instructions"]), (9.0, 3.0, {"view": 4.0, "command": 2.5}, 7))

    def test_what_a_shot_run_says_of_its_steps(self):
        done, gaps = rc.played(["COPPERCRAFT_SHOT: frame 5 runs step cmd:a b, 1.000 s into the run", "COPPERCRAFT_SHOT: frame 6 came 0.250 s after the one before, 1.3 s into the run"])
        self.assertEqual((done, gaps), ([(5, "cmd:a b", 1.0)], {6: 250.0}))


class DragTarget(unittest.TestCase):
    def test_the_part_nearest_the_middle_of_the_board(self):
        def part(x, y):
            at = {"x": x * rc.NM_PER_MIL, "y": y * rc.NM_PER_MIL}
            return json.dumps({"component": {"designator": "R1", "placement": {"at": at}}})

        with tempfile.TemporaryDirectory() as d:
            lines = ["header", json.dumps({"track": {}}), part(0, 0), part(520, 480), part(1000, 1000)]
            Path(d, "a.ccpcb").write_text("\n".join(lines) + "\n")
            self.assertEqual(perf.component_near_middle(Path(d, "a.ccprj")), "520,480")


class Frames(unittest.TestCase):
    def env(self, action, **more):
        a = SimpleNamespace(**{"action": action, "doc": None, "at": None, "window": "800x600", "zoom": None, "steps": None, **more})
        made = perf.Action(a, None, None)
        return made.mode(), made.env()

    def test_zoom_aims_at_the_pad(self):
        self.assertEqual(self.env("zoom", at="10,20"), ("zoom", {"FPS_AT": "10,20", "WINDOW": "800x600"}))

    def test_a_route_looks_close_then_takes_the_tool_then_clicks_the_pad(self):
        mode, env = self.env("route", at="10,20", zoom=1.5)
        self.assertEqual((mode, env["CLICKS"]), ("move", "view:10,20,1.5;cmd:pcb.route.interactive;10,20"))
        self.assertIn("cmd:pcb.route.differential_pair;10,20", self.env("pair", at="10,20")[1]["CLICKS"])

    def test_hover_holds_no_tool(self):
        mode, env = self.env("hover")
        self.assertEqual((mode, "CLICKS" in env), ("move", False))


if __name__ == "__main__":
    unittest.main()
