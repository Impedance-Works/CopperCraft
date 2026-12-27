#![allow(dead_code)]
//! Small KiCad schematics made for tests. Places are in steps of 2.54 mm.

use std::cell::Cell;
use std::fmt::Write;
use std::path::Path;

pub const FONT: &str = "(effects (font (size 1.27 1.27)))";

thread_local!(static NEXT: Cell<u32> = const { Cell::new(1) });

pub fn uuid() -> String {
    NEXT.set(NEXT.get() + 1);
    format!("00000000-0000-4000-8000-{:012}", NEXT.get())
}

fn mm(v: f64) -> f64 {
    (v * 254.0).round() / 100.0
}

/// A pin `at` that far along X in steps, pointing right.
pub fn pin(kind: &str, at: f64, name: &str, number: &str, more: &str) -> String {
    format!("(pin {kind} line (at {} 0 0) (length 1.27) {more} (name \"{name}\" {FONT}) (number \"{number}\" {FONT}))", mm(at))
}

/// A symbol of the library `T`: what is in each unit (0 is in all).
pub fn symbol(name: &str, more: &str, units: &[(u32, String)]) -> String {
    let fields: String = [("Reference", "U"), ("Value", name), ("Footprint", ""), ("Datasheet", "")].iter().map(|(n, v)| format!("(property \"{n}\" \"{v}\" (at 0 0 0) {FONT})")).collect();
    let units: String = units.iter().map(|(u, s)| format!("(symbol \"{name}_{u}_1\" {s})")).collect();
    format!("(symbol \"T:{name}\" {more} (pin_names (offset 0)) (exclude_from_sim no) (in_bom yes) (on_board yes) {fields} {units})")
}

pub fn power(name: &str, more: &str) -> String {
    symbol(name, &format!("(power{more})"), &[(1, pin("power_in", 0.0, "~", "1", "").replace("1.27)", "0)").replacen("0 0)", "0 90)", 1))])
}

/// A sheet file.
pub struct Page {
    pub id: String,
    pub body: String,
    /// The page number it has as a top sheet.
    pub number: u32,
}

impl Page {
    pub fn new() -> Page {
        Page { id: uuid(), body: String::new(), number: 1 }
    }

    pub fn add(&mut self, text: &str) -> &mut Page {
        self.body.push_str(text);
        self.body.push('\n');
        self
    }

    pub fn wire(&mut self, a: (f64, f64), b: (f64, f64)) -> &mut Page {
        self.line("wire", a, b)
    }

    pub fn line(&mut self, kind: &str, a: (f64, f64), b: (f64, f64)) -> &mut Page {
        self.add(&format!("({kind} (pts (xy {} {}) (xy {} {})) (stroke (width 0) (type default)) (uuid \"{}\"))", mm(a.0), mm(a.1), mm(b.0), mm(b.1), uuid()))
    }

    pub fn label(&mut self, kind: &str, text: &str, at: (f64, f64), angle: i32) -> &mut Page {
        let shape = if kind == "label" { "" } else { "(shape input)" };
        self.add(&format!("({kind} \"{text}\" {shape} (at {} {} {angle}) {FONT} (uuid \"{}\"))", mm(at.0), mm(at.1), uuid()))
    }

    /// A symbol with its designator and more for each path of `uses`.
    pub fn part(&mut self, lib: &str, at: (f64, f64), unit: u32, more: &str, uses: &[(&str, &str, &str)]) -> &mut Page {
        let mut paths = String::new();
        for (path, name, more) in uses {
            write!(paths, "(path \"{path}\" (reference \"{name}\") (unit {unit}) {more})").unwrap();
        }
        let (x, y) = (mm(at.0), mm(at.1));
        let value = if more.contains("\"Value\"") { String::new() } else { format!("(property \"Value\" \"{lib}\" (at {x} {y} 0) {FONT})") };
        let flags: String = ["in_bom yes", "on_board yes", "dnp no"].iter().filter(|f| !more.contains(f.split(' ').next().unwrap())).map(|f| format!("({f})")).collect();
        self.add(&format!(
            "(symbol (lib_id \"T:{lib}\") (at {x} {y} 0) (unit {unit}) (exclude_from_sim no) {flags} (uuid \"{}\") (property \"Reference\" \"{}\" (at {x} {y} 0) {FONT}) {value} {more} (instances (project \"p\" {paths})))",
            uuid(), uses[0].1
        ))
    }

    /// A sheet symbol four steps wide with its pins down its left side. Returns its uuid.
    pub fn sheet(&mut self, name: &str, file: &str, at: (f64, f64), more: &str, pins: &[&str]) -> String {
        let id = uuid();
        let (x, y) = (mm(at.0), mm(at.1));
        let pins: String = pins.iter().enumerate().map(|(i, n)| format!("(pin \"{n}\" input (at {x} {} 180) {FONT} (uuid \"{}\"))", mm(at.1 + 1.0 + i as f64), uuid())).collect();
        let flags: String = ["in_bom yes", "on_board yes", "dnp no"].iter().filter(|f| !more.contains(f.split(' ').next().unwrap())).map(|f| format!("({f})")).collect();
        self.add(&format!("(sheet (at {x} {y}) (size {} {}) (exclude_from_sim no) {flags} {more} (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid \"{id}\") (property \"Sheetname\" \"{name}\" (at {x} {y} 0) {FONT}) (property \"Sheetfile\" \"{file}\" (at {x} {y} 0) {FONT}) {pins})", mm(4.0), mm(6.0)));
        id
    }

    pub fn save(&self, to: &Path, symbols: &[String]) {
        let text = format!("(kicad_sch (version 20260306) (generator \"test\") (generator_version \"10.0\") (uuid \"{}\") (paper \"A4\")\n(lib_symbols {})\n{}(sheet_instances (path \"/\" (page \"{}\"))) (embedded_fonts no))\n", self.id, symbols.join("\n"), self.body, self.number);
        std::fs::write(to, text).unwrap();
    }
}
