//! Schematic depth: sheet size and title block, ports, sheet symbols and their entries,
//! buses, text and directives, generic property edits, and the net identifier scope.

use super::{Len, P, push_sch, sheet_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_connect::spelling::same;
use coppercraft_model::geom::{Point, mil, pt};
use coppercraft_model::{Id, Param, sch};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_SHEET_SET, &SCH_PORT, &SCH_SHEET_SYMBOL, &SCH_SHEET_FROM_SYMBOL, &SCH_SYMBOL_FROM_SHEET, &SCH_SHEET_ENTRY, &SCH_SHEET_ENTRY_SET, &SCH_SHEET_ENTRY_MOVE, &SCH_SHEET_ENTRY_REMOVE, &SCH_SYNC_ENTRIES, &EDIT_TO_FRONT, &EDIT_TO_BACK, &SCH_BUS, &SCH_BUS_ENTRY, &SCH_TEXT, &SCH_SET_PROPERTY, &SCH_NET_SCOPE, &SCH_NET_NAMING]
}

// ---- sheet size and title block

/// Set (or add) a parameter, matching the name without regard to case.
pub(crate) fn set_param(params: &mut Vec<Param>, name: &str, value: String) {
    match params.iter_mut().find(|p| p.name.eq_ignore_ascii_case(name)) {
        Some(p) => p.value = value,
        None => params.push(Param { name: name.into(), value }),
    }
}

/// Fields shared by `sch.sheet.add` and `sch.sheet.set`.
#[derive(Deserialize, Default)]
pub(crate) struct SheetFields {
    /// A4, A3, A2, A1, A0, A, B, C, D or E (Letter, Tabloid).
    pub size: Option<String>,
    /// landscape or portrait.
    pub orientation: Option<String>,
    /// A sheet template name (sch.sheet.template.list).
    pub template: Option<String>,
    pub width: Option<Len>,
    pub height: Option<Len>,
    /// How many zones run across (X Region Count) and down (Y Region Count); 0 for the template's.
    pub x_zones: Option<u32>,
    pub y_zones: Option<u32>,
    /// The zone strip width (Altium's Margin Width); 0 for the template's.
    pub margin: Option<Len>,
    /// The border colour as #RRGGBB, or null for the template's.
    #[serde(default, deserialize_with = "given")]
    pub border_color: Option<Value>,
    /// The paper's colour as #RRGGBB (Altium's Sheet Color), or null for the usual cream.
    #[serde(default, alias = "sheet_colour", deserialize_with = "given")]
    pub sheet_color: Option<Value>,
    /// Draw the border lines (default true).
    pub show_border: Option<bool>,
    /// Draw the zone numbers and letters around the border (default true).
    #[serde(alias = "show_reference_zones")]
    pub show_zones: Option<bool>,
    /// The document font pin names and numbers are drawn in: "stroke" or a bundled family.
    pub font: Option<String>,
    /// The document font's height.
    pub font_size: Option<Len>,
    pub title: Option<String>,
    /// A line or two under the title.
    pub subtitle: Option<String>,
    /// The numbered drawing notes; a new list replaces the old one.
    pub notes: Option<Vec<String>>,
    /// The revision history, oldest first; a new list replaces the old one.
    pub revisions: Option<Vec<super::frames::Revision>>,
    pub rev: Option<String>,
    pub drawn_by: Option<String>,
    pub checked_by: Option<String>,
    /// The document number.
    pub number: Option<String>,
    pub date: Option<String>,
    pub company: Option<String>,
    /// Any other title block or sheet parameters.
    #[serde(default)]
    pub params: Vec<Param>,
    /// Names of sheet parameters to take away.
    #[serde(default)]
    pub remove_params: Vec<String>,
}

/// A value that was given, where `null` is one too: it clears, and only a missing key means unchanged.
fn given<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

pub(crate) fn apply_sheet_fields(templates: &[coppercraft_model::frame::Template], sheet: &mut sch::Sheet, f: SheetFields) -> Result<()> {
    use coppercraft_model::frame::{self, Orientation};
    let orientation = match &f.orientation {
        Some(o) => Some(Orientation::parse(o).ok_or_else(|| Error::Refused(format!("`{o}` is not an orientation: use landscape or portrait")))?),
        None => None,
    };
    if let Some(name) = &f.size {
        let paper = frame::paper_named(name).ok_or_else(|| Error::Refused(format!("`{name}` is not a sheet size (A4 A3 A2 A1 A0, ANSI A B C D E, Letter, Tabloid, or give width and height)")))?;
        sheet.size = frame::paper_size(paper, orientation.unwrap_or_else(|| if sheet.size == Point::ZERO { Orientation::Landscape } else { Orientation::of(sheet.size) }));
    } else if let Some(o) = orientation
        && Orientation::of(sheet.size) != o
    {
        sheet.size = Point { x: sheet.size.y, y: sheet.size.x };
    }
    if let Some(t) = &f.template {
        let found = frame::find(templates, t).cloned().ok_or_else(|| {
            let names: Vec<&str> = templates.iter().map(|t| t.name.as_str()).collect();
            Error::Refused(format!("there is no sheet template `{t}`; the project has {} (or add a .ccsheet to the project's templates folder)", names.join(", ")))
        })?;
        sheet.template = if found.name == frame::DEFAULT { String::new() } else { found.name };
    }
    if let Some(w) = f.width {
        sheet.size.x = w.0;
    }
    if let Some(h) = f.height {
        sheet.size.y = h.0;
    }
    if let Some(name) = &f.font {
        sheet.system_font.face = super::board::font_arg(&sheet.system_font.face, Some(name), None, None)?;
    }
    if let Some(h) = f.font_size {
        sheet.system_font.size = h.0.max(0);
    }
    if let Some(n) = f.x_zones {
        sheet.frame.x_zones = n;
    }
    if let Some(n) = f.y_zones {
        sheet.frame.y_zones = n;
    }
    if let Some(m) = f.margin {
        sheet.frame.margin = m.0.max(0);
    }
    if let Some(c) = &f.border_color {
        sheet.frame.border_color = colour(c)?;
    }
    super::frames::set_display(sheet, f.sheet_color.as_ref(), f.show_border, f.show_zones, &f.remove_params)?;
    for (name, value) in [("Title", f.title), ("Rev", f.rev), ("DrawnBy", f.drawn_by), ("CheckedBy", f.checked_by), ("DocumentNumber", f.number), ("Date", f.date), ("Company", f.company)] {
        if let Some(v) = value {
            set_param(&mut sheet.params, name, v);
        }
    }
    super::frames::set_lists(&mut sheet.params, f.subtitle, f.notes, f.revisions);
    for p in f.params {
        set_param(&mut sheet.params, &p.name, p.value);
    }
    Ok(())
}

cmd!(SCH_SHEET_SET, "sch.sheet.set", "Sheet Options", "Set a sheet's name, paper (`size`: A4 A3 A2 A1 A0 or ANSI A B C D E, also Letter and Tabloid; or `width` and `height`), `orientation` (landscape or portrait), `x_zones`, `y_zones` and `margin` (the zone count across, down and the zone strip width; 0 keeps the template's), `border_color` and `sheet_color` (the border's and the paper's colour, #RRGGBB or null for the usual one), `show_border` and `show_zones` (false leaves out the border lines or the zone numbers and letters), `params` ([{name, value}] sets any other sheet parameter) and `remove_params` ([names] takes parameters away), the document font (`font`: stroke or a bundled family, `font_size`), `template` (the border and title block, see sch.sheet.template.list) and title block parameters (`title`, `subtitle`, `number`, `rev`, `drawn_by`, `checked_by`, `date`, `company`, or any `params`), `notes` ([\"text\", ...], numbered in order) and `revisions` ([{rev, date, note, by}], oldest first); a new list replaces the old one and [] clears it. A sheet parameter wins over the project parameter of the same name; leave Revision and Date unset to get them from version control and the last save.", edits: true,
    example: json!({"sheet": 0, "size": "A3", "orientation": "landscape", "template": "Standard", "title": "Power", "drawn_by": "AB"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize, name: Option<String>, #[serde(flatten)] f: SheetFields }
        let a: A = params("sch.sheet.set", v)?;
        let templates = coppercraft_model::frame::templates(&s.project);
        if let Some(n) = a.name {
            super::top_sheet::rename(s, a.sheet, n)?;
        }
        let sh = sheet_mut(s, a.sheet)?;
        apply_sheet_fields(&templates, sh, a.f)?;
        Ok(super::frames::sheet_json(sh))
    });

// ---- ports and sheet symbols

cmd!(SCH_PORT, "sch.place.port", "Port", "Place a port named `name`. `io` is unspecified, input, output or bidirectional. `hold` says which end sits on `at`: \"left\" (the usual end) or \"right\" (the far end: the right end of a horizontal port, the top of a vertical one). Left out, the right end is held at a wire end or a visible pin's wiring end whose wire or pin body runs to the right of `at` (with no wire to the left), so the port lies off it; otherwise the left end is held. A horizontal port runs `width` from its left end to its right; a vertical one `width` from its bottom end to its top. `width` defaults to fit the name (at least 400mil, in 100mil steps). Ports join the sheet entry of the same name on the sheet above, and with scope Global they join by name everywhere. An overbar (active low) is written `~{FAULT}`, `~FAULT` for the whole name, or Altium's `F\\A\\U\\L\\T\\` or `/F/A/U/L/T`.", edits: true,
    example: json!({"sheet": 1, "at": ["500mil", "1000mil"], "name": "SIG", "io": "bidirectional"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, name: String, #[serde(default)] io: sch::PortIo, width: Option<Len>, height: Option<Len>, #[serde(default)] vertical: bool, hold: Option<String> }
        let a: A = params("sch.place.port", v)?;
        if a.name.trim().is_empty() {
            return Err(Error::Refused("a port needs a name".into()));
        }
        let (width, height) = (a.width.map_or_else(|| sch::Port::fit_width(&a.name), |l| l.0), a.height.map_or(mil(100.0), |l| l.0));
        if width <= 0 || height <= 0 { return Err(Error::Refused("the port's `width` and `height` must be more than 0".into())); }
        let hold = match a.hold.as_deref() {
            Some(s) => Some(crate::sch_snap::PortHold::parse(s).ok_or_else(|| Error::Refused(format!("`hold` is \"left\" or \"right\", not \"{s}\"")))?),
            None => None,
        };
        let at = crate::sch_snap::port_place(s.project.sheets.get(a.sheet).map(|x| &**x), a.at.pt(), width, a.vertical, hold);
        push_sch(s, a.sheet, sch::Kind::Port(sch::Port { at, name: a.name, io: a.io, width, height, vertical: a.vertical, ..Default::default() }))
    });

/// The sheet index for a `child_sheet` given as an index or a name.
fn find_sheet(s: &Session, v: &Value) -> Result<usize> {
    match v {
        Value::Number(n) => n.as_u64().map(|i| i as usize).filter(|i| *i < s.project.sheets.len()).ok_or_else(|| Error::Refused(format!("no sheet {n}"))),
        Value::String(name) => s.project.sheets.iter().position(|x| x.name.eq_ignore_ascii_case(name)).ok_or_else(|| Error::Refused(format!("no sheet named `{name}`"))),
        _ => Err(Error::Refused("`child_sheet` is a sheet index or name".into())),
    }
}

/// The ports on `sheet`, one for each name.
fn unique_ports(sheet: &sch::Sheet) -> Vec<(String, sch::PortIo)> {
    let mut seen: Vec<(String, sch::PortIo)> = vec![];
    for item in &sheet.items {
        if let sch::Kind::Port(p) = &item.kind
            && !seen.iter().any(|(n, _)| *n == p.name)
        {
            seen.push((p.name.clone(), p.io));
        }
    }
    seen
}

/// The ending of a sheet's file: Altium's in a design that came from Altium and goes back there.
pub(super) fn file_ending(p: &coppercraft_model::Project) -> &'static str {
    if p.altium.is_some() { "SchDoc" } else { "ccsch" }
}

/// The file name of a new sheet called `name`.
pub fn file_name(p: &coppercraft_model::Project, name: &str) -> String {
    format!("{name}.{}", file_ending(p))
}

cmd!(SCH_SHEET_SYMBOL, "sch.place.sheet_symbol", "Sheet Symbol", "Place a sheet symbol for `child_sheet` (index or name) with its top left corner at `at`. A sheet entry is made for each port on the child sheet (inputs and bidirectional ports on the left, outputs on the right); `size` defaults to fit them. Without `child_sheet`, give `name`, `file` and `entries` yourself. Set `create_child` to also create the named sheet in the same undo step. Place several symbols for one child sheet, or name one `Repeat(Name, 1, 4)`, to use its circuit several times: each use gets its own parts (R1.1, R1.2).", edits: true,
    example: json!({"sheet": 0, "at": ["1600mil", "1400mil"], "child_sheet": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, size: Option<P>, name: Option<String>, file: Option<String>, child_sheet: Option<Value>, #[serde(default)] create_child: bool, #[serde(default)] entries: Vec<EntryArgs> }
        let a: A = params("sch.place.sheet_symbol", v)?;
        if a.create_child && a.child_sheet.is_some() {
            return Err(Error::Refused("choose either an existing child sheet or create a new one".into()));
        }
        let (mut name, mut file) = (a.name.unwrap_or_default(), a.file.unwrap_or_default());
        if a.create_child && file.is_empty() {
            file = file_name(&s.project, coppercraft_connect::channels::symbol_name(&name));
        }
        let mut entries: Vec<sch::SheetEntry> = a.entries.into_iter().map(EntryArgs::entry).collect::<Result<Vec<_>>>()?;
        if let Some(c) = &a.child_sheet {
            let ci = find_sheet(s, c)?;
            if ci == a.sheet {
                return Err(Error::Refused("a sheet cannot contain its own sheet symbol".into()));
            }
            let child = &s.project.sheets[ci];
            if name.is_empty() {
                name = child.name.clone();
            }
            if file.is_empty() {
                file = child.file.clone();
            }
            if entries.is_empty() {
                let seen = unique_ports(child);
                let (mut left, mut right) = (0, 0);
                for (n, io) in seen {
                    let (side, slot) = if io == sch::PortIo::Output { (sch::Side::Right, &mut right) } else { (sch::Side::Left, &mut left) };
                    *slot += 1;
                    entries.push(sch::SheetEntry { name: n, side, offset: mil(200.0 * *slot as f64), io, ..Default::default() });
                }
            }
        }
        if name.trim().is_empty() {
            return Err(Error::Refused("give a `child_sheet`, or a `name` for the symbol".into()));
        }
        let rows = entries.iter().filter(|e| e.side == sch::Side::Left).count().max(entries.iter().filter(|e| e.side == sch::Side::Right).count());
        let given_size = a.size.map(P::pt);
        if let Some(p) = given_size && (p.x <= 0 || p.y <= 0) { return Err(Error::Refused("the symbol's `size` must be more than 0 both ways".into())); }
        let reach = |upright: bool| entries.iter().filter(|e| matches!(e.side, sch::Side::Left | sch::Side::Right) == upright).map(|e| e.offset).max().unwrap_or(0);
        let size = given_size.unwrap_or_else(|| pt(mil(2000.0).max(reach(false)), mil((200.0 * (rows as f64 + 1.0)).max(800.0)).max(reach(true))));
        for e in &entries {
            let limit = if matches!(e.side, sch::Side::Left | sch::Side::Right) { size.y } else { size.x };
            if e.offset < 0 || e.offset > limit { return Err(Error::Refused(format!("entry {}: offset is outside the symbol (0 to {limit} nm)", e.name))); }
        }
        let n = entries.len();
        let r = push_sch(s, a.sheet, sch::Kind::SheetSymbol(sch::SheetSymbol { at: a.at.pt(), size, name, file, entries, ..Default::default() }))?;
        if a.create_child {
            let child = (SCH_SHEET_FROM_SYMBOL.run)(s, json!({"sheet": a.sheet, "id": r["id"]}))?;
            return Ok(json!({"id": r["id"], "entries": n, "child_sheet": child["sheet"]}));
        }
        Ok(json!({"id": r["id"], "entries": n}))
    });

cmd!(SCH_SHEET_FROM_SYMBOL, "sch.design.create_sheet_from_symbol", "Create Sheet From Sheet Symbol", "Make the sheet a sheet symbol stands for: a new sheet named after the symbol (`id` on `sheet`) with a port for every sheet entry, inputs on the left and outputs on the right. Refuses when a sheet with that name exists.", edits: true,
    example: json!({"sheet": 0, "id": 12}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64 }
        let a: A = params("sch.design.create_sheet_from_symbol", v)?;
        let ss = match s.project.sheets.get(a.sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(a.id))).map(|i| &i.kind) {
            Some(sch::Kind::SheetSymbol(x)) => x.clone(),
            _ => return Err(Error::Refused(format!("item {} on sheet {} is not a sheet symbol (sch.place.sheet_symbol makes one)", a.id, a.sheet))),
        };
        if ss.name.trim().is_empty() {
            return Err(Error::Refused("the sheet symbol has no name; set one first (sch.set_property {\"name\": \"name\"})".into()));
        }
        if coppercraft_connect::child_sheet(&s.project, &ss).is_some() {
            return Err(Error::Refused(format!("a sheet for {} already exists; open it, or rename the symbol to make another", ss.name)));
        }
        let name = coppercraft_connect::channels::symbol_name(&ss.name).to_string();
        let id = s.project.new_id();
        let file = if ss.file.is_empty() { file_name(&s.project, &name) } else { ss.file.clone() };
        // The child looks like its parent: the same paper and title block.
        let (size, template) = (s.project.sheets[a.sheet].size, s.project.sheets[a.sheet].template.clone());
        s.project.sheets.push(sch::Sheet { id, name, file, size, template, ..Default::default() }.into());
        let child = s.project.sheets.len() - 1;
        let (mut l, mut r) = (0, 0);
        for e in &ss.entries {
            let out = e.io == sch::PortIo::Output;
            let slot = if out { &mut r } else { &mut l };
            *slot += 1;
            let at = pt(mil(if out { 3000.0 } else { 1000.0 }), mil(4000.0 - 200.0 * *slot as f64));
            push_sch(s, child, sch::Kind::Port(sch::Port { at, name: coppercraft_connect::channels::port_name(&e.name).into(), io: e.io, width: sch::Port::fit_width(coppercraft_connect::channels::port_name(&e.name)).max(mil(600.0)), height: mil(100.0), vertical: false, ..Default::default() }))?;
        }
        Ok(json!({"sheet": child, "ports": ss.entries.len()}))
    });

cmd!(SCH_SYMBOL_FROM_SHEET, "sch.design.create_symbol_from_sheet", "Create Sheet Symbol From Sheet", "Place a sheet symbol on `sheet` at `at` for the sheet `child_sheet`, with an entry for each of its ports (the same as sch.place.sheet_symbol with a child sheet).", edits: true,
    example: json!({"sheet": 0, "at": ["1600mil", "1400mil"], "child_sheet": "Power"}),
    run: |s, v| (SCH_SHEET_SYMBOL.run)(s, v));

#[derive(Deserialize)]
struct EntryArgs {
    name: String,
    #[serde(default = "left")]
    side: sch::Side,
    offset: Len,
    #[serde(default)]
    io: sch::PortIo,
}
fn left() -> sch::Side {
    sch::Side::Left
}
impl EntryArgs {
    fn entry(self) -> Result<sch::SheetEntry> {
        if self.name.trim().is_empty() { return Err(Error::Refused("a sheet entry needs a name".into())); }
        Ok(sch::SheetEntry { name: self.name, side: self.side, offset: self.offset.0, io: self.io, ..Default::default() })
    }
}

cmd!(SCH_SHEET_ENTRY, "sch.place.sheet_entry", "Sheet Entry", "Add an entry to the sheet symbol `id` on `sheet`. `offset` runs down the left or right side from the symbol's top, or along the top or bottom from its left edge. An overbar (active low) is written `~{FAULT}`, `~FAULT` for the whole name, or Altium's `F\\A\\U\\L\\T\\` or `/F/A/U/L/T`.", edits: true,
    example: json!({"sheet": 0, "id": 12, "name": "SIG", "side": "left", "offset": "200mil", "io": "input"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, #[serde(flatten)] e: EntryArgs }
        let a: A = params("sch.place.sheet_entry", v)?;
        let e = a.e.entry()?;
        let item = sheet_mut(s, a.sheet)?.items.iter_mut().find(|i| i.id == Id(a.id)).ok_or_else(|| Error::Refused(format!("no item {} on sheet {}", a.id, a.sheet)))?;
        let sch::Kind::SheetSymbol(ss) = &mut item.kind else { return Err(Error::Refused(format!("item {} is not a sheet symbol", a.id))) };
        if ss.entries.iter().any(|x| x.name.eq_ignore_ascii_case(&e.name)) {
            return Err(Error::Refused(format!("the symbol already has an entry {}", e.name)));
        }
        let limit = if matches!(e.side, sch::Side::Left | sch::Side::Right) { ss.size.y } else { ss.size.x };
        if e.offset < 0 || e.offset > limit {
            return Err(Error::Refused(format!("offset is outside the symbol (0 to {limit} nm)")));
        }
        ss.entries.push(e);
        Ok(json!({}))
    });

/// A sheet symbol on `sheet` by id, with the refusal a stranger can act on.
fn entry_symbol_mut(s: &mut Session, sheet: usize, id: u64) -> Result<&mut sch::SheetSymbol> {
    let item = sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id))
        .ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    match &mut item.kind {
        sch::Kind::SheetSymbol(symbol) => Ok(symbol),
        _ => Err(Error::Refused(format!("item {id} is not a sheet symbol (sch.place.sheet_symbol makes one)"))),
    }
}

/// The index of the entry named `name` on `symbol`, or a refusal naming the entries there are.
/// `at` picks one of several that share the name.
fn entry_index(symbol: &sch::SheetSymbol, name: &str, at: Option<usize>) -> Result<usize> {
    let wanted = name.trim();
    if let Some(i) = at {
        return match symbol.entries.get(i) {
            Some(e) if e.name.eq_ignore_ascii_case(wanted) => Ok(i),
            _ => Err(Error::Refused(format!("entry {i} of sheet symbol {} is not `{wanted}` (leave index out to go by the name alone)", symbol.name))),
        };
    }
    if let Some(i) = symbol.entries.iter().position(|e| e.name == wanted)
        .or_else(|| symbol.entries.iter().position(|e| e.name.eq_ignore_ascii_case(wanted)))
    {
        return Ok(i);
    }
    let there: Vec<&str> = symbol.entries.iter().map(|e| e.name.as_str()).collect();
    let names = if there.is_empty() { "it has no entries (sch.place.sheet_entry adds one)".to_string() } else { format!("its entries are {} (use one of those names)", there.join(", ")) };
    Err(Error::Refused(format!("sheet symbol {} has no entry `{name}`: {names}", symbol.name)))
}

fn side_name(side: sch::Side) -> &'static str {
    match side {
        sch::Side::Left => "left",
        sch::Side::Right => "right",
        sch::Side::Top => "top",
        sch::Side::Bottom => "bottom",
    }
}

cmd!(SCH_SHEET_ENTRY_SET, "sch.sheet_entry.set", "Edit Sheet Entry", "Change the name or direction of an existing sheet entry. Give the parent sheet index, the sheet symbol id, and the entry's zero-based index. Attached wires stay at the entry's edge point. Child ports can be updated separately.", edits: true,
    example: json!({"sheet": 0, "id": 12, "entry": 0, "name": "ENABLE", "io": "input"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, entry: usize, name: Option<String>, io: Option<sch::PortIo> }
        let a: A = params("sch.sheet_entry.set", v)?;
        let symbol = entry_symbol_mut(s, a.sheet, a.id)?;
        if a.entry >= symbol.entries.len() {
            return Err(Error::Refused(format!("{} has no entry at index {}", symbol.name, a.entry)));
        }
        let new_name = a.name.as_deref().map(str::trim);
        if let Some(name) = new_name
            && (name.is_empty() || symbol.entries.iter().enumerate().any(|(i, e)| i != a.entry && e.name.eq_ignore_ascii_case(name)))
        {
            return Err(Error::Refused(format!("give the entry a non-empty name that is unique on {}", symbol.name)));
        }
        let entry = &mut symbol.entries[a.entry];
        if let Some(name) = new_name {
            entry.name = name.to_string();
        }
        if let Some(io) = a.io {
            entry.io = io;
        }
        Ok(json!({"name": entry.name, "io": entry.io}))
    });

cmd!(SCH_SHEET_ENTRY_MOVE, "sch.sheet_entry.move", "Move Sheet Entry", "Move a sheet entry to another place on its sheet symbol's edge. Name the symbol with `sheet` and `id`, the entry with `entry`, and where it goes with `side` and `offset`. `offset` runs down the left or right side from the symbol's top, or along the top or bottom from its left edge. It refuses if another entry is already at that place. A wire on the entry stays where it was.", edits: true,
    example: json!({"sheet": 0, "id": 12, "entry": "SIG", "side": "left", "offset": "400mil"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, entry: String, index: Option<usize>, side: sch::Side, offset: Len }
        let a: A = params("sch.sheet_entry.move", v)?;
        let symbol = entry_symbol_mut(s, a.sheet, a.id)?;
        let index = entry_index(symbol, &a.entry, a.index)?;
        let limit = if matches!(a.side, sch::Side::Left | sch::Side::Right) { symbol.size.y } else { symbol.size.x };
        if a.offset.0 < 0 || a.offset.0 > limit {
            return Err(Error::Refused(format!("offset is outside {} (0 to {limit} nm)", symbol.name)));
        }
        if let Some((_, other)) = symbol.entries.iter().enumerate().find(|(i, e)| *i != index && e.side == a.side && e.offset == a.offset.0) {
            let name = &symbol.entries[index].name;
            return Err(Error::Refused(format!("sheet entry {name} cannot move there: {} is already on the {} side of {} at {:.2}mm; move {} first or pick another place", other.name, side_name(a.side), symbol.name, a.offset.0 as f64 / 1_000_000.0, other.name)));
        }
        let entry = &mut symbol.entries[index];
        entry.side = a.side;
        entry.offset = a.offset.0;
        Ok(json!({"entry": entry.name.as_str(), "side": entry.side, "offset": entry.offset}))
    });

cmd!(SCH_SHEET_ENTRY_REMOVE, "sch.sheet_entry.remove", "Remove Sheet Entry", "Remove a sheet entry from a sheet symbol. Name the symbol with `sheet` and `id`, and the entry with `entry` (its name). A wire on the entry stays where it was, and the child sheet keeps its port.", edits: true,
    example: json!({"sheet": 0, "id": 12, "entry": "SIG"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, entry: String, index: Option<usize> }
        let a: A = params("sch.sheet_entry.remove", v)?;
        let symbol = entry_symbol_mut(s, a.sheet, a.id)?;
        let index = entry_index(symbol, &a.entry, a.index)?;
        let name = symbol.entries.remove(index).name;
        Ok(json!({"entry": name}))
    });

cmd!(SCH_SYNC_ENTRIES, "sch.design.synchronize_sheet_entries_and_ports", "Synchronize Sheet Entries and Ports", "Make sheet symbols and their sheets agree: a port on a child sheet with no entry of that name on its symbol gets a new entry, and an entry with no port of that name on the child sheet gets a new port. `direction` is both (default), entries (only add entries) or ports (only add ports). Limit it to one symbol with `sheet` and `id`. With `report_only` nothing changes and the result lists what does not match.", edits: true,
    example: json!({"direction": "both"}),
    run: |s, v| {
        #[derive(Deserialize, Default)]
        struct A { sheet: Option<usize>, id: Option<u64>, #[serde(default)] direction: Option<String>, #[serde(default)] report_only: bool }
        let a: A = params("sch.design.synchronize_sheet_entries_and_ports", v)?;
        let dir = a.direction.as_deref().unwrap_or("both").to_lowercase();
        let (want_entries, want_ports) = match dir.as_str() {
            "both" => (true, true),
            "entries" => (true, false),
            "ports" => (false, true),
            d => return Err(Error::Refused(format!("direction `{d}` is not one of both, entries, ports"))),
        };
        // (sheet, id, child) for every sheet symbol in scope.
        let mut symbols = vec![];
        let mut unmatched = vec![];
        for (si, sh) in s.project.sheets.iter().enumerate() {
            if a.sheet.is_some_and(|x| x != si) {
                continue;
            }
            for it in &sh.items {
                let sch::Kind::SheetSymbol(ss) = &it.kind else { continue };
                if a.id.is_some_and(|x| x != it.id.0) {
                    continue;
                }
                match coppercraft_connect::child_sheet(&s.project, ss) {
                    Some(c) => symbols.push((si, it.id, c)),
                    None => unmatched.push(json!({"sheet": si, "id": it.id.0, "symbol": ss.name, "problem": "no sheet for this symbol (sch.design.create_sheet_from_symbol makes one)"})),
                }
            }
        }
        if a.id.is_some() && symbols.is_empty() && unmatched.is_empty() {
            return Err(Error::Refused(format!("no sheet symbol {} (give `sheet` and the symbol's `id`)", a.id.unwrap_or(0))));
        }
        let (mut entries_added, mut ports_added) = (vec![], vec![]);
        // Fill child sheets first so every symbol sees the same ports, even if another
        // symbol for that child contributes a missing port later in the list.
        if want_ports && !a.report_only {
            for &(si, id, ci) in &symbols {
                let Some(sch::Kind::SheetSymbol(ss)) = s.project.sheets[si].items.iter().find(|i| i.id == id).map(|i| &i.kind) else { continue };
                let mut names = std::collections::BTreeSet::new();
                let mut low = None;
                for item in &s.project.sheets[ci].items {
                    if let sch::Kind::Port(p) = &item.kind {
                        names.insert(p.name.as_str());
                        low = Some(low.map_or(p.at.y, |y: i64| y.min(p.at.y)));
                    }
                }
                let missing: Vec<_> = ss.entries.iter().filter(|e| names.insert(coppercraft_connect::channels::port_name(&e.name))).cloned().collect();
                let low = low.unwrap_or(mil(4200.0));
                // New ports go in a column at the left, below the ports already there.
                for (k, e) in missing.into_iter().enumerate() {
                    let at = pt(mil(1000.0), (low - mil(200.0) * (k as i64 + 1)).max(mil(200.0)));
                    let r = push_sch(s, ci, sch::Kind::Port(sch::Port { at, name: coppercraft_connect::channels::port_name(&e.name).into(), io: e.io, width: sch::Port::fit_width(coppercraft_connect::channels::port_name(&e.name)).max(mil(600.0)), height: mil(100.0), vertical: false, ..Default::default() }))?;
                    ports_added.push(json!({"sheet": ci, "id": r["id"], "name": coppercraft_connect::channels::port_name(&e.name)}));
                }
            }
        }
        for (si, id, ci) in symbols {
            let ports = unique_ports(&s.project.sheets[ci]);
            let Some(sch::Kind::SheetSymbol(ss)) = s.project.sheets[si].items.iter().find(|i| i.id == id).map(|i| i.kind.clone()) else { continue };
            let missing_entries: Vec<_> = ports.iter().filter(|(n, _)| !ss.entries.iter().any(|e| coppercraft_connect::channels::port_name(&e.name) == *n)).cloned().collect();
            for (n, _) in missing_entries.iter().filter(|_| a.report_only || !want_entries) {
                unmatched.push(json!({"sheet": si, "id": id.0, "symbol": ss.name, "name": n, "problem": "port with no sheet entry"}));
            }
            if a.report_only || !want_ports {
                for e in ss.entries.iter().filter(|e| !ports.iter().any(|(n, _)| *n == coppercraft_connect::channels::port_name(&e.name))) {
                    unmatched.push(json!({"sheet": si, "id": id.0, "symbol": ss.name, "name": e.name, "problem": "sheet entry with no port"}));
                }
            }
            if a.report_only {
                continue;
            }
            if want_entries && !missing_entries.is_empty() {
                let item = s.project.sheets[si].items.iter_mut().find(|i| i.id == id).expect("found above");
                let sch::Kind::SheetSymbol(ss) = &mut item.kind else { unreachable!() };
                for (n, io) in missing_entries {
                    let side = if io == sch::PortIo::Output { sch::Side::Right } else { sch::Side::Left };
                    let last = ss.entries.iter().filter(|e| e.side == side).map(|e| e.offset).max().unwrap_or(0);
                    let offset = last + mil(200.0);
                    ss.size.y = ss.size.y.max(offset + mil(200.0));
                    ss.entries.push(sch::SheetEntry { name: n.clone(), side, offset, io, ..Default::default() });
                    entries_added.push(json!({"sheet": si, "id": id.0, "name": n}));
                }
            }
        }
        if a.report_only {
            return Ok(json!({"unmatched": unmatched}));
        }
        Ok(json!({"entries_added": entries_added, "ports_added": ports_added, "unmatched": unmatched}))
    });

/// Move the schematic `items` (or the selection) to the end of their sheet's list (drawn last,
/// on top) or to the start (drawn first, underneath).
fn restack(s: &mut Session, v: Value, id: &str, front: bool) -> Result<Value> {
    let t: super::Targets = params(id, v)?;
    let sel = super::targets(s, t)?;
    let mut moved = 0;
    for (si, sh) in s.project.sheets.iter_mut().enumerate() {
        let ids: Vec<u64> = sel.iter().filter_map(|x| match *x { crate::Sel::Sheet { sheet, id } if sheet == si => Some(id), _ => None }).collect();
        if ids.is_empty() {
            continue;
        }
        let (mut picked, rest): (Vec<coppercraft_model::Shared<sch::Item>>, Vec<coppercraft_model::Shared<sch::Item>>) = std::mem::take(&mut sh.items).into_iter().partition(|i| ids.contains(&i.id.0));
        moved += picked.len();
        sh.items = if front { rest.into_iter().chain(picked.drain(..)).collect() } else { picked.into_iter().chain(rest).collect() };
    }
    if moved == 0 {
        return Err(Error::Refused("select schematic objects first; board objects have no drawing order".into()));
    }
    Ok(json!({"moved": moved}))
}

cmd!(EDIT_TO_FRONT, "edit.move.bring_to_front", "Bring To Front", "Draw the schematic `items` (or the selection) on top of everything else on their sheet, for example a part over a filled rectangle.", edits: true,
    example: json!({"items": [{"in": "sheet", "sheet": 0, "id": 12}]}),
    run: |s, v| restack(s, v, "edit.move.bring_to_front", true));

cmd!(EDIT_TO_BACK, "edit.move.send_to_back", "Send To Back", "Draw the schematic `items` (or the selection) underneath everything else on their sheet, for example a filled rectangle behind the parts in it.", edits: true,
    example: json!({"items": [{"in": "sheet", "sheet": 0, "id": 12}]}),
    run: |s, v| restack(s, v, "edit.move.send_to_back", false));

// ---- buses

cmd!(SCH_BUS, "sch.place.bus", "Bus", "Place a bus through `points`. Name it with a net label such as `D[0..7]`, or give a port or sheet entry a name like that: it stands for D0 to D7.", edits: true,
    example: json!({"sheet": 0, "points": [["1500mil", "900mil"], ["1500mil", "600mil"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, width: Option<Value>, color: Option<Value> }
        let a: A = params("sch.place.bus", v)?;
        let style = line_style(&a.width, &a.color)?;
        if a.points.len() < 2 {
            return Err(Error::Refused("a bus needs two points".into()));
        }
        push_sch(s, a.sheet, sch::Kind::Bus { points: a.points.into_iter().map(P::pt).collect(), style })
    });

cmd!(SCH_BUS_ENTRY, "sch.place.bus_entry", "Bus Entry", "Place a 45 degree bus entry whose first end is at `at` (put it on the wire) and whose other end is 100 mil away in `dir` (down_right, up_right, down_left, up_left; default down_right) where it meets the bus.", edits: true,
    example: json!({"sheet": 0, "at": ["1400mil", "1000mil"], "dir": "down_right"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, #[serde(default)] dir: Option<String> }
        let a: A = params("sch.place.bus_entry", v)?;
        let (dx, dy) = match a.dir.as_deref().unwrap_or("down_right") {
            "down_right" => (1.0, -1.0),
            "up_right" => (1.0, 1.0),
            "down_left" => (-1.0, -1.0),
            "up_left" => (-1.0, 1.0),
            other => return Err(Error::Refused(format!("`{other}` is not a direction (down_right, up_right, down_left, up_left)"))),
        };
        let at = a.at.pt();
        push_sch(s, a.sheet, sch::Kind::BusEntry { a: at, b: pt(at.x + mil(100.0 * dx), at.y + mil(100.0 * dy)) })
    });

// ---- text, directives, properties

cmd!(SCH_TEXT, "sch.place.text", "Text", "Place a text string. `size` is its height (default 1.8mm, as all schematic text). `font` is \"stroke\" (the schematic default) or a bundled family (Inter, JetBrains Mono, Liberation Sans), with `bold` and `italic`.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "2000mil"], "text": "Power input", "size": "1.8mm", "font": "Liberation Sans"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, text: String, size: Option<Len>, #[serde(default)] angle: f64, font: Option<String>, bold: Option<bool>, italic: Option<bool> }
        let a: A = params("sch.place.text", v)?;
        if a.text.trim().is_empty() { return Err(Error::Refused("give `text`, the words to place".into())); }
        let size = a.size.map_or(coppercraft_model::sch_look::TEXT_H, |l| l.0);
        if size <= 0 { return Err(Error::Refused("the text `size` must be more than 0, such as \"1.8mm\"".into())); }
        let font = super::board::font_arg(&Default::default(), a.font.as_deref(), a.bold, a.italic)?;
        push_sch(s, a.sheet, sch::Kind::Text(sch::Text { at: a.at.pt(), text: a.text, size, angle: a.angle, justify: sch::Justify::BottomLeft, font }))
    });

/// Set a wire or bus `width` or `colour`. The kind's default width is stored as nothing,
/// so a wire left at Small keeps the file line it had.
fn line_prop(style: &mut sch::LineStyle, default: sch::LineWidth, key: &str, v: &Value) -> Result<()> {
    match key {
        "width" | "line_width" => style.width = line_width(v)?.filter(|w| *w != default),
        "colour" | "color" => style.color = colour(v)?,
        _ => return Err(Error::Refused(format!("a wire or bus has no property `{key}` (it has width: Smallest, Small, Medium, Large or null; and colour: #RRGGBB or null; move or redraw it for the rest)"))),
    }
    Ok(())
}

/// A wire or bus width: Smallest, Small, Medium or Large, or null for the default.
pub(super) fn line_width(v: &Value) -> Result<Option<sch::LineWidth>> {
    match v {
        Value::Null => Ok(None),
        Value::String(t) if t.trim().is_empty() || t.trim().eq_ignore_ascii_case("default") => Ok(None),
        Value::String(t) => sch::LineWidth::parse(t).map(Some).ok_or_else(|| Error::Refused(format!("width `{t}` is not Smallest, Small, Medium or Large"))),
        other => Err(Error::Refused(format!("width {other} is not Smallest, Small, Medium or Large"))),
    }
}

/// The optional `width` and `color` of a placed wire or bus.
pub(super) fn line_style(width: &Option<Value>, color: &Option<Value>) -> Result<sch::LineStyle> {
    Ok(sch::LineStyle { width: width.as_ref().map_or(Ok(None), line_width)?, color: color.as_ref().map_or(Ok(None), colour)? })
}

/// A colour as `#RRGGBB` (or `RRGGBB`), or null/empty for the sheet's own colour.
pub(super) fn colour(v: &Value) -> Result<Option<u32>> {
    let t = match v {
        Value::Null => return Ok(None),
        Value::String(t) => t.trim().trim_start_matches('#').to_string(),
        other => return Err(Error::Refused(format!("colour {other} is not text like #FFCC00"))),
    };
    if t.is_empty() {
        return Ok(None);
    }
    coppercraft_model::sch_look::parse_hex6(&t).map(Some).ok_or_else(|| Error::Refused(format!("colour `{t}` is not six hex digits like FFCC00")))
}

/// Sets `key` (font, bold or italic) of a schematic text's font; false for any other key.
fn set_font(font: &mut coppercraft_model::pcb::TextFont, key: &str, v: &Value) -> Result<bool> {
    *font = match key {
        "font" => super::board::font_arg(font, Some(&val::<String>("font", v)?), None, None)?,
        "bold" => super::board::font_arg(font, None, Some(val("bold", v)?), None)?,
        "italic" => super::board::font_arg(font, None, None, Some(val("italic", v)?))?,
        _ => return Ok(false),
    };
    Ok(true)
}

fn val<T: serde::de::DeserializeOwned>(name: &str, v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| Error::Refused(format!("`{name}`: {e}")))
}

cmd!(SCH_SET_PROPERTY, "sch.set_property", "Set Property", "Change one property of the item `id` on `sheet`. Net label: text, angle, at, justify (bottom_left, middle_centre, top_right...), colour, font, bold, italic. Power port: net, style, angle, show_net, at, colour, font, font_size, bold, italic. Port: name, io, width, height, vertical, style, align, at, border_colour, fill_colour, text_colour, font, font_size, bold, italic (a colour is #RRGGBB, or null for the usual one). Sheet symbol: name, file, width, height, at. Text: text, size, angle, at, justify, font, bold, italic. Text frame: text, size, border, fill, note, author, align (left, centre, right), word_wrap, border_color and fill_color (#RRGGBB), x1, y1, x2, y2 (its corners), border_width, clip, font, bold, italic, underline; `collapsed` folds a note away to a small marker. Harness connector: type (a built-in type the project lacks is added to the project, and the entries become the new type's signals, keeping entries whose names the type has), side, width, height, at, rename_entry ([from, to]; a name another entry has in any capitals is refused, use swap_entries; a name the harness type does not list still works and returns a `note` naming its unused signals), swap_entries ([one, other]: the two entries trade names and stay where they are). Signal harness: name, at. Junction: at. No-ERC marker: violation (a kind of sch.erc or a list of them, \"\" for every one), at. Component: designator, footprint, description, type (Standard, Mechanical, Graphical, Net Tie, Net Tie (in BOM), Standard (No BOM), Jumper), locked, at, rotation, mirror, or any parameter name (Value, MPN, Manufacturer...). Any item: x, y move it so its Location lands there. Several items at once: `ids` instead of `id`, or `items` of form {in: \"sheet\", sheet, id} across sheets; several properties at once: `props` ({name: value}) instead of `name` and `value`. Either way it is one undo step, and nothing changes when any item refuses.", edits: true,
    example: json!({"sheet": 0, "id": 12, "name": "text", "value": "SDA"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            sheet: Option<usize>,
            id: Option<u64>,
            #[serde(default)]
            ids: Vec<u64>,
            #[serde(default)]
            items: Vec<crate::Sel>,
            name: Option<String>,
            value: Option<Value>,
            #[serde(default)]
            props: serde_json::Map<String, Value>,
        }
        let a: A = params("sch.set_property", v)?;
        let mut items = a.items;
        if a.id.is_some() || !a.ids.is_empty() {
            let sheet = a.sheet.ok_or_else(|| Error::Refused("give the sheet for `id` or `ids`".into()))?;
            items.extend(a.id.into_iter().chain(a.ids).map(|id| crate::Sel::Sheet { sheet, id }));
        }
        if items.is_empty() {
            return Err(Error::Refused("say which item: `id`, `ids` for one sheet, or `items` across sheets".into()));
        }
        let mut props: Vec<(String, Value)> = a.props.into_iter().collect();
        match (a.name, a.value) {
            (Some(n), Some(v)) => props.insert(0, (n, v)),
            (Some(n), None) => return Err(Error::Refused(format!("give `value` for `{n}`"))),
            (None, _) if props.is_empty() => return Err(Error::Refused("give `name` and `value`, or `props` as {name: value}".into())),
            _ => {}
        }
        // Choose a font before changing its style, especially on items that used stroke text.
        props.sort_by_key(|(n, _)| !n.eq_ignore_ascii_case("font"));
        let mut notes: Vec<String> = vec![];
        for &target in &items {
            let crate::Sel::Sheet { sheet, id } = target else {
                return Err(Error::Refused("sch.set_property takes schematic items; use pcb.items.set for board items".into()));
            };
            for (name, value) in &props {
                let axis = name.to_ascii_lowercase();
                let connector = s.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(id))).is_some_and(|i| matches!(i.kind, sch::Kind::HarnessConnector(_)));
                if axis == "type" && connector {
                    let to = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                    super::harness::set_connector_type(&mut s.project, sheet, id, &to)?;
                    continue;
                }
                let mut renamed_to: Option<String> = None;
                {
                    let item = sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
                    // `x` and `y` move any item so its Location (the point it turns about) lands there.
                    if let sch::Kind::Component(c) = &item.kind
                        && c.attrs.locked
                        && matches!(axis.as_str(), "x" | "y" | "at" | "angle" | "rotation" | "mirror" | "mirrored")
                    {
                        return Err(super::drag::locked_error(&c.designator));
                    }
                    if axis == "x" || axis == "y" {
                        let to = val::<Len>(&axis, value)?.0;
                        let now = super::sch_anchor(item);
                        let d = if axis == "x" { pt(to - now.x, 0) } else { pt(0, to - now.y) };
                        super::transform(s, target, &|p| p + d, 0.0)?;
                    } else if let ("width" | "height", sch::Kind::SheetSymbol(_) | sch::Kind::HarnessConnector(_)) = (axis.as_str(), &item.kind) {
                        let len = Some(val::<Len>(&axis, value)?.0);
                        super::resize::to_size(s, (sheet, id), Default::default(), if axis == "width" { (len, None) } else { (None, len) })?;
                    } else if axis == "designator" && matches!(&item.kind, sch::Kind::Component(_)) {
                        let name = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                        super::rename_sch_component(s, sheet, id, &name)?;
                    } else {
                        if axis == "rename_entry" && matches!(&item.kind, sch::Kind::HarnessConnector(_)) {
                            renamed_to = value.as_array().and_then(|a| a.get(1)).and_then(Value::as_str).map(str::to_string);
                        }
                        set_one(item, name, value)?;
                    }
                }
                if let Some(to) = renamed_to {
                    let c = s.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(id))).and_then(|i| match &i.kind {
                        sch::Kind::HarnessConnector(c) => Some(c),
                        _ => None,
                    });
                    if let Some(c) = c && let Some(note) = super::harness::entry_note(&s.project, c, &to) && !notes.contains(&note) {
                        notes.push(note);
                    }
                }
            }
        }
        let mut out = json!({"items": items.len()});
        if !notes.is_empty() {
            out["note"] = json!(notes.join("; "));
        }
        Ok(out)
    });

/// Set property `name` of one sheet item (see `sch.set_property`).
fn set_one(item: &mut sch::Item, name: &str, val_: &Value) -> Result<()> {
        let key = name.to_ascii_lowercase();
        let unknown = |kind: &str, names: &str| Error::Refused(format!("a {kind} has no property `{name}` (it has {names})"));
        let at_of = |val_: &Value| val::<P>("at", val_).map(P::pt);
        match &mut item.kind {
            sch::Kind::NetLabel(l) => match key.as_str() {
                "text" | "name" => l.text = val("text", val_)?,
                "angle" => l.angle = val("angle", val_)?,
                "at" => l.at = at_of(val_)?,
                "colour" | "color" => item.style.color = colour(val_)?,
                "justify" | "justification" => l.justify = val("justify", val_)?,
                k if set_font(&mut l.font, k, val_)? => {}
                _ => return Err(unknown("net label", "text, angle, at, justify, colour, font, bold, italic")),
            },
            sch::Kind::PowerPort(p) => match key.as_str() {
                "net" | "name" | "text" => p.net = val("net", val_)?,
                "style" => p.style = val("style", val_)?,
                "angle" => p.angle = val("angle", val_)?,
                "show_net" => p.show_net = val("show_net", val_)?,
                "at" => p.at = at_of(val_)?,
                "colour" | "color" => item.style.color = colour(val_)?,
                "font_size" => p.font.size = val::<Len>("font_size", val_)?.0.max(0),
                k if set_font(&mut p.font.face, k, val_)? => {}
                _ => return Err(unknown("power port", "net, style, angle, show_net, at, colour, font, font_size, bold, italic")),
            },
            sch::Kind::Port(p) => match key.as_str() {
                "name" | "text" => p.name = val("name", val_)?,
                "io" => p.io = val("io", val_)?,
                "width" => p.width = val::<Len>("width", val_)?.0,
                "height" => p.height = val::<Len>("height", val_)?.0,
                "vertical" => p.vertical = val("vertical", val_)?,
                "style" => p.style = val("style", val_)?,
                "align" | "alignment" => p.align = val("align", val_)?,
                "at" => p.at = at_of(val_)?,
                "border_colour" | "border_color" | "colour" | "color" => item.style.color = colour(val_)?,
                "fill_colour" | "fill_color" => item.style.fill = colour(val_)?,
                "text_colour" | "text_color" => p.text_color = colour(val_)?,
                "font_size" => p.font.size = val::<Len>("font_size", val_)?.0.max(0),
                k if set_font(&mut p.font.face, k, val_)? => {}
                _ => return Err(unknown("port", "name, io, width, height, vertical, style, align, at, border_colour, fill_colour, text_colour, font, font_size, bold, italic")),
            },
            sch::Kind::SheetSymbol(x) => match key.as_str() {
                "name" => x.name = val("name", val_)?,
                "file" => x.file = val("file", val_)?,
                "at" => x.at = at_of(val_)?,
                _ => return Err(unknown("sheet symbol", "name, file, width, height, at")),
            },
            sch::Kind::HarnessConnector(c) => match key.as_str() {
                "type" | "name" | "type_name" | "text" => c.type_name = val("type", val_)?,
                "side" => c.side = val("side", val_)?,
                "at" => c.at = at_of(val_)?,
                "rename_entry" => {
                    let (from, to): (String, String) = val("rename_entry", val_)?;
                    if let Some(e) = c.entries.iter().find(|e| e.name != from && same(&e.name, &to)) {
                        return Err(Error::Refused(format!("the connector already has an entry {}", e.name)));
                    }
                    c.entries.iter_mut().find(|e| e.name == from).ok_or_else(|| Error::Refused(format!("the connector has no entry {from}")))?.name = to;
                }
                "swap_entries" => {
                    let (a, b): (String, String) = val("swap_entries", val_)?;
                    let find = |n: &str| c.entries.iter().position(|e| e.name == n).ok_or_else(|| Error::Refused(format!("the connector has no entry {n}")));
                    let (i, j) = (find(&a)?, find(&b)?);
                    c.entries[i].name = b;
                    c.entries[j].name = a;
                }
                _ => return Err(unknown("harness connector", "type, side, width, height, at, rename_entry as [from, to], swap_entries as [one, other]")),
            },
            sch::Kind::SignalHarness { points, name, .. } => match key.as_str() {
                "name" | "text" => *name = val("name", val_)?,
                "at" => {
                    let to = at_of(val_)?;
                    let d = to - points[0];
                    points.iter_mut().for_each(|p| *p = *p + d);
                }
                _ => return Err(unknown("signal harness", "name, at")),
            },
            sch::Kind::Text(t) => match key.as_str() {
                "text" => t.text = val("text", val_)?,
                "size" => t.size = val::<Len>("size", val_)?.0,
                "angle" => t.angle = val("angle", val_)?,
                "at" => t.at = at_of(val_)?,
                "justify" | "justification" => t.justify = val("justify", val_)?,
                k if set_font(&mut t.font, k, val_)? => {}
                _ => return Err(unknown("text", "text, size, angle, at, justify, font, bold, italic")),
            },
            sch::Kind::Junction { at } => match key.as_str() {
                "at" => *at = at_of(val_)?,
                _ => return Err(unknown("junction", "at")),
            },
            sch::Kind::NoErc { at, violation } => match key.as_str() {
                "at" => *at = at_of(val_)?,
                "violation" => *violation = super::check::marker_rules(val_)?,
                _ => return Err(unknown("no-ERC marker", "violation, at")),
            },
            sch::Kind::Component(c) => {
                let text = val_.as_str().map_or_else(|| val_.to_string(), str::to_string);
                match key.as_str() {
                    "at" => c.placement.at = at_of(val_)?,
                    "angle" | "rotation" => c.placement.rotation = val::<f64>("rotation", val_)?.rem_euclid(360.0),
                    "mirror" | "mirrored" => c.placement.mirror = val("mirror", val_)?,
                    "description" => c.description = text,
                    "type" | "part_type" => {
                        c.attrs.kind = sch::PartType::named(&text).ok_or_else(|| Error::Refused(format!("unknown part type '{text}'; use Standard, Mechanical, Graphical, Net Tie (in BOM), Net Tie, Standard (No BOM) or Jumper")))?;
                    }
                    "locked" | "lock" => c.attrs.locked = val("locked", val_)?,
                    "design_item_id" => c.attrs.design_item_id = text,
                    "footprint" => {
                        c.footprints.retain(|f| *f != text);
                        c.footprints.insert(0, text);
                    }
                    _ => set_param(&mut c.params, &canonical(name), text),
                }
            }
            sch::Kind::TextFrame(f) => match key.as_str() {
                "text" => f.text = val("text", val_)?,
                "size" => f.size = val::<Len>("size", val_)?.0,
                "border" => f.border = val("border", val_)?,
                "fill" => f.fill = val("fill", val_)?,
                "note" => f.note = val("note", val_)?,
                "author" => f.author = val("author", val_)?,
                "align" | "alignment" => {
                    let t: String = val("align", val_)?;
                    f.style.align = match t.to_ascii_lowercase().as_str() {
                        "left" => sch::FrameAlign::Left,
                        "centre" | "center" => sch::FrameAlign::Centre,
                        "right" => sch::FrameAlign::Right,
                        _ => return Err(Error::Refused(format!("alignment `{t}` is not left, centre or right"))),
                    }
                }
                "border_width" => f.style.border_width = line_width(val_)?.filter(|w| *w != sch::LineWidth::Small),
                "clip" | "clip_to_area" => f.style.clip = val("clip", val_)?,
                "underline" => f.style.underline = val("underline", val_)?,
                "collapsed" => f.style.collapsed = val("collapsed", val_)?,
                "word_wrap" | "wrap" => f.style.no_wrap = !val::<bool>("word_wrap", val_)?,
                "border_color" | "border_colour" => f.style.border_color = colour(val_)?,
                "fill_color" | "fill_colour" => f.style.fill_color = colour(val_)?,
                "x1" | "y1" | "x2" | "y2" => {
                    let l = val::<Len>(&key, val_)?.0;
                    match key.as_str() {
                        "x1" => f.a.x = l,
                        "y1" => f.a.y = l,
                        "x2" => f.b.x = l,
                        _ => f.b.y = l,
                    }
                }
                k if set_font(&mut f.font, k, val_)? => {}
                _ => return Err(unknown("text frame", "text, size, border, border_width, fill, note, author, align, word_wrap, clip, border_color, fill_color, x1, y1, x2, y2, font, bold, italic, underline, collapsed (a note only)")),
            },
            sch::Kind::ParameterSet(p) => match key.as_str() {
                "name" | "text" => p.name = val("name", val_)?,
                "angle" => p.angle = val("angle", val_)?,
                "at" => p.at = at_of(val_)?,
                // Any other name is one of its parameters; an empty value removes it.
                _ => {
                    let text = val_.as_str().map_or_else(|| val_.to_string(), str::to_string);
                    p.params.retain(|q| !q.name.eq_ignore_ascii_case(name));
                    if !text.is_empty() {
                        p.params.push(coppercraft_model::Param { name: name.to_string(), value: text });
                    }
                    p.tidy();
                }
            },
            sch::Kind::Blanket(bl) => match key.as_str() {
                "name" | "text" => bl.name = val("name", val_)?,
                // Any other name is one of its parameters; an empty value removes it.
                _ => {
                    let text = val_.as_str().map_or_else(|| val_.to_string(), str::to_string);
                    bl.params.retain(|q| !q.name.eq_ignore_ascii_case(name));
                    if !text.is_empty() {
                        bl.params.push(coppercraft_model::Param { name: name.to_string(), value: text });
                    }
                }
            },
            sch::Kind::Shape(sh) => match (key.as_str(), sh) {
                ("width", sch::Shape::Line { width, .. } | sch::Shape::Polyline { width, .. } | sch::Shape::ArrowLine { width, .. } | sch::Shape::Polygon { width, .. } | sch::Shape::Rect { width, .. } | sch::Shape::RoundRect { width, .. } | sch::Shape::Arc { width, .. } | sch::Shape::Ellipse { width, .. } | sch::Shape::Bezier { width, .. }) => *width = val::<Len>("width", val_)?.0,
                ("filled", sch::Shape::Polygon { filled, .. } | sch::Shape::Rect { filled, .. } | sch::Shape::RoundRect { filled, .. } | sch::Shape::Ellipse { filled, .. }) => *filled = val("filled", val_)?,
                _ => return Err(unknown("drawing shape", "width, and filled for closed shapes; move or redraw it for the rest")),
            },
            sch::Kind::Image(m) => match key.as_str() {
                "keep_aspect" => m.keep_aspect = val("keep_aspect", val_)?,
                "border" => m.border = val("border", val_)?,
                _ => return Err(unknown("image", "keep_aspect and border; move or resize it with the handles")),
            },
            sch::Kind::Wire { style, .. } => line_prop(style, sch::LineWidth::Small, &key, val_)?,
            sch::Kind::Bus { style, .. } => line_prop(style, sch::LineWidth::Large, &key, val_)?,
            sch::Kind::BusEntry { .. } | sch::Kind::CompileMask { .. } => return Err(Error::Refused("wires, buses and compile masks have no properties to set; move or redraw them".into())),
        }
        Ok(())
}

/// The usual spelling of the parameters the BOM reads.
pub(crate) fn canonical(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "mpn" => "MPN".into(),
        "manufacturer" => "Manufacturer".into(),
        "value" => "Value".into(),
        _ => name.into(),
    }
}

// ---- net identifier scope

cmd!(SCH_NET_SCOPE, "sch.set_net_scope", "Net Identifier Scope", "Choose how far net labels and ports reach, stored in the project. Automatic: Hierarchical when a sheet symbol has entries, Flat when the symbols have none but there are ports, otherwise Global. Global: labels and ports join by name on every sheet. Flat: labels stay on their sheet, ports join by name everywhere. Hierarchical: labels stay on their sheet and a port joins the sheet entry of the same name above it. Strict Hierarchical: as Hierarchical, and power ports stay on their sheet too. KiCad: as Hierarchical, with KiCad's own rules and net names, where capital letters count and a label's net has its sheet in front (/Power/EN); a KiCad project that you open is set to it. Power ports are global in every other scope. Hidden pins are global in all scopes.", edits: true,
    example: json!({"scope": "Hierarchical"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { scope: String }
        let a: A = params("sch.set_net_scope", v)?;
        let scope = coppercraft_connect::NetScope::parse(&a.scope).ok_or_else(|| Error::Refused(format!("`{}` is not a scope (Automatic, Flat, Global, Hierarchical, Strict Hierarchical or KiCad)", a.scope)))?;
        set_param(&mut s.project.params, coppercraft_connect::SCOPE_PARAM, scope.name().into());
        Ok(json!({"scope": scope.name()}))
    });

cmd!(SCH_NET_NAMING, "sch.set_net_naming", "Net Naming Options", "Choose which of a net's names it gets, stored in the project; each is off until you turn it on. sheet_numbers: a net that a net label names and that stays on one sheet gets that sheet's number, so CLK on sheet 3 is CLK_3 (number the sheets first with sch.tools.annotation.number_schematic_sheets; no effect with the Global scope). power_ports_first: a power port's name wins over a net label's. higher_level_first: of two names of the same kind, the one on the higher sheet wins. Options you leave out stay as they are. Nets change their names, so run pcb.update_from_schematic after it.", edits: true,
    example: json!({"sheet_numbers": true, "power_ports_first": false}),
    run: |s, v| {
        use coppercraft_connect::{HIGHER_PARAM, NUMBERS_PARAM, NetScope, POWER_PARAM, naming_option, net_scope};
        #[derive(Deserialize)]
        struct A { sheet_numbers: Option<bool>, power_ports_first: Option<bool>, higher_level_first: Option<bool> }
        let a: A = params("sch.set_net_naming", v)?;
        let given = [(NUMBERS_PARAM, a.sheet_numbers), (POWER_PARAM, a.power_ports_first), (HIGHER_PARAM, a.higher_level_first)];
        if given.iter().all(|g| g.1.is_none()) {
            return Err(Error::Refused("say which option to change: sheet_numbers, power_ports_first or higher_level_first, each true or false".into()));
        }
        for (name, on) in given.into_iter().filter_map(|(n, on)| Some((n, on?))) {
            s.project.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
            if on {
                set_param(&mut s.project.params, name, "1".into());
            }
        }
        let on = |name| naming_option(&s.project.params, name);
        let mut warnings = vec![];
        if on(NUMBERS_PARAM) {
            let bare: Vec<&str> = s.project.sheets.iter().filter(|sh| coppercraft_model::param(&sh.params, "SheetNumber").is_none_or(|n| ["", "*"].contains(&n.trim()))).map(|sh| sh.name.as_str()).collect();
            if net_scope(&s.project) == NetScope::Global {
                warnings.push("the net scope is Global, so no net stays on one sheet and none gets a number (sch.set_net_scope changes it)".to_string());
            } else if !bare.is_empty() {
                warnings.push(format!("these sheets have no number, so their nets get none: {} (sch.tools.annotation.number_schematic_sheets numbers them)", bare.join(", ")));
            }
        }
        Ok(json!({"sheet_numbers": on(NUMBERS_PARAM), "power_ports_first": on(POWER_PARAM), "higher_level_first": on(HIGHER_PARAM), "warnings": warnings}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::{pcb, sch};
    use serde_json::{Value, json};

    #[test]
    fn net_naming_options_change_only_what_is_given() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        assert!(s.run("sch.set_net_naming", json!({})).unwrap_err().to_string().contains("sheet_numbers"));
        assert!(s.run("sch.set_net_naming", json!({"sheet_number": true})).is_err());
        let r = s.run("sch.set_net_naming", json!({"sheet_numbers": true, "higher_level_first": true})).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("Main"), "{r}");
        s.run("sch.tools.annotation.number_schematic_sheets", json!({})).unwrap();
        let r = s.run("sch.set_net_naming", json!({"higher_level_first": false})).unwrap();
        assert_eq!(r, json!({"sheet_numbers": true, "power_ports_first": false, "higher_level_first": false, "warnings": []}));
        assert_eq!(s.project.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), [coppercraft_connect::NUMBERS_PARAM]);
    }

    fn net_of_pad(s: &Session, des: &str, pad: &str) -> Option<String> {
        let b = &s.project.boards[0];
        let comp = b.components.iter().find(|c| c.designator == des)?;
        comp.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.name == pad => p.net.map(|n| b.nets[n.0 as usize].name.clone()),
            _ => None,
        })
    }

    /// R1 on Top drives pin SIG of sheet symbol Child, whose port SIG feeds R2.
    fn two_sheet_design() -> Session {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top", "size": "A3", "title": "Main", "rev": "B"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
        s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "1000mil"], "name": "SIG", "io": "input", "width": "100mil"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 1, "points": [["500mil", "1000mil"], ["800mil", "1000mil"]]})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1600mil", "1400mil"], "child_sheet": "Child"})).unwrap();
        assert_eq!(sym["entries"], 1);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1200mil", "1000mil"], ["1200mil", "1200mil"], ["1600mil", "1200mil"]]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s
    }

    #[test]
    fn rotation_and_mirrored_in_properties_act_as_the_edit_commands_do() {
        let part = |cmds: &[(&str, Value)]| {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
            let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
            for (cmd, v) in cmds {
                let mut v = v.clone();
                match *cmd {
                    "sch.set_property" => (v["sheet"], v["id"]) = (json!(0), json!(id)),
                    _ => v["items"] = json!([crate::Sel::Sheet { sheet: 0, id }]),
                }
                s.run(cmd, v).unwrap();
            }
            s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap().kind.clone()
        };
        let turned = part(&[("edit.rotate", json!({"angle": 90}))]);
        assert_eq!(part(&[("sch.set_property", json!({"name": "rotation", "value": 90}))]), turned);
        let flipped = part(&[("edit.mirror", json!({"axis": "x", "about": ["1000mil", "2000mil"]}))]);
        assert_eq!(part(&[("sch.set_property", json!({"name": "mirrored", "value": true}))]), flipped);
        assert_ne!(turned, flipped);
    }

    #[test]
    fn a_port_without_a_width_fits_its_name_and_takes_colours() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": "SPI_CLOCK_OUT"})).unwrap()["id"].clone();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "fill_color", "value": "#00FF00"})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "border_color", "value": "#0000FF"})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "text_color", "value": "#112233"})).unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| Some(i.id.0) == id.as_u64()).unwrap();
        let coppercraft_model::sch::Kind::Port(p) = &item.kind else { panic!("expected the port") };
        assert_eq!(p.width, 1200 * 25_400);
        assert_eq!(p.text_color, Some(0x11_2233));
        assert_eq!((item.style.color, item.style.fill), (Some(0x00_00FF), Some(0x00_FF00)));
    }

    #[test]
    fn two_sheets_join_through_a_sheet_symbol_and_reach_the_board() {
        let mut s = two_sheet_design();
        let n = coppercraft_connect::netlist(&s.project);
        assert_eq!(n.net_of("R1", "2"), Some("SIG"), "{n:#?}");
        assert_eq!(n.net_of("R2", "1"), Some("SIG"));
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(net_of_pad(&s, "R1", "2").as_deref(), Some("SIG"));
        assert_eq!(net_of_pad(&s, "R2", "1").as_deref(), Some("SIG"));
        assert_eq!(net_of_pad(&s, "R1", "1"), None);
        // Title block and size landed on the sheet.
        let top = &s.project.sheets[0];
        assert_eq!(coppercraft_model::param(&top.params, "Title"), Some("Main"));
        assert_eq!(coppercraft_model::param(&top.params, "Rev"), Some("B"));
        s.run("sch.sheet.set", json!({"sheet": 0, "drawn_by": "TH", "date": "2026-12-20"})).unwrap();
        assert_eq!(coppercraft_model::param(&s.project.sheets[0].params, "DrawnBy"), Some("TH"));
        assert!(s.run("sch.sheet.set", json!({"sheet": 0, "size": "Z9"})).is_err());
    }

    #[test]
    fn scope_is_stored_and_changes_connectivity() {
        let mut s = two_sheet_design();
        // Hierarchical, so a port on the top sheet no longer reaches by name.
        s.run("sch.set_net_scope", json!({"scope": "hierarchical"})).unwrap();
        assert_eq!(coppercraft_model::param(&s.project.params, "NetIdentifierScope"), Some("Hierarchical"));
        assert_eq!(coppercraft_connect::netlist(&s.project).net_of("R2", "1"), Some("SIG"));
        assert!(s.run("sch.set_net_scope", json!({"scope": "nope"})).is_err());
    }

    #[test]
    fn properties_apply_across_sheets_or_roll_back_together() {
        let mut s = two_sheet_design();
        let mut units = Vec::new();
        for (sheet, doc) in s.project.sheets.iter_mut().enumerate() {
            let item = doc.items.iter_mut().find(|item| matches!(item.kind, sch::Kind::Component(_))).unwrap();
            let sch::Kind::Component(component) = &mut item.kind else { unreachable!() };
            component.designator = "U1".into();
            component.part_count = 2;
            units.push(json!({"in": "sheet", "sheet": sheet, "id": item.id.0}));
        }
        let undo = s.undo.len();
        let bad = json!({"in": "sheet", "sheet": 1, "id": u64::MAX});
        let args = json!({"items": [&units[0], &bad], "props": {"designator": "U2"}});
        assert!(s.run("sch.set_property", args).is_err());
        assert!(s.project.sch_components().all(|(_, component)| component.designator == "U1"));
        assert_eq!(s.undo.len(), undo);
        s.run("sch.set_property", json!({"items": [&units[0]], "props": {"designator": "U2"}})).unwrap();
        assert!(s.project.sch_components().all(|(_, component)| component.designator == "U2"));
        assert!(s.undo().is_some());
        assert!(s.project.sch_components().all(|(_, component)| component.designator == "U1"));
        s.run("sch.set_property", json!({"items": units, "props": {"Value": "47k"}})).unwrap();
        assert!(s.project.sch_components().all(|(_, component)| coppercraft_model::param(&component.params, "Value") == Some("47k")));
        assert!(s.undo().is_some());
        assert!(s.project.sch_components().all(|(_, component)| coppercraft_model::param(&component.params, "Value") != Some("47k")));
    }

    #[test]
    fn wires_and_buses_take_a_width_and_colour_that_default_to_nothing() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let line = |s: &Session, i: usize| match &s.project.sheets[0].items[i].kind {
            sch::Kind::Wire { style, .. } | sch::Kind::Bus { style, .. } => *style,
            _ => unreachable!(),
        };
        let w = s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]], "width": "Medium", "color": "#FF8000"})).unwrap()["id"].clone();
        assert_eq!(line(&s, 0), sch::LineStyle { width: Some(sch::LineWidth::Medium), color: Some(0xFF8000) });
        // Back to the default width stores nothing, so the file line is as it was before styling.
        s.run("sch.set_property", json!({"sheet": 0, "id": w, "props": {"width": "Small", "colour": null}})).unwrap();
        assert!(line(&s, 0).is_default());
        let plain = serde_json::to_string(&s.project.sheets[0].items[0].kind).unwrap();
        assert!(!plain.contains("style"), "{plain}");
        let b = s.run("sch.place.bus", json!({"sheet": 0, "points": [[0, 500], ["100mil", 500]]})).unwrap()["id"].clone();
        s.run("sch.set_property", json!({"sheet": 0, "id": b, "name": "width", "value": "Large"})).unwrap();
        assert!(line(&s, 1).is_default(), "Large is the bus default");
        s.run("sch.set_property", json!({"sheet": 0, "id": b, "name": "width", "value": "Smallest"})).unwrap();
        assert_eq!(line(&s, 1).width, Some(sch::LineWidth::Smallest));
        let e = s.run("sch.set_property", json!({"sheet": 0, "id": w, "name": "width", "value": "Huge"})).unwrap_err().to_string();
        assert!(e.contains("Smallest, Small, Medium or Large"), "{e}");
        s.run("sch.set_property", json!({"sheet": 0, "id": w, "name": "colour", "value": "#112233"})).unwrap();
    }

    #[test]
    fn properties_flow_through_set_param_and_set_property() {
        let mut s = two_sheet_design();
        let id = |s: &Session, d: &str| s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == d)).unwrap().id.0;
        let r1 = id(&s, "R1");
        s.run("sch.set_param", json!({"sheet": 0, "id": r1, "name": "mpn", "value": "RC0603FR-0710KL"})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": r1, "name": "Manufacturer", "value": "Yageo"})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": r1, "name": "value", "value": "4k7"})).unwrap();
        let c = s.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1;
        assert_eq!(coppercraft_model::param(&c.params, "MPN"), Some("RC0603FR-0710KL"));
        assert_eq!(coppercraft_model::param(&c.params, "Manufacturer"), Some("Yageo"));
        assert_eq!(coppercraft_model::param(&c.params, "Value"), Some("4k7"));
        assert_eq!(c.params.iter().filter(|p| p.name.eq_ignore_ascii_case("mpn")).count(), 1);
        // Generic edits on other items, and a clear refusal for an unknown property.
        let label = s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1400mil", "1200mil"], "text": "A"})).unwrap()["id"].as_u64().unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": label, "name": "text", "value": "B"})).unwrap();
        let e = s.run("sch.set_property", json!({"sheet": 0, "id": label, "name": "sparkle", "value": 1})).unwrap_err().to_string();
        assert!(e.contains("sparkle") && e.contains("text, angle, at"), "{e}");
        let text = s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "hi"})).unwrap()["id"].as_u64().unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": text, "name": "text", "value": "bye"})).unwrap();
        // Fonts: placed with one, changed through set_property, styled only when TrueType.
        let font = |s: &Session, id: u64| match &s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
            sch::Kind::Text(t) => t.font.clone(),
            sch::Kind::NetLabel(l) => l.font.clone(),
            _ => panic!(),
        };
        let tt = |f: &str, b: bool, i: bool| pcb::TextFont::TrueType { family: f.into(), bold: b, italic: i };
        assert_eq!(font(&s, text), pcb::TextFont::Stroke);
        let e = s.run("sch.set_property", json!({"sheet": 0, "id": text, "name": "bold", "value": true})).unwrap_err().to_string();
        assert!(e.contains("TrueType") && e.contains("Inter"), "{e}");
        s.run("sch.set_property", json!({"sheet": 0, "id": text, "name": "font", "value": "liberation sans"})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": text, "name": "italic", "value": true})).unwrap();
        assert_eq!(font(&s, text), tt("Liberation Sans", false, true));
        let bold = s.run("sch.place.net_label", json!({"sheet": 0, "at": [0, 0], "text": "C", "font": "Inter", "bold": true})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(font(&s, bold), tt("Inter", true, false));
        s.run("sch.set_property", json!({"sheet": 0, "id": bold, "name": "font", "value": "stroke"})).unwrap();
        assert_eq!(font(&s, bold), pcb::TextFont::Stroke);
        assert!(s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "x", "font": "Comic Sans"})).unwrap_err().to_string().contains("JetBrains Mono"));
        // Several items and several properties in one undo step; font goes before bold whatever the order.
        let undo = s.undo.len();
        s.run("sch.set_property", json!({"sheet": 0, "ids": [text, bold], "props": {"bold": true, "font": "Inter"}})).unwrap();
        assert_eq!((font(&s, text), font(&s, bold)), (tt("Inter", true, true), tt("Inter", true, false)));
        assert_eq!(s.undo.len(), undo + 1);
        // One refusal leaves every item as it was.
        let e = s.run("sch.set_property", json!({"sheet": 0, "ids": [text, bold], "name": "size", "value": "100mil"})).unwrap_err().to_string();
        assert!(e.contains("size"), "{e}");
        assert_eq!(s.undo.len(), undo + 1);
        assert!(s.run("sch.set_property", json!({"sheet": 0, "name": "text", "value": "x"})).unwrap_err().to_string().contains("ids"));
        // Location: x and y move any item, keeping the other coordinate.
        s.run("sch.set_property", json!({"sheet": 0, "ids": [text, label], "name": "x", "value": "500mil"})).unwrap();
        let at = |s: &Session, id: u64| crate::commands::sch_anchor(s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap());
        assert_eq!((at(&s, text).x, at(&s, label).x), (coppercraft_model::geom::mil(500.0), coppercraft_model::geom::mil(500.0)));
        assert_eq!(at(&s, label).y, coppercraft_model::geom::mil(1200.0));
        s.run("sch.set_property", json!({"sheet": 0, "id": r1, "props": {"rotation": 450, "mirror": true, "y": "300mil"}})).unwrap();
        let sch::Kind::Component(c) = &s.project.sheets[0].items.iter().find(|i| i.id.0 == r1).unwrap().kind else { panic!() };
        assert_eq!((c.placement.rotation, c.placement.mirror, c.placement.at.y), (90.0, true, coppercraft_model::geom::mil(300.0)));
        s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [0, 0], "params": {"ClassName": "Power"}})).unwrap();
        // The new bus placements exist and a sheet entry can be added to a symbol.
        s.run("sch.place.bus", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]]})).unwrap();
        s.run("sch.place.bus_entry", json!({"sheet": 0, "at": [0, 0], "dir": "up_right"})).unwrap();
        let sym = s.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::SheetSymbol(_))).unwrap().id.0;
        s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "OUT", "side": "right", "offset": "200mil", "io": "output"})).unwrap();
        assert!(s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "OUT", "offset": "200mil"})).is_err());
        let v: Value = s.run("project.summary", json!({})).unwrap();
        assert_eq!(v["sheets"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn sheets_made_from_symbols_and_erc_for_entries() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Power", "file": "Power.SchDoc", "entries": [
            {"name": "VIN", "side": "left", "offset": "200mil", "io": "input"},
            {"name": "VOUT", "side": "right", "offset": "200mil", "io": "output"},
            {"name": "D[0..7]", "side": "left", "offset": "400mil", "io": "bidirectional"}]})).unwrap();
        let kinds = |s: &mut Session| s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().map(|v| v["kind"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert!(!kinds(&mut s).contains(&"sheet_entry_no_port".to_string()), "no child yet: only the file warning");
        let r = s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": sym["id"]})).unwrap();
        assert_eq!(r["ports"], 3);
        let e = s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": sym["id"]})).unwrap_err().to_string();
        assert!(e.contains("already exists"), "{e}");
        assert!(!kinds(&mut s).iter().any(|k| k == "sheet_entry_no_port" || k == "bus_width_mismatch"));
        // Narrow the port: the bus is now a different width, and another entry has no port at all.
        let find = |s: &Session, n: &str| s.project.sheets[1].items.iter().find(|i| matches!(&i.kind, sch::Kind::Port(p) if p.name == n)).unwrap().id.0;
        let port = find(&s, "D[0..7]");
        s.run("sch.set_property", json!({"sheet": 1, "id": port, "name": "name", "value": "D[0..3]"})).unwrap();
        let vout = find(&s, "VOUT");
        s.run("sch.set_property", json!({"sheet": 1, "id": vout, "name": "name", "value": "VO"})).unwrap();
        let k = kinds(&mut s);
        assert!(k.contains(&"bus_width_mismatch".to_string()) && k.contains(&"sheet_entry_no_port".to_string()), "{k:?}");
        // And the other way: a symbol for an existing sheet.
        s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
        s.run("sch.place.port", json!({"sheet": 2, "at": [0, 0], "name": "SDA", "io": "input"})).unwrap();
        let r = s.run("sch.design.create_symbol_from_sheet", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Other"})).unwrap();
        assert_eq!(r["entries"], 1);
    }

    #[test]
    fn a_sheet_symbol_without_size_grows_to_fit_its_entries() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let r = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "Sub", "file": "Sub.ccsch", "entries": [
            {"name": "BOT", "side": "bottom", "offset": "2500mil"},
            {"name": "LOW", "side": "left", "offset": "1500mil"},
        ]})).unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
        let sch::Kind::SheetSymbol(ss) = &item.kind else { panic!() };
        assert!(ss.size.x >= coppercraft_model::geom::mil(2500.0), "{:?}", ss.size);
        assert!(ss.size.y >= coppercraft_model::geom::mil(1500.0), "{:?}", ss.size);
    }

    #[test]
    fn sheet_entries_move_and_remove_by_name_with_the_wire_left_behind() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "size": ["1000mil", "800mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [
            {"name": "IN", "side": "left", "offset": "200mil", "io": "input"},
            {"name": "OUT", "side": "right", "offset": "200mil", "io": "output"},
        ]})).unwrap()["id"].as_u64().unwrap();
        let entries = |s: &Session| match &s.project.sheets[0].items.iter().find(|i| i.id.0 == sym).unwrap().kind {
            sch::Kind::SheetSymbol(ss) => ss.entries.clone(),
            _ => panic!("not a sheet symbol"),
        };
        let symbol = |s: &Session| match &s.project.sheets[0].items.iter().find(|i| i.id.0 == sym).unwrap().kind {
            sch::Kind::SheetSymbol(ss) => ss.clone(),
            _ => panic!("not a sheet symbol"),
        };
        let at = coppercraft_connect::entry_point(&symbol(&s), &entries(&s)[0]);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x, at.y], [at.x - 300 * 25_400, at.y]]})).unwrap();
        let wire = s.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::Wire { .. })).unwrap().clone();
        let before = s.undo.len();
        s.run("sch.sheet_entry.move", json!({"sheet": 0, "id": sym, "entry": "IN", "side": "left", "offset": "400mil"})).unwrap();
        assert_eq!(s.undo.len(), before + 1, "one undo step");
        assert_eq!((entries(&s)[0].side, entries(&s)[0].offset), (sch::Side::Left, coppercraft_model::geom::mil(400.0)));
        s.run("sch.sheet_entry.move", json!({"sheet": 0, "id": sym, "entry": "IN", "side": "top", "offset": "300mil"})).unwrap();
        assert_eq!((entries(&s)[0].side, entries(&s)[0].offset), (sch::Side::Top, coppercraft_model::geom::mil(300.0)));
        assert_eq!(s.project.sheets[0].items.iter().find(|i| i.id == wire.id).unwrap().kind, wire.kind, "the wire stays where it was");
        // Another entry already at that place refuses, naming both, and changes nothing.
        let was = entries(&s);
        let e = s.run("sch.sheet_entry.move", json!({"sheet": 0, "id": sym, "entry": "IN", "side": "right", "offset": "200mil"})).unwrap_err().to_string();
        assert!(e.contains("IN") && e.contains("OUT"), "{e}");
        assert_eq!(entries(&s), was);
        // An unknown name refuses with the names there are.
        for command in ["sch.sheet_entry.move", "sch.sheet_entry.remove"] {
            let missing = if command.ends_with(".move") {
                json!({"sheet": 0, "id": sym, "entry": "NOPE", "side": "left", "offset": "300mil"})
            } else {
                json!({"sheet": 0, "id": sym, "entry": "NOPE"})
            };
            let e = s.run(command, missing).unwrap_err().to_string();
            assert!(e.contains("IN") && e.contains("OUT") && e.contains("NOPE"), "{command}: {e}");
        }
        // With two of one name, `index` says which; one that is not that entry refuses.
        assert!(s.run("sch.sheet_entry.remove", json!({"sheet": 0, "id": sym, "entry": "IN", "index": 1})).is_err());
        // The commands refuse a second entry of one name; an imported sheet can have it.
        let rename = |s: &mut Session, name: &str| match &mut s.project.sheets[0].items.iter_mut().find(|i| i.id.0 == sym).unwrap().kind {
            sch::Kind::SheetSymbol(ss) => ss.entries[1].name = name.into(),
            _ => panic!("not a sheet symbol"),
        };
        rename(&mut s, "IN");
        s.run("sch.sheet_entry.move", json!({"sheet": 0, "id": sym, "entry": "IN", "index": 1, "side": "right", "offset": "500mil"})).unwrap();
        assert_eq!((entries(&s)[0].side, entries(&s)[1].offset), (sch::Side::Top, coppercraft_model::geom::mil(500.0)));
        rename(&mut s, "OUT");
        let before = s.undo.len();
        s.run("sch.sheet_entry.remove", json!({"sheet": 0, "id": sym, "entry": "in"})).unwrap();
        assert_eq!(s.undo.len(), before + 1, "one undo step");
        assert_eq!(entries(&s).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["OUT"]);
        assert_eq!(s.project.sheets[0].items.iter().find(|i| i.id == wire.id).unwrap().kind, wire.kind, "the wire stays where it was");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(entries(&s).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["IN", "OUT"]);
    }
}
