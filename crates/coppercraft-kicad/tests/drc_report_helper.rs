#![cfg(unix)]
//! Synthetic checks for the KiCad DRC report helper: fresh complete reports, hangs, non-zero
//! exits, bounded timeouts, output and child cleanup.

mod common;

use common::{drc_report, drc_report_within, temp_dir};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A fake kicad-cli that parses `-o`, the board path and `--save-board`, then runs `body` with
/// `out`, `board`, `outdir` and `save` set.
fn fake_cli(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("kicad-cli");
    let script = format!(
        r#"#!/bin/sh
out=
board=
save=
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    out="$2"
    shift 2
  elif [ "$1" = "--format" ]; then
    shift 2
  else
    if [ "$1" = "--save-board" ]; then save=1; fi
    board="$1"
    shift
  fi
done
outdir=${{out%/*}}
{body}
"#
    );
    let tmp = dir.join("kicad-cli.tmp");
    std::fs::write(&tmp, script).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Copied by another process: a file this one had open for writing can still be open in a child
    // another test is just starting, and Linux then refuses to run it ("Text file busy").
    assert!(std::process::Command::new("cp").arg("-p").arg(&tmp).arg(&path).status().unwrap().success());
    std::fs::remove_file(&tmp).unwrap();
    path
}

fn panicked(f: impl FnOnce()) -> String {
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).expect_err("expected a panic");
    if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = err.downcast_ref::<&str>() {
        (*s).to_string()
    } else {
        String::new()
    }
}

#[test]
fn a_normal_run_returns_its_report() {
    let dir = temp_dir("drc-helper-ok");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let json = drc_report(&cli, &board, &report, &["--severity-all"]);
    assert_eq!(json["violations"].as_array().unwrap().len(), 0);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_with_a_complete_report_times_out_and_is_reaped() {
    let dir = temp_dir("drc-helper-hang");
    let cli = fake_cli(&dir, r#"printf '%s\n' "$$" > "$outdir/pid"
printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("complete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(3), "helper waited for the hung child: {:?}", started.elapsed());
    assert!(report.is_file(), "the complete report is kept");
    let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
    let pid = pid.trim();
    let alive = std::process::Command::new("kill")
        .args(["-0", pid])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run kill")
        .success();
    assert!(!alive, "the kicad-cli child {pid} was not reaped");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_nonzero_exit_fails_even_after_a_complete_report() {
    let dir = temp_dir("drc-helper-status");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
printf '%s\n' 'board could not be checked' >&2
exit 3"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("failed") && said.contains("3") && said.contains("board could not be checked"), "{said}");
    assert!(report.is_file(), "the report written by the failed run is kept");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_failed_load_is_not_a_clean_report() {
    let dir = temp_dir("drc-helper-load");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
printf '%s\n' 'Failed to load board' >&2
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("could not load") && said.contains("Failed to load board"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_stale_report_is_removed_before_the_run() {
    let dir = temp_dir("drc-helper-stale");
    let cli = fake_cli(&dir, "exit 0");
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    std::fs::write(&report, r#"{"violations":[{"type":"stale"}]}"#).unwrap();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("wrote no report") && said.contains("drc.json"), "{said}");
    assert!(!report.exists(), "the stale report was left behind");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_incomplete_report_written_at_exit_fails() {
    let dir = temp_dir("drc-helper-partial");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("not JSON (or is incomplete)") && said.contains("drc.json"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_with_an_incomplete_report_times_out() {
    let dir = temp_dir("drc-helper-incomplete-hang");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[' > "$out"
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("incomplete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_with_no_report_times_out() {
    let dir = temp_dir("drc-helper-timeout");
    let cli = fake_cli(&dir, "exec sleep 5");
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("no report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_writing_an_empty_object_times_out() {
    let dir = temp_dir("drc-helper-empty-object-hang");
    let cli = fake_cli(&dir, r#"printf '%s' '{}' > "$out"
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("incomplete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_writing_null_times_out() {
    let dir = temp_dir("drc-helper-null-hang");
    let cli = fake_cli(&dir, r#"printf '%s' 'null' > "$out"
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("incomplete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_child_replacing_a_complete_report_with_a_truncated_one_fails() {
    let dir = temp_dir("drc-helper-truncated-replace");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 0.15
printf '%s' '{"violations":[' > "$out"
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("incomplete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_complete_report_replaced_before_exit_is_reread() {
    let dir = temp_dir("drc-helper-reread");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 0.15
printf '%s' '{"violations":[{"type":"later"}],"unconnected_items":[],"schematic_parity":[]}' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let json = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    assert_eq!(json["violations"][0]["type"], "later");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_child_writing_much_stderr_does_not_block() {
    let dir = temp_dir("drc-helper-output");
    let cli = fake_cli(&dir, r#"yes "stderr noise" | head -n 10000 >&2
printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let json = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(10));
    assert_eq!(json["violations"].as_array().unwrap().len(), 0);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn save_board_runs_keep_the_flag_and_let_the_board_save() {
    let dir = temp_dir("drc-helper-save-board");
    let cli = fake_cli(&dir, r#"printf '%s' "$save" > "$outdir/save-flag"
printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
if [ "$save" = "1" ]; then
  sleep 0.5
  printf '%s' 'saved board' > "$board"
fi
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "original board").unwrap();
    let report = dir.join("drc.json");
    let json = drc_report_within(&cli, &board, &report, &["--refill-zones", "--save-board"], Duration::from_secs(5));
    assert_eq!(json["violations"].as_array().unwrap().len(), 0);
    assert_eq!(std::fs::read_to_string(dir.join("save-flag")).unwrap(), "1");
    assert_eq!(std::fs::read_to_string(&board).unwrap(), "saved board");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_invalid_final_report_written_at_exit_fails() {
    let dir = temp_dir("drc-helper-invalid-final");
    let cli = fake_cli(&dir, r#"printf '%s' '{}' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("not JSON (or is incomplete)") && said.contains("violations") && said.contains("drc.json"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_complete_report_replaced_with_invalid_final_json_before_exit_fails() {
    let dir = temp_dir("drc-helper-invalid-final-replaced");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 0.15
printf '%s' '{}' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("not JSON (or is incomplete)") && said.contains("violations") && said.contains("drc.json"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_complete_report_replaced_with_broken_final_json_before_exit_fails() {
    let dir = temp_dir("drc-helper-broken-final-replaced");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 0.15
printf '%s' '{"violations":[' > "$out"
exit 0"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("not JSON (or is incomplete)") && said.contains("drc.json"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_late_nonzero_exit_more_than_a_second_after_a_complete_report_fails() {
    let dir = temp_dir("drc-helper-late-status");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 1.2
printf '%s\n' 'board could not be checked' >&2
exit 3"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
    });
    assert!(said.contains("failed") && said.contains("3") && said.contains("board could not be checked"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_syntactically_valid_report_with_the_wrong_structure_fails() {
    for text in [
        r#"{"violations":[]}"#,
        r#"{"violations":{},"unconnected_items":[],"schematic_parity":[]}"#,
        r#"{"violations":[],"unconnected_items":[],"schematic_parity":{}}"#,
    ] {
        let dir = temp_dir("drc-helper-wrong-structure");
        let script = format!("printf '%s' '{text}' > \"$out\"\nexit 0");
        let cli = fake_cli(&dir, &script);
        let board = dir.join("board.kicad_pcb");
        std::fs::write(&board, "board").unwrap();
        let report = dir.join("drc.json");
        let said = panicked(|| {
            let _ = drc_report_within(&cli, &board, &report, &[], Duration::from_secs(5));
        });
        assert!(said.contains("not JSON (or is incomplete)") && said.contains("violations") && said.contains("drc.json"), "{text}: {said}");
        std::fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn a_save_board_run_must_exit_cleanly_after_a_complete_report() {
    let dir = temp_dir("drc-helper-save-board-fail");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 1.2
if [ "$save" = "1" ]; then
  printf '%s' 'saved board' > "$board"
fi
printf '%s\n' 'could not save board' >&2
exit 4"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "original board").unwrap();
    let report = dir.join("drc.json");
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &["--refill-zones", "--save-board"], Duration::from_secs(5));
    });
    assert!(said.contains("failed") && said.contains("4") && said.contains("could not save board"), "{said}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_hung_save_board_run_times_out_after_a_complete_report() {
    let dir = temp_dir("drc-helper-save-board-hang");
    let cli = fake_cli(&dir, r#"printf '%s' '{"violations":[],"unconnected_items":[],"schematic_parity":[]}' > "$out"
sleep 0.2
if [ "$save" = "1" ]; then
  printf '%s' 'saved board' > "$board"
fi
exec sleep 5"#);
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, "original board").unwrap();
    let report = dir.join("drc.json");
    let started = Instant::now();
    let said = panicked(|| {
        let _ = drc_report_within(&cli, &board, &report, &["--refill-zones", "--save-board"], Duration::from_secs(1));
    });
    assert!(said.contains("timed out") && said.contains("complete report") && said.contains("drc.json"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "helper did not time out: {:?}", started.elapsed());
    assert_eq!(std::fs::read_to_string(&board).unwrap(), "saved board");
    std::fs::remove_dir_all(dir).ok();
}
