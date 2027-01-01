//! The alternate parts that variants fit. A line of the .PrjPcb names the library an alternate is
//! from, and `<project>.PrjPcbVariants` beside it, laid out as a SchLib, holds its symbol with its
//! parameters: Altium shows the alternate from there, as it has no library of ours to look in.

use super::fit::{Fit, Places};
use super::libs::{schlib, storage_name, stream};
use super::{BTreeSet, Rendered, Report, T};
use crate::prj::Prj;
use crate::variants::{field, number, without};
use crate::Error;
use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, RecordStream};
use coppercraft_model::Project;
use coppercraft_model::sch::Kind;
use coppercraft_parts::Part;
use std::path::{Path, PathBuf};

/// The file with the symbols of the alternates of the project file `prj`, if there is one.
pub fn beside(prj: &Path) -> Option<PathBuf> {
    let is = |p: &Path| p.file_stem() == prj.file_stem() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcbVariants"));
    std::fs::read_dir(super::super::folder_of(prj)).ok()?.flatten().map(|e| e.path()).find(|p| is(p) && p.is_file())
}

/// A line that fits an alternate, with the variant it is in.
struct Fitted<'a> {
    variant: &'a str,
    line: &'a str,
    /// Which line of the file it is, and where it ends.
    nth: usize,
    end: usize,
    /// The last line of the parameters that go with it, itself when there are none.
    last: usize,
}

impl<'a> Fitted<'a> {
    fn get(&self, name: &str) -> &'a str {
        field(self.line, name).unwrap_or_default().trim()
    }

    /// The variant, the part and its alternate.
    fn says(&self) -> [&'a str; 3] {
        let id = Some(self.get("UniqueId")).filter(|u| !u.is_empty());
        [self.variant, id.unwrap_or(self.get("Designator")), self.get("AlternatePart")]
    }
}

/// The lines of a project file that fit an alternate.
fn fitted(text: &str) -> Vec<Fitted<'_>> {
    let (mut variant, mut out, mut next) = ("", vec![], 0);
    for (nth, raw) in text.split_inclusive('\n').enumerate() {
        let l = raw.trim_end_matches(['\r', '\n']);
        let end = next + l.len();
        next += raw.len();
        let Some((key, line)) = l.split_once('=') else {
            variant = "";
            continue;
        };
        if number(key, "ParamVariation").or(number(key, "ParamDesignator")).is_some() {
            out.iter_mut().rev().take(1).filter(|f: &&mut Fitted| f.last + 1 == nth).for_each(|f| f.last = nth);
        } else if key == "Description" {
            variant = line;
        } else if number(key, "Variation").is_some() && field(line, "Kind") == Some("2") {
            out.push(Fitted { variant, line, nth, end, last: nth });
        }
    }
    out
}

/// Whether a project file fits an alternate part in a variant.
pub fn any(prj: &[u8]) -> bool {
    !fitted(&String::from_utf8_lossy(prj)).is_empty()
}

/// The footprint of the part `designator` itself.
fn footprint<'a>(p: &'a Project, designator: &str) -> Option<&'a str> {
    let placed = p.boards.iter().flat_map(|b| &b.components).find(|c| c.designator == designator).map(|c| c.footprint.name.as_str());
    let drawn = || p.sheets.iter().flat_map(|s| &s.items).find_map(|i| if let Kind::Component(c) = &i.kind { (c.designator == designator).then(|| c.footprints.first())? } else { None });
    placed.or_else(|| drawn().map(String::as_str))
}

/// Finish an export: `out` starts with the project file, written over `source` when that is given.
/// An alternate that is new in it and one of `parts` gets its library and its symbol. The others
/// have their name only, which a warning says. One whose pins would miss the wires, or that has none
/// for a pin of the part, is left out: Altium says nothing of it, and the nets would be others. The
/// file with the symbols goes along with the rest.
pub(in crate::writeback) fn finish(project: &Project, source: Option<&Path>, parts: &[Part], (files, report): &mut Rendered) -> Result<(), Error> {
    let mut taken: BTreeSet<String> = files.iter().map(|(f, _)| f.to_ascii_lowercase()).collect();
    let Some(((name, prj), docs)) = files.split_first_mut().filter(|(f, _)| super::super::ext(Path::new(&f.0)) == "prjpcb") else { return Ok(()) };
    if !any(prj) {
        return Ok(());
    }
    let old = source.and_then(beside);
    let to = match &old {
        Some(f) => crate::file_name(f),
        None => Path::new(name.as_str()).with_extension("PrjPcbVariants").to_string_lossy().into_owned(),
    };
    let err = |e: String| Error::Read { path: to.clone(), msg: e };
    let was = old.as_ref().map(|f| std::fs::read(f).map_err(|e| err(e.to_string()))).transpose()?;
    let before = source.and_then(|s| std::fs::read(s).ok()).unwrap_or_default();
    let before = String::from_utf8_lossy(&before);
    let before: BTreeSet<[&str; 3]> = fitted(&before).iter().map(Fitted::says).collect();
    // The name of no library the project has: its symbols are others.
    taken.extend(Prj::parse(&String::from_utf8_lossy(prj)).documents().iter().map(|d| crate::file_name(Path::new(&d.replace('\\', "/"))).to_ascii_lowercase()));
    let lib = super::file_for("", &project.name, ".SchLib", "Parts", &mut taken);
    // A pin of a library holds ASCII only, and a line cannot have a `|` in a field.
    let whole = |p: &&Part| !p.id.contains('|') && (1..=p.unit_count()).flat_map(|u| p.unit(u).pins).all(|q| q.name.is_ascii() && q.number.is_ascii());
    let (mut used, mut unknown, mut missed): (Vec<Part>, Vec<String>, Vec<String>) = (vec![], vec![], vec![]);
    let mut places = Places::new();
    // Only a file in UTF-8 is changed further: ours is, and Altium's is unless it is an old one.
    if let Ok(text) = std::str::from_utf8(prj) {
        let mut with = text.to_string();
        let new: Vec<Fitted> = fitted(text).into_iter().filter(|f| !before.contains(&f.says()) && field(f.line, "AltLibLink_DesignItemID").is_none()).collect();
        let mut fit = if new.is_empty() { Fit::default() } else { Fit::new(docs, was.as_deref()).map_err(|e| err(e.to_string()))? };
        let mut gone = BTreeSet::new();
        // From the last one up, so the places of those before it stay.
        for f in new.iter().rev() {
            let (designator, id) = (f.get("Designator"), f.get("AlternatePart"));
            let Some(p) = parts.iter().find(|p| p.id == id).filter(whole) else {
                unknown.push(format!("{designator} in {} ({id})", f.variant));
                continue;
            };
            if !fit.takes(f.get("UniqueId"), designator, p) {
                missed.push(format!("{designator} in {} ({id})", f.variant));
                // Its values go too: on the part itself they would be those of another.
                gone.extend(f.nth..=f.last);
                continue;
            }
            let same = if footprint(project, designator) == Some(p.footprint.name.as_str()) { "True" } else { "False" };
            let link = format!(
                "|AltLibLink_LibIdentifierKind=Library Full Path|AltLibLink_LibraryIdentifier={lib}|AltLibLink_SymbolReference= |AltLibLink_DesignItemID={id}|AltLibLink_UseLibraryName=True|AltLibLink_SourceLibraryName={lib}|AltLibLink_UseDBTableName=False|AltLibLink_DatabaseTableName= |AltLibLink_VaultGUID= |AltLibLink_ItemGUID= |AltLibLink_RevisionGUID= |AltLibLink_Footprint={}|AltLibLink_IsSameFootprint={same}",
                p.footprint.name.replace('|', " ")
            );
            with.insert_str(f.end, &link);
            if !used.iter().any(|q| q.id == p.id) {
                used.push(p.clone());
            }
        }
        if !gone.is_empty() {
            with = without(&with, &gone);
        }
        *prj = with.into_bytes();
        places = fit.places;
    }
    unknown.reverse();
    if !unknown.is_empty() {
        report.warnings.push(format!("{name}: the alternate part of {} is written by its name only, so Altium shows the original part there, which can be a different part from the one the variant names, with the value and order number of either. Before you order, choose the alternate again in Altium under Project > Variants", unknown.join(", ")));
    }
    missed.reverse();
    if !missed.is_empty() {
        report.warnings.push(format!("{name}: the alternate part of {} is left out, so the part itself is fitted there, with its own value and order number: Altium draws an alternate where the part is, and its pins would miss wires or leave some without one. Give the alternate a symbol with its pins in the same places as the part's, under the same numbers, or choose one in Altium under Project > Variants. The alternate is not in the Altium file, so check the parts list for that variant before you order, or go back to the original part here (project.variant.alternate with an empty `part`) and export again", missed.join(", ")));
    }
    let bytes = match (used.is_empty(), was) {
        (true, None) => return Ok(()),
        (true, Some(was)) => was,
        (false, was) => symbols(was, &used, &places, &lib, &to, report).map_err(|e| err(e.to_string()))?,
    };
    files.push((to.clone(), bytes));
    report.files = files.iter().map(|f| f.0.clone()).collect();
    Ok(())
}

/// The file `was` with the symbols of those of `parts` that it does not have, or a new one.
fn symbols(was: Option<Vec<u8>>, parts: &[Part], places: &Places, lib: &str, file: &str, report: &mut Report) -> coppercraft_altium::Result<Vec<u8>> {
    let read = |c: &Compound, path: &str| RecordStream::decode(c.stream(path).unwrap_or_default());
    let mut out = was.as_deref().map(Compound::from_bytes).transpose()?;
    let mut has = BTreeSet::new();
    if let Some(c) = &out {
        for s in c.streams.iter().filter(|s| s.path.ends_with("/Data")) {
            let r = RecordStream::decode(&s.data);
            has.extend(r.records.first().into_iter().flat_map(|r| ["LIBREFERENCE", "DESIGNITEMID"].map(|k| r.get_str(k))).flatten());
        }
    }
    let parts: Vec<Part> = parts.iter().filter(|p| !has.contains(&p.id)).cloned().collect();
    if let Some(was) = was.filter(|_| parts.is_empty()) {
        return Ok(was);
    }
    let mut new = Compound::from_bytes(&schlib(&parts, places, file, report)?)?;
    let fonts = out.as_ref().and_then(|c| read(c, "/FileHeader").records.first().map(|r| r.count("FONTIDCOUNT"))).unwrap_or(0);
    for s in new.streams.iter_mut().filter(|s| s.path.ends_with("/Data")) {
        let mut r = RecordStream::decode(&s.data);
        r.records.iter_mut().filter(|r| r.is_text()).for_each(|r| ours(r, lib, fonts));
        s.data = r.encode()?;
    }
    let Some(c) = &mut out else { return new.to_bytes() };
    let (mut head, more) = (read(c, "/FileHeader"), read(&new, "/FileHeader"));
    let mut keys = read(c, "/SectionKeys");
    let named = read(&new, "/SectionKeys");
    if let (Some(h), Some(m)) = (head.records.first_mut(), more.records.first()) {
        let mut count = h.count("COMPCOUNT");
        h.set("WEIGHT", (h.count("WEIGHT") + m.count("WEIGHT")).to_string());
        h.set("FONTIDCOUNT", (fonts + m.count("FONTIDCOUNT")).to_string());
        for k in 1..=m.count("FONTIDCOUNT") {
            for f in ["SIZE", "FONTNAME", "BOLD", "ITALIC", "UNDERLINE", "ROTATION"] {
                if let Some(v) = m.get(&format!("{f}{k}")) {
                    h.set(&format!("{f}{}", fonts + k), v.to_vec());
                }
            }
        }
        let mut taken: BTreeSet<String> = c.storages.iter().chain(c.streams.iter().map(|s| &s.path)).map(|p| p.trim_start_matches('/').split('/').next().unwrap_or_default().to_ascii_uppercase()).collect();
        for (i, p) in parts.iter().enumerate() {
            let there = named.records.first().and_then(|r| (0..r.count("KEYCOUNT")).find(|k| r.get_str(&format!("LIBREF{k}")).as_ref() == Some(&p.id)).and_then(|k| r.get_str(&format!("SECTIONKEY{k}")))).unwrap_or_else(|| p.id.clone());
            let Some(data) = new.stream(&format!("/{there}/Data")) else { continue };
            let storage = storage_name(&p.id, &mut taken);
            c.storages.push(format!("/{storage}"));
            c.streams.push(stream(format!("/{storage}/Data"), data.to_vec()));
            for f in ["LIBREF", "COMPDESCR", "PARTCOUNT"] {
                if let Some(v) = m.get(&format!("{f}{i}")) {
                    h.set(&format!("{f}{count}"), v.to_vec());
                }
            }
            count += 1;
            if storage != p.id {
                if keys.records.is_empty() {
                    keys.records.push(Record::new_text(vec![("KEYCOUNT".into(), b"0".to_vec())]));
                }
                let k = &mut keys.records[0];
                let n = k.count("KEYCOUNT");
                k.set("KEYCOUNT", (n + 1).to_string());
                k.set_text(&format!("LIBREF{n}"), &p.id);
                k.set_text(&format!("SECTIONKEY{n}"), &storage);
            }
        }
        h.set("COMPCOUNT", count.to_string());
    }
    for (path, r) in [("/FileHeader", head), ("/SectionKeys", keys)].into_iter().filter(|(_, r)| !r.records.is_empty()) {
        match c.stream_mut(path) {
            Some(s) => *s = r.encode()?,
            None => c.streams.push(stream(path.into(), r.encode()?)),
        }
    }
    c.to_bytes()
}

/// A record of a new library as this file has it: the symbol from the library `lib`, the ids as
/// Altium gives them there, and the fonts after the `fonts` that the file already has.
fn ours(r: &mut Record, lib: &str, fonts: i64) {
    let kind = r.kind();
    if kind == Some(T::Component) {
        r.set("LIBRARYPATH", "*");
        r.set_text("SOURCELIBRARYNAME", lib);
        r.set("SHEETPARTFILENAME", "*");
        r.set("TARGETFILENAME", "*");
    }
    if let Some(id) = r.get_str("UNIQUEID").filter(|_| matches!(kind, Some(T::Component | T::Parameter | T::Implementation))) {
        r.set_text("UNIQUEID", &format!("!___Global Document___!\\{id}"));
    }
    for k in super::added::font_keys(r) {
        r.set(&k, (r.count(&k) + fonts).to_string());
    }
}
