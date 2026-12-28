//! The ERC options as commands: the level of each kind of violation and the connection matrix.

use super::ErcViolation;
use crate::{no_params, Command, Error, params};
use coppercraft_connect::erc_options::{ErcOptions, KINDS, Level, SLOT_NAMES, UNCONNECTED, kind, slot, slot_named};
use coppercraft_model::sch::PinType;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn all() -> [&'static Command; 5] {
    [&SCH_ERC_OPTIONS, &SCH_ERC_SET_LEVEL, &SCH_ERC_SET_MATRIX, &SCH_ERC_SET_OPTIONS, &SCH_ERC_RESET]
}

/// Takes out of `found`, checked with every level at least a Warning, what `opts` does not report,
/// and gives the rest its level.
pub(super) fn take_not_reported(opts: &ErcOptions, found: &mut Vec<ErcViolation>) -> Vec<ErcViolation> {
    let (mut kept, mut silent) = (vec![], vec![]);
    for mut v in std::mem::take(found) {
        let cell = || v.types.and_then(|t| Some(opts.matrix[slot_named(t[0])?][slot_named(t[1])?]));
        let code = opts.level_of(v.kind).or_else(cell).and_then(Level::report_code);
        v.severity = code.unwrap_or("no_report");
        if code.is_some() { kept.push(v) } else { silent.push(v) }
    }
    *found = kept;
    silent
}

/// Gives `id` a level, or its own again for `Default`.
fn set_level(o: &mut ErcOptions, id: &str, level: &str) -> Result<Option<Level>, Error> {
    if kind(id).is_none() {
        return Err(Error::Refused(format!("`{id}` is not a kind of violation (sch.erc.options lists them under `kinds`)")));
    }
    if level.trim().eq_ignore_ascii_case("default") {
        o.levels.remove(id);
        return Ok(None);
    }
    let l = Level::parse(level).ok_or_else(|| Error::Refused(format!("`{level}` is not a level (No Report, Warning, Error, Fatal Error or Default)")))?;
    o.levels.insert(id.to_string(), l);
    Ok(Some(l))
}

/// A cell of the connection matrix and its level.
#[derive(Deserialize)]
struct Cell {
    a: String,
    b: String,
    level: String,
}

fn set_cell(o: &mut ErcOptions, c: &Cell) -> Result<Level, Error> {
    let slot = |n: &str| slot_named(n).ok_or_else(|| Error::Refused(format!("`{n}` is not a type (Input, IO, Output, Open Collector, Passive, HiZ, Open Emitter, Power, Power Output; Input Port, Output Port, Bidirectional Port, Unspecified Port; the same four with Sheet Entry; Unconnected)")));
    let level = Level::parse(&c.level).ok_or_else(|| Error::Refused(format!("`{}` is not a level (No Report, Warning, Error or Fatal Error)", c.level)))?;
    o.set_slots(slot(&c.a)?, slot(&c.b)?, level);
    Ok(level)
}

cmd!(SCH_ERC_OPTIONS, "sch.erc.options", "ERC Options", "Show the ERC options: the connection matrix and the level of each kind of violation. `matrix` has a row and a column for each of `types` (pin types, port types, sheet entry types, Unconnected), each cell what two of them on one net are reported as: `W` warning, `E` error, `F` fatal, `N` no report. `kinds` lists every kind with Altium's name for it (`label`), the same in plain words, its `group`, its default level (`From matrix` where the matrix decides) and the level in force. `levels` has only the levels set in this project.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.erc.options", v)?;
        let o = ErcOptions::from_params(&s.project.params);
        // Power Output is ours and sits after Altium's 17: show it with the other pins.
        let shown: Vec<usize> = (0..8).chain([slot(PinType::PowerOutput)]).chain(8..=UNCONNECTED).collect();
        let rows: Vec<String> = shown.iter().map(|&a| shown.iter().map(|&b| o.matrix[a][b].letter()).collect()).collect();
        let kinds: Vec<Value> = KINDS.iter().map(|k| {
            let level = |l: Option<Level>| l.map_or("From matrix", Level::name);
            json!({"kind": k.id, "label": k.name, "plain": k.plain, "group": k.group, "default": level(k.level), "level": level(o.level_of(k.id))})
        }).collect();
        Ok(json!({"types": shown.iter().map(|&i| SLOT_NAMES[i]).collect::<Vec<_>>(), "matrix": rows, "levels": o.levels.iter().map(|(k, l)| (k.clone(), l.name())).collect::<BTreeMap<_, _>>(), "kinds": kinds}))
    });

cmd!(SCH_ERC_SET_LEVEL, "sch.erc.set_level", "Set ERC Level", "Choose how a kind of ERC violation is reported (`kind` as in sch.erc output, `level`: No Report, Warning, Error or Fatal Error, or Default to go back to the built-in one). No Report turns the check off. A level set for `unconnected_pin` holds for every pin type; left at its default, the Unconnected cells of the connection matrix say which types are reported. The levels are read from and written to an Altium project file.", edits: true,
    example: json!({"kind": "single_pin_net", "level": "Warning"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { kind: String, level: String }
        let a: A = params("sch.erc.set_level", v)?;
        let mut o = ErcOptions::from_params(&s.project.params);
        let level = set_level(&mut o, &a.kind, &a.level)?;
        o.store(&mut s.project.params);
        Ok(json!({"kind": a.kind, "level": level.map_or("Default", Level::name)}))
    });

cmd!(SCH_ERC_SET_MATRIX, "sch.erc.set_matrix", "Set ERC Connection Matrix Cell", "Choose how two types sharing a net are reported (`a`, `b`: Input, IO, Output, Open Collector, Passive, HiZ, Open Emitter, Power (a supply input) or Power Output (a supply's output) for pins; Input Port, Output Port, Bidirectional Port, Unspecified Port, and the same four with Sheet Entry; Unconnected, against any of these, for one wired to nothing; `level`: No Report, Warning, Error or Fatal Error).", edits: true,
    example: json!({"a": "Output", "b": "Power", "level": "No Report"}),
    run: |s, v| {
        let a: Cell = params("sch.erc.set_matrix", v)?;
        let mut o = ErcOptions::from_params(&s.project.params);
        let level = set_cell(&mut o, &a)?;
        o.store(&mut s.project.params);
        Ok(json!({"a": a.a, "b": a.b, "level": level.name()}))
    });

cmd!(SCH_ERC_SET_OPTIONS, "sch.erc.set_options", "Set ERC Options", "Change several ERC options as one undo step: `levels` gives kinds of violation their level (as sch.erc.set_level does, `Default` included) and `matrix` lists cells of the connection matrix, each `{a, b, level}` as sch.erc.set_matrix takes them. If one of them is wrong, none is changed.", edits: true,
    example: json!({"levels": {"single_pin_net": "Warning", "off_grid": "No Report"}, "matrix": [{"a": "Input Pin", "b": "Unconnected", "level": "Error"}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] levels: BTreeMap<String, String>, #[serde(default)] matrix: Vec<Cell> }
        let a: A = params("sch.erc.set_options", v)?;
        if a.levels.is_empty() && a.matrix.is_empty() {
            return Err(Error::Refused("nothing to set: give `levels`, such as {\"off_grid\": \"No Report\"}, or `matrix`, a list of {\"a\", \"b\", \"level\"}".into()));
        }
        let mut o = ErcOptions::from_params(&s.project.params);
        for (kind, level) in &a.levels {
            set_level(&mut o, kind, level)?;
        }
        for cell in &a.matrix {
            set_cell(&mut o, cell)?;
        }
        o.store(&mut s.project.params);
        Ok(json!({"levels": a.levels.len(), "matrix": a.matrix.len()}))
    });

cmd!(SCH_ERC_RESET, "sch.erc.reset", "Set ERC Options To Defaults", "Put the ERC options back to their defaults: `section` is `error_reporting` (the level of each kind of violation), `connection_matrix` (the pin pairs), or left out for both.", edits: true,
    example: json!({"section": "connection_matrix"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { section: Option<String> }
        let a: A = params("sch.erc.reset", v)?;
        let (levels, matrix) = match a.section.as_deref() {
            None => (true, true),
            Some("error_reporting") => (true, false),
            Some("connection_matrix") => (false, true),
            Some(x) => return Err(Error::Refused(format!("`{x}` is not a section (error_reporting or connection_matrix, or none for both)"))),
        };
        let mut o = ErcOptions::from_params(&s.project.params);
        if levels { o.levels.clear() }
        if matrix { o.matrix = ErcOptions::default().matrix }
        o.store(&mut s.project.params);
        Ok(json!({"error_reporting": levels, "connection_matrix": matrix}))
    });
