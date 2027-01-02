//! Sheet frames: templates for the border and title block on every sheet, the company logo they
//! show, and the revision and date stamp they fill in by themselves.

use super::sheets::{SheetFields, apply_sheet_fields};
use crate::{no_params, Command, Error, params};
use coppercraft_model::frame::{self, Fields, Orientation, Stamp};
use coppercraft_model::geom::to_mm;
use coppercraft_model::{Param, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_SHEET_TEMPLATE_APPLY, &SCH_SHEET_TEMPLATE_LIST, &SCH_SHEET_FRAME, &PROJECT_LOGO]
}

/// The display options of `sch.sheet.set`: the paper's colour, whether the border and its zones are
/// drawn, and the parameters to take away. A parameter the sheet does not have is refused by name.
pub(crate) fn set_display(sheet: &mut sch::Sheet, color: Option<&Value>, border: Option<bool>, zones: Option<bool>, remove: &[String]) -> crate::Result<()> {
    if let Some(c) = color {
        sheet.frame.sheet_color = super::sheets::colour(c)?;
    }
    if let Some(on) = border {
        sheet.frame.hide_border = !on;
    }
    if let Some(on) = zones {
        sheet.frame.hide_zones = !on;
    }
    for name in remove {
        let at = sheet.params.iter().position(|p| p.name.eq_ignore_ascii_case(name)).ok_or_else(|| {
            let have: Vec<&str> = sheet.params.iter().map(|p| p.name.as_str()).collect();
            Error::Refused(format!("sheet {} has no parameter `{name}` (it has {})", sheet.name, if have.is_empty() { "none".to_string() } else { have.join(", ") }))
        })?;
        sheet.params.remove(at);
    }
    Ok(())
}

/// A sheet's paper, orientation, template and parameters, as commands report them.
pub(crate) fn sheet_json(sh: &sch::Sheet) -> Value {
    json!({
        "name": sh.name,
        "size": [sh.size.x, sh.size.y],
        "paper": frame::paper_of(sh.size).map(|p| p.name),
        "orientation": Orientation::of(sh.size).name().to_lowercase(),
        "x_zones": sh.frame.x_zones,
        "y_zones": sh.frame.y_zones,
        "margin": sh.frame.margin,
        "border_color": sh.frame.border_color.map(|c| format!("#{c:06X}")),
        "sheet_color": sh.frame.sheet_color.map(|c| format!("#{c:06X}")),
        "show_border": !sh.frame.hide_border,
        "show_zones": !sh.frame.hide_zones,
        "template": if sh.template.is_empty() { frame::DEFAULT } else { &sh.template },
        "params": sh.params.iter().map(|p| json!({p.name.clone(): p.value.clone()})).collect::<Vec<_>>(),
    })
}

/// One row of a title block's revision history.
#[derive(Deserialize)]
pub(crate) struct Revision {
    rev: String,
    #[serde(default)]
    date: String,
    #[serde(default, alias = "description")]
    note: String,
    #[serde(default)]
    by: String,
}

/// Set the subtitle, the drawing notes (`Note1`...) and the revision history (`Rev1`, `Rev1 Date`,
/// `Rev1 Note`, `Rev1 By`...) in a sheet's or the project's parameters. A list replaces the one
/// before it, however long that was.
pub(crate) fn set_lists(params: &mut Vec<Param>, subtitle: Option<String>, notes: Option<Vec<String>>, revisions: Option<Vec<Revision>>) {
    if let Some(v) = subtitle {
        super::sheets::set_param(params, "Subtitle", v);
    }
    if let Some(notes) = notes {
        params.retain(|p| !frame::in_list(&p.name, "note"));
        for (i, note) in notes.into_iter().filter(|n| !n.trim().is_empty()).enumerate() {
            params.push(Param { name: format!("Note{}", i + 1), value: note });
        }
    }
    if let Some(revisions) = revisions {
        params.retain(|p| !frame::in_list(&p.name, "rev"));
        for (i, r) in revisions.into_iter().enumerate() {
            for (field, value) in [("", r.rev), (" Date", r.date), (" Note", r.note), (" By", r.by)] {
                if !value.trim().is_empty() {
                    params.push(Param { name: format!("Rev{}{field}", i + 1), value });
                }
            }
        }
    }
}

/// The day of Unix time `secs` where this computer is.
fn local_date(secs: i64) -> String {
    let offset = jiff::Timestamp::from_second(secs).map_or(0, |t| jiff::tz::TimeZone::system().to_offset(t).seconds());
    frame::date_of(secs + i64::from(offset))
}

/// What title blocks fill in by themselves for the project saved at `path`: the last commit's
/// short id (with "+" when anything changed since) and its day, else the day of the last save,
/// else today.
pub(crate) fn stamp(path: Option<&Path>, unsaved: bool) -> Stamp {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut st = Stamp { revision: String::new(), date: local_date(now), files: vec![] };
    let Some(file) = path.and_then(|p| coppercraft_model::file::locate(p).ok()) else { return st };
    if !unsaved && let Some(t) = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
        st.date = local_date(t.as_secs() as i64);
    }
    if let Ok(repo) = coppercraft_vcs::open(&file)
        && let Some(head) = repo.log(1).ok().and_then(|l| l.into_iter().next())
    {
        let changed = unsaved || repo.status().is_ok_and(|c| !c.is_empty());
        st.revision = format!("{}{}", head.short, if changed { "+" } else { "" });
        if !changed {
            st.date = local_date(head.time);
        }
    }
    st
}

cmd!(SCH_SHEET_TEMPLATE_APPLY, "sch.sheet.template.apply", "Apply Sheet Template", "Give every sheet the same `template` (border and title block), and optionally the same `size` (A4 A3 A2 A1 A0, ANSI A B C D E) and `orientation` (landscape or portrait). Title block parameters given here (`title`, `subtitle`, `number`, `rev`, `drawn_by`, `checked_by`, `company`, `notes`: [\"text\", ...], `revisions`: [{rev, date, note, by}] oldest first, `params`) are set on the project, so every sheet shows them. A new list replaces the old one and [] clears it; a sheet with its own notes or revisions (sch.sheet.set) shows those instead.", edits: true,
    example: json!({"template": "Column", "size": "A3", "orientation": "landscape", "company": "Acme Ltd", "notes": ["All resistors 1%, 0402 unless marked."], "revisions": [{"rev": "A", "date": "2026-12-02", "note": "First release", "by": "AB"}]}),
    run: |s, v| {
        let f: SheetFields = params("sch.sheet.template.apply", v)?;
        if s.project.sheets.is_empty() {
            return Err(Error::Refused("the project has no sheets yet: add one with sch.sheet.add".into()));
        }
        let templates = frame::templates(&s.project);
        for sh in &mut s.project.sheets {
            let one = SheetFields { size: f.size.clone(), orientation: f.orientation.clone(), template: f.template.clone(), width: f.width, height: f.height, ..SheetFields::default() };
            apply_sheet_fields(&templates, sh, one)?;
        }
        for (name, value) in [("Title", f.title), ("Revision", f.rev), ("DrawnBy", f.drawn_by), ("CheckedBy", f.checked_by), ("DocumentNumber", f.number), ("Date", f.date), ("Company", f.company)] {
            if let Some(v) = value {
                super::sheets::set_param(&mut s.project.params, name, v);
            }
        }
        set_lists(&mut s.project.params, f.subtitle, f.notes, f.revisions);
        for p in f.params {
            super::sheets::set_param(&mut s.project.params, &p.name, p.value);
        }
        Ok(json!({"sheets": s.project.sheets.iter().map(|x| sheet_json(x)).collect::<Vec<_>>()}))
    });

cmd!(SCH_SHEET_TEMPLATE_LIST, "sch.sheet.template.list", "Sheet Templates", "The sheet templates this project can use (its own `templates/*.ccsheet` first, then the built-in ones) and the paper sizes sheets can be.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.sheet.template.list", v)?;
        let own: Vec<&str> = s.project.templates.iter().map(|t| t.name.as_str()).collect();
        let templates: Vec<Value> = frame::templates(&s.project).iter().map(|t| json!({"name": t.name, "description": t.description, "from": if own.contains(&t.name.as_str()) { "project" } else { "built-in" }})).collect();
        let papers: Vec<Value> = frame::PAPERS.iter().map(|p| json!({"size": p.name, "label": p.label, "landscape_mm": [to_mm(p.width), to_mm(p.height)]})).collect();
        Ok(json!({"templates": templates, "papers": papers, "default": frame::NEW}))
    });

cmd!(SCH_SHEET_FRAME, "sch.sheet.frame", "Sheet Frame", "What sheet `sheet`'s border and title block show: its paper and template, every title block field as filled in (from the sheet's parameters, then the project's, then version control and the last save), the drawing area and the title block in mm, and `cut`: what the title block had to shorten or leave out because the sheet has no room for it (use a bigger `size`, or shorter text).", edits: false, effect: Reads,
    example: json!({"sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize }
        let a: A = params("sch.sheet.frame", v)?;
        let sh = s.project.sheets.get(a.sheet).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no sheet {} (the project has {})", a.sheet, s.project.sheets.len())))?;
        let f = Fields::of(&s.project, a.sheet);
        let names = ["Title", "Subtitle", "DocumentNumber", "Revision", "CurrentRevision", "DrawnBy", "CheckedBy", "Company", "Date", "SheetNumber", "SheetTotal", "DocumentName", "ProjectName"];
        let fields: serde_json::Map<String, Value> = names.iter().map(|n| (n.to_string(), json!(f.get(n).unwrap_or("")))).collect();
        let mm = |r: coppercraft_model::geom::Rect| if r.is_empty() { Value::Null } else { json!({"min": [to_mm(r.min.x), to_mm(r.min.y)], "max": [to_mm(r.max.x), to_mm(r.max.y)]}) };
        let (area, block) = frame::drawing_area(&s.project, sh).map_or((Value::Null, Value::Null), |(a, b)| (mm(a), mm(b)));
        let mut out = sheet_json(sh);
        out["fields"] = Value::Object(fields);
        out["drawing_area_mm"] = area;
        out["title_block_mm"] = block;
        out["cut"] = json!(frame::cuts(&s.project, a.sheet));
        out["logo"] = json!(!s.project.logo.is_empty());
        Ok(out)
    });

cmd!(PROJECT_LOGO, "project.logo", "Company Logo", "Set the company logo every title block shows from the PNG file at `path` (saved with the project as logo.png), or remove it with `clear`: true. The Column and CopperCraft templates show the CopperCraft logo until then, and clearing the upload restores it.", edits: true,
    example: json!({"path": "/path/to/logo.png"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: Option<std::path::PathBuf>, #[serde(default)] clear: bool }
        let a: A = params("project.logo", v)?;
        if a.clear {
            s.project.logo.clear();
            s.project.logo_missing = false;
            return Ok(json!({"logo": false}));
        }
        let path = a.path.ok_or_else(|| Error::Refused("give the logo's `path` (a .png file), or `clear`: true to remove it".into()))?;
        let path = if path.is_relative() { s.path.as_deref().map(super::design::project_dir).unwrap_or_default().join(path) } else { path };
        let bytes = std::fs::read(&path).map_err(|e| Error::Refused(format!("could not read {}: {e}", path.display())))?;
        let Some((w, h)) = png_size(&bytes).filter(|&(w, h)| w > 0 && h > 0) else {
            return Err(Error::Refused(format!("{} is not a PNG image; save the logo as PNG first", path.display())));
        };
        s.project.logo = bytes.into();
        s.project.logo_missing = false;
        Ok(json!({"logo": true, "pixels": [w, h]}))
    });

/// A PNG's width and height from its header.
pub(super) fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some((n(16), n(20)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn sizes_templates_and_fields() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Power", "size": "B", "orientation": "portrait"})).unwrap();
        let sh = &s.project.sheets;
        assert_eq!((sh[0].size.x, sh[0].size.y), (297_000_000, 210_000_000));
        assert_eq!((sh[1].size.x, sh[1].size.y), (279_400_000, 431_800_000));
        // Orientation alone turns the paper; size alone keeps the orientation.
        s.run("sch.sheet.set", json!({"sheet": 1, "orientation": "landscape"})).unwrap();
        let r = s.run("sch.sheet.set", json!({"sheet": 1, "size": "A3", "template": "compact"})).unwrap();
        assert_eq!((r["paper"].as_str(), r["orientation"].as_str(), r["template"].as_str()), (Some("A3"), Some("landscape"), Some("Compact")));
        let e = s.run("sch.sheet.set", json!({"sheet": 0, "template": "Fancy"})).unwrap_err().to_string();
        assert!(e.contains("Standard") && e.contains("Compact"), "{e}");
        assert!(s.run("sch.sheet.set", json!({"sheet": 0, "size": "A5"})).unwrap_err().to_string().contains("Letter"));
        s.run("sch.sheet.template.apply", json!({"template": "Standard", "size": "Tabloid", "company": "Acme", "params": [{"name": "Checked By", "value": "JS"}]})).unwrap();
        assert!(s.project.sheets.iter().all(|x| x.template.is_empty() && x.size.x == 431_800_000));
        let f = s.run("sch.sheet.frame", json!({"sheet": 1})).unwrap();
        assert_eq!(f["template"], "Standard");
        assert_eq!(f["fields"]["Company"], "Acme");
        assert_eq!(f["fields"]["CheckedBy"], "JS");
        assert_eq!(f["fields"]["Title"], "Power");
        assert_eq!(f["fields"]["SheetNumber"], "2");
        assert_eq!(f["paper"], "B");
        assert!(f["fields"]["Date"].as_str().is_some_and(|d| d.len() == 10));
        let list = s.run("sch.sheet.template.list", json!({})).unwrap();
        assert_eq!(list["papers"].as_array().unwrap().len(), 10);
        assert!(s.run("project.logo", json!({"path": "/no/such/logo.png"})).is_err());
    }

    #[test]
    fn notes_and_revisions_are_lists_and_cuts_are_reported() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Other", "notes": ["Own note"]})).unwrap();
        assert!(s.project.sheets.iter().all(|x| x.template == coppercraft_model::frame::NEW));
        let shown = |s: &crate::Session, i: usize| -> Vec<String> {
            coppercraft_model::frame::draw(&s.project, i).into_iter().filter_map(|p| if let coppercraft_model::frame::Prim::Text { text, .. } = p { Some(text) } else { None }).collect()
        };
        s.run("sch.sheet.template.apply", json!({"subtitle": "Buck", "notes": ["One", " ", "Two"], "revisions": [{"rev": "A", "note": "First"}, {"rev": "B", "date": "2026-12-02", "description": "Second", "by": "TH"}]})).unwrap();
        let (main, other) = (shown(&s, 0), shown(&s, 1));
        for t in ["Buck", "One", "Two", "Second", "2026-12-02"] {
            assert!(main.iter().any(|m| m == t), "{t}: {main:?}");
        }
        assert!(other.iter().any(|t| t == "Own note") && !other.iter().any(|t| t == "One") && other.iter().any(|t| t == "Second"), "{other:?}");
        let f = s.run("sch.sheet.frame", json!({"sheet": 0})).unwrap();
        assert_eq!((f["fields"]["CurrentRevision"].as_str(), f["cut"].as_array().map(Vec::len)), (Some("B"), Some(0)), "{f}");
        // A shorter list replaces all of a longer one, and an empty list leaves nothing.
        s.run("sch.sheet.template.apply", json!({"notes": ["Three"], "revisions": []})).unwrap();
        assert_eq!(s.project.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Subtitle", "Note1"]);
        assert!(!shown(&s, 0).iter().any(|t| t == "Revisions"));
        let long: Vec<String> = (0..60).map(|i| format!("Long note {i} that goes on for a while and then some more")).collect();
        s.run("sch.sheet.set", json!({"sheet": 0, "notes": long})).unwrap();
        let f = s.run("sch.sheet.frame", json!({"sheet": 0})).unwrap();
        assert!(f["cut"][0].as_str().is_some_and(|c| c.contains("do not fit")), "{f}");
        // A sheet made from a symbol looks like its parent.
        s.run("sch.sheet.set", json!({"sheet": 0, "template": "Compact"})).unwrap();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "5000mil"], "name": "Child", "create_child": true})).unwrap();
        assert_eq!(s.project.sheets[2].template, "Compact");
    }

    #[test]
    fn a_sheet_with_any_note_of_its_own_hides_the_projects_and_keeps_them_when_saved() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let ten: Vec<String> = (1..=10).map(|i| format!("Project {i}")).collect();
        s.run("sch.sheet.template.apply", json!({"notes": ten})).unwrap();
        let notes = |s: &crate::Session| coppercraft_model::frame::Fields::of(&s.project, 0).notes().into_iter().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(notes(&s), ten, "in number order, not as text");
        // Numbered by hand, as an imported sheet's may be.
        s.run("sch.sheet.set", json!({"sheet": 0, "params": [{"name": "Note2", "value": "Mine"}]})).unwrap();
        assert_eq!(notes(&s), ["Mine"]);
        let dir = std::env::temp_dir().join(format!("cc-sheet-notes-{}", std::process::id()));
        let path = dir.join("n.ccprj");
        s.run("project.save", json!({"path": path, "overwrite": true})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": path})).unwrap();
        assert_eq!(notes(&again), ["Mine"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_note_input_changes_nothing_and_blank_entries_are_left_out() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.set", json!({"sheet": 0, "notes": ["Kept"]})).unwrap();
        let (project, steps) = (s.project.clone(), s.history().0.len());
        assert!(s.run("sch.sheet.set", json!({"sheet": 0, "notes": "not a list"})).is_err());
        assert!(s.run("sch.sheet.set", json!({"sheet": 0, "notes": ["Fine", 2]})).is_err());
        assert!(s.project == project && s.history().0.len() == steps, "a refused command changes nothing");
        let note_params = |s: &crate::Session| s.project.sheets[0].params.iter().filter(|p| coppercraft_model::frame::in_list(&p.name, "note")).map(|p| (p.name.clone(), p.value.clone())).collect::<Vec<_>>();
        s.run("sch.sheet.set", json!({"sheet": 0, "notes": ["First", " ", "\t", "Second"]})).unwrap();
        assert_eq!(note_params(&s), [("Note1".to_string(), "First".to_string()), ("Note2".to_string(), "Second".to_string())], "blank entries are left out");
        s.run("sch.sheet.set", json!({"sheet": 0, "notes": ["  "]})).unwrap();
        assert!(note_params(&s).is_empty(), "whitespace-only entries clear the list");
        s.run("sch.sheet.template.apply", json!({"notes": ["Project"]})).unwrap();
        s.run("sch.sheet.set", json!({"sheet": 0, "params": [{"name": "Note1", "value": "  "}]})).unwrap();
        assert_eq!(coppercraft_model::frame::Fields::of(&s.project, 0).notes(), ["Project"], "a blank own note does not hide the project's");
    }

    #[test]
    fn erc_warns_off_the_sheet_and_under_the_title_block() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "text": "OK"})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["-200mil", "3000mil"], "text": "OFF"})).unwrap();
        let (_, block) = coppercraft_model::frame::drawing_area(&s.project, &s.project.sheets[0]).unwrap();
        let at = [(block.min.x + block.max.x) / 2, (block.min.y + block.max.y) / 2];
        s.run("sch.place.net_label", json!({"sheet": 0, "at": at, "text": "UNDER"})).unwrap();
        let v = super::super::check::erc(&s.project);
        let msgs: Vec<(&str, &str)> = v.iter().filter(|e| e.kind.contains("sheet") || e.kind.contains("title")).map(|e| (e.kind, e.message.as_str())).collect();
        assert_eq!(msgs, [("outside_sheet", "net label OFF on Main is outside the sheet border"), ("under_title_block", "net label UNDER on Main is under the title block")]);
        // The Border template has no title block, so nothing is under it.
        s.run("sch.sheet.set", json!({"sheet": 0, "template": "Border"})).unwrap();
        assert_eq!(super::super::check::erc(&s.project).iter().filter(|e| e.kind == "under_title_block").count(), 0);
    }

    /// Every example's schematic sits inside the border of its sheet and clear of the title block.
    #[test]
    fn examples_fit_their_sheets() {
        for (name, text) in [
            ("usb_led_board", include_str!("../../../../examples/usb_led_board.json")),
            ("led-board", include_str!("../../../../examples/led-board/design.json")),
            ("usb-4layer", include_str!("../../../../examples/usb-4layer/design.json")),
            ("rp2040-min", include_str!("../../../../examples/rp2040-min/design.json")),
        ] {
            let script: serde_json::Value = serde_json::from_str(text).unwrap();
            let steps: Vec<serde_json::Value> = script.as_array().unwrap().iter()
                .take_while(|c| c["command"].as_str().is_some_and(|id| !id.starts_with("pcb.") && id != "project.save" && id != "outjob.run"))
                .cloned().collect();
            let mut s = crate::session();
            s.run_script(&serde_json::Value::Array(steps)).unwrap();
            let off: Vec<String> = super::super::check::erc(&s.project).iter()
                .filter(|e| e.kind == "outside_sheet" || e.kind == "under_title_block").map(|e| e.message.clone()).collect();
            assert!(off.is_empty(), "{name}: {off:#?}");
        }
    }
    #[test]
    fn a_logo_png_must_have_pixels() {
        let dir = std::env::temp_dir().join(format!("coppercraft-logo-pixels-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = |w: u32, h: u32, file: &std::path::Path| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            b.extend_from_slice(&w.to_be_bytes());
            b.extend_from_slice(&h.to_be_bytes());
            std::fs::write(file, b).unwrap();
        };
        let zero = dir.join("zero.png");
        png(0, 1, &zero);
        let mut s = crate::session();
        let e = s.run("project.logo", json!({"path": zero})).unwrap_err().to_string();
        assert!(e.contains("PNG"), "{e}");
        assert!(s.project.logo.is_empty());
        let one = dir.join("one.png");
        png(1, 1, &one);
        s.run("project.logo", json!({"path": one})).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

}
