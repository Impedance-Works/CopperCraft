//! File > Fabrication Outputs and Assembly Outputs, one output at a time: NC drill, pick and
//! place, netlist and the test point report. Each runs the Export Set's own generator, so the
//! files match what `outjob.run` writes.

use super::design::project_dir;
use super::pdf::document_project;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::pcb::{Kind, Layer};
use coppercraft_model::Project;
use coppercraft_gerber::Opener;
use coppercraft_outjob::{Container, OutJob, Output, csv_field};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_NC_DRILL, &EXPORT_PICK_AND_PLACE, &EXPORT_NETLIST, &TEST_POINT_REPORT, &FAB_FILES_REPORT, &SILKSCREEN_CUT]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    dir: Option<PathBuf>,
    units: Option<String>,
    #[serde(default)]
    absolute: bool,
    #[serde(default)]
    export_anyway: bool,
    #[serde(default)]
    preview: bool,
}

/// The folder outputs go to: `dir` (relative to the project's folder), else `Project Outputs`.
fn out_dir(s: &Session, dir: Option<PathBuf>) -> PathBuf {
    let base = s.path.as_deref().map(project_dir).unwrap_or_default();
    match dir {
        Some(d) if d.is_relative() => base.join(d),
        Some(d) => d,
        None => base.join("Project Outputs"),
    }
}

/// The units an option names: `mm` (the default) or `mil`.
fn units(a: &A) -> Result<Option<coppercraft_outjob::Units>> {
    match a.units.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => Ok(None),
        Some("mm") => Ok(Some(coppercraft_outjob::Units::Mm)),
        Some("mil") | Some("mils") => Ok(Some(coppercraft_outjob::Units::Mil)),
        Some(u) => Err(Error::Refused(format!("units `{u}` is not mm or mil"))),
    }
}

/// Run one output kind through the Export Set runner into `dir`, loose files, no zip.
fn one(project: &Project, board: usize, dir: PathBuf, name: &str, kind: coppercraft_outjob::Kind, preview: bool) -> Result<Value> {
    let mut job = OutJob::new(&project.name);
    job.containers.push(Container { name: name.into(), folder: String::new(), zip: false, outputs: vec![Output::new(name, kind)], extra: Default::default() });
    let (report, list, _) = super::staged::export(&dir, &[], preview, |out| {
        coppercraft_outjob::run_with(&job, project, board, out, None, &|_, _| None, &coppercraft_drc::fab_warnings).map_err(|e| e.to_string())
    })?;
    let files: Vec<PathBuf> = report.outputs.iter().flat_map(|o| o.files.iter().map(|f| dir.join(f))).collect();
    let warnings: Vec<&str> = report.warnings().collect();
    let mut result = json!({"dir": dir, "files": files, "warnings": warnings, "list": list});
    if preview {
        result["preview"] = json!(true);
    }
    Ok(result)
}

cmd!(EXPORT_NC_DRILL, "export.nc_drill", "NC Drill Files", "Write the NC drill files of board `board` (Excellon, plated and non-plated holes in separate files, slots as routed slots) into `dir`, relative to the project's folder; default `Project Outputs`. Coordinates are relative to the board's user origin; `absolute: true` writes them from the board's absolute zero. `units`, if given, is mm or mil; the files are in millimetres. The same files the Export Set puts in the fabrication zip. `warnings` first names any short circuits and then any open nets on the board: the files are still made. Refused when the Altium import could not hold a pad, via or hole of the board (pcb.drc lists them as import_loss), as the copper or holes would be wrong: make the files in Altium from the original project, or give `export_anyway: true` to write them as they are, with those in `warnings`. `list` gives each file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made.", edits: false, effect: Files,
    example: json!({"board": 0, "dir": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.nc_drill", v)?;
        units(&a)?;
        super::needs::ready(s)?;
        let p = document_project(s);
        super::bom_checks::stop_copper(&coppercraft_model::panel::not_held(&p, a.board), a.export_anyway)?;
        one(&p, a.board, out_dir(s, a.dir), "NC Drill", coppercraft_outjob::Kind::NcDrill(coppercraft_outjob::GerberSettings { absolute: a.absolute, ..Default::default() }), a.preview)
    });

/// Say first which sheets the project was opened without, in place of the warning that their parts were deleted.
fn name_missing(s: &Session, r: &mut Value) {
    if let Some(m) = super::eco::missing_sheets(s) {
        let old = r["warnings"].as_array().into_iter().flatten().filter(|w| !w.as_str().is_some_and(|w| w.starts_with("Deleted from the schematic"))).cloned();
        r["warnings"] = [json!(m)].into_iter().chain(old).collect();
    }
}

cmd!(EXPORT_PICK_AND_PLACE, "export.pick_and_place", "Pick and Place Files", "Write the pick and place file of board `board` (CSV, one line per fitted part: designator, comment, layer, footprint, centre X and Y (the middle of its pad centres, as Altium writes them) from the board's user origin as the Gerbers are, rotation, description) for the assembler's machines into `dir`, relative to the project's folder; default `Project Outputs`. `units` is mm (default) or mil. `absolute: true` measures from the board's absolute zero, for Gerbers written that way. The Altium layout header shows the local date and time, and the same revision as the fabrication drawing (the Revision parameter, else the last commit, with + when changed since). Fab specific layouts (JLCPCB) come from Export Set templates. `list` gives each file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made.", edits: false, effect: Files,
    example: json!({"board": 0, "dir": "Project Outputs", "units": "mm"}),
    run: |s, v| {
        let a: A = params("export.pick_and_place", v)?;
        let units = units(&a)?.unwrap_or(coppercraft_outjob::Units::Mm);
        super::needs::ready(s)?;
        let mut set = coppercraft_outjob::PnpSettings { absolute: a.absolute, ..Default::default() };
        set.units = units;
        let p = document_project(s);
        let mut r = one(&p, a.board, out_dir(s, a.dir), "Pick and Place", coppercraft_outjob::Kind::PickAndPlace(set), a.preview)?;
        name_missing(s, &mut r);
        Ok(r)
    });

cmd!(EXPORT_NETLIST, "export.netlist", "Netlist", "Write the schematic's netlist (each net's name, then its pins as R1-2) into `dir`, relative to the project's folder; default `Project Outputs`. Works with or without a board. `units`, if given, is mm or mil. `list` gives each file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made.", edits: false, effect: Files,
    example: json!({"dir": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.netlist", v)?;
        units(&a)?;
        let mut p = document_project(s);
        if p.sheets.is_empty() {
            return Err(Error::Refused("the project has no schematic sheets, so there is no netlist (draw the schematic first)".into()));
        }
        // The runner works per board; a schematic-only project gets an empty one.
        let count = p.boards.len();
        if p.boards.is_empty() {
            p.boards.push(Default::default());
        }
        if a.board >= p.boards.len() {
            return Err(Error::Refused(format!("no board {} (the project has {count})", a.board)));
        }
        let mut r = one(&p, a.board, out_dir(s, a.dir), "Netlist", coppercraft_outjob::Kind::Netlist(Default::default()), a.preview)?;
        name_missing(s, &mut r);
        Ok(r)
    });

/// A pad the fixture can probe: every pad of a test point part (designator TP1, TP2, ... or a
/// TestPoint footprint).
fn is_test_point(c: &coppercraft_model::pcb::Component) -> bool {
    let d = c.designator.to_ascii_uppercase();
    (d.starts_with("TP") && d[2..].starts_with(|ch: char| ch.is_ascii_digit())) || c.footprint.name.to_ascii_lowercase().starts_with("testpoint")
}

cmd!(TEST_POINT_REPORT, "reports.test_point_report", "Test Point Report", "Write the test point report of board `board` for the bed-of-nails or flying probe tester: every pad of a test point part (designator TP1, TP2, ... or a TestPoint footprint) with its net, centre X and Y in mm from the board's user origin as the Gerbers are (`absolute: true` measures from the board's absolute zero, for Gerbers written that way), the side it is probed from (Top, Bottom or Both for through-hole), pad size and hole. `units`, if given, is mm or mil; the report is in millimetres. Saved as `<project>-TestPoints.csv` in `dir` (relative to the project's folder; default `Project Outputs`); names with commas or quotes are quoted as CSV fields. `list` gives the file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made. The result also lists the nets with two or more pads that have no test point.", edits: false, effect: Files,
    example: json!({"board": 0, "dir": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("reports.test_point_report", v)?;
        units(&a)?;
        super::needs::ready(s)?;
        let p = document_project(s);
        let flat = coppercraft_model::panel::flatten_project(&p, a.board).map_err(Error::Refused)?;
        let b = flat.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("the project has no board {}", a.board)))?;
        let mm = |n: i64| n as f64 / 1e6;
        let origin = b.options.as_ref().map(|o| o.origin).filter(|_| !a.absolute).unwrap_or_default();
        let top = Layer::Copper(0);
        let mut rows = vec![];
        let mut probed = std::collections::BTreeSet::new();
        let mut pads_on = std::collections::BTreeMap::<String, usize>::new();
        for c in &b.components {
            for it in &c.footprint.items {
                let Kind::Pad(pad) = &it.kind else { continue };
                let net = it.net.or(pad.net).and_then(|n| b.net_name(n)).unwrap_or("").to_string();
                if !net.is_empty() {
                    *pads_on.entry(net.clone()).or_default() += 1;
                }
                if !is_test_point(c) {
                    continue;
                }
                let at = c.placement.apply(pad.at) - origin;
                let side = match (pad.hole.is_some() || pad.layer == Layer::MultiLayer, (pad.layer == top) != c.bottom()) {
                    (true, _) => "Both",
                    (false, true) => "Top",
                    (false, false) => "Bottom",
                };
                let hole = pad.hole.as_ref().map_or(String::new(), |h| format!("{:.3}", mm(h.diameter)));
                if !net.is_empty() {
                    probed.insert(net.clone());
                }
                rows.push((net, c.designator.clone(), pad.name.clone(), mm(at.x), mm(at.y), side, format!("{:.3} x {:.3}", mm(pad.size.x), mm(pad.size.y)), hole));
            }
        }
        rows.sort_by(|x, y| (&x.0, &x.1, &x.2).cmp(&(&y.0, &y.1, &y.2)));
        let mut csv = String::from("Net,Designator,Pad,X (mm),Y (mm),Side,Pad Size (mm),Hole (mm)\n");
        for r in &rows {
            let _ = writeln!(csv, "{},{},{},{:.4},{:.4},{},{},{}", csv_field(&r.0), csv_field(&r.1), csv_field(&r.2), r.3, r.4, csv_field(r.5), csv_field(&r.6), csv_field(&r.7));
        }
        let missing: Vec<&String> = pads_on.iter().filter(|(n, k)| **k >= 2 && !probed.contains(*n)).map(|(n, _)| n).collect();
        let dir = out_dir(s, a.dir);
        let name: String = p.name.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
        let file = format!("{name}-TestPoints.csv");
        let path = dir.join(&file);
        let (_, list, _) = super::staged::export(&dir, &[], a.preview, |out| {
            std::fs::write(out.join(&file), &csv).map_err(|e| format!("could not write {}: {e}", path.display()))
        })?;
        let mut warnings = vec![];
        if rows.is_empty() {
            warnings.push("the board has no test points (place TP parts, designators TP1, TP2, ...)".to_string());
        }
        let mut out = json!({"path": path, "test_points": rows.len(), "nets_probed": probed.len(), "nets_without_test_point": missing, "warnings": warnings, "list": list});
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

cmd!(SILKSCREEN_CUT, "reports.silkscreen_cut", "Silkscreen Cut Away", "Lists every silkscreen stroke of board `board` that crosses a solder mask opening, where the Gerber files leave the ink out because it cannot print on bare copper. A board whose silkscreen is not cut at mask openings, as an imported KiCad board's plot settings can say, lists none. Each entry has `at` (nm, where it crosses), `side`, `over` (what opened the mask there: `pad`, `via`, or `drawn` for a shape on the mask layer), and what drew it: the `part` it belongs to and the object's `id`. `top` and `bottom` count the strokes, and how many cross each kind (one over a pad and a via counts for both). At most `limit` are listed (default 500, 0 for all); the counts are always complete.", edits: false, effect: Reads,
    example: json!({"board": 0, "limit": 500}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, limit: Option<usize> }
        let a: A = params("reports.silkscreen_cut", v)?;
        if a.board >= s.project.boards.len() {
            return Err(Error::Refused(format!("no board {}", a.board)));
        }
        let b = coppercraft_model::panel::flatten(&s.project, a.board).map_err(Error::Refused)?;
        let cuts = coppercraft_gerber::silk_cuts(&b, &Default::default());
        let kinds = [(Opener::Pad, "pad"), (Opener::Via, "via"), (Opener::Drawn, "drawn")];
        let count = |side: usize| {
            let on = || cuts.iter().filter(move |c| c.side == side);
            let over: serde_json::Map<String, Value> = kinds.iter().map(|(k, name)| ((*name).into(), on().filter(|c| c.over.contains(k)).count().into())).collect();
            json!({"strokes": on().count(), "over": over})
        };
        let limit = a.limit.filter(|&n| n > 0).unwrap_or(if a.limit.is_some() { usize::MAX } else { 500 });
        let list: Vec<Value> = cuts.iter().take(limit).map(|c| {
            let over: Vec<&str> = kinds.iter().filter(|(k, _)| c.over.contains(k)).map(|k| k.1).collect();
            let part = c.part.and_then(|k| b.components.get(k)).map(|p| &p.designator);
            let side = ["top", "bottom"][c.side];
            json!({"at": c.at, "side": side, "over": over, "part": part, "id": c.item.0})
        }).collect();
        Ok(json!({"top": count(0), "bottom": count(1), "capped": list.len() < cuts.len(), "cut": list}))
    });

#[derive(Deserialize)]
struct R {
    path: PathBuf,
}

cmd!(FAB_FILES_REPORT, "reports.fab_files", "Read Back Fab Files", "Read fabrication files back as the fab will: a zip, a folder or one Gerber or drill file at `path` (relative to the project's folder). Lists each file with what it is (its X2 function, or a guess from its name), its side, how many objects it draws and the area they cover in mm, and warns about anything missing (no top copper, no outline, no drill file) or not understood. Use it to check a fab zip before ordering; the app's Gerber preview (File > Open of the zip) shows the same files.", edits: false, effect: Reads,
    example: json!({"path": "Project Outputs/Fabrication.zip"}),
    run: |s, v| {
        let a: R = params("reports.fab_files", v)?;
        let path = if a.path.is_relative() { s.path.as_deref().map(project_dir).unwrap_or_default().join(&a.path) } else { a.path };
        if !path.exists() {
            return Err(Error::Refused(format!("{} does not exist (write the fab files first with outjob.run, or give the zip's path)", path.display())));
        }
        let layers = coppercraft_gerber::read::read_path(&path).map_err(Error::Refused)?;
        let mm = |n: i64| (n as f64 / 1e3).round() / 1e3;
        let mut warnings = vec![];
        let files: Vec<Value> = layers
            .iter()
            .map(|l| {
                let e = l.extent();
                if l.skipped > 0 {
                    warnings.push(format!("{}: {} commands not understood (step and repeat, or something newer than this reader)", l.name, l.skipped));
                }
                json!({
                    "name": l.name,
                    "function": l.function,
                    "kind": format!("{:?}", l.kind),
                    "side": format!("{:?}", l.side),
                    "objects": l.objs.len(),
                    "extent_mm": if e.is_empty() { Value::Null } else { json!([mm(e.min.x), mm(e.min.y), mm(e.max.x), mm(e.max.y)]) },
                })
            })
            .collect();
        use coppercraft_gerber::read::{Kind as K, Side};
        let has = |k: K, side: Option<Side>| layers.iter().any(|l| l.kind == k && side.is_none_or(|s| l.side == s) && !l.objs.is_empty());
        for (ok, what) in [(has(K::Copper, Some(Side::Top)), "no top copper Gerber"), (has(K::Profile, None), "no board outline (Edge_Cuts or Profile) Gerber"), (has(K::Drill, None) || !has(K::Copper, Some(Side::Bottom)), "no drill file")] {
            if !ok {
                warnings.push(format!("{what} in {}", path.display()));
            }
        }
        Ok(json!({"path": path, "files": files, "warnings": warnings}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::Point;
    use coppercraft_model::pcb::{Kind, Layer};
    use serde_json::json;

    /// The Gerber warning counts vias as vias, and the command it names lists every stroke with
    /// its place, also with the silkscreen rule off, when `pcb.drc` says nothing.
    #[test]
    fn silkscreen_cut_over_a_via_is_listed_by_the_command_the_warning_names() {
        let dir = std::env::temp_dir().join(format!("coppercraft-silkcut-{}", std::process::id()));
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let Kind::Via(v) = &mut s.project.boards[0].items[0].kind else { panic!("no via") };
        v.mask.open.top = true;
        let mut line = (*s.project.boards[0].items[0]).clone();
        (line.id, line.net) = (coppercraft_model::Id(9_999), None);
        line.kind = Kind::Track { layer: Layer::TopOverlay, a: Point { x: 3_000_000, y: 5_000_000 }, b: Point { x: 7_000_000, y: 5_000_000 }, width: 150_000 };
        s.project.boards[0].items.push(line.into());
        let r = s.run("reports.silkscreen_cut", json!({})).unwrap();
        assert_eq!((&r["top"], &r["bottom"]["strokes"]), (&json!({"strokes": 1, "over": {"pad": 0, "via": 1, "drawn": 0}}), &json!(0)));
        assert_eq!((&r["cut"][0]["at"], &r["cut"][0]["over"], &r["capped"]), (&json!({"x": 5_000_000, "y": 5_000_000}), &json!(["via"]), &json!(false)));
        let w = s.run("export.gerbers", json!({"dir": dir})).unwrap()["warnings"].to_string();
        assert!(w.contains("(1 over vias)") && w.contains("reports.silkscreen_cut"), "{w}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every Fabrication and Assembly Outputs command writes its file for the LED board.
    #[test]
    fn fab_and_assembly_outputs_of_the_led_board() {
        let dir = std::env::temp_dir().join(format!("coppercraft-fabout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        let files = |r: &serde_json::Value| r["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect::<Vec<_>>();
        let drill = files(&s.run("export.nc_drill", json!({})).unwrap());
        assert!(!drill.is_empty() && drill.iter().all(|f| f.ends_with(".drl") && f.contains("Project Outputs")), "{drill:?}");
        let pnp = files(&s.run("export.pick_and_place", json!({"dir": "asm"})).unwrap());
        assert_eq!(pnp.len(), 1, "{pnp:?}");
        let text = std::fs::read_to_string(&pnp[0]).unwrap();
        for c in &s.project.boards[0].components {
            // The logo is printed, not placed.
            assert_eq!(text.contains(&c.designator), c.designator != "LOGO1", "{} in the pick and place", c.designator);
        }
        assert!(s.run("export.pick_and_place", json!({"units": "inch"})).unwrap_err().to_string().contains("not mm or mil"));
        let net = files(&s.run("export.netlist", json!({})).unwrap());
        assert!(std::fs::read_to_string(&net[0]).unwrap().contains("GND"));
        // No test points on the LED board: an empty report that says so and names the nets.
        let r = s.run("reports.test_point_report", json!({})).unwrap();
        assert_eq!(r["test_points"], 0);
        assert!(r["warnings"][0].as_str().unwrap().contains("no test points"));
        assert!(r["nets_without_test_point"].as_array().unwrap().iter().any(|n| n == "GND"), "{r}");
        assert!(s.run("export.nc_drill", json!({"board": 4})).unwrap_err().to_string().contains("no board 4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fab templates send the outline and V-score only: courtyards (Mechanical 15) and other
    /// drawing layers never reach the fab zip, though the default job plots them as Altium does.
    #[test]
    fn fab_template_zips_carry_no_courtyards() {
        let dir = std::env::temp_dir().join(format!("coppercraft-mech-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        let zip = |s: &mut Session, out: &str, job: Option<&str>| {
            let mut p = json!({"dir": out, "only": "Fabrication"});
            if let Some(j) = job {
                p["job"] = json!(format!("{}/../../templates/outjobs/{j}.ccoutjob", env!("CARGO_MANIFEST_DIR")));
            }
            let r = s.run("outjob.run", p).unwrap();
            let path = r["outputs"][0]["path"].as_str().unwrap().to_string();
            assert!(path.ends_with(".zip"), "{r}");
            (String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned(), path)
        };
        // Courtyards are off by default, as in Altium's fab outputs.
        let (z, _) = zip(&mut s, "default", None);
        assert!(z.contains("Edge_Cuts.gbr") && !z.contains("Mechanical_15"), "the default job plots the LED board's courtyards");
        for job in ["JLCPCB", "PCBWay"] {
            let (z, path) = zip(&mut s, job, Some(job));
            assert!(z.contains("Edge_Cuts.gbr") && !z.contains("Mechanical_"), "{job} zip has a mechanical layer");
            // Read back, the zip has everything a fab needs and nothing the reader does not know.
            let back = s.run("reports.fab_files", json!({"path": path})).unwrap();
            assert_eq!(back["warnings"], json!([]), "{back}");
            let files = back["files"].as_array().unwrap();
            let f_cu = files.iter().find(|f| f["function"] == "Copper,L1,Top").unwrap_or_else(|| panic!("{back}"));
            assert!(f_cu["objects"].as_u64().unwrap() > 10 && f_cu["side"] == "Top", "{f_cu}");
            assert!(files.iter().any(|f| f["kind"] == "Drill"), "{back}");
        }
        let missing = s.run("reports.fab_files", json!({"path": "nowhere.zip"})).unwrap_err().to_string();
        assert!(missing.contains("does not exist") && missing.contains("outjob.run"), "{missing}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The JLC job names the BOM lines JLC cannot place: no LCSC part, or no value to check
    /// against. Each problem is said once, though the BOM and the assembly drawing both find it.
    #[test]
    fn the_jlc_job_names_bom_lines_without_an_lcsc_part_or_a_value() {
        let dir = std::env::temp_dir().join(format!("coppercraft-lcsc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        // The LED board's J1 has no LCSC number; take its value away too, on the board and on the
        // schematic (the BOM falls back to the schematic part), whatever the library gave it.
        let strip = |params: &mut Vec<coppercraft_model::Param>| params.retain(|p| !p.name.eq_ignore_ascii_case("Value") && !p.name.eq_ignore_ascii_case("LCSC"));
        strip(&mut s.project.boards[0].components.iter_mut().find(|c| c.designator == "J1").unwrap().params);
        crate::commands::edit_sch_parts(&mut s, |c| c.designator == "J1", |c| strip(&mut c.params));
        let job = format!("{}/../../templates/outjobs/JLCPCB.ccoutjob", env!("CARGO_MANIFEST_DIR"));
        let r = s.run("outjob.run", json!({"dir": "out", "job": job})).unwrap();
        let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        // Said once each, naming the designator; the wording may change.
        let about = |key: &str| w.iter().filter(|m| m.contains(key)).copied().collect::<Vec<&str>>();
        let lcsc = about("LCSC");
        assert!(lcsc.len() == 1 && lcsc[0].contains("J1"), "{w:?}");
        let value = about("Comment");
        assert!(value.len() == 1 && value[0].contains("J1") && value[0].contains("Value"), "{w:?}");
        // design.check lists the same part, without blocking.
        let c = s.run("design.check", json!({"board": 0})).unwrap();
        let v = c["checks"].as_array().unwrap().iter().find(|c| c["name"] == "value").unwrap_or_else(|| panic!("{c}"));
        assert_eq!((v["blocking"].as_bool(), v["count"].as_u64()), (Some(false), Some(1)), "{v}");
        assert!(v["details"][0].as_str().unwrap().starts_with("J1: no Value"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A TP part's pad is reported with its net, position and side.
    #[test]
    fn a_test_point_part_is_reported() {
        let dir = std::env::temp_dir().join(format!("coppercraft-tp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "TP-1.5", "designator": "TP1", "at": ["5mm", "5mm"]})).unwrap();
        let r = s.run("reports.test_point_report", json!({})).unwrap();
        assert_eq!(r["test_points"], 1, "{r}");
        let text = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
        assert!(text.lines().nth(1).unwrap().contains(",1,5.0000,5.0000,Top,"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A net name with a comma or quote is written as one CSV field.
    #[test]
    fn a_test_point_net_name_with_a_comma_and_quotes_is_quoted_in_the_csv() {
        let dir = std::env::temp_dir().join(format!("coppercraft-tp-csv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "TP-1.5", "designator": "TP1", "at": ["5mm", "5mm"]})).unwrap();
        let net = r#"D0,"D1""#;
        s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": [net], "pads": {"TP1.1": net}})).unwrap();
        let r = s.run("reports.test_point_report", json!({})).unwrap();
        let text = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
        let line = text.lines().nth(1).unwrap();
        assert_eq!(line, r#""D0,""D1""",TP1,1,5.0000,5.0000,Top,1.500 x 1.500,"#, "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The probe positions share the Gerbers' origin, so the two line up on the fixture.
    #[test]
    fn test_points_are_measured_from_the_user_origin_as_the_gerbers_are() {
        let dir = std::env::temp_dir().join(format!("coppercraft-tp-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "TP-1.5", "designator": "TP1", "at": ["5mm", "5mm"]})).unwrap();
        s.run("pcb.board.options", json!({"origin": ["2mm", "1mm"]})).unwrap();
        for (params, at) in [(json!({}), ",1,3.0000,4.0000,Top,"), (json!({"absolute": true}), ",1,5.0000,5.0000,Top,")] {
            let r = s.run("reports.test_point_report", params).unwrap();
            let text = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
            assert!(text.lines().nth(1).unwrap().contains(at), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Absolute Gerbers say which files are measured elsewhere, and those can be written to match.
    #[test]
    fn absolute_gerbers_name_the_files_that_need_absolute_too() {
        let dir = std::env::temp_dir().join(format!("coppercraft-abs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        let warned = |s: &mut crate::Session, absolute: bool| {
            let r = s.run("export.gerbers", json!({"dir": "gerbers", "absolute": absolute})).unwrap();
            r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("export.pick_and_place"))
        };
        let table = |s: &mut crate::Session, absolute: bool| s.run("reports.pick_place", json!({"absolute": absolute})).unwrap()["rows"].clone();
        let file = |s: &mut crate::Session, absolute: bool| {
            let r = s.run("export.pick_and_place", json!({"absolute": absolute})).unwrap();
            let text = std::fs::read_to_string(r["files"][0].as_str().unwrap()).unwrap();
            text.lines().filter(|l| !l.contains("Date:") && !l.contains("Time:")).collect::<Vec<_>>().join("\n")
        };
        assert!(!warned(&mut s, true), "the user origin is absolute zero");
        let zero = (table(&mut s, false), file(&mut s, false));
        s.run("pcb.board.options", json!({"origin": ["2mm", "1mm"]})).unwrap();
        assert!(warned(&mut s, true) && !warned(&mut s, false));
        assert_eq!((table(&mut s, true), file(&mut s, true)), zero);
        assert!(table(&mut s, false) != zero.0 && file(&mut s, false) != zero.1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn saved_led(suffix: &str) -> (std::path::PathBuf, Session) {
        let root = std::env::temp_dir().join(format!("coppercraft-{suffix}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": root.join("led.ccprj")})).unwrap();
        (root, s)
    }

    fn snapshot(dir: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect()
    }

    fn names(r: &serde_json::Value) -> Vec<String> {
        r["list"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn nc_drill_preview_lists_the_same_files_and_a_refusal_keeps_the_folder() {
        let (root, mut s) = saved_led("fabout-ncdrill");
        let target = root.join("out");
        let preview = s.run("export.nc_drill", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        let real = s.run("export.nc_drill", json!({"dir": target})).unwrap();
        assert_eq!(names(&preview), names(&real));
        assert!(!names(&real).is_empty());
        assert!(real["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(false)));
        let again = s.run("export.nc_drill", json!({"dir": target})).unwrap();
        assert!(again["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(true)));
        let before = snapshot(&target);
        let e = s.run("export.nc_drill", json!({"dir": target, "board": 4})).unwrap_err().to_string();
        assert!(e.contains("no board 4"), "{e}");
        assert_eq!(snapshot(&target), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pick_and_place_preview_lists_the_same_files_and_a_refusal_keeps_the_folder() {
        let (root, mut s) = saved_led("fabout-pnp");
        let target = root.join("out");
        let preview = s.run("export.pick_and_place", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        let real = s.run("export.pick_and_place", json!({"dir": target})).unwrap();
        assert_eq!(names(&preview), names(&real));
        assert!(!names(&real).is_empty());
        assert!(real["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(false)));
        let again = s.run("export.pick_and_place", json!({"dir": target})).unwrap();
        assert!(again["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(true)));
        let before = snapshot(&target);
        let e = s.run("export.pick_and_place", json!({"dir": target, "board": 4})).unwrap_err().to_string();
        assert!(e.contains("no board 4"), "{e}");
        assert_eq!(snapshot(&target), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_refused_board_or_unit_keeps_the_folder() {
        let (root, mut s) = saved_led("fabout-refused");
        let target = root.join("out");
        let e = s.run("export.netlist", json!({"dir": target, "board": 4})).unwrap_err().to_string();
        assert!(e.contains("no board 4"), "{e}");
        assert!(!target.exists(), "a refused netlist made the folder");
        for cmd in ["export.nc_drill", "export.netlist", "reports.test_point_report", "export.pick_and_place"] {
            let e = s.run(cmd, json!({"dir": target, "units": "inch"})).unwrap_err().to_string();
            assert!(e.contains("units") && e.contains("mm or mil"), "{cmd}: {e}");
            assert!(!target.exists(), "{cmd} wrote something");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_point_report_preview_writes_nothing_and_lists_the_file() {
        let (root, mut s) = saved_led("fabout-tp-preview");
        s.run("pcb.place.footprint", json!({"part": "TP-1.5", "designator": "TP1", "at": ["5mm", "5mm"]})).unwrap();
        let target = root.join("out");
        let preview = s.run("reports.test_point_report", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        let real = s.run("reports.test_point_report", json!({"dir": target})).unwrap();
        assert_eq!(names(&preview), names(&real));
        assert_eq!(real["list"][0]["replaces"], json!(false));
        let again = s.run("reports.test_point_report", json!({"dir": target})).unwrap();
        assert_eq!(again["list"][0]["replaces"], json!(true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn netlist_preview_lists_the_same_files_and_a_refusal_keeps_the_folder() {
        let (root, mut s) = saved_led("fabout-netlist");
        let target = root.join("out");
        let preview = s.run("export.netlist", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        let real = s.run("export.netlist", json!({"dir": target})).unwrap();
        assert_eq!(names(&preview), names(&real));
        assert!(!names(&real).is_empty());
        assert!(real["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(false)));
        let again = s.run("export.netlist", json!({"dir": target})).unwrap();
        assert!(again["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(true)));
        let before = snapshot(&target);
        let mut empty = crate::session();
        let e = empty.run("export.netlist", json!({"dir": target})).unwrap_err().to_string();
        assert!(e.contains("no schematic sheets"), "{e}");
        assert_eq!(snapshot(&target), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
