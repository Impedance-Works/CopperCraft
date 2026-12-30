"""Runs reference_pages.py on a small stand-in for the command line."""
import stat, subprocess, sys, tempfile, unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("reference_pages.py")
# What the program answers: its version, two commands, and over MCP the list of guides or one of them.
PROGRAM = '''
import json, sys
if sys.argv[1] == "--version":
    print("coppercraft-cli 9.8.7")
elif sys.argv[1] == "commands":
    print(json.dumps([
        {"id": "sch.place", "title": "Place", "help": "Place <part> as `<name>`.", "edits": True, "example": {"part": "R"},
         "params": {"properties": {"part": {"type": "string", "description": "Part."}, "at": {"type": ["array", "string"]}}, "required": ["part"]}},
        {"id": "new.thing", "title": "Thing", "help": "A thing.", "edits": False, "example": {}},
    ]))
else:
    for line in sys.stdin:
        ask = json.loads(line)
        topic = ask["params"]["arguments"].get("topic")
        text = f"# Workflow: all of it\\n\\nDo {topic}." if topic else "Topics:\\n- workflow: Workflow (1 KB)"
        print(json.dumps({"id": ask["id"], "result": {"content": [{"type": "text", "text": text}]}}))
'''


class Pages(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.program = self.folder / "coppercraft-cli"
        self.program.write_text(f"#!{sys.executable}\n{PROGRAM}")
        self.program.chmod(self.program.stat().st_mode | stat.S_IXUSR)
        self.out = self.folder / "reference"

    def make(self):
        return subprocess.run([sys.executable, SCRIPT, self.program, self.out], capture_output=True, text=True)

    def read(self, path):
        return (self.out / path).read_text(encoding="utf-8")

    def test_every_page_states_the_version_and_is_listed(self):
        done = self.make()
        self.assertEqual(done.returncode, 0, done.stderr)
        listed = self.read("llms.txt")
        self.assertIn("CopperCraft 9.8.7: 2 commands and 1 guides", listed)
        for page in "guides/workflow.md", "commands/sch.md", "commands/new.md":
            self.assertIn(f"]({page})", listed)
            self.assertIn("This page describes CopperCraft 9.8.7.", self.read(page))
        self.assertIn("Do workflow.", self.read("guides/workflow.md"))

    def test_a_command_has_its_help_parameters_and_example(self):
        self.make()
        page = self.read("commands/sch.md")
        for line in ("## sch.place", "Place \\<part> as `<name>`.", "Changes the design.", "- `part` (string, required): Part.",
                     "- `at` (array or string, optional)", '{"part": "R"}'):
            self.assertIn(line, page.splitlines())

    def test_a_run_replaces_its_own_folder_and_no_other(self):
        self.make()
        (self.out / "old.md").write_text("old")
        self.assertEqual(self.make().returncode, 0)
        self.assertFalse((self.out / "old.md").exists())
        (self.out / "llms.txt").unlink()
        self.assertNotEqual(self.make().returncode, 0)
        self.assertTrue((self.out / "commands" / "sch.md").exists())


if __name__ == "__main__":
    unittest.main()
