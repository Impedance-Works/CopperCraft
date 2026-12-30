//! What a save could not write: the fixed names of its kinds, and the list told by kind.

use coppercraft_model::{pcb, sch};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Something of the design that is not in the KiCad files after a save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwritten {
    pub file: String,
    /// What it is, in one of a fixed set of sentences: with no name or number in it.
    pub kind: &'static str,
    /// The KiCad object it is, or is a piece of. Empty for what is no object, such as a setting.
    pub id: String,
    pub object: String,
    pub what: String,
}

/// The entries of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub kind: &'static str,
    /// How many KiCad objects, or other things, it is.
    pub count: usize,
    /// The files they are in.
    pub files: Vec<String>,
    /// Some of them by name, at most three.
    pub examples: Vec<String>,
}

/// These by their kind, the most frequent first. The pieces of one KiCad object count once.
pub fn grouped(all: &[Unwritten]) -> Vec<Group> {
    let mut out: Vec<(Group, BTreeSet<&str>)> = vec![];
    let (mut at, mut seen) = (HashMap::new(), HashSet::new());
    for u in all {
        if !u.id.is_empty() && !seen.insert((u.kind, &u.file, &u.id)) {
            continue;
        }
        let i = *at.entry(u.kind).or_insert(out.len());
        if i == out.len() {
            out.push((Group { kind: u.kind, count: 0, files: vec![], examples: vec![] }, BTreeSet::new()));
        }
        let (g, files) = &mut out[i];
        g.count += 1;
        files.insert(&u.file);
        if g.examples.len() < 3 && !g.examples.contains(&u.object) {
            g.examples.push(u.object.clone());
        }
    }
    let mut out: Vec<Group> = out.into_iter().map(|(g, files)| Group { files: files.into_iter().map(String::from).collect(), ..g }).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.count));
    out
}

pub(super) const PARTLY: &str = "Only some of an object is in the KiCad file";
pub(super) const PIECE: &str = "A piece of an object was deleted here, and KiCad still has the whole object";
pub(super) const REPEATED: &str = "A change to an object that shares its id and shape with another is not written to the KiCad file: give the objects separate ids in KiCad, then import the project again and make the change, or export the design as new KiCad files";
pub(super) const NO_NET: &str = "Copper drawn in a part has no net in KiCad";
pub(super) const DAMAGED: &str = "The save changed something in the KiCad file that you did not change";
pub(super) const SHAPE: &str = "The board shape is not the same in the KiCad file";
pub(super) const ORDER: &str = "Polygons are poured in another order in the KiCad file";
pub(super) const UNIONS: &str = "The unions are not the same as the groups in the KiCad file";
pub(super) const KEEPOUTS: &str = "Keepouts do not keep out the same things in the KiCad file";
pub(super) const UNUSED: &str = "Unused pad shapes are not removed from the same pads in the KiCad file";
pub(super) const BOARD_LEFT: &str = "A board was deleted here and is still in the KiCad files";
pub(super) const BOARD_NEW: &str = "A board that was added here is not in the KiCad files";
pub(super) const ONE_FILE: &str = "A change on one sheet is also on another sheet, as KiCad has one file for both";
pub(super) const SHEET: &str = "The settings of a sheet are not written to the KiCad file";
pub(super) const SHEET_SHUT: &str = "A sheet that no sheet symbol opens is not in the KiCad files";
pub(super) const SHEET_LEFT: &str = "A sheet was deleted here and is still in the KiCad files";
pub(super) const NET: &str = "A net has another name in the KiCad files";
pub(super) const FITTED: &str = "Whether a part is fitted is not the same in the KiCad file";
pub(super) const VARIANT: &str = "A changed variant is not written to the KiCad files";
pub(super) const DESIGNATOR: &str = "A part has another designator or unit in the KiCad file";

pub(super) const RULE: &str = "A design rule is not in the KiCad files as it is here";
pub(super) const RULE_LEFT: &str = "The KiCad files have a design rule that is not here";
pub(super) const RULE_LOST: &str = "What a design rule of another name said in KiCad is not in the new one";
pub(super) const PAD_RULE: &str = "A rule made of what pads say was changed here, and the pads in KiCad still say the same";
pub(super) const STALE_RULE: &str = "A custom rule names a copper layer that is another one or none in KiCad now";
pub(super) const UNSAYABLE: &str = "KiCad's custom rules cannot hold the new name of a net class";
pub(super) const CLASS: &str = "A net class is not in the KiCad files as it is here";
pub(super) const CLASS_LEFT: &str = "The KiCad files have a net class that is not here";
pub(super) const CLASS_LOST: &str = "What a net class of another name said in KiCad is not in the new one";
pub(super) const STACK: &str = "The layer stack or finish is not the same in the KiCad file";
pub(super) const NO_PLACE: &str = "A name or a limit has no place in KiCad's files";
pub(super) const PLANE: &str = "A plane layer has no copper in KiCad until a zone is drawn on it";

/// The kind of a setting that is another one in the file, by whether it was changed here.
pub(super) fn setting(changed: bool) -> &'static str {
    if changed { "A changed setting is not written to the KiCad files" } else { "A setting that you did not change is not the same in the KiCad file" }
}

/// The kinds for one sort of object.
pub(super) struct Kinds {
    pub missing: &'static str,
    pub other: &'static str,
    pub left: &'static str,
}

macro_rules! kinds {
    ($what:literal) => {
        Kinds { missing: concat!($what, " is not in the KiCad file"), other: concat!($what, " is not the same in the KiCad file"), left: concat!($what, " was deleted here and is still in the KiCad file") }
    };
}

pub(super) const PART: Kinds = kinds!("A part");

pub(super) fn on_board(k: &pcb::Kind) -> Kinds {
    use pcb::Kind;
    match k {
        Kind::Track { .. } => kinds!("A track"),
        Kind::Arc { .. } => kinds!("An arc"),
        Kind::Via(_) => kinds!("A via"),
        Kind::Pad(_) => kinds!("A pad"),
        Kind::Fill { .. } => kinds!("A fill"),
        Kind::Region { kind: pcb::RegionKind::BoardCutout, .. } => kinds!("An opening in the board"),
        Kind::Region { .. } => kinds!("A region"),
        Kind::Text(_) => kinds!("A text"),
        Kind::Pour(_) => kinds!("A polygon"),
        Kind::Dimension(_) => kinds!("A dimension"),
    }
}

pub(super) fn on_sheet(k: &sch::Kind) -> Kinds {
    use sch::Kind;
    match k {
        Kind::Component(_) => PART,
        Kind::Wire { .. } => kinds!("A wire"),
        Kind::Bus { .. } => kinds!("A bus"),
        Kind::BusEntry { .. } => kinds!("A bus entry"),
        Kind::Junction { .. } => kinds!("A junction"),
        Kind::NetLabel(_) => kinds!("A net label"),
        Kind::PowerPort(_) => kinds!("A power port"),
        Kind::Port(_) => kinds!("A port"),
        Kind::SheetSymbol(_) => kinds!("A sheet symbol"),
        Kind::NoErc { .. } => kinds!("A No ERC mark"),
        Kind::Text(_) | Kind::TextFrame(_) => kinds!("A text"),
        Kind::Shape(_) => kinds!("A drawn shape"),
        Kind::HarnessConnector(_) | Kind::SignalHarness { .. } => kinds!("A harness"),
        Kind::ParameterSet(_) => kinds!("A parameter set"),
        Kind::CompileMask { .. } => kinds!("A compile mask"),
        Kind::Blanket(_) => kinds!("A blanket"),
        Kind::Image(_) => kinds!("A picture"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_of_one_object_count_once_and_the_most_frequent_is_first() {
        let one = |file: &str, kind, id: &str, object: &str| Unwritten { file: file.into(), kind, id: id.into(), object: object.into(), what: format!("said of {object}") };
        let all = [
            one("a", SHAPE, "", "board shape"),
            one("a", PIECE, "x", "U1: pad 1"),
            one("a", PIECE, "x", "U1: region"),
            one("b", PIECE, "x", "U1: pad 1"),
            one("a", setting(true), "", "board rules"),
            one("a", setting(true), "", "project grid"),
            one("a", setting(true), "", "board stack"),
            one("a", setting(true), "", "board classes"),
        ];
        let said: Vec<_> = grouped(&all).into_iter().map(|g| (g.kind, g.count, g.files.join(" "), g.examples.join(", "))).collect();
        assert_eq!(said, [
            (setting(true), 4, "a".into(), "board rules, project grid, board stack".into()),
            (PIECE, 2, "a b".into(), "U1: pad 1".into()),
            (SHAPE, 1, "a".into(), "board shape".to_string()),
        ]);
        assert!(grouped(&[]).is_empty());
    }
}
