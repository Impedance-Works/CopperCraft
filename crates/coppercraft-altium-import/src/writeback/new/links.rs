//! Which schematic part each board part is. Altium keeps it on the board as the unique ids of the
//! sheet symbols that lead to the part's sheet and the part's own: `\SYMBOL\SYMBOL\PART`. Each unit
//! of a part has its own id: the symbols are those of the first unit's sheet and the last id is that
//! of the last unit placed, as on every board from Altium that was looked at. A design that does not
//! follow its sheet symbols has none in its paths: `\PART`.

use super::{BTreeMap, BTreeSet, Report, altium_id};
use coppercraft_connect::{channels, top, variants};
use coppercraft_model::pcb::{Board, Component};
use coppercraft_model::sch::{Component as Part, Kind, Sheet, Symbol};
use coppercraft_model::{Id, Project};

/// What the sheets written so far called their parts and sheet symbols, and what the next one needs
/// from the others.
#[derive(Default)]
pub(super) struct Links {
    /// The unique id and library reference (empty for a sheet symbol) each item was written with.
    pub items: BTreeMap<Id, (String, String)>,
    /// The harness types the ports and sheet entries of the sheet being written carry, by item and
    /// entry.
    pub carried: BTreeMap<(usize, usize), String>,
    /// Unique ids that are in use, on any sheet.
    pub ids: BTreeSet<String>,
    /// The drawing of each unit on the sheets, by [`unit_key`] and unit. Altium keeps every unit's
    /// pins under each placed one.
    units: BTreeMap<(UnitKey, u32), Symbol>,
    /// Parts with a unit that is drawn on no sheet.
    undrawn: BTreeSet<String>,
}

/// A part's designator (or none, for any part like it), library reference and unit count.
type UnitKey = (String, String, u32);

fn unit_key(c: &Part, designator: &str) -> UnitKey {
    (designator.into(), c.lib_ref.clone(), c.part_count)
}

/// The ids the parts of `sheet` have from Altium, which no new object may get.
pub(super) fn native_ids(sheet: &Sheet) -> impl Iterator<Item = String> {
    sheet.items.iter().filter_map(|it| match &it.kind {
        Kind::Component(c) if !c.unique_id.is_empty() => Some(altium_id(&c.unique_id)),
        _ => None,
    })
}

impl Links {
    pub fn of(project: &Project) -> Links {
        let mut links = Links::default();
        links.draw_units(project);
        links.ids = project.sheets.iter().flat_map(|s| native_ids(s)).collect();
        links
    }

    /// Learn the drawing of every unit on the sheets.
    pub fn draw_units(&mut self, project: &Project) {
        for it in project.sheets.iter().flat_map(|s| &s.items) {
            let Kind::Component(c) = &it.kind else { continue };
            if c.part_count > 1 {
                self.units.entry((unit_key(c, &c.designator), c.part.max(1))).or_insert_with(|| c.symbol.clone());
                if !c.lib_ref.is_empty() {
                    self.units.entry((unit_key(c, ""), c.part.max(1))).or_insert_with(|| c.symbol.clone());
                }
            }
        }
    }

    /// The units of `c` besides the placed one, as drawn elsewhere in the design: by the same part,
    /// else by one from the same library part. Pins that every unit shares are left out, since the
    /// placed unit has them.
    pub fn other_units(&mut self, c: &Part) -> Vec<(u32, Symbol)> {
        let mut out = vec![];
        for u in (1..=c.part_count).filter(|&u| u != c.part.max(1) && !c.symbol.pins.iter().any(|p| p.part == u)) {
            let Some(s) = [c.designator.as_str(), ""].iter().find_map(|d| self.units.get(&(unit_key(c, d), u))) else {
                self.undrawn.insert(c.designator.clone());
                continue;
            };
            let mut s = s.clone();
            s.pins.retain(|p| p.part == u || p.part == 0 && !c.symbol.pins.iter().any(|q| q.part == 0 && q.number == p.number));
            out.push((u, s));
        }
        out
    }

    pub fn unit_warning(&self, file: &str) -> Option<String> {
        let names: Vec<String> = self.undrawn.iter().cloned().collect();
        (!names.is_empty()).then(|| format!("{file}: {} written without the pins of the units that are on no sheet: place the missing units on a sheet and export again", are(&names)))
    }
}

/// The Altium id paths of the parts of a project, by the ids its sheets were written with.
pub(super) struct Paths<'a> {
    links: &'a Links,
    index: variants::Index,
    /// Whether the sheet symbols are in the paths.
    symbols: bool,
}

impl<'a> Paths<'a> {
    pub fn new(project: &Project, links: &'a Links) -> Paths<'a> {
        Paths { links, index: variants::Index::new(&channels::parts(project)), symbols: top::follows_symbols(project) }
    }

    /// The id path and library reference of the part with key `key` (`12/40:3/17`). `was` is the
    /// path it had: when that names one of the part's units, that unit stays the one named.
    pub fn of(&self, key: &str, was: &str) -> Option<(String, &'a str)> {
        let item = |key: &str| self.links.items.get(&Id(key.rsplit('/').next()?.parse().ok()?));
        let id = |key: &str| item(key).map(|i| i.0.as_str()).filter(|u| !u.is_empty());
        let (first, units) = (self.index.part_of(key), self.index.units_of(key));
        let was = was.split('@').next().and_then(|p| p.rsplit_once('\\')).map(|p| p.1);
        let kept = units.iter().find(|u| was.is_some() && id(u) == was);
        let unit = id(kept.or(units.last()).map_or(first, String::as_str))?;
        let step = |s: &str| channels::id_step(s, |id| self.links.items.get(&id).map(|i| i.0.as_str()));
        // The channels of a repeated sheet are only told apart by their symbols.
        let above = match first.rsplit_once('/').filter(|_| self.symbols || self.index.entry_key(first) == first) {
            Some((symbols, _)) => symbols.split('/').map(step).collect::<Option<String>>()?,
            None => String::new(),
        };
        Some((format!("{above}\\{unit}"), &item(first)?.1))
    }
}

/// `board` with each part's unique id the path of its schematic part as the sheets were written,
/// and the library reference of each part by its id. A part that is on no sheet keeps the path it
/// was imported with.
pub(super) fn follow(project: &Project, links: &Links, board: &Board, file: &str, report: &mut Report) -> (Board, BTreeMap<Id, String>) {
    let (mut b, design) = (board.clone(), channels::parts(project));
    let paths = Paths { links, index: variants::Index::new(&design), symbols: top::follows_symbols(project) };
    // An alternate part that a variant fits has the variant's name after its path.
    let alternate = |c: &Component| c.unique_id.split_once('@').filter(|(path, _)| path.starts_with('\\')).map(|(path, v)| (path.to_string(), format!("@{v}")));
    for c in &mut b.components {
        if let Some((path, _)) = alternate(c) {
            c.unique_id = path;
        }
        if paths.index.name_of(&c.part).is_none() {
            c.part.clear();
        }
    }
    channels::key_board(&design, &mut b);
    let (mut refs, mut lost) = (BTreeMap::new(), vec![]);
    let mut uses: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (c, was) in b.components.iter_mut().zip(&board.components) {
        // A part under a compile mask is on a sheet too, and only its key says so.
        let key = if c.part.is_empty() { &was.part } else { &c.part };
        c.unique_id = match paths.of(key, &was.unique_id) {
            Some((path, lib_ref)) => {
                refs.insert(was.id, lib_ref.to_string());
                let path = path + &alternate(was).map(|a| a.1).unwrap_or_default();
                uses.entry(path.clone()).or_default().push(was.designator.clone());
                path
            }
            None => {
                if !project.sheets.is_empty() && !(was.part.is_empty() && was.unique_id.is_empty()) {
                    lost.push(was.designator.clone());
                }
                if was.unique_id.starts_with('\\') { was.unique_id.clone() } else { String::new() }
            }
        };
    }
    if !lost.is_empty() {
        report.warnings.push(format!("{file}: {} no longer on any sheet, so Altium will find no schematic part for {}: run Update PCB (pcb.update_from_schematic) first, or pair them in Altium under Project > Component Links", are(&lost), if lost.len() == 1 { "it" } else { "them" }));
    }
    let same: Vec<String> = uses.into_values().filter(|d| d.len() > 1).flatten().collect();
    if !same.is_empty() {
        report.warnings.push(format!("{file}: {} written with the id of the same schematic part as another board part, because a repeated key gives them one: check them in Altium under Project > Component Links", are(&same)));
    }
    (b, refs)
}

/// `R1, R2 are`, with the first ten named.
fn are(names: &[String]) -> String {
    let more = if names.len() > 10 { format!(" and {} more", names.len() - 10) } else { String::new() };
    format!("{}{more} {}", names[..names.len().min(10)].join(", "), if names.len() == 1 { "is" } else { "are" })
}
