//! Where the sheets are used, as KiCad's paths, and what their parts are called there.

use crate::project::VARIANT;
use crate::sexpr::Doc;
use coppercraft_connect::channels::expand;
use coppercraft_connect::variants::{resolve, view};
use coppercraft_model::sch::{Item, Kind};
use coppercraft_model::{Id, Project, Variant};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) use super::part::Named;
use crate::save::board::Key;

/// One use of a sheet.
pub(super) struct Use {
    pub sheet: usize,
    /// Its sheet in the expanded design.
    pub at: usize,
    /// The ids of the root sheet and the sheet symbols down to here: `/ROOT/SHEET`.
    pub path: String,
    /// The designator and unit of each part, by its KiCad object.
    pub parts: HashMap<Key, (String, u32)>,
}

/// The id of a sheet file.
pub(super) fn root_id(text: &str) -> String {
    Doc::parse(text).ok().and_then(|d| d.root().value("uuid").map(|v| v.into_owned())).unwrap_or_default()
}

/// Every use of the sheets of `p` that KiCad can have. `id` is the KiCad object of a thing, and `root` the id
/// that of a top sheet.
pub(super) fn uses(p: &Project, id: &dyn Fn(&Item) -> Option<Key>, root: &dyn Fn(usize) -> Option<String>) -> Vec<Use> {
    let design = expand(p);
    let symbols: HashMap<Id, (usize, &Item)> = p.sheets.iter().enumerate().flat_map(|(k, s)| s.items.iter().filter(|i| matches!(i.kind, Kind::SheetSymbol(_))).map(move |i| (i.id, (k, &**i)))).collect();
    let mut out = vec![];
    for (at, (sheet, i)) in design.project.sheets.iter().zip(&design.instances).enumerate() {
        // A channel of a Repeat has no sheet symbol of its own, so its step is no id.
        let steps: Option<Vec<(usize, &Item)>> = i.path.split('/').filter(|s| !s.is_empty()).map(|s| symbols.get(&Id(s.parse().ok()?)).copied()).collect();
        let Some(steps) = steps else { continue };
        let Some(top) = root(steps.first().map_or(i.sheet, |s| s.0)) else { continue };
        let Some(ids) = steps.iter().map(|s| Some(id(s.1)?.0)).collect::<Option<Vec<_>>>() else { continue };
        let path = std::iter::once(top).chain(ids).fold(String::new(), |p, id| format!("{p}/{id}"));
        let parts = sheet.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some((id(i)?, (c.designator.clone(), c.part.max(1)))) } else { None }).collect();
        out.push(Use { sheet: i.sheet, at, path, parts });
    }
    out
}

/// The variant `name` of `p` by designator.
pub(super) fn variant(p: &Project, name: &str) -> Option<Variant> {
    // Just imported, it has names for parts.
    let mut known = Project { variants: p.variants.clone(), sheets: p.sheets.clone(), boards: p.boards.clone(), ..Project::default() };
    resolve(&mut known, &BTreeMap::new());
    view(&known, Some(name), None)
}

/// The designators that KiCad is told not to fit.
pub(super) fn off(p: &Project) -> HashSet<String> {
    variant(p, VARIANT).map(|v| v.not_fitted.into_iter().collect()).unwrap_or_default()
}

/// The highest number that follows `lead` in the texts.
pub(super) fn highest<'t>(texts: impl Iterator<Item = &'t str>, lead: &str) -> u32 {
    let number = |t: &str| t.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok());
    texts.flat_map(|t| t.match_indices(lead).filter_map(move |(i, m)| number(&t[i + m.len()..])).collect::<Vec<u32>>()).max().unwrap_or(0)
}
