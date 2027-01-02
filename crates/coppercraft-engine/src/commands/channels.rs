//! Multi-channel designs: which board part is which channel's part, and pin references to parts
//! drawn once but used several times (R1 on the sheet; R1.1, R1.2 on the board).

use crate::{Error, Session};
use coppercraft_connect::channel_names::is_channel_name;
use coppercraft_connect::channels::{self, linked_item};
use coppercraft_model::{Id, Project, pcb, sch};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

/// A part the board should have, with the name its channel gives it.
pub(super) struct Want {
    pub part: sch::Component,
    /// Where it belongs on the board: its drawn sheet, then the channel.
    pub block: (usize, usize),
    /// The designator on the sheet: R1 for R1.2.
    pub drawn: String,
    /// Whether its sheet is there more than once.
    pub channel: bool,
    /// See [`channels::Design::link`].
    pub link: String,
}

/// Every part of the compiled design once, by sheet, channel and designator.
pub(super) fn wanted(design: &channels::Design) -> Vec<Want> {
    let mut out: Vec<Want> = vec![];
    let mut seen = HashSet::new();
    for (si, (sheet, inst)) in design.project.sheets.iter().zip(&design.instances).enumerate() {
        for item in &sheet.items {
            let sch::Kind::Component(c) = &item.kind else { continue };
            if seen.insert(c.designator.clone()) {
                let drawn = design.drawn.get(&c.designator).unwrap_or(&c.designator).clone();
                out.push(Want { part: c.clone(), block: (inst.sheet, si), drawn, channel: !inst.suffix.is_empty(), link: design.link(si, item.id) });
            }
        }
    }
    out.sort_by_cached_key(|w| (w.block, coppercraft_model::designator_key(&w.part.designator)));
    out
}

/// The project without the parts Altium's sheets hold but never numbered, such as spares in a
/// corner, and how many there are. Its board was made without them. Refused for any other part
/// with no number, which the board needs to have one.
pub(super) fn numbered(project: &Project, board: usize) -> Result<(Cow<'_, Project>, usize), Error> {
    let bare = |i: &sch::Item| matches!(&i.kind, sch::Kind::Component(c) if c.designator.ends_with('?'));
    let there = coppercraft_connect::top::only(Cow::Borrowed(project));
    let components = || project.boards.get(board).into_iter().flat_map(|b| &b.components);
    let altium = |o: &Option<coppercraft_model::Origin>| o.as_ref().is_some_and(coppercraft_model::Origin::is_altium);
    let from_altium = components().any(|c| altium(&c.origin));
    // One that the board has lost its number since.
    let linked: HashSet<Id> = components().filter_map(|c| c.part.rsplit('/').next()?.parse().ok().map(Id)).collect();
    let uids: HashSet<&str> = components().filter_map(|c| c.unique_id.rsplit('\\').next()).filter(|u| !u.is_empty()).collect();
    let spare_part = |i: &sch::Item, c: &sch::Component| from_altium && altium(&i.origin) && !linked.contains(&i.id) && !uids.contains(c.unique_id.as_str());
    let new: Vec<&str> = there.sheets.iter().flat_map(|s| &s.items).filter(|i| bare(i)).filter_map(|i| if let sch::Kind::Component(c) = &i.kind { (!spare_part(i, c)).then_some(c.designator.as_str()) } else { None }).collect();
    if !new.is_empty() {
        return Err(Error::Refused(format!("annotate first: {} not numbered", new.join(", "))));
    }
    let spare = there.sheets.iter().flat_map(|s| &s.items).filter(|i| bare(i)).count();
    if spare == 0 {
        return Ok((Cow::Borrowed(project), 0));
    }
    let mut p = project.clone();
    p.sheets.iter_mut().filter(|s| s.items.iter().any(|i| bare(i))).for_each(|s| s.items.retain(|i| !bare(i)));
    Ok((Cow::Owned(p), spare))
}

/// The pins (designator, number) of parts on the board that no pad there is for.
pub(super) fn pins_without_pads<'a>(board: &pcb::Board, parts: &'a [sch::Component]) -> HashSet<(&'a str, &'a str)> {
    let mut pins: HashMap<&str, HashSet<&str>> = HashMap::new();
    for part in parts {
        pins.entry(&part.designator).or_default().extend(part.symbol.pins.iter().map(|p| p.number.as_str()));
    }
    board.components.iter().filter_map(|c| pins.get_key_value(c.designator.as_str()).map(|own| (c, own))).flat_map(|(c, (&designator, pins))| {
        let with_pad: HashSet<&str> = c.footprint.pins_of_pads(pins.iter().copied()).into_values().collect();
        pins.iter().filter(move |p| !with_pad.contains(**p)).map(move |p| (designator, *p)).collect::<Vec<_>>()
    }).collect()
}

/// The part as a board gets it: a comment that names a parameter (`=Value`) as the text it shows,
/// which is what Altium's boards hold. One that leads nowhere is left out, so the board keeps its
/// own, and comes back beside the part. `*` is what Altium's sheets hold for no comment.
pub(super) fn with_shown_comment(part: &sch::Component) -> (sch::Component, Option<String>) {
    use coppercraft_model::params::{comment, reference_name};
    let mut out = part.clone();
    out.params.retain(|p| !p.name.eq_ignore_ascii_case("Comment") || p.value != "*");
    let Some(k) = out.params.iter().position(|p| p.name.eq_ignore_ascii_case("Comment") && reference_name(&p.value).is_some()) else { return (out, None) };
    match comment(part).filter(|c| c != "*" && reference_name(c).is_none()) {
        Some(shown) => out.params[k].value = shown,
        None => {
            let lost = out.params.remove(k).value;
            return (out, Some(lost));
        }
    }
    (out, None)
}

/// Refuse a design in which two parts have one designator and unit: the board can have only one
/// footprint of that name, and it would get the nets of both.
pub(super) fn distinct(design: &channels::Design) -> Result<(), Error> {
    let mut first: HashMap<(&str, u32), (usize, &sch::Component)> = HashMap::new();
    for (sheet, inst) in design.project.sheets.iter().zip(&design.instances) {
        for item in &sheet.items {
            let sch::Kind::Component(c) = &item.kind else { continue };
            if c.designator.is_empty() { continue }
            let Some((si, other)) = first.insert((c.designator.as_str(), c.part), (inst.sheet, c)) else { continue };
            let on = |i: usize, c: &sch::Component| format!("{} on sheet {}", if c.lib_ref.is_empty() { "one" } else { &c.lib_ref }, design.project.sheets.get(i).map_or("?", |s| s.name.as_str()));
            let d = &c.designator;
            let unit = if c.part_count > 1 { format!(" unit {}", c.part) } else { String::new() };
            return Err(Error::Refused(format!("two parts are called {d}{unit}: {} and {}. The board can have only one {d}: run sch.tools.annotation.reset_duplicate_schematic_designators {{}}, which leaves the name to the first and makes the other unnumbered, then sch.tools.annotate {{}}; or name one yourself with sch.set_param {{\"sheet\": {}, \"id\": {}, \"name\": \"Designator\", \"value\": ...}}", on(si, other), on(inst.sheet, c), inst.sheet, item.id.0)));
        }
    }
    Ok(())
}

/// A link without the channel numbers, which `Repeat(X, 1, 2)` renamed to plain `X` loses.
fn symbols_of(link: &str) -> String {
    let Some((path, item)) = link.rsplit_once('/') else { return link.to_string() };
    format!("{}/{item}", path.split('/').map(|s| s.rsplit_once(':').filter(|x| x.0 != "channel").map_or(s, |x| x.0)).collect::<Vec<_>>().join("/"))
}

/// Give the board's parts the names and links of the channels they belong to, before parts are
/// added and removed. A part is found by its link, by the schematic part it was put there for
/// (`keys`, so one renamed on the sheet is renamed where it stands), then by designator; a part of
/// a sheet that was used once becomes its first channel's, and the other way round, keeping its
/// place. Returns the renames, and the parts of channels that are gone (another part may have their name now).
pub(super) fn follow(b: &mut pcb::Board, wanted: &[Want], keys: &BTreeMap<String, String>) -> (Vec<(String, String)>, Vec<Id>) {
    // The usual board: every part has the name of the schematic part it is.
    let named = |c: &pcb::Component| c.part.is_empty() || keys.get(&c.designator) == Some(&c.part);
    if !wanted.iter().any(|w| w.channel) && b.components.iter().all(|c| linked_item(&c.unique_id).is_none() && named(c)) {
        return Default::default();
    }
    let mut is: Vec<Option<usize>> = vec![None; b.components.len()]; // the wanted part each one is
    let mut has = vec![false; wanted.len()];
    let mut claim = |rule: &dyn Fn(&pcb::Component, &Want) -> bool| {
        for (w, want) in wanted.iter().enumerate() {
            if !has[w] && let Some(k) = (0..is.len()).find(|&k| is[k].is_none() && rule(&b.components[k], want)) {
                (is[k], has[w]) = (Some(w), true);
            }
        }
    };
    claim(&|c, w| c.unique_id == w.link);
    let is_part = |c: &pcb::Component, w: &Want| !c.part.is_empty() && keys.get(&w.part.designator) == Some(&c.part);
    // A board part that shares its schematic part with another (a connector for a module that is
    // one part on the sheet) is left where and as it is; only the part of its very name is claimed.
    let mut part_counts: HashMap<&str, usize> = HashMap::new();
    for c in b.components.iter().filter(|c| !c.part.is_empty()) {
        *part_counts.entry(c.part.as_str()).or_default() += 1;
    }
    let panel_parts: HashSet<&str> = b.components.iter().filter(|c| !c.part.is_empty() && coppercraft_model::panel::base_designator(&c.designator).is_some()).map(|c| c.part.as_str()).collect();
    let extra_linked: HashSet<Id> = b.components.iter()
        .filter(|c| !c.part.is_empty() && part_counts.get(c.part.as_str()).copied().unwrap_or(0) > 1 && !panel_parts.contains(c.part.as_str()))
        .map(|c| c.id).collect();
    claim(&|c, w| is_part(c, w) && c.designator == w.part.designator);
    claim(&|c, w| is_part(c, w) && !extra_linked.contains(&c.id));
    claim(&|c, w| c.designator == w.part.designator);
    claim(&|c, w| linked_item(&c.unique_id).is_some() && symbols_of(&c.unique_id) == symbols_of(&w.link));
    claim(&|c, w| w.channel && c.designator == w.drawn && linked_item(&c.unique_id).is_none());
    // Names that go to a part called something else now: a part left with one of them gives it up.
    let taken: HashSet<String> = is.iter().enumerate().filter_map(|(k, w)| Some(&wanted[(*w)?].part.designator).filter(|d| **d != b.components[k].designator).cloned()).collect();
    let (mut renames, mut gone) = (vec![], vec![]);
    for (k, w) in is.iter().enumerate() {
        let c = &b.components[k];
        let linked = linked_item(&c.unique_id).is_some();
        match w.map(|w| &wanted[w]) {
            Some(w) => {
                let link = if w.channel { w.link.clone() } else if linked { String::new() } else { c.unique_id.clone() };
                if c.designator != w.part.designator {
                    renames.push((c.designator.clone(), w.part.designator.clone()));
                    super::edit2::rename(&mut b.components[k], w.part.designator.clone());
                }
                if b.components[k].unique_id != link {
                    b.components[k].unique_id = link;
                }
            }
            // Its name went to a channel's part, or to a part renamed to it.
            None if linked || wanted.iter().any(|w| w.channel && w.part.designator == c.designator) || taken.contains(&c.designator) => gone.push(c.id),
            None => {}
        }
    }
    (renames, gone)
}

/// The unique ids of the parts as drawn, by item; the compiled design has links in their place.
pub(super) fn sheet_ids(p: &Project) -> BTreeMap<Id, String> {
    p.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| match &i.kind {
        sch::Kind::Component(c) if !c.unique_id.is_empty() => Some((i.id, c.unique_id.clone())),
        _ => None,
    }).collect()
}

/// Refuse an update that would remove placed parts which look like channels of a drawn part, and
/// put new ones beside the board: Altium names them its own way (R1A, R1_CH1), so [`follow`]
/// (which runs first) finds no match. They are known by the unique id of the part on the sheet,
/// (`ids`, see [`sheet_ids`]) or by name when no channel of that part is on the board.
pub(super) fn known(b: &pcb::Board, wanted: &[Want], gone: &[Id], ids: &BTreeMap<Id, String>) -> Result<(), Error> {
    let have: HashSet<&str> = b.components.iter().filter(|c| !gone.contains(&c.id)).map(|c| c.designator.as_str()).collect();
    let missing: Vec<&Want> = wanted.iter().filter(|w| w.channel && !have.contains(w.part.designator.as_str())).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let names: HashSet<&str> = wanted.iter().map(|w| w.part.designator.as_str()).collect();
    let placed: HashSet<&str> = wanted.iter().filter(|w| w.channel && have.contains(w.part.designator.as_str())).map(|w| w.drawn.as_str()).collect();
    let is = |c: &pcb::Component, w: &Want| {
        let by_id = linked_item(&w.link).and_then(|i| ids.get(&i)).is_some_and(|id| c.unique_id.rsplit(['\\', '/']).next() == Some(id.as_str()));
        let after = c.designator.strip_prefix(w.drawn.as_str()).is_some_and(|r| !r.starts_with(|x: char| x.is_ascii_digit()));
        let before = c.designator.strip_suffix(w.drawn.as_str()).is_some_and(|r| r.ends_with(|x: char| !x.is_alphanumeric()));
        by_id || (!placed.contains(w.drawn.as_str()) && (after || before))
    };
    let mut found: Vec<(&str, &Want)> = b.components.iter().filter(|c| !gone.contains(&c.id) && !names.contains(c.designator.as_str()) && linked_item(&c.unique_id).is_none())
        .filter_map(|c| missing.iter().find(|w| is(c, w)).map(|w| (c.designator.as_str(), *w))).collect();
    found.sort_by_cached_key(|(d, _)| coppercraft_model::designator_key(d));
    let Some((first, want)) = found.first() else { return Ok(()) };
    let mut list = found.iter().take(12).map(|(d, _)| *d).collect::<Vec<_>>().join(", ");
    if found.len() > 12 { list += &format!(" and {} more", found.len() - 12) }
    let (d, one) = (&want.part.designator, found.len() == 1);
    Err(Error::Refused(format!("{list} on the board {} of a repeated sheet with names other than the ones CopperCraft gives channels (such as {d}), so the update would remove {} and add new parts beside the board. Tie each one to its channel first, for example pcb.component_link.set {{\"component\": \"{first}\", \"schematic\": \"{d}\"}} if {first} is that channel (pcb.component_links lists the names), or delete {} from the board if you do want new ones",
        if one { "looks like a part" } else { "look like parts" }, if one { "it" } else { "them" }, if one { "it" } else { "them" })))
}

/// The drawn part `designator` means on the sheets: itself, or R1 for the channel name R1.2.
pub(super) fn drawn(p: &Project, designator: &str) -> String {
    if p.sch_components().any(|(_, c)| c.designator == designator) {
        return designator.to_string();
    }
    channels::expand(p).drawn_names().remove(designator).unwrap_or_else(|| designator.to_string())
}

/// Why there is no component `designator` in the schematic, naming its channels or drawn part.
pub(super) fn no_component(p: &Project, designator: &str, or: &str) -> Error {
    let names = channels::names(p, designator);
    let d = drawn(p, designator);
    Error::Refused(if names.iter().any(|n| n != designator) {
        format!("{designator} is on a sheet used {} times, so it is {}: name one of those", names.len(), names.join(", "))
    } else if d != designator {
        format!("{designator} is one channel of {d}, which is drawn once for all of them: change {d}")
    } else {
        or.to_string()
    })
}

/// The board part of a pad reference such as "R1.2", or "R1.2.1" for pad 1 of channel part R1.2.
pub(crate) fn part_index(b: &pcb::Board, designator: &str, pad: &str) -> Result<usize, Error> {
    let at = |d: &str| b.components.iter().position(|c| c.designator == d);
    if let Some(i) = at(designator) {
        return Ok(i);
    }
    let whole = format!("{designator}.{pad}");
    // R1.2, or R1B where the project names channels so.
    let is = |c: &pcb::Component| c.designator.strip_prefix(designator).is_some_and(|r| r.starts_with('.') || linked_item(&c.unique_id).is_some() && !r.starts_with(|x: char| x.is_ascii_digit()));
    let channels: Vec<&str> = b.components.iter().filter(|c| is(c)).map(|c| c.designator.as_str()).collect();
    Err(Error::Refused(if at(&whole).is_some() {
        format!("{whole} is a part (one channel of {designator}), not a pad: write {whole}.1 for its pad 1")
    } else if let Some(first) = channels.first() {
        format!("{designator} is on the board once for each channel ({}): write {first}.{pad} for pad {pad} of {first}", channels.join(", "))
    } else {
        format!("no component {designator} on the board (update the PCB first)")
    }))
}

/// Refuse to go on when a repeated sheet symbol makes no sense.
pub(super) fn sound(design: &channels::Design) -> Result<(), Error> {
    match design.issues.first() {
        Some(i) => Err(Error::Refused(format!("{}: {}", i.message, i.fix))),
        None => Ok(()),
    }
}

/// What a change of `from` to `to` on the board means for the drawn part, or why it means nothing.
/// `None` when the board only needs Update PCB.
pub(super) fn drawn_rename(p: &Project, names: &BTreeMap<String, String>, from: &str, to: &str) -> Option<Result<(String, String), String>> {
    let Some(d) = names.get(from) else { return Some(Ok((from.into(), to.into()))) };
    // R1, or R1.3 for what is now R1.2: the number is the channel's, which Update PCB brings in line.
    if is_channel_name(p, d, to) {
        return None;
    }
    Some(match from.strip_prefix(d.as_str()).and_then(|channel| to.strip_suffix(channel)).filter(|t| !t.is_empty()) {
        Some(t) => Ok((d.clone(), t.to_string())),
        None => Err(format!("{from} is called {to} on the board, but one channel of {d} cannot have a name of its own: rename {d} on the sheet, then run Update PCB")),
    })
}

/// [`drawn_rename`] for a list: one rename for each drawn part, and the reasons for the rest.
pub(super) fn drawn_renames(s: &Session, pairs: Vec<(String, String)>) -> (Vec<(String, String)>, Vec<String>) {
    let names = channels::expand(&s.project).drawn_names();
    let (mut out, mut why): (Vec<(String, String)>, Vec<String>) = (vec![], vec![]);
    for (from, to) in pairs {
        match drawn_rename(&s.project, &names, &from, &to) {
            None => {}
            Some(Err(e)) => why.push(e),
            Some(Ok(pair)) => match out.iter().find(|p| p.0 == pair.0) {
                Some(p) if p.1 != pair.1 => why.push(format!("the channels of {} have different names on the board ({} and {}), so only {} is taken", p.0, p.1, pair.1, p.1)),
                Some(_) => {}
                None => out.push(pair),
            },
        }
    }
    (out, why)
}
