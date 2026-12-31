"""python3 -m unittest discover -s scripts/ci

Which test runs route the whole example boards."""
import os, subprocess, sys, tempfile, unittest
from pathlib import Path
import route_boards

HERE = Path(__file__).parent


class Choice(unittest.TestCase):
    def test_a_merge_request_routes_none(self):
        for event in ("pull_request", "pull_request_target"):
            self.assertEqual(route_boards.decide(event)[0], "none", event)

    def test_every_other_run_routes_all(self):
        for event in ("schedule", "workflow_dispatch", "push", ""):
            self.assertEqual(route_boards.decide(event)[0], "all", event)

    def test_the_log_and_the_summary_say_which(self):
        with tempfile.TemporaryDirectory() as temp:
            summary = Path(temp) / "summary"
            for event, value, said in ("pull_request", "none\n", "re-routed: NONE"), ("schedule", "all\n", "re-routed: all"):
                summary.write_text("")
                env = {**os.environ, "GITHUB_EVENT_NAME": event, "GITHUB_STEP_SUMMARY": str(summary)}
                r = subprocess.run([sys.executable, str(HERE / "route_boards.py")], env=env, capture_output=True, text=True, check=True)
                self.assertEqual(r.stdout, value)
                self.assertIn(said, r.stderr)
                self.assertIn(said, summary.read_text())

    def test_the_full_tests_ask(self):
        script = (HERE / "full-tests.sh").read_text()
        self.assertIn("COPPERCRAFT_ROUTE_BOARDS=$(python3 scripts/ci/route_boards.py)", script)


if __name__ == "__main__":
    unittest.main()
