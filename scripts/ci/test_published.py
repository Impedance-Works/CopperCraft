"""The feed that a release publishes for installed copies."""
import plistlib, shutil, subprocess, sys, tempfile, unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import check_feed

ROOT = Path(__file__).parents[2]
ADDRESS, TAG = "https://downloads.coppercraft.app", "v0.3.0"
DEB = "CopperCraft-0.3.0-linux-amd64.deb"
PACKAGES = ["CopperCraft-0.3.0-macos-universal.zip", "CopperCraft-0.3.0-windows-x64-Setup.exe", DEB]


class Release(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        self.dist = self.tmp / "dist"
        self.dist.mkdir()
        for name in PACKAGES:
            (self.dist / name).write_bytes(name.encode())

    def feed(self, build="11.0.3", folder=f"{ADDRESS}/releases/download/{TAG}/github", packages=PACKAGES):
        plist = self.tmp / "Info.plist"
        plist.write_bytes(plistlib.dumps({"CFBundleDisplayName": "CopperCraft", "CFBundleIdentifier": "app.coppercraft",
                                          "CopperCraftBuildVersion": "2027.01.02.100003", "CFBundleVersion": build,
                                          "CFBundleShortVersionString": "0.3.0", "LSMinimumSystemVersion": "12.0"}))
        subprocess.run([sys.executable, str(ROOT / "scripts/sparkle-appcast.py"), str(plist), folder, str(self.dist / "feed.xml"),
                        *(f"{self.dist / name}=signature" for name in packages)], check=True)

    def check(self):
        return check_feed.check(self.dist, TAG, ADDRESS)


class CheckFeed(Release):
    def test_the_feed_of_a_release_passes(self):
        self.feed()
        self.assertEqual(self.check(), [])

    def test_an_address_that_is_not_served_from_the_release_fails(self):
        for folder in (f"{ADDRESS}/releases/download/{TAG}", "https://example.com/releases/download/v0.3.0/github",
                       f"{ADDRESS}/releases/download/v0.2.0/github"):
            self.feed(folder=folder)
            self.assertTrue(self.check(), folder)

    def test_a_low_build_number_another_size_or_a_missing_package_fails(self):
        self.feed(build="1.39.1")
        self.assertIn("would not take", self.check()[0])
        self.feed()
        (self.dist / DEB).write_bytes(b"another")
        self.assertIn("another size", self.check()[0])
        (self.dist / DEB).unlink()
        self.assertIn("not in", self.check()[0])

    def test_a_mac_package_for_apple_silicon_only_is_not_offered_to_intel(self):
        arm = "CopperCraft-0.3.0-macos-arm64.zip"
        (self.dist / arm).write_bytes(arm.encode())
        self.feed(packages=[arm, *PACKAGES[1:]])
        self.assertEqual(self.check(), [])
        feed = self.dist / "feed.xml"
        limit = "<sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>"
        self.assertEqual(feed.read_text().count(limit), 1)
        feed.write_text(feed.read_text().replace(limit, ""))
        self.assertIn("Intel", self.check()[0])


if __name__ == "__main__":
    unittest.main()
