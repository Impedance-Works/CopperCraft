//! Schematic Design menu: netlists in other formats, the project's own part library built from
//! the sheets, and net class and differential pair marking from the Tools menu.

use crate::{no_params, Command, Error, Session, params};
use coppercraft_model::geom::Point;
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::json;
use std::fmt::Write as _;

pub fn all() -> Vec<&'static Command> {
    vec![&GENERATE_NETLIST, &MAKE_LIBRARY, &SET_NET_CLASS, &MARK_PAIRS]
}

/// The components in the schematic once each (first unit), as (designator, library part, footprint, value, sheet).
fn parts(project: &coppercraft_model::Project) -> Vec<(String, String, String, String, usize)> {
    let mut out: Vec<(String, String, String, String, usize)> = vec![];
    let design = coppercraft_connect::channels::parts(project);
    for (si, sh) in design.instances.iter().map(|i| i.sheet).zip(&design.project.sheets) {
        let masked = sch::masked(sh);
        for it in &sh.items {
            let sch::Kind::Component(c) = &it.kind else { continue };
            if masked.contains(&it.id) || out.iter().any(|o| o.0 == c.designator) { continue }
            out.push((c.designator.clone(), c.lib_ref.clone(), c.footprints.first().cloned().unwrap_or_default(), coppercraft_model::param(&c.params, "Value").unwrap_or("").to_string(), si));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A Protel 2 netlist: a `[ ]` block per component, a `( )` block per net.
fn protel(parts: &[(String, String, String, String, usize)], nets: &[&coppercraft_connect::Net]) -> String {
    let mut t = String::new();
    for (d, lib, fp, value, _) in parts {
        let _ = write!(t, "[\n{d}\n{}\n{}\n\n\n\n]\n", if fp.is_empty() { lib } else { fp }, if value.is_empty() { lib } else { value });
    }
    for n in nets {
        let _ = write!(t, "(\n{}\n", n.name);
        for p in &n.pins {
            let _ = writeln!(t, "{}-{}", p.designator, p.pin);
        }
        t.push_str(")\n");
    }
    t
}

/// A KiCad netlist (the s-expression `.net` file KiCad's PCB editor reads).
fn kicad(parts: &[(String, String, String, String, usize)], nets: &[&coppercraft_connect::Net]) -> String {
    let mut t = String::from("(export (version \"E\")\n  (components\n");
    for (d, lib, fp, value, _) in parts {
        let _ = writeln!(t, "    (comp (ref {}) (value {}) (footprint {}) (libsource (lib \"CopperCraft\") (part {})))", quote(d), quote(value), quote(fp), quote(lib));
    }
    t.push_str("  )\n  (nets\n");
    for (i, n) in nets.iter().enumerate() {
        let _ = write!(t, "    (net (code {}) (name {})", i + 1, quote(&n.name));
        for p in &n.pins {
            let _ = write!(t, " (node (ref {}) (pin {}))", quote(&p.designator), quote(&p.pin));
        }
        t.push_str(")\n");
    }
    t.push_str("  )\n)\n");
    t
}

cmd!(GENERATE_NETLIST, "sch.design.generate_netlist", "Generate Netlist", "Make the schematic's netlist as text. `format` is json (our own: every net and its pins, the default), protel (Protel 2, which many tools read) or kicad (a KiCad .net file). `sheet` limits it to the parts on one sheet (an index). Give `path` to write it to a file (relative to the project's folder); the text comes back either way as `text`.", edits: false, effect: Files,
    example: json!({"format": "protel"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { format: Option<String>, sheet: Option<usize>, path: Option<std::path::PathBuf> }
        let a: A = params("sch.design.generate_netlist", v)?;
        if s.project.sheets.is_empty() {
            return Err(Error::Refused("the project has no schematic sheets, so there is no netlist (draw the schematic first)".into()));
        }
        if let Some(i) = a.sheet.filter(|&i| i >= s.project.sheets.len()) {
            return Err(Error::Refused(format!("no sheet {i} (the project has {})", s.project.sheets.len())));
        }
        let nl = coppercraft_connect::netlist(&s.project);
        let mut ps = parts(&s.project);
        if let Some(i) = a.sheet { ps.retain(|p| p.4 == i) }
        let nets: Vec<coppercraft_connect::Net> = nl.nets.iter().filter(|n| !n.pins.is_empty()).map(|n| coppercraft_connect::Net { name: n.name.clone(), pins: n.pins.iter().filter(|p| ps.iter().any(|q| q.0 == p.designator)).cloned().collect() }).filter(|n| !n.pins.is_empty()).collect();
        let refs: Vec<&coppercraft_connect::Net> = nets.iter().collect();
        let format = a.format.as_deref().unwrap_or("json").to_ascii_lowercase();
        let text = match format.as_str() {
            "json" => serde_json::to_string_pretty(&json!({"components": ps.iter().map(|p| json!({"designator": p.0, "part": p.1, "footprint": p.2, "value": p.3, "sheet": p.4})).collect::<Vec<_>>(), "nets": nets, "warnings": nl.warnings})).unwrap_or_default(),
            "protel" => protel(&ps, &refs),
            "kicad" => kicad(&ps, &refs),
            other => return Err(Error::Refused(format!("`format` is json, protel or kicad, not `{other}` (EDIF and Multiwire are not built)"))),
        };
        let mut out = json!({"format": format, "components": ps.len(), "nets": nets.len(), "warnings": nl.warnings, "text": text});
        if let Some(p) = a.path {
            let base = s.path.as_deref().map(super::design::project_dir).unwrap_or_default();
            let p = if p.is_relative() { base.join(p) } else { p };
            if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) { std::fs::create_dir_all(d).map_err(|e| Error::Refused(format!("cannot make {}: {e}", d.display())))? }
            std::fs::write(&p, &text).map_err(|e| Error::Refused(format!("cannot write {}: {e}", p.display())))?;
            out["path"] = json!(p);
        }
        Ok(out)
    });

/// A library part for every distinct library reference on the sheets.
fn sheet_parts(s: &Session) -> Vec<coppercraft_parts::Part> {
    let mut out: Vec<coppercraft_parts::Part> = vec![];
    // KiCad has one symbol for every resistor: with several footprints it is a part for each. Other
    // sheets' parts keep the name the library updates look for.
    let kicad: std::collections::HashSet<&str> = s.project.sheets.iter().flat_map(|sh| sh.items.iter()).filter(|i| i.origin.as_ref().is_some_and(coppercraft_model::Origin::is_kicad)).filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.lib_ref.as_str()) } else { None }).collect();
    let named = |c: &sch::Component| c.footprints.first().cloned().unwrap_or_default();
    let mut lands: std::collections::BTreeMap<&str, std::collections::BTreeSet<String>> = Default::default();
    for (_, c) in s.project.sch_components() {
        lands.entry(&c.lib_ref).or_default().insert(named(c));
    }
    for (_, c) in s.project.sch_components() {
        let id = if kicad.contains(c.lib_ref.as_str()) && s.library.get(&c.lib_ref).is_none() && lands[c.lib_ref.as_str()].len() > 1 { [c.lib_ref.clone(), named(c)].into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join("-") } else { c.lib_ref.clone() };
        if out.iter().any(|p| p.id == id) { continue }
        let mut units: Vec<&sch::Component> = s.project.sch_components().map(|(_, k)| k).filter(|k| k.lib_ref == c.lib_ref && k.designator == c.designator).collect();
        units.sort_by_key(|k| k.part);
        let symbols: Vec<sch::Symbol> = units.iter().map(|k| k.symbol.clone()).collect();
        let part = match s.library.get(&c.lib_ref).map(|p| s.for_own_library(p.clone())) {
            // A known part stays as it is when the sheet draws it the same way; if the sheet's symbol differs it is a new, unchecked drawing.
            Some(p) if p.unit(c.part.max(1)) == c.symbol => p,
            Some(p) => coppercraft_parts::Part { symbol: symbols[0].clone(), units: if symbols.len() > 1 { symbols.clone() } else { vec![] }, verified: None, checked_against: String::new(), source: format!("made from the sheet symbol of {}", c.designator), ..p },
            None => {
                let names = coppercraft_connect::channels::names(&s.project, &c.designator);
                let fp = s.project.boards.iter().flat_map(|b| &b.components).find(|k| names.contains(&k.designator)).map(|k| k.footprint.clone()).unwrap_or_default();
                let prefix: String = c.designator.chars().take_while(|ch| ch.is_ascii_alphabetic()).collect();
                coppercraft_parts::Part {
                    id, mpn: coppercraft_model::param(&c.params, "MPN").unwrap_or("").into(), manufacturer: coppercraft_model::param(&c.params, "Manufacturer").unwrap_or("").into(),
                    description: c.description.clone(), prefix, params: c.params.iter().filter(|p| ["Value", "Tolerance", "Datasheet"].iter().any(|n| p.name.eq_ignore_ascii_case(n))).cloned().collect(),
                    symbol: symbols[0].clone(), units: if symbols.len() > 1 { symbols.clone() } else { vec![] }, footprint: fp, source: format!("made from the sheet symbol of {}", c.designator), ..Default::default()
                }
            }
        };
        out.push(part);
    }
    out
}

cmd!(MAKE_LIBRARY, "sch.design.make_schematic_library", "Make Schematic Library", "Put every part used on the sheets into the project's own library (`<project>.cclib`, beside the project file), so the project carries them. A part the library already has stays as it is; one drawn differently on the sheet, or not in any library, is added as a new, unverified part (its footprint is the board's, when it is on a board); a KiCad symbol placed with several footprints is a part for each, such as `R-R_0402`. Needs a saved project. Returns the `added` ids and the `path`.", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        no_params("sch.design.make_schematic_library", v)?;
        let Some(path) = s.project_lib_path() else {
            return Err(Error::Refused("save the project first (project.save), so the library has a place to live".into()));
        };
        let mut parts = sheet_parts(s);
        if parts.is_empty() {
            return Err(Error::Refused("no parts on the sheets yet: place some with sch.place.part".into()));
        }
        let ids: Vec<String> = parts.iter().map(|p| p.id.clone()).collect();
        super::carry::merge(s, &path, &mut parts)?;
        for p in parts {
            let id = p.id.clone();
            s.add_project_part(p);
            s.mark_from_project(&id);
        }
        Ok(json!({"path": path, "added": ids}))
    });

/// A wire of net `name` and a point on it, as (sheet, point).
fn wire_of(s: &Session, nl: &coppercraft_connect::Netlist, name: &str, sheet: Option<usize>) -> Option<(usize, Point)> {
    s.project.sheets.iter().enumerate().filter(|(si, _)| sheet.is_none_or(|x| x == *si)).find_map(|(si, sh)| sh.items.iter().find_map(|it| match &it.kind {
        sch::Kind::Wire { points, .. } if nl.nets_at(si, it.id).any(|n| n == name) => points.first().map(|p| (si, *p)),
        _ => None,
    }))
}

cmd!(SET_NET_CLASS, "sch.tools.set_net_class", "Set Net Class", "Put the net `net` in the PCB net class `class`: places a net class directive (a parameter set `ClassName`) on one of its wires, on `sheet` if you give one. `pcb.update_from_schematic` then puts the net in the class on the board. Refuses a net with no wire, with the fix.", edits: true,
    example: json!({"net": "VBUS", "class": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { net: String, class: String, sheet: Option<usize> }
        let a: A = params("sch.tools.set_net_class", v)?;
        if a.class.trim().is_empty() {
            return Err(Error::Refused("give the net class a name, e.g. \"class\": \"Power\"".into()));
        }
        let nl = coppercraft_connect::netlist(&s.project);
        if !nl.nets.iter().any(|n| n.name == a.net) {
            return Err(Error::Refused(format!("no net `{}` (design.netlist lists them)", a.net)));
        }
        let (sheet, at) = wire_of(s, &nl, &a.net, a.sheet).ok_or_else(|| Error::Refused(format!("net `{}` has no wire to hang the directive on: draw one to its pin, or place sch.place.directives.parameter_set yourself", a.net)))?;
        let r = s.run("sch.place.directives.parameter_set", json!({"sheet": sheet, "at": [at.x, at.y], "params": {"ClassName": a.class.trim()}}))?;
        Ok(json!({"net": a.net, "class": a.class.trim(), "sheet": sheet, "id": r["id"]}))
    });

cmd!(MARK_PAIRS, "sch.tools.mark_differential_pair_nets", "Mark Differential Pair Nets", "Find nets that are the two sides of a pair by their names (USB_D+ and USB_D-, CLK_P and CLK_N, RX_DP and RX_DN, RX_POS and RX_NEG) and mark each with a differential pair directive on one of its wires, so the board gets the pair. Pairs already marked are left alone. Returns the `pairs` marked and the `skipped` nets with no wire.", edits: true,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.mark_differential_pair_nets", v)?;
        let nl = coppercraft_connect::netlist(&s.project);
        let mut found: std::collections::BTreeMap<String, (Option<String>, Option<String>)> = Default::default();
        for n in nl.nets.iter().filter(|n| !n.pins.is_empty()) {
            let Some((base, pos)) = super::blanket::pair_side(&n.name) else { continue };
            if base.is_empty() { continue }
            let e = found.entry(base).or_default();
            if pos { e.0 = Some(n.name.clone()) } else { e.1 = Some(n.name.clone()) }
        }
        // On a repeated sheet one directive marks the pair of every channel, which adds its own number.
        let instances = coppercraft_connect::channels::expand(&s.project).instances;
        let rooms = instances.iter().map(|i| i.net_suffix.replace(coppercraft_connect::channels::ROOM, "_"));
        let suffixes: Vec<String> = instances.iter().map(|i| i.suffix.clone()).chain(rooms).filter(|x| !x.is_empty()).collect();
        let mut marked = vec![];
        let (mut pairs, mut skipped) = (vec![], vec![]);
        for (base, (p, n)) in found {
            let (Some(p), Some(n)) = (p, n) else { continue };
            if nl.params.get(&p).is_some_and(|ps| coppercraft_model::param(ps, "DifferentialPair").is_some()) { continue }
            let (wp, wn) = (wire_of(s, &nl, &p, None), wire_of(s, &nl, &n, None));
            if wp.is_none() { skipped.push(json!(&p)); }
            if wn.is_none() { skipped.push(json!(&n)); }
            let (Some((sp, ap)), Some((sn, an))) = (wp, wn) else { continue };
            if marked.contains(&(sp, ap)) { continue }
            marked.push((sp, ap));
            let base = suffixes.iter().filter(|_| nl.drawn.iter().filter(|d| **d == sp).count() > 1).filter_map(|x| base.strip_suffix(x.as_str())).min_by_key(|b| b.len()).unwrap_or(&base);
            s.run("sch.place.directives.differential_pair", json!({"sheet": sp, "at": [ap.x, ap.y], "name": base, "polarity": "positive"}))?;
            s.run("sch.place.directives.differential_pair", json!({"sheet": sn, "at": [an.x, an.y], "name": base, "polarity": "negative"}))?;
            pairs.push(json!({"name": base, "positive": p, "negative": n}));
        }
        Ok(json!({"count": pairs.len(), "pairs": pairs, "skipped": skipped}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    /// R1 on USB_D+ and R2 on USB_D-, each with a wire and a net label.
    fn usb() -> Session {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, (des, net)) in [("R1", "USB_D+"), ("R2", "USB_D-")].into_iter().enumerate() {
            let y = format!("{}mil", 1000 + 1000 * i);
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", y], "designator": des})).unwrap();
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["800mil", y], ["600mil", y]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["600mil", y], "text": net})).unwrap();
        }
        s
    }

    #[test]
    fn netlists_come_out_as_protel_kicad_and_json() {
        let mut s = usb();
        let p = s.run("sch.design.generate_netlist", json!({"format": "protel"})).unwrap();
        let t = p["text"].as_str().unwrap();
        assert!(t.contains("[\nR1\n") && t.contains("(\nUSB_D+\nR1-1\n)"), "{t}");
        let k = s.run("sch.design.generate_netlist", json!({"format": "kicad"})).unwrap();
        let t = k["text"].as_str().unwrap();
        assert!(t.starts_with("(export") && t.contains("(name \"USB_D-\") (node (ref \"R2\") (pin \"1\"))"), "{t}");
        let j = s.run("sch.design.generate_netlist", json!({})).unwrap();
        assert_eq!(j["components"], 2);
        assert!(serde_json::from_str::<serde_json::Value>(j["text"].as_str().unwrap()).is_ok());
        let one = s.run("sch.design.generate_netlist", json!({"format": "kicad", "sheet": 0})).unwrap();
        assert_eq!(one["components"], 2);
        assert!(s.run("sch.design.generate_netlist", json!({"format": "edif"})).is_err());
        assert!(s.run("sch.design.generate_netlist", json!({"sheet": 9})).is_err());
    }

    #[test]
    fn netlist_can_be_written_to_a_file() {
        let mut s = usb();
        let dir = std::env::temp_dir().join(format!("coppercraft-netlist-{}", std::process::id()));
        let r = s.run("sch.design.generate_netlist", json!({"format": "protel", "path": dir.join("out.net")})).unwrap();
        assert!(std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap().contains("USB_D+"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pair_with_no_wire_on_either_side_lists_both_nets_as_skipped() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, (des, net)) in [("R1", "USB_D+"), ("R2", "USB_D-")].into_iter().enumerate() {
            let y = format!("{}mil", 1000 + 1000 * i);
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", y], "designator": des})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["800mil", y], "text": net})).unwrap();
        }
        let r = s.run("sch.tools.mark_differential_pair_nets", json!({})).unwrap();
        let mut skipped: Vec<&str> = r["skipped"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        skipped.sort();
        assert_eq!(skipped, ["USB_D+", "USB_D-"], "{r}");
        assert_eq!(r["count"], 0, "{r}");
    }

    #[test]
    fn marking_pairs_and_classes_reaches_the_board() {
        let mut s = usb();
        let r = s.run("sch.tools.mark_differential_pair_nets", json!({})).unwrap();
        assert_eq!(r["count"], 1, "{r}");
        assert_eq!(r["pairs"][0]["name"], "USB_D");
        // Marking again finds both already marked.
        assert_eq!(s.run("sch.tools.mark_differential_pair_nets", json!({})).unwrap()["count"], 0);
        s.run("sch.tools.set_net_class", json!({"net": "USB_D+", "class": "HighSpeed"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!((b.pairs[0].positive.as_str(), b.pairs[0].negative.as_str()), ("USB_D+", "USB_D-"));
        assert!(b.classes.iter().any(|c| c.name == "HighSpeed" && c.nets.contains(&"USB_D+".to_string())), "{:?}", b.classes);
        assert!(s.run("sch.tools.set_net_class", json!({"net": "NOPE", "class": "X"})).is_err());
        assert!(s.run("sch.tools.set_net_class", json!({"net": "USB_D-", "class": " "})).is_err());
    }

    #[test]
    fn the_schematic_library_needs_a_saved_project_and_keeps_the_parts() {
        let mut s = usb();
        let err = s.run("sch.design.make_schematic_library", json!({})).unwrap_err().to_string();
        assert!(err.contains("save the project first"), "{err}");
        let dir = std::env::temp_dir().join(format!("coppercraft-schlib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let r = s.run("sch.design.make_schematic_library", json!({})).unwrap();
        assert_eq!(r["added"], json!(["RES-0603"]));
        let lib = coppercraft_parts::cclib::load(std::path::Path::new(r["path"].as_str().unwrap())).unwrap();
        assert!(lib.iter().any(|p| p.id == "RES-0603"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The parts of an Altium or a native design keep the sheet's name, which the updates look for.
    #[test]
    fn a_symbol_with_two_footprints_is_one_part_that_the_updates_find() {
        let mut s = usb();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        for sheet in &mut s.project.sheets {
            for item in &mut sheet.items {
                if let super::sch::Kind::Component(c) = &mut item.kind {
                    c.lib_ref = "Res_0402".into();
                    c.footprints = vec![if c.designator == "R1" { "RESC1005_L" } else { "RESC1005_N" }.into()];
                }
            }
        }
        let dir = std::env::temp_dir().join(format!("coppercraft-schlib-two-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let r = s.run("sch.design.make_schematic_library", json!({})).unwrap();
        assert_eq!(r["added"], json!(["Res_0402"]));
        let r = s.run("pcb.tools.update_from_pcb_libraries", json!({})).unwrap();
        assert_eq!(r["missing"], json!([]), "{r}");
        let r = s.run("library.update_symbols", json!({})).unwrap();
        assert_eq!((&r["missing_parts"], r["count"].as_u64().unwrap() + r["up_to_date"].as_u64().unwrap()), (&json!([]), 2), "{r}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
