"""python3 -m unittest scripts/ci/test_third_party.py"""
import sys, tempfile, unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import third_party

LONG = " and more words of the licence" * 10


class ThirdParty(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def package(self, name, files, licence="MIT", source="registry+x", folder=None):
        folder = self.dir / (folder or name)
        folder.mkdir(parents=True, exist_ok=True)
        for file, text in files.items():
            (folder / file).parent.mkdir(parents=True, exist_ok=True)
            (folder / file).write_text(text)
        return {"id": name, "name": name, "version": "1.0", "license": licence, "source": source, "authors": ["Ann <a@b.c>"],
                "repository": None, "manifest_path": str(folder / "Cargo.toml")}

    def test_a_text_that_two_crates_share_is_there_once(self):
        a = self.package("a", {"LICENSE-MIT": "Same text" + LONG})
        b = self.package("b", {"COPYING": "Same  text\n" + LONG, "fonts/OFL.txt": "A font" + LONG})
        text = third_party.notices([a, b], [("A font of ours", "Ours" + LONG)])
        self.assertEqual(text.count("Same"), 1)
        self.assertIn("a 1.0\nb 1.0\n", text)
        self.assertIn("A font and more", text)
        self.assertIn("Ours and more", text)

    def test_a_licence_we_do_not_take_and_source_files_are_left_out(self):
        p = self.package("a", {"LICENSE-MIT": "x", "LICENSE-gpl3.txt": "x", "LICENSE-BRAND": "x", "license.rs": "x", "THIRD-PARTY-LICENSES.txt": "x"})
        self.assertEqual([f.name for f in third_party.licence_files(p)], ["LICENSE-MIT"])

    def test_a_crate_in_a_repository_uses_the_licence_above_it_and_no_further(self):
        (self.dir / "LICENSE").write_text("not this repository's")
        (self.dir / "repo/.git").mkdir(parents=True)
        p = self.package("a", {"../../NOTICE": "n", "../../LICENSE": "l"}, source="git+x", folder="repo/crates/a")
        self.assertEqual([f.read_text() for f in third_party.licence_files(p)], ["l", "n"])

    def test_a_crate_without_a_file_gets_the_standard_text_or_stops_the_build(self):
        text = third_party.notices([self.package("a", {}, "Apache-2.0 OR MIT")], [])
        self.assertIn("Copyright (c) Ann\n", text)
        with self.assertRaises(SystemExit):
            third_party.notices([self.package("b", {}, "ISC")], [])

    def test_only_what_the_app_is_built_from_counts(self):
        def node(name, *deps):
            return {"id": name, "deps": [{"pkg": d, "dep_kinds": [{"kind": k}]} for d, k in deps]}

        def package(name, source="registry+x"):
            return {"id": name, "name": name, "version": "1", "source": source}

        graph = {"packages": [package("coppercraft", None), package("used"), package("deep"), package("tests")],
                 "resolve": {"nodes": [node("coppercraft", ("used", None), ("tests", "dev")), node("used", ("deep", "build")), node("deep"), node("tests")]}}
        self.assertEqual([p["name"] for p in third_party.crates(graph)], ["deep", "used"])

    def test_a_page_becomes_text(self):
        self.assertEqual(third_party.plain("<head><title>x</title></head><h1>Notices</h1>\n<p>a &lt;b&gt;\n \n\n<pre>c\n  d</pre>"), "Notices\na <b>\n\nc\n  d")

    def test_our_fonts_have_their_licences(self):
        ours = third_party.ROOT / "crates/coppercraft-shapes/fonts"
        self.assertEqual(sorted(name for name, _ in third_party.fonts([third_party.ROOT / "crates", third_party.ROOT / "apps"])),
                         sorted({f"The {third_party.STYLE.sub('', p.stem)} font" for p in ours.glob("*.ttf")} | {"The Archivo font"}))

    def test_a_font_does_not_get_the_licence_of_one_whose_name_starts_the_same(self):
        self.package("fonts", {"Roboto-Regular.ttf": "", "Roboto-OFL.txt": "Sans", "RobotoSlab-Bold.ttf": "", "RobotoSlab-LICENSE.txt": "Slab"})
        self.assertEqual(third_party.fonts([self.dir / "fonts"]), [("The Roboto font", "Sans"), ("The RobotoSlab font", "Slab")])

    def test_our_own_licence_and_notice_go_into_the_installer(self):
        self.assertTrue((third_party.ROOT / "LICENSE").read_text().lstrip().startswith("GNU GENERAL PUBLIC LICENSE"))
        self.assertIn("SPDX-License-Identifier: GPL-3.0-or-later", (third_party.ROOT / "NOTICE").read_text())
        self.assertFalse((third_party.ROOT / "COPYRIGHT").exists(), "GitHub would then not name the GPL")

    def test_each_font_of_a_crate_needs_its_own_licence(self):
        # The names in egui's epaint_default_fonts, where a licence for one font must not count for another.
        p = self.package("fonts", {"LICENSE": "The crate" + LONG, "fonts/Hack-Regular.ttf": "", "fonts/Hack-Regular.txt": "Bitstream Vera" + LONG,
                                   "fonts/emoji-icon-font.ttf": "", "fonts/emoji-icon-font-mit-license.txt": "Emoji" + LONG, "fonts/NotoEmoji-Regular.ttf": "",
                                   "fonts/OFL.txt": "Noto" + LONG, "fonts/Ubuntu-Light.ttf": "", "fonts/UFL.txt": "Ubuntu" + LONG, "tests/demo.ttf": ""})
        text = third_party.notices([p], third_party.fonts([self.dir / "fonts"]))
        self.assertIn("The Hack font\n" + "-" * 80 + "\nBitstream Vera and", text)
        for font in "emoji-icon-font", "NotoEmoji", "Ubuntu":
            self.assertIn(f"The {font} font\n---", text)
        for licence in "Hack-Regular.txt", "OFL.txt":
            kept = (self.dir / "fonts/fonts" / licence).rename(self.dir / "kept")
            with self.assertRaisesRegex(SystemExit, "has no licence beside it"):
                third_party.fonts([self.dir / "fonts"])
            kept.rename(self.dir / "fonts/fonts" / licence)


if __name__ == "__main__":
    unittest.main()
