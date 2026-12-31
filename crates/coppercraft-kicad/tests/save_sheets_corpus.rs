//! Edits of the sheets of real projects, saved back: KiCad finds the nets there that are here.

mod common;
#[path = "common/nets.rs"]
mod nets;
#[path = "common/upgraded.rs"]
mod upgraded;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::Project;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::sch::{Item, Kind, Label};
use nets::{apart, kicad_nets, our_nets};
use std::collections::BTreeSet;
use upgraded::{corpus, upgraded};

fn put(p: &mut Project, sheet: usize, kind: Kind) {
    let id = p.new_id();
    p.sheets[sheet].items.push(Item { id, origin: None, style: Default::default(), kind }.into());
}

/// Some of each edit on the sheet `k`.
fn edit(p: &mut Project, k: usize) {
    let step = pt(mm(2.54), mm(-2.54));
    let mut parts = 0;
    let mut copy = None;
    for i in &mut p.sheets[k].items {
        let Kind::Component(c) = &i.kind else { continue };
        parts += 1;
        // A thing of a sheet is copied only when it is changed.
        if parts > 4 {
            break;
        }
        if parts == 1 {
            copy = Some(c.clone());
        }
        let Kind::Component(c) = &mut i.kind else { continue };
        match parts {
            1 => c.placement.at = c.placement.at + step,
            2 => c.placement.rotation = (c.placement.rotation + 90.0) % 360.0,
            3 => c.params.iter_mut().filter(|q| q.name == "Value").for_each(|q| q.value.push_str(" x")),
            _ => c.placement.mirror = !c.placement.mirror,
        }
    }
    let first = |p: &Project, is: fn(&Kind) -> bool| p.sheets[k].items.iter().position(|i| is(&i.kind));
    if let Some(at) = first(p, |k| matches!(k, Kind::Wire { .. })) { p.sheets[k].items.remove(at); }
    if let Some(at) = first(p, |k| matches!(k, Kind::NetLabel(_))) { p.sheets[k].items.remove(at); }
    if let Some(at) = first(p, |k| matches!(k, Kind::NoErc { .. })) { p.sheets[k].items.remove(at); }
    if let Some(Kind::Port(q)) = first(p, |k| matches!(k, Kind::Port(_))).map(|at| &mut p.sheets[k].items[at].kind) { q.at = q.at + step }
    let at = pt(mm(25.4), mm(-25.4));
    put(p, k, Kind::Wire { points: vec![at, at + pt(mm(25.4), 0), at + pt(mm(25.4), mm(12.7))], style: Default::default() });
    put(p, k, Kind::NetLabel(Label { at, text: "ADDED_HERE".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
    if let Some(mut c) = copy {
        c.designator = format!("{}9{k}7", c.designator.trim_end_matches(|x: char| x.is_ascii_digit() || x == '?'));
        c.unique_id = format!("ADDED{k}");
        c.attrs.channels.clear();
        c.placement.at = at + pt(mm(25.4), mm(12.7));
        put(p, k, Kind::Component(c));
    }
}

#[test]
fn the_corpus_takes_edits_of_its_sheets() {
    let all = corpus();
    if all.is_empty() {
        coppercraft_skips::skip("the_corpus_takes_edits_of_its_sheets", "COPPERCRAFT_KICAD_CORPUS");
        return;
    }
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("the_corpus_takes_edits_of_its_sheets", "kicad-cli");
        return;
    };
    let (mut run, mut skipped, mut unread, mut sheets, mut failed) = (0, 0, 0, 0, vec![]);
    for (n, pro) in all.iter().enumerate() {
        let dir = temp_dir("save-corpus");
        let here = upgraded(&cli, pro, &dir.join("old"));
        if !here.with_extension("kicad_sch").exists() {
            skipped += 1;
            continue;
        }
        let Ok(got) = import_project(&here) else {
            unread += 1;
            failed.push(format!("{n}: not imported"));
            continue;
        };
        run += 1;
        let mut now = got.project.clone();
        (0..now.sheets.len()).for_each(|k| edit(&mut now, k));
        sheets += now.sheets.len();
        let new = dir.join("new").join(here.file_name().unwrap());
        match save_into(&now, &here, &got.read, new.parent().unwrap()) {
            Err(e) => failed.push(format!("{n}: refused: {}", if e.contains("the nets in the KiCad files") { "nets" } else { "other" })),
            Ok(s) => {
                if !s.unwritten.is_empty() {
                    let kinds: BTreeSet<&str> = s.unwritten.iter().map(|u| u.what.as_str()).collect();
                    failed.push(format!("{n}: {} unwritten: {kinds:?}", s.unwritten.len()));
                }
                let of = |pro: &std::path::Path, p: &Project| {
                    let (pins, names) = apart(&kicad_nets(&cli, &pro.with_extension("kicad_sch"), &dir.join("out.net")), &our_nets(p));
                    // KiCad names a net of parts with no number (`D?`) by its own ids.
                    [BTreeSet::from_iter(pins), names.into_iter().filter(|n| !n.contains('?')).collect()]
                };
                let (before, after) = (of(&here, &got.project), of(&new, &now));
                let more = [0, 1].map(|k| after[k].difference(&before[k]).count());
                if more != [0, 0] {
                    failed.push(format!("{n}: {} nets with other pins and {} with other names that were the same before", more[0], more[1]));
                }
            }
        }
        if std::env::var_os("COPPERCRAFT_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    println!("{run} projects run, {sheets} sheets edited, {skipped} skipped as they have no sheets, {unread} not imported, {} failures", failed.len());
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
