//! The design as KiCad names things. The import command embeds the STEP models it can read and
//! names the others by less than KiCad's path, so that the design holds nobody's folders. Neither
//! is an edit: each is given its KiCad path back before the design is compared with the files.

use super::compare::{said, stays};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Component, Footprint, Item, Kind};
use coppercraft_model::{Model, Project};
use std::borrow::Cow;
use std::collections::HashMap;

/// Whether the import command can have left `now` of the KiCad path `raw`: the file's name alone,
/// or the same model in KiCad's own current folder.
fn imported_path(raw: &str, now: &str) -> bool {
    if raw.rsplit(['/', '\\', ':']).next() == Some(now) {
        return true;
    }
    let tail = now.strip_prefix("${KICAD").and_then(|r| r.split_once("_3DMODEL_DIR}/"));
    tail.is_some_and(|(_, tail)| raw.replace('\\', "/").ends_with(tail))
}

fn files(f: &Footprint) -> impl Iterator<Item = &str> {
    f.bodies.iter().filter(|b| !b.file.is_empty()).map(|b| b.file.as_str())
}

/// The bodies of `c` with their KiCad paths, where those differ from what it holds. `embedded` has
/// the path of each embedded model, and `twin` is the part as KiCad has it.
fn part(c: &Component, twin: Option<&Component>, embedded: &HashMap<u64, &str>) -> Vec<(usize, String)> {
    let raw: Vec<&str> = twin.map_or_else(Vec::new, |t| files(&t.footprint).collect());
    let path = |i: usize| {
        let b = &c.footprint.bodies[i];
        if let Some(id) = b.model {
            return b.file.is_empty().then(|| embedded.get(&id.0).map(|p| p.to_string())).flatten();
        }
        if b.file.is_empty() || raw.contains(&b.file.as_str()) {
            return None;
        }
        let mut like: Vec<&str> = raw.iter().copied().filter(|r| imported_path(r, &b.file)).collect();
        like.dedup();
        match like[..] {
            [one] => Some(one.to_string()),
            _ => None,
        }
    };
    (0..c.footprint.bodies.len()).filter_map(|i| Some((i, path(i)?))).collect()
}

/// The place in `twin` of each field text of `c` that is another only as the words are longer or shorter
/// there: KiCad keeps the middle or the end of a text where it is.
fn fields(c: &Component, twin: &Component) -> Vec<(usize, Point)> {
    let place = |(i, it): (usize, &Item)| {
        let words = said(c, it)?;
        let there = twin.footprint.items.iter().find(|t| t.origin.is_some() && t.origin == it.origin)?;
        let (Kind::Text(a), Kind::Text(b), Some(had)) = (&it.kind, &there.kind, said(twin, there)) else { return None };
        (a.at != b.at && a.angle == b.angle && words != had && stays(&it.kind, &there.kind, [words, had], 2.0)).then_some((i, b.at))
    };
    c.footprint.items.iter().enumerate().filter_map(place).collect()
}

/// `now` with what the import command itself did to it taken back, as far as `was`, the files as
/// they are read, can tell: models get their KiCad paths again, and the link to the files goes.
pub(super) fn design<'a>(now: &'a Project, was: &Project) -> Cow<'a, Project> {
    let parts = || was.boards.iter().flat_map(|b| &b.components);
    let tags: HashMap<String, &str> = parts().flat_map(|c| files(&c.footprint)).map(|p| (Model::kicad_tag(p), p)).collect();
    let embedded: HashMap<u64, &str> = now.models.iter().filter_map(|m| Some((m.id.0, *tags.get(m.kicad.as_ref()?)?))).collect();
    let mut out = Cow::Borrowed(now);
    for (bi, board) in now.boards.iter().enumerate() {
        for (ci, c) in board.components.iter().enumerate() {
            let twin = parts().find(|t| t.origin.is_some() && t.origin == c.origin);
            for (i, path) in part(c, twin.map(|t| &**t), &embedded) {
                let body = &mut out.to_mut().boards[bi].components[ci].footprint.bodies[i];
                (body.model, body.file) = (None, path);
            }
            for (i, at) in twin.map_or_else(Vec::new, |t| fields(c, t)) {
                if let Kind::Text(t) = &mut out.to_mut().boards[bi].components[ci].footprint.items[i].kind { t.at = at }
            }
        }
    }
    // Where the files are is not in them, so the link is no edit either.
    if out.kicad != was.kicad {
        out.to_mut().kicad.clone_from(&was.kicad);
    }
    out
}
