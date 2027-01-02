//! Schematic drawing style checks: advice for agents after drawing a sheet, not part of ERC or
//! `design.check` and not a warning in the desktop app.

use super::check::loc;
use crate::sch_snap::{on_grid, pin_ends, snap};
use crate::{Command, Error, Session, params};
use coppercraft_model::geom::Point;
use coppercraft_model::{Project, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_STYLE_CHECK]
}

const KINDS: [&str; 10] = ["supply_not_up", "ground_not_down", "active_low_name", "active_low_pin_name", "portrait_sheet", "interface_without_harness", "supply_name", "off_grid", "sheet_without_symbol", "ports_right_to_left"];
const GRID: i64 = 100 * 25_400;
const INTERFACES: [&str; 13] = ["USB", "HDMI", "MIPI", "CSI", "DSI", "SPI", "QSPI", "SD", "JTAG", "ETH", "RMII", "PCIE", "DP"];
const DIFF_INTERFACES: [&str; 3] = ["USB", "HDMI", "MIPI"];

cmd!(SCH_STYLE_CHECK, "sch.style.check", "Check Schematic Style", "Check how a schematic is drawn, as advice for an agent after drawing it (not an electrical check: it is not part of sch.erc or design.check, and the desktop app shows no warning for it). Optional `sheet` checks only that sheet. Findings name the object and sheet and give a `fix`; `counts` has the number of each kind. Checked: supplies point up and grounds down, active-low names have an overbar, portrait sheets, interface signals that should be bundled in a harness, voltage supply names written as +5V0, pins and wire corners off the 100 mil grid, sheets with no sheet symbol on the top sheet, and input ports to the right of output ports.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize> }
        let a: A = params("sch.style.check", v)?;
        if let Some(i) = a.sheet && i >= s.project.sheets.len() {
            return Err(Error::Refused(format!("no sheet {i} (the project has {})", s.project.sheets.len())));
        }
        let chosen: Vec<usize> = match a.sheet { Some(i) => vec![i], None => (0..s.project.sheets.len()).collect() };
        let mut style = Style { findings: vec![], counts: KINDS.iter().map(|&k| (k, 0)).collect() };
        style.check(s, &chosen);
        Ok(json!({"findings": style.findings, "counts": style.counts}))
    });

struct Style {
    findings: Vec<Value>,
    counts: BTreeMap<&'static str, usize>,
}

impl Style {
    fn add(&mut self, kind: &'static str, sheet: usize, id: u64, at: Point, message: String, fix: String) {
        *self.counts.entry(kind).or_default() += 1;
        let mut finding = json!({"kind": kind, "sheet": sheet, "id": id, "at": at});
        finding["message"] = Value::String(message);
        finding["fix"] = Value::String(fix);
        self.findings.push(finding);
    }

    fn check(&mut self, s: &Session, chosen: &[usize]) {
        let p = &s.project;
        let names = all_names(p);
        for &si in chosen {
            let sheet = &p.sheets[si];
            if sheet.size.y > sheet.size.x {
                self.add("portrait_sheet", si, sheet.id.0, centre(sheet), format!("sheet {} is taller than it is wide", sheet.name), format!("give it a landscape size: sch.sheet.set {{\"sheet\": {si}, \"orientation\": \"landscape\"}}"));
            }
            for item in &sheet.items {
                self.item(si, sheet, &names, item);
            }
            let group: Vec<NameAt> = sheet.items.iter().filter_map(|it| if let sch::Kind::Port(x) = &it.kind { Some(NameAt { name: x.name.clone(), id: it.id.0, at: x.at }) } else { None }).collect();
            self.interfaces(si, sheet, "ports", &group);
            self.ports_right_to_left(si, sheet);
        }
        self.pin_names(s, chosen, &names);
        self.without_symbol(p, chosen);
    }

    fn item(&mut self, si: usize, sheet: &sch::Sheet, names: &HashSet<String>, item: &sch::Item) {
        match &item.kind {
            sch::Kind::NetLabel(l) => self.name_findings(si, sheet, names, "net label", &NameAt { name: l.text.clone(), id: item.id.0, at: l.at }),
            sch::Kind::PowerPort(x) => {
                let up = (x.angle.rem_euclid(360.0) - 90.0).abs() < 0.5;
                let down = (x.angle.rem_euclid(360.0) - 270.0).abs() < 0.5;
                match (x.style.is_ground(), up, down) {
                    (false, false, _) => self.add("supply_not_up", si, item.id.0, x.at, format!("power port {} on {} at {} does not point up", x.net, sheet.name, loc(x.at)), format!("turn it to point up: sch.set_property {{\"sheet\": {si}, \"id\": {}, \"name\": \"angle\", \"value\": 90}}", item.id.0)),
                    (true, _, false) => self.add("ground_not_down", si, item.id.0, x.at, format!("ground power port {} on {} at {} does not point down", x.net, sheet.name, loc(x.at)), format!("turn it to point down: sch.set_property {{\"sheet\": {si}, \"id\": {}, \"name\": \"angle\", \"value\": 270}}", item.id.0)),
                    _ => {}
                }
                self.name_findings(si, sheet, names, "power port", &NameAt { name: x.net.clone(), id: item.id.0, at: x.at });
            }
            sch::Kind::Port(x) => self.name_findings(si, sheet, names, "port", &NameAt { name: x.name.clone(), id: item.id.0, at: x.at }),
            sch::Kind::SheetSymbol(ss) => {
                let group: Vec<NameAt> = ss.entries.iter().map(|e| NameAt { name: e.name.clone(), id: item.id.0, at: coppercraft_connect::entry_point(ss, e) }).collect();
                for n in &group {
                    let what = format!("sheet entry {} of sheet symbol {}", n.name, ss.name);
                    self.name_findings(si, sheet, names, &what, n);
                }
                self.interfaces(si, sheet, &format!("entries of sheet symbol {}", ss.name), &group);
            }
            sch::Kind::HarnessConnector(hc) => {
                for e in &hc.entries {
                    let at = coppercraft_connect::harness::entry_point(hc, e);
                    let what = format!("harness signal {} of connector {}", e.name, hc.type_name);
                    self.name_findings(si, sheet, names, &what, &NameAt { name: e.name.clone(), id: item.id.0, at });
                }
            }
            sch::Kind::Component(c) => {
                if let Some(at) = pin_ends(c).find(|p| !on_grid(*p, GRID)) && one_move_fixes(pin_ends(c)) {
                    self.off_grid(si, sheet, &coppercraft_model::frame::item_name(item), item.id.0, at);
                }
            }
            sch::Kind::Wire { points, .. } => {
                if let Some(at) = points.iter().copied().find(|p| !on_grid(*p, GRID)) {
                    self.off_grid(si, sheet, "a wire", item.id.0, at);
                }
            }
            _ => {}
        }
    }

    fn name_findings(&mut self, si: usize, sheet: &sch::Sheet, names: &HashSet<String>, what: &str, n: &NameAt) {
        if let Some(new) = active_low_fix(&n.name, names) {
            self.add("active_low_name", si, n.id, n.at, format!("{what} {} on {} is active low, written without an overbar", n.name, sheet.name), rename_fix(&n.name, &new));
        }
        if let Some(new) = supply_fix(&n.name) {
            self.add("supply_name", si, n.id, n.at, format!("{what} {} on {} names a supply without the plus and voltage form the guide asks for", n.name, sheet.name), rename_fix(&n.name, &new));
        }
    }

    fn interfaces(&mut self, si: usize, sheet: &sch::Sheet, what: &str, names: &[NameAt]) {
        let mut groups: BTreeMap<String, Vec<&NameAt>> = BTreeMap::new();
        for n in names {
            let word = first_word(&n.name);
            if !word.is_empty() {
                groups.entry(word.to_ascii_uppercase()).or_default().push(n);
            }
        }
        for (word, group) in groups {
            let Some(iface) = interface_of(&word) else { continue };
            let carried = sheet.items.iter().any(|it| match &it.kind {
                sch::Kind::HarnessConnector(hc) => interface_of(first_word(&hc.type_name)) == Some(iface),
                sch::Kind::SignalHarness { name, .. } => interface_of(first_word(name)) == Some(iface),
                _ => false,
            }) || group.iter().any(|n| n.name.trim().trim_end_matches(|c: char| c.is_ascii_digit()).eq_ignore_ascii_case(iface));
            let pair = DIFF_INTERFACES.contains(&iface) && has_pair(&group);
            if carried || (group.len() < 4 && !pair) {
                continue;
            }
            let first = group[0];
            let listed: Vec<&str> = group.iter().map(|n| n.name.as_str()).collect();
            let message = if pair && group.len() < 4 {
                format!("the {iface} differential pair {} on {} could be carried by a harness", listed.join(" / "), sheet.name)
            } else {
                format!("{} {iface} {what} on {} ({}) could be carried by a harness", group.len(), sheet.name, listed.join(", "))
            };
            let fix = format!("see sch.harness.types for a built-in type, or define the bundle with sch.harness.type {{\"name\": \"{iface}\", \"signals\": [...]}} and place a connector with sch.place.harness_connector");
            self.add("interface_without_harness", si, first.id, first.at, message, fix);
        }
    }

    fn ports_right_to_left(&mut self, si: usize, sheet: &sch::Sheet) {
        let mut inputs: Vec<(u64, &sch::Port)> = vec![];
        let mut outputs: Vec<(u64, &sch::Port)> = vec![];
        for item in &sheet.items {
            if let sch::Kind::Port(p) = &item.kind {
                match p.io {
                    sch::PortIo::Input => inputs.push((item.id.0, p)),
                    sch::PortIo::Output => outputs.push((item.id.0, p)),
                    _ => {}
                }
            }
        }
        if inputs.is_empty() || outputs.is_empty() {
            return;
        }
        let left = inputs.iter().map(|(_, p)| p.at.x).min().unwrap_or(0);
        let right = outputs.iter().map(|(_, p)| p.at.x).max().unwrap_or(0);
        if left <= right {
            return;
        }
        let Some(input) = inputs.iter().min_by_key(|(_, p)| p.at.x) else { return };
        let names = |v: &[(u64, &sch::Port)]| v.iter().map(|(_, p)| p.name.as_str()).collect::<Vec<_>>().join(", ");
        self.add("ports_right_to_left", si, input.0, input.1.at,
            format!("sheet {} has its input ports ({}) to the right of its output ports ({}), but sheets read left to right", sheet.name, names(&inputs), names(&outputs)),
            "put input ports on the left and output ports on the right: move them with edit.move, or turn the sheet's ports around".into());
    }

    fn off_grid(&mut self, si: usize, sheet: &sch::Sheet, what: &str, id: u64, at: Point) {
        let near = snap(at, GRID);
        self.add("off_grid", si, id, at,
            format!("{what} on {} is off the 100 mil grid at {}", sheet.name, loc(at)),
            format!("move it onto the 100 mil grid, for example to ({:.2}mm, {:.2}mm) (edit.move, or sch.wire.vertex for a wire)", near.x as f64 / 1e6, near.y as f64 / 1e6));
    }

    fn pin_names(&mut self, s: &Session, chosen: &[usize], names: &HashSet<String>) {
        let mut parts: BTreeMap<String, PartUse> = BTreeMap::new();
        let mut pins: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for &si in chosen {
            for item in &s.project.sheets[si].items {
                let sch::Kind::Component(c) = &item.kind else { continue };
                parts.entry(c.lib_ref.clone()).or_insert(PartUse { si, id: item.id.0, at: c.placement.at, designator: c.designator.clone() });
                pins.entry(c.lib_ref.clone()).or_default().extend(c.symbol.pins.iter().map(|p| p.name.clone()).filter(|n| !n.is_empty()));
            }
        }
        for (lib_ref, names) in &mut pins {
            if let Some(part) = s.library.get(lib_ref) {
                names.extend(part.pins().map(|p| p.name.clone()).filter(|n| !n.is_empty()));
            }
        }
        for (lib_ref, used) in parts {
            let Some(pin_names) = pins.get(&lib_ref) else { continue };
            let mut context: HashSet<String> = pin_names.iter().map(|n| n.to_ascii_lowercase()).collect();
            context.extend(names.iter().cloned());
            let sheet = &s.project.sheets[used.si];
            for pin in pin_names {
                if let Some(fix) = active_low_fix(pin, &context) {
                    self.add("active_low_pin_name", used.si, used.id, used.at, format!("pin {pin} of library part {lib_ref} (used by {} on {}) is active low, written without an overbar", used.designator, sheet.name), fix);
                }
            }
        }
    }

    fn without_symbol(&mut self, p: &Project, chosen: &[usize]) {
        if !p.sheets.iter().any(|sh| sh.items.iter().any(|i| matches!(i.kind, sch::Kind::SheetSymbol(_)))) {
            return;
        }
        let mut pointed = HashSet::new();
        for sh in &p.sheets {
            for item in &sh.items {
                if let sch::Kind::SheetSymbol(ss) = &item.kind
                    && let Some(child) = coppercraft_connect::child_sheet(p, ss)
                {
                    pointed.insert(child);
                }
            }
        }
        let roots = || (0..p.sheets.len()).filter(|i| !pointed.contains(i));
        let top = coppercraft_connect::top::top_sheet(p).or_else(|| roots().find(|&i| p.sheets[i].items.iter().any(|it| matches!(it.kind, sch::Kind::SheetSymbol(_))))).or_else(|| roots().next());
        let Some(top) = top else { return };
        let top_name = &p.sheets[top].name;
        for &si in chosen {
            let sh = &p.sheets[si];
            if si == top || pointed.contains(&si) {
                continue;
            }
            let message = format!("{} has no sheet symbol on {top_name}: place one (Design > Create Sheet Symbol From Sheet), or it stands outside the hierarchy", sh.name);
            let fix = format!("place a sheet symbol for it on {top_name}: sch.place.sheet_symbol {{\"sheet\": {top}, \"child_sheet\": {si}}}, or name {top_name} as the top sheet (sch.set_top_sheet) so it stands outside");
            self.add("sheet_without_symbol", si, sh.id.0, centre(sh), message, fix);
        }
    }
}

/// Whether all `pins` are off the grid by the same amount, so moving the part puts them on it.
fn one_move_fixes(mut pins: impl Iterator<Item = Point>) -> bool {
    let off = |p: Point| (p.x.rem_euclid(GRID), p.y.rem_euclid(GRID));
    let Some(first) = pins.next().map(off) else { return false };
    pins.all(|p| off(p) == first)
}

struct PartUse {
    si: usize,
    id: u64,
    at: Point,
    designator: String,
}

struct NameAt {
    name: String,
    id: u64,
    at: Point,
}

fn centre(sheet: &sch::Sheet) -> Point {
    Point { x: sheet.size.x / 2, y: sheet.size.y / 2 }
}

/// Every name that can be part of a differential pair or an interface.
fn all_names(p: &Project) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut add = |n: &str| { if !n.is_empty() { set.insert(n.to_ascii_lowercase()); } };
    for sheet in &p.sheets {
        for item in &sheet.items {
            match &item.kind {
                sch::Kind::NetLabel(l) => add(&l.text),
                sch::Kind::PowerPort(x) => add(&x.net),
                sch::Kind::Port(x) => add(&x.name),
                sch::Kind::SheetSymbol(ss) => ss.entries.iter().for_each(|e| add(&e.name)),
                sch::Kind::HarnessConnector(hc) => hc.entries.iter().for_each(|e| add(&e.name)),
                sch::Kind::Component(c) => c.symbol.pins.iter().for_each(|pin| add(&pin.name)),
                _ => {}
            }
        }
    }
    set
}

/// The active-low marker of `name` and the name written with an overbar, or None when the name is
/// not active low or already has a bar.
fn active_low_fix(name: &str, names: &HashSet<String>) -> Option<String> {
    if name.is_empty() || name.contains('~') || name.contains('\\') || !sch::parse_overbar(name).1.is_empty() {
        return None;
    }
    let mut text = name;
    let mut slashed = false;
    if let Some(rest) = text.strip_prefix('/').filter(|r| !r.is_empty()) {
        text = rest;
        slashed = true;
    }
    if let Some(base) = text.strip_suffix('#').filter(|b| !b.is_empty()) {
        return Some(bar_last(base));
    }
    if let Some(base) = text.strip_suffix('n').filter(|b| b.chars().last().is_some_and(|c| c.is_ascii_uppercase())) {
        // TXn beside TXp is half of a pair.
        return if names.contains(&format!("{base}p").to_ascii_lowercase()) { None } else { Some(bar_last(base)) };
    }
    if let Some(base) = text.strip_suffix("_N").filter(|b| !b.is_empty() && !b.ends_with('_')) {
        let pair = format!("{}_P", base).to_ascii_lowercase();
        return if names.contains(&pair) { None } else { Some(bar_last(base)) };
    }
    let cs: Vec<char> = text.chars().collect();
    let hit = cs.iter().enumerate().find_map(|(i, c)| {
        let start = i == 0 || !cs[i - 1].is_ascii_alphanumeric();
        if !(start && *c == 'n') {
            return None;
        }
        let mut j = i + 1;
        while j < cs.len() && cs[j].is_ascii_uppercase() {
            j += 1;
        }
        let letters = j - i - 1;
        // nCS1 is a numbered signal, nRF52 is a part.
        j += usize::from(cs.get(j).is_some_and(char::is_ascii_digit));
        (letters >= 2 && !cs.get(j).is_some_and(|c| c.is_ascii_alphanumeric())).then_some((i, j))
    });
    if let Some((i, j)) = hit {
        let before: String = cs[..i].iter().collect();
        let signal: String = cs[i + 1..j].iter().collect();
        let after: String = cs[j..].iter().collect();
        return Some(format!("{before}~{{{signal}}}{after}"));
    }
    if slashed {
        return Some(format!("~{{{text}}}"));
    }
    None
}

/// Put a bar over the last part of a name: `SPI_CS` becomes `SPI_~{CS}`.
fn bar_last(base: &str) -> String {
    match base.rsplit_once('_') {
        Some((head, tail)) if !head.is_empty() && !tail.is_empty() => format!("{head}_~{{{tail}}}"),
        _ => format!("~{{{base}}}"),
    }
}

fn rename_fix(old: &str, new: &str) -> String {
    format!("rename every use of {old} to {new} (every port, sheet entry, net label, power port and harness signal with it)")
}

/// `name` written as the guide asks for a supply, when it is a voltage name without a plus or in
/// another voltage form.
fn supply_fix(name: &str) -> Option<String> {
    let t = name.trim();
    if t.is_empty() {
        return None;
    }
    let body = t.strip_prefix('+').unwrap_or(t);
    let (major, frac) = if let Some((left, after)) = body.split_once('.') {
        let right = after.strip_suffix('V')?;
        if left.is_empty() || right.is_empty() || !left.chars().all(|c| c.is_ascii_digit()) || !right.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        (left, decimals(right))
    } else {
        let (left, right) = body.split_once('V')?;
        if left.is_empty() || !left.chars().all(|c| c.is_ascii_digit()) || !right.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        (left, decimals(right))
    };
    let form = format!("+{major}V{frac}");
    (t != form.as_str()).then_some(form)
}

/// The digits after the V: all that count, and at least one.
fn decimals(right: &str) -> String {
    let t = right.trim_end_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}

fn first_word(name: &str) -> &str {
    name.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("")
}

fn interface_of(word: &str) -> Option<&'static str> {
    let up = word.to_ascii_uppercase();
    let base = up.trim_end_matches(|c: char| c.is_ascii_digit());
    INTERFACES.iter().copied().find(|i| *i == base)
}

fn has_pair(group: &[&NameAt]) -> bool {
    let mut sides: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for n in group {
        if let Some((base, positive)) = super::blanket::pair_side(&n.name) {
            let e = sides.entry(base.to_ascii_lowercase()).or_default();
            if positive { e.0 = true } else { e.1 = true }
        }
    }
    sides.values().any(|(p, n)| *p && *n)
}
