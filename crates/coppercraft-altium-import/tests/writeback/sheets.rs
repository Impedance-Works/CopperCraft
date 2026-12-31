//! SchDoc write-back on the corpus: parts turned and mirrored, objects added and deleted,
//! sheet symbols edited. Each checks only the edited records change and the file reads back
//! as the edited sheet.
use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_altium_import::writeback::{Report, render};
use coppercraft_model::geom::pt;
use coppercraft_model::sch::{Kind as S, Shape, Sheet};
use std::path::PathBuf;

pub(super) fn read(bytes: &[u8]) -> SchDoc {
    SchDoc::from_compound(Compound::from_bytes(bytes).unwrap()).unwrap()
}

pub(super) struct Corpus {
    pub prj: PathBuf,
    pub imp: coppercraft_altium_import::Imported,
    /// Each sheet's path relative to the project folder.
    pub rel: Vec<String>,
}

pub(super) fn corpus() -> Option<Corpus> {
    let prj = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next()?;
    let imp = coppercraft_altium_import::import(&prj).unwrap();
    let (files, _) = render(&imp.project, &prj).unwrap();
    let rel = imp.project.sheets.iter().map(|s| files.iter().map(|(f, _)| f.clone()).find(|f| f.rsplit('/').next() == Some(s.file.as_str())).unwrap()).collect();
    Some(Corpus { prj, imp, rel })
}

impl Corpus {
    pub fn original(&self, si: usize) -> SchDoc {
        read(&std::fs::read(self.prj.parent().unwrap().join(&self.rel[si])).unwrap())
    }
    /// Export; every file but sheet `si` must come back byte for byte.
    pub fn export(&self, si: usize) -> (Report, SchDoc) {
        let (files, r) = render(&self.imp.project, &self.prj).unwrap();
        assert!(r.warnings.is_empty(), "{} warnings", r.warnings.len());
        let mut out = None;
        for (f, bytes) in files {
            if f == self.rel[si] {
                out = Some(read(&bytes));
            } else {
                assert!(std::fs::read(self.prj.parent().unwrap().join(&f)).unwrap() == bytes, "a file that was not edited changed");
            }
        }
        (r, out.unwrap())
    }
    pub fn reimport(&self, doc: &SchDoc, si: usize) -> Sheet {
        let mut scratch = coppercraft_model::Project::new(&self.imp.project.name);
        scratch.params.clone_from(&self.imp.project.params);
        coppercraft_altium_import::sheet(&mut scratch, doc, &self.imp.project.sheets[si].file, &mut vec![])
    }
}

/// Record `i` and every record it owns.
pub(super) fn owned(objs: &[Record], i: usize) -> Vec<usize> {
    let mut out = vec![i];
    let mut k = 0;
    while k < out.len() {
        let o = out[k];
        out.extend(objs.iter().enumerate().filter(|(_, r)| r.owner_index() == Some(o)).map(|(j, _)| j));
        k += 1;
    }
    out
}

fn round(a: f64) -> f64 {
    (a.rem_euclid(360.0) * 1e6).round() / 1e6 % 360.0
}

/// An item as compared after a round trip: arcs run counter-clockwise, new parts' unique ids
/// are their own.
fn canon(k: &S) -> S {
    let mut k = k.clone();
    if let S::Component(c) = &mut k {
        c.unique_id.clear();
        for s in &mut c.symbol.shapes {
            if let Shape::Arc { arc, .. } = s {
                if arc.sweep < 0.0 {
                    (arc.start, arc.sweep) = (arc.start + arc.sweep, -arc.sweep);
                }
                arc.start = round(arc.start);
                arc.sweep = (arc.sweep * 1e6).round() / 1e6;
            }
        }
    }
    k
}

/// Whether two items are the same after a round trip: everything alike, and positions on the
/// same step of an Altium file (2.54 nm, which no whole number of nanometres can hold).
fn same(a: &S, b: &S) -> bool {
    let (a, b) = (format!("{:#?}", canon(a)), format!("{:#?}", canon(b)));
    let step = |l: &str| l.trim().strip_prefix("x: ").or(l.trim().strip_prefix("y: ")).and_then(|v| v.trim_end_matches(',').parse().ok()).map(coppercraft_altium::pcb::nm_to_units);
    a.lines().count() == b.lines().count() && a.lines().zip(b.lines()).all(|(a, b)| a == b || step(a).is_some_and(|s| Some(s) == step(b)))
}

fn origin(sh: &Sheet, i: usize) -> usize {
    sh.items[i].origin.as_ref().unwrap().index as usize
}

/// The first part on any sheet whose records are all text and none of them a `not`.
/// The sheet is one that `fits`.
fn plain_part(c: &Corpus, fits: impl Fn(&Sheet) -> bool, not: &[T]) -> Option<(usize, usize, Vec<usize>)> {
    for (si, sh) in c.imp.project.sheets.iter().enumerate().filter(|(_, sh)| fits(sh)) {
        let doc = c.original(si);
        let objs = doc.objects();
        for (i, it) in sh.items.iter().enumerate() {
            if let (S::Component(_), Some(o)) = (&it.kind, &it.origin)
                && o.stream == "FileHeader"
            {
                let tree = owned(objs, o.index as usize);
                if tree.iter().all(|&k| objs[k].is_text() && objs[k].kind().is_none_or(|t| !not.contains(&t))) && tree.iter().any(|&k| objs[k].kind() == Some(T::Pin)) {
                    return Some((si, i, tree));
                }
            }
        }
    }
    None
}

#[test]
fn corpus_part_turned_and_mirrored_round_trips() {
    for mirror in [false, true] {
        let Some(mut c) = corpus() else {
            coppercraft_skips::skip("corpus_part_turned_and_mirrored_round_trips", "COPPERCRAFT_CORPUS");
            return;
        };
        // A frame's text is read as hanging from the top of its box as it stands on the sheet, so
        // after a turn it hangs from another side of the same box.
        let (si, i, tree) = plain_part(&c, |_| true, &[T::EllipticalArc, T::TextFrame, T::Note]).expect("a part with text records");
        if let S::Component(p) = &mut c.imp.project.sheets[si].items[i].kind {
            p.placement.rotation = (p.placement.rotation + 90.0).rem_euclid(360.0);
            p.placement.mirror ^= mirror;
            p.placement.at = p.placement.at + pt(2_540_000, 0);
        }
        let (r, back) = c.export(si);
        let orig = c.original(si);
        assert_eq!(orig.objects().len(), back.objects().len());
        let differ: Vec<usize> = (0..orig.objects().len()).filter(|&k| orig.objects()[k] != back.objects()[k]).collect();
        assert!(differ.iter().all(|k| tree.contains(k)), "only the part's records change");
        assert!(differ.contains(&origin(&c.imp.project.sheets[si], i)));
        assert_eq!(r.changed.get("FileHeader"), Some(&differ.len()));
        let again = c.reimport(&back, si);
        let edited = &c.imp.project.sheets[si];
        assert_eq!(again.items.len(), edited.items.len());
        for (a, b) in again.items.iter().zip(&edited.items) {
            assert!(a.origin == b.origin && same(&a.kind, &b.kind), "re-imported sheet matches the edit (mirror {mirror})");
        }
        println!("part turned{}: {} of {} part records changed, re-import matches", if mirror { " and mirrored" } else { "" }, differ.len(), tree.len());
    }
}

#[test]
fn corpus_objects_added_and_deleted_round_trip() {
    let Some(mut c) = corpus() else {
        coppercraft_skips::skip("corpus_objects_added_and_deleted_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let has = |sh: &Sheet, n: usize, f: fn(&S) -> bool| sh.items.iter().filter(|it| it.origin.is_some() && f(&it.kind)).count() >= n;
    let Some((si, part, tree)) = plain_part(&c, |sh| has(sh, 1, |k| matches!(k, S::NetLabel(_))) && has(sh, 2, |k| matches!(k, S::Wire { .. })), &[T::EllipticalArc]) else {
        coppercraft_skips::skip("corpus_objects_added_and_deleted_round_trip", "a corpus sheet with a plain part, a net label and two wires");
        return;
    };
    let sh = &c.imp.project.sheets[si];
    let find = |f: &dyn Fn(&S) -> bool, skip: Option<usize>| sh.items.iter().enumerate().position(|(k, it)| Some(k) != skip && it.origin.is_some() && f(&it.kind));
    let label = find(&|k: &S| matches!(k, S::NetLabel(_)), None).expect("a net label");
    let wire = find(&|k: &S| matches!(k, S::Wire { .. }), None).expect("a wire");
    let gone_wire = find(&|k: &S| matches!(k, S::Wire { .. }), Some(wire)).expect("two wires");
    let gone_part = find(&|k: &S| matches!(k, S::Component(_)), Some(part));
    let orig = c.original(si);
    let mut del = owned(orig.objects(), origin(sh, gone_wire));
    if let Some(g) = gone_part {
        del.extend(owned(orig.objects(), origin(sh, g)));
    }
    del.sort_unstable();
    assert!(del.iter().all(|k| !tree.contains(k)));
    // Copies of a part, a wire and a net label, moved clear and renamed.
    let d = pt(2_540_000 * 4, 2_540_000 * 2);
    let mut new = vec![];
    for (k, i) in [part, wire, label].into_iter().enumerate() {
        let mut it = sh.items[i].clone();
        it.origin = None;
        match &mut it.kind {
            S::Component(p) => {
                p.placement.at = p.placement.at + d;
                p.designator.push_str("NEW");
                // As Paste does: a copy is a part of its own.
                p.unique_id.clear();
            }
            S::Wire { points, .. } => points.iter_mut().for_each(|q| *q = *q + d),
            S::NetLabel(l) => {
                l.at = l.at + d;
                l.text = format!("NEWNET{k}");
            }
            _ => unreachable!(),
        }
        new.push(it);
    }
    let sh = &mut c.imp.project.sheets[si];
    let mut drop: Vec<usize> = vec![gone_wire];
    drop.extend(gone_part);
    drop.sort_unstable();
    for &k in drop.iter().rev() {
        sh.items.remove(k);
    }
    sh.items.extend(new);
    let (r, back) = c.export(si);
    assert_eq!(r.deleted.get("FileHeader"), Some(&del.len()));
    assert_eq!(r.added.get("FileHeader"), Some(&(tree.len() + 2)));
    assert_eq!(back.objects().len(), orig.objects().len() - del.len() + tree.len() + 2);
    if let Some(w) = back.header.records[0].get_i64("WEIGHT") {
        assert_eq!(w as usize, back.objects().len(), "the header counts the objects");
    }
    // Kept records are the originals apart from their renumbered owner.
    let kept: Vec<usize> = (0..orig.objects().len()).filter(|k| !del.contains(k)).collect();
    let renumber = |o: usize| o - del.iter().filter(|&&g| g < o).count();
    let mut moved_owner = 0;
    for (n, &k) in kept.iter().enumerate() {
        let (a, b) = (&orig.objects()[k], &back.objects()[n]);
        assert_eq!(a.owner_index().map(renumber), b.owner_index());
        if a != b {
            let mut a = a.clone();
            a.set("OWNERINDEX", b.owner_index().unwrap().to_string());
            assert!(a == *b, "a kept record changed beyond its owner index");
            moved_owner += 1;
        }
    }
    assert_eq!(r.changed.get("FileHeader").copied().unwrap_or(0), moved_owner);
    // New records have unique ids of their own.
    // Some originals repeat an id themselves.
    let repeats = |d: &SchDoc, among: &dyn Fn(usize) -> bool| {
        let ids: Vec<String> = d.objects().iter().enumerate().filter(|(k, _)| among(*k)).filter_map(|(_, r)| r.get_str("UNIQUEID")).collect();
        ids.len() - ids.iter().collect::<std::collections::BTreeSet<_>>().len()
    };
    assert_eq!(repeats(&back, &|_| true), repeats(&orig, &|k| !del.contains(&k)), "new unique ids are unique");
    // Read back, the sheet holds what the edited one does.
    let again = c.reimport(&back, si);
    let edited = &c.imp.project.sheets[si];
    assert_eq!(again.items.len(), edited.items.len());
    let mut left: Vec<&S> = again.items.iter().map(|i| &i.kind).collect();
    for it in &edited.items {
        let at = left.iter().position(|x| std::mem::discriminant(*x) == std::mem::discriminant(&it.kind) && same(x, &it.kind)).expect("every edited object reads back");
        left.swap_remove(at);
    }
    println!("sheet add/delete: {} records added, {} deleted, {} owner indices renumbered, re-import matches", tree.len() + 2, del.len(), moved_owner);
}

#[test]
fn corpus_sheet_symbol_edits_round_trip() {
    let Some(mut c) = corpus() else {
        coppercraft_skips::skip("corpus_sheet_symbol_edits_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let Some((si, i)) = c.imp.project.sheets.iter().enumerate().find_map(|(si, sh)| {
        sh.items.iter().position(|it| it.origin.is_some() && matches!(&it.kind, S::SheetSymbol(s) if !s.entries.is_empty())).map(|i| (si, i))
    }) else {
        coppercraft_skips::skip("corpus_sheet_symbol_edits_round_trip", "a corpus sheet symbol with entries");
        return;
    };
    let tree = owned(c.original(si).objects(), origin(&c.imp.project.sheets[si], i));
    if let S::SheetSymbol(s) = &mut c.imp.project.sheets[si].items[i].kind {
        s.at = s.at + pt(2_540_000, -2_540_000);
        s.size = s.size + pt(2_540_000, 0);
        s.name.push('X');
        s.entries[0].offset += 1_270_000;
        s.entries[0].name.push('X');
    }
    let (r, back) = c.export(si);
    let orig = c.original(si);
    let differ: Vec<usize> = (0..orig.objects().len()).filter(|&k| orig.objects()[k] != back.objects()[k]).collect();
    assert!(differ.iter().all(|k| tree.contains(k)), "only the symbol's records change");
    assert_eq!(r.changed.get("FileHeader"), Some(&differ.len()));
    let again = c.reimport(&back, si);
    for (a, b) in again.items.iter().zip(&c.imp.project.sheets[si].items) {
        assert!(a.kind == b.kind, "re-imported sheet matches the edit");
    }
    println!("sheet symbol edit: {} of {} records changed, re-import matches", differ.len(), tree.len());
}
