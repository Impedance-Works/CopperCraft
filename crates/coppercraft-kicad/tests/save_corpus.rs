//! Edits saved back into the KiCad project they were made from.

mod common;
#[path = "common/plot.rs"]
mod plot;
#[path = "common/raster.rs"]
mod raster;

use common::*;
use coppercraft_kicad::project::{Fingerprints, import_project};
use coppercraft_kicad::save::{Saved, Unwritten, save_into};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Item, Kind, NetClass, PadShape, RegionKind, Rule, RuleKind, StackKind};
use coppercraft_model::Project;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A copy of the project of `board` in a folder of its own, brought up to KiCad 10 by KiCad.
fn copy_of(cli: &Path, board: &Path) -> PathBuf {
    let dir = temp_dir("save");
    for f in std::fs::read_dir(board.parent().unwrap()).unwrap().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if [".kicad_pcb", ".kicad_sch", ".kicad_pro", ".kicad_dru"].iter().any(|x| name.ends_with(x)) {
            // Written anew, as a file of the corpus may be read-only.
            std::fs::write(dir.join(&name), std::fs::read(f.path()).unwrap()).unwrap();
        }
    }
    for f in std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()) {
        let (kind, newest) = match f.extension().and_then(|x| x.to_str()) {
            Some("kicad_pcb") => ("pcb", 20_260_206),
            Some("kicad_sch") => ("sch", 20_260_306),
            _ => continue,
        };
        if Doc::parse(std::fs::read_to_string(&f).unwrap()).unwrap().root().value("version").unwrap().parse::<i64>().unwrap() < newest {
            let o = run(cli, &[kind, "upgrade", f.to_str().unwrap()]);
            assert!(o.status.success(), "{}", out_text(&o));
        }
    }
    dir.join(board.file_name().unwrap())
}

fn shift(k: &mut Kind, d: Point) {
    match k {
        Kind::Track { a, b, .. } | Kind::Fill { a, b, .. } => { *a = *a + d; *b = *b + d }
        Kind::Arc { arc, .. } => arc.centre = arc.centre + d,
        Kind::Via(v) => v.at = v.at + d,
        Kind::Pad(p) => p.at = p.at + d,
        Kind::Region { polygon, .. } => polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = *p + d),
        Kind::Text(t) => t.at = t.at + d,
        Kind::Pour(p) => {
            p.outline.iter_mut().for_each(|p| *p = *p + d);
            p.fill.iter_mut().for_each(|f| f.outline.iter_mut().chain(f.holes.iter_mut().flatten()).for_each(|p| *p = *p + d));
        }
        Kind::Dimension(x) => x.shift(d),
    }
}

fn each(b: &mut Board, f: &mut dyn FnMut(&mut Item)) {
    b.items.iter_mut().for_each(|i| f(i));
}

fn inside(b: &mut Board, f: &mut dyn FnMut(&mut Item)) {
    b.components.iter_mut().flat_map(|c| c.footprint.items.iter_mut()).for_each(f);
}

type Change = fn(&mut Project);

const CHANGES: [(&str, Change); 28] = [
    ("nothing", |_| {}),
    ("parts moved", |p| p.boards[0].components.iter_mut().for_each(|c| c.placement.at = c.placement.at + pt(1_234_567, -770_000))),
    ("parts turned", |p| p.boards[0].components.iter_mut().for_each(|c| c.placement.rotation = (c.placement.rotation + 30.0) % 360.0)),
    ("parts to the other side", |p| p.boards[0].components.iter_mut().for_each(|c| c.placement.mirror = !c.placement.mirror)),
    ("objects moved", |p| each(&mut p.boards[0], &mut |i| shift(&mut i.kind, pt(1_234_567, -770_000)))),
    ("part objects moved", |p| inside(&mut p.boards[0], &mut |i| shift(&mut i.kind, pt(100_000, 50_000)))),
    ("widths", |p| {
        let f = &mut |i: &mut Item| if let Kind::Track { width, .. } | Kind::Arc { width, .. } = &mut i.kind { *width += 10_000 };
        each(&mut p.boards[0], f);
        inside(&mut p.boards[0], f);
    }),
    ("one end", |p| each(&mut p.boards[0], &mut |i| if let Kind::Track { b, .. } = &mut i.kind { *b = *b + pt(200_000, 100_000) })),
    ("vias", |p| each(&mut p.boards[0], &mut |i| if let Kind::Via(v) = &mut i.kind { v.diameter += 100_000; v.hole += 50_000; v.mask.open.top = !v.mask.open.top })),
    ("texts", |p| {
        let f = &mut |i: &mut Item| if let Kind::Text(t) = &mut i.kind { if !t.text.starts_with('.') { t.text += "x" }; t.height += 200_000; t.angle = (t.angle + 90.0) % 360.0 };
        each(&mut p.boards[0], f);
        inside(&mut p.boards[0], f);
    }),
    ("every other object deleted", |p| { let mut n = 0; p.boards[0].items.retain(|_| { n += 1; n % 2 == 0 }) }),
    ("every other part deleted", |p| { let mut n = 0; p.boards[0].components.retain(|_| { n += 1; n % 2 == 0 }) }),
    ("every other part object deleted", |p| p.boards[0].components.iter_mut().for_each(|c| { let mut n = 0; c.footprint.items.retain(|_| { n += 1; n % 2 == 0 }) })),
    ("nets", |p| {
        let n = p.boards[0].nets.len() as u32;
        let next = |i: &mut Option<coppercraft_model::pcb::NetId>| if let Some(i) = i { i.0 = (i.0 + 1) % n };
        each(&mut p.boards[0], &mut |i| { next(&mut i.net); if let Kind::Pour(p) = &mut i.kind { next(&mut p.net) } });
        inside(&mut p.boards[0], &mut |i| { next(&mut i.net); if let Kind::Pad(p) = &mut i.kind { next(&mut p.net) } });
    }),
    ("pours", |p| each(&mut p.boards[0], &mut |i| if let Kind::Pour(p) = &mut i.kind { p.settings.clearance = p.settings.clearance.map(|c| c + 10_000); p.settings.min_width = p.settings.min_width.map(|c| c + 10_000); p.order = 1000 - p.order })),
    ("pad sizes", |p| inside(&mut p.boards[0], &mut |i| if let Kind::Pad(p) = &mut i.kind { p.size.x += 100_000; p.size.y += 50_000 })),
    ("pads", |p| inside(&mut p.boards[0], &mut |i| if let Kind::Pad(p) = &mut i.kind { p.name += "a"; p.shape = PadShape::Rect; p.angle = (p.angle + 90.0) % 360.0 })),
    ("part fields", |p| p.boards[0].components.iter_mut().for_each(|c| {
        c.designator += "9";
        c.locked = !c.locked;
        c.params.iter_mut().filter(|p| p.name == "Value").for_each(|p| p.value += "v");
        c.params.push(coppercraft_model::Param { name: "New one".into(), value: "a \"b\"".into() });
    })),
    ("objects copied", |p| {
        let mut new = p.boards[0].items.clone();
        new.iter_mut().for_each(|i| { i.id = p.new_id(); i.origin = None; shift(&mut i.kind, pt(1_000_000, 0)) });
        p.boards[0].items.extend(new);
    }),
    ("parts copied", |p| {
        let mut new = p.boards[0].components.clone();
        for c in &mut new {
            c.id = p.new_id();
            c.origin = None;
            c.designator += "X";
            c.placement.at.x += 50_000_000;
            c.footprint.items.iter_mut().for_each(|i| { i.id = p.new_id(); i.origin = None });
        }
        p.boards[0].components.extend(new);
    }),
    ("the outline moved", |p| {
        let d = pt(500_000, 250_000);
        let Board { outline, cutouts, .. } = &mut *p.boards[0];
        for e in outline.iter_mut().chain(cutouts.iter_mut().flatten()) {
            match e {
                coppercraft_model::pcb::Edge::Line { a, b } => { *a = *a + d; *b = *b + d }
                coppercraft_model::pcb::Edge::Arc { arc } => arc.centre = arc.centre + d,
            }
        }
    }),
    ("values of the settings' rules", |p| p.boards[0].rules.iter_mut().for_each(|r| {
        let key = match r.kind() {
            RuleKind::MinimumAnnularRing => "MINIMUMRING",
            RuleKind::HoleToHoleClearance | RuleKind::BoardOutlineClearance => "GAP",
            _ => return,
        };
        if matches!(r.name(), "MinimumAnnularRing" | "HoleToHoleClearance" | "BoardOutlineClearance") {
            r.set(key, "0.1234mm");
        }
    })),
    ("a new rule", |p| {
        let b = &mut *p.boards[0];
        b.rules.iter_mut().for_each(|r| { let n = r.priority(); r.set_priority(n + 1) });
        let mut new = Rule::new(RuleKind::Clearance, "a rule of ours", 1);
        new.set_scope1("IsVia");
        new.set_scope2("All");
        new.set_gap("0.1234mm");
        b.rules.insert(0, new);
    }),
    ("every other rule deleted", |p| { let mut n = 0; p.boards[0].rules.retain(|_| { n += 1; n % 2 == 0 }) }),
    ("a new net class", |p| {
        let nets = p.boards[0].nets.iter().map(|n| n.name.clone()).filter(|n| !n.is_empty()).step_by(3).collect();
        p.boards[0].classes.push(NetClass { name: "a class of ours".into(), nets });
    }),
    ("every net class deleted", |p| {
        p.boards[0].classes.clear();
        p.boards[0].rules.retain(|r| !format!("{} {}", r.scope1(), r.scope2()).contains("InNetClass"));
    }),
    ("the layer stack", |p| for l in p.boards[0].stack.layers.iter_mut().filter(|l| l.kind == StackKind::Dielectric) {
        l.thickness += 12_300;
        l.material = "FR408".into();
        l.dielectric_constant = Some(3.7);
    }),
    ("the first of each kind deleted", |p| {
        let mut seen = std::collections::HashSet::new();
        p.boards[0].items.retain(|i| !seen.insert(std::mem::discriminant(&i.kind)));
    }),
];

/// The edits after which KiCad's Gerbers of the saved file are compared with ours of the design.
const PLOTTED: [&str; 8] = ["nothing", "parts moved", "parts to the other side", "objects moved", "texts", "every other object deleted", "pad sizes", "objects copied"];

/// The edits that are written in full on every board.
const WRITTEN: [&str; 13] = ["nothing", "parts moved", "widths", "vias", "one end", "the outline moved", "part fields", "every other part deleted", "pours", "values of the settings' rules", "a new rule", "a new net class", "the layer stack"];

fn save(p: &Project, from: &Path, read: &Fingerprints) -> Result<(Saved, PathBuf), String> {
    let dir = temp_dir("saved");
    save_into(p, from, read, &dir).map(|s| (s, dir))
}

/// What came of the edits of a board.
#[derive(Default)]
struct Tally {
    saves: usize,
    refused: usize,
    unwritten: usize,
    plotted: usize,
    /// Layers that KiCad plots from the saved file as we do not plot them from the design.
    unlike: usize,
    /// Profiles that are unlike on a board with a text on Edge.Cuts.
    known: usize,
    /// Edits that are to be written in full and were not.
    broken: Vec<String>,
    log: String,
    /// What was not written, by its known cause: how many.
    causes: BTreeMap<&'static str, usize>,
    /// What was not written and has no known cause.
    unexpected: Vec<String>,
}

/// What was not written, by kind: how many, and one of them.
fn kinds(s: &Saved) -> BTreeMap<String, (usize, String)> {
    let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for u in &s.unwritten {
        const THINGS: [&str; 14] = ["track", "arc", "via", "pad", "fill", "region", "text", "polygon", "polygons", "dimension", "board", "unions", "keepouts", "unused"];
        let (inside, thing) = u.object.rsplit_once(": ").map_or((false, &*u.object), |o| (true, o.1));
        let first = thing.split(' ').next().unwrap_or("");
        let kind = if THINGS.contains(&first) { format!("{first}{}", if inside { " in a part" } else { "" }) } else { "part".into() };
        let e = kinds.entry(format!("{kind}: {}", u.what)).or_default();
        *e = (e.0 + 1, u.object.clone());
    }
    kinds
}

/// Why something may be left unwritten: the edits, the things and what is said of them (`another ..`
/// by its words), when it is that, and the cause.
type Cause = (&'static [&'static str], &'static [&'static str], &'static [&'static str], When, &'static str);

#[derive(Clone, Copy, PartialEq)]
enum When {
    Always,
    /// The file uses an id for more than one object.
    IdTwice,
    /// A part has an opening in the board.
    Opening,
}

const PADS: [&str; 2] = ["pad", "pad in a part"];
const REGIONS: [&str; 2] = ["region", "region in a part"];
const STILL: &str = "was taken out here and is still in the KiCad file";
const MISSING: &str = "is not in the KiCad file";
const CLASSES: &str = "it was not changed here and is another one in the KiCad file: check it there";
const CAUSES: [Cause; 16] = [
    (&["pad sizes"], &PADS, &["size", "expansion", "angle"], When::Always, "a pad with a shape of its own in KiCad keeps its size"),
    (&["pads"], &PADS, &["angle", "shape"], When::Always, "a pad with a shape of its own in KiCad keeps it and its angle"),
    (&["pad sizes", "pads"], &REGIONS, &["shape"], When::Always, "KiCad works out the openings of a pad from the pad"),
    (&["every other part object deleted"], &["pad", "pad in a part", "region", "region in a part"], &[STILL], When::Always, "a part of a pad is not taken out by itself"),
    (&["pads", "every other part object deleted"], &["board"], &[CLASSES], When::Always, "a pad class does not go along with another name of the pad"),
    (&["parts copied"], &["region in a part"], &["no net"], When::Always, "copper drawn in a part has no net in KiCad"),
    (&["parts copied"], &["part"], &["type"], When::Always, "the copy of a net tie is a plain part"),
    (&["every other part deleted", "part fields"], &["part"], &["kind", "not fitted"], When::Always, "only the footprint said it, and it is gone or renamed"),
    (&["every other object deleted", "one end", "the first of each kind deleted"], &["unions"], &["which objects are in a union is not the same in KiCad's groups"], When::Always, "a zone drawn anew leaves its group"),
    (&["parts to the other side"], &["text in a part"], &["place"], When::Always, "KiCad turns a text of several lines as one"),
    (&["parts copied"], &["board"], &["the outline or a cutout is another one in the KiCad file"], When::Opening, "an opening of a part"),
    (&["parts copied", "parts turned", "parts to the other side", "part objects moved"], &["region in a part"], &[MISSING, STILL], When::Opening, "an opening of a part"),
    (&["objects moved"], &["region"], &["shape"], When::IdTwice, "an id is used twice in the file"),
    (&["every other object deleted", "the first of each kind deleted"], &["region", "keepouts"], &[STILL, "what a keepout keeps out is not the same in the KiCad file"], When::IdTwice, "an id is used twice in the file"),
    (&["part objects moved"], &["pad in a part", "region in a part"], &["place", "shape"], When::IdTwice, "an id is used twice in the file"),
    (&["pads"], &["pad in a part"], &["angle", "name", "shape"], When::IdTwice, "an id is used twice in the file"),
];

/// The known cause of what is said in `kind` after `edit`.
fn cause(edit: &str, kind: &str, now: &[When]) -> Option<&'static str> {
    let (thing, what) = kind.split_once(": ")?;
    let words: Vec<&str> = match what.strip_prefix("the KiCad file has another ") {
        Some(w) => w.split(", ").collect(),
        None if what.contains("KiCad gives copper that is drawn in a part no net") => vec!["no net"],
        None if what.starts_with("it is not fitted here") => vec!["not fitted"],
        None => vec![what],
    };
    CAUSES.iter().find(|c| c.0.contains(&edit) && c.1.contains(&thing) && words.iter().all(|w| c.2.contains(w)) && now.contains(&c.3)).map(|c| c.4)
}

/// What the board has that keeps edits out of the file.
fn when(board: &Path, p: &Project) -> Vec<When> {
    let text = std::fs::read_to_string(board).unwrap();
    let mut ids = std::collections::HashSet::new();
    let twice = text.split("(uuid \"").skip(1).filter_map(|t| t.split('"').next()).any(|u| !ids.insert(u));
    let opening = p.boards[0].components.iter().flat_map(|c| &c.footprint.items).any(|i| matches!(i.kind, Kind::Region { kind: RegionKind::BoardCutout, .. }));
    [(When::Always, true), (When::IdTwice, twice), (When::Opening, opening)].into_iter().filter(|w| w.1).map(|w| w.0).collect()
}

/// Make each edit on the board `b`, save it, and look at what the file has then.
fn edits(cli: &Path, b: &Path, only: &str) -> Option<Tally> {
    let from = copy_of(cli, b);
    let mut t = Tally::default();
    let name = b.file_stem().unwrap().to_string_lossy().into_owned();
    let mut was = match import_project(&from) {
        Err(e) if e.contains("has no copper layers") => return None,
        r => r.unwrap(),
    };
    // KiCad draws letters again with the fonts of this computer, and we take the shapes in the file:
    // saved by KiCad here, the file has the same ones.
    if was.warnings.iter().any(|w| w.contains("shapes KiCad stored")) {
        let o = run(cli, &["pcb", "upgrade", "--force", from.with_extension("kicad_pcb").to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
        was = import_project(&from).unwrap();
    }
    let now = when(&from.with_extension("kicad_pcb"), &was.project);
    let cut_text = was.warnings.iter().any(|w| w.contains("text on Edge.Cuts is left out"));
    for (what, change) in CHANGES.iter().filter(|c| c.0.contains(only)) {
        let mut p = was.project.clone();
        change(&mut p);
        // As the program does after an edit.
        p.boards[0].follow_components(&was.project.boards[0]);
        t.saves += 1;
        let (s, dir) = match save(&p, &from, &was.read) {
            Ok(r) => r,
            Err(e) => {
                t.refused += 1;
                writeln!(t.log, "{name}: {what}: REFUSED {}", e.chars().take(600).collect::<String>()).unwrap();
                continue;
            }
        };
        if *what == "nothing" {
            assert!(s.changed.is_empty() && s.unwritten.is_empty(), "{name}: {:?} {:?}", s.changed, s.unwritten);
        }
        // A zone we read as lines is drawn anew when they change, and then leaves its KiCad group.
        // A net tie, and a part that only the board says not to fit, are known by the footprint: the
        // sheets do not say it when that is gone or has another name.
        let unsaid = |u: &Unwritten| matches!(*what, "every other part deleted" | "part fields") && u.file.ends_with(".kicad_sch") && (u.what == "the KiCad file has another kind" || u.what.starts_with("it is not fitted here"));
        if WRITTEN.contains(what) && s.unwritten.iter().any(|u| u.object != "unions" && !unsaid(u)) {
            t.broken.push(format!("{name}: {what}"));
        }
        t.unwritten += s.unwritten.len();
        writeln!(t.log, "{name}: {what}: {} not written of {}, {} warnings", s.unwritten.len(), p.boards[0].items.len() + p.boards[0].components.len(), s.warnings.len()).unwrap();
        for (k, (n, one)) in kinds(&s) {
            match cause(what, &k, &now) {
                Some(c) => *t.causes.entry(c).or_default() += n,
                None => t.unexpected.push(format!("{name}: {what}: {n} {k} ({one})")),
            }
        }
        kinds(&s).iter().take(12).for_each(|(k, (n, e))| writeln!(t.log, "    {n} {k} ({e})").unwrap());
        if PLOTTED.contains(what) {
            let plots = temp_dir("plots");
            t.plotted += 1;
            for a in plot::plotted_apart(cli, &dir.join(b.file_name().unwrap()), Some(&p.boards[0]), &plots).iter().filter(|a| a.n > 0) {
                // KiCad plots a text on Edge.Cuts, which the import leaves out and says so.
                let known = cut_text && a.what == "Profile Both";
                *(if known { &mut t.known } else { &mut t.unlike }) += 1;
                writeln!(t.log, "    PLOT{} {}: {} {}", if known { " (text on Edge.Cuts)" } else { "" }, a.what, a.n, a.some).unwrap();
            }
            std::fs::remove_dir_all(plots).unwrap();
        }
        if std::env::var_os("COPPERCRAFT_KEEP").is_none() { std::fs::remove_dir_all(dir).unwrap() } else { writeln!(t.log, "    {}", dir.display()).unwrap() }
    }
    std::fs::remove_dir_all(from.parent().unwrap()).unwrap();
    Some(t)
}

/// Every edit on every board of the corpus is in the file KiCad reads afterwards, or is told of.
#[test]
fn edits_of_the_corpus_are_written() {
    let (Some(cli), boards) = (kicad_cli(), corpus()) else { return eprintln!("skipped: kicad-cli is not here") };
    if boards.is_empty() {
        return eprintln!("skipped: COPPERCRAFT_KICAD_CORPUS is not set");
    }
    let only = std::env::var("COPPERCRAFT_KICAD_EDIT").unwrap_or_default();
    let (next, all) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| while let Some(b) = boards.get(next.fetch_add(1, Ordering::Relaxed)) {
                let t = edits(&cli, b, &only);
                eprint!("{}", t.as_ref().map_or("", |t| &t.log));
                all.lock().unwrap().push(t);
            });
        }
    });
    let all = all.into_inner().unwrap();
    let sum = |f: fn(&Tally) -> usize| all.iter().flatten().map(f).sum::<usize>();
    eprintln!("{} boards, {} skipped as undrawn; {} saves, {} refused, {} things not written; {} saves plotted, {} layers unlike, and {} profiles with a text on Edge.Cuts", all.len(), all.iter().filter(|t| t.is_none()).count(), sum(|t| t.saves), sum(|t| t.refused), sum(|t| t.unwritten), sum(|t| t.plotted), sum(|t| t.unlike), sum(|t| t.known));
    let mut told: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (c, n) in all.iter().flatten().flat_map(|t| &t.causes) {
        let e = told.entry(c).or_default();
        *e = (e.0 + n, e.1 + 1);
    }
    told.iter().for_each(|(c, (n, boards))| eprintln!("EXPECTED {n} on {boards} boards: {c}"));
    let unexpected: Vec<&String> = all.iter().flatten().flat_map(|t| &t.unexpected).collect();
    unexpected.iter().for_each(|u| eprintln!("UNEXPECTED {u}"));
    let broken: Vec<&String> = all.iter().flatten().flat_map(|t| &t.broken).collect();
    assert!(broken.is_empty(), "not written in full: {broken:?}");
    assert!(unexpected.is_empty(), "{} kinds of things not written have no known cause", unexpected.len());
}
