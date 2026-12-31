import subprocess, sys, tempfile, tomllib, unittest
from pathlib import Path
from release_page import NOTES, page

SCRIPT = Path(__file__).with_name("release_page.py")


class ReleasePage(unittest.TestCase):
    def notes(self, text):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        path = Path(folder.name) / "release-notes.toml"
        path.write_text(text, encoding="utf-8")
        return path

    def test_the_real_entry_for_024(self):
        text = page("0.2.4")
        self.assertEqual(text.splitlines()[:3], ["CopperCraft 0.2.4 (alpha) for macOS, Windows and Linux.", "", "## Save back into your KiCad files"])
        release = next(r for r in tomllib.loads(NOTES.read_text(encoding="utf-8"))["release"] if r["version"] == "0.2.4")
        self.assertEqual(text.count("\n- **"), len(release["item"]))
        topics = [line[4:] for line in text.splitlines() if line.startswith("### ")]
        self.assertEqual(topics, list(dict.fromkeys(item["topic"] for item in release["item"])), "each topic once")
        self.assertIn("\n- **Save into your KiCad files:** Open a KiCad 10 project", text)

    def test_a_version_without_notes_stops(self):
        empty = self.notes('[[release]]\nversion = "1.0.0"\ntitle = "Soon"\n[[release]]\nversion = "1.0.1"\ntitle = " "\n[[release.item]]\ntitle = "a"\ntopic = "b"\nabout = "c"\n')
        for version, notes in ("9.9.9", NOTES), ("1.0.0", empty), ("1.0.1", empty), ("1.0.0", self.notes("")):
            with self.assertRaises(SystemExit) as stopped:
                page(version, notes)
            self.assertIn(f"no notes for {version}. Add", str(stopped.exception))
        out = empty.parent / "page.md"
        run = subprocess.run([sys.executable, SCRIPT, "9.9.9", out], capture_output=True, text=True)
        self.assertEqual((run.returncode, out.exists()), (1, False))
        self.assertIn("::error::", run.stderr)

    def test_text_that_markdown_or_a_shell_would_read(self):
        notes = self.notes("""[[release]]
version = "1.0.0"
title = "A *new* <thing>"
[[release.item]]
title = "`P`, `L`"
topic = "Parts"
about = '''$(exit 1) "quoted" 'too' ${{ secrets.X }} [link](x) <script> a_b
## not a heading
Thanks @someone (#12): https://example.com/a_b'''
""")
        self.assertEqual(page("1.0.0", notes), r"""CopperCraft 1.0.0 (alpha) for macOS, Windows and Linux.

## A \*new\* \<thing\>

### Parts

- **\`P\`, \`L\`:** $(exit 1) "quoted" 'too' ${{ secrets.X }} \[link\](x) \<script\> a\_b ## not a heading Thanks @someone (#12): https://example.com/a_b
""")


if __name__ == "__main__":
    unittest.main()
