//! Smart Paste and Paste Array: two ways to paste the clipboard from `edit.copy` (the same JSON
//! that `edit.paste` takes), or plain text, many times or as other kinds of object.

use super::edit2::{Clip, insert};
use super::{Len, P};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Coord, Point, mil, pt};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SMART_PASTE, &PASTE_ARRAY]
}

pub(super) fn clip_of(v: Value, command: &str) -> Result<Clip> {
    // `edit.copy`'s whole reply is accepted as well as its `clipboard` field.
    let raw = v.get("clipboard").cloned().unwrap_or(v);
    params(command, raw)
}

/// "D0" -> "D3" for `by` 3, keeping zero padding ("A07" -> "A08"); names without a number stay.
fn bump(name: &str, by: i128) -> String {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &name[base.len()..];
    match digits.parse::<i64>() {
        Ok(n) if by != 0 => format!("{base}{:0w$}", (i128::from(n) + by).max(0), w = digits.len()),
        _ => name.to_string(),
    }
}

/// The names a clipboard carries, top to bottom then left to right: net labels, ports, power
/// ports, text, sheet and harness entries, and the named pins of parts.
fn names_of(clip: &Clip) -> Vec<String> {
    let mut found: Vec<(Point, String)> = vec![];
    for i in &clip.sheet_items {
        match &i.kind {
            sch::Kind::NetLabel(l) => found.push((l.at, l.text.clone())),
            sch::Kind::Port(p) => found.push((p.at, p.name.clone())),
            sch::Kind::PowerPort(p) => found.push((p.at, p.net.clone())),
            sch::Kind::Text(t) => found.extend(t.text.lines().map(|l| (t.at, l.to_string()))),
            sch::Kind::SheetSymbol(s) => found.extend(s.entries.iter().map(|e| (coppercraft_connect::entry_point(s, e), e.name.clone()))),
            sch::Kind::HarnessConnector(c) => found.extend(c.entries.iter().map(|e| (coppercraft_connect::harness::entry_point(c, e), e.name.clone()))),
            sch::Kind::Component(c) => found.extend(
                c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part) && !p.name.is_empty() && !p.name.chars().all(|ch| ch.is_ascii_digit())).map(|p| (c.placement.apply(p.hot()), p.name.clone())),
            ),
            _ => {}
        }
    }
    found.sort_by(|a, b| b.0.y.cmp(&a.0.y).then(a.0.x.cmp(&b.0.x)));
    let mut out: Vec<String> = vec![];
    for (_, n) in found {
        let n = n.trim().to_string();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

cmd!(SMART_PASTE, "edit.smart_paste", "Smart Paste", "Paste names as a column of new objects. The names come from `text` (one per line, or separated by tabs or commas, as copied from a spreadsheet or a datasheet pin table) or from a `clipboard` from edit.copy (its net labels, ports, power ports, text, sheet or harness entries, or the pin names of parts). `as` is net_labels, ports, power_ports or text (default: ports for a clipboard of net labels, net labels otherwise). They go on `sheet` from `at` downwards, `step` apart (default 100mil); `direction` right lays them in a row. Ports take `io` (default unspecified). `rows` and `columns` (default 1) repeat the whole list as an array, `row_step` down and `column_step` across (by default just clear of each other); names that end in a number go up by `increment` per copy (default 1, 0 keeps them), counted down each column first (`increment_direction`: vertical_first, the default, horizontal_first, or none). Maximum 500 objects.", edits: true,
    example: json!({"sheet": 0, "at": ["3000mil", "3000mil"], "text": "SDA\nSCL\nINT", "as": "net_labels"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize, at: P, text: Option<String>, clipboard: Option<Value>, r#as: Option<String>, step: Option<Len>, direction: Option<String>, io: Option<String>, rows: Option<usize>, #[serde(default = "first")] columns: usize, row_step: Option<Len>, column_step: Option<Len>, #[serde(default = "one")] increment: i64, increment_direction: Option<String> }
        let a: A = params("edit.smart_paste", v)?;
        let (names, from_labels) = match (a.text, a.clipboard) {
            (Some(t), _) => (t.split(['\n', '\t', ',', '\r']).map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect::<Vec<_>>(), false),
            (None, Some(c)) => {
                let clip = clip_of(c, "edit.paste")?;
                if clip.kind != "sheet" {
                    return Err(Error::Refused("Smart Paste makes schematic objects; copy net labels, ports or parts on a sheet first (this clipboard is from a board)".into()));
                }
                let labels = !clip.sheet_items.is_empty() && clip.sheet_items.iter().all(|i| matches!(i.kind, sch::Kind::NetLabel(_)));
                (names_of(&clip), labels)
            }
            (None, None) => return Err(Error::Refused("give the names as `text` (one per line) or a `clipboard` from edit.copy".into())),
        };
        if names.is_empty() {
            return Err(Error::Refused("nothing to paste: the text is empty, or the clipboard has no net labels, ports, power ports, text, entries or named pins".into()));
        }
        let kind = a.r#as.unwrap_or_else(|| if from_labels { "ports".into() } else { "net_labels".into() });
        let step = a.step.map_or(mil(100.0), |l| l.0);
        let right = match a.direction.as_deref() {
            None | Some("down") => false,
            Some("right") => true,
            Some(d) => return Err(Error::Refused(format!("`direction` is down or right, not `{d}`"))),
        };
        let rows = a.rows.unwrap_or(1);
        let copies = rows.checked_mul(a.columns).and_then(|n| paste_array_copies(n, names.len())).ok_or_else(|| {
            Error::Refused(format!("{} names in {rows} rows and {} columns: use from 1 to {PASTE_ARRAY_LIMIT} objects in total", names.len(), a.columns))
        })? / names.len();
        let order = CopyOrder::named("increment_direction", a.increment_direction.as_deref())?;
        // Ports and labels sit end to end in a row, so a row steps by the longest name.
        let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(1) as Coord;
        let wide = (longest * 70 + 200) * 25_400;
        let pitch = if right { step.max(wide) } else { step };
        let run = |spacing: Coord| spacing.saturating_mul(names.len() as Coord);
        // The next copy of the list clears this one, with a gap of one row between lists one above the other.
        let down = a.row_step.map_or(if right { step } else { run(step).saturating_add(step) }, |l| l.0);
        let across = a.column_step.map_or(if right { run(pitch) } else { wide }, |l| l.0);
        let name_step = if right { pt(pitch, 0) } else { pt(0, -pitch) };
        let mut placed = vec![];
        for k in 0..copies {
            let by = i128::from(a.increment) * order.number(k, rows, a.columns) as i128;
            for (i, name) in names.iter().enumerate() {
                let at = paste_array_position(a.at.pt(), pt(0, -down), pt(across, 0), k % rows, k / rows)
                    .and_then(|at| paste_array_position(at, name_step, Point::ZERO, i, 0))
                    .ok_or_else(|| Error::Refused("Smart Paste goes beyond the coordinate range; reduce the steps, rows or columns".into()))?;
                placed.push((at, bump(name, by)));
            }
        }
        let mut ids = vec![];
        for (at, name) in &placed {
            ids.push(place_name(s, &kind, a.sheet, *at, name, a.io.as_deref())?);
        }
        s.selection = ids.iter().map(|&id| Sel::Sheet { sheet: a.sheet, id }).collect();
        let names: Vec<_> = placed.into_iter().map(|p| p.1).collect();
        Ok(json!({"pasted": ids.len(), "as": kind, "names": names, "ids": ids}))
    });

/// Put one name down as the object `kind` says; returns its id.
fn place_name(s: &mut Session, kind: &str, sheet: usize, at: Point, name: &str, io: Option<&str>) -> Result<u64> {
    let xy = [at.x, at.y];
    let r = match kind {
        "net_labels" | "net_label" | "labels" => s.run("sch.place.net_label", json!({"sheet": sheet, "at": xy, "text": name})),
        "ports" | "port" => s.run("sch.place.port", json!({"sheet": sheet, "at": xy, "name": name, "io": io.unwrap_or("unspecified"), "width": sch::Port::fit_width(name)})),
        "power_ports" | "power_port" => s.run("sch.place.power_port", json!({"sheet": sheet, "at": xy, "net": name, "style": "bar"})),
        "text" => s.run("sch.place.text", json!({"sheet": sheet, "at": xy, "text": name})),
        other => return Err(Error::Refused(format!("`as` is net_labels, ports, power_ports or text, not `{other}`"))),
    }?;
    Ok(r["id"].as_u64().unwrap_or(0))
}

/// Which way the numbers in an array's names count up.
#[derive(Clone, Copy)]
enum CopyOrder {
    None,
    HorizontalFirst,
    VerticalFirst,
}

impl CopyOrder {
    /// The order called `name` (vertical_first when not given), from the parameter `key`.
    fn named(key: &str, name: Option<&str>) -> Result<Self> {
        match name {
            Some("none") => Ok(Self::None),
            Some("horizontal_first") => Ok(Self::HorizontalFirst),
            None | Some("vertical_first") => Ok(Self::VerticalFirst),
            Some(d) => Err(Error::Refused(format!("`{key}` is none, horizontal_first or vertical_first (got {d})"))),
        }
    }

    /// How many increments copy `k` is from the first; copies go down each column in turn.
    fn number(self, k: usize, rows: usize, columns: usize) -> usize {
        match self {
            Self::None => 0,
            Self::HorizontalFirst => (k % rows) * columns + k / rows,
            Self::VerticalFirst => k,
        }
    }
}

fn one() -> i64 {
    1
}

fn first() -> usize {
    1
}

pub const PASTE_ARRAY_LIMIT: usize = 500;

/// Validated copy count shared by the engine and the canvas preview.
pub fn paste_array_copies(rows: usize, columns: usize) -> Option<usize> {
    rows.checked_mul(columns).filter(|&copies| (1..=PASTE_ARRAY_LIMIT).contains(&copies))
}

/// The position `row` rows down and `column` columns across from `at` in nanometres, or None when it goes beyond the coordinate range.
pub fn paste_array_position(at: Point, step: Point, across: Point, row: usize, column: usize) -> Option<Point> {
    let axis = |start: i64, down: i64, right: i64| {
        let down = i128::from(down).checked_mul(row as i128)?;
        let right = i128::from(right).checked_mul(column as i128)?;
        i64::try_from(i128::from(start).checked_add(down)?.checked_add(right)?).ok()
    };
    Some(pt(axis(at.x, step.x, across.x)?, axis(at.y, step.y, across.y)?))
}

cmd!(PASTE_ARRAY, "edit.paste_array", "Paste Array", "Paste the clipboard from edit.copy `count` times: the first copy's middle lands on `at` and each next one `step` further ([dx, dy], default 100mil down). Names that end in a number (net labels, ports, power ports, text) go up by `increment` per copy (default 1, 0 keeps them), so D0 becomes D1, D2...; parts get `R?` designators (annotate after), unless `keep_designators` is true (every copy keeps R7, duplicates to fix). Each copied pour keeps its name where it is free on the board, else takes the next free `Polygon N`. `columns` (default 1) repeats that column `column_step` further each time ([dx, dy], default 100mil right), as the columns and rows of a Smart Paste array; names count down each column first (`direction`: vertical_first, the default, horizontal_first to count along each row first, or none to keep every name). Maximum 500 total copies. Works on sheets and boards; without `sheet` or `board`, it goes to the one the objects came from. For a circular array give `center`: copy k goes round it by k times `angle` degrees (default 360 / count, counter-clockwise) and turns with it unless `rotate` is false; `step` is then ignored. `inline` is as in edit.paste, for every copy.", edits: true,
    example: json!({"clipboard": {"kind": "sheet", "at": [0, 0], "sheet_items": []}, "at": ["2000mil", "3000mil"], "count": 8, "step": [0, "-100mil"], "sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { clipboard: Value, at: P, count: usize, step: Option<P>, #[serde(default = "first")] columns: usize, column_step: Option<P>, #[serde(default = "one")] increment: i64, direction: Option<String>, sheet: Option<usize>, board: Option<usize>, center: Option<P>, angle: Option<f64>, #[serde(default = "yes")] rotate: bool, #[serde(default)] keep_designators: bool, #[serde(default)] inline: bool }
        fn yes() -> bool { true }
        let a: A = params("edit.paste_array", v)?;
        let Some(copies) = paste_array_copies(a.count, a.columns) else {
            return Err(Error::Refused(format!("`count` times `columns` must be from 1 to {PASTE_ARRAY_LIMIT} (got {} x {})", a.count, a.columns)));
        };
        if a.columns > 1 && a.center.is_some() {
            return Err(Error::Refused("a circular array (`center`) has no `columns`".into()));
        }
        let clip = clip_of(a.clipboard, "edit.paste")?;
        let order = CopyOrder::named("direction", a.direction.as_deref())?;
        let step = a.step.map_or(pt(0, -mil(100.0)), P::pt);
        let across = a.column_step.map_or(pt(mil(100.0), 0), P::pt);
        let target = super::edit2::place_on(s, &clip, a.sheet, a.board);
        let at = a.at.pt();
        let deltas = (0..copies).map(|k| {
            let to = if a.center.is_some() { at } else { paste_array_position(at, step, across, k % a.count, k / a.count)? };
            Some(pt(to.x.checked_sub(clip.at.x)?, to.y.checked_sub(clip.at.y)?))
        }).collect::<Option<Vec<_>>>().ok_or_else(|| Error::Refused("Paste Array goes beyond the coordinate range; reduce the step, rows or columns".into()))?;
        let names = super::paste_special::designators(&clip);
        let before = s.project.clone();
        let mut all = vec![];
        let mut warning = None;
        for (k, delta) in deltas.into_iter().enumerate() {
            let mut c = clip.clone();
            let by = i128::from(a.increment) * order.number(k, a.count, a.columns) as i128;
            for i in &mut c.sheet_items {
                match &mut i.kind {
                    sch::Kind::NetLabel(l) => l.text = bump(&l.text, by),
                    sch::Kind::Port(p) => p.name = bump(&p.name, by),
                    sch::Kind::PowerPort(p) => p.net = bump(&p.net, by),
                    sch::Kind::Text(t) => t.text = bump(&t.text, by),
                    _ => {}
                }
            }
            let (new, w) = insert(s, c, delta, target)?;
            warning = warning.or(w);
            if a.keep_designators {
                super::paste_special::restore_designators(s, &new, &names);
            }
            if let Some(center) = &a.center {
                let deg = a.angle.unwrap_or(360.0 / a.count as f64) * k as f64;
                super::paste_special::turn_copy(s, &new, center.pt(), at, deg, a.rotate)?;
            }
            all.extend(new);
        }
        s.selection = all.clone();
        let mut out = super::edit2::pasted(json!({"pasted": all.len(), "copies": copies, "items": all}), warning);
        super::inline::landed(s, &before, &all, a.inline, &mut out)?;
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use super::{bump, paste_array_copies, paste_array_position};
    use coppercraft_model::geom::pt;
    use serde_json::json;

    #[test]
    fn names_count_up_keeping_their_padding() {
        assert_eq!(bump("D0", 3), "D3");
        assert_eq!(bump("A07", 1), "A08");
        assert_eq!(bump("SIG", 2), "SIG");
        assert_eq!(bump("D5", 0), "D5");
    }

    #[test]
    fn oversized_arrays_are_refused_before_the_clipboard_is_read() {
        let mut s = crate::session();
        assert_eq!(paste_array_copies(50, 10), Some(500));
        for (rows, columns) in [(0, 2), (50, 11), (usize::MAX, 2)] {
            let error = s.run("edit.paste_array", json!({"clipboard": {}, "at": [0, 0], "count": rows, "columns": columns})).unwrap_err();
            assert!(error.to_string().contains("must be from 1 to 500"), "{error}");
        }
    }

    #[test]
    fn array_positions_outside_the_coordinate_range_are_refused() {
        assert!(paste_array_position(pt(0, 0), pt(0, 0), pt(i64::MAX, 0), 0, 2).is_none());
        let mut s = crate::session();
        let error = s.run("edit.paste_array", json!({
            "clipboard": {"kind": "sheet", "at": [i64::MIN, 0], "sheet_items": []},
            "at": [0, 0], "count": 1, "columns": 2, "column_step": ["1mm", 0]
        })).unwrap_err();
        assert!(error.to_string().contains("Paste Array goes beyond the coordinate range"), "{error}");
    }

    #[test]
    fn an_out_of_range_object_rolls_back_the_entire_array() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "TEST"})).unwrap();
        let before = s.project.clone();
        let mut clipboard = json!({"kind": "sheet", "at": [0, 0], "sheet_items": before.sheets[0].items});
        clipboard["sheet_items"][0]["kind"]["at"] = json!([i64::MAX - 500, 0]);
        let error = s.run("edit.paste_array", json!({"clipboard": clipboard, "at": [0, 0], "count": 1, "columns": 2, "column_step": ["1um", 0]})).unwrap_err();
        assert!(error.to_string().contains("the pasted object goes beyond the coordinate range"), "{error}");
        assert_eq!(s.project, before);
    }
}
