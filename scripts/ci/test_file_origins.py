import subprocess, tempfile, unittest
from pathlib import Path
from file_origins import HINT, ROOT, TABLE, check, needs_row, problems

HEAD = "| File or folder | Where it comes from | Licence |\n|---|---|---|\n"
OURS = "| `art/` | Drawn here | GPL-3.0-or-later |\n"


class FileOrigins(unittest.TestCase):
    def test_every_file_here_says_where_it_comes_from(self):
        if not (ROOT / ".git").exists():
            self.skipTest("not a git checkout")
        found = check(ROOT)
        self.assertFalse(found, "\n\n" + "\n\n".join(found))

    def test_an_unlisted_file_fails_with_the_line_to_add(self):
        found, = problems(["src/main.rs", "boards/My board.PcbDoc"], HEAD + OURS)
        line = f"| `boards/My board.PcbDoc` | {HINT[0]} | {HINT[1]} |"
        self.assertIn(TABLE, found)
        self.assertEqual(found.splitlines()[-1], line)
        # Added as it is, the line still says nothing.
        self.assertEqual(len(problems(["boards/My board.PcbDoc"], HEAD + line + "\n")), 1)
        self.assertEqual(problems(["boards/My board.PcbDoc"], HEAD + line.replace(HINT[0], "Drawn here").replace(HINT[1], "MIT") + "\n"), [])

    def test_a_folder_covers_what_is_in_it_and_nothing_beside_it(self):
        self.assertEqual(problems(["art/a.png", "art/deep/b.svg"], HEAD + OURS), [])
        self.assertEqual(len(problems(["artwork/a.png", "art.png"], HEAD + OURS)), 2)

    def test_a_row_needs_an_origin_and_a_licence_but_may_match_no_file(self):
        self.assertEqual(problems([], HEAD + OURS), [])
        for cells in ("| | MIT |", "| Drawn here | |", "| unknown | unknown |", "| Drawn here | Unknown |"):
            self.assertEqual(len(problems(["a.png"], f"{HEAD}| `a.png` {cells}\n")), 1, cells)

    def test_a_renamed_file_needs_its_row_changed(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            git = lambda *args: subprocess.run(["git", "-C", root, *args], check=True, capture_output=True)
            git("init", "-q")
            (root / TABLE).parent.mkdir()
            (root / TABLE).write_text(HEAD + "| `é one.ttf` | Google Fonts | OFL-1.1 |\n", encoding="utf-8")
            (root / "é one.ttf").write_text("font")
            git("add", ".")
            self.assertEqual(check(root), [])
            git("mv", "é one.ttf", "two.ttf")
            self.assertEqual(len(check(root)), 1)
            (root / TABLE).write_text(HEAD + "| `two.ttf` | Google Fonts | OFL-1.1 |\n")
            self.assertEqual(check(root), [])

    def test_which_files_need_a_row(self):
        for path in ("a.SchDoc", "a.PCBLIB", "a.kicad_mod", "a.cclib", "a.ccpcb", "a.step", "a.woff2", "a.PNG", "examples/new/design.json", "bench/specs/x/golden.json"):
            self.assertTrue(needs_row(path), path)
        for path in ("a.rs", "a.md", "stackups.json", "LICENSE", ".gitignore", "a.cc"):
            self.assertFalse(needs_row(path), path)


if __name__ == "__main__":
    unittest.main()
