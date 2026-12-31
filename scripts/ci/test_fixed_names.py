import re, tempfile, tomllib, unittest
from pathlib import Path
from fixed_names import NAMES, copy

ROOT = Path(__file__).resolve().parents[2]


class FixedNames(unittest.TestCase):
    def test_each_package_gets_its_fixed_name(self):
        with tempfile.TemporaryDirectory() as folder:
            dist = Path(folder)
            for name in NAMES:
                (dist / name.replace("CopperCraft-", "CopperCraft-1.2.3-")).write_text(name)
            copy(dist, "1.2.3")
            self.assertEqual({name: (dist / name).read_text() for name in NAMES}, {name: name for name in NAMES})
            self.assertEqual(len(list(dist.iterdir())), 2 * len(NAMES))
            (dist / "CopperCraft-1.2.3-macos-universal.zip").unlink()
            with self.assertRaises(SystemExit):
                copy(dist, "1.2.3")

    def test_the_readme_links_to_no_old_version(self):
        text = (ROOT / "README.md").read_text()
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
        for old in re.findall(r"releases/download/v([^/\s]+)", text):
            self.assertEqual(old, version, "link to releases/latest/download/ with a name from fixed_names.py instead")
        for name in re.findall(r"releases/latest/download/([^)\s]+)", text):
            self.assertIn(name, [*NAMES, "SHA256SUMS"])


if __name__ == "__main__":
    unittest.main()
