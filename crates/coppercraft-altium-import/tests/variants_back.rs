//! Variants made or changed here reach the .PrjPcb (#621), and the lines of parts that did not
//! change stay as they were. Hand-made projects, and public ones when `COPPERCRAFT_CORPUS` names
//! their folder.

use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{render, render_new, render_new_with, render_new_with_files, render_with};
use coppercraft_connect::variants::view;
use coppercraft_model::geom::{NM_PER_MIL, Placement, Point};
use coppercraft_model::sch::{Component, Item, Kind, Label, Pin, Sheet, Symbol};
use coppercraft_model::{Id, Param, PartRef, Project, StoredVariant, Variant};
use std::path::{Path, PathBuf};

fn mil(x: i64, y: i64) -> Point {
    Point { x: x * NM_PER_MIL, y: y * NM_PER_MIL }
}

fn part(id: u64, designator: &str) -> Item {
    let placement = Placement { at: mil(1000 * id as i64, 1000), ..Default::default() };
    // The pins of the library's part, drawn 200 mil to the right of where the library has them.
    let mut symbol = Symbol { pins: part_of_the_library(if id == 14 { "CAP-0603" } else { "RES-0603" }).symbol.pins, ..Default::default() };
    symbol.pins.iter_mut().for_each(|p| p.at = p.at + mil(200, 0));
    let c = Component { designator: designator.into(), part: 1, part_count: 1, placement, symbol, lib_ref: "Res".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    Item { id: Id(id), origin: None, style: Default::default(), kind: Kind::Component(c) }
}

fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

#[allow(dead_code)]
struct Saved {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl std::ops::Deref for Saved {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Saved {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// Write `files` into a new folder and give the project file with its folder.
fn save(files: Vec<(String, Vec<u8>)>, name: &str) -> Saved {
    let dir = folder(name);
    let path = save_in(files, dir.path());
    Saved { _dir: dir, path }
}

/// Write `files` to `dir` and give the project file.
fn save_in(files: Vec<(String, Vec<u8>)>, dir: &Path) -> PathBuf {
    let prj = dir.join(&files[0].0);
    for (f, bytes) in files {
        let to = dir.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }
    prj
}

fn of(name: &str) -> PartRef {
    PartRef::Legacy(name.into())
}

fn set(d: &str, name: &str, value: &str) -> (PartRef, Param) {
    (of(d), Param { name: name.into(), value: value.into() })
}

/// A sheet with R1 to R4 and variants `Lite` and `Full`.
fn design() -> Project {
    let mut p = Project::new("P");
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), items: (1..5).map(|k| part(10 + k, &format!("R{k}")).into()).collect(), ..Default::default() }.into());
    p.variants.push(StoredVariant { name: "Lite".into(), not_fitted: vec![of("R1"), of("R2")], overrides: vec![set("R3", "LibReference", "ResBig"), set("R3", "Value", "22k"), set("R4", "Value", "1k")], ..Default::default() });
    p.variants.push(StoredVariant { name: "Full".into(), ..Default::default() });
    coppercraft_connect::variants::load(&mut p);
    p
}

fn seen(p: &Project) -> Vec<Variant> {
    p.variants.iter().map(|v| Variant { active: false, ..view(p, Some(&v.name), None).unwrap() }).collect()
}

/// The lines of a project file by variant section.
fn lines(prj: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(prj).unwrap();
    let mut inside = false;
    text.lines().filter(|l| {
        if l.starts_with('[') {
            inside = l.starts_with("[ProjectVariant");
        }
        inside
    }).map(str::to_string).collect()
}

#[test]
fn variants_are_in_a_new_project() {
    let p = design();
    let (files, report) = render_new(&p).unwrap();
    assert!(report.warnings.len() == 1 && report.warnings[0].contains("R3 in Lite (ResBig)"), "{:?}", report.warnings);
    let prj = save(files, "new");
    assert_eq!(seen(&import(&prj).unwrap().project), seen(&p));
    let l = lines(&prj);
    assert!(l[1].starts_with("UniqueID=") && l[1].len() == 45, "{}", l[1]);
    assert!(l.contains(&"VariationCount=4".to_string()) && l.contains(&"ParamVariationCount=2".to_string()), "{l:#?}");
    let r1 = l.iter().find(|l| l.contains("Designator=R1|")).unwrap();
    assert!(r1.starts_with("Variation1=Designator=R1|UniqueId=\\") && r1.ends_with("|Kind=1|AlternatePart= "), "{r1}");
}

#[test]
fn only_the_lines_of_changed_parts_change() {
    let src = save(render_new(&design()).unwrap().0, "in");
    // Altium keeps more in a line than we read, and lines of parts that are fitted.
    let text = std::fs::read_to_string(&src).unwrap().replace("Kind=1|", "Kind=1|Extra=7|").replace("ParameterCount=0", "ParameterCount=0\r\nMore=1") + "\r\n[OutputGroup1]\r\nOutputVariantName1=Lite\r\n";
    std::fs::write(&src, &text).unwrap();
    let mut p = import(&src).unwrap().project;
    let (same, report) = render(&p, &src).unwrap();
    assert!(report.warnings.is_empty() && same[0].1 == text.as_bytes(), "{:?}", report.warnings);

    // R2 is fitted now, R4 has another value, R1 stays, and a variant is renamed.
    let was = lines(&src);
    let v = &mut p.variants[0];
    v.not_fitted.remove(1);
    v.overrides.iter_mut().find(|(r, _)| r.was() == "R4").unwrap().1.value = "2k".into();
    let to = save(render(&p, &src).unwrap().0, "edit");
    let (now, back) = (lines(&to), import(&to).unwrap().project);
    assert_eq!(seen(&back), seen(&p));
    let lost: Vec<&String> = was.iter().filter(|l| !now.contains(l)).collect();
    assert!(lost.iter().all(|l| ["VariationCount=4", "R2", "R3|", "R4|", "VariantValue=1k"].iter().any(|k| l.contains(k))), "{lost:#?}\n{now:#?}");
    assert!(now.iter().any(|l| l.contains("Designator=R1|") && l.contains("Extra=7")));

    // Renamed: the outputs made of it follow, and nothing else changes.
    let mut p = import(&src).unwrap().project;
    p.variants[0].name = "Light".into();
    let out = render(&p, &src).unwrap().0;
    assert_eq!(String::from_utf8(out[0].1.clone()).unwrap(), text.replace("Description=Lite", "Description=Light").replace("Name1=Lite", "Name1=Light"));
    // Deleted and added.
    p.variants.remove(0);
    p.variants.push(StoredVariant { name: "Größe".into(), not_fitted: vec![of("R4")], ..Default::default() });
    coppercraft_connect::variants::load(&mut p);
    let to = save(render(&p, &src).unwrap().0, "other");
    let back = import(&to).unwrap().project;
    assert_eq!(seen(&back), seen(&p));
    assert_eq!(back.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Full", "Größe"]);
}

/// The `Variation` lines of each variant, without their numbers and ids.
fn part_lines(prj: &Path) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![];
    for l in lines(prj) {
        if l.starts_with('[') {
            out.push(vec![]);
        } else if let Some((k, v)) = l.split_once('=') && k.strip_prefix("Variation").is_some_and(|n| n.parse::<u32>().is_ok()) {
            out.last_mut().unwrap().push(v.split('|').filter(|f| !f.starts_with("UniqueId=")).collect::<Vec<_>>().join("|"));
        }
    }
    out
}

/// Each parameter as its part and name, checked to be right after that part's line, with the count
/// after all of them.
fn params_after_their_parts(prj: &Path) -> Vec<String> {
    let (mut out, mut part, mut n) = (vec![], String::new(), 0);
    let all = lines(prj);
    for (k, l) in all.iter().enumerate() {
        let (key, value) = l.split_once('=').unwrap_or((l, ""));
        if l.starts_with('[') {
            (part, n) = (String::new(), 0);
        } else if key == "ParamVariationCount" {
            assert_eq!(value, n.to_string(), "{all:#?}");
            assert!(!all.get(k + 1).is_some_and(|l| l.contains("Variation")), "{all:#?}");
        } else if key.starts_with("ParamVariation") {
            n += 1;
            assert!(key == format!("ParamVariation{n}") && all[k + 1] == format!("ParamDesignator{n}={part}"), "{l} is not after {part}: {all:#?}");
            out.push(format!("{part} {}", value.split('|').next().unwrap().replace("ParameterName=", "")));
        } else if key.starts_with("Variation") && key != "VariationCount" {
            part = value.split('|').next().unwrap().replace("Designator=", "");
        }
    }
    out
}

/// The values of each variant as Altium reads them: a value is of the part whose line is the last
/// above it, whatever part is named beside it, and those after their count are not read.
fn by_position(prj: &Path) -> Vec<Vec<(String, String, String)>> {
    let mut out: Vec<Vec<_>> = vec![];
    let (mut part, mut open) = (String::new(), true);
    let field = |v: &str, name: &str| v.split('|').filter_map(|f| f.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string()).unwrap();
    for l in lines(prj) {
        let (key, value) = l.split_once('=').unwrap_or((&l, ""));
        let numbered = |prefix: &str| key.strip_prefix(prefix).is_some_and(|n| n.parse::<u32>().is_ok());
        if l.starts_with('[') {
            out.push(vec![]);
            (part, open) = (String::new(), true);
        } else if key == "ParamVariationCount" {
            open = false;
        } else if numbered("Variation") {
            part = field(value, "Designator");
        } else if numbered("ParamVariation") && open {
            out.last_mut().unwrap().push((part.clone(), field(value, "ParameterName"), field(value, "VariantValue")));
        }
    }
    out.iter_mut().for_each(|v| v.sort());
    out
}

/// The values that the variants of `p` give, to compare with those.
fn given(p: &Project) -> Vec<Vec<(String, String, String)>> {
    let of = |v: Variant| {
        let mut all: Vec<_> = v.overrides.into_iter().filter(|(_, q)| q.name != "LibReference").map(|(d, q)| (d, q.name, q.value)).collect();
        all.sort();
        all
    };
    seen(p).into_iter().map(of).collect()
}

/// Every value that is written has the line of its own part above it, read as Altium reads it: of
/// a part without a line before, one that stays fitted, one that is not fitted and an alternate,
/// several on one part, and in two variants. Over the originals only the changed part's lines differ.
#[test]
fn each_value_is_read_back_by_its_place() {
    let parts = [part_of_the_library("RES-0603")];
    let mut plain = wired(0.0, false);
    let alternate = plain.variants[0].overrides.iter().find(|(_, q)| q.name == "LibReference").unwrap().clone();
    plain.variants.iter_mut().for_each(|v| v.overrides.clear());
    let r3 = [alternate, set("R3", "Description", "Resistor, 0603"), set("R3", "Value", "10k"), set("R3", "Verified", "no")];
    let lite: Vec<_> = r3.into_iter().chain([set("R1", "MPN", "X-1"), set("R4", "Comment", "4k7"), set("R4", "Description", "Other"), set("R4", "Value", "4k7")]).collect();
    let full = vec![set("R4", "Value", "9k"), set("R2", "Value", "8k"), set("R2", "MPN", "X-2")];
    let edited = |mut p: Project| {
        (p.variants[0].overrides, p.variants[1].overrides) = (lite.clone(), full.clone());
        coppercraft_connect::variants::load(&mut p);
        p
    };
    let p = edited(plain.clone());
    let want = given(&p);
    assert_eq!(want.iter().map(Vec::len).collect::<Vec<_>>(), [7, 3]);
    let check = |files, name: &str, want: &[Vec<(String, String, String)>]| {
        let to = save(files, name);
        assert_eq!(by_position(&to), want, "{name}");
        params_after_their_parts(&to);
        assert_eq!(given(&import(&to).unwrap().project), want, "{name}: our own import");
        to
    };
    let new = check(render_new_with(&p, &parts).unwrap().0, "place-new", &want);
    let from = save(render_new(&plain).unwrap().0, "place-from");
    let over = edited(import(&from).unwrap().project);
    check(render_with(&over, &parts, &from).unwrap().0, "place-over", &want);

    // One more value, on a part without a line in `Full`: its two lines are new, the count is one
    // more, and all else is as it was, apart from the numbers.
    let mut p = import(&new).unwrap().project;
    p.variants[1].overrides.push(set("R1", "Value", "7k"));
    coppercraft_connect::variants::load(&mut p);
    let to = check(render_with(&p, &parts, &new).unwrap().0, "place-one", &given(&p));
    let bare = |prj: &Path| lines(prj).into_iter().map(|l| match l.split_once('=') {
        Some((k, v)) if !k.ends_with("Count") => format!("{}={v}", k.trim_end_matches(|c: char| c.is_ascii_digit())),
        _ => l,
    }).collect::<Vec<_>>();
    let (a, b) = (bare(&new), bare(&to));
    let less = |a: &[String], b: &[String]| a.iter().filter(|l| !b.contains(l)).cloned().collect::<Vec<_>>();
    assert_eq!(less(&a, &b), ["VariationCount=2", "ParamVariationCount=3"]);
    // The part, its value and the name beside it are new.
    let more = less(&b, &a);
    assert!(b.len() == a.len() + 3 && more.iter().all(|l| l.contains("Designator=R1|") || l.contains("=7k") || l == "ParamVariationCount=4" || l == "VariationCount=3"), "{more:#?}");

    // Another value for a part that has one changes that line only.
    let mut p = import(&new).unwrap().project;
    p.variants[1].overrides.iter_mut().find(|(_, q)| q.value == "9k").unwrap().1.value = "5k".into();
    let to = check(render_with(&p, &parts, &new).unwrap().0, "place-value", &given(&p));
    assert_eq!(std::fs::read_to_string(&to).unwrap(), std::fs::read_to_string(&new).unwrap().replace("=9k", "=5k"));
}

/// A value of a part that is not in the design has no line to go after: it is left out by name when
/// its variant is written, and never lands on another part.
#[test]
fn a_value_without_a_part_is_left_out() {
    let src = save(render_new(&design()).unwrap().0, "orphan");
    let text = std::fs::read_to_string(&src).unwrap().replacen("ParamVariationCount=2", "ParamVariation3=ParameterName=Value|VariantValue=6k\r\nParamDesignator3=R9\r\nParamVariationCount=3", 1);
    std::fs::write(&src, &text).unwrap();
    let mut p = import(&src).unwrap().project;
    assert!(render(&p, &src).unwrap().0[0].1 == text.as_bytes(), "untouched, it stays");
    p.variants[0].overrides.push(set("R1", "Value", "7k"));
    coppercraft_connect::variants::load(&mut p);
    let (files, report) = render(&p, &src).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("Value of R9 in variant Lite (the design has no such part)")), "{:?}", report.warnings);
    let to = save(files, "orphan-over");
    let got = by_position(&to);
    assert!(got[0].len() == 3 && !got[0].iter().any(|q| q.2 == "6k") && !std::fs::read_to_string(&to).unwrap().contains("R9"), "{got:?}");
}

/// Altium writes the parameters of a part after its line. A change to another part leaves them
/// there, and a file with all of them at the end, after their count, gets them put right.
#[test]
fn parameters_stay_after_the_line_of_their_part() {
    let p = design();
    let src = save(render_new(&p).unwrap().0, "order-new");
    assert_eq!(params_after_their_parts(&src), ["R3 Value", "R4 Value"]);
    let more = |src: &Path, name: &str| {
        let mut p = import(src).unwrap().project;
        p.variants[0].overrides.push(set("R1", "MPN", "X-1"));
        coppercraft_connect::variants::load(&mut p);
        let to = save(render(&p, src).unwrap().0, name);
        assert_eq!(seen(&import(&to).unwrap().project), seen(&p));
        to
    };
    let to = more(&src, "order-over");
    assert_eq!(params_after_their_parts(&to), ["R1 MPN", "R3 Value", "R4 Value"]);

    let misplaced = |prj: &Path| import(prj).unwrap().warnings.iter().any(|w| w.contains("changed values of R3 in Lite, R4 in Lite in a place"));
    assert!(!misplaced(&src));

    // As CopperCraft 0.1 wrote it, which Altium reads as no values.
    let text = std::fs::read_to_string(&src).unwrap();
    let (params, rest): (Vec<&str>, Vec<&str>) = text.split_inclusive('\n').partition(|l| l.starts_with("ParamVariation") && !l.starts_with("ParamVariationCount") || l.starts_with("ParamDesignator"));
    let old = rest.concat().replacen("ParamVariationCount=2\r\n", &format!("ParamVariationCount=2\r\n{}", params.concat()), 1);
    assert!(old != text && old.len() == text.len());
    let dir = folder("order-old");
    let file = dir.path().join(src.file_name().unwrap());
    save_in(render_new(&p).unwrap().0, dir.path());
    std::fs::write(&file, &old).unwrap();
    let (files, report) = render(&import(&file).unwrap().project, &file).unwrap();
    assert_eq!(files[0].1, old.as_bytes(), "an unedited file stays as it is");
    assert!(misplaced(&file) && report.warnings.iter().any(|w| w.contains("R3 in Lite, R4 in Lite")), "{:?}", report.warnings);
    // Before the count but after the last part's line, Altium gives them all to that part.
    let last = rest.concat().replacen("ParamVariationCount=2\r\n", &format!("{}ParamVariationCount=2\r\n", params.concat()), 1);
    std::fs::write(&file, &last).unwrap();
    assert!(import(&file).unwrap().warnings.iter().any(|w| w.contains("changed values of R3 in Lite in a place")));
    std::fs::write(&file, &old).unwrap();
    let to = more(&file, "order-old-over");
    assert_eq!(params_after_their_parts(&to), ["R1 MPN", "R3 Value", "R4 Value"]);
    assert!(!misplaced(&to));
}

/// A variant's parameters go after the line of their part, so one that stays fitted has a line too:
/// `Kind=0`.
#[test]
fn a_changed_parameter_of_a_fitted_part_has_its_part_line() {
    let fitted = |d: &str| format!("Designator={d}|Kind=0|AlternatePart= ");
    let give = |p: &mut Project, v: usize, changes: Vec<(PartRef, Param)>| {
        p.variants[v].overrides.extend(changes);
        coppercraft_connect::variants::load(p);
    };
    let changes = |p: &mut Project| {
        give(p, 0, vec![set("R1", "MPN", "X-1"), set("R1", "Value", "22k"), set("R2", "Tolerance", "1%")]);
        give(p, 1, vec![set("R2", "MPN", "X-2")]);
    };
    let want = vec![vec![fitted("R1"), fitted("R2")], vec![fitted("R2")]];
    let mut bare = design();
    bare.variants.iter_mut().for_each(|v| (v.not_fitted, v.overrides) = (vec![], vec![]));

    // In a new project.
    let mut p = bare.clone();
    changes(&mut p);
    let src = save(render_new(&p).unwrap().0, "fitted-new");
    assert_eq!(part_lines(&src), want);
    assert_eq!(seen(&import(&src).unwrap().project), seen(&p));
    // Untouched, every byte stays.
    assert!(render(&import(&src).unwrap().project, &src).unwrap().0[0].1 == std::fs::read(&src).unwrap());

    // Over originals without them, where taking the changes back takes the lines away again.
    let plain = save(render_new(&bare).unwrap().0, "fitted-plain");
    let mut p = import(&plain).unwrap().project;
    changes(&mut p);
    let to = save(render(&p, &plain).unwrap().0, "fitted-over");
    assert_eq!(part_lines(&to), want);
    assert_eq!(seen(&import(&to).unwrap().project), seen(&p));
    let mut p = import(&to).unwrap().project;
    p.variants.iter_mut().for_each(|v| v.overrides.clear());
    let back = render(&p, &to).unwrap().0;
    assert_eq!(String::from_utf8_lossy(&back[0].1), String::from_utf8_lossy(&std::fs::read(&plain).unwrap()));

    // A line that is there stays one, with what Altium keeps in it, for another value and one more.
    let text = std::fs::read_to_string(&to).unwrap().replace("Kind=0|", "Kind=0|Extra=7|");
    std::fs::write(&to, &text).unwrap();
    let mut p = import(&to).unwrap().project;
    p.variants[0].overrides.iter_mut().find(|(_, q)| q.value == "22k").unwrap().1.value = "33k".into();
    give(&mut p, 0, vec![set("R1", "Voltage", "50V")]);
    let out = render(&p, &to).unwrap().0;
    let now = String::from_utf8(out[0].1.clone()).unwrap();
    assert!(now.matches("Extra=7").count() == 3 && now.matches("Designator=R1|").count() == 1 && now.contains("VariantValue=33k") && now.contains("ParameterName=Voltage"), "{now}");
    // One value taken back leaves the line for the others.
    p.variants[0].overrides.retain(|(_, q)| q.name != "Value");
    assert_eq!(String::from_utf8(render(&p, &to).unwrap().0[0].1.clone()).unwrap().matches("Designator=R1|").count(), 1);

    // Not fitted, and fitted again.
    let mut p = import(&to).unwrap().project;
    p.variants[0].not_fitted.push(of("R1"));
    coppercraft_connect::variants::load(&mut p);
    let off = save(render(&p, &to).unwrap().0, "fitted-off");
    assert!(part_lines(&off)[0].contains(&"Designator=R1|Kind=1|Extra=7|AlternatePart= ".to_string()), "{:?}", part_lines(&off));
    let mut p = import(&off).unwrap().project;
    p.variants[0].not_fitted.clear();
    let on = render(&p, &off).unwrap().0;
    assert_eq!(String::from_utf8_lossy(&on[0].1), text);

    // A file from before, with the value and no line, gets the lines of all its parts with the next change of the variant.
    let old: String = std::fs::read_to_string(&src).unwrap().split_inclusive('\n').filter(|l| !l.contains("|Kind=0|")).collect::<String>().replace("\nVariationCount=2", "\nVariationCount=0").replace("\nVariationCount=1", "\nVariationCount=0");
    let from = src.with_file_name("Old.PrjPcb");
    std::fs::write(&from, &old).unwrap();
    let mut p = import(&from).unwrap().project;
    assert!(render(&p, &from).unwrap().0[0].1 == old.as_bytes(), "untouched, it stays");
    p.variants[0].overrides.iter_mut().find(|(_, q)| q.value == "22k").unwrap().1.value = "33k".into();
    assert_eq!(part_lines(&save(render(&p, &from).unwrap().0, "fitted-old")), [vec![fitted("R1"), fitted("R2")], vec![]]);
}

#[test]
fn a_renamed_part_is_renamed_in_its_variants() {
    let src = save(render_new(&design()).unwrap().0, "rename");
    let mut p = import(&src).unwrap().project;
    for i in &mut p.sheets[0].items {
        let mut it = (**i).clone();
        if let Kind::Component(c) = &mut it.kind && let Some(n) = c.designator.strip_prefix('R') {
            c.designator = format!("R10{n}");
        }
        *i = it.into();
    }
    let to = save(render(&p, &src).unwrap().0, "renamed");
    let now = lines(&to);
    assert!(now.iter().any(|l| l.contains("Designator=R101|")) && now.contains(&"ParamDesignator1=R103".to_string()) && !now.iter().any(|l| l.contains("=R1|") || l.ends_with("=R3")), "{now:#?}");
    assert_eq!(seen(&import(&to).unwrap().project), seen(&p));
}

/// R3 and R4, which only a name ties to their parameters, swap names, and R1 is deleted.
#[test]
fn swapped_names_and_a_deleted_part_are_followed() {
    let src = save(render_new(&design()).unwrap().0, "swap");
    let mut p = import(&src).unwrap().project;
    p.sheets[0].items.retain(|i| !matches!(&i.kind, Kind::Component(c) if c.designator == "R1"));
    for i in &mut p.sheets[0].items {
        let mut it = (**i).clone();
        if let Kind::Component(c) = &mut it.kind {
            c.designator = match c.designator.as_str() { "R3" => "R4".into(), "R4" => "R3".into(), d => d.into() };
        }
        *i = it.into();
    }
    let to = save(render(&p, &src).unwrap().0, "swapped");
    let (now, back) = (lines(&to), import(&to).unwrap().project);
    assert!(!now.iter().any(|l| l.contains("=R1|")) && now.contains(&"VariationCount=3".to_string()), "{now:#?}");
    assert_eq!(seen(&back), seen(&p));
    let values = &seen(&back)[0].overrides;
    assert!(values.iter().any(|(d, q)| d == "R4" && q.value == "22k") && values.iter().any(|(d, q)| d == "R3" && q.value == "1k"), "{values:?}");
}

/// R4 is deleted and another part drawn that is called R4 too: it does not get the value of the old
/// one. An R4 that nobody touched keeps it.
#[test]
fn a_new_part_with_the_name_of_a_deleted_one_has_none_of_its_values() {
    let src = save(render_new(&design()).unwrap().0, "redrawn-from");
    let kept = import(&src).unwrap().project;
    let r4 = |p: &Project| given(p)[0].iter().filter(|(d, ..)| d == "R4").map(|(.., v)| v.clone()).collect::<Vec<_>>();
    assert_eq!(r4(&kept), ["1k"]);
    let mut redrawn = kept.clone();
    redrawn.sheets[0].items.retain(|i| !matches!(&i.kind, Kind::Component(c) if c.designator == "R4"));
    let mut new = part(20, "R4");
    new.id = redrawn.new_id();
    redrawn.sheets[0].items.push(new.into());
    assert!(r4(&redrawn).is_empty());
    for (p, name) in [(&kept, "redrawn-not"), (&redrawn, "redrawn")] {
        let to = save(render(p, &src).unwrap().0, name);
        assert_eq!(by_position(&to), given(p), "{name}: {:#?}", lines(&to));
        assert_eq!(given(&import(&to).unwrap().project), given(p), "{name}: our own import");
    }
}

#[test]
fn what_a_line_cannot_hold_is_named() {
    let mut p = design();
    p.variants[0].overrides[1].1.value = "a|b".into();
    let (files, report) = render_new(&p).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("Value of R3 in variant Lite")), "{:?}", report.warnings);
    assert!(!String::from_utf8_lossy(&files[0].1).contains("a|b"));
}

/// Public projects: untouched they keep every byte, and one part more that is not fitted is one
/// line more in each variant. Only counts are printed.
#[test]
fn corpus_variants_take_an_edit() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_variants_take_an_edit", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let mut p = import(&prj).unwrap().project;
        let bytes = std::fs::read(&prj).unwrap();
        assert!(render(&p, &prj).unwrap().0[0].1 == bytes, "an untouched project file changed");
        let off: Vec<String> = seen(&p).into_iter().flat_map(|v| v.not_fitted).collect();
        let Some(d) = p.sch_components().map(|(_, c)| c.designator.clone()).find(|d| d.starts_with('R') && !off.contains(d)) else { continue };
        let n = p.variants.len();
        for v in &mut p.variants {
            v.not_fitted.push(of(&d));
        }
        p.variants.push(StoredVariant { name: "One more".into(), not_fitted: vec![of(&d)], ..Default::default() });
        coppercraft_connect::variants::load(&mut p);
        let to = save(render(&p, &prj).unwrap().0, "corpus");
        let back = import(&to).unwrap().project;
        assert!(seen(&back) == seen(&p), "the variants read back differ");
        for b in 0..p.boards.len() {
            for v in &p.variants {
                let of = |p: &Project| view(p, Some(&v.name), Some(&p.boards[b])).map(|v| (v.not_fitted, v.overrides));
                assert!(of(&back) == of(&p), "a board's variant read back differs");
            }
        }
        let count = |b: &[u8]| String::from_utf8_lossy(b).lines().count();
        println!("{n} variants and a new one, {} lines before and {} after", count(&bytes), count(&std::fs::read(&to).unwrap()));
    }
}

/// The symbols a .PrjPcbVariants holds, by library name: where each is from, and its binary pins.
fn symbols(bytes: &[u8]) -> std::collections::BTreeMap<String, (String, usize)> {
    use coppercraft_altium::{ole::Compound, sch::RecordStream};
    let c = Compound::from_bytes(bytes).unwrap();
    let head = RecordStream::decode(c.stream("/FileHeader").unwrap()).records.remove(0);
    let keys = c.stream("/SectionKeys").map(|b| RecordStream::decode(b).records.remove(0));
    let listed = (0..head.get_i64("COMPCOUNT").unwrap()).map(|k| {
        let name = head.get_str(&format!("LIBREF{k}")).unwrap();
        let key = keys.as_ref().and_then(|r| (0..r.get_i64("KEYCOUNT").unwrap()).find(|k| r.get_str(&format!("LIBREF{k}")).as_ref() == Some(&name)).and_then(|k| r.get_str(&format!("SECTIONKEY{k}"))));
        let r = RecordStream::decode(c.stream(&format!("/{}/Data", key.as_ref().unwrap_or(&name))).unwrap()).records;
        assert_eq!(r[0].get_str("LIBREFERENCE").as_ref(), Some(&name));
        (name, (r[0].get_str("SOURCELIBRARYNAME").unwrap_or_default(), r.iter().filter(|r| r.binary_record_id() == Some(2)).count()))
    });
    let out: std::collections::BTreeMap<_, _> = listed.collect();
    assert_eq!(out.len(), c.streams.iter().filter(|s| s.path.ends_with("/Data")).count(), "a symbol that is not listed");
    out
}

fn part_of_the_library(id: &str) -> coppercraft_parts::Part {
    coppercraft_parts::starter().iter().find(|p| p.id == id).unwrap().clone()
}

/// Altium shows an alternate only when the line names its library and its symbol is beside the
/// project (#1065).
#[test]
fn an_alternate_has_its_library_and_its_symbol() {
    let parts = [part_of_the_library("RES-0603"), part_of_the_library("CAP-0603")];
    let mut p = design();
    p.variants[0].overrides.iter_mut().find(|(_, q)| q.name == "LibReference").unwrap().1.value = "RES-0603".into();
    let (files, report) = render_new_with(&p, &parts).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(report.files.contains(&"P.PrjPcbVariants".to_string()), "{:?}", report.files);
    assert_eq!(symbols(&files.last().unwrap().1), [("RES-0603".to_string(), ("P.SchLib".to_string(), 2))].into());
    let src = save(files, "alternate");
    let line = |prj: &Path, d: &str| lines(prj).into_iter().find(|l| l.contains(&format!("Designator={d}|"))).unwrap();
    let r3 = line(&src, "R3");
    for f in ["|Kind=2|AlternatePart=RES-0603|", "|AltLibLink_DesignItemID=RES-0603|", "|AltLibLink_SourceLibraryName=P.SchLib|", "|AltLibLink_IsSameFootprint=False"] {
        assert!(r3.contains(f), "{r3}");
    }

    // Untouched, all stays, with the symbols among the files that Altium's are known by.
    let mut p = import(&src).unwrap().project;
    assert!(p.altium.as_ref().unwrap().files.contains_key("P.PrjPcbVariants"));
    let (same, report) = render_with(&p, &parts, &src).unwrap();
    assert!(report.warnings.is_empty() && report.changed.is_empty(), "{:?}", report.warnings);
    assert!(same.iter().all(|(f, bytes)| std::fs::read(src.with_file_name(f)).unwrap() == *bytes) && same.len() == 3);

    // R4 gets another alternate: its symbol comes to the one there, and R3's line stays.
    // Read back, the part comes before its parameters.
    let at = p.variants[0].overrides.iter().position(|(_, q)| q.value == "1k").unwrap();
    p.variants[0].overrides.insert(at, set("R4", "LibReference", "CAP-0603"));
    coppercraft_connect::variants::load(&mut p);
    let to = save(render_with(&p, &parts, &src).unwrap().0, "alternate-2");
    assert_eq!(line(&to, "R3"), r3);
    assert!(line(&to, "R4").contains("|AltLibLink_DesignItemID=CAP-0603|"));
    assert_eq!(symbols(&std::fs::read(to.with_extension("PrjPcbVariants")).unwrap()).keys().collect::<Vec<_>>(), ["CAP-0603", "RES-0603"]);
    assert_eq!(seen(&import(&to).unwrap().project), seen(&p));

    // R3 takes R4's: no field of the library link is there twice.
    let mut q = import(&src).unwrap().project;
    q.variants[0].overrides.iter_mut().find(|(_, q)| q.name == "LibReference").unwrap().1.value = "CAP-0603".into();
    let to = save(render_with(&q, &parts, &src).unwrap().0, "alternate-3");
    let r3 = line(&to, "R3");
    assert!(r3.matches("AltLibLink_DesignItemID=").count() == 1 && r3.contains("ItemID=CAP-0603|"), "{r3}");
    // Fitted again, nothing is left of it.
    q.variants[0].overrides.retain(|(_, q)| q.name != "LibReference");
    let to = save(render_with(&q, &parts, &src).unwrap().0, "alternate-4");
    assert!(!std::fs::read_to_string(&to).unwrap().contains("AltLibLink_"));
}

/// A library the project lists keeps its name and bytes: the symbols of alternates, which are in the
/// variants file, name another one, in a new project and in one written over its files.
#[test]
fn symbols_of_alternates_never_name_a_library_the_project_lists() {
    let parts = [part_of_the_library("RES-0603"), part_of_the_library("CAP-0603")];
    let mut p = design();
    p.variants[0].overrides.iter_mut().find(|(_, q)| q.name == "LibReference").unwrap().1.value = "RES-0603".into();
    let library = b"the project's own library".to_vec();
    let (files, report) = render_new_with_files(&p, &parts, &[("P.SchLib".into(), library.clone())]).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(files.iter().filter(|f| f.0.to_ascii_lowercase().ends_with(".schlib")).map(|f| f.0.as_str()).collect::<Vec<_>>(), ["P.SchLib"]);
    let src = save(files, "library-clash");
    assert_eq!(std::fs::read(src.with_file_name("P.SchLib")).unwrap(), library);
    let named = |prj: &Path, d: &str, id: &str| {
        let line = lines(prj).into_iter().find(|l| l.contains(&format!("Designator={d}|"))).unwrap();
        assert!(line.contains("|AltLibLink_SourceLibraryName=P_2.SchLib|") && line.contains("|AltLibLink_LibraryIdentifier=P_2.SchLib|"), "{line}");
        assert_eq!(symbols(&std::fs::read(prj.with_extension("PrjPcbVariants")).unwrap())[id].0, "P_2.SchLib");
    };
    named(&src, "R3", "RES-0603");

    let mut p = import(&src).unwrap().project;
    let at = p.variants[0].overrides.iter().position(|(_, q)| q.value == "1k").unwrap();
    p.variants[0].overrides.insert(at, set("R4", "LibReference", "CAP-0603"));
    coppercraft_connect::variants::load(&mut p);
    let to = save(render_with(&p, &parts, &src).unwrap().0, "library-clash-2");
    named(&to, "R4", "CAP-0603");
}

/// The ends of the pins of a library's symbol, by number, in the frame of the symbol.
fn library_pins(bytes: &[u8], id: &str) -> Vec<(String, Point)> {
    use coppercraft_altium::{ole::Compound, sch::RecordStream};
    let c = Compound::from_bytes(bytes).unwrap();
    let records = RecordStream::decode(c.stream(&format!("/{id}/Data")).unwrap()).records;
    let ends = records.iter().filter(|r| r.binary_record_id() == Some(2)).map(|r| {
        let d = r.payload();
        let k = 13 + d[12] as usize;
        let int = |k: usize| i64::from(i16::from_le_bytes([d[k], d[k + 1]]));
        let (way, long, x, y) = (d[k + 2] & 3, int(k + 3), int(k + 5), int(k + 7));
        let name = k + 13;
        let number = name + 1 + d[name] as usize;
        let to = [(long, 0), (0, long), (-long, 0), (0, -long)][way as usize];
        (String::from_utf8(d[number + 1..number + 1 + d[number] as usize].to_vec()).unwrap(), mil((x + to.0) * 10, (y + to.1) * 10))
    });
    let mut ends: Vec<_> = ends.collect();
    ends.sort_by(|a, b| a.0.cmp(&b.0));
    ends
}

/// The design with a wire at each pin of R3 (a net to each), R3 turned and mirrored as given, and
/// RES-0603 as its alternate in `Lite`.
fn wired(rotation: f64, mirror: bool) -> Project {
    let mut p = design();
    p.variants[0].overrides.iter_mut().find(|(_, q)| q.name == "LibReference").unwrap().1.value = "RES-0603".into();
    let mut r3 = (*p.sheets[0].items[2]).clone();
    let Kind::Component(c) = &mut r3.kind else { panic!() };
    (c.placement.rotation, c.placement.mirror) = (rotation, mirror);
    let ends: Vec<Point> = c.symbol.pins.iter().map(|q| c.placement.apply(q.hot())).collect();
    p.sheets[0].items[2] = r3.into();
    for (k, at) in ends.into_iter().enumerate() {
        let far = at + mil(0, 300);
        let label = Label { at: far, text: format!("NET{k}"), angle: 0.0, size: 0, font: Default::default(), justify: Default::default() };
        for (id, kind) in [(20, Kind::Wire { points: vec![at, far], style: Default::default() }), (30, Kind::NetLabel(label))] {
            p.sheets[0].items.push(Item { id: Id(id + k as u64), origin: None, style: Default::default(), kind }.into());
        }
    }
    p
}

/// The net of each pin of R3, of the part itself and of the alternate as Altium draws it: from its
/// library, where R3 is, turned and mirrored as R3.
fn nets(prj: &Path) -> [Vec<(String, String)>; 2] {
    let mut p = import(prj).unwrap().project;
    let of = |p: &Project| {
        let all = coppercraft_connect::netlist(p);
        let mut out: Vec<_> = all.nets.iter().flat_map(|n| n.pins.iter().filter(|q| q.designator == "R3").map(|q| (q.pin.clone(), n.name.clone()))).collect();
        out.sort();
        out
    };
    let own = of(&p);
    let library = library_pins(&std::fs::read(prj.with_extension("PrjPcbVariants")).unwrap(), "RES-0603");
    for i in &mut p.sheets[0].items {
        let mut it = (**i).clone();
        if let Kind::Component(c) = &mut it.kind && c.designator == "R3" {
            for (q, (number, end)) in c.symbol.pins.iter_mut().zip(&library) {
                (q.number, q.at, q.length) = (number.clone(), *end, 0);
            }
        }
        *i = it.into();
    }
    [own, of(&p)]
}

/// Altium puts an alternate where the part itself is and says nothing when its pins miss the wires,
/// so each pin has to end where the part's does, in a new project and over the originals.
#[test]
fn the_pins_of_an_alternate_are_on_the_wires_of_the_part() {
    let parts = [part_of_the_library("RES-0603")];
    for (k, (rotation, mirror)) in [(0.0, false), (0.0, true), (90.0, false), (270.0, true)].into_iter().enumerate() {
        let p = wired(rotation, mirror);
        let (files, report) = render_new_with(&p, &parts).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let [own, new] = nets(&save(files, &format!("wires-{k}")));
        assert!(own == [("1", "NET0"), ("2", "NET1")].map(|(a, b)| (a.to_string(), b.to_string())) && own == new, "new, {rotation} {mirror}: {own:?} {new:?}");

        // Over the originals, which have no alternate.
        let mut plain = p.clone();
        plain.variants[0].overrides.retain(|(_, q)| q.name != "LibReference");
        let src = save(render_new(&plain).unwrap().0, &format!("wires-from-{k}"));
        let mut p = import(&src).unwrap().project;
        p.variants[0].overrides.insert(0, set("R3", "LibReference", "RES-0603"));
        coppercraft_connect::variants::load(&mut p);
        let (files, report) = render_with(&p, &parts, &src).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let [own, new] = nets(&save(files, &format!("wires-over-{k}")));
        assert!(own == [("1", "NET0"), ("2", "NET1")].map(|(a, b)| (a.to_string(), b.to_string())) && own == new, "over, {rotation} {mirror}: {own:?} {new:?}");
    }
}

/// Check that `alternate` is left out for R3 of `p`, in a new project and over the originals: by
/// name, with the part itself fitted, and with the other lines counted again.
fn is_left_out(name: &str, p: &Project, alternate: coppercraft_parts::Part) {
    let parts = [alternate];
    let check = |(files, report): (Vec<(String, Vec<u8>)>, coppercraft_altium_import::writeback::Report), name: &str| {
        let w: Vec<_> = report.warnings.iter().filter(|w| w.contains("R3 in Lite (RES-0603) is left out") && w.contains("Project > Variants") && w.contains("its own value and order number") && w.contains("is not in the Altium file, so check the parts list")).collect();
        assert!(w.len() == 1 && report.warnings.len() == 1, "{name}: {:?}", report.warnings);
        assert!(!files.iter().any(|f| f.0.ends_with("PrjPcbVariants")), "{name}");
        let l = lines(&save(files, name));
        // The value went with it: on the part itself it would be that of another.
        assert!(!l.iter().any(|l| l.contains("Kind=2") || l.contains("AltLibLink_")), "{name}: {l:#?}");
        assert!(!l.iter().any(|l| l.contains("Designator=R3|") || l.contains("VariantValue=22k")), "{name}: {l:#?}");
        assert!(l.contains(&"VariationCount=3".to_string()) && l.iter().any(|l| l.starts_with("Variation2=Designator=R2|")), "{name}: {l:#?}");
        assert!(l.contains(&"ParamVariationCount=1".to_string()) && l.contains(&"ParamDesignator1=R4".to_string()), "{name}: {l:#?}");
    };
    check(render_new_with(p, &parts).unwrap(), name);
    let mut plain = p.clone();
    plain.variants[0].overrides.retain(|(_, q)| q.name != "LibReference");
    let src = save(render_new(&plain).unwrap().0, &format!("{name}-from"));
    let mut p = import(&src).unwrap().project;
    p.variants[0].overrides.insert(0, set("R3", "LibReference", "RES-0603"));
    coppercraft_connect::variants::load(&mut p);
    check(render_with(&p, &parts, &src).unwrap(), &format!("{name}-over"));
}

/// The pins of the resistor are 400 mil apart: one of the library with its pins elsewhere is left out.
#[test]
fn an_alternate_that_misses_the_wires_is_left_out() {
    let mut wide = part_of_the_library("RES-0603");
    wide.symbol.pins[0].at.x -= 100 * NM_PER_MIL;
    is_left_out("misses", &wired(0.0, false), wide);
}

/// Where the alternate has no pin for one of the part's, a net would lose that pin.
#[test]
fn an_alternate_without_a_pin_of_the_part_is_left_out() {
    let mut fewer = part_of_the_library("RES-0603");
    fewer.symbol.pins.truncate(1);
    is_left_out("fewer", &wired(0.0, false), fewer.clone());

    let mut none = fewer.clone();
    none.symbol.pins.clear();
    is_left_out("none", &wired(0.0, false), none);

    // Both pins of the part have the number of the only one of the alternate.
    let mut p = wired(0.0, false);
    let mut r3 = (*p.sheets[0].items[2]).clone();
    let Kind::Component(c) = &mut r3.kind else { panic!() };
    c.symbol.pins[1].number = c.symbol.pins[0].number.clone();
    p.sheets[0].items[2] = r3.into();
    is_left_out("duplicate", &p, fewer);
}

/// Public projects: an alternate in a new variant adds its line, its parameters and its symbol, and
/// every sheet, board and symbol that was there stays as it was. Only counts are printed.
#[test]
fn corpus_alternates_are_added() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_alternates_are_added", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let mut p = import(&prj).unwrap().project;
        // The alternate is drawn as the part is, but turned and moved: it always has a place.
        let on_grid = |c: &Component| c.symbol.pins.iter().flat_map(|q| [q.at, q.hot()]).all(|q| q.x % (10 * NM_PER_MIL) == 0 && q.y % (10 * NM_PER_MIL) == 0);
        let Some(c) = p.sch_components().map(|(_, c)| c.clone()).find(|c| c.designator.starts_with('R') && c.part_count == 1 && on_grid(c)) else { println!("no resistor on the grid"); continue };
        let d = c.designator.clone();
        let mut other = part_of_the_library("RES-0603");
        let moved = Placement { at: mil(150, -70), rotation: 90.0, mirror: false };
        other.symbol = Symbol { pins: c.symbol.pins.iter().map(|q| Pin { at: moved.apply(q.at), angle: q.angle + 90.0, ..q.clone() }).collect(), ..Default::default() };
        let parts = [other];
        let was = render_with(&p, &parts, &prj).unwrap().0;
        p.variants.push(StoredVariant { name: "One more".into(), overrides: vec![set(&d, "LibReference", "RES-0603"), set(&d, "Value", "22k")], ..Default::default() });
        coppercraft_connect::variants::load(&mut p);
        let (now, report) = render_with(&p, &parts, &prj).unwrap();
        assert!(!report.warnings.iter().any(|w| w.contains("by its name only")), "{:?}", report.warnings.len());
        assert!(!report.warnings.iter().any(|w| w.contains("is left out")), "an alternate that fits was left out");
        let of = |files: &[(String, Vec<u8>)], ext: &str| files.iter().find(|f| f.0.to_lowercase().ends_with(&ext.to_lowercase())).map(|f| f.1.clone());
        let ends = library_pins(&of(&now, ".PrjPcbVariants").unwrap(), "RES-0603");
        let drawn = p.sch_components().find(|(_, c)| c.designator == d).unwrap().1;
        assert!(ends.len() == drawn.symbol.pins.len() && ends.iter().all(|(n, at)| drawn.symbol.pins.iter().any(|q| q.number == *n && q.hot() == *at)), "a pin of the alternate is off its wire");
        let docs = |files: &[(String, Vec<u8>)]| files.iter().filter(|f| f.0.to_lowercase().ends_with("doc")).cloned().collect::<Vec<_>>();
        assert!(docs(&was) == docs(&now), "a document changed");
        // Altium also writes these names with capitals: `X.PrjPCB` and `X.PrjPCBVariants`.
        let symbols_file = prj.with_extension("PrjPcbVariants");
        let beside = std::fs::read_dir(prj.parent().unwrap()).unwrap().map(|e| e.unwrap().path()).find(|f| f.as_os_str().eq_ignore_ascii_case(&symbols_file));
        let there = beside.map(|f| std::fs::read(f).unwrap()).map_or(0, |b| {
            let (a, b) = (symbols(&b), symbols(&of(&now, ".PrjPcbVariants").unwrap()));
            assert!(a.iter().all(|(k, v)| b.get(k) == Some(v)) && b.len() == a.len() + 1);
            a.len()
        });
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).lines().map(str::to_string).collect::<Vec<_>>();
        let (a, b) = (text(of(&was, "PrjPcb").unwrap()), text(of(&now, "PrjPcb").unwrap()));
        assert!(a.iter().all(|l| b.contains(l)), "a line went");
        assert!(seen(&import(&save(now, "corpus-alternate")).unwrap().project) == seen(&p), "the variants read back differ");
        println!("{} lines more, {there} symbols before", b.len() - a.len());
    }
}
