//! The project options that choose which of a net's names it gets, by Altium's names for them.

use crate::{Strength, fold};
use coppercraft_model::sch::Kind;
use coppercraft_model::{Param, Project};
use std::collections::HashSet;

/// The parameter for Append Sheet Numbers to Local Nets.
pub const NUMBERS_PARAM: &str = "AppendSheetNumberToLocalNets";
/// The parameter for Power Port Names Take Priority.
pub const POWER_PARAM: &str = "PowerPortNamesTakePriority";
/// The parameter for Higher Level Names Take Priority.
pub const HIGHER_PARAM: &str = "NameNetsHierarchically";

/// Every option here, each off until the project sets it.
pub const NAMING_PARAMS: [&str; 3] = [NUMBERS_PARAM, POWER_PARAM, HIGHER_PARAM];

/// Whether the naming option `name` is on: `1`, as Altium writes it, or a word for yes.
pub fn naming_option(params: &[Param], name: &str) -> bool {
    coppercraft_model::param(params, name).is_some_and(|v| ["1", "true", "yes", "on"].iter().any(|y| v.trim().eq_ignore_ascii_case(y)))
}

/// Whether a project parameter is the net scope, one of these options or the format of channel
/// names, not one of the user's own.
pub fn is_net_option(name: &str) -> bool {
    NAMING_PARAMS.iter().chain([&crate::SCOPE_PARAM, &crate::channel_names::FORMAT_PARAM]).any(|p| p.eq_ignore_ascii_case(name))
}

/// `name` with its sheet's number: before `_P` or `_N`, and after `+` or `-`, as on Altium's boards.
pub(crate) fn numbered(name: &str, number: &str) -> String {
    crate::channels::before_side(name, &format!("_{number}"), &["_P", "_N"])
}

/// One name on a net: how strong it is, its text and the sheet it is on.
pub(crate) type Name<'a> = (Strength, &'a str, usize);

/// How this project picks a net's name.
pub(crate) struct Naming {
    power: bool,
    higher: bool,
    pub numbers: bool,
    /// How many sheet symbols are above each sheet.
    depth: Vec<usize>,
    /// Labels, by sheet, that never take a sheet number: the members of a labelled bus, and the
    /// signals of a harness that a port takes off the sheet.
    pub whole: HashSet<(usize, String)>,
}

impl Naming {
    pub fn new(project: &Project) -> Naming {
        let on = |name| naming_option(&project.params, name);
        let mut depth = vec![0; project.sheets.len()];
        let below: Vec<(usize, usize)> = project.sheets.iter().enumerate().flat_map(|(si, s)| s.items.iter().filter_map(move |i| if let Kind::SheetSymbol(ss) = &i.kind { crate::child_sheet(project, ss).filter(|c| *c != si).map(|c| (si, c)) } else { None })).collect();
        // As many rounds as there are sheets settles any tree, and ends on sheets that hold each other.
        for _ in 0..depth.len() {
            let was = depth.clone();
            below.iter().for_each(|&(up, down)| depth[down] = depth[down].max(was[up] + 1).min(was.len()));
            if depth == was {
                break;
            }
        }
        Naming { power: on(POWER_PARAM), higher: on(HIGHER_PARAM), numbers: on(NUMBERS_PARAM) && crate::effective_scope(project) != crate::NetScope::Global, depth, whole: HashSet::new() }
    }

    /// Best name first. A higher sheet only counts between names of one kind: a label below beats a
    /// sheet entry above it.
    pub fn sort(&self, names: &mut [Name]) {
        let level = |x: &Name| if self.higher { self.depth[x.2] } else { 0 };
        let power = |x: &Name| self.power && x.0 == Strength::Power;
        names.sort_by(|a, b| power(b).cmp(&power(a)).then(b.0.cmp(&a.0)).then(level(a).cmp(&level(b))).then(a.1.cmp(b.1)).then(a.2.cmp(&b.2)));
    }

    /// The number of the sheet a net stays on, when the project adds it to the net's name.
    ///
    /// The boards of public Altium projects say which nets those are: the label that names the net
    /// is on the highest sheet the net reaches, and nothing takes the net off that sheet but the
    /// sheet entries below it.
    pub fn number<'p>(&self, project: &'p Project, best: &Name, names: &[Name]) -> Option<&'p str> {
        if !self.numbers || best.0 != Strength::Label {
            return None;
        }
        let home = names.iter().filter(|x| x.0 == Strength::Label && x.1 == best.1).map(|x| x.2).min_by_key(|&s| (self.depth[s], s))?;
        let stays = |x: &Name| if x.2 == home { matches!(x.0, Strength::Label | Strength::Entry) && !self.whole.contains(&(home, fold(x.1))) } else { x.0 != Strength::Power && self.depth[x.2] > self.depth[home] };
        // `*` is what Altium's sheets hold until they are numbered.
        let number = coppercraft_model::param(&project.sheets[home].params, "SheetNumber").map(str::trim).filter(|n| !n.is_empty() && *n != "*")?;
        names.iter().all(stays).then_some(number)
    }
}
