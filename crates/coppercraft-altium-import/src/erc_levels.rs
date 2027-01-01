//! The check levels and the connection matrix of a .PrjPcb: `TypeN=` under
//! `[Electrical Rules Check]` and `L1=` to `L17=` under `[ERC Connection Matrix]`.

use coppercraft_connect::erc_options::{ErcOptions, KINDS, Level, MATRIX_PARAM, altium_default_rows, is_option};
use coppercraft_model::{Param, Project, param};
use std::collections::BTreeMap;

const LEVELS: &str = "Electrical Rules Check";
const MATRIX: &str = "ERC Connection Matrix";
const ROWS: u16 = 17;

/// What every Altium project file has after the matrix.
const ANNOTATE: &str = "\r\n[Annotate]\r\nSortOrder=3\r\nSortLocation=0\r\nReplaceSubparts=0\r\nMatchParameter1=Comment\r\nMatchStrictly1=1\r\nMatchParameter2=Library Reference\r\nMatchStrictly2=1\r\nPhysicalNamingFormat=$Component_$RoomName\r\nGlobalIndexSortOrder=3\r\nGlobalIndexSortLocation=0\r\n";

/// `TypeN=` holds the level's place in this list.
const NUMBERS: [Level; 4] = [Level::NoReport, Level::Warning, Level::Error, Level::Fatal];

/// The level of `Type1=` to `Type127=` in a project file nobody has changed; `-` where Altium
/// writes no line.
const STOCK: &str = "11212201112001111110000120211112011212220210000002001112110000002322122221211112333332221133222220120221222211211222333--211111";

/// The kinds Altium checks and CopperCraft does not, as (N, the level Altium starts with). Theirs
/// are kept as `ErcLevel.TypeN`, so an Altium project gets them back.
fn others() -> impl Iterator<Item = (u16, Level)> {
    (1..).zip(STOCK.chars()).filter_map(|(n, c)| Some((n, level(&c.to_string())?))).filter(|(n, _)| !KINDS.iter().any(|k| k.altium == *n))
}

fn number(l: Level) -> String {
    NUMBERS.iter().position(|x| *x == l).unwrap_or_default().to_string()
}

fn level(value: &str) -> Option<Level> {
    NUMBERS.get(value.trim().parse::<usize>().ok()?).copied()
}

/// N of a `<prefix>N` key.
fn numbered(key: &str, prefix: &str) -> Option<u16> {
    let (head, n) = key.trim().split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| n.parse().ok())?
}

/// Reads the levels and the matrix into the project's parameters. `get(section, key)` is a line's
/// value in the project file.
pub fn read<'a>(p: &mut Project, get: impl Fn(&str, &str) -> Option<&'a str>) {
    let rows: Vec<String> = (1..=ROWS).filter_map(|n| get(MATRIX, &format!("L{n}"))).map(str::to_string).collect();
    let mut o = ErcOptions::from_params(&p.params);
    o.read_altium(|n| level(get(LEVELS, &format!("Type{n}"))?), &rows);
    for (n, stock) in others() {
        let id = format!("Type{n}");
        match get(LEVELS, &id).and_then(level) {
            Some(l) if l != stock => o.levels.insert(id, l),
            Some(_) => o.levels.remove(&id),
            None => None,
        };
    }
    o.store(&mut p.params);
}

/// Whether Altium's project file has a place for the ERC option `p`. It has none for the kinds
/// only CopperCraft checks, nor for the Power Output row, which makes the matrix one row longer.
pub fn fits(p: &Param) -> bool {
    let name = p.name.to_ascii_lowercase();
    if name == MATRIX_PARAM.to_ascii_lowercase() {
        return p.value.split('|').count() == usize::from(ROWS);
    }
    is_option(&name) && name.split_once('.').is_some_and(|(_, id)| KINDS.iter().any(|k| k.altium > 0 && k.id == id) || numbered(id, "Type").is_some_and(|n| others().any(|o| o.0 == n)))
}

/// Both sections for a new project file, with every line Altium writes. A kind whose number is in
/// no Altium file seen so far gets a line only when its level is set. The section Altium has after
/// them ends the text: a file that ended with the matrix did not open (#958).
pub fn sections(params: &[Param]) -> String {
    let o = ErcOptions::from_params(params);
    let mut levels: BTreeMap<u16, Level> = others().map(|(n, stock)| (n, o.levels.get(&format!("Type{n}")).copied().unwrap_or(stock))).collect();
    let seen = KINDS.iter().filter(|k| k.altium > 0 && (usize::from(k.altium) <= STOCK.len() || o.levels.contains_key(k.id)));
    levels.extend(seen.map(|k| (k.altium, o.level_of(k.id).unwrap_or(Level::Error))));
    let mut out = format!("\r\n[{LEVELS}]\r\n");
    for (n, l) in levels {
        out.push_str(&format!("Type{n}={}\r\n", number(l)));
    }
    out.push_str(&format!("\r\n[{MATRIX}]\r\n"));
    for (n, row) in o.altium_rows().iter().enumerate() {
        out.push_str(&format!("L{}={row}\r\n", n + 1));
    }
    out + ANNOTATE
}

/// The project file `bytes` with the levels and matrix set in `params` written into their lines.
/// Every other byte is kept. What the project leaves at its default is not written over a file that
/// says otherwise: the names of those kinds come back, to warn about. A matrix cell still at Altium's
/// default is nobody's choice, so it is not one of them.
pub fn patch(bytes: &[u8], params: &[Param]) -> (Vec<u8>, Vec<&'static str>) {
    let o = ErcOptions::from_params(params);
    let mut left = vec![];
    let mut levels: BTreeMap<u16, String> = BTreeMap::new();
    for k in KINDS.iter().filter(|k| k.altium > 0) {
        if let Some(l) = o.levels.get(k.id) {
            levels.insert(k.altium, number(*l));
        }
    }
    let matrix_set = param(params, MATRIX_PARAM).is_some();
    let mut rows: BTreeMap<u16, String> = (1..).zip(o.altium_rows()).collect();
    let stock = altium_default_rows();

    let mut section = String::new();
    // Where each section's last line of its kind ends in `out`, to add what the file lacks.
    let mut ends: [Option<usize>; 2] = [None; 2];
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    for raw in bytes.split_inclusive(|b| *b == b'\n') {
        let text = String::from_utf8_lossy(raw);
        let line = text.trim().trim_start_matches('\u{feff}');
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_string();
        }
        let (at, prefix) = if section.eq_ignore_ascii_case(LEVELS) { (0, "Type") } else if section.eq_ignore_ascii_case(MATRIX) { (1, "L") } else { (2, "") };
        let entry = line.split_once('=').filter(|_| at < 2).and_then(|(k, v)| Some((k, v.trim(), numbered(k, prefix)?)));
        let new = entry.and_then(|(k, was, n)| {
            let set = if at == 0 { levels.remove(&n) } else { rows.remove(&n).filter(|r| matrix_set || same_row(r, was) || chosen(r, was, &stock[usize::from(n) - 1]) && { left.push("the connection matrix"); false }) };
            if set.is_none() && at == 0 && let Some(kind) = KINDS.iter().find(|x| x.altium == n) && level(was).is_some_and(|l| l != kind.level.unwrap_or(Level::Error)) {
                left.push(kind.name);
            }
            set.filter(|s| if at == 0 { s != was } else { !same_row(s, was) }).map(|s| format!("{k}={s}"))
        });
        match new {
            Some(new) => {
                out.extend_from_slice(new.as_bytes());
                out.extend_from_slice(&raw[raw.trim_ascii_end().len()..]);
            }
            None => out.extend_from_slice(raw),
        }
        if at < 2 && !line.is_empty() {
            ends[at] = Some(out.len());
        }
    }
    let eol = if bytes.windows(2).any(|w| w == b"\r\n") { "\r\n" } else { "\n" };
    if !matrix_set {
        rows.clear();
    }
    let missing = [(LEVELS, "Type", levels), (MATRIX, "L", rows)];
    // The later place first, so the earlier one stays where it was.
    let mut order = [0, 1];
    order.sort_by_key(|i| std::cmp::Reverse(ends[*i].unwrap_or(usize::MAX)));
    for i in order {
        let (name, prefix, lines) = &missing[i];
        if lines.is_empty() {
            continue;
        }
        let mut text: String = lines.iter().map(|(n, v)| format!("{prefix}{n}={v}{eol}")).collect();
        let at = ends[i].unwrap_or(out.len());
        if ends[i].is_none() {
            text = format!("{eol}[{name}]{eol}{text}");
        }
        if at > 0 && out[at - 1] != b'\n' {
            text = format!("{eol}{text}");
        }
        out.splice(at..at, text.into_bytes());
    }
    left.dedup();
    (out, left)
}

/// Whether two matrix rows say the same: letters in either case.
fn same_row(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether `was` differs from `r` at a cell that is not at Altium's stock: a choice of the file.
fn chosen(r: &str, was: &str, stock: &str) -> bool {
    let cell = |s: &str, i: usize| s.as_bytes().get(i).map(|c| c.to_ascii_uppercase());
    (0..r.len().max(was.len()).max(stock.len())).any(|i| cell(r, i) != cell(was, i) && cell(was, i) != cell(stock, i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prj::Prj;
    use coppercraft_connect::erc_options::UNCONNECTED;
    use coppercraft_model::sch::PinType;

    fn params(o: &ErcOptions) -> Vec<Param> {
        let mut p = vec![];
        o.store(&mut p);
        p
    }

    fn opened(bytes: &[u8]) -> ErcOptions {
        let mut p = Project::new("x");
        Prj::parse(&String::from_utf8_lossy(bytes)).apply(&mut p);
        ErcOptions::from_params(&p.params)
    }

    /// A project file with a byte-order mark, a Latin-1 name, a level of a check CopperCraft does
    /// not have (Type9), and its last line without an end.
    fn file(eol: &str, types: &str, first_row: &str) -> Vec<u8> {
        let rows: String = altium_default_rows().iter().enumerate().map(|(i, r)| format!("L{}={}\n", i + 1, if i == 0 { first_row } else { r })).collect();
        let text = format!("[Design]\nVersion=1.0\nOutputPath=Caf@\n\n[Electrical Rules Check]\n{types}\n[ERC Connection Matrix]\n{rows}\n[Annotate]\nSortOrder=3").replace('\n', eol);
        let mut b = b"\xef\xbb\xbf".to_vec();
        b.extend(text.bytes().map(|c| if c == b'@' { 0xe9 } else { c }));
        b
    }

    #[test]
    fn a_projects_own_levels_and_matrix_are_read() {
        let o = opened(&file("\r\n", "Type9=3\nType14=0\nType31=2\nType34=3\nType12=0\nType57=1\nType58=7\n", "WNNNNNNNNNNWNNNWF"));
        let set: Vec<(&str, Level)> = o.levels.iter().map(|(k, l)| (k.as_str(), *l)).collect();
        // Floating net labels are at our default already, and nobody knows a level 7.
        assert_eq!(set, [("Type9", Level::Fatal), ("connection_problem", Level::NoReport), ("duplicate_nets", Level::Fatal), ("net_short", Level::NoReport), ("unannotated", Level::Error)]);
        assert_eq!((o.matrix[0][0], o.matrix[0][16], o.matrix[1][2]), (Level::Warning, Level::Fatal, Level::Warning));
        // A file with neither section gets the defaults. Altium's own levels store nothing, and its
        // matrix is kept: it says nothing of an open supply pin, where ours warns, and it warns of
        // an IO pin on a supply, where ours does not.
        assert_eq!(opened(b"[Design]\nVersion=1.0\n"), ErcOptions::default());
        let mut stock = ErcOptions::default();
        stock.set_slots(7, UNCONNECTED, Level::NoReport);
        stock.set_pins(PinType::Io, PinType::Power, Level::Warning);
        let was = file("\n", "Type1=1\nType12=2\nType14=1\nType59=0\n", "NNNNNNNNNNNWNNNWW");
        let read = opened(&was);
        assert_eq!(read, stock);
        assert_eq!(read.pins(PinType::Io, PinType::Power), Level::Warning);
        assert_eq!(read.pins(PinType::Power, PinType::Power), Level::NoReport);
        // A project imported before that cell differed stores no matrix: the file's stays, unremarked.
        assert_eq!(patch(&was, &[]), (was.clone(), vec![]));
    }

    #[test]
    fn a_file_that_only_keeps_altiums_io_power_default_is_not_remarked() {
        // A file exported here before the default changed holds IO against Power at Altium's Warning.
        let mut o = ErcOptions::default();
        o.set_pins(PinType::Io, PinType::Power, Level::Warning);
        let was = sections(&params(&o)).into_bytes();
        let (now, left) = patch(&was, &[]);
        assert_eq!(now, was);
        assert!(!left.contains(&"the connection matrix"), "{left:?}");
        // A cell the file chose elsewhere is still named.
        o.set_pins(PinType::Passive, PinType::Passive, Level::Error);
        let was = sections(&params(&o)).into_bytes();
        assert!(patch(&was, &[]).1.contains(&"the connection matrix"));
    }

    #[test]
    fn only_the_changed_lines_of_the_file_are_written() {
        for eol in ["\r\n", "\n"] {
            let was = file(eol, "Type9=3\nType14=0\nType31=2\n", "WNNNNNNNNNNWNNNWF");
            let mut o = opened(&was);
            assert_eq!(patch(&was, &params(&o)), (was.clone(), vec![]), "untouched, every byte is kept");
            o.levels.insert("net_short".into(), Level::Error);
            o.levels.insert("circular_sheets".into(), Level::Warning);
            o.set_slots(1, 2, Level::Error);
            let (now, left) = patch(&was, &params(&o));
            assert!(left.is_empty(), "{left:?}");
            assert_eq!(opened(&now), o);
            let lines = |b: &[u8]| b.split(|c| *c == b'\n').map(<[u8]>::to_vec).collect::<Vec<_>>();
            let (a, b) = (lines(&was), lines(&now));
            let new: Vec<String> = b.iter().filter(|l| !a.contains(l)).map(|l| String::from_utf8_lossy(l).trim_end().to_string()).collect();
            assert_eq!(new, ["Type14=2", "Type119=1", "L2=NNENNNNWWWNWNWNWN", "L3=NEEENEEEENEWNEEWN"]);
            assert_eq!(b.len(), a.len() + 1);
            assert_eq!(now.windows(2).filter(|w| *w == b"\r\n").count(), if eol == "\n" { 0 } else { b.len() - 1 });
        }
    }

    #[test]
    fn missing_sections_are_added_and_levels_nobody_read_are_left_alone() {
        let mut o = ErcOptions::default();
        o.levels.insert("net_short".into(), Level::Error);
        o.set_slots(0, 0, Level::Error);
        let bare = b"[Design]\r\nVersion=1.0";
        let (now, _) = patch(bare, &params(&o));
        assert!(now.starts_with(b"[Design]\r\nVersion=1.0\r\n\r\n["), "{}", String::from_utf8_lossy(&now));
        assert_eq!(opened(&now), o);
        assert_eq!(patch(bare, &[]).0, bare);
        // A project imported before levels were read has none: the file's stay, and are named.
        let was = file("\n", "Type14=0\nType59=3\n", "WNNNNNNNNNNWNNNWF");
        assert_eq!(patch(&was, &[]), (was.clone(), vec!["Nets with multiple names", "Nets with only one pin", "the connection matrix"]));
    }

    #[test]
    fn a_new_file_has_every_line_altium_writes() {
        // A changed level of a check that is only Altium's, and one at its start level.
        let was: String = (1..).zip(STOCK.chars()).filter(|(_, c)| *c != '-').map(|(n, c)| format!("Type{n}={}\n", if n == 9 { '3' } else { c })).collect();
        let mut p = Project::new("x");
        Prj::parse(&String::from_utf8_lossy(&file("\n", &was, "WNNNNNNNNNNWNNNWF"))).apply(&mut p);
        assert!(p.params.iter().any(|x| x.name == "ErcLevel.Type9") && !p.params.iter().any(|x| x.name == "ErcLevel.Type4"));
        assert!(p.params.iter().all(fits));
        let now = sections(&p.params);
        let of = |t: &str, start: &str| t.lines().map(str::trim).filter(|l| l.starts_with(start) && l.contains('=')).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(of(&now, "Type"), of(&was, "Type"));
        assert_eq!(of(&now, "L")[0], "L1=WNNNNNNNNNNWNNNWF");
        let heads: Vec<&str> = now.lines().filter(|l| l.starts_with('[')).collect();
        assert_eq!(heads, ["[Electrical Rules Check]", "[ERC Connection Matrix]", "[Annotate]"]);
    }

    #[test]
    fn a_new_file_opens_with_the_same_levels() {
        let mut o = ErcOptions::default();
        assert_eq!(opened(sections(&[]).as_bytes()), o);
        o.levels.insert("off_grid".into(), Level::NoReport);
        o.set_slots(8, 16, Level::Error);
        assert_eq!(opened(sections(&params(&o)).as_bytes()), o);
        assert!(params(&o).iter().all(fits));
        // Only CopperCraft has these.
        o.levels = [("overlapping_text".to_string(), Level::Warning)].into();
        o.set_slots(17, 2, Level::Warning);
        assert!(!params(&o).iter().any(fits));
    }
}
