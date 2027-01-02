//! Vector PDF documents: the schematic (every sheet), the assembly drawing (each side with
//! courtyards, designators and pin-1 marks, then the BOM) and the fabrication drawing (outline
//! with dimensions, drill table, stackup and notes). Every page has a border and a title block
//! naming the project, the document, the page, the revision and the date.

use crate::BomSettings;
use crate::pdf_table::{Table, fit, table_pages, wrap};
use coppercraft_connect::built::Built;
use coppercraft_connect::channels::LeftOff;
use coppercraft_geom::{Coord, Point, Rect, to_mm};
use coppercraft_model::pcb::{self, Board, Layer, StackKind};
use coppercraft_model::Project;
use coppercraft_render::pdf::{A4_LANDSCAPE, Bookmark, Dest, Doc, PT_PER_MM, Page};
use coppercraft_render::{Canvas, View};
use std::collections::BTreeMap;

const MARGIN: f32 = 10.0 * PT_PER_MM;
const BLOCK_W: f32 = 110.0 * PT_PER_MM;
const BLOCK_H: f32 = 20.0 * PT_PER_MM;
pub(crate) const INK: u32 = 0x000000;
const GREY: u32 = 0x707070;
/// What a variant changes, and words about it dark enough to read on paper.
const AMBER: u32 = 0xF0A020;
const AMBER_INK: u32 = 0xA05A00;
pub(crate) const RULE: u32 = 0xB0B0B0;

/// What every title block says.
pub struct Info<'a> {
    pub project: &'a str,
    pub revision: String,
    pub date: &'a str,
}

impl Info<'_> {
    /// The project's details: its revision is the same one every output header carries.
    pub fn of<'a>(project: &'a Project, date: &'a str) -> Info<'a> {
        Info { project: &project.name, revision: crate::run::revision(project), date }
    }
}

fn fmt_mm(c: Coord) -> String {
    let s = format!("{:.3}", to_mm(c));
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A page with its border and title block; returns the page and the drawing area left above
/// the block, as `(x, y, w, h)` from the bottom left.
pub(crate) fn frame(info: &Info, document: &str, sheet: &str, n: usize, of: usize) -> (Page, (f32, f32, f32, f32)) {
    let mut p = Page::new(A4_LANDSCAPE);
    let (w, h) = (p.width, p.height);
    p.rect((MARGIN, MARGIN), (w - 2.0 * MARGIN, h - 2.0 * MARGIN), Some(0xFFFFFF), Some((0.8, INK)));
    let (bx, by) = (w - MARGIN - BLOCK_W, MARGIN);
    p.rect((bx, by), (BLOCK_W, BLOCK_H), Some(0xFFFFFF), Some((0.8, INK)));
    let row = BLOCK_H / 3.0;
    for i in 1..3 {
        p.line((bx, by + row * i as f32), (bx + BLOCK_W, by + row * i as f32), 0.4, INK);
    }
    let col = BLOCK_W * 0.62;
    p.line((bx + col, by), (bx + col, by + 2.0 * row), 0.4, INK);
    let cell = |p: &mut Page, x: f32, y: f32, label: &str, value: &str, bold: bool| {
        p.text((x + 3.0, y + row - 7.0), 5.0, label, GREY, false, 0.0);
        let (size, w) = if bold { (9.0, BLOCK_W) } else if x > bx { (8.0, BLOCK_W - col) } else { (8.0, col) };
        p.text((x + 3.0, y + 3.0), size, &fit(value, size, w - 6.0, bold), INK, bold, 0.0);
    };
    cell(&mut p, bx, by + 2.0 * row, "Project", info.project, true);
    cell(&mut p, bx, by + row, "Document", &if sheet.is_empty() { document.to_string() } else { format!("{document}: {sheet}") }, false);
    cell(&mut p, bx + col, by + row, "Revision", &info.revision, false);
    cell(&mut p, bx, by, "Date", info.date, false);
    cell(&mut p, bx + col, by, "Page", &format!("{n} of {of}"), false);
    p.text((MARGIN + 3.0, MARGIN + 3.0), 5.0, "CopperCraft", RULE, false, 0.0);
    let area = (MARGIN + 6.0, MARGIN + BLOCK_H + 6.0, w - 2.0 * MARGIN - 12.0, h - 2.0 * MARGIN - BLOCK_H - 12.0);
    (p, area)
}

// ---- schematic

/// Every sheet, one page each, in hierarchy order (each top sheet, then the sheets below it), so
/// page N is "Sheet N of M". Every sheet is printed on its paper with its own border and title
/// block (its sheet template); a sheet saved without a paper size gets the smallest landscape A
/// size that holds it, and only one drawn outside any paper is fitted to A4 with the generic block.
pub fn schematic(project: &Project, date: &str) -> Result<Vec<u8>, String> {
    schematic_with_settings(project, date, Default::default())
}

pub fn schematic_with_settings(project: &Project, date: &str, settings: crate::SchematicPdfSettings) -> Result<Vec<u8>, String> {
    schematic_variant(project, date, settings, None)
}

/// The schematic as built for `variant` (the active one when `None`): parts it leaves off are
/// crossed out in red on their own layer and carry no hover note, and what it changes is drawn as
/// built and marked in amber.
pub fn schematic_variant(project: &Project, date: &str, settings: crate::SchematicPdfSettings, variant: Option<&str>) -> Result<Vec<u8>, String> {
    let variant = match variant {
        // An empty name asks for the base design, whatever variant is active.
        Some("") => None,
        Some(name) if project.variants.iter().any(|v| v.name == name) => Some(name),
        Some(name) => return Err(format!("no variant named {name} (the project has: {})", project.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "))),
        None => project.active_variant().map(|v| v.name.as_str()),
    };
    // Parts go by channel name (R1.2); the board decides for those it has, as for the BOM.
    let design = coppercraft_connect::channels::parts(project);
    let mut off: std::collections::BTreeSet<String> = crate::Rows::build(project, None, variant).map_err(|e| e.to_string())?.not_fitted().into_iter().collect();
    if let Some(b) = project.boards.first() {
        // By part, not name: a board not yet updated may call a part something else.
        let index = coppercraft_connect::variants::Index::new(&design);
        let here = |d: &str| b.components.iter().find(|c| c.designator == d).and_then(|c| index.name_of(&c.part)).unwrap_or(d).to_string();
        for c in &b.components {
            off.remove(&here(&c.designator));
        }
        off.extend(crate::Rows::build(project, Some(b), variant).map_err(|e| e.to_string())?.not_fitted().iter().map(|d| here(d)));
    }
    // Drawn with the values the variant gives.
    let v = variant.and_then(|v| coppercraft_connect::variants::view(project, Some(v), None)).unwrap_or_default();
    let built = Built::new(project, &design, &v, |d| off.contains(d));
    let mut drawn = project.clone();
    let changed: Vec<Vec<Rect>> = (0..project.sheets.len()).map(|i| {
        let Some(d) = built.draw(i, &project.sheets[i]) else { return vec![] };
        drawn.sheets[i] = d.sheet.into();
        d.changed
    }).collect();
    schematic_pages(&drawn, date, settings, &built, &changed)
}

fn schematic_pages(project: &Project, date: &str, settings: crate::SchematicPdfSettings, built: &Built, changed: &[Vec<Rect>]) -> Result<Vec<u8>, String> {
    if project.sheets.is_empty() {
        return Err("the project has no schematic sheets: add one first (sch.sheet.add)".into());
    }
    let info = Info::of(project, date);
    let order = coppercraft_model::frame::sheet_order(project);
    let n = order.len();
    let mut doc = Doc::new(&format!("{} schematic", project.name));
    let mut maps: Vec<Option<Aff>> = vec![];
    for (page, &i) in order.iter().enumerate() {
        let sheet = &project.sheets[i];
        let extent = coppercraft_render::sheet_extent(sheet);
        let sized;
        let src = match coppercraft_model::frame::paper_for(extent) {
            Some(size) if sheet.size.x <= 0 || sheet.size.y <= 0 => {
                let mut p = project.clone();
                p.sheets[i].size = size;
                sized = p;
                &sized
            }
            _ => project,
        };
        // On its own paper, whatever its template draws; only a sheet of no size gets the report frame.
        if src.sheets[i].size.x > 0 && src.sheets[i].size.y > 0 {
            let (p, aff) = framed_sheet(src, i);
            doc.pages.push(p);
            maps.push(Some(aff));
            continue;
        }
        let (mut p, area) = frame(&info, "Schematic", &sheet.name, page + 1, n);
        let mut aff = None;
        if extent.is_empty() {
            p.text((area.0 + area.2 / 2.0, area.1 + area.3 / 2.0), 12.0, "This sheet is empty.", GREY, false, 0.5);
        } else {
            // Fitted to what is drawn, not the whole sheet, so small sheets stay readable.
            let extent = extent.inflate(5_080_000);
            let mut v = View::fit(&mut p, extent, area, false, false).with_images(&project.images);
            let values = coppercraft_render::sheet_diff_pair_values(project, i);
            coppercraft_render::draw_sheet_with_params(&mut v, sheet, &values, &coppercraft_model::params::project_scope(project, sheet));
            coppercraft_render::draw_port_xrefs(&mut v, project, i);
            aff = Some(Aff::of(&v));
        }
        doc.pages.push(p);
        maps.push(aff);
    }
    for (page, &si) in order.iter().enumerate() {
        if let Some(aff) = maps[page] {
            variant_marks(&mut doc.pages[page], aff, &project.sheets[si], &changed[si], |id| built.part(si, id));
        }
    }
    navigation(project, &order, &maps, &mut doc, settings.include_hover_notes, built);
    if !settings.include_bookmarks {
        doc.outline.clear();
    }
    if settings.changes_pages() {
        const PT: f32 = 72.0 / 25.4;
        for p in &mut doc.pages {
            let size = settings.page_pt((p.width, p.height));
            let scale = (settings.scale_mode == crate::ScaleMode::Percent).then(|| settings.scale_percent.max(1.0) / 100.0);
            p.place(size, settings.margin_mm.max(0.0) * PT, scale);
            match settings.colour_set {
                crate::ColourSet::Colour => {}
                crate::ColourSet::Gray => p.recolour(false),
                crate::ColourSet::Mono => p.recolour(true),
            }
        }
    }
    Ok(doc.to_bytes())
}

/// What the variant does to the parts of a sheet: a red cross over those it leaves off, and in amber
/// the values it changes and the parts it fits another in place of.
fn variant_marks<'a>(pg: &mut Page, aff: Aff, sheet: &coppercraft_model::sch::Sheet, changed: &[Rect], part: impl Fn(coppercraft_model::Id) -> Option<&'a coppercraft_connect::built::Part>) {
    let corners = |r: Rect| (aff.at(r.min), aff.at(r.max));
    let ring = |(a, b): ((f32, f32), (f32, f32))| [a, (b.0, a.1), b, (a.0, b.1)];
    for r in changed {
        pg.layer(Some("Variant"));
        pg.fill(&[&ring(corners(r.inflate(150_000)))], AMBER, 80);
        pg.layer(None);
    }
    for it in &sheet.items {
        let coppercraft_model::sch::Kind::Component(c) = &it.kind else { continue };
        let Some(p) = part(it.id) else { continue };
        let (a, b) = corners(coppercraft_model::sch::component_extent(c));
        let mut y = a.1 - 7.0;
        let mut write = |pg: &mut Page, s: &str, colour| {
            pg.text((a.0, y), 6.0, s, colour, false, 0.0);
            y -= 7.0;
        };
        match &p.off {
            LeftOff::None => {}
            LeftOff::All => {
                pg.layer(Some("Not fitted"));
                pg.stroke(&[&[a, b]], false, 0.8, 0xFF0000, 255);
                pg.stroke(&[&[(a.0, b.1), (b.0, a.1)]], false, 0.8, 0xFF0000, 255);
            }
            LeftOff::Some(n) => {
                pg.layer(Some("Not fitted"));
                write(pg, &format!("not fitted: {n}"), 0xFF0000);
            }
        }
        if p.alternate {
            pg.layer(Some("Variant"));
            pg.stroke(&[&ring((a, b))], true, 0.8, AMBER, 255);
        }
        for s in [if p.alternate { "alternate" } else { "" }, &p.note].into_iter().filter(|s| !s.is_empty()) {
            pg.layer(Some("Variant"));
            write(pg, s, AMBER_INK);
        }
        pg.layer(None);
    }
}

/// Where a sheet's drawing sits on its page: page = `o + nm * scale`.
#[derive(Clone, Copy)]
struct Aff {
    o: (f32, f32),
    scale: f64,
}

impl Aff {
    fn of(v: &View) -> Aff {
        Aff { o: v.xy(Point { x: 0, y: 0 }), scale: v.scale }
    }

    fn at(&self, q: Point) -> (f32, f32) {
        (self.o.0 + (q.x as f64 * self.scale) as f32, self.o.1 + (q.y as f64 * self.scale) as f32)
    }
}

/// What a sheet has that a reader jumps to: its parts, nets, ports and sheet symbols, each with
/// the box it covers on the sheet.
#[derive(Default)]
struct Marks {
    parts: Vec<(String, String, Rect)>,
    nets: Vec<(String, Rect)>,
    ports: Vec<PortMark>,
    symbols: Vec<(usize, Rect, Vec<(String, Point)>)>,
    /// Hover notes: title, lines, the box they sit on (component parameters, net members).
    notes: Vec<(String, String, Rect)>,
    net_notes: Vec<(String, Rect)>,
}

struct PortMark {
    name: String,
    rect: Rect,
    group: Option<usize>,
}

/// The net names of each pin by the designator its part is drawn with: one, or one for each
/// channel of a repeated sheet.
type PinNets<'a> = BTreeMap<(&'a str, &'a str), Vec<&'a str>>;

fn pin_nets(nets: &coppercraft_connect::Netlist) -> PinNets<'_> {
    let mut out = PinNets::new();
    for net in &nets.nets {
        for pin in &net.pins {
            let drawn = nets.drawn_names.get(&pin.designator).unwrap_or(&pin.designator);
            let on = out.entry((drawn.as_str(), pin.pin.as_str())).or_default();
            if !on.contains(&net.name.as_str()) {
                on.push(&net.name);
            }
        }
    }
    out
}

/// The hover note, title and text, of a place on the nets `names`: what each of them connects.
fn net_note(names: &[&str], pins: &BTreeMap<&str, &Vec<coppercraft_connect::PinRef>>) -> Option<(String, String)> {
    const NETS: usize = 8;
    let mut names: Vec<(&str, &Vec<coppercraft_connect::PinRef>)> = names.iter().filter_map(|n| Some((*n, *pins.get(n)?))).collect();
    names.sort_by_cached_key(|(n, _)| natural(n));
    let most = 40 / names.len().clamp(1, NETS);
    let list = |list: &[coppercraft_connect::PinRef]| {
        let mut shown: Vec<String> = list.iter().take(most).map(|x| format!("{}-{}", x.designator, x.pin)).collect();
        if list.len() > most {
            shown.push(format!("and {} more", list.len() - most));
        }
        shown.join(", ")
    };
    if let [(name, on)] = names[..] {
        return Some((format!("Net {name}"), format!("{} pins\n{}", on.len(), list(on))));
    }
    let more = names.len().checked_sub(NETS).filter(|n| *n > 0).map(|n| format!("and {n} more"));
    names.truncate(NETS);
    let title: Vec<&str> = names.iter().map(|n| n.0).chain(more.as_deref()).collect();
    let text: Vec<String> = names.iter().map(|(n, on)| format!("{n}: {}", list(on))).chain(more.clone()).collect();
    (!names.is_empty()).then(|| (format!("Nets {}", title.join(", ")), text.join("\n")))
}

fn marks(
    project: &Project,
    si: usize,
    nets: &coppercraft_connect::Netlist,
    include_hover_notes: bool,
    pin_nets: &PinNets,
    built: &Built,
) -> Marks {
    use coppercraft_model::sch::Kind;
    let sheet = &project.sheets[si];
    let mut m = Marks::default();
    for it in &sheet.items {
        // One, or one for each channel of a repeated sheet.
        let mut on: Vec<&str> = nets.nets_at(si, it.id).collect();
        on.sort_unstable();
        on.dedup();
        let at = |r: Rect| on.iter().map(move |n| (n.to_string(), r));
        match &it.kind {
            Kind::Component(c) => {
                // A part the variant leaves off is crossed out and says nothing on hover.
                if include_hover_notes && built.part(si, it.id).is_none_or(|p| p.off != LeftOff::All) {
                    let mut t = vec![];
                    if !c.description.is_empty() {
                        t.push(c.description.clone());
                    }
                    if !c.lib_ref.is_empty() {
                        t.push(format!("Library reference: {}", c.lib_ref));
                    }
                    if let Some(f) = c.footprints.first() {
                        t.push(format!("Footprint: {f}"));
                    }
                    t.extend(c.params.iter().filter(|p| !p.value.is_empty() && !p.name.starts_with('_')).map(|p| format!("{}: {}", p.name, p.value)));
                    m.notes.push((coppercraft_model::sch::part_designator(c), t.join("\n"), coppercraft_model::sch::component_extent(c)));
                    for pin in c.symbol.pins.iter().filter(|pin| !pin.hidden && (pin.part == 0 || pin.part == c.part)) {
                        let r = net_note_rect(c.placement.apply(pin.at), c.placement.apply(pin.hot()));
                        let names = pin_nets.get(&(c.designator.as_str(), pin.number.as_str())).into_iter().flatten();
                        m.net_notes.extend(names.map(|n| (n.to_string(), r)));
                    }
                }
                m.parts.push((coppercraft_model::sch::part_designator(c), c.description.clone(), coppercraft_model::sch::component_extent(c)));
            }
            Kind::Wire { points, .. } if include_hover_notes => {
                m.net_notes.extend(points.windows(2).flat_map(|points| at(net_note_rect(points[0], points[1]))));
            }
            Kind::NetLabel(l) => {
                m.nets.extend(at(l.rect()));
            }
            Kind::PowerPort(p) => {
                m.nets.extend(at(Rect::new(p.at, p.at).inflate(1_270_000)));
            }
            Kind::Port(p) => {
                let r = p.shape().into_iter().collect();
                m.ports.push(PortMark { name: p.name.clone(), rect: r, group: nets.port_groups.get(&(si, it.id)).copied() });
                m.nets.extend(at(r));
            }
            Kind::SheetSymbol(ss) => {
                if let Some(child) = coppercraft_connect::child_sheet(project, ss) {
                    let r = Rect::new(ss.at, ss.at + Point { x: ss.size.x, y: -ss.size.y });
                    m.symbols.push((child, r, ss.entries.iter().map(|e| (e.name.clone(), coppercraft_connect::entry_point(ss, e))).collect()));
                }
            }
            _ => {}
        }
    }
    m
}

fn net_note_rect(a: Point, b: Point) -> Rect {
    // A diagonal's full bounding rectangle could cover unrelated components and wires.
    let rect = if a.x == b.x || a.y == b.y {
        Rect::new(a, b)
    } else {
        let centre = Point { x: a.x.midpoint(b.x), y: a.y.midpoint(b.y) };
        Rect::new(centre, centre)
    };
    rect.inflate(254_000) // 10 mil on either side of the stroke
}

/// Bookmarks (a tree of sheets, each with its parts and nets) and clickable links: a sheet symbol
/// opens its sheet, its entries and that sheet's ports open each other, and a port with no
/// parent symbol opens the next sheet with a port on the same compiled connection.
fn navigation(project: &Project, order: &[usize], maps: &[Option<Aff>], doc: &mut Doc, include_hover_notes: bool, built: &Built) {
    let nets = coppercraft_connect::netlist(project);
    let pin_nets = if include_hover_notes { pin_nets(&nets) } else { PinNets::new() };
    let all: Vec<Marks> = order.iter().map(|&si| marks(project, si, &nets, include_hover_notes, &pin_nets, built)).collect();
    let page_of: BTreeMap<usize, usize> = order.iter().enumerate().map(|(p, &si)| (si, p)).collect();
    let top = |p: usize, r: Rect| maps[p].map(|a| a.at(Point { x: r.min.x, y: r.max.y }));
    let corner = |p: usize, r: Rect| maps[p].map(|a| (a.at(r.min), a.at(r.max)));
    let page_top = |p: usize| Dest::Page { page: p, at: None };
    // Where a port or entry named `name` is on page `p`: its page position.
    let port_dest = |p: usize, name: &str| -> Dest {
        match all[p].ports.iter().find(|port| port.name == name).and_then(|port| top(p, port.rect)) {
            Some(at) => Dest::Page { page: p, at: Some(at) },
            None => page_top(p),
        }
    };
    let mut links: Vec<Vec<(Xy2, Xy2, Dest)>> = vec![vec![]; order.len()];
    type Xy2 = (f32, f32);
    for (p, m) in all.iter().enumerate() {
        let Some(a) = maps[p] else { continue };
        for (child, r, entries) in &m.symbols {
            let Some(&cp) = page_of.get(child) else { continue };
            if let Some((lo, hi)) = corner(p, *r) {
                links[p].push((lo, hi, page_top(cp)));
            }
            for (name, at) in entries {
                let (lo, hi) = (a.at(*at - Point { x: 1_000_000, y: 1_000_000 }), a.at(*at + Point { x: 1_000_000, y: 1_000_000 }));
                links[p].push((lo, hi, port_dest(cp, name)));
            }
        }
        for port in &m.ports {
            let name = &port.name;
            let parent = all.iter().enumerate().find_map(|(pp, pm)| {
                pm.symbols.iter().find(|s| page_of.get(&s.0) == Some(&p) && s.2.iter().any(|e| &e.0 == name)).map(|s| (pp, s.2.iter().find(|e| &e.0 == name).map(|e| e.1)))
            });
            let to = match parent {
                Some((pp, Some(at))) => maps[pp].map(|am| Dest::Page { page: pp, at: Some(am.at(at)) }),
                _ => port.group.and_then(|group| (1..order.len()).map(|k| (p + k) % order.len()).find_map(|q| {
                    let target = all[q].ports.iter().find(|other| other.group == Some(group))?;
                    Some(Dest::Page { page: q, at: top(q, target.rect) })
                })),
            };
            if let (Some(to), Some((lo, hi))) = (to, corner(p, port.rect)) {
                links[p].push((lo, hi, to));
            }
        }
    }
    for (p, ls) in links.into_iter().enumerate() {
        for (lo, hi, to) in ls {
            doc.pages[p].link(lo, hi, to);
        }
    }
    if include_hover_notes {
        // Hover notes: a component's parameters, and what each net connects (as Smart PDF's
        // "include component parameters and net information").
        let pins: BTreeMap<&str, &Vec<coppercraft_connect::PinRef>> = nets.nets.iter().map(|n| (n.name.as_str(), &n.pins)).collect();
        for (p, m) in all.iter().enumerate() {
            for (title, text, r) in m.notes.iter() {
                if let Some((lo, hi)) = corner(p, *r) {
                    doc.pages[p].note(lo, hi, title, text);
                }
            }
            // One note for each place: a viewer shows only the top one of several.
            let mut places: Vec<(Rect, Vec<&str>)> = vec![];
            let mut place_of = BTreeMap::new();
            for (name, r) in m.nets.iter().chain(&m.net_notes) {
                let k = *place_of.entry((r.min.x, r.min.y, r.max.x, r.max.y)).or_insert(places.len());
                if k == places.len() {
                    places.push((*r, vec![]));
                }
                if !places[k].1.contains(&name.as_str()) {
                    places[k].1.push(name);
                }
            }
            for (r, names) in &places {
                if let (Some((lo, hi)), Some((title, text))) = (corner(p, *r), net_note(names, &pins)) {
                    doc.pages[p].note(lo, hi, &title, &text);
                }
            }
        }
    }
    // The bookmark tree: each sheet under the sheet whose symbol first reaches it.
    let mut parent: Vec<Option<usize>> = vec![None; order.len()];
    for (p, m) in all.iter().enumerate() {
        for s in &m.symbols {
            if let Some(&cp) = page_of.get(&s.0) && cp > p && parent[cp].is_none() {
                parent[cp] = Some(p);
            }
        }
    }
    let nat = |a: &str, b: &str| natural(a).cmp(&natural(b));
    let sheet_mark = |p: usize| -> Bookmark {
        let m = &all[p];
        let mut parts = m.parts.clone();
        parts.sort_by(|a, b| nat(&a.0, &b.0));
        let mut seen = std::collections::BTreeSet::new();
        let mut net_marks: Vec<(&String, &Rect)> = m.nets.iter().filter(|(n, _)| seen.insert(n.clone())).map(|(n, r)| (n, r)).collect();
        net_marks.sort_by(|a, b| nat(a.0, b.0));
        let leaf = |title: String, r: &Rect| Bookmark { title, page: p, at: top(p, *r), ..Default::default() };
        let mut children = vec![];
        if !parts.is_empty() {
            children.push(Bookmark { title: format!("Components ({})", parts.len()), page: p, children: parts.iter().map(|(d, desc, r)| leaf(if desc.is_empty() { d.clone() } else { format!("{d}  {desc}") }, r)).collect(), ..Default::default() });
        }
        if !net_marks.is_empty() {
            children.push(Bookmark { title: format!("Nets ({})", net_marks.len()), page: p, children: net_marks.iter().map(|(n, r)| leaf((*n).clone(), r)).collect(), ..Default::default() });
        }
        Bookmark { title: project.sheets[order[p]].name.clone(), page: p, open: false, children, ..Default::default() }
    };
    fn build(p: usize, parent: &[Option<usize>], sheet_mark: &dyn Fn(usize) -> Bookmark) -> Bookmark {
        let mut b = sheet_mark(p);
        b.open = true;
        let mut kids: Vec<Bookmark> = (0..parent.len()).filter(|&c| parent[c] == Some(p)).map(|c| build(c, parent, sheet_mark)).collect();
        kids.append(&mut b.children);
        b.children = kids;
        b
    }
    doc.outline = (0..order.len()).filter(|&p| parent[p].is_none()).map(|p| build(p, &parent, &sheet_mark)).collect();
}

/// A sort key that puts R2 before R10.
fn natural(s: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut word = String::new();
    let mut num = String::new();
    for c in s.chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        if !num.is_empty() {
            out.push((std::mem::take(&mut word), num.parse().unwrap_or(0)));
            num.clear();
        }
        if c != '\0' {
            word.push(c);
        }
    }
    out.push((word, 0));
    out
}

/// The margin Altium leaves round a sheet on the paper, in points (measured from its PDF of a project's sheets).
const PAGE_MARGIN: f32 = 6.7;

/// The paper (points, landscape or portrait as the sheet is) and the scale for a sheet `w` by `h` points: the smallest
/// ISO A paper from A4 to A0 that holds the sheet inside the margin, with the sheet scaled to fill it; a sheet
/// bigger than A0 is scaled down onto A0. A sheet that is itself a paper size (ISO A, Letter or Tabloid) prints
/// on that paper at 1:1, without the margin.
pub(crate) fn paper_fit(w: f32, h: f32) -> ((f32, f32), f32) {
    const A: [(f32, f32); 5] = [(841.89, 595.28), (1190.55, 841.89), (1683.78, 1190.55), (2383.94, 1683.78), (3370.39, 2383.94)];
    let portrait = h > w;
    let ps = |(a, b): (f32, f32)| if portrait { (b, a) } else { (a, b) };
    const US: [(f32, f32); 2] = [(792.0, 612.0), (1224.0, 792.0)];
    // Within half a millimetre.
    if let Some(paper) = A.iter().chain(&US).map(|&a| ps(a)).find(|&(pw, ph)| (w - pw).abs() < 1.4 && (h - ph).abs() < 1.4) {
        return (paper, 1.0);
    }
    let (pw, ph) = A.iter().map(|&a| ps(a)).find(|&(pw, ph)| w + 2.0 * PAGE_MARGIN <= pw && h + 2.0 * PAGE_MARGIN <= ph).unwrap_or_else(|| ps(A[4]));
    ((pw, ph), ((pw - 2.0 * PAGE_MARGIN) / w).min((ph - 2.0 * PAGE_MARGIN) / h))
}

/// Sheet `i` on its own paper, with the frame its template draws. Frame text is selectable and
/// searchable, shrunk to fit its cell.
fn framed_sheet(project: &Project, i: usize) -> (Page, Aff) {
    let sheet = &project.sheets[i];
    let (w, h) = ((to_mm(sheet.size.x) as f32) * PT_PER_MM, (to_mm(sheet.size.y) as f32) * PT_PER_MM);
    // Altium prints a sheet on the smallest ISO paper that holds it with a small margin, scaled up to fill that paper.
    let ((pw, ph), scale) = paper_fit(w, h);
    let mut p = Page::new((pw, ph));
    let mut v = View::fit(&mut p, coppercraft_render::frame::sheet_page(sheet), ((pw - w * scale) / 2.0, (ph - h * scale) / 2.0, w * scale, h * scale), false, false).with_images(&project.images);
    coppercraft_render::frame::draw_page(&mut v, project, i);
    let aff = Aff::of(&v);
    (p, aff)
}

// ---- assembly

fn side_parts(b: &Board, bottom: bool) -> impl Iterator<Item = &pcb::Component> {
    b.components.iter().map(|c| &**c).filter(move |c| c.bottom() == bottom)
}

/// The first pad named 1 (or A1), the one a pin-1 mark goes on.
fn pin1(prims: &[pcb::Kind]) -> Option<Point> {
    let pads: Vec<&pcb::Pad> = prims.iter().filter_map(|k| if let pcb::Kind::Pad(p) = k { Some(p) } else { None }).collect();
    if pads.len() < 2 {
        return None;
    }
    pads.iter().find(|p| p.name == "1").or_else(|| pads.iter().find(|p| p.name.eq_ignore_ascii_case("A1"))).map(|p| p.at)
}

/// The mechanical layer the fab drawing shows beside the outline: dimensions and notes
/// (pcb.place.dimension draws there by default).
const DRAWING_LAYER: Layer = Layer::Mechanical(1);

fn courtyard_layer(l: Layer) -> bool {
    matches!(l, Layer::Mechanical(15) | Layer::Mechanical(16))
}

fn kind_bbox(k: &pcb::Kind) -> Rect {
    match k {
        pcb::Kind::Track { a, b, .. } => [*a, *b].into_iter().collect(),
        pcb::Kind::Fill { a, b, angle, .. } => coppercraft_model::outline::fill_ring(*a, *b, *angle).into_iter().collect(),
        pcb::Kind::Arc { arc, .. } => arc.bbox(),
        pcb::Kind::Pad(p) => coppercraft_render::pad_outline(p.at, p.angle, p.shape, p.size).into_iter().collect(),
        pcb::Kind::Region { polygon, .. } => polygon.outline.iter().copied().collect(),
        pcb::Kind::Via(v) => Rect::new(v.at, v.at).inflate(v.diameter / 2),
        pcb::Kind::Text(_) | pcb::Kind::Pour(_) => Rect::EMPTY,
        pcb::Kind::Dimension(d) => d.bbox(),
    }
}

/// One side of the board as an assembler sees it: outline, pads, courtyards, pin-1 dots and
/// designators. The bottom is drawn as seen from below (mirrored left to right).
fn assembly_side(p: &mut Page, area: (f32, f32, f32, f32), b: &Board, bottom: bool, fitted: &dyn Fn(&str) -> bool) {
    let copper = b.stack.copper_count().max(2);
    let extent = coppercraft_render::outline_extent(b).inflate(1_000_000);
    let outline = coppercraft_render::outline_points(b);
    let cutouts = coppercraft_render::cutout_points(b);
    let mut v = View::fit(p, extent, area, false, bottom);
    let hair = v.hairline();
    if outline.len() > 2 {
        let mut rings: Vec<&[Point]> = vec![&outline];
        rings.extend(cutouts.iter().map(Vec::as_slice));
        v.fill(&rings, 0xF4F7F0, 255);
        v.polyline(&outline, 1.0, INK, 255, true);
        for c in &cutouts {
            v.polyline(c, 1.0, INK, 255, true);
        }
    }
    let side_copper = if bottom { Layer::Copper(copper as u8 - 1) } else { Layer::Copper(0) };
    let mut labels = vec![];
    for c in side_parts(b, bottom) {
        let prims = coppercraft_render::placed(c, b.flip());
        let dnp = !fitted(&c.designator);
        for k in &prims {
            if let pcb::Kind::Pad(pad) = k
                && (pad.layer == side_copper || pad.layer == Layer::MultiLayer)
            {
                let ring = coppercraft_render::pad_outline(pad.at, pad.angle, pad.shape, pad.size);
                v.fill(&[&ring], 0xC8C8C8, 255);
            }
        }
        let mut court = Rect::EMPTY;
        for k in prims.iter().filter(|k| courtyard_layer(coppercraft_render::layer_of(k))) {
            court = court.union(kind_bbox(k));
            let col = if dnp { 0xB0B0B0 } else { 0x006080 };
            match k {
                pcb::Kind::Track { a, b, .. } => v.polyline(&[*a, *b], (hair * 3.0).max(0.5), col, 255, false),
                pcb::Kind::Arc { arc, .. } => v.polyline(&arc.flatten(10_000), (hair * 3.0).max(0.5), col, 255, false),
                pcb::Kind::Region { polygon, .. } => v.polyline(&polygon.outline, (hair * 3.0).max(0.5), col, 255, true),
                _ => {}
            }
        }
        if court.is_empty() {
            court = prims.iter().filter(|k| matches!(k, pcb::Kind::Pad(_))).fold(Rect::EMPTY, |r, k| r.union(kind_bbox(k)));
        }
        if court.is_empty() {
            court = Rect::new(c.placement.at, c.placement.at).inflate(500_000);
        }
        if !dnp && let Some(at) = pin1(&prims) {
            v.disc(at, 0, 1.6, 0xD00000, 255);
        }
        labels.push((c.designator.clone(), court, dnp));
    }
    // Designators last, over everything, sized to their courtyard.
    for (d, court, dnp) in labels {
        let tall = court.height() > court.width() * 5 / 4;
        let (long, short) = if tall { (court.height(), court.width()) } else { (court.width(), court.height()) };
        let chars = d.chars().count().max(1) as Coord;
        let height = (short * 45 / 100).min(long * 80 / 100 / chars * 10 / 7).clamp(350_000, 1_500_000);
        // Upright text, turned a quarter to run along a tall part so it reads from the right
        // edge of the page; the bottom view mirrors it back, so it is drawn mirrored there.
        let text = if dnp { format!("{d} DNP") } else { d };
        let w = v.len(height / 8).max(0.4);
        let c = court.centre();
        let turn = match (tall, bottom) {
            (false, _) => 0.0,
            (true, false) => 90.0,
            (true, true) => 270.0,
        };
        let segs: Vec<(Point, Point)> = coppercraft_render::text_segments(&text, c, height, 0.0, bottom, (0.5, 0.5)).into_iter().map(|(a, b)| (c + (a - c).rotated(turn), c + (b - c).rotated(turn))).collect();
        v.segments(&segs, w, if dnp { 0x909090 } else { INK });
    }
}

/// Top and bottom assembly views (the bottom only when parts are on it), then the BOM.
pub fn assembly(project: &Project, board_index: usize, variant: Option<&str>, date: &str, warnings: &mut Vec<String>) -> Result<Vec<u8>, String> {
    // A panel draws every copy of its Embedded Board Arrays.
    let flat = coppercraft_model::panel::flatten_project(project, board_index)?;
    let project = &flat;
    let b = project.boards.get(board_index).map(|x| &**x).ok_or(format!("no board {board_index} in the project (pcb.board.add first)"))?;
    if coppercraft_render::board_extent(b).is_empty() {
        return Err("the board is empty: give it an outline (pcb.outline.rect) and place parts first".into());
    }
    let info = Info::of(project, date);
    let rows = crate::Rows::build(project, Some(b), variant).map_err(|e| e.to_string())?;
    let left_off = rows.not_fitted();
    let fitted = |d: &str| !left_off.iter().any(|x| x == d);
    let mut pages: Vec<(Page, String)> = vec![];
    for bottom in [false, true] {
        let n = side_parts(b, bottom).count();
        if bottom && n == 0 {
            continue;
        }
        let name = if bottom { "Bottom side (seen from below)" } else { "Top side" };
        let (mut p, (x, y, w, h)) = frame(&info, "Assembly", name, 0, 0);
        p.text((x, y + h - 12.0), 12.0, name, INK, true, 0.0);
        let mut note = format!("{n} part{} on this side.", if n == 1 { "" } else { "s" });
        if !bottom && side_parts(b, true).count() == 0 {
            note.push_str(" No parts on the bottom side.");
        }
        note.push_str(" Red dot: pin 1. Outlines: courtyards.");
        p.text((x, y + h - 24.0), 8.0, &note, GREY, false, 0.0);
        assembly_side(&mut p, (x, y, w, h - 32.0), b, bottom, &fitted);
        pages.push((p, name.into()));
    }
    let (header, rows) = rows.bom(&BomSettings::default(), warnings);
    warnings.retain(|w| !w.starts_with(crate::outputs::NO_SUPPLIER));
    pages.extend(table_pages(&info, "Assembly", "Bill of materials", "Bill of materials", &header, &rows));
    Ok(numbered(&info, "Assembly", pages).to_bytes())
}

/// A bill of materials on its own: the table, on as many pages as it takes.
pub fn bom(project: &Project, variant: Option<&str>, header: &[String], rows: &[Vec<String>], date: &str) -> Vec<u8> {
    let info = Info::of(project, date);
    let variant = variant.unwrap_or_default();
    let heading = if variant.is_empty() { "Bill of Materials".to_string() } else { format!("Bill of Materials, variant {variant}") };
    numbered(&info, "Bill of Materials", table_pages(&info, "Bill of Materials", variant, &heading, header, rows)).to_bytes()
}

/// The finished pages, with "n of m" in each title block.
pub(crate) fn numbered(info: &Info, document: &str, pages: Vec<(Page, String)>) -> Doc {
    let n = pages.len();
    let pages: Vec<(Page, String)> = pages
        .into_iter()
        .enumerate()
        .map(|(i, (mut p, sheet))| {
            // The frame was drawn with page 0 of 0: cover that cell and write the real number.
            let (bx, by) = (p.width - MARGIN - BLOCK_W, MARGIN);
            let col = BLOCK_W * 0.62;
            let row = BLOCK_H / 3.0;
            p.rect((bx + col + 0.6, by + 0.6), (BLOCK_W - col - 1.2, row - 1.0), Some(0xFFFFFF), None);
            p.text((bx + col + 3.0, by + row - 7.0), 5.0, "Page", GREY, false, 0.0);
            p.text((bx + col + 3.0, by + 3.0), 8.0, &format!("{} of {n}", i + 1), INK, false, 0.0);
            (p, sheet)
        })
        .collect();
    let mut d = Doc::new(&format!("{} {}", info.project, document.to_lowercase()));
    d.pages = pages.into_iter().map(|(p, _)| p).collect();
    d
}

// ---- fabrication drawing

/// Drill symbol `n` (one per tool) centred on `c`, `r` points across.
fn drill_symbol(canvas: &mut dyn Canvas, n: usize, (x, y): (f32, f32), r: f32) {
    let w = 0.5;
    let poly = |k: usize, rot: f32| -> Vec<(f32, f32)> { (0..k).map(|i| { let t = rot + i as f32 * std::f32::consts::TAU / k as f32; (x + r * t.cos(), y + r * t.sin()) }).collect() };
    use std::f32::consts::FRAC_PI_2;
    match n % 8 {
        0 => {
            canvas.ring((x, y), r, w, INK);
            canvas.stroke(&[&[(x - r, y), (x + r, y)], &[(x, y - r), (x, y + r)]], false, w, INK, 255);
        }
        1 => canvas.stroke(&[&poly(4, std::f32::consts::FRAC_PI_4)], true, w, INK, 255),
        2 => canvas.stroke(&[&poly(3, FRAC_PI_2)], true, w, INK, 255),
        3 => canvas.stroke(&[&[(x - r, y - r), (x + r, y + r)], &[(x - r, y + r), (x + r, y - r)]], false, w, INK, 255),
        4 => canvas.stroke(&[&poly(4, 0.0)], true, w, INK, 255),
        5 => canvas.stroke(&[&poly(6, 0.0)], true, w, INK, 255),
        6 => {
            canvas.ring((x, y), r, w, INK);
            canvas.stroke(&[&[(x - r * 0.7, y - r * 0.7), (x + r * 0.7, y + r * 0.7)], &[(x - r * 0.7, y + r * 0.7), (x + r * 0.7, y - r * 0.7)]], false, w, INK, 255);
        }
        _ => canvas.stroke(&[&poly(3, -FRAC_PI_2)], true, w, INK, 255),
    }
}

fn arrow(p: &mut Page, tip: (f32, f32), dir: (f32, f32)) {
    let (l, s) = (5.0, 1.6);
    let back = (tip.0 - dir.0 * l, tip.1 - dir.1 * l);
    let n = (-dir.1 * s, dir.0 * s);
    p.fill(&[&[tip, (back.0 + n.0, back.1 + n.1), (back.0 - n.0, back.1 - n.1)]], INK, 255);
}

/// A dimension between two page points along x (`horizontal`) or y, offset to `at`.
fn dimension(p: &mut Page, a: (f32, f32), b: (f32, f32), at: f32, horizontal: bool, label: &str) {
    if horizontal {
        p.line((a.0, a.1), (a.0, at - 3.0), 0.3, GREY);
        p.line((b.0, b.1), (b.0, at - 3.0), 0.3, GREY);
        p.line((a.0, at), (b.0, at), 0.4, INK);
        arrow(p, (a.0, at), (-1.0, 0.0));
        arrow(p, (b.0, at), (1.0, 0.0));
        p.text(((a.0 + b.0) / 2.0, at - 9.0), 8.0, label, INK, false, 0.5);
    } else {
        p.line((a.0, a.1), (at - 3.0, a.1), 0.3, GREY);
        p.line((b.0, b.1), (at - 3.0, b.1), 0.3, GREY);
        p.line((at, a.1), (at, b.1), 0.4, INK);
        arrow(p, (at, a.1), (0.0, -1.0));
        arrow(p, (at, b.1), (0.0, 1.0));
        p.text_up((at - 3.0, (a.1 + b.1) / 2.0), 8.0, label, INK, 0.5);
    }
}

/// The smallest value of `key` over the enabled rules of `kind`.
fn rule_min(b: &Board, kind: &str, key: &str) -> Option<Coord> {
    b.rules.iter().filter(|r| r.enabled() && r.kind().name().eq_ignore_ascii_case(kind)).filter_map(|r| r.length(key)).map(|l| l.0).min()
}

/// The board outline with overall dimensions and drill symbols, then the drill table, the
/// stackup and the fab notes.
pub fn fab_drawing(project: &Project, board_index: usize, date: &str) -> Result<Vec<u8>, String> {
    // A panel draws every copy of its Embedded Board Arrays.
    let flat = coppercraft_model::panel::flatten_project(project, board_index)?;
    let project = &flat;
    let b = project.boards.get(board_index).map(|x| &**x).ok_or(format!("no board {board_index} in the project (pcb.board.add first)"))?;
    let outline = coppercraft_render::outline_points(b);
    if outline.len() < 3 {
        return Err("the board has no outline: draw one first (pcb.outline.rect)".into());
    }
    let info = Info::of(project, date);
    let (mut p, (x, y, w, h)) = frame(&info, "Fabrication drawing", "", 1, 1);
    let panel = 92.0 * PT_PER_MM;
    let bbox: Rect = outline.iter().copied().collect();
    let drills = coppercraft_gerber::drills(b);
    let drill_rows = coppercraft_gerber::table::drill_rows(&drills);
    let drill_sizes = coppercraft_gerber::table::drill_sizes(&drills);
    // The drawing: left of the tables, with room for the dimensions below and to the left.
    let area = (x + 28.0, y + 28.0, w - panel - 40.0, h - 40.0);
    let (x0, y0, x1, y1) = {
        let cutouts = coppercraft_render::cutout_points(b);
        // Mechanical 1 (dimensions, notes, placed drill and stack tables) is drawn too, and may
        // reach past the outline.
        let mut tables = coppercraft_gerber::table::board_kinds(b);
        // Dimensions as the lines and text they draw.
        tables.extend(b.items.iter().flat_map(|i| if let pcb::Kind::Dimension(d) = &i.kind { d.shapes() } else { vec![] }));
        let mech: Vec<&pcb::Kind> = b.items.iter().map(|i| &i.kind).chain(&tables).filter(|k| matches!(k, pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } if *layer == DRAWING_LAYER) || matches!(k, pcb::Kind::Text(t) if t.layer == DRAWING_LAYER)).collect();
        let fit = mech.iter().fold(bbox, |r, k| match k {
            pcb::Kind::Text(t) => {
                let box_: Rect = coppercraft_gerber::font::board_text(t).into_iter().flat_map(|(a, b)| [a, b]).collect();
                let box_ = if box_.is_empty() { Rect::new(t.at, t.at) } else { box_.inflate(t.stroke / 2) };
                r.union(box_)
            }
            k => r.union(kind_bbox(k)),
        });
        let mut v = View::fit(&mut p, fit, area, false, false);
        let mut rings: Vec<&[Point]> = vec![&outline];
        rings.extend(cutouts.iter().map(Vec::as_slice));
        v.fill(&rings, 0xEEF3E6, 255);
        v.polyline(&outline, 1.2, INK, 255, true);
        for c in &cutouts {
            v.polyline(c, 1.2, INK, 255, true);
        }
        // A panel's V-score lines, dashed and labelled.
        let dash = bbox.width().max(bbox.height()) / 120;
        let label = bbox.width().max(bbox.height()) / 70;
        for (a, z) in vscores(b) {
            let n = ((z - a).length() / (2 * dash) as f64).ceil().max(1.0) as i64;
            let at = |k: i64| coppercraft_geom::pt(a.x + (z.x - a.x) * k / (2 * n), a.y + (z.y - a.y) * k / (2 * n));
            let segs: Vec<(Point, Point)> = (0..n).map(|i| (at(2 * i), at(2 * i + 1))).collect();
            v.segments(&segs, 0.9, 0xC0392B);
            let vertical = a.x == z.x;
            v.text("V-SCORE", if vertical { coppercraft_geom::pt(a.x - label / 3, a.y.min(z.y) + label) } else { coppercraft_geom::pt(a.x.min(z.x) + label, a.y + label / 3) }, label, if vertical { 90.0 } else { 0.0 }, false, (0.0, 0.0), 0.6, 0xC0392B);
        }
        for k in &mech {
            match k {
                pcb::Kind::Track { a, b, width, .. } => v.segments(&[(*a, *b)], v.len(*width).max(0.4), INK),
                pcb::Kind::Arc { arc, width, .. } => v.polyline(&arc.flatten(coppercraft_geom::mm(0.01)), v.len(*width).max(0.4), INK, 255, false),
                pcb::Kind::Text(t) => {
                    let at = coppercraft_gerber::font::ink_baseline(t);
                    for (line, off) in coppercraft_gerber::font::text_lines(t) {
                        v.text_sized(&line, at + off.rotated(t.angle), t.height, t.wide(), t.angle, t.mirror, (0.0, 0.0), v.len(t.stroke).max(0.4), INK);
                    }
                }
                _ => {}
            }
        }
        let (lo, hi) = (v.xy(bbox.min), v.xy(bbox.max));
        let mut syms = vec![];
        for (i, holes) in drill_sizes.iter().enumerate() {
            let d = holes.first().map_or(0, |d| d.dia);
            let r = (v.len(d) / 2.0).clamp(1.8, 4.0);
            for h in holes {
                syms.push((i, v.xy(h.at), r));
            }
        }
        for (i, at, r) in &syms {
            drill_symbol(v.canvas, *i, *at, *r);
        }
        (lo.0, lo.1, hi.0, hi.1)
    };
    dimension(&mut p, (x0, y0), (x1, y0), y0 - 16.0, true, &format!("{} mm", fmt_mm(bbox.width())));
    dimension(&mut p, (x0, y0), (x0, y1), x0 - 16.0, false, &format!("{} mm", fmt_mm(bbox.height())));
    p.text((x, y + h - 12.0), 12.0, "Fabrication drawing", INK, true, 0.0);
    p.text((x, y + h - 24.0), 8.0, "Seen from the top. Dimensions in millimetres. Drill symbols as in the drill table.", GREY, false, 0.0);

    // The panel on the right: drill table, stackup, notes.
    let px = x + w - panel;
    let mut top = y + h - 4.0;
    p.text((px, top - 8.0), 10.0, "Drill table", INK, true, 0.0);
    top -= 14.0;
    let header: Vec<String> = std::iter::once("Symbol".to_string()).chain(drill_rows[0].iter().cloned()).collect();
    let rows: Vec<Vec<String>> = drill_rows.iter().skip(1).map(|r| std::iter::once(String::new()).chain(r.iter().cloned()).collect()).collect();
    let line = 8.0 * 1.3;
    Table::new(&header, &rows, &[false, true, false, false, true], 7.5, panel).draw(&mut p, (px, top), y, (0, 0));
    for i in 0..drill_sizes.len() {
        let cy = top - line - 2.0 - (i as f32 + 0.5) * (7.5 * 1.3 + 2.0);
        drill_symbol(&mut p, i, (px + 12.0, cy), 3.0);
    }
    top -= drill_rows.len() as f32 * (7.5 * 1.3 + 2.0) + 14.0;

    p.text((px, top - 8.0), 10.0, "Stackup (top to bottom)", INK, true, 0.0);
    top -= 14.0;
    let header: Vec<String> = ["Layer", "Type", "Material", "Thickness (mm)", "Dk"].iter().map(|s| s.to_string()).collect();
    let kind = |k: StackKind| match k {
        StackKind::Signal => "Copper",
        StackKind::Plane => "Copper plane",
        StackKind::Dielectric => "Dielectric",
        StackKind::SolderMask => "Solder mask",
        StackKind::Overlay => "Silkscreen",
        StackKind::Paste => "Paste",
    };
    let rows: Vec<Vec<String>> = b
        .stack
        .layers
        .iter()
        .filter(|l| l.kind != StackKind::Paste)
        .map(|l| vec![l.shown().to_string(), kind(l.kind).into(), l.material.clone(), if l.thickness > 0 { fmt_mm(l.thickness) } else { String::new() }, l.dielectric_constant.map(|d| format!("{d:.2}")).unwrap_or_default()])
        .chain(std::iter::once(vec!["Finished".into(), String::new(), String::new(), fmt_mm(b.thickness()), String::new()]))
        .collect();
    Table::new(&header, &rows, &[false, false, false, true, true], 7.5, panel).draw(&mut p, (px, top), y, (0, 0));
    top -= (rows.len() as f32 + 1.0) * (7.5 * 1.3 + 2.0) + 14.0;

    p.text((px, top - 8.0), 10.0, "Notes", INK, true, 0.0);
    top -= 18.0;
    for (i, n) in notes(b).iter().enumerate() {
        let lines = wrap(n, |s| coppercraft_render::pdf::text_width(s, 7.5, false) > panel - 14.0);
        p.text((px, top), 7.5, &format!("{}.", i + 1), INK, false, 0.0);
        for l in lines {
            if top < y + 4.0 {
                break;
            }
            p.text((px + 12.0, top), 7.5, &l, INK, false, 0.0);
            top -= 7.5 * 1.3;
        }
        top -= 3.0;
    }
    let mut doc = Doc::new(&format!("{} fabrication drawing", project.name));
    doc.pages.push(p);
    Ok(doc.to_bytes())
}

/// The board's V-score lines (tracks on [`Layer::VSCORE`]).
fn vscores(b: &Board) -> Vec<(Point, Point)> {
    b.items.iter().filter_map(|i| match i.kind {
        pcb::Kind::Track { layer: Layer::VSCORE, a, b, .. } => Some((a, b)),
        _ => None,
    }).collect()
}

/// The fab notes: what to build, from the stack, the fab spec and the rules in force.
pub(crate) fn notes(b: &Board) -> Vec<String> {
    let fab = b.fab.clone().unwrap_or_default();
    let cu = b.stack.copper_count();
    let mut out = vec![
        format!("Material {}, {cu} copper layers, finished thickness {} mm.", crate::fabnotes::material(b), fmt_mm(b.thickness())),
        format!("Surface finish: {}.", fab.finish),
        format!("Solder mask: {}, both sides. Silkscreen: {}.", fab.mask, fab.silk),
    ];
    match &fab.rules {
        Some(r) => out.push(format!("Designed to the {} rules ({}, checked {}).", r.name, r.source, r.checked)),
        None => out.push("Designed to the board's own design rules (no fab rules template imported).".into()),
    }
    let mut mins = vec![];
    for (label, kind, key) in [
        ("track", "Width", "MINLIMIT"),
        ("spacing", "Clearance", "GAP"),
        ("hole", "HoleSize", "MINLIMIT"),
        ("annular ring", "MinimumAnnularRing", "MINIMUMRING"),
        ("via diameter", "RoutingVias", "MINWIDTH"),
        ("via hole", "RoutingVias", "MINHOLEWIDTH"),
        ("copper to edge", "BoardOutlineClearance", "GAP"),
    ] {
        if let Some(v) = rule_min(b, kind, key) {
            mins.push(format!("{label} {} mm", fmt_mm(v)));
        }
    }
    if !mins.is_empty() {
        out.push(format!("Minimums in the design rules: {}.", mins.join(", ")));
    }
    let copies = b.components.first().and_then(|c| coppercraft_model::panel::base_designator(&c.designator)).map_or(0, |d| {
        b.components.iter().filter(|c| coppercraft_model::panel::base_designator(&c.designator) == Some(d)).count()
    });
    if copies > 1 {
        out.push(format!("Panel of {copies} boards: designators carry the copy number (R1_1, R1_2...)."));
    }
    if !vscores(b).is_empty() {
        out.push("V-score along the dashed lines marked V-SCORE (also in the V_Score Gerber); the boards touch with no gap.".into());
    }
    out.push("Drill sizes are finished hole sizes.".into());
    out.push("The Gerber and drill files define the features; this drawing is for reference. Where they differ, ask before building.".into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_render::pdf;

    fn assert_fab_annotation(plain: &[u8], marked: &[u8], label: &str) {
        let plain = pdf::text(plain);
        let marked = pdf::text(marked);
        let show_label = format!("({label}) Tj");
        assert!(!plain.contains(&show_label) && marked.contains(&show_label), "missing placed label {label}");
        assert!(marked.matches(" S Q\n").count() > plain.matches(" S Q\n").count(), "no new strokes for {label}");
    }

    fn outlined(project: &str, date: &str) -> (Project, Vec<u8>) {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::Edge;
        let r = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(25.0)), pt(0, mm(25.0))];
        let outline = (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
        let mut p = Project::new(project);
        p.boards.push(Board { name: project.into(), outline, ..Default::default() }.into());
        let plain = fab_drawing(&p, 0, date).unwrap();
        (p, plain)
    }

    #[test]
    fn smart_pdf_places_notes_on_compiled_wires_and_pins() {
        use coppercraft_model::sch::Kind;
        let mut session = coppercraft_engine::session();
        session.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
        let project = &session.project;
        let netlist = coppercraft_connect::netlist(project);
        let pin_nets = pin_nets(&netlist);
        let notes = marks(project, 0, &netlist, true, &pin_nets, &Default::default()).net_notes;
        let items = &project.sheets[0].items;
        assert!(items.iter().any(|item| {
            let Kind::Wire { points, .. } = &item.kind else { return false };
            let Some(name) = netlist.items.get(&(0, item.id)) else { return false };
            points.windows(2).any(|p| notes.contains(&(name.clone(), net_note_rect(p[0], p[1]))))
        }));
        assert!(items.iter().any(|item| {
            let Kind::Component(component) = &item.kind else { return false };
            component.symbol.pins.iter().filter(|pin| !pin.hidden && (pin.part == 0 || pin.part == component.part)).any(|pin| {
                let Some(net) = pin_nets.get(&(component.designator.as_str(), pin.number.as_str())) else { return false };
                let a = component.placement.apply(pin.at);
                let b = component.placement.apply(pin.hot());
                notes.contains(&(net[0].into(), net_note_rect(a, b)))
            })
        }));
        assert!(marks(project, 0, &netlist, false, &pin_nets, &Default::default()).net_notes.is_empty());
    }

    /// Mechanical 1 (dimensions, notes) appears on the fab drawing, even outside the outline.
    #[test]
    fn the_fab_drawing_shows_mechanical_1() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::{Item, Kind, Text};
        let (mut p, plain) = outlined("M", "2026-12-20");
        let l = DRAWING_LAYER;
        let item = |kind| Item { id: coppercraft_model::Id(0), origin: None, net: None, kind };
        p.boards[0].items.push(item(Kind::Track { layer: l, a: pt(0, mm(-5.0)), b: pt(mm(40.0), mm(-5.0)), width: mm(0.15) }).into());
        let label = "Mechanical 1 note";
        p.boards[0].items.push(item(Kind::Text(Text { layer: l, at: pt(mm(15.0), mm(-4.5)), text: label.into(), height: mm(1.5), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })).into());
        let marked = fab_drawing(&p, 0, "2026-12-20").unwrap();
        assert_fab_annotation(&plain, &marked, label);
        if let Ok(out) = std::env::var("COPPERCRAFT_FAB_PDF") {
            std::fs::write(out, &marked).unwrap();
        }
    }

    /// A TrueType note stands on its baseline where a stroke note at the same place does.
    #[test]
    fn the_fab_drawing_puts_a_true_type_note_on_its_baseline() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::{Item, Kind, Text, TextFont};
        let (mut p, _) = outlined("N", "2026-12-20");
        let l = DRAWING_LAYER;
        let at = pt(mm(15.0), mm(10.0));
        let make = |font, on_baseline| Item { id: coppercraft_model::Id(0), origin: None, net: None, kind: Kind::Text(Text { layer: l, at, text: "NOTE".into(), height: mm(1.5), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font, text_box: None, on_baseline }) };
        p.boards[0].items.push(make(TextFont::Stroke, false).into());
        let note_at = |pdf: &[u8]| {
            let text = pdf::text(pdf);
            let line = text.lines().find(|l| l.contains("(NOTE) Tj")).expect("the note is drawn");
            let before = line.split(" Tm").next().expect("a text matrix");
            let mut numbers = before.rsplit(' ');
            (numbers.next().unwrap().to_string(), numbers.next().unwrap().to_string())
        };
        let stroke = note_at(&fab_drawing(&p, 0, "2026-12-20").unwrap());
        if let Kind::Text(t) = &mut p.boards[0].items.last_mut().unwrap().kind {
            t.font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
            t.on_baseline = true;
        }
        let baseline = note_at(&fab_drawing(&p, 0, "2026-12-20").unwrap());
        assert_eq!(baseline, stroke, "the TrueType note moved off the stroke note's baseline");
    }

    /// A dimension object on Mechanical 1 is drawn on the fab drawing as its lines and value.
    #[test]
    fn the_fab_drawing_shows_dimension_objects() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::dimension::{DimKind, Dimension};
        use coppercraft_model::pcb::{Item, Kind};
        let (mut p, plain) = outlined("D", "2026-12-21");
        let mut d = Dimension::new(DimKind::Linear, DRAWING_LAYER, vec![pt(0, 0), pt(mm(40.0), 0)]);
        d.offset = mm(-5.0);
        d.prefix = "Placed span ".into();
        let label = d.label();
        p.boards[0].items.push(Item { id: coppercraft_model::Id(0), origin: None, net: None, kind: Kind::Dimension(d) }.into());
        let marked = fab_drawing(&p, 0, "2026-12-21").unwrap();
        assert_fab_annotation(&plain, &marked, &label);
    }

    /// A layer-stack table placed on Mechanical 1 is drawn with its ruled lines and title.
    #[test]
    fn the_fab_drawing_shows_a_placed_layer_stack_table() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::{FabTable, TableKind};
        let (mut p, plain) = outlined("T", "2026-12-20");
        p.boards[0].tables.push(FabTable { id: coppercraft_model::Id(9), kind: TableKind::LayerStack, layer: DRAWING_LAYER, at: pt(mm(45.0), mm(25.0)), height: mm(1.0) });
        let tabled = fab_drawing(&p, 0, "2026-12-20").unwrap();
        assert_fab_annotation(&plain, &tabled, "LAYER STACK");
    }
}
