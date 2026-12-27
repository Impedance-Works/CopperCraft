//! The nets of KiCad projects opened here are those of KiCad's own netlist.

mod common;
#[path = "common/nets.rs"]
mod nets;
#[path = "common/page.rs"]
mod page;

use common::*;
use coppercraft_kicad::project::import_project;
use nets::{apart, kicad_nets, our_nets};
use page::{FONT, Page, pin, power, symbol};
use std::path::{Path, PathBuf};

/// The projects of the corpus that have a schematic.
fn corpus() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("COPPERCRAFT_KICAD_CORPUS") else { return vec![] };
    let only = std::env::var("COPPERCRAFT_KICAD_BOARD").unwrap_or_default();
    let mut out = files_below(Path::new(&root), "kicad_pro");
    out.retain(|p| p.with_extension("kicad_sch").is_file() && p.to_string_lossy().contains(&only));
    out
}

fn files_below(root: &Path, ending: &str) -> Vec<PathBuf> {
    let (mut open, mut out) = (vec![root.to_path_buf()], vec![]);
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                open.push(p);
            } else if p.extension().is_some_and(|x| x == ending) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            copy(&p, &to.join(e.file_name()));
        } else if p.extension().is_some_and(|x| ["kicad_sch", "kicad_pcb", "kicad_pro", "kicad_dru"].iter().any(|k| x == *k)) {
            std::fs::write(to.join(e.file_name()), std::fs::read(&p).unwrap()).unwrap();
        }
    }
}

/// KiCad 10 keeps bus aliases in the project file, and `kicad-cli sch upgrade` takes them out of the
/// sheets without putting them there (its window does), so do that first.
fn keep_aliases(dir: &Path, pro: &Path) {
    let mut settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(pro).unwrap()).unwrap();
    for sch in files_below(dir, "kicad_sch") {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sch).unwrap()).unwrap();
        for a in root.find_all("bus_alias") {
            let Some(coppercraft_kicad::sexpr::Node::List(members)) = a.find("members") else { continue };
            settings["schematic"]["bus_aliases"][a.arg(0).unwrap()] = members.iter().skip(1).filter_map(|m| m.text()).collect();
        }
    }
    std::fs::write(pro, settings.to_string()).unwrap();
}

#[test]
fn the_corpus_has_the_nets_kicad_finds() {
    let all = corpus();
    let Some(cli) = kicad_cli().filter(|_| !all.is_empty()) else {
        return eprintln!("SKIPPED: needs kicad-cli and COPPERCRAFT_KICAD_CORPUS");
    };
    let (mut nets, mut failed) = (0, vec![]);
    for pro in &all {
        let dir = temp_dir("nets");
        copy(pro.parent().unwrap(), &dir);
        keep_aliases(&dir, &dir.join(pro.file_name().unwrap()));
        for sch in files_below(&dir, "kicad_sch") {
            run(&cli, &["sch", "upgrade", sch.to_str().unwrap()]);
        }
        for pcb in files_below(&dir, "kicad_pcb") {
            run(&cli, &["pcb", "upgrade", pcb.to_str().unwrap()]);
        }
        let what = pro.display().to_string();
        let here = dir.join(pro.file_name().unwrap());
        let start = std::time::Instant::now();
        let got = match import_project(&here) {
            Ok(got) => got,
            Err(e) => {
                failed.push(format!("{what}: {e}"));
                continue;
            }
        };
        let took = start.elapsed();
        let (kicad, ours) = (kicad_nets(&cli, &here.with_extension("kicad_sch"), &dir.join("k.net")), our_nets(&got.project));
        let (pins, mut names) = apart(&kicad, &ours);
        // Parts without a number: KiCad tells them apart in names by a hash that is in none of its
        // files, and here their nets are numbered. The pins are the same.
        let all_names = names.len();
        names.retain(|n| !has_hash(n));
        let hashed = all_names - names.len();
        if hashed != if here.file_stem().is_some_and(|n| n == "JustTheLEDs") { 2 } else { 0 } {
            failed.push(format!("{what}: {hashed} names with a hash"));
        }
        nets += kicad.len();
        println!("{what}: {} nets, {} sheets, {took:?}, {} groups differ, {} names differ", kicad.len(), got.project.sheets.len(), pins.len(), names.len());
        got.warnings.iter().filter(|w| !w.contains(".kicad_pcb") && !w.starts_with("3D model")).for_each(|w| println!("    warning: {w}"));
        pins.iter().chain(&names).take(12).for_each(|s| println!("    {s}"));
        if !pins.is_empty() || !names.is_empty() {
            failed.push(format!("{what}: {} groups, {} names", pins.len(), names.len()));
        }
        if here.with_extension("kicad_pcb").is_file() {
            println!("    Update PCB: {}", updates(&here, &kicad));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    println!("projects compared {}, nets {nets}", all.len());
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Whether KiCad's name is of a part without a number: `Net-(D?-0123abcd-Pad4)`.
fn has_hash(name: &str) -> bool {
    name.split_once("?-").and_then(|n| n.1.split_once("-Pad")).is_some_and(|(hash, _)| hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What Update PCB would do to the nets right after the import: how many changes of each kind, and
/// the pads that would not get KiCad's net.
fn updates(pro: &Path, kicad: &std::collections::BTreeMap<String, nets::Pins>) -> String {
    let mut s = coppercraft_engine::session();
    s.run("project.import_kicad", serde_json::json!({"path": pro})).unwrap();
    let got = match s.run("pcb.update_from_schematic", serde_json::json!({"preview": true})) {
        Ok(got) => got,
        Err(e) => return format!("refused: {}", e.to_string().chars().take(200).collect::<String>()),
    };
    let mut kinds = std::collections::BTreeMap::<String, Vec<String>>::new();
    for c in got["changes"].as_array().unwrap() {
        let text = |k: &str| c[k].as_str().unwrap_or("-").to_string();
        let mut kind = text("kind");
        if kind == "change_pad_net" {
            let (part, pad) = c["object"].as_str().unwrap().split_once('.').unwrap();
            let theirs = kicad.iter().find(|n| n.1.contains(&(part.into(), pad.into()))).map_or("No Net", |n| n.0);
            kind += if theirs == text("to") { " (as KiCad)" } else { " WRONG" };
        }
        kinds.entry(kind).or_default().push(format!("{} {}>{}", text("object"), text("from"), text("to")));
    }
    kinds.into_iter().map(|(k, v)| format!("\n      {k} {}: {}", v.len(), v.into_iter().take(4).collect::<Vec<_>>().join("; "))).collect()
}

/// A part with one hidden supply pin of its name.
fn hidden(name: &str) -> String {
    symbol(name, "", &[(0, pin("power_in", 0.0, name, "1", "(hide yes)"))])
}

fn library() -> Vec<String> {
    vec![
        symbol("R", "", &[(0, pin("passive", 0.0, "~", "1", "") + &pin("passive", 4.0, "~", "2", ""))]),
        symbol("IC", "", &[
            (1, pin("input", 0.0, "IN", "1", "") + &pin("output", 4.0, "~{RST}/A B", "2", "")),
            (2, pin("input", 0.0, "IN", "3", "") + &pin("output", 4.0, "OUT", "4", "")),
            (0, pin("power_in", 6.0, "VDD", "[5-6]", "(hide yes)") + &pin("power_in", 8.0, "GND", "7", "(hide yes)") + &pin("input", 10.0, "VCC", "8", "(hide yes)")),
        ]),
        symbol("S", "", &[(0, pin("power_in", 0.0, "MID", "1", "(hide yes)") + &pin("power_in", 4.0, "NUT", "2", "(hide yes)"))]),
        hidden("PZ"),
        hidden("PA"),
        hidden("PM"),
        power("AX", ""),
        power("ZY", ""),
        power("ZW", ""),
        power("AAA", ""),
        power("ZZZ", ""),
        power("VCC", ""),
        power("GND", ""),
        power("LOC", " local"),
    ]
}

const OFF: &str = "(in_bom no) (on_board no)";

fn r(p: &mut Page, name: &str, at: (f64, f64), more: &str, root: &str) {
    p.part("R", at, 1, more, &[(root, name, "")]);
}

fn save(dir: &Path, pages: &[(&str, &Page)], settings: &str) {
    pages.iter().for_each(|(name, p)| p.save(&dir.join(format!("{name}.kicad_sch")), &library()));
    std::fs::write(dir.join("p.kicad_pro"), settings).unwrap();
}

/// Parts that KiCad keeps off the board, alone and by their sheet.
fn off_the_board(dir: &Path) {
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    r(&mut top, "A1", (10.0, 5.0), OFF, &root);
    r(&mut top, "R2", (14.0, 5.0), "", &root);
    r(&mut top, "A3", (10.0, 7.0), OFF, &root);
    r(&mut top, "R4", (14.0, 7.0), "", &root);
    r(&mut top, "R5", (18.0, 7.0), "", &root);
    r(&mut top, "A6", (10.0, 9.0), "(on_board no)", &root);
    r(&mut top, "R7", (14.0, 9.0), "", &root);
    r(&mut top, "A8", (10.0, 11.0), "(in_bom no)", &root);
    r(&mut top, "R9", (14.0, 11.0), "", &root);
    let id = top.sheet("Off", "sub.kicad_sch", (30.0, 10.0), "(on_board no)", &["X"]);
    r(&mut top, "R10", (26.0, 11.0), "", &root);
    r(&mut sub, "A11", (10.0, 10.0), "", &format!("{root}/{id}"));
    sub.label("hierarchical_label", "X", (10.0, 10.0), 180);
    save(dir, &[("p", &top), ("sub", &sub)], "{}");
}

/// Two top sheets with the same names on them, and a sheet that both open.
fn several_tops(dir: &Path) {
    let (mut one, mut two, mut sub) = (Page::new(), Page::new(), Page::new());
    let (a, b) = (format!("/{}", one.id), format!("/{}", two.id));
    let ia = one.sheet("Sub", "sub.kicad_sch", (30.0, 10.0), "", &["X"]);
    let ib = two.sheet("Sub", "sub.kicad_sch", (30.0, 10.0), "", &["X"]);
    for (p, root, n) in [(&mut one, &a, 1), (&mut two, &b, 2)] {
        for (row, kind, name) in [(5.0, "label", "SIG"), (7.0, "global_label", "ALL"), (9.0, "hierarchical_label", "HIER")] {
            r(p, &format!("R{n}{row}"), (10.0, row), "", root);
            p.label(kind, name, (10.0, row), 180);
        }
        r(p, &format!("R{n}1"), (10.0, 15.0), "", root);
        r(p, &format!("R{n}2"), (14.0, 15.0), "", root);
        r(p, &format!("R{n}3"), (26.0, 11.0), "", root);
    }
    let (ua, ub) = (format!("{a}/{ia}"), format!("{b}/{ib}"));
    sub.part("R", (10.0, 10.0), 1, "", &[(&ua, "R31", ""), (&ub, "R41", "")]);
    sub.part("R", (14.0, 10.0), 1, "", &[(&ua, "R32", ""), (&ub, "R42", "")]);
    sub.label("hierarchical_label", "X", (10.0, 10.0), 180).label("label", "IN", (18.0, 10.0), 0);
    save(dir, &[("p", &one), ("two", &two), ("sub", &sub)], &two_tops(&one, &two));
}

/// The settings of a project whose top sheets are `one`, called First, and `two`, called Second.
fn two_tops(one: &Page, two: &Page) -> String {
    format!("{{\"schematic\": {{\"top_level_sheets\": [{{\"filename\": \"p.kicad_sch\", \"name\": \"First\", \"uuid\": \"{}\"}}, {{\"filename\": \"two.kicad_sch\", \"name\": \"Second\", \"uuid\": \"{}\"}}]}}}}", one.id, two.id)
}

/// Variables on two top sheets, and on a sheet that both open. The top sheets have their own page
/// numbers: KiCad 10.0.7 and 10.0.9 do not agree on which of two keeps the same one.
fn variables_of_tops(dir: &Path) {
    let (mut one, mut two, mut sub) = (Page::new(), Page::new(), Page::new());
    let mut uses = vec![];
    two.number = 2;
    for (p, n) in [(&mut one, 1), (&mut two, 2)] {
        let root = format!("/{}", p.id);
        uses.push(format!("{root}/{}", p.sheet("Sub", "sub.kicad_sch", (30.0, 10.0), &fields(&[("CH", &format!("{n}ch"))]), &[])));
        for (i, (kind, text)) in [("global_label", "${SHEETNAME}_EN"), ("global_label", "P${SHEETPATH}G"), ("label", "${SHEETNAME}_L"), ("global_label", "${SHEETFILE}_F"), ("global_label", "${FILENAME}_N"), ("global_label", "${#}_P")].into_iter().enumerate() {
            let y = 5.0 + 2.0 * i as f64;
            r(p, &format!("R{n}5{i}"), (10.0, y), "", &root);
            p.label(kind, text, (10.0, y), 180);
        }
    }
    texts(&mut sub, &uses, &["${SHEETNAME}_SG", "P${SHEETPATH}SG", "${CH}_SG", "${#}_SG", "${FILENAME}_SN", "${##}_SG"]);
    save(dir, &[("p", &one), ("two", &two), ("sub", &sub)], &two_tops(&one, &two));
}

fn fields(all: &[(&str, &str)]) -> String {
    all.iter().map(|(name, value)| format!("(property \"{name}\" \"{value}\" (at 0 0 0) {FONT})")).collect()
}

/// A part `R{use}{row}` on a global label of each of `all`, on a sheet with these uses.
fn texts(p: &mut Page, uses: &[String], all: &[&str]) {
    for (i, text) in all.iter().enumerate() {
        let y = 5.0 + 2.0 * i as f64;
        let names: Vec<String> = (1..=uses.len()).map(|u| format!("R{u}{i:02}")).collect();
        p.part("R", (10.0, y), 1, "", &uses.iter().zip(&names).map(|(u, n)| (u.as_str(), n.as_str(), "")).collect::<Vec<_>>()).label("global_label", text, (10.0, y), 180);
    }
}

/// What differs in each use of a sheet, in every kind of name, on a sheet with `count` uses. A sheet
/// with a second one below it, which has the fields of the first.
fn variables_by_use(dir: &Path, count: usize) {
    let (mut top, mut sub, mut deep) = (Page::new(), Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let mut uses = vec![];
    for (i, name) in ["One", "Two"].into_iter().take(count).enumerate() {
        let more = fields(&[("CH", &format!("{name}ch")), ("Mixed", name), ("NEST", "${SHEETNAME}n${CH}"), ("WHAT", &format!("{name}{{slash}}w"))]) + &format!("(instances (project \"p\" (path \"{root}\" (page \"{}\"))))", 7 + i);
        let y = 10.0 + 10.0 * i as f64;
        uses.push(format!("{root}/{}", top.sheet(name, "sub.kicad_sch", (30.0, y), &more, &["${CH}_H", "${SHEETNAME}_H", "D${#}[0..1]"])));
        r(&mut top, &format!("R{}90", i + 1), (30.0, y + 1.0), "", &root);
        r(&mut top, &format!("R{}91", i + 1), (30.0, y + 2.0), "", &root);
        top.line("bus", (26.0, y + 3.0), (30.0, y + 3.0)).label("label", &format!("B{i}[0..1]"), (26.0, y + 3.0), 0);
        r(&mut top, &format!("R{}92", i + 1), (10.0, y), "", &root);
        top.label("label", &format!("B{i}1"), (10.0, y), 180);
    }
    let all = ["${SHEETNAME}_G", "${sheetname}_G", "${#}_G", "${CH}_G", "${ch}_G", "${Mixed}_G", "${MIXED}_G", "${NEST}_G", "${WHAT}_G", "${SHEETFILE}_G", "${##}_G", "${lower}_G", "${LOWER}_G", "${NONE}_G", "${FILENAME}_G"];
    texts(&mut sub, &uses, &all);
    let id = sub.sheet("Deep", "deep.kicad_sch", (50.0, 10.0), "", &[]);
    let below: Vec<String> = uses.iter().map(|u| format!("{u}/{id}")).collect();
    let names: Vec<[String; 6]> = (1..=count).map(|u| [format!("R{u}80"), format!("R{u}81"), format!("R{u}82"), format!("#PWR{u}1"), format!("#PWR{u}2"), format!("R{u}83")]).collect();
    let part = |i: usize| uses.iter().zip(&names).map(|(u, n)| (u.as_str(), n[i].as_str(), "")).collect::<Vec<_>>();
    for (i, text) in ["${CH}_H", "${SHEETNAME}_H"].iter().enumerate() {
        let y = 5.0 + 2.0 * i as f64;
        sub.part("R", (20.0, y), 1, "", &part(i)).label("hierarchical_label", text, (20.0, y), 180);
    }
    sub.line("bus", (20.0, 12.0), (24.0, 12.0)).label("hierarchical_label", "D${#}[0..1]", (20.0, 12.0), 180);
    sub.part("R", (20.0, 9.0), 1, "", &part(2)).label("label", "D${#}1", (20.0, 9.0), 180);
    // Power symbols, one of them on its own sheet only.
    sub.part("VCC", (24.0, 9.0), 1, &fields(&[("Value", "${CH}_V")]), &part(3)).part("R", (24.0, 15.0), 1, "", &part(5)).part("LOC", (24.0, 15.0), 1, &fields(&[("Value", "${#}_V")]), &part(4));
    let deeper: Vec<String> = (1..=count).map(|u| format!("{}5", u + 2)).collect();
    for (i, text) in ["${CH}_DG", "${#}_DG", "${SHEETPATH}_DG", "${SHEETNAME}_DG"].iter().enumerate() {
        let y = 5.0 + 2.0 * i as f64;
        let names: Vec<String> = deeper.iter().map(|d| format!("R{d}{i}")).collect();
        deep.part("R", (10.0, y), 1, "", &below.iter().zip(&names).map(|(u, n)| (u.as_str(), n.as_str(), "")).collect::<Vec<_>>()).label("global_label", text, (10.0, y), 180);
    }
    save(dir, &[("p", &top), ("sub", &sub), ("deep", &deep)], "{\"text_variables\": {\"WHAT\": \"SPI\", \"lower\": \"low\"}}");
}

fn variables_twice(dir: &Path) {
    variables_by_use(dir, 2);
}

fn variables_once(dir: &Path) {
    variables_by_use(dir, 1);
}

/// Sheets whose page numbers are missing, or the same as another's.
fn page_numbers(dir: &Path) {
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let pages = ["5", "", "5", "A", "A"].iter().enumerate().map(|(i, page)| {
        let more = if page.is_empty() { String::new() } else { format!("(instances (project \"p\" (path \"{root}\" (page \"{page}\"))))") };
        format!("{root}/{}", top.sheet(&format!("S{i}"), "sub.kicad_sch", (30.0, 10.0 * (i + 1) as f64), &more, &[]))
    });
    let uses: Vec<String> = pages.collect();
    texts(&mut sub, &uses, &["${#}_G"]);
    save(dir, &[("p", &top), ("sub", &sub)], "{}");
}

/// Units of one part on two sheets, and in both uses of a sheet, with local power and hidden pins.
fn units(dir: &Path) {
    let (mut top, mut sub, mut one) = (Page::new(), Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let a = format!("{root}/{}", top.sheet("A", "sub.kicad_sch", (30.0, 10.0), "", &["X"]));
    let b = format!("{root}/{}", top.sheet("B", "sub.kicad_sch", (30.0, 20.0), "", &["X"]));
    let c = format!("{root}/{}", top.sheet("C", "one.kicad_sch", (50.0, 20.0), "", &[]));
    top.wire((30.0, 11.0), (26.0, 11.0)).wire((26.0, 11.0), (26.0, 21.0)).wire((26.0, 21.0), (30.0, 21.0));
    top.part("IC", (26.0, 15.0), 1, "", &[(&root, "U1", "")]).add(&format!("(junction (at 66.04 38.1) (diameter 0) (color 0 0 0 0) (uuid \"{}\"))", page::uuid()));
    one.part("IC", (10.0, 5.0), 2, "", &[(&c, "U1", "")]);
    r(&mut one, "R9", (10.0, 5.0), "", &c);
    sub.part("IC", (10.0, 10.0), 1, "", &[(&a, "U2", ""), (&b, "U3", "")]).label("hierarchical_label", "X", (10.0, 10.0), 180);
    sub.part("IC", (10.0, 20.0), 2, "", &[(&a, "U2", ""), (&b, "U3", "")]);
    for (n, y) in [(2, 20.0), (3, 30.0), (4, 34.0)] {
        sub.part("R", (10.0, y), 1, "", &[(&a, &format!("R{n}0"), ""), (&b, &format!("R{n}1"), "")]);
    }
    sub.part("LOC", (10.0, 30.0), 1, "", &[(&a, "#PWR01", ""), (&b, "#PWR02", "")]).label("label", "VDD", (10.0, 34.0), 180);
    save(dir, &[("p", &top), ("sub", &sub), ("one", &one)], "{}");
}

/// Names made of text variables, also of ones that differ in each use of a sheet.
fn variables(dir: &Path) {
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let a = format!("{root}/{}", top.sheet("One", "sub.kicad_sch", (30.0, 10.0), "", &["X"]));
    let b = format!("{root}/{}", top.sheet("Two", "sub.kicad_sch", (30.0, 20.0), "", &["X"]));
    r(&mut top, "R1", (10.0, 5.0), "", &root);
    top.label("label", "${WHAT}_CLK", (10.0, 5.0), 180);
    r(&mut top, "R2", (10.0, 7.0), "", &root);
    top.label("global_label", "One_EN", (10.0, 7.0), 180);
    r(&mut top, "R3", (10.0, 9.0), "", &root);
    top.label("global_label", "Two_EN", (10.0, 9.0), 180);
    for (i, (kind, name)) in [("global_label", "${SHEETNAME}_EN"), ("label", "${SHEETNAME}_L"), ("global_label", "${WHAT}_G"), ("hierarchical_label", "X"), ("label", "P${SHEETPATH}")].into_iter().enumerate() {
        let y = 10.0 + 2.0 * i as f64;
        sub.part("R", (10.0, y), 1, "", &[(&a, &format!("R1{i}"), ""), (&b, &format!("R2{i}"), "")]).label(kind, name, (10.0, y), 180);
    }
    save(dir, &[("p", &top), ("sub", &sub)], "{\"text_variables\": {\"WHAT\": \"SPI\"}}");
}

/// Hidden power pins, and nets called by their pins.
fn pins(dir: &Path) {
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let id = format!("{root}/{}", top.sheet("Sub", "sub.kicad_sch", (50.0, 10.0), "", &[]));
    top.part("IC", (10.0, 5.0), 1, "", &[(&root, "U1", "")]).part("IC", (10.0, 10.0), 2, "", &[(&root, "U1", "")]);
    top.part("IC", (30.0, 5.0), 1, "", &[(&root, "U2", "")]).part("IC", (30.0, 10.0), 2, "", &[(&root, "U2", "")]);
    sub.part("IC", (10.0, 5.0), 1, "", &[(&id, "U3", "")]).label("label", "GND", (10.0, 5.0), 180);
    r(&mut sub, "R31", (14.0, 5.0), "", &id);
    // Pins with names on nets without one, and the two of one name in two units.
    for (name, at) in [("R1", (6.0, 5.0)), ("R2", (14.0, 5.0)), ("R3", (6.0, 10.0)), ("R4", (14.0, 10.0))] {
        r(&mut top, name, at, "", &root);
    }
    top.wire((30.0, 5.0), (30.0, 10.0));
    // A hidden supply pin on a wire with another name, and beside another supply.
    top.wire((36.0, 5.0), (36.0, 2.0)).label("global_label", "V3", (36.0, 2.0), 0);
    top.wire((38.0, 10.0), (38.0, 13.0)).part("VCC", (38.0, 13.0), 1, "", &[(&root, "#PWR01", "")]);
    r(&mut top, "R5", (20.0, 20.0), "", &root);
    top.label("label", "VDD", (20.0, 20.0), 180);
    // Marks of no connection on a net of two pins, and on one with a name.
    r(&mut top, "R6", (20.0, 22.0), "", &root);
    r(&mut top, "R7", (24.0, 22.0), "", &root);
    r(&mut top, "R8", (20.0, 24.0), "", &root);
    top.label("label", "NAMED", (24.0, 24.0), 0);
    for y in [22.0, 24.0] {
        top.add(&format!("(no_connect (at 60.96 {}) (uuid \"{}\"))", y * 2.54, page::uuid()));
    }
    top.part("LOC", (28.0, 22.0), 1, "", &[(&root, "#PWR02", "")]);
    save(dir, &[("p", &top), ("sub", &sub)], "{}");
}

/// Hidden power pins on nets with a power port, whose name comes before or after the pin's.
fn supplies(dir: &Path) {
    let (mut top, mut sub, mut far) = (Page::new(), Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let below = format!("{root}/{}", top.sheet("Sub", "sub.kicad_sch", (30.0, 10.0), "", &["X", "Y"]));
    let away = format!("{root}/{}", top.sheet("Far", "far.kicad_sch", (30.0, 20.0), "", &[]));
    // Joined by sheet entries: the higher sheet's name, a pin's or a port's.
    top.part("PZ", (30.0, 11.0), 1, "", &[(&root, "U2", "")]).part("ZY", (30.0, 12.0), 1, "", &[(&root, "#PWR03", "")]);
    sub.label("hierarchical_label", "X", (10.0, 5.0), 180).part("AX", (10.0, 5.0), 1, "", &[(&below, "#PWR04", "")]);
    sub.label("hierarchical_label", "Y", (10.0, 7.0), 180).part("PA", (10.0, 7.0), 1, "", &[(&below, "U3", "")]);
    // Joined only by a name that counts everywhere: the first by the alphabet.
    top.part("PM", (10.0, 10.0), 1, "", &[(&root, "U4", "")]).part("ZW", (10.0, 10.0), 1, "", &[(&root, "#PWR05", "")]);
    far.part("PM", (10.0, 10.0), 1, "", &[(&away, "U5", "")]);
    top.part("S", (10.0, 5.0), 1, "", &[(&root, "U1", "")]);
    top.part("AAA", (10.0, 5.0), 1, "", &[(&root, "#PWR01", "")]).part("ZZZ", (14.0, 5.0), 1, "", &[(&root, "#PWR02", "")]);
    save(dir, &[("p", &top), ("sub", &sub), ("far", &far)], "{}");
}

/// Which of several names a net gets.
fn names(dir: &Path) {
    let (mut top, mut sub, mut deep) = (Page::new(), Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let a = format!("{root}/{}", top.sheet("Z{slash}one", "sub.kicad_sch", (30.0, 10.0), "", &["X", "Y", "UNUSED"]));
    let b = format!("{root}/{}", top.sheet("A two", "sub.kicad_sch", (30.0, 20.0), "", &["X", "Y"]));
    let rows: [&[(&str, &str)]; 6] = [&[("label", "B"), ("label", "A")], &[("global_label", "Z"), ("global_label", "Y")], &[("label", "A1"), ("hierarchical_label", "H1")], &[("label", "~{RST}"), ("label", "_X")], &[("label", "a{slash}b c")], &[("global_label", "G"), ("label", "G2")]];
    for (i, row) in rows.iter().enumerate() {
        let y = 5.0 + 2.0 * i as f64;
        r(&mut top, &format!("R{i}"), (10.0, y), "", &root);
        top.wire((6.0, y), (10.0, y));
        for (k, (kind, name)) in row.iter().enumerate() {
            top.label(kind, name, (6.0 + 2.0 * k as f64, y), 0);
        }
    }
    // Entries of two uses joined with no name on the sheet above, and a supply named below.
    top.wire((30.0, 11.0), (26.0, 11.0)).wire((26.0, 11.0), (26.0, 21.0)).wire((26.0, 21.0), (30.0, 21.0));
    let e = sub.sheet("Deep", "deep.kicad_sch", (30.0, 10.0), "", &["Q"]);
    sub.part("R", (10.0, 10.0), 1, "", &[(&a, "R11", ""), (&b, "R21", "")]).label("hierarchical_label", "X", (10.0, 10.0), 180);
    sub.part("R", (10.0, 12.0), 1, "", &[(&a, "R12", ""), (&b, "R22", "")]).label("hierarchical_label", "Y", (10.0, 12.0), 180).label("label", "INNER", (10.0, 12.0), 0);
    sub.part("R", (26.0, 11.0), 1, "", &[(&a, "R13", ""), (&b, "R23", "")]);
    deep.part("R", (10.0, 10.0), 1, "", &[(&format!("{a}/{e}"), "R14", ""), (&format!("{b}/{e}"), "R24", "")]).label("hierarchical_label", "Q", (10.0, 10.0), 180).label("label", "BELOW", (10.0, 10.0), 0);
    save(dir, &[("p", &top), ("sub", &sub), ("deep", &deep)], "{}");
}

/// Buses over sheets, under other names, with groups and ranges of other lengths.
fn buses(dir: &Path) {
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let all = ["A[0..3]", "M{SDA SCL}", "N{D[0..1] CK}", "P{ALI}"];
    let a = format!("{root}/{}", top.sheet("One", "sub.kicad_sch", (30.0, 10.0), "", &all));
    let b = format!("{root}/{}", top.sheet("Two", "sub.kicad_sch", (30.0, 20.0), "", &all));
    for (i, name) in ["B[3..0]", "{SDA SCL}", "K{CK D[0..1]}", "{ALI}"].iter().enumerate() {
        let y = 11.0 + i as f64;
        // The first use has names above, and the buses of the second go to the first's, two of them.
        top.line("bus", (22.0, y), (30.0, y)).label("label", name, (22.0, y), 0);
    }
    top.line("bus", (26.0, 21.0), (30.0, 21.0)).label("global_label", "GB[4..5]", (26.0, 21.0), 180);
    top.line("bus", (26.0, 22.0), (30.0, 22.0)).label("label", "{SDA SCL}", (26.0, 22.0), 0);
    let above = ["B0", "B3", "SDA", "K.D1", "K.CK", "TX", "GB4", "GB5"];
    for (i, name) in above.iter().enumerate() {
        r(&mut top, &format!("R{i}"), (6.0, 5.0 + 2.0 * i as f64), "", &root);
        top.label("label", name, (6.0, 5.0 + 2.0 * i as f64), 180);
    }
    let below = ["A0", "A1", "A3", "M.SDA", "M.SCL", "N.D1", "N.CK", "P.TX", "P.RX"];
    for (i, name) in below.iter().enumerate() {
        let y = 5.0 + 2.0 * i as f64;
        sub.part("R", (6.0, y), 1, "", &[(&a, &format!("R1{i}"), ""), (&b, &format!("R2{i}"), "")]).label("label", name, (6.0, y), 180);
    }
    for (i, name) in all.iter().enumerate() {
        sub.line("bus", (20.0, 5.0 + i as f64), (24.0, 5.0 + i as f64)).label("hierarchical_label", name, (20.0, 5.0 + i as f64), 180);
    }
    // A wire out of the bus by an entry, with its label.
    sub.add(&format!("(bus_entry (at {} {}) (size 2.54 2.54) (stroke (width 0) (type default)) (uuid \"{}\"))", 24.0 * 2.54, 5.0 * 2.54, page::uuid()));
    sub.wire((25.0, 6.0), (30.0, 6.0)).label("label", "A2", (27.0, 6.0), 0).part("R", (30.0, 6.0), 1, "", &[(&a, "R31", ""), (&b, "R32", "")]);
    save(dir, &[("p", &top), ("sub", &sub)], "{\"schematic\": {\"bus_aliases\": {\"ALI\": [\"TX\", \"RX\"]}}}");
}

/// Where labels, wires and pins meet.
fn meetings(dir: &Path) {
    let mut top = Page::new();
    let root = format!("/{}", top.id);
    for (i, at) in [(10.0, 5.0), (6.0, 8.0), (20.0, 5.0), (10.0, 15.0), (14.0, 15.0), (6.0, 18.0), (20.0, 15.0), (30.0, 5.0), (30.0, 9.0), (40.0, 5.0), (44.0, 5.0)].into_iter().enumerate() {
        r(&mut top, &format!("R{i}"), at, "", &root);
    }
    // A label where two wires cross; a crossing with a junction, and one with nothing.
    top.wire((14.0, 5.0), (20.0, 5.0)).wire((17.0, 2.0), (17.0, 8.0)).wire((10.0, 8.0), (17.0, 8.0)).label("label", "CROSS", (17.0, 5.0), 0);
    top.wire((18.0, 15.0), (20.0, 15.0)).wire((19.0, 12.0), (19.0, 18.0)).wire((10.0, 18.0), (19.0, 18.0));
    // Two wires of one line that lie over each other, and a label in the middle of a wire.
    top.wire((34.0, 5.0), (38.0, 5.0)).wire((36.0, 5.0), (40.0, 5.0)).label("label", "MID", (37.0, 5.0), 0);
    top.wire((34.0, 9.0), (36.0, 9.0)).label("label", "MID", (36.0, 9.0), 0);
    save(dir, &[("p", &top)], "{}");
}

/// A project, and the net KiCad 10 gives some of its pins.
type Case = (&'static str, fn(&Path), &'static [(&'static str, &'static str)]);

const CASES: [Case; 13] = [
    ("off the board", off_the_board, &[("R2.1", "Net-(R2-~-Pad1)"), ("R4.1", "Net-(R4-~-Pad1)"), ("R7.1", "Net-(R7-~-Pad1)"), ("R9.1", "Net-(A8-~-Pad2)"), ("R10.2", "/Off/X")]),
    ("several tops", several_tops, &[("R15.1", "/First/SIG"), ("R25.1", "/Second/SIG"), ("R17.1", "ALL"), ("R27.1", "ALL"), ("R31.1", "/First/Sub/X"), ("R42.2", "/Second/Sub/IN")]),
    ("variables", variables, &[("R1.1", "/SPI_CLK"), ("R2.1", "One_EN"), ("R10.1", "One_EN"), ("R3.1", "Two_EN"), ("R20.1", "Two_EN"), ("R11.1", "/One/One_L"), ("R21.1", "/Two/Two_L")]),
    ("variables of tops", variables_of_tops, &[("R150.1", "First_EN"), ("R250.1", "Second_EN"), ("R151.1", "P/First/G"), ("R152.1", "/First/First_L"), ("R252.1", "/Second/Second_L"), ("R102.1", "1ch_SG"), ("R202.1", "2ch_SG"), ("R155.1", "1_P"), ("R255.1", "2_P")]),
    ("variables of a sheet used twice", variables_twice, &[("R102.1", "7_G"), ("R202.1", "8_G"), ("R103.1", "Onech_G"), ("R203.1", "Twoch_G"), ("R182.2", "Onech_V"), ("R282.2", "Twoch_V"), ("R190.1", "/One/Onech_H"), ("R180.1", "/One/Onech_H"), ("R350.1", "Onech_DG"), ("R450.1", "Twoch_DG")]),
    ("variables of a sheet used once", variables_once, &[("R101.1", "${sheetname}_G"), ("R103.1", "Onech_G"), ("R109.1", "sub.kicad_sch_G")]),
    ("page numbers", page_numbers, &[("R100.1", "5_G"), ("R200.1", "3_G"), ("R300.1", "2_G")]),
    ("units", units, &[]),
    ("pins", pins, &[("U1.2", "Net-(U1A-~{RST}/A_B)"), ("U2.2", "unconnected-(U2A-~{RST}/A_B-Pad2)")]),
    ("supplies", supplies, &[("U1.1", "AAA"), ("U1.2", "ZZZ"), ("U2.1", "PZ"), ("U3.1", "ZY"), ("U4.1", "PM"), ("U5.1", "PM")]),
    ("names", names, &[]),
    ("buses", buses, &[]),
    ("meetings", meetings, &[]),
];

#[test]
fn small_sheets_have_the_nets_kicad_finds() {
    let mut wrong = String::new();
    let cli = kicad_cli();
    for (name, make, want) in CASES {
        let dir = temp_dir("case");
        make(&dir);
        let got = import_project(&dir.join("p.kicad_pro")).unwrap();
        let ours = our_nets(&got.project);
        for (at, net) in want {
            let (part, pin) = at.split_once('.').unwrap();
            let is = ours.iter().find(|n| n.1.contains(&(part.into(), pin.into()))).map_or("-", |n| n.0);
            if is != *net {
                wrong += &format!("{name}: {at} is on {is}, not {net}\n");
            }
        }
        let Some(cli) = &cli else {
            let _ = std::fs::remove_dir_all(&dir);
            continue;
        };
        let kicad = kicad_nets(cli, &dir.join("p.kicad_sch"), &dir.join("k.net"));
        let (pins, names) = apart(&kicad, &ours);
        println!("{name}: {} nets, {} groups differ, {} names differ", kicad.len(), pins.len(), names.len());
        got.warnings.iter().for_each(|w| println!("    warning: {w}"));
        pins.iter().chain(&names).for_each(|s| wrong += &format!("{name}: {s}\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Three fields of a sheet, each made of the next one three times.
#[test]
fn variables_in_a_circle_stop_growing() {
    let dir = temp_dir("circle");
    let (mut top, mut sub) = (Page::new(), Page::new());
    let circle = fields(&[("A", "${B}${B}${B}"), ("B", "${C}${C}${C}"), ("C", "${A}${A}${A}")]);
    let root = format!("/{}", top.id);
    let id = format!("{root}/{}", top.sheet("Sub", "sub.kicad_sch", (30.0, 10.0), &circle, &[]));
    texts(&mut sub, &[id], &["${A}_G", "${SHEETNAME}_G"]);
    save(&dir, &[("p", &top), ("sub", &sub)], "{}");
    let p = import_project(&dir.join("p.kicad_pro")).unwrap().project;
    std::fs::remove_dir_all(&dir).ok();
    let long = format!("{p:?}").len();
    assert!(long < 4_000_000, "{long}");
}
