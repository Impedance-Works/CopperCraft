//! Choosing an existing footprint for a part open in the editor, or for a placed component.
//! The footprint is always copied from a library part or a `.kicad_mod` file, never drawn here.

pub use coppercraft_engine_core::footprints::chosen_id;
use coppercraft_engine_core::footprints::{CHOICE, CHOICE_NAME};
use super::sheets::set_param;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{pcb, sch};
use coppercraft_parts::{Part, Trust};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

pub fn all() -> Vec<&'static Command> {
    vec![&PART_FOOTPRINT_USE]
}


/// Pin numbers with no pad, and pad names with no pin. Unnamed pads are mechanical and need none.
pub fn pairing<'a>(pins: impl IntoIterator<Item = &'a str>, fp: &'a pcb::Footprint) -> (Vec<String>, Vec<String>) {
    let (pins, pads) = fp.unpaired(pins);
    let own = |names: Vec<&str>| names.into_iter().map(str::to_string).collect();
    (own(pins), own(pads))
}

/// The pin numbers of every unit of placed component `designator`.
pub fn component_pins(s: &Session, designator: &str) -> Result<Vec<String>> {
    let found = super::sch_audit::selected_footprint_parts(s, &[designator.to_string()])?;
    Ok(found.into_iter().flat_map(|(_, pins)| pins).map(str::to_string).collect())
}

/// Plain words for a pin and pad mismatch; None when every pin has a pad and every pad a pin.
pub fn mismatch_text(pins_without_pad: &[String], pads_without_pin: &[String]) -> Option<String> {
    let mut out = vec![];
    if !pins_without_pad.is_empty() {
        out.push(format!("pins with no pad (they will not be connected on the board): {}", pins_without_pad.join(", ")));
    }
    if !pads_without_pin.is_empty() {
        out.push(format!("pads with no pin (they will have no net): {}", pads_without_pin.join(", ")));
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// Give the copy of `part` open in the editor the same trust, unless it has been edited since.
pub(super) fn trust_open(s: &mut Session, part: &coppercraft_parts::Part) {
    for p in s.editing.iter_mut().filter(|p| p.id == part.id && p.symbol == part.symbol && p.units == part.units && p.footprint == part.footprint) {
        p.verified.clone_from(&part.verified);
        p.datasheet.clone_from(&part.datasheet);
        p.datasheet_rev.clone_from(&part.datasheet_rev);
    }
}

/// The pin numbers of every component on the sheets, by designator, with all units of a part together.
pub(super) fn pin_numbers(p: &coppercraft_model::Project) -> HashMap<String, BTreeSet<String>> {
    let mut out: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (_, c) in p.sch_components() {
        out.entry(c.designator.clone()).or_default().extend(c.symbol.pins.iter().map(|p| p.number.clone()).filter(|n| !n.is_empty()));
    }
    out
}

/// Update PCB's warning for a part whose symbol has pins with no pad on the board: their nets
/// never reach the copper. Says which side is out of date against the library, and so what to update.
pub(super) fn pins_off_board(s: &Session, board: usize, c: &sch::Component, part: &Part, pins: &BTreeSet<String>) -> Option<String> {
    let d = &c.designator;
    let fp = &s.project.boards.get(board)?.components.iter().find(|k| k.designator == *d)?.footprint;
    let pins = || pins.iter().map(String::as_str);
    let (off, _) = pairing(pins(), fp);
    if off.is_empty() { return None }
    let fits = |p: &Part| pairing(p.pins().map(|p| p.number.as_str()), fp).0.is_empty();
    let fix = if s.library.get(&c.lib_ref).is_some_and(fits) {
        format!("the symbol on the sheet is older than library part {}: delete {d} from the sheet and place the part again, or run library.update_symbols {{\"designators\": [\"{d}\"], \"apply\": true, \"allow_pin_changes\": true}}; then check the wire on every pin, because pins may have moved, and update the PCB again", c.lib_ref)
    } else if pairing(pins(), &part.footprint).0.is_empty() {
        format!("the footprint on the board is older than library part {}: on the PCB, select {d} and use Tools > Update Footprint From Library (pcb.tools.update_from_library {{\"designators\": [\"{d}\"], \"apply\": true}}), then update the PCB again", part.id)
    } else {
        "choose a footprint with the same numbers (sch.tools.footprint_manager), or correct the pin numbers in the library part (part.open)".into()
    };
    Some(format!("{d} has pins with no pad on the board, so they are not connected there: {}; {fix}", off.join(", ")))
}

/// Say in the change order which new footprints do not fit their symbols.
pub(super) fn swapped_pins(s: &Session, board: usize, swapped: &[String], pins: &HashMap<String, BTreeSet<String>>, gate: &mut super::eco::Gate) {
    let Some(b) = s.project.boards.get(board).filter(|_| gate.listing()) else { return };
    for d in swapped {
        let (Some(c), Some(pins)) = (b.components.iter().find(|c| c.designator == *d), pins.get(d)) else { continue };
        let fp = &c.footprint;
        let (off, _) = pairing(pins.iter().map(String::as_str), fp);
        if off.is_empty() { continue }
        let pads = fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).filter(|n| !n.is_empty()).collect::<BTreeSet<_>>().len();
        let why = if pads < pins.len() { format!("{} has {pads} pads but the symbol has {} pins", fp.name, pins.len()) } else { format!("{} has no pad for pin{} {}", fp.name, if off.len() == 1 { "" } else { "s" }, off.join(", ")) };
        gate.problem(super::eco::Kind::ChangeFootprint, d, None, why);
    }
}

/// The part whose footprint was chosen, or a stand-in for a footprint no part names; None when there is no choice or the part is missing.
pub(super) fn chosen<'a>(s: &'a Session, c: &sch::Component) -> Option<&'a Part> {
    s.footprint_source(chosen_id(c)?)
}

/// Is the component's footprint another one than its library part was made (and checked) with?
/// A chosen footprint whose part is missing cannot be vouched for.
pub(super) fn changed(s: &Session, c: &sch::Component) -> bool {
    if chosen_id(c).is_none() { return false }
    let (Some(new), Some(own)) = (chosen(s, c), s.library.get(&c.lib_ref)) else { return true };
    !same_land(&new.footprint, &own.footprint)
}

/// How far library part `alt`, fitted in place of `c` in a variant, can be trusted. The board
/// keeps `c`'s footprint, so a check of the alternate counts only when it was made with that one.
pub(super) fn alternate_trust(s: &Session, c: &sch::Component, alt: &Part) -> Trust {
    let land = if chosen_id(c).is_some() { chosen(s, c) } else { s.library.get(&c.lib_ref) };
    if land.is_some_and(|p| same_land(&p.footprint, &alt.footprint)) { alt.trust() } else { Trust::Unverified }
}

fn same_land(a: &pcb::Footprint, b: &pcb::Footprint) -> bool {
    a.name == b.name && same_pads(a, b)
}

/// Have the two the same pads, whatever nets those are on?
pub(super) fn same_pads(a: &pcb::Footprint, b: &pcb::Footprint) -> bool {
    let pads = |f: &pcb::Footprint| f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { let mut p = p.clone(); p.net = None; Some(p) } else { None }).collect::<Vec<_>>();
    pads(a) == pads(b)
}

/// What footprint `c` has when alternate part `alt` has another, or one of that name with other pads.
pub(super) fn another_land(s: &Session, c: &sch::Component, alt: &Part) -> Option<String> {
    let named = c.footprints.first().map_or("", |f| f.trim());
    if !named.is_empty() && !named.eq_ignore_ascii_case(&alt.footprint.name) {
        return Some(named.to_string());
    }
    land(s, c).filter(|p| !same_pads(&p.footprint, &alt.footprint)).map(|p| format!("the {} with other pads", p.footprint.name))
}

/// The part whose footprint a placed component has: the one chosen for it, else its own. None
/// when the sheet names another footprint than its part has, or the part is in no library.
pub(super) fn land<'a>(s: &'a Session, c: &sch::Component) -> Option<&'a Part> {
    if chosen_id(c).is_some() { return chosen(s, c) }
    let named = c.footprints.first().map_or("", |f| f.trim());
    s.library.get(&c.lib_ref).filter(|p| !p.symbol_only() && (named.is_empty() || p.footprint.name.eq_ignore_ascii_case(named)))
}

/// Has this placed component no footprint to put on a board? None was chosen for it, and its
/// library part has none (or it is in no library, and the sheet names none either).
pub(super) fn no_footprint(s: &Session, c: &sch::Component) -> bool {
    chosen_id(c).is_none() && match s.library.get(&c.lib_ref) {
        Some(p) => p.symbol_only(),
        None => c.footprints.iter().all(|f| f.trim().is_empty()),
    }
}

/// The generic whose choose-later part `c` was placed from, if it is one.
pub(super) fn later_generic(c: &sch::Component) -> Option<&'static coppercraft_parts::generics::Generic> {
    match coppercraft_parts::generics::of_part(&c.lib_ref) {
        Some((g, None)) => Some(g),
        _ => None,
    }
}

/// What `c` lacks for the board, in words: its package and pinout for a choose-later part, else a footprint.
pub(super) fn lacking(c: &sch::Component, name: &str) -> String {
    match later_generic(c) {
        Some(_) => format!("{name} has no package and pinout yet"),
        None => format!("{name} has no footprint"),
    }
}

/// How to give the library part `part`, and so what is placed from it, a footprint.
pub(super) fn give_part_footprint(part: &str) -> String {
    format!("part.open {{\"part\": \"{part}\"}}, then part.footprint.use {{\"part\": \"{part}\", \"from\": a footprint or part from library.search}} (or part.footprint.generate, or draw one with part.pad.add), then part.save")
}

/// How to give placed component `c` a footprint: for its library part, or for it alone. A
/// choose-later generic part needs its package and pinout chosen first.
pub(super) fn choose_footprint(s: &Session, c: &sch::Component) -> String {
    // A channel's part (R1.2) is chosen for by the name it is drawn with.
    let name = super::channels::drawn(&s.project, &c.designator);
    if let Some(g) = later_generic(c) {
        return format!("{}: choose them with sch.component.set_package {{\"designators\": [\"{name}\"], \"package\": ..., \"pinout\": ...}}; library.generics {{\"query\": \"{}\"}} lists the packages and pinouts", lacking(c, &name), g.name);
    }
    let here = format!("sch.tools.footprint_manager.set {{\"designators\": [\"{}\"], \"footprint\": a footprint name}} (Tools > Footprint Manager) chooses one for {name} only", name);
    if s.library.get(&c.lib_ref).is_none() { return here }
    format!("{here}; for every {}: {}", c.lib_ref, give_part_footprint(&c.lib_ref))
}

/// Follow a library footprint's new name on a placed component. Whether it had the old one.
pub(super) fn rename(c: &mut sch::Component, old: &str, to: &str) -> bool {
    let chosen = chosen_id(c).map(str::to_string);
    let mut hit = false;
    for f in c.footprints.iter_mut().filter(|f| f.eq_ignore_ascii_case(old)) {
        (*f, hit) = (to.to_string(), true);
    }
    if let Some(id) = chosen.filter(|_| hit) {
        set_param(&mut c.params, CHOICE_NAME, to.to_string());
        if super::footprint::is_footprint(&id) { set_param(&mut c.params, CHOICE, super::footprint::id_of(to)) }
    }
    hit
}

/// Follow a library part's new id on a placed component: as its part, and as the part whose
/// footprint it was given. Whether it named the old one.
pub(super) fn rename_part(c: &mut sch::Component, old: &str, to: &str) -> bool {
    let chosen = chosen_id(c).is_some_and(|id| id.eq_ignore_ascii_case(old));
    if chosen { set_param(&mut c.params, CHOICE, to.to_string()) }
    let placed = c.lib_ref.eq_ignore_ascii_case(old);
    if placed { c.lib_ref = to.to_string() }
    if c.attrs.design_item_id.eq_ignore_ascii_case(old) { c.attrs.design_item_id = to.to_string() }
    chosen || placed
}

/// Forget a chosen footprint, as when the component is changed to another part.
pub(super) fn forget(c: &mut sch::Component) {
    c.params.retain(|p| p.name != CHOICE && p.name != CHOICE_NAME);
}

/// Record on a placed component that it now has `new`'s footprint, and what that does to its
/// trust: a footprint other than the one its own part was made with is Unverified.
pub(super) fn record(c: &mut sch::Component, new: &Part, own: Option<&Part>) {
    let trust = match own {
        Some(own) if same_land(&own.footprint, &new.footprint) => own.trust(),
        _ => Trust::Unverified,
    };
    set_param(&mut c.params, CHOICE, new.id.clone());
    set_param(&mut c.params, CHOICE_NAME, new.footprint.name.clone());
    set_param(&mut c.params, "Verified", trust.label().to_string());
}

/// The library part to take a footprint from: a part id, or a footprint name.
fn source(s: &Session, from: &str, library: Option<&str>) -> Result<Part> {
    if let Some(library) = library { return super::footprint::in_library(s, from, library) }
    let part = super::footprint::one(s, from)?.ok_or_else(|| Error::Refused(format!("no footprint or part `{from}` in the library (library.search finds parts and shows each one's footprint)")))?;
    if part.symbol_only() {
        return Err(Error::Refused(format!("`{}` has no footprint to copy; choose another part", part.id)));
    }
    Ok(part.clone())
}

/// Choose a footprint for library part `id`, which is not open: in its library, at once.
fn use_closed(s: &mut Session, id: &str, v: Value) -> Result<Value> {
    if !s.project_parts.iter().any(|p| p == id) && !s.pinned.contains_key(id) {
        return Err(Error::Refused(format!("{id} is built in and cannot change: open an editable copy with part.open {{\"part\": \"{id}\"}} and choose for that")));
    }
    let part = json!({"part": id});
    s.run_within("part.open", part.clone())?;
    let mut out = s.run_within("part.footprint.use", v)?;
    let saved = s.run_within("part.save", part.clone())?;
    s.run_within("part.close", part)?;
    for k in ["path", "library", "review", "shared_updated", "left_in_library"] {
        if let Some(v) = saved.get(k) { out[k] = v.clone() }
    }
    Ok(out)
}

cmd!(PART_FOOTPRINT_USE, "part.footprint.use", "Choose Footprint", "Link a part to an existing footprint: `from` is a library part id, a footprint name (refused, naming the parts, when footprints with different pads have it; `library`, as footprint.list gives it, says which is meant), a `.kicad_mod` file, or \"\" for no footprint. Its real pads and drawing are taken. The answer names pins with no pad, pads with no pin, and what of a `.kicad_mod` file has no equivalent here. A `.kicad_mod` file over 1 GB is refused before it is read, naming the file, its size and the limit. The part becomes Unverified. A part open in the editor is changed there, so save it with part.save; one that is not open is saved in its library at once, and `path` says where.", edits: true, effect: Files,
    example: json!({"part": "RES-0603-WIDE", "from": "RES-0805"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, from: String, library: Option<String> }
        let a: A = params("part.footprint.use", v.clone())?;
        super::footprint::needs_part(&a.part)?;
        if !s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(&a.part)) && let Some(id) = s.library.get(&a.part).map(|p| p.id.clone()) {
            return use_closed(s, &id, v);
        }
        let id = super::part::open_part(s, &a.part)?.id.clone();
        let mut warnings = vec![];
        let (footprint, model3d, from) = if a.from.is_empty() {
            Default::default()
        } else if a.from.ends_with(".kicad_mod") {
            let p = coppercraft_kicad::import::read_footprint(std::path::Path::new(&a.from)).map_err(Error::Refused)?;
            warnings = p.warnings;
            (p.footprint, p.model3d, a.from.clone())
        } else {
            let mut p = source(s, &a.from, a.library.as_deref())?;
            super::part_3d::whole_model_paths(s, &mut p, super::part_fp::save_path(s, &id));
            (p.footprint, p.model3d, p.id)
        };
        super::footprint::check_link(s, &id, &footprint)?;
        let part = super::part::edit(s, &a.part)?;
        part.footprint = footprint;
        part.model3d = model3d;
        // These described the footprint that was replaced.
        part.datasheet_rev.clear();
        part.footprint_source = None;
        let (no_pad, no_pin) = pairing(part.pins().map(|p| p.number.as_str()), &part.footprint);
        let mut out = super::part::summary(part);
        out["from"] = json!(from);
        if !a.from.is_empty() { warnings.extend(mismatch_text(&no_pad, &no_pin)) }
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        out["pins_without_pad"] = json!(no_pad);
        out["pads_without_pin"] = json!(no_pin);
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::{pcb, sch};
    use serde_json::json;

    /// A design saved before the starter USB-C part was numbered by contact (#501): the sheet has
    /// the old symbol, with signal names for pin numbers.
    fn old_usb_c() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "USB-C-16P", "at": ["2000mil", "3000mil"], "designator": "J1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        use coppercraft_parts::generate::{Side, ic_symbol};
        let pin = |n, side| (n, n, side);
        let old = [pin("VBUS", Side::Left), pin("CC1", Side::Left), pin("CC2", Side::Left), pin("SBU1", Side::Left), pin("SBU2", Side::Left), pin("D+", Side::Right), pin("D-", Side::Right), pin("GND", Side::Bottom), pin("SHIELD", Side::Bottom)];
        for it in &mut s.project.sheets[0].items {
            if let sch::Kind::Component(c) = &mut it.kind { c.symbol = ic_symbol(&old) }
        }
        // Wired as a user would: out from each pin to a power port.
        for (net, from, to) in [("VBUS", [1500, 3200], [1200, 3200]), ("CC1", [1500, 3100], [1200, 3100]), ("DP", [2500, 3200], [2800, 3200]), ("DM", [2500, 3100], [2800, 3100]), ("GND", [1900, 2500], [1900, 2200])] {
            let at = |p: [i64; 2]| json!([format!("{}mil", p[0]), format!("{}mil", p[1])]);
            s.run("sch.place.wire", json!({"sheet": 0, "points": [at(from), at(to)]})).unwrap();
            s.run("sch.place.power_port", json!({"sheet": 0, "at": at(to), "net": net})).unwrap();
        }
        s
    }

    /// The new symbol's VBUS pins, wired by hand: its pins are further out than the old ones, so
    /// the old VBUS wire does not touch them.
    fn update_and_wire(s: &mut Session) {
        s.run("library.update_symbols", json!({"designators": ["J1"], "apply": true, "allow_pin_changes": true})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(pad_net(s, "A4B9"), None);
        for y in ["3300mil", "3200mil"] {
            s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1400mil", y], "net": "VBUS"})).unwrap();
        }
    }

    fn pad_net(s: &Session, pad: &str) -> Option<String> {
        let b = &s.project.boards[0];
        let c = b.components.iter().find(|c| c.designator == "J1").unwrap();
        c.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind && p.name == pad { p.net } else { None }).and_then(|n| b.net_name(n)).map(str::to_string)
    }

    fn pin_warnings(r: &serde_json::Value) -> Vec<String> {
        r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("no pad")).map(str::to_string).collect()
    }

    #[test]
    fn update_pcb_names_the_pins_of_an_old_symbol_that_have_no_pad() {
        let mut s = old_usb_c();
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(pad_net(&s, "A4B9"), None);
        let w = pin_warnings(&r);
        assert_eq!(w.len(), 1, "{r}");
        for part in ["J1", "VBUS", "SHIELD", "library.update_symbols"] { assert!(w[0].contains(part), "{part}: {}", w[0]) }
        // The way out it names: the new symbol, wired again, with the footprint that is there.
        update_and_wire(&mut s);
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(pin_warnings(&r).is_empty(), "{r}");
        assert_eq!((pad_net(&s, "A4B9").as_deref(), pad_net(&s, "B4A9").as_deref()), (Some("VBUS"), Some("VBUS")));
    }

    #[test]
    fn an_old_symbol_keeps_its_nets_on_the_old_footprint() {
        let mut s = old_usb_c();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        // The board of that time: pads named by signal.
        let names: std::collections::HashMap<String, String> = s.library.get("USB-C-16P").unwrap().symbol.pins.iter().map(|p| (p.number.clone(), p.name.clone())).collect();
        for c in s.project.boards[0].components.iter_mut().filter(|c| c.designator == "J1") {
            for i in &mut c.footprint.items {
                if let pcb::Kind::Pad(p) = &mut i.kind && let Some(n) = names.get(&p.name) { p.name = n.clone() }
            }
        }
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(pin_warnings(&r).is_empty(), "{r}");
        assert_eq!(pad_net(&s, "VBUS").as_deref(), Some("VBUS"));
        // Only the symbol brought up to date: the footprint on the board is the old one now.
        update_and_wire(&mut s);
        let w = pin_warnings(&s.run("pcb.update_from_schematic", json!({})).unwrap());
        assert!(w.len() == 1 && w[0].contains("A4B9") && w[0].contains("pcb.tools.update_from_library"), "{w:?}");
        s.run("pcb.tools.update_from_library", json!({"apply": true})).unwrap();
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(pin_warnings(&r).is_empty(), "{r}");
        assert_eq!(pad_net(&s, "A4B9").as_deref(), Some("VBUS"));
    }

    #[test]
    fn an_oversized_kicad_mod_footprint_is_refused_and_leaves_the_part_as_it_was() {
        let dir = std::env::temp_dir().join(format!("coppercraft-choosefp-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("Big.kicad_mod");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len((1u64 << 30) + 1).unwrap();
        drop(file);
        let mut s = crate::session();
        s.run("part.open", json!({"part": "RES-0603", "as": "R"})).unwrap();
        let before = s.editing[0].clone();
        let edits = s.edits;
        let e = s.run("part.footprint.use", json!({"part": "R", "from": &big})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
        assert_eq!(s.editing[0], before);
        assert_eq!(s.edits, edits, "the refusal is not an edit to undo");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_alternate_footprint_name_is_compared_without_case() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let placed = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap();
        let id = placed["id"].as_u64().unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "footprint", "value": "r_0603_1608metric"})).unwrap();
        s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
        let r = s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0603"})).unwrap();
        assert!(!r.to_string().contains("has footprint"), "{r}");
    }
}
