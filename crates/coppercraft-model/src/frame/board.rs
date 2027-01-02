//! What board text shows: the `{Name}` values of a board or panel, filled in the way a title
//! block's are ([`Fields`]). Every view and output takes its board through [`crate::panel`],
//! which calls [`Fields::fill_board`], so they all show the same words.

use super::Fields;
use crate::geom::{Coord, Point, Rect, pt, to_mm};
use crate::pcb::{Board, Item, Kind, Layer, Text};
use crate::{Project, panel};

/// The names board text can show, in the groups a list offers them in. The project's parameters
/// come after them ([`Fields::board_names`]).
pub const BOARD_VALUES: &[(&str, &[&str])] = &[
    ("Project", &["Board", "Rev", "Date", "Fab"]),
    ("Panel", &["PanelX", "PanelY", "Columns", "Rows", "Copies", "Strip", "Separation"]),
    ("Spacing", &["GapX", "GapY", "StepX", "StepY"]),
    ("One board", &["BoardX", "BoardY", "Layers", "Thickness"]),
];

/// A length as board text shows it: `124 mm`, two decimals at most.
fn length(v: Coord) -> String {
    let s = format!("{:.2}", to_mm(v));
    format!("{} mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// `2026-12-24` as `24 DEC 2026`; anything else as it is.
fn day(iso: &str) -> String {
    const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    let mut p = iso.splitn(3, '-');
    let part = |s: Option<&str>| s.and_then(|s| s.parse::<usize>().ok());
    match (part(p.next()), part(p.next()), part(p.next())) {
        (Some(y), Some(m @ 1..=12), Some(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => iso.to_string(),
    }
}

/// The `{Name}`s in `text`: where each starts and ends, braces included, and its name. A name
/// starts with a letter; `${Name}` is KiCad's own and is left alone.
pub fn names(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let (mut out, mut from) = (vec![], 0);
    while let Some(open) = text[from..].find('{').map(|i| i + from) {
        from = open + 1;
        let Some(end) = text[from..].find(['{', '}']).map(|i| i + from).filter(|i| text.as_bytes()[*i] == b'}') else { continue };
        let name = &text[from..end];
        if name.trim_start().starts_with(char::is_alphabetic) && !text[..open].ends_with('$') {
            out.push((open..end + 1, name));
        }
    }
    out
}

/// The nominal board thickness: `1.6 mm` for a stack that adds up to 1.57.
fn thickness(b: &Board) -> String {
    let t = b.thickness();
    if t <= 0 { String::new() } else { length(if t < 500_000 { t } else { (t + 50_000) / 100_000 * 100_000 }) }
}

/// How the copies on a panel come apart, read from what is on it.
fn separation(b: &Board) -> &'static str {
    if b.arrays.is_empty() {
        return "";
    }
    let bite = |i: &Item| panel::is_auto(i) && matches!(&i.kind, Kind::Pad(p) if p.name.is_empty() && p.hole.is_some());
    if b.items.iter().any(|i| matches!(&i.kind, Kind::Track { layer, .. } if *layer == Layer::VSCORE)) {
        "V-score"
    } else if b.items.iter().any(|i| bite(i)) {
        "Mouse bites"
    } else if b.cutouts.is_empty() {
        ""
    } else {
        "Tabs"
    }
}

impl Fields {
    /// What text on board `bi` of `project` can show. On a panel "the board" is the one it holds
    /// copies of; a plain board is a panel of one, with no gaps and no strips. A project
    /// parameter named as one of these stands behind it, but for the revision and the date, which
    /// a parameter sets as it does in a title block.
    pub fn of_board(project: &Project, bi: usize) -> Fields {
        let mut f = Fields::default();
        let Some(b) = project.boards.get(bi).map(|b| &**b) else { return f };
        f.set("Revision", &project.stamp.revision);
        f.set("Date", &day(&if project.stamp.date.is_empty() { crate::date::today() } else { project.stamp.date.clone() }));
        f.add_params(project, &[]);
        for p in &project.params {
            if f.get(&p.name).is_none() {
                f.set(&p.name, "");
            }
        }
        let rev = f.get("CurrentRevision").unwrap_or_default().to_string();
        f.set("Rev", &rev);

        let whole = panel::outline_box(b);
        let array = b.arrays.first().and_then(|a| Some((a, panel::child(project, a).ok()?.1)));
        let one = array.map_or(b, |x| x.1);
        let mut size = panel::outline_box(one);
        if array.is_some_and(|(a, _)| (a.rotation / 90.0).round() as i64 % 2 != 0) {
            size = Rect { min: pt(size.min.y, size.min.x), max: pt(size.max.y, size.max.x) };
        }
        let extent = |r: Rect| if r.is_empty() { pt(0, 0) } else { pt(r.width(), r.height()) };
        let (whole_size, size) = (extent(whole), extent(size));
        let (cols, rows, step) = array.map_or((1, 1, size), |(a, _)| (a.cols, a.rows, a.spacing));
        let gap = pt((step.x - size.x).max(0), (step.y - size.y).max(0));
        let copies: u32 = b.arrays.iter().map(|a| a.rows * a.cols).sum();
        // A strip is what the outline has beyond the copies, less the gap routed beside them.
        let held = b.arrays.iter().fold(Rect::EMPTY, |r, a| r.union(panel::array_box(project, a)));
        let strip = if held.is_empty() || whole.is_empty() {
            0
        } else {
            (whole.max.y - held.max.y).max(held.min.y - whole.min.y).max(whole.max.x - held.max.x - gap.x + gap.y).max(held.min.x - whole.min.x - gap.x + gap.y) - gap.y
        };
        f.set("Board", &one.name);
        let laid = array.and_then(|_| b.items.iter().find(|i| panel::is_auto(i))).and_then(|i| i.origin.as_ref()).map(|o| o.stream.as_str());
        if let Some(fab) = laid.or(b.fab.as_ref().and_then(|x| x.rules.as_ref()).map(|r| r.name.as_str())).filter(|n| !n.is_empty()) {
            f.set("Fab", fab);
        } else if f.get("Fab").is_none() {
            f.set("Fab", "");
        }
        let layers = if one.stack.layers.is_empty() { 2 } else { one.stack.copper_count() };
        for (name, value) in [
            ("PanelX", length(whole_size.x)),
            ("PanelY", length(whole_size.y)),
            ("Columns", cols.to_string()),
            ("Rows", rows.to_string()),
            ("Copies", copies.max(1).to_string()),
            ("Strip", length(strip.max(0))),
            ("Separation", separation(b).to_string()),
            ("GapX", length(gap.x)),
            ("GapY", length(gap.y)),
            ("StepX", length(step.x)),
            ("StepY", length(step.y)),
            ("BoardX", length(size.x)),
            ("BoardY", length(size.y)),
            ("Layers", layers.to_string()),
            ("Thickness", thickness(one)),
        ] {
            f.set(name, &value);
        }
        // The names Altium's text shows (`.Name`) are the parameters' own, but for case.
        for p in project.params.iter().filter(|p| !p.value.trim().is_empty() && p.value != "*" && !crate::part_text::per_plot(&p.name)) {
            f.0.push((format!(".{}", p.name.to_ascii_lowercase()), p.value.clone()));
        }
        f
    }

    /// Free board text with each `.Name` of a project parameter filled in, as Altium does.
    pub fn fill_dots(&self, text: &str, boxed: bool) -> String {
        crate::part_text::fill(text, boxed, |n| {
            let dot = |exact: bool| {
                self.0.iter().filter_map(move |(k, v)| {
                    let name = k.strip_prefix('.')?;
                    (if exact { name.eq_ignore_ascii_case(n) } else { super::key(name) == super::key(n) }).then_some(v.as_str())
                })
            };
            dot(true).next().or_else(|| dot(false).next())
        })
    }

    /// Every name board text can show, as it is written: [`BOARD_VALUES`], then the project's
    /// parameters.
    pub fn board_names(project: &Project) -> Vec<&str> {
        let mut out: Vec<&str> = BOARD_VALUES.iter().flat_map(|g| g.1).copied().collect();
        // Options of the schematic checks and of net names are kept as parameters too.
        let option = |n: &str| n.starts_with("ErcLevel.") || ["ErcMatrix", "NetIdentifierScope", "AppendSheetNumberToLocalNets", "PowerPortNamesTakePriority", "NameNetsHierarchically"].contains(&n);
        for p in project.params.iter().filter(|p| p.name.starts_with(char::is_alphabetic) && !option(&p.name)) {
            if !out.iter().any(|n| super::key(n) == super::key(&p.name)) {
                out.push(&p.name);
            }
        }
        out
    }

    /// Board text `text` with each `{Name}` filled in. A name with no meaning stays as it is
    /// written, so text from another tool never disappears.
    pub fn fill_board(&self, text: &str) -> String {
        let (mut out, mut from) = (String::new(), 0);
        for (at, name) in names(text) {
            let Some(v) = self.get(name) else { continue };
            out.push_str(&text[from..at.start]);
            out.push_str(v);
            from = at.end;
        }
        out + &text[from..]
    }

    /// Refuse text naming a value there is none of, with the ones there are.
    pub fn check_board(&self, project: &Project, text: &str) -> Result<(), String> {
        let Some((_, name)) = names(text).into_iter().find(|(_, n)| self.get(n).is_none()) else { return Ok(()) };
        let known: Vec<String> = Fields::board_names(project).iter().map(|n| format!("{{{n}}}")).collect();
        Err(format!("`{{{name}}}` is not a value board text can show. Use one of {}, or add a project parameter `{name}` (sch.sheet.template.apply sets them)", known.join(" ")))
    }

    /// Text `t` as it is drawn: its values filled in, and aligned text (`frac` of its length
    /// before its anchor: 0 at its start, 0.5 centred, 1 at its end) moved to start where it
    /// should at the length it has now.
    pub fn board_text(&self, t: &Text, frac: f64) -> Text {
        let text = self.fill_board(&t.text);
        let back = (crate::stroke_font::width_spaced(&text, t.wide(), t.font.altium_spacing()) as f64 * frac).round() as Coord;
        let at: Point = t.at + pt(if t.mirror { back } else { -back }, 0).rotated(t.angle);
        Text { at, text, ..t.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_start_with_a_letter_and_leave_kicads_alone() {
        let found: Vec<&str> = names("{Rev} {} {1} ${X} {{Date} {open {a b} é{Fab}").into_iter().map(|x| x.1).collect();
        assert_eq!(found, ["Rev", "Date", "a b", "Fab"]);
    }

    #[test]
    fn values_read_as_a_person_writes_them() {
        assert_eq!([length(124_000_000), length(41_250_000), length(2_005_000), length(0)], ["124 mm", "41.25 mm", "2 mm", "0 mm"].map(String::from));
        assert_eq!([day("2026-12-04"), day("June 2026")], ["4 DEC 2026", "June 2026"].map(String::from));
    }

    #[test]
    fn dot_names_use_short_parameter_names_too() {
        let mut p = Project::new("P");
        p.boards.push(Board { name: "B".into(), ..Default::default() }.into());
        p.params.push(crate::Param { name: "Revision".into(), value: "C".into() });
        p.params.push(crate::Param { name: "Drawn By".into(), value: "Sam".into() });
        let f = Fields::of_board(&p, 0);
        assert_eq!(f.fill_dots(".Rev", false), "C");
        assert_eq!(f.fill_dots(".DrawnBy", false), "Sam");
        assert_eq!(f.fill_dots(".Revision", false), "C");
    }

    #[test]
    fn an_unknown_name_stays_and_an_empty_parameter_shows_nothing() {
        let mut p = Project::new("P");
        p.boards.push(Board { name: "B".into(), ..Default::default() }.into());
        p.params.push(crate::Param { name: "Batch".into(), value: " ".into() });
        let f = Fields::of_board(&p, 0);
        assert_eq!(f.fill_board("{board}/{Batch}/{Lot}"), "B//{Lot}");
        assert!(f.check_board(&p, "{Batch}").is_ok());
        assert!(f.check_board(&p, "{Lot}").unwrap_err().contains("{Thickness} {Batch}"));
    }

    /// What is picked and outlined is what is drawn: one text filled in by itself is the text of
    /// the board filled in whole, anchor and all.
    #[test]
    fn a_text_filled_in_alone_is_the_boards() {
        let text = |id: u64, at: Point, along: Option<panel::Along>| Item {
            id: crate::Id(id), net: None, origin: along.map(|a| panel::strip_origin("JLCPCB", true, a)),
            kind: Kind::Text(Text { layer: Layer::TopOverlay, at, text: "N {Board}".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None }),
        };
        let mut p = Project::new("P");
        let items = vec![text(1, pt(0, 0), None), text(2, pt(50_000_000, 0), Some(panel::Along::Right))];
        p.boards.push(Board { name: "Sensor".into(), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
        let whole = panel::flatten(&p, 0).unwrap();
        for (i, x) in whole.items.iter().enumerate() {
            let Kind::Text(t) = &x.kind else { panic!("not text") };
            assert_eq!((t.text.as_str(), panel::own_words(&p, 0, &p.boards[0].items[i]).as_ref()), ("N Sensor", Some(&x.kind)));
            let end = t.at.x + crate::stroke_font::width_spaced(&t.text, t.height, t.font.altium_spacing());
            assert!(if i == 0 { t.at.x == 0 } else { (end - 50_000_000).abs() <= 1 }, "{i}: ends at {end}");
        }
    }
}
