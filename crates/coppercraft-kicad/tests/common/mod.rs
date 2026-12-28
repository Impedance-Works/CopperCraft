#![allow(dead_code)]
//! Test helpers: a unique temp dir, model builders and kicad-cli runners.

use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{Placement, Point, mm, pt};
use coppercraft_model::sch::{self, Pin, PinType, Symbol};
use coppercraft_model::{Id, Param};
use std::path::{Path, PathBuf};
use std::process::Command;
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
    for c in ["kicad-cli", "/opt/homebrew/bin/kicad-cli", "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"] {
        if Command::new(c).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return Some(PathBuf::from(c));
        }
    }
    None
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

/// kicad-cli with a home of its own, so it neither reads nor writes the settings of whoever runs it.
pub fn cli_command(cli: &Path) -> Command {
    let home = std::env::temp_dir().join("coppercraft-kicad-home");
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new(cli);
    c.env("HOME", home);
    c
}

/// Run kicad-cli and return its output, panicking on spawn failure only.
pub fn run(cli: &Path, args: &[&str]) -> std::process::Output {
    cli_command(cli).args(args).output().expect("spawn kicad-cli")
}

pub fn out_text(o: &std::process::Output) -> String {
    format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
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
    let mut child = cli_command(cli).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().expect("spawn kicad-cli");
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
