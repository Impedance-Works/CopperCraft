"""The signatures made without a Mac are the ones Sparkle's own sign_update 2.9.6 made from the same key."""
import base64, os, subprocess, sys, tempfile, unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("sparkle_sign.py")
FEED = """<?xml version='1.0' encoding='utf-8'?>
<rss version="2.0">
  <channel>
    <title>T</title>
  </channel>
</rss>"""
PACKAGE = "l5nWkCGrdDtIx+iTdgMgEtdeR9ShrDkrwq1U138pGkhpg14yX+nvGKhRa8Mm6FMbFn+BRN0H3FCgTM5uOqV1BQ=="
SIGNED = "Emnfaqz1Ye5jXf6cojaEGJgvWrMgUciVug52UfjP3F6y87M0j1hUsYlDBTlJe8ZC36N2z+tZJtvZcqk/MnY4Cg=="
try:
    RAW = "-rawin" in subprocess.run(["openssl", "pkeyutl", "-help"], capture_output=True, text=True).stderr
except FileNotFoundError:
    RAW = False


@unittest.skipUnless(RAW, "no openssl that can sign with Ed25519")
class SparkleSign(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)
        (self.dir / "key").write_text(base64.b64encode(bytes(range(32))).decode())

    def sign(self, action, value):
        return subprocess.run([sys.executable, SCRIPT, action, self.dir / "key", value], capture_output=True, text=True)

    def test_a_package(self):
        (self.dir / "package").write_bytes(b"a package\n")
        self.assertEqual(self.sign("sign", self.dir / "package").stdout.strip(), PACKAGE)

    def test_a_feed_and_not_twice(self):
        feed = self.dir / "feed.xml"
        feed.write_text(FEED)
        self.assertEqual(self.sign("feed", feed).returncode, 0)
        signed = feed.read_text()
        self.assertIn(f"</rss><!-- sparkle-signatures:\nedSignature: {SIGNED}\n", signed)
        self.assertNotEqual(self.sign("feed", feed).returncode, 0)
        self.assertEqual(feed.read_text(), signed)

    def test_only_the_apps_own_key(self):
        public = "A6EHv/POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg="
        self.assertEqual(self.sign("check", public).returncode, 0)
        self.assertNotEqual(self.sign("check", public.replace("A6", "B6")).returncode, 0)


class NoOpenSSL(unittest.TestCase):
    def test_the_module_imports_without_openssl(self):
        with tempfile.TemporaryDirectory() as empty:
            done = subprocess.run(
                [sys.executable, "-c", "import test_sparkle_sign"],
                cwd=SCRIPT.resolve().parent,
                env={**os.environ, "PATH": empty},
                capture_output=True,
                text=True,
            )
        self.assertEqual(done.returncode, 0, done.stderr)


if __name__ == "__main__":
    unittest.main()
