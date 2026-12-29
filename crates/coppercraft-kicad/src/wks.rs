//! The sheet template as a KiCad drawing sheet (`.kicad_wks`), so an exported schematic shows the
//! same border, zones and title block. KiCad has one drawing sheet per project, so the first
//! sheet's template and paper set it. Fields become KiCad's title block variables where it has
//! them (`${TITLE}`, `${REVISION}`, `${ISSUE_DATE}`, `${COMPANY}`, `${#}`, `${##}`, `${FILENAME}`,
//! `${PROJECTNAME}`), the sheet's number, drawn by and checked by go in comments 1
//! to 3, and any other field is a project text variable named by its key in capitals.

use crate::sexpr::{Node, node};
use crate::util::mm;
use coppercraft_model::Project;
use coppercraft_model::frame::{self, Fields, Object, Prim, Style, Template};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::sch::justify_anchor;

/// The template fields that KiCad has variables of their own for, and those variables.
pub(crate) const VARS: [(&str, &str); 11] = [
    ("Title", "TITLE"),
    ("Revision", "REVISION"),
    ("Date", "ISSUE_DATE"),
    ("Company", "COMPANY"),
    ("SheetNumber", "#"),
    ("SheetTotal", "##"),
    ("DocumentName", "FILENAME"),
    ("ProjectName", "PROJECTNAME"),
    ("DocumentNumber", "COMMENT1"),
    ("DrawnBy", "COMMENT2"),
    ("CheckedBy", "COMMENT3"),
];

/// The KiCad variable a template field reads.
pub(crate) fn var(field: &str) -> String {
    let k = frame::key(field);
    let v = VARS.iter().find(|(f, _)| frame::key(f) == k).map_or_else(|| k.to_ascii_uppercase(), |(_, v)| (*v).to_string());
    format!("${{{v}}}")
}

/// `{Field}` text rewritten with KiCad variables.
fn kicad_text(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        out.push_str(&rest[..open]);
        out.push_str(&var(&rest[open + 1..open + close]));
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

fn xy(head: &str, x: Coord, y: Coord, corner: &str) -> Node {
    let n = node(head).num(mm(x)).num(mm(y));
    if corner == "rbcorner" { n } else { n.atom(corner) }
}

fn line(a: (Coord, Coord), b: (Coord, Coord), corner: &str, width: Coord) -> Node {
    node("line").child(node("name").str("")).child(xy("start", a.0, a.1, corner)).child(xy("end", b.0, b.1, corner)).child(node("linewidth").num(mm(width)))
}

fn text(s: &str, at: (Coord, Coord), corner: &str, size: Coord, bold: bool, anchor: (f64, f64)) -> Node {
    let mut font = node("font");
    if bold {
        font = font.atom("bold");
    }
    font = font.child(node("size").num(mm(size)).num(mm(size)));
    let h = if anchor.0 < 0.25 { "left" } else if anchor.0 > 0.75 { "right" } else { "center" };
    let mut j = node("justify").atom(h);
    if anchor.1 < 0.25 {
        j = j.atom("bottom");
    } else if anchor.1 > 0.75 {
        j = j.atom("top");
    }
    node("tbtext").str(s).child(node("name").str("")).child(xy("pos", at.0, at.1, corner)).child(font).child(j)
}

/// The drawing sheet for template `t` of `project` on paper `size`.
pub fn worksheet(project: &Project, t: &Template, size: Point) -> String {
    if t.column.is_some() {
        return column_worksheet(project, t, size);
    }
    let logo = t.logo(&project.logo);
    let m = mm(t.margin);
    let mut root = node("kicad_wks").child(node("version").int(20231118)).child(node("generator").str("coppercraft")).child(
        node("setup")
            .child(node("textsize").num(1.5).num(1.5))
            .child(node("linewidth").num(mm(t.line_width)))
            .child(node("textlinewidth").num(0.15))
            .child(node("left_margin").num(m))
            .child(node("right_margin").num(m))
            .child(node("top_margin").num(m))
            .child(node("bottom_margin").num(m)),
    );
    let s = t.strip;
    let rect = |off: Coord, w: Coord| node("rect").child(node("name").str("")).child(xy("start", off, off, "ltcorner")).child(xy("end", off, off, "rbcorner")).child(node("linewidth").num(mm(w)));
    if t.frame_width > 0 {
        if s > 0 {
            root = root.child(rect(0, if t.outer_width > 0 { t.outer_width } else { t.frame_width }));
        }
        root = root.child(rect(s, t.frame_width));
    }
    // Zones, from the first sheet's paper: the same counts and spacing frame::draw uses.
    let (w, h) = (size.x - 2 * t.margin - 2 * s, size.y - 2 * t.margin - 2 * s);
    if s > 0 && t.zone > 0 && w > 0 && h > 0 {
        let count = |len: Coord| ((len as f64 / t.zone as f64).round() as i64).max(2);
        let (nx, ny) = (count(w), count(h));
        let tick = if t.zone_ticks > 0 { t.zone_ticks.min(s) } else { s };
        let lh = (s * 2 / 5).max(1_000_000);
        for i in 0..nx {
            let x0 = s + w * i / nx;
            let xm = s + (w * i + w * (i + 1)) / nx / 2;
            for corner in ["ltcorner", "lbcorner"] {
                if i > 0 {
                    root = root.child(line((x0, 0), (x0, tick), corner, t.line_width));
                }
                root = root.child(text(&(i + 1).to_string(), (xm, s / 2), corner, lh, false, (0.5, 0.5)));
            }
        }
        for j in 0..ny {
            let y0 = s + h * j / ny;
            let ym = s + (h * j + h * (j + 1)) / ny / 2;
            let letter = frame::zone_letter(j as usize);
            for corner in ["ltcorner", "rtcorner"] {
                if j > 0 {
                    root = root.child(line((0, y0), (tick, y0), corner, t.line_width));
                }
                root = root.child(text(&letter, (s / 2, ym), corner, lh, false, (0.5, 0.5)));
            }
        }
    }
    // The title block: our coordinates run left and up from the border's bottom right corner,
    // KiCad's from the margin's, so x flips and both move in by the strip.
    let at = |p: Point| (s - p.x, s + p.y);
    let block = t.block();
    for o in &t.objects {
        root = match o {
            Object::Line { a, b, .. } => root.child(line(at(*a), at(*b), "rbcorner", t.line_width)),
            Object::Rect { min, max, .. } => {
                let width = if *min == block.min && *max == block.max && t.frame_width > 0 { t.frame_width } else { t.line_width };
                root.child(node("rect").child(node("name").str("")).child(xy("start", at(*max).0, at(*min).1, "rbcorner")).child(xy("end", at(*min).0, at(*max).1, "rbcorner")).child(node("linewidth").num(mm(width))))
            }
            Object::Text { at: p, text: s, size, justify, style, .. } => {
                let s = if *style == Style::Label { s.to_uppercase() } else { s.clone() };
                root.child(text(&kicad_text(&s), at(*p), "rbcorner", *size, matches!(style, Style::Label | Style::Strong), justify_anchor(*justify)))
            }
            Object::Logo { min, max, .. } => {
                let c = ((at(*min).0 + at(*max).0) / 2, (at(*min).1 + at(*max).1) / 2);
                match bitmap(logo, c, "rbcorner", (max.x - min.x, max.y - min.y)) {
                    Some(b) => root.child(b),
                    None => root.child(text("${COMPANY}", c, "rbcorner", ((max.y - min.y) / 5).min(3_000_000), true, (0.5, 0.5))),
                }
            }
            Object::Row(_) => root,
        };
    }
    root.to_text()
}

/// The drawing sheet of a template with a title column: laid out for the first sheet, with KiCad's
/// variables standing for what changes from sheet to sheet. KiCad fills no boxes, so the column is
/// marked off by a line, and its notes and revisions are the first sheet's.
fn column_worksheet(project: &Project, t: &Template, size: Point) -> String {
    let mut f = Fields::of(project, 0);
    let same = f.get("CurrentRevision") == f.get("Revision");
    for k in ["Title", "Date", "Company", "SheetNumber", "SheetTotal", "DocumentName", "ProjectName", "DocumentNumber", "DrawnBy", "CheckedBy", "CurrentRevision"] {
        if f.get(k).is_some_and(|v| !v.trim().is_empty()) && (k != "CurrentRevision" || same) {
            f.set(k, &var(if k == "CurrentRevision" { "Revision" } else { k }));
        }
    }
    let mut sheet = project.sheets.first().map(|s| (**s).clone()).unwrap_or_default();
    sheet.size = size;
    // Each thing is placed from the paper corner nearest to it, so other paper sizes work too.
    let near = |p: Point| {
        let (left, low) = (p.x * 2 < size.x, p.y * 2 < size.y);
        let corner = match (left, low) {
            (true, true) => "lbcorner",
            (true, false) => "ltcorner",
            (false, true) => "rbcorner",
            (false, false) => "rtcorner",
        };
        (if left { p.x } else { size.x - p.x }, if low { p.y } else { size.y - p.y }, corner)
    };
    let mut root = node("kicad_wks").child(node("version").int(20231118)).child(node("generator").str("coppercraft"));
    let mut setup = node("setup").child(node("textsize").num(1.5).num(1.5)).child(node("linewidth").num(mm(t.line_width))).child(node("textlinewidth").num(0.15));
    for side in ["left_margin", "right_margin", "top_margin", "bottom_margin"] {
        setup = setup.child(node(side).num(0.0));
    }
    root = root.child(setup);
    let rule = |a: Point, b: Point, width: Coord| {
        let (a, b) = (near(a), near(b));
        node("line").child(node("name").str("")).child(xy("start", a.0, a.1, a.2)).child(xy("end", b.0, b.1, b.2)).child(node("linewidth").num(mm(width)))
    };
    for p in frame::draw_with(&sheet, t, &f) {
        root = match p {
            Prim::Line { a, b, width, .. } => root.child(rule(a, b, width)),
            Prim::Rect { min, max, .. } => root.child(rule(min, Point { x: min.x, y: max.y }, t.line_width)),
            Prim::Text { text: s, at, height, anchor, bold, fit, .. } => {
                let (x, y, corner) = near(at);
                let n = text(&s, (x, y), corner, height, bold, anchor);
                root.child(if fit > 0 { n.child(node("maxlen").num(mm(fit))) } else { n })
            }
            Prim::Logo { min, max, art, .. } => {
                let (x, y, corner) = near(Point { x: (min.x + max.x) / 2, y: (min.y + max.y) / 2 });
                match bitmap(frame::logo_png(&project.logo, art), (x, y), corner, (max.x - min.x, max.y - min.y)) {
                    Some(b) => root.child(b),
                    None => root,
                }
            }
        };
    }
    root.to_text()
}

/// The logo as a KiCad bitmap centred on `c` and scaled to fit `size`, or `None` when there is no
/// PNG to read.
fn bitmap(png: &[u8], c: (Coord, Coord), corner: &str, size: (Coord, Coord)) -> Option<Node> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (pw, ph) = (u32::from_be_bytes(png[16..20].try_into().ok()?) as f64, u32::from_be_bytes(png[20..24].try_into().ok()?) as f64);
    if pw <= 0.0 || ph <= 0.0 {
        return None;
    }
    // KiCad shows a bitmap at 300 ppi times its scale.
    let px_mm = 25.4 / 300.0;
    let scale = (mm(size.0) / (pw * px_mm)).min(mm(size.1) / (ph * px_mm));
    let mut data = node("pngdata");
    for chunk in png.chunks(32) {
        data = data.child(node("data").str(&chunk.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")));
    }
    Some(node("bitmap").child(node("name").str("")).child(xy("pos", c.0, c.1, corner)).child(node("scale").num(scale)).child(data))
}

/// A sheet's `title_block`: the values KiCad's own variables read.
pub fn title_block(f: &Fields) -> Node {
    let get = |k: &str| f.get(k).unwrap_or("").to_string();
    let mut n = node("title_block");
    for (head, k) in [("title", "Title"), ("date", "Date"), ("rev", "Revision"), ("company", "Company")] {
        let v = get(k);
        if !v.is_empty() {
            n = n.child(node(head).str(&v));
        }
    }
    for (i, k) in ["DocumentNumber", "DrawnBy", "CheckedBy"].into_iter().enumerate() {
        let v = get(k);
        if !v.is_empty() {
            n = n.child(node("comment").int(i as i64 + 1).str(&v));
        }
    }
    n
}

/// The KiCad variables KiCad fills itself, from the title block, page and file.
fn built_in_var(name: &str) -> bool {
    // KiCad fills COMMENT1 to COMMENT9 itself. A field of your own that only starts the same
    // way, such as COMMENTS, is a project text variable.
    let comment = name.strip_prefix("COMMENT").is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"));
    matches!(name, "TITLE" | "REVISION" | "ISSUE_DATE" | "COMPANY" | "#" | "##" | "FILENAME" | "PROJECTNAME") || comment
}

/// Project text variables for the fields KiCad has no title block slot for (revision history
/// rows, the paper size and other parameters). Every one the template shows is declared, empty
/// when unset, because KiCad prints an undefined `${VAR}` as written.
pub fn text_variables(project: &Project, t: &Template, fields: &Fields) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    let mut put = |field: &str, value: &str| {
        let v = var(field);
        let name = &v[2..v.len() - 1];
        if !built_in_var(name) && (!value.is_empty() || !out.contains_key(name)) {
            out.insert(name.to_string(), serde_json::Value::String(value.to_string()));
        }
    };
    for o in &t.objects {
        if let Object::Text { text, .. } = o {
            let mut rest = text.as_str();
            while let Some(open) = rest.find('{') {
                let Some(close) = rest[open..].find('}') else { break };
                let field = &rest[open + 1..open + close];
                put(field, fields.get(field).unwrap_or(""));
                rest = &rest[open + close + 1..];
            }
        }
    }
    for p in project.params.iter().filter(|p| !p.value.trim().is_empty()) {
        put(&p.name, &p.value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{mm as nm, pt};

    #[test]
    fn templates_become_drawing_sheets() {
        let t = frame::built_in().into_iter().find(|t| t.name == "CopperCraft").unwrap();
        let text = worksheet(&Project::default(), &t, pt(nm(297.0), nm(210.0)));
        let parsed = crate::sexpr::parse(&text).unwrap();
        assert_eq!(parsed.head(), Some("kicad_wks"));
        for want in ["${TITLE}", "${REVISION}", "${ISSUE_DATE}", "${COMMENT1}", "${COMMENT2}", "${#} / ${##}", "${FILENAME}", "${SIZE}", "${REV1DATE}", "(bitmap", "\"DOCUMENT\""] {
            assert!(text.contains(want), "{want} missing");
        }
        for zone in ["\"1\"", "\"5\"", "\"A\"", "\"D\""] {
            assert!(!text.contains(zone), "unexpected reference label {zone}");
        }
        assert_eq!(var("Rev1 Note"), "${REV1NOTE}");
        assert_eq!(var("Drawn By"), "${COMMENT2}");

        // Every variable the template shows is declared, so an empty revision row stays blank.
        let mut p = Project::default();
        p.params.push(coppercraft_model::Param { name: "Rev1".into(), value: "A".into() });
        let mut f = Fields::default();
        f.set("Size", "A4");
        f.set("Rev1", "A");
        let vars = text_variables(&p, &t, &f);
        assert_eq!(vars["SIZE"], "A4");
        assert_eq!(vars["REV1"], "A");
        assert_eq!(vars["REV3BY"], "");
        assert!(!vars.contains_key("TITLE") && !vars.contains_key("COMMENT1"));
    }

    #[test]
    fn a_field_called_comments_is_written() {
        for n in 1..=9 {
            assert!(built_in_var(&format!("COMMENT{n}")), "COMMENT{n}");
        }
        for name in ["COMMENTS", "COMMENTARY", "COMMENT", "COMMENT0", "COMMENT10"] {
            assert!(!built_in_var(name), "{name}");
        }
        let t = frame::built_in().into_iter().find(|t| t.name == "CopperCraft").unwrap();
        let mut p = Project::default();
        p.params.push(coppercraft_model::Param { name: "Comments".into(), value: "Rev B notes".into() });
        p.params.push(coppercraft_model::Param { name: "Commentary".into(), value: "For review".into() });
        let vars = text_variables(&p, &t, &Fields::default());
        assert_eq!(vars["COMMENTS"], "Rev B notes");
        assert_eq!(vars["COMMENTARY"], "For review");
        assert!(!vars.contains_key("COMMENT1"));
    }

    #[test]
    fn a_title_column_becomes_a_drawing_sheet() {
        let t = frame::built_in().into_iter().find(|t| t.name == frame::NEW).unwrap();
        let mut p = Project { name: "Demo".into(), ..Default::default() };
        let params = [("Company", "Acme"), ("Note1", "All parts 0402."), ("Rev1", "A"), ("Rev1 Note", "First release")];
        p.params = params.map(|(name, value)| coppercraft_model::Param { name: name.into(), value: value.into() }).to_vec();
        p.sheets.push(coppercraft_model::sch::Sheet { name: "Main".into(), size: pt(nm(420.0), nm(297.0)), template: t.name.clone(), ..Default::default() }.into());
        let text = worksheet(&p, &t, p.sheets[0].size);
        crate::sexpr::parse(&text).unwrap();
        for want in ["${TITLE}", "${COMPANY}", "${PROJECTNAME}", "\"${#}\"", "of ${##}", "${FILENAME}", "All parts 0402.", "First release", "(bitmap", "(maxlen", "\"8\"", "\"F\""] {
            assert!(text.contains(want), "{want} missing");
        }
        for not in ["${COMMENT2}", "{Note", "Main"] {
            assert!(!text.contains(not), "{not} is there");
        }
    }
}
