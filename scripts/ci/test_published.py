"""The feed and the apt list that a release publishes for installed copies."""
import contextlib, hashlib, io, os, plistlib, shutil, subprocess, sys, tempfile, unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import apt_repository, check_feed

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

    def test_apt_files_must_agree(self):
        self.feed()
        (self.dist / "Packages").write_text(f"Filename: releases/download/{TAG}/{DEB}\nSize: 1\n")
        self.assertEqual(len(self.check()), 2, "no InRelease, and an address without /github/")

    def test_a_release_needs_an_apt_list_of_its_own_version(self):
        self.feed()
        self.assertEqual(self.check(), [], "a beta may go without the list")
        self.assertIn("DOWNLOADS_APT_SIGNING_KEY", check_feed.check(self.dist, TAG, ADDRESS, release=True)[0])
        other = "CopperCraft-0.2.5-linux-amd64.deb"
        (self.dist / other).write_bytes(b"older")
        lists = (f"Filename: releases/download/{TAG}/github/{other}\nSize: 5\n"
                 f"SHA256: {hashlib.sha256(b'older').hexdigest()}\n")
        (self.dist / "Packages").write_text(lists)
        (self.dist / "InRelease").write_text(f" {hashlib.sha256(lists.encode()).hexdigest()} \n")
        self.assertEqual(check_feed.check(self.dist, TAG, ADDRESS), [])
        self.assertIn(DEB, check_feed.check(self.dist, TAG, ADDRESS, release=True)[0])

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



class AptList(Release):
    def run_main(self, *args, **env):
        out = io.StringIO()
        with mock.patch.dict(os.environ, env), contextlib.redirect_stdout(out):
            apt_repository.main(self.dist, TAG, "main", *args)
        return out.getvalue()

    def test_without_the_secret_it_warns_and_writes_nothing(self):
        self.assertIn("::warning::", self.run_main(**{apt_repository.SECRET: ""}))
        self.assertEqual(list(self.dist.glob("*Release")) + list(self.dist.glob("Packages")), [])

    @unittest.skipUnless(shutil.which("gpg") and shutil.which("gpgv"), "needs gpg")
    def test_the_list_is_signed_and_checked_against_the_key_in_the_package(self):
        # A stand-in for dpkg-deb, which a Mac has not.
        tool = self.tmp / "bin/dpkg-deb"
        tool.parent.mkdir()
        tool.write_text("#!/bin/sh\nprintf 'Package: coppercraft\\nVersion: 2027.01.02.100003\\n'\n")
        tool.chmod(0o755)
        home = tempfile.mkdtemp(prefix="gpg")  # short, for gpg's socket
        self.addCleanup(shutil.rmtree, home, True)
        gpg = lambda *args: subprocess.run(["gpg", "--homedir", home, "--batch", "--pinentry-mode", "loopback", "--passphrase", "", *args],
                                           check=True, capture_output=True, text=True).stdout
        self.addCleanup(subprocess.run, ["gpgconf", "--homedir", home, "--kill", "all"], capture_output=True)
        gpg("--quick-generate-key", "test", "ed25519", "sign", "never")
        public = self.tmp / "public.asc"
        public.write_text(gpg("--armor", "--export"))
        key = gpg("--armor", "--export-secret-keys")
        path = f"{tool.parent}{os.pathsep}{os.environ['PATH']}"
        self.run_main(public, PATH=path, **{apt_repository.SECRET: key})
        self.feed()
        self.assertEqual(self.check(), [])
        release = (self.dist / "InRelease").read_text()
        self.assertIn("Suite: main\nCodename: raw/branch/main/apt/main/\n", release)
        self.assertIn(f"Filename: releases/download/{TAG}/github/{DEB}\n", (self.dist / "Packages").read_text())
        (self.dist / "InRelease").unlink()
        # Signed with a key that is not the one installed copies hold.
        with self.assertRaises(SystemExit):
            self.run_main(PATH=path, **{apt_repository.SECRET: key})
        self.assertFalse((self.dist / "InRelease").exists())


if __name__ == "__main__":
    unittest.main()
