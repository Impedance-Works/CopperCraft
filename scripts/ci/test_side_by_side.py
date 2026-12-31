"""python3 -m unittest discover -s scripts/ci

Runs a small workspace of its own with cargo, so it needs Rust."""
import os, re, shutil, subprocess, sys, tempfile, unittest
from pathlib import Path
import side_by_side

TESTS = {
    # Each waits for the other's file: they only pass at the same time.
    "one": '#[test] fn meets() { meet("one", "two"); }',
    "two": '#[test] fn meets() { meet("two", "one"); } #[test] #[ignore] fn later() {}',
    "timed": '#[test] fn quick() { assert!(!shared("busy").exists()); }\n#[test] fn other() {}',
    "temp": '#[test] fn own_folder() { let f = std::env::temp_dir().join("same"); assert!(!f.exists()); std::fs::write(f, "").unwrap(); }',
    "temp2": '#[test] fn own_folder() { let f = std::env::temp_dir().join("same"); assert!(!f.exists()); std::fs::write(f, "").unwrap(); }',
    "slow": '#[test] fn busy() { std::fs::write(shared("busy"), "").unwrap(); std::thread::sleep(std::time::Duration::from_millis(700)); std::fs::remove_file(shared("busy")).unwrap(); }',
}
HELP = """
#[allow(dead_code)] fn shared(n: &str) -> std::path::PathBuf { std::path::Path::new(&std::env::var("SHARED").unwrap()).join(n) }
#[allow(dead_code)] fn meet(me: &str, other: &str) {
    std::fs::write(shared(me), "").unwrap();
    for _ in 0..400 { if shared(other).exists() { return; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    panic!("{other} never ran");
}
"""


@unittest.skipUnless(shutil.which("cargo"), "needs cargo")
class SideBySide(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name).resolve() / "work"
        (self.dir / "small/tests").mkdir(parents=True)
        (self.dir / "shared").mkdir()
        (self.dir / "small/src").mkdir()
        (self.dir / "Cargo.toml").write_text('[workspace]\nmembers = ["small"]\nresolver = "2"\n')
        (self.dir / "small/Cargo.toml").write_text('[package]\nname = "small"\nversion = "0.1.0"\nedition = "2021"\n')
        (self.dir / "small/src/lib.rs").write_text("//! ```\n//! assert_eq!(small::two(), 2);\n//! ```\npub fn two() -> u32 { 2 }\n")

    def go(self, tests, alone={}, options=(), at_once=2, quiet=side_by_side.QUIET):
        for name, text in tests.items():
            (self.dir / f"small/tests/{name}.rs").write_text(HELP + text)
        env = {**os.environ, "SHARED": str(self.dir / "shared"), "CARGO_TARGET_DIR": str(self.dir / "target")}
        env.pop("RUSTC_WRAPPER", None)
        code = f"import sys; sys.path.insert(0, {str(Path(side_by_side.__file__).parent)!r}); import side_by_side; side_by_side.QUIET = {quiet}; sys.exit(side_by_side.main(sys.argv[1:], {alone!r}))"
        r = subprocess.run([sys.executable, "-c", code, "--at-once", str(at_once), "--workspace", "--no-fail-fast", *options], cwd=self.dir, env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        return r.returncode, r.stdout

    def test_programs_run_together_and_the_named_tests_alone(self):
        code, said = self.go(TESTS, {"small/tests/timed.rs": ["quick"]})
        self.assertEqual(code, 0, said)
        # The library is the seventh program, with no tests. cargo itself reports the test in the documentation.
        self.assertIn("\n7 passed, 0 failed, 1 ignored in 7 programs:", said)
        self.assertRegex(said, r"Doc-tests small\n\nrunning 1 test\n.*\.\.\. ok")
        self.assertEqual(len(re.findall(r"^test quick \.\.\. ok$", said, re.M)), 1)
        self.assertEqual(len(re.findall(r"^test other \.\.\. ok$", said, re.M)), 1)
        self.assertGreater(said.index("test quick ... ok"), said.index("test busy ... ok"))

    def test_failures_are_whole_and_count(self):
        many = "for i in 0..500 { println!(\"line {i}\"); }"
        code, said = self.go({
            "bad": f'#[test] fn wrong() {{ {many} assert_eq!(1, 2, "one is not two"); }} #[test] fn right() {{}}',
            "good": "#[test] fn right() {}",
            "crash": '#[test] fn dies() { std::process::abort(); }',
            "leaves": "#[test] fn goes() { std::process::exit(0); }",
        })
        self.assertEqual(code, 101, said)
        self.assertIn("".join(f"line {i}\n" for i in range(500)), said)
        self.assertIn("one is not two", said)
        end = said[said.index("The slowest programs"):]
        self.assertIn("2 passed, 1 failed, 0 ignored in 5 programs", end)
        self.assertIn("error: small/tests/bad.rs: exit code 101", end)
        self.assertIn("error: small/tests/crash.rs: ended by SIGABRT", end)
        self.assertIn("error: small/tests/leaves.rs: stopped without a result", end)
        self.assertNotIn("good.rs:", end)
        self.assertEqual(len(re.findall(r"^ *Running .*crash\.rs", said, re.M)), 1, "nothing is tried again")

    def test_a_program_that_does_not_end_is_named(self):
        wait = "#[test] fn waits() { std::thread::sleep(std::time::Duration::from_millis(3500)); }"
        code, said = self.go({"long": wait, "quick": "#[test] fn right() {}"}, quiet=1)
        self.assertEqual(code, 0, said)
        notes = re.findall(r"^No test program has ended for a while\. Still running: (.*)$", said, re.M)
        self.assertGreaterEqual(len(notes), 2, "said again while it goes on")
        self.assertRegex(notes[-1], r"^small/tests/long\.rs \(\d+ s\)$")
        self.assertLess(said.index("Still running: small/tests/long.rs"), said.index("test waits ... ok"))
        code, said = self.go({})
        self.assertNotIn("Still running", said)

    def test_a_name_that_is_gone_is_an_error(self):
        code, said = self.go({"timed": "#[test] fn renamed() {}"}, {"small/tests/timed.rs": ["quick"]})
        self.assertEqual(code, 101, said)
        self.assertIn("has 0 of the 1 tests that ALONE", said)

    def test_options_reach_the_programs(self):
        code, said = self.go({"loud": '#[test] fn talks() { println!("hello from it"); }'}, options=["--", "--show-output"])
        self.assertEqual(code, 0, said)
        self.assertIn("hello from it", said)

    def test_what_does_not_compile_or_document_fails(self):
        (self.dir / "small/src/lib.rs").write_text("//! ```\n//! assert_eq!(small::two(), 3);\n//! ```\npub fn two() -> u32 { 2 }\n")
        code, said = self.go({"good": "#[test] fn right() {}"})
        self.assertEqual(code, 101, said)
        self.assertIn("error: a documentation test failed", said)
        code, said = self.go({"good": "#[test] fn right() { nothing(); }"})
        self.assertEqual(code, 101, said)
        self.assertIn("cannot find function `nothing`", said)


class Alone(unittest.TestCase):
    def test_every_program_it_names_is_there(self):
        root = Path(__file__).parents[2]
        for source in [*side_by_side.ALONE, *side_by_side.FIRST]:
            self.assertTrue((root / source).is_file(), source)


if __name__ == "__main__":
    unittest.main()
