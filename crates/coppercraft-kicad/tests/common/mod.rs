#![allow(dead_code)]
//! Test helpers: a unique temp dir, model builders and kicad-cli runners.

use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{Placement, Point, mm, pt};
use coppercraft_model::sch::{self, Pin, PinType, Symbol};
use coppercraft_model::{Id, Param};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

pub fn temp_dir(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("coppercraft-kicad-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The project an example script makes, without the steps that write fab files.
pub fn built(name: &str, script: &str) -> coppercraft_model::Project {
    use serde_json::{Value, json};
    let dir = temp_dir(name);
    let mut steps: Vec<Value> = serde_json::from_str::<Vec<Value>>(script).unwrap();
    steps.retain(|s| !matches!(s["command"].as_str(), Some("project.add_template" | "outjob.run")) && !s["command"].as_str().unwrap().starts_with("export."));
    for s in steps.iter_mut().filter(|c| c["command"] == "project.save") {
        s["params"]["path"] = json!(dir.join(format!("{name}.ccprj")));
    }
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps)).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    s.project
}

/// The boards of the corpus in formats we read.
pub fn corpus() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("COPPERCRAFT_KICAD_CORPUS") else { return vec![] };
    let only = std::env::var("COPPERCRAFT_KICAD_BOARD").unwrap_or_default();
    let (mut open, mut out) = (vec![PathBuf::from(root)], vec![]);
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                open.push(p);
            } else if p.extension().is_some_and(|x| x == "kicad_pcb") && p.to_string_lossy().contains(&only) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub fn kicad_cli() -> Option<PathBuf> {
    static CLI: OnceLock<Option<PathBuf>> = OnceLock::new();
    CLI.get_or_init(|| {
        for c in ["kicad-cli", "/opt/homebrew/bin/kicad-cli", "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"] {
            if kicad_cli_works(Path::new(c)) {
                return Some(PathBuf::from(c));
            }
        }
        None
    })
    .clone()
}

/// Whether `cli` answers `--version` with settings and temp folders of its own.
pub fn kicad_cli_works(cli: &Path) -> bool {
    cli_command(cli).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

pub fn pin(number: &str, at: Point, angle: f64) -> Pin {
    Pin {
        number: number.into(),
        name: number.into(),
        at,
        length: mm(2.54),
        angle,
        electrical: PinType::Passive,
        hidden: false,
        hide_number: false,
        hide_name: false,
        part: 0,
        number_size: 0,
        name_size: 0, hidden_net: None, no_connect: false, own_name: None,
    }
}

/// A two-pin resistor symbol whose wire ends (hot points) are at x = -5.08 and 5.08 mm.
pub fn resistor_symbol() -> Symbol {
    Symbol {
        pins: vec![pin("1", pt(mm(-2.54), 0), 180.0), pin("2", pt(mm(2.54), 0), 0.0)],
        shapes: vec![sch::Shape::Rect { a: pt(mm(-2.54), mm(-1.0)), b: pt(mm(2.54), mm(1.0)), width: mm(0.2), filled: false }],
        ..Default::default()
    }
}

pub fn resistor(designator: &str, value: &str, at: Point, uid: &str) -> sch::Component {
    sch::Component {
        designator: designator.into(),
        part: 1,
        part_count: 1,
        placement: Placement { at, rotation: 0.0, mirror: false },
        symbol: resistor_symbol(),
        lib_ref: "RES".into(),
        description: "Resistor".into(),
        params: vec![Param { name: "Value".into(), value: value.into() }, Param { name: "Tolerance".into(), value: "1%".into() }],
        footprints: vec!["R_0805".into()],
        unique_id: uid.into(),
        shown: None, attrs: Default::default(),
    }
}

pub fn item(id: u64, kind: sch::Kind) -> sch::Item {
    sch::Item { id: Id(id), origin: None, style: Default::default(), kind }
}

pub fn wire(id: u64, a: Point, b: Point) -> sch::Item {
    item(id, sch::Kind::Wire { points: vec![a, b], style: Default::default() })
}

pub fn label(id: u64, at: Point, text: &str) -> sch::Item {
    item(id, sch::Kind::NetLabel(sch::Label { at, text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }))
}

/// A kicad-cli command whose settings and temp folders go when it is dropped.
pub struct CliCommand {
    command: Command,
    root: PathBuf,
}

impl std::ops::Deref for CliCommand {
    type Target = Command;

    fn deref(&self) -> &Command {
        &self.command
    }
}

impl std::ops::DerefMut for CliCommand {
    fn deref_mut(&mut self) -> &mut Command {
        &mut self.command
    }
}

impl Drop for CliCommand {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// kicad-cli with settings and temp folders of its own, so it neither reads nor writes the
/// settings or temporary files of whoever runs it.
pub fn cli_command(cli: &Path) -> CliCommand {
    let root = temp_dir("cli");
    let home = root.join("home");
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    for dir in [home.join("config"), home.join("cache"), home.join("data")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut c = Command::new(cli);
    c.env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("APPDATA", &home)
        .env("LOCALAPPDATA", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("TMPDIR", &tmp)
        .env("TEMP", &tmp)
        .env("TMP", &tmp);
    CliCommand { command: c, root }
}

/// Run kicad-cli and return its output, panicking on spawn failure only.
pub fn run(cli: &Path, args: &[&str]) -> std::process::Output {
    cli_command(cli).args(args).output().expect("spawn kicad-cli")
}

pub fn out_text(o: &std::process::Output) -> String {
    format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// A KiCad DRC report is a JSON object with `violations`, `unconnected_items` and
/// `schematic_parity` arrays.
fn drc_report_json(text: &str) -> Result<serde_json::Value, String> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let bad: Vec<&str> = ["violations", "unconnected_items", "schematic_parity"]
        .into_iter()
        .filter(|list| !json.get(*list).is_some_and(serde_json::Value::is_array))
        .collect();
    if bad.is_empty() {
        Ok(json)
    } else {
        Err(format!("expected a JSON object with violations, unconnected_items and schematic_parity arrays (missing or wrong: {})", bad.join(", ")))
    }
}

/// Read the report as it is now. `Err(None)` means there is no report yet; `Err(Some(e))` says
/// why what is there is not a complete report.
fn read_drc_report(report: &Path) -> Result<serde_json::Value, Option<String>> {
    match std::fs::read_to_string(report) {
        Ok(text) => drc_report_json(&text).map_err(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(None),
        Err(e) => Err(Some(e.to_string())),
    }
}

/// Read the final report once the child has stopped, requiring a complete DRC report.
fn final_drc_report(report: &Path, output: &str) -> serde_json::Value {
    let text = match std::fs::read_to_string(report) {
        Ok(text) => text,
        Err(e) => panic!("kicad-cli pcb drc wrote no report {}: {e}\n{output}", report.display()),
    };
    match drc_report_json(&text) {
        Ok(json) => json,
        Err(e) => panic!("KiCad's DRC report {} is not JSON (or is incomplete): {e}\n{output}", report.display()),
    }
}

/// KiCad's design check of `board`, requiring a fresh complete report from a successful run that
/// loaded it. kicad-cli 10 can hang while quitting after writing the report, so once the report is
/// whole the child is given a short time to exit and then stopped and reaped, except a `--save-board`
/// run, which must exit cleanly so the board save finishes.
pub fn drc_report(cli: &Path, board: &Path, report: &Path, flags: &[&str]) -> serde_json::Value {
    drc_report_within(cli, board, report, flags, std::time::Duration::from_secs(120))
}

/// [`drc_report`] that also returns what the run wrote, for tests that read its output.
pub fn drc_report_output(cli: &Path, board: &Path, report: &Path, flags: &[&str]) -> (serde_json::Value, String) {
    drc_report_run(cli, board, report, flags, std::time::Duration::from_secs(120))
}

/// [`drc_report`] with a timeout of the caller's choosing, for tests of this helper.
pub fn drc_report_within(cli: &Path, board: &Path, report: &Path, flags: &[&str], timeout: std::time::Duration) -> serde_json::Value {
    drc_report_run(cli, board, report, flags, timeout).0
}

fn drc_report_run(cli: &Path, board: &Path, report: &Path, flags: &[&str], timeout: std::time::Duration) -> (serde_json::Value, String) {
    match std::fs::remove_file(report) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("cannot remove the old KiCad DRC report {}: {e}", report.display()),
    }
    let mut args = vec!["pcb", "drc", "--format", "json"];
    args.extend_from_slice(flags);
    args.extend(["-o", report.to_str().unwrap(), board.to_str().unwrap()]);
    let dir = temp_dir("drc-output");
    let stdout_path = dir.join("stdout");
    let stderr_path = dir.join("stderr");
    let stdout = std::fs::File::create(&stdout_path).unwrap_or_else(|e| panic!("cannot make {}: {e}", stdout_path.display()));
    let stderr = std::fs::File::create(&stderr_path).unwrap_or_else(|e| panic!("cannot make {}: {e}", stderr_path.display()));
    let mut command = cli_command(cli);
    let mut child = match command.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::from(stdout)).stderr(std::process::Stdio::from(stderr)).spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            panic!("cannot run kicad-cli pcb drc on {}: {e}", board.display());
        }
    };
    let output = || {
        let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        format!("{}\n{}", read(&stdout_path), read(&stderr_path))
    };
    let save_board = flags.contains(&"--save-board");
    let grace = std::time::Duration::from_secs(1);
    let started = std::time::Instant::now();
    let mut whole_at: Option<std::time::Instant> = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let text = output();
                let _ = std::fs::remove_dir_all(&dir);
                panic!("could not wait for kicad-cli pcb drc on {}: {e}\n{text}", board.display());
            }
        }
        match read_drc_report(report) {
            Ok(_) => {
                if whole_at.is_none() {
                    whole_at = Some(std::time::Instant::now());
                }
            }
            Err(_) => whole_at = None,
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            let text = output();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(!text.contains("Failed to load"), "kicad-cli pcb drc could not load {}: {text}", board.display());
            match read_drc_report(report) {
                Ok(_) => panic!("kicad-cli pcb drc timed out on {} after {:.1}s with a complete report {} and no clean exit: {text}", board.display(), timeout.as_secs_f64(), report.display()),
                Err(detail) => {
                    let detail = detail.map(|e| format!(" (incomplete report {}: {e})", report.display())).unwrap_or_else(|| format!(" (no report {})", report.display()));
                    panic!("kicad-cli pcb drc timed out on {} after {:.1}s without a complete report{}: {text}", board.display(), timeout.as_secs_f64(), detail)
                }
            }
        }
        if !save_board && whole_at.is_some_and(|at| at.elapsed() >= grace) {
            let _ = child.kill();
            let _ = child.wait();
            let text = output();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(!text.contains("Failed to load"), "kicad-cli pcb drc could not load {}: {text}", board.display());
            return (final_drc_report(report, &text), text);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let output = output();
    if !status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("kicad-cli pcb drc failed on {} ({status}): {output}", board.display());
    }
    if output.contains("Failed to load") {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("kicad-cli pcb drc could not load {}: {output}", board.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
    (final_drc_report(report, &output), output)
}

/// Net name and its (ref, pin) nodes from a KiCad s-expression netlist.
pub fn netlist(cli: &Path, sch: &Path, out: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let o = run(cli, &["sch", "export", "netlist", "--format", "kicadsexpr", "-o", out.to_str().unwrap(), sch.to_str().unwrap()]);
    assert!(o.status.success(), "netlist failed: {}", out_text(&o));
    let text = std::fs::read_to_string(out).expect("netlist file");
    let root: Node = sexpr::parse(&text).expect("netlist parses");
    let nets = root.find("nets").expect("nets");
    nets.find_all("net")
        .map(|n| {
            let name = n.find("name").and_then(|x| x.arg(0)).unwrap_or("").to_string();
            let nodes = n
                .find_all("node")
                .map(|d| (d.find("ref").and_then(|x| x.arg(0)).unwrap_or("").to_string(), d.find("pin").and_then(|x| x.arg(0)).unwrap_or("").to_string()))
                .collect();
            (name, nodes)
        })
        .collect()
}

/// KiCad's own electrical check of `sch`. kicad-cli 10 writes the report and then can hang while it
/// quits, so it is stopped once the report is whole.
pub fn erc_report(cli: &Path, sch: &Path, out: &Path) -> serde_json::Value {
    let _ = std::fs::remove_file(out);
    let args = ["sch", "erc", "--format", "json", "--severity-all", "-o", out.to_str().unwrap(), sch.to_str().unwrap()];
    let mut command = cli_command(cli);
    let mut child = command.args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().expect("spawn kicad-cli");
    let start = std::time::Instant::now();
    loop {
        let ended = child.try_wait().expect("wait").is_some();
        let report = std::fs::read_to_string(out).ok().and_then(|t| serde_json::from_str(&t).ok());
        if report.is_some() || ended || start.elapsed().as_secs() > 120 {
            let _ = child.kill();
            let _ = child.wait();
            return report.unwrap_or_else(|| panic!("kicad-cli gave no report on {}", sch.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
