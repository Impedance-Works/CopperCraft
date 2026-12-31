"""The build numbers, and when a beta is made, offered and removed."""
import contextlib, io, json, sys, tempfile, unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import betas, build_number

TIP, OTHER = "a" * 40, "b" * 40


def feed(build):
    return f'<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><sparkle:version>{build}</sparkle:version></rss>'


def release(tag, prerelease=True, draft=False):
    return {"tagName": tag, "isPrerelease": prerelease, "isDraft": draft}


class Gh:
    """Stands in for git and gh: answers the questions and notes what would be changed."""

    def __init__(self, releases=(), offered=None, tags=""):
        self.releases, self.offered, self.tags, self.done = list(releases), offered, tags, []

    def __call__(self, *command):
        if command[:3] == ("gh", "release", "list"):
            return json.dumps(self.releases)
        if command[:3] == ("gh", "release", "view"):
            return json.dumps({"assets": [{"name": "feed.xml"}] if self.offered else []})
        if command[:3] == ("gh", "release", "download"):
            return self.offered
        if command[:2] == ("git", "ls-remote"):
            return self.tags if "--tags" in command else f"{TIP}\trefs/heads/staging\n"
        if command[:3] == ("gh", "release", "create"):
            self.releases.append(release(command[3]))
        if command[:3] == ("gh", "release", "delete"):
            self.releases = [r for r in self.releases if r["tagName"] != command[3]]
        self.done.append(command)
        return ""


def quietly(function, *args, **named):
    with contextlib.redirect_stdout(io.StringIO()):
        function(*args, **named)


class BuildNumber(unittest.TestCase):
    def test_it_rises_with_the_clock_and_fits_each_system(self):
        first = datetime(2026, 12, 31, 23, 59, tzinfo=timezone.utc)
        builds = [build_number.build(first + timedelta(minutes=n)) for n in (0, 1, 2)]
        self.assertEqual(builds, ["2026.12.31.625599", "2027.01.01.625600", "2027.01.01.625601"])
        # A Mac reads the number as three, the first of at most four digits; this holds for over a century.
        last = int(build_number.build(datetime(2150, 1, 1, tzinfo=timezone.utc)).split(".")[-1])
        self.assertLessEqual(last // 10000 + 1, 9999)


class Start(unittest.TestCase):
    def test_a_beta_starts_only_when_staging_moved(self):
        tagged = Gh(tags=f"{TIP}\trefs/tags/v2027.01.01.625600-beta\n")
        quietly(betas.start, tagged)
        self.assertEqual(tagged.done, [])
        # A release tag on the newest commit is no beta.
        moved = Gh(tags=f"{OTHER}\trefs/tags/v2027.01.01.625600-beta\n{TIP}\trefs/tags/v0.3.0\n")
        quietly(betas.start, moved)
        self.assertEqual(moved.done, [("gh", "workflow", "run", "beta.yml", "--ref", "staging")])


class Publish(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dist = Path(folder.name)
        (self.dist / "feed.xml").write_text(feed("63.56.10"))

    def publish(self, gh):
        quietly(betas.publish, self.dist, "v2027.01.01.625600-beta", TIP, call=gh)
        return [c[2:5] for c in gh.done]

    def test_the_first_beta_makes_the_pointer_and_offers_itself(self):
        gh = Gh()
        done = self.publish(gh)
        self.assertEqual([c[:2] for c in done], [("create", "v2027.01.01.625600-beta"), ("create", "updates-staging"), ("upload", "updates-staging")])
        for command in gh.done[:2]:
            self.assertIn("--prerelease", command)
            self.assertIn("--latest=false", command)

    def test_the_channel_never_goes_back(self):
        for offered, moves in ("63.56.9", True), ("63.56.10", False), ("63.57.0", False):
            done = self.publish(Gh([release("updates-staging")], feed(offered)))
            self.assertEqual("upload" in [c[0] for c in done], moves, offered)

    def test_starting_again_makes_no_second_release(self):
        done = self.publish(Gh([release("v2027.01.01.625600-beta"), release("updates-staging")]))
        self.assertEqual([c[0] for c in done], ["upload"])

    def test_only_old_betas_are_removed(self):
        old = [release(f"v2026.12.31.{625000 + n}-beta") for n in range(12)]
        keep = [release("v0.3.0", prerelease=False), release("v0.1.0-beta"), release("updates-staging"),
                release("v2026.12.30.1-beta", draft=True), release("v2026.12.29.2-beta", prerelease=False)]
        done = self.publish(Gh(old + keep))
        self.assertEqual([c[1] for c in done if c[0] == "delete"], [f"v2026.12.31.{625000 + n}-beta" for n in (2, 1, 0)])


if __name__ == "__main__":
    unittest.main()
