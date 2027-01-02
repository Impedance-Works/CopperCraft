//! Fab templates shipped with Coppercraft (`templates/` at the repo root, built in so they work
//! offline): export sets with a fab's file layout, and design rules at a fab's minimums. Nothing
//! here knows a fab by name; the templates carry it.

use super::board_mut;
use crate::{Command, Error, params};
use coppercraft_model::geom::to_mm;
use coppercraft_model::pcb::{self, Board, FabRules, Layer, Rule};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Write;

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_ADD_TEMPLATE, &TEMPLATE_OUTJOB_CUSTOM]
}

/// A built-in template: `kind` is `outjob` or `rules`.
pub struct Template {
    pub kind: &'static str,
    pub name: &'static str,
    pub text: &'static str,
}

pub const TEMPLATES: &[Template] = &[
    Template { kind: "outjob", name: "JLCPCB", text: include_str!("../../../../templates/outjobs/JLCPCB.ccoutjob") },
    Template { kind: "outjob", name: "PCBWay", text: include_str!("../../../../templates/outjobs/PCBWay.ccoutjob") },
    Template { kind: "rules", name: "JLCPCB 2-layer", text: include_str!("../../../../templates/rules/JLCPCB 2-layer.ccrules") },
    Template { kind: "rules", name: "PCBWay 2-layer", text: include_str!("../../../../templates/rules/PCBWay 2-layer.ccrules") },
];

fn key(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_suffix(".ccoutjob").or_else(|| s.strip_suffix(".ccrules")).unwrap_or(s);
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

/// The template of `kind` called `name`: case, spaces and dashes are ignored, and a prefix that
/// matches one template only (`jlcpcb` for `JLCPCB 2-layer`) is enough.
pub fn find(kind: &str, name: &str) -> crate::Result<&'static Template> {
    let kind = match key(kind).as_str() {
        "outjob" | "outjobs" | "outputjob" | "job" => "outjob",
        "rules" | "rule" | "designrules" => "rules",
        _ => return Err(Error::Refused(format!("no template kind `{kind}`: use \"outjob\" or \"rules\""))),
    };
    let of_kind: Vec<&Template> = TEMPLATES.iter().filter(|t| t.kind == kind).collect();
    let k = key(name);
    let starts: Vec<&&Template> = of_kind.iter().filter(|t| !k.is_empty() && key(t.name).starts_with(&k)).collect();
    match of_kind.iter().find(|t| key(t.name) == k) {
        Some(t) => Ok(t),
        None if starts.len() == 1 => Ok(starts[0]),
        None => {
            let names: Vec<String> = of_kind.iter().map(|t| format!("\"{}\"", t.name)).collect();
            Err(Error::Refused(format!("no {kind} template `{name}`: use one of {}", names.join(", "))))
        }
    }
}

/// A `.ccrules` template: its header and rules.
fn parse_rules(t: &Template) -> (Value, Vec<Rule>) {
    let mut lines = t.text.lines().filter(|l| !l.trim().is_empty());
    let head: Value = lines.next().and_then(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    (head, lines.filter_map(|l| serde_json::from_str(l).ok()).collect())
}

/// Merge `rules` into the board's by name. A replaced rule keeps its place in the priority order;
/// a new board-wide rule goes last of its kind, a new narrower one (`IsVia`) first.
fn merge(board: &mut Vec<Rule>, rules: Vec<Rule>) -> (usize, usize) {
    let (mut added, mut replaced) = (0, 0);
    for mut r in rules {
        if let Some(x) = board.iter_mut().find(|x| x.name().eq_ignore_ascii_case(r.name())) {
            r.set_priority(x.priority());
            *x = r;
            replaced += 1;
            continue;
        }
        let same = || board.iter().filter(|x| x.kind() == r.kind()).map(|x| x.priority());
        if r.scope1().eq_ignore_ascii_case("all") {
            r.set_priority(same().max().unwrap_or(0) + 1);
        } else {
            let top = same().min().unwrap_or(1);
            for x in board.iter_mut().filter(|x| x.kind() == r.kind()) {
                x.set_priority(x.priority() + 1);
            }
            r.set_priority(top);
        }
        board.push(r);
        added += 1;
    }
    (added, replaced)
}

cmd!(PROJECT_ADD_TEMPLATE, "project.add_template", "Add Template", "Add a built-in fab template to the project. `kind: \"outjob\"` copies an export set (JLCPCB or PCBWay: the BOM and pick-and-place columns, file names and zip layout that fab asks for) into the project folder as <name>.ccoutjob, for outjob.run `job`; save the project first. `kind: \"rules\"` imports design rules at a fab's minimums (\"JLCPCB 2-layer\", \"PCBWay 2-layer\") into board `board`, replacing rules of the same name, refills the pours the new clearances made out of date (in the app they wait for a repour, and `stale_pours` names them), and records the template so design.check reports against it, silkscreen limits included. Each template names the page its numbers come from and the date they were checked.", edits: true, effect: Files,
    example: json!({"kind": "rules", "name": "JLCPCB 2-layer", "board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { kind: String, name: String, #[serde(default)] board: usize }
        let a: A = params("project.add_template", v)?;
        let t = find(&a.kind, &a.name)?;
        if t.kind == "outjob" {
            let dir = project_folder(s, t.name)?;
            let path = dir.join(format!("{}.ccoutjob", t.name));
            if std::fs::read_to_string(&path).is_ok_and(|old| old != t.text) {
                return Err(Error::Refused(format!("{} already exists and differs from the template: rename or delete it first", path.display())));
            }
            std::fs::write(&path, t.text).map_err(|e| Error::Refused(format!("could not write {}: {e}", path.display())))?;
            let job = coppercraft_outjob::OutJob::parse(t.text).map_err(|e| Error::Refused(e.to_string()))?;
            let outputs: Vec<Value> = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| json!(format!("{}/{}", c.name, o.name)))).collect();
            return Ok(json!({"kind": "outjob", "name": t.name, "path": path, "job": format!("{}.ccoutjob", t.name), "outputs": outputs, "note": job.extra.get("description")}));
        }
        let (head, rules) = parse_rules(t);
        let text = |k: &str| head[k].as_str().unwrap_or("").to_string();
        let len = |k: &str| super::parse_len(head[k].as_str().unwrap_or("")).unwrap_or(0);
        let info = FabRules { name: t.name.into(), source: text("source"), checked: text("checked"), silk_min_width: len("silk_min_width"), silk_min_text_height: len("silk_min_text_height") };
        let refill = s.refill_pours;
        let b = board_mut(s, a.board)?;
        let was_stale = coppercraft_pour::stale(b);
        let (added, replaced) = merge(&mut b.rules, rules);
        b.fab.get_or_insert_with(Default::default).rules = Some(info.clone());
        // New clearances change what a pour should look like: refill the pours that were up to
        // date, so importing a fab's rules never leaves a clean board failing DRC. Pours that were
        // already stale stay as the designer left them.
        let mut old = coppercraft_pour::stale(b);
        old.retain(|id| !was_stale.contains(id));
        let pours = super::pour::touch(b, old, refill)?;
        let limits: Vec<Value> = b.rules.iter().filter(|r| r.props().iter().any(|(k, v)| k.eq_ignore_ascii_case("COMMENT") && v.contains(&info.source))).map(|r| json!(r.name())).collect();
        Ok(json!({"kind": "rules", "name": t.name, "source": info.source, "checked": info.checked, "added": added, "replaced": replaced, "rules": limits, "repoured": pours.repoured, "stale_pours": pours.stale,
            "silk_min_width": format!("{}mm", to_mm(info.silk_min_width)), "silk_min_text_height": format!("{}mm", to_mm(info.silk_min_text_height))}))
    });

cmd!(TEMPLATE_OUTJOB_CUSTOM, "template.outjob.custom", "Custom Export Set", "Add an export set that is not tied to a fab, for a manufacturer other than JLCPCB and PCBWay: zipped Gerbers and drill files, a generic BOM and pick and place, and the drawings. `name` is what you want to call it (default Custom); it becomes <name>.ccoutjob in the project folder, numbered if that file exists, so no job is ever overwritten. Change, remove or add outputs with the outjob.output commands, then make the files with outjob.run `job`. Save the project first.", edits: false, effect: Files,
    example: json!({"name": "My fab"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: Option<String> }
        let a: A = params("template.outjob.custom", v)?;
        let name = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Custom");
        let name = name.strip_suffix(".ccoutjob").unwrap_or(name);
        let dir = project_folder(s, name)?;
        let stem: String = name.chars().map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' }).collect();
        let job = coppercraft_outjob::OutJob::default_fab(name);
        let mut n = 1;
        let (file, path) = loop {
            let file = if n == 1 { format!("{stem}.ccoutjob") } else { format!("{stem}-{n}.ccoutjob") };
            let path = dir.join(&file);
            let failed = |e: std::io::Error| Error::Refused(format!("could not write {}: {e}", path.display()));
            match std::fs::File::create_new(&path) {
                Ok(mut f) => {
                    f.write_all(job.to_text().as_bytes()).map_err(failed)?;
                    break (file, path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(failed(e)),
            }
        };
        let outputs: Vec<Value> = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| json!(format!("{}/{}", c.name, o.name)))).collect();
        Ok(json!({"kind": "outjob", "name": name, "path": path, "job": file, "outputs": outputs}))
    });

/// The saved project's folder, where its export sets live.
fn project_folder(s: &crate::Session, job: &str) -> crate::Result<std::path::PathBuf> {
    let Some(p) = s.path.as_deref() else {
        return Err(Error::Refused(format!("save the project first (project.save), then add the {job} export set: it is a file in the project folder")));
    };
    Ok(if p.is_dir() { p.to_path_buf() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() })
}

/// Against the rules in force, when the board's rules came from a template: the verdict and what
/// fails. Copper by the board's own rules, silkscreen by the template's line width and text height.
pub fn capability(b: &Board) -> Option<(String, Vec<Value>)> {
    let f = b.fab.as_ref()?.rules.as_ref()?;
    let mut fails: Vec<Value> = coppercraft_drc::check_rules(b, &b.rules)
        .into_iter()
        .filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Width | coppercraft_drc::Kind::Hole | coppercraft_drc::Kind::AnnularRing | coppercraft_drc::Kind::ViaSize | coppercraft_drc::Kind::EdgeClearance))
        .map(|v| json!({"message": v.message, "at": v.at}))
        .collect();
    let silk = |l: Layer| matches!(l, Layer::TopOverlay | Layer::BottomOverlay);
    let (w, h) = (f.silk_min_width, f.silk_min_text_height);
    let mut check = |what: String, item: &pcb::Item| match &item.kind {
        pcb::Kind::Track { layer, width, .. } | pcb::Kind::Arc { layer, width, .. } if silk(*layer) && *width < w => {
            fails.push(json!(format!("{what}: silkscreen line {} mm wide, {} needs {} mm", to_mm(*width), f.name, to_mm(w))));
        }
        pcb::Kind::Text(t) if silk(t.layer) && (t.height < h || t.stroke < w) => {
            fails.push(json!(format!("{what}: text \"{}\" is {} mm high with {} mm strokes, {} needs {} mm and {} mm (pcb.set_text or a bigger height)", t.text, to_mm(t.height), to_mm(t.stroke), f.name, to_mm(h), to_mm(w))));
        }
        _ => {}
    };
    for i in &b.items {
        check(format!("item {}", i.id.0), i);
    }
    for c in &b.components {
        for i in &c.footprint.items {
            check(c.designator.clone(), i);
        }
    }
    let verdict = if fails.is_empty() { format!("meets the {} rules ({} checked {})", f.name, f.source, f.checked) } else { format!("does not meet the {} rules: {} problem(s)", f.name, fails.len()) };
    Some((verdict, fails))
}

#[cfg(test)]
mod tests {
    use super::TEMPLATES;
    use serde_json::json;

    #[test]
    fn a_custom_output_job_runs_and_never_overwrites_another() {
        let dir = std::env::temp_dir().join(format!("cc-custom-outjob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        assert!(s.run("template.outjob.custom", json!({})).unwrap_err().to_string().contains("save the project first"));
        s.run("pcb.board.add", json!({"name": "b"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
        s.run("project.save", json!({"path": dir.join("p.ccprj")})).unwrap();
        let first = s.run("template.outjob.custom", json!({"name": "Acme / Boards"})).unwrap();
        assert_eq!(first["job"], "Acme _ Boards.ccoutjob");
        std::fs::write(dir.join("Acme _ Boards.ccoutjob"), std::fs::read_to_string(dir.join("Acme _ Boards.ccoutjob")).unwrap() + "\n").unwrap();
        let kept = std::fs::read(dir.join("Acme _ Boards.ccoutjob")).unwrap();
        assert_eq!(s.run("template.outjob.custom", json!({"name": "Acme / Boards"})).unwrap()["job"], "Acme _ Boards-2.ccoutjob");
        assert_eq!(std::fs::read(dir.join("Acme _ Boards.ccoutjob")).unwrap(), kept);
        assert_eq!(s.run("template.outjob.custom", json!({})).unwrap()["job"], "Custom.ccoutjob");
        let ran = s.run("outjob.run", json!({"job": "Acme _ Boards.ccoutjob", "dir": "out"})).unwrap().to_string();
        for file in [".zip", "-BOM.csv", "-PnP.csv", "-Assembly.pdf"] {
            assert!(ran.contains(file), "{file} not in {ran}");
        }
        let lower = ran.to_ascii_lowercase();
        assert!(!lower.contains("jlc") && !lower.contains("pcbway"), "{ran}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_template_parses() {
        for t in TEMPLATES {
            if t.kind == "outjob" {
                coppercraft_outjob::OutJob::parse(t.text).unwrap();
            } else {
                let (head, rules) = super::parse_rules(t);
                assert_eq!(head["format"], "ccrules 1", "{}", t.name);
                assert!(head["source"].as_str().unwrap().starts_with("https://") && head["checked"].as_str().unwrap().len() == 10, "{}", t.name);
                assert_eq!(rules.len(), t.text.lines().count() - 1, "{} has a line that is not a rule", t.name);
                assert!(rules.iter().all(|r| r.warnings().is_empty()), "{}", t.name);
            }
        }
    }

    /// JLCPCB's published soldermask bridge (0.10 mm, 1 oz green) holds the USB-C's 0.5 mm
    /// pitch contacts: their webs are 0.10 mm at the default mask expansion.
    #[test]
    fn jlc_sliver_rule_passes_the_usb_c_contacts() {
        use coppercraft_model::geom::{BoardPlacement, mm, pt};
        use coppercraft_model::pcb::{Board, Component, Edge};
        let t = TEMPLATES.iter().find(|t| t.name == "JLCPCB 2-layer").unwrap();
        let mut rules = coppercraft_model::rules::RuleSet::starter().rules;
        super::merge(&mut rules, super::parse_rules(t).1);
        let sliver = rules.iter().find(|r| r.kind() == coppercraft_model::rules::RuleKind::MinimumSolderMaskSliver).unwrap();
        assert_eq!(sliver.length("MINSOLDERMASKWIDTH").map(|l| l.0), Some(mm(0.1)));
        let part = coppercraft_parts::builtin().into_iter().find(|p| p.id == "USB-C-RECEPTACLE-16P").unwrap();
        let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(30.0)), pt(0, mm(30.0))];
        let comp = Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "J1".into(), placement: BoardPlacement { at: pt(mm(15.0), mm(15.0)), rotation: 0.0, mirror: false }, footprint: part.footprint, params: vec![], unique_id: String::new(), locked: false };
        let b = Board { outline: (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect(), components: vec![comp.into()], rules, ..Default::default() };
        let slivers: Vec<_> = coppercraft_drc::check_rules(&b, &b.rules).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MaskSliver).map(|v| v.message).collect();
        assert!(slivers.is_empty(), "{slivers:#?}");
    }

    #[test]
    fn rules_template_sets_rules_and_design_check_reports_against_them() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "b"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        let err = s.run("project.add_template", json!({"kind": "rules", "name": "oshpark"})).unwrap_err().to_string();
        assert!(err.contains("\"JLCPCB 2-layer\""), "{err}");
        assert!(s.run("project.add_template", json!({"kind": "outjob", "name": "jlcpcb"})).unwrap_err().to_string().contains("save the project first"));
        let r = s.run("project.add_template", json!({"kind": "rules", "name": "jlcpcb"})).unwrap();
        assert_eq!(r["name"], "JLCPCB 2-layer");
        assert_eq!(r["silk_min_text_height"], "1mm");
        let rules = s.run("rules.list", json!({"board": 0})).unwrap().to_string();
        assert!(rules.contains("MinimumAnnularRing_Vias"), "{rules}");
        // The via ring rule outranks the pad ring rule.
        let b = &s.project.boards[0];
        let p = |n: &str| b.rules.iter().find(|r| r.name() == n).unwrap().priority();
        assert!(p("MinimumAnnularRing_Vias") < p("MinimumAnnularRing"));
        let r = s.run("design.check", json!({"board": 0})).unwrap();
        assert!(r["fab"].as_str().unwrap().starts_with("meets the JLCPCB 2-layer rules (https://jlcpcb.com/"), "{r:#}");
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "tiny", "height": "0.6mm"})).unwrap();
        let r = s.run("design.check", json!({"board": 0})).unwrap();
        assert!(r["fab"].as_str().unwrap().starts_with("does not meet the JLCPCB 2-layer rules: 1"), "{r:#}");
    }

    #[test]
    fn outjob_template_is_copied_into_the_project_folder() {
        let dir = std::env::temp_dir().join(format!("coppercraft-template-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "b"})).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let r = s.run("project.add_template", json!({"kind": "outjob", "name": "PCBWay"})).unwrap();
        assert_eq!(r["job"], "PCBWay.ccoutjob");
        assert_eq!(std::fs::read_to_string(dir.join("PCBWay.ccoutjob")).unwrap(), TEMPLATES[1].text);
        // Again is fine; an edited copy is not overwritten.
        s.run("project.add_template", json!({"kind": "outjob", "name": "pcbway"})).unwrap();
        std::fs::write(dir.join("PCBWay.ccoutjob"), "{}").unwrap();
        assert!(s.run("project.add_template", json!({"kind": "outjob", "name": "pcbway"})).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
