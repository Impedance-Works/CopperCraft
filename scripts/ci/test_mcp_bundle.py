import hashlib, json, tempfile, unittest, zipfile
from pathlib import Path
from unittest import mock

import mcp_bundle

ROOT = Path(__file__).resolve().parents[2]


class Bundles(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dist = Path(folder.name)

    def make(self, licences=("LICENSE.txt", "COPYRIGHT.txt", "THIRD-PARTY.txt")):
        def unpack(package, folder):
            _, binary, notices, _ = next(s for s in mcp_bundle.SYSTEMS.values() if package.name.endswith(s[0]))
            for name, text in [(binary, package.name), *((f"{notices}/{n}", n) for n in licences)]:
                (folder / name).parent.mkdir(parents=True, exist_ok=True)
                (folder / name).write_text(text)

        with mock.patch.object(mcp_bundle, "unpack", unpack):
            mcp_bundle.make(self.dist, "1.2.3", ROOT)

    def test_each_bundle_starts_the_command_line_of_its_system(self):
        self.make()
        for system, (end, _, _, platform) in mcp_bundle.SYSTEMS.items():
            with zipfile.ZipFile(self.dist / f"CopperCraft-1.2.3-mcp-{system}.mcpb") as z:
                manifest = json.loads(z.read("manifest.json"))
                program = manifest["server"]["entry_point"]
                self.assertEqual(z.read(program).decode(), f"CopperCraft-1.2.3-{end}")
                self.assertEqual(z.getinfo(program).external_attr >> 16 & 0o777, 0o755)
                self.assertEqual(Path(program).stem, "coppercraft-cli")
                self.assertEqual(manifest["server"]["mcp_config"]["command"], "${__dirname}/" + program)
                self.assertEqual(manifest["compatibility"]["platforms"], [platform])
                self.assertIn("THIRD-PARTY.txt", z.namelist())

    def test_the_registry_entry_names_the_files_of_the_release(self):
        self.make()
        entry = json.loads((self.dist / "server.json").read_text())
        self.assertLessEqual(len(entry["description"]), 100)
        self.assertEqual(len(entry["packages"]), 3)
        for package in entry["packages"]:
            self.assertTrue(package["identifier"].startswith("https://github.com/Impedance-Works/CopperCraft/releases/download/v1.2.3/"))
            file = self.dist / package["identifier"].rsplit("/", 1)[1]
            self.assertEqual(package["fileSha256"], hashlib.sha256(file.read_bytes()).hexdigest())

    def test_a_bundle_without_licences_is_refused(self):
        with self.assertRaises(SystemExit):
            self.make(licences=("LICENSE.txt",))


if __name__ == "__main__":
    unittest.main()
