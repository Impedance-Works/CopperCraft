"""python3 -m unittest discover -s scripts/ci"""
import contextlib, io, tempfile, unittest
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
            self.assertEqual(skips.markdown(entries), "### skipped 2\n- a: git\n- b: python3")

    def test_cli_without_a_file_and_with_markdown(self):
        for args, expected in (([], "skipped 0"), (["--markdown"], "### skipped 0")):
            with self.subTest(args=args), contextlib.redirect_stdout(io.StringIO()) as out:
                skips.main(args)
                self.assertEqual(out.getvalue().strip(), expected)


if __name__ == "__main__":
    unittest.main()
