import contextlib, io, tempfile, unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import altium_roundtrip as altium


class Board(unittest.TestCase):
    def test_a_failed_compare_is_recorded_and_shown(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original = root / "original"
            original.mkdir()
            project = original / "board.PrjPcb"
            project.write_text("")
            exported = root / "exported"
            exported.mkdir()
            (exported / "board.PrjPcb").write_text("")
            out = root / "out"
            out.mkdir()
            compare = root / "compare"
            compare.write_text("#!/bin/sh\nexit 2\n")
            compare.chmod(0o755)
            tools = SimpleNamespace(compare=compare, monkey=None, timeout=5)
            said = io.StringIO()
            with mock.patch.object(altium, "exports", return_value={"patched": (exported, 1.0, None)}), contextlib.redirect_stdout(said):
                totals = altium.board("board", project, out, tools)
            problem = totals["patched"]["problem"]
            self.assertIsInstance(problem, str)
            self.assertIn("compare: exit 2", problem)
            self.assertIn("FAILED: compare: exit 2", said.getvalue())

    def test_a_missing_exported_project_is_a_problem(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original = root / "original"
            original.mkdir()
            project = original / "board.PrjPcb"
            project.write_text("")
            out = root / "out"
            out.mkdir()
            tools = SimpleNamespace(compare=root / "unused", monkey=None, timeout=5)
            said = io.StringIO()
            with mock.patch.object(altium, "exports", return_value={"patched": (root / "missing", 1.0, None)}), contextlib.redirect_stdout(said):
                totals = altium.board("board", project, out, tools)
            self.assertIn("no exported project", totals["patched"]["problem"])


if __name__ == "__main__":
    unittest.main()
