"""python3 -m unittest discover -s scripts/ci"""
import tempfile, unittest
from pathlib import Path
import skips


class Skips(unittest.TestCase):
    def test_missing_or_empty_log_has_no_skips(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "skips.log"
            self.assertEqual(skips.read(path), [])
            path.write_text("")
            self.assertEqual(skips.read(path), [])
            self.assertEqual(skips.report(skips.read(path)), "skipped 0")

    def test_sorted_and_repeats_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "skips.log"
            path.write_text("b\tpython3\na\tgit\nb\tpython3\n")
            entries = skips.read(path)
            self.assertEqual(entries, [("a", "git"), ("b", "python3")])
            self.assertEqual(skips.report(entries), "skipped 2\n  a: git\n  b: python3")


if __name__ == "__main__":
    unittest.main()
