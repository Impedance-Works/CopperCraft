import subprocess, tempfile, unittest
from pathlib import Path
from unittest import mock

import bench, sch_bench


class Run(unittest.TestCase):
    def test_reads_gnu_time_on_linux(self):
        err = ("\tElapsed (wall clock) time (h:mm:ss or m:ss): 0:01.50\n"
               "\tMaximum resident set size (kbytes): 123456\n"
               "timing 12.5 step 1 save\n")
        done = subprocess.CompletedProcess([], 0, stdout="", stderr=err)
        steps = [("save", {"command": "project.save", "params": {}})]
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(bench, "MAC", False), mock.patch.object(bench, "TIME", ["/usr/bin/time", "-v"]), \
                mock.patch.object(sch_bench.subprocess, "run", return_value=done) as run:
            times = sch_bench.run(Path("board.ccprj"), steps, 1, Path(tmp))
        self.assertEqual(run.call_args[0][0][:3], ["nice", "/usr/bin/time", "-v"])
        self.assertEqual(times["save"], [12.5])
        self.assertAlmostEqual(times["peak MB"][0], 123.456)


if __name__ == "__main__":
    unittest.main()
