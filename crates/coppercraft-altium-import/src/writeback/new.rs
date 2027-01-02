//! A whole project as new Altium files, with no originals to start from: a PrjPcb, one SchDoc
//! per sheet and one PcbDoc per board. Boards go through the same writer as an edited board
//! (every object is new), sheets are written record by record here.

mod dimensions;
mod sheet_records;
mod solids;

use super::ends::{Ends, e5};
use super::{Conv, Rendered, Report, altium_id, copper::Known, letters, settings, write_board};
use crate::{Error, pcb::Ctx};
use coppercraft_altium::pcb::build::{self, CopperLayer, Dielectric};
use coppercraft_altium::ole::Stream;
use coppercraft_altium::pcb::{Data, OutlineArc, OutlineVertex, PcbDoc, Primitive, PropRecord, Records, nm_to_units};
use coppercraft_altium::sch::{PLAIN_POINTS, Record, RecordType as T, point_names};
use coppercraft_model::{Param, Project};
use coppercraft_model::expansion::{Expansions, MASK_GROWTH};
use coppercraft_model::geom::{Placement, Point, to_mm};
use coppercraft_model::pcb::{Board, Component as PcbComponent, Edge, Item, Kind as PcbKind, Layer, Rule, RuleKind, StackKind, StackLayer};
use coppercraft_model::sch::{Component, Justify, Kind, LabelRoom, PinType, PortIo, PowerStyle, Shape, Sheet, Side, Style};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use sheet_records::{Face, Frame, HEADER, R, W, from_top, ink, quarter, sheet_doc};
pub(super) use sheet_records::{BODY, LINE, footprint_records, justification, param_record, shape_colours};

/// Write `project` as new Altium files into `dir`: `<name>.PrjPcb`, its SchDocs and PcbDocs.
pub fn export_new(project: &Project, dir: &Path) -> Result<Report, Error> {
    export_new_with(project, &[], dir, &BTreeSet::new())
}

/// [`export_new`] with the library's `parts`, for the symbols of the alternates that variants fit,
/// and the folders it writes nothing in (`kept`, links followed).
pub fn export_new_with(project: &Project, parts: &[coppercraft_parts::Part], dir: &Path, kept: &BTreeSet<PathBuf>) -> Result<Report, Error> {
    export_new_unless(project, parts, &[], dir, |files| super::keep_out(files, dir, kept))
}

/// [`export_new_with`], with the project's other files (`others`), unless `refuse`, which sees
/// every file before one is written, says no.
pub fn export_new_unless<E: From<Error>>(project: &Project, parts: &[coppercraft_parts::Part], others: &[(String, Vec<u8>)], dir: &Path, refuse: impl FnOnce(&[(String, Vec<u8>)]) -> Result<(), E>) -> Result<Report, E> {
    let (files, report) = render_new_with_files(project, parts, others)?;
    refuse(&files)?;
    // Written from scratch, a file holds only what CopperCraft models: never over an existing one.
    if let Some(to) = files.iter().map(|(rel, _)| dir.join(rel)).find(|to| to.symlink_metadata().is_ok()) {
        return Err(Error::Read { path: to.display().to_string(), msg: "already exists (nothing was written); choose an empty folder, or pass `source` with the original Altium project so its files are used as the base".into() }.into());
    }
    super::put_files(&files, dir)?;
    Ok(report)
}

/// A name safe as a file name, or `fallback` when nothing is left.
fn safe(name: &str, fallback: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
    if s.trim().is_empty() { fallback.into() } else { s.trim().to_string() }
}

/// `file` if it already ends in `ext` (any case), else a name made from `name`. Never one of
/// `taken`.
fn file_for(file: &str, name: &str, ext: &str, fallback: &str, taken: &mut BTreeSet<String>) -> String {
    let base = if file.to_ascii_lowercase().ends_with(&ext.to_ascii_lowercase()) { safe(file, fallback) } else { format!("{}{ext}", safe(name, fallback)) };
    let stem = base[..base.len() - ext.len()].to_string();
    let out = (1..).map(|k| if k == 1 { base.clone() } else { format!("{stem}_{k}{ext}") }).find(|f| !taken.contains(&f.to_ascii_lowercase())).unwrap_or(base);
    taken.insert(out.to_ascii_lowercase());
    out
}

/// The file a sheet symbol's `file` is written as. Its ending may not be the sheet's own, as in
/// the netlist: a sheet made in CopperCraft is a .ccsch.
fn written_as(renamed: &BTreeMap<String, String>, file: &str) -> String {
    let stem = |f: &str| f.rsplit_once('.').map_or(f, |x| x.0).to_string();
    let low = file.to_ascii_lowercase().replace('\\', "/");
    renamed.get(&low).or_else(|| renamed.iter().find(|(f, _)| !low.is_empty() && stem(f) == stem(&low)).map(|x| x.1)).cloned().unwrap_or_else(|| file.into())
}

/// [`export_new`] in memory: each file's name and bytes.
pub fn render_new(project: &Project) -> Result<Rendered, Error> {
    render_new_with(project, &[])
}

/// [`render_new`] with the library's `parts`.
pub fn render_new_with(project: &Project, parts: &[coppercraft_parts::Part]) -> Result<Rendered, Error> {
    render_new_with_files(project, parts, &[])
}

/// [`render_new_with`] with the project's other files (Output Jobs, libraries and the like), which
/// a new project writes as they are and lists in its project file.
pub fn render_new_with_files(project: &Project, parts: &[coppercraft_parts::Part], others: &[(String, Vec<u8>)]) -> Result<Rendered, Error> {
    let mut report = Report::default();
    let mut files = vec![];
    let mut taken = BTreeSet::new();
    let prj = file_for("", &project.name, ".PrjPcb", "Project", &mut taken);
    let sheet_files: Vec<String> = project.sheets.iter().map(|s| file_for(&s.file, &s.name, ".SchDoc", "Sheet", &mut taken)).collect();
    let board_files: Vec<String> = project.boards.iter().map(|b| file_for(&b.file, &b.name, ".PcbDoc", "Board", &mut taken)).collect();
    // Sheet symbols name their child sheet by its file: follow any renaming.
    let renamed: BTreeMap<String, String> = project.sheets.iter().zip(&sheet_files).map(|(s, f)| (s.file.to_ascii_lowercase(), f.clone())).collect();
    // What each schematic part was written as, so board parts link to it.
    let mut links = Links::of(project);
    let flow = added::harnesses(project);
    let mut harness_files = vec![];
    for (si, file) in sheet_files.iter().enumerate() {
        let new = added::sheet(project, si, file, &renamed, &flow, &mut links, &mut report)?;
        harness_files.extend(new.iter().skip(1).map(|f| f.0.clone()));
        files.extend(new);
    }
    report.warnings.extend(links.unit_warning(&prj));
    report.warnings.extend(compile::warnings(project, &prj));
    for (board, file) in project.boards.iter().zip(&board_files) {
        files.push((file.clone(), added::board(project, board, file, &links, &mut report)?));
    }
    for f in &harness_files {
        taken.insert(f.to_ascii_lowercase());
    }
    let mut extra: Vec<(String, &[u8])> = vec![];
    for (name, bytes) in others {
        let name = name.replace('\\', "/");
        if taken.insert(name.to_ascii_lowercase()) {
            extra.push((name, bytes.as_slice()));
        }
    }
    let scope = crate::prj::scope_line(coppercraft_connect::altium_scope(project));
    let naming: String = coppercraft_connect::NAMING_PARAMS.iter().map(|n| crate::prj::naming_line(project, n) + "\r\n").collect();
    let format = coppercraft_model::param(&project.params, coppercraft_connect::channel_names::FORMAT_PARAM).map(|f| format!("{}={f}\r\n", coppercraft_connect::channel_names::FORMAT_PARAM)).unwrap_or_default();
    let mut text = format!("[Design]\r\nVersion=1.0\r\n{scope}\r\n{naming}{format}ChannelRoomNamingStyle=0\r\nOutputPath=Project Outputs\r\n");
    for (k, f) in sheet_files.iter().chain(&board_files).chain(&harness_files).chain(extra.iter().map(|(f, _)| f)).enumerate() {
        text.push_str(&crate::prj::document(k + 1, &f.replace('/', "\\")));
    }
    if !project.variants.is_empty() {
        let paths = links::Paths::new(project, &links);
        let path = |key: &str, own: &str| paths.of(key, own).map(|p| p.0).or_else(|| own.starts_with('\\').then(|| own.to_string()));
        let variants = crate::variants::build(project, &project.variants, path);
        let (with, left) = crate::variants::patch(text.as_bytes(), &[], &variants);
        text = String::from_utf8_lossy(&with).trim_start_matches('\u{feff}').to_string();
        report.warnings.extend(crate::variants::warning(&prj, &left));
    }
    // The net options have their own lines above and the check levels sections of their own; only what those
    // cannot hold is a parameter. Altium has the parameters first.
    let params: Vec<_> = project.params.iter().filter(|p| !crate::erc_levels::fits(p) && !coppercraft_connect::is_net_option(&p.name)).collect();
    if !params.is_empty() {
        text.push_str("\r\n");
        for (k, p) in params.iter().enumerate() {
            text.push_str(&format!("[Parameter{}]\r\nName={}\r\nValue={}\r\n", k + 1, p.name, p.value));
        }
    }
    text.push_str(&crate::erc_levels::sections(&project.params));
    // Altium marks a project file with letters outside ASCII as UTF-8.
    if !text.is_ascii() {
        text.insert(0, '\u{feff}');
    }
    files.extend(extra.into_iter().map(|(f, bytes)| (f, bytes.to_vec())));
    files.insert(0, (prj, text.into_bytes()));
    report.files = files.iter().map(|(f, _)| f.clone()).collect();
    let mut out = (files, report);
    alternates::finish(project, None, parts, &mut out)?;
    out.1.whole()?;
    Ok(out)
}

/// `sheet` as it comes back from a new Altium file: with the fonts and colours Altium spells out,
/// and lengths as it counts them. None when it cannot be written.
pub fn there_and_back(project: &Project, sheet: &Sheet) -> Option<Sheet> {
    let bytes = sheet_doc(sheet, &project.images, &sheet.file, &BTreeMap::new(), &mut Links::default(), &mut Report::default()).ok()?;
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).ok()?).ok()?;
    Some(crate::sheet(&mut Project::new(""), &doc, &sheet.file, &mut vec![]))
}

// ---------------------------------------------------------------------------------------------
// PcbDoc

/// `c` (0xRRGGBB) as Altium stores it, or its own number `usual` for no choice.
fn colour(c: Option<u32>, usual: i64) -> i64 {
    c.map_or(usual, |c| i64::from(crate::sch::rgb(c.into())))
}

/// The Altium id of each inner copper layer of `was` (its places in the stack are `inner`). A signal
/// layer keeps the one its file gave it, since the per-layer keys of the rules go by it; the others
/// take the first free ones, those that were planes last: no rule speaks of them.
fn mid_ids(was: &Board, inner: &[usize]) -> Result<BTreeMap<usize, u8>, String> {
    let ls = &was.stack.layers;
    let mut ids = BTreeMap::new();
    let (planes, mut rest): (Vec<usize>, Vec<usize>) = inner.iter().partition(|&&i| ls[i].kind == StackKind::Plane);
    rest.retain(|&i| {
        let own = ls[i].altium.filter(|id| (2..=31).contains(id) && !ids.values().any(|v| v == id));
        own.map(|id| ids.insert(i, id)).is_none()
    });
    for i in rest.into_iter().chain(planes) {
        let free = (2..=31).find(|n| !ids.values().any(|v| v == n)).ok_or("the stack has more copper layers than Altium allows")?;
        ids.insert(i, free);
    }
    Ok(ids)
}

/// The copper layers of the stack `ls` as Altium layers: the first is Top (1), the last Bottom (32)
/// and those between them mid layers or planes. `was` is the board before [`super::planes::prepare`].
fn copper(ls: &[StackLayer], was: &Board, joined: &mut Vec<String>) -> Result<Vec<CopperLayer>, String> {
    let cu: Vec<usize> = (0..ls.len()).filter(|&i| matches!(ls[i].kind, StackKind::Signal | StackKind::Plane)).collect();
    let [first, inner @ .., last] = &cu[..] else {
        let side = |id, name: &str| CopperLayer { id, name: name.into(), thickness: nm_to_units(35_000), dielectric: Dielectric { height: nm_to_units(1_500_000), ..Default::default() } };
        return Ok(vec![side(1, "Top Layer"), side(32, "Bottom Layer")]);
    };
    let plane = |i: usize| ls[i].altium.filter(|_| ls[i].kind == StackKind::Plane);
    let mut ids = mid_ids(was, &inner.iter().copied().filter(|&i| plane(i).is_none()).collect::<Vec<_>>())?;
    ids.extend(inner.iter().filter_map(|&i| Some((i, plane(i)?))));
    ids.extend([(*first, 1), (*last, 32)]);
    let mut out = vec![];
    for (i, id) in ids {
        let l = &ls[i];
        // Altium's older keys hold one dielectric a gap: several plies go as one of their height.
        let plies: Vec<_> = ls[i + 1..].iter().take_while(|d| d.kind == StackKind::Dielectric).collect();
        let dielectric = plies.first().map_or_else(Dielectric::default, |d| Dielectric {
            height: nm_to_units(plies.iter().map(|d| d.thickness).sum()),
            constant: d.dielectric_constant.unwrap_or(4.8),
            material: if d.material.is_empty() { "FR-4".into() } else { d.material.clone() },
            ply: d.ply.map(super::setup::ply_code),
        });
        if plies.len() > 1 {
            joined.push(l.name.clone());
        }
        out.push(CopperLayer { id, name: l.name.clone(), thickness: nm_to_units(l.thickness), dielectric });
    }
    Ok(out)
}

pub(super) fn norm(a: f64) -> f64 {
    a.rem_euclid(360.0)
}

/// Board6 outline vertices: each edge from its start, arcs with their centre and angles.
pub(super) fn outline(edges: &[Edge]) -> Vec<OutlineVertex> {
    let u = |v: i64| nm_to_units(v);
    // An arc over a half turn goes as two halves, so a full circle keeps distinct ends.
    let halves = edges.iter().flat_map(|e| match e {
        Edge::Arc { arc } if arc.sweep.abs() > 180.0 => {
            let h = arc.sweep / 2.0;
            vec![Edge::Arc { arc: coppercraft_model::geom::Arc { sweep: h, ..*arc } }, Edge::Arc { arc: coppercraft_model::geom::Arc { start: arc.start + h, sweep: h, ..*arc } }]
        }
        e => vec![e.clone()],
    });
    halves
        .map(|e| match &e {
            Edge::Line { a, .. } => OutlineVertex { x: u(a.x), y: u(a.y), arc: None },
            Edge::Arc { arc } => {
                let s = arc.start_point();
                let (sa, ea) = if arc.sweep >= 0.0 { (arc.start, arc.start + arc.sweep) } else { (arc.start + arc.sweep, arc.start) };
                let arc = OutlineArc { cx: u(arc.centre.x), cy: u(arc.centre.y), radius: u(arc.radius), start_angle: norm(sa), end_angle: norm(ea) };
                OutlineVertex { x: u(s.x), y: u(s.y), arc: Some(arc) }
            }
        })
        .collect()
}

fn board_doc(b: &Board, models: &[coppercraft_model::Model], file: &str, lib_refs: &BTreeMap<coppercraft_model::Id, String>, report: &mut Report) -> Result<Vec<u8>, String> {
    // Every object is new: the board's own origins (if it was imported) point at another file.
    let mut nb = b.clone();
    nb.file = file.into();
    let planes = super::planes::prepare(&mut nb, file, report);
    let mut joined = vec![];
    let mut ring = outline(&b.outline);
    // Altium repeats the first vertex at the end. Without it the last edge is none to it, and it
    // drops the line there that keeps each plane back from the board's edge.
    ring.extend(ring.first().cloned().map(|v| OutlineVertex { arc: None, ..v }));
    let mut record = build::board_record(&copper(&nb.stack.layers, b, &mut joined)?, &ring);
    layer_names(&mut record, b);
    if !joined.is_empty() {
        report.warnings.push(format!("{file}: the dielectric plies below {} are written as one of their total thickness, with the first one's material and Dk: split them in Altium under Design > Layer Stack Manager", joined.join(", ")));
    }
    // The user origin (Edit > Origin > Set), which the fabrication outputs count from too.
    let origin = b.options.as_ref().map_or(Default::default(), |o| o.origin);
    for (key, v) in [("ORIGINX", origin.x), ("ORIGINY", origin.y)] {
        record.set(key, &super::fields::fmt_mil(nm_to_units(v)));
    }
    super::setup::mask_keys(b, &mut record);
    crate::pcb::write_layer_pairs(&mut record, b);
    crate::impedance::write_profiles(&mut record, &b.impedance);
    let mut doc = PcbDoc::blank(record);
    for c in &b.cutouts {
        cutout(c, None, &mut doc);
        *report.added.entry("Regions6".into()).or_default() += 1;
    }
    classes(b, &mut doc, file);
    rules(b, &nb.rules, &mut doc, file, report);
    report.planes.extend(planes.to_fill(b, &nb, &doc, file));
    let dims = dimensions::take(&mut nb, &doc, file, report);
    // Compared before a plane becomes a signal layer, which its pours were not poured on.
    let known = Known { stale: coppercraft_pour::stale(b).into_iter().collect(), negative: true, ..Known::forget(&mut nb) };
    write_board(&nb, &known, Default::default(), None, &mut doc, file, report);
    dimensions::add(dims, &mut doc, report);
    planes.finish(&mut doc, &known, file, report);
    if let Some(r) = doc.board_records_mut().first_mut() {
        super::stack_v8::write(r, b);
        super::stack_v8::impedance(r, b);
    }
    // Every part is new, so the records are in the board's order.
    for (rec, c) in doc.components_mut().iter_mut().zip(&nb.components) {
        rec.set("SOURCELIBREFERENCE", lib_refs.get(&c.id).map_or("", String::as_str));
    }
    bodies(&nb, models, |_| true, &mut doc, file, report);
    primitive_parameters(&nb, &mut doc);
    doc.to_bytes().map_err(|e| e.to_string())
}

/// PrimitiveParameters: the parameters of each part other than those its record and texts hold.
fn primitive_parameters(b: &Board, doc: &mut PcbDoc) {
    let mut items = vec![];
    let mut lists = 0;
    for (k, c) in b.components.iter().enumerate() {
        let Some(uid) = doc.components().get(k).and_then(|r| r.get("UNIQUEID")) else { continue };
        let ps = super::parts::stored_params(c);
        if ps.is_empty() {
            continue;
        }
        lists += 1;
        let id = format!("Component#{k}");
        let count = ps.len().to_string();
        items.push(PropRecord::from_pairs(&[("PRIMITIVEID", uid.as_str()), ("ID", id.as_str()), ("VARIANTGUID", ""), ("COUNT", count.as_str())]));
        for p in ps {
            items.push(PropRecord::from_pairs(&[("NAME", p.name.as_str()), ("VALUE", p.value.as_str()), ("ISIMPORTED", "TRUE")]));
        }
    }
    if items.is_empty() {
        return;
    }
    let data = Data::Props(Records { items, ..Default::default() }).encode();
    if !doc.compound.storages.iter().any(|s| s == "/PrimitiveParameters") {
        doc.compound.storages.push("/PrimitiveParameters".into());
    }
    doc.compound.streams.retain(|s| !s.path.starts_with("/PrimitiveParameters/"));
    doc.compound.streams.push(Stream { path: "/PrimitiveParameters/Data".into(), data });
    doc.compound.streams.push(Stream { path: "/PrimitiveParameters/Header".into(), data: (lists as u32).to_le_bytes().to_vec() });
}

/// Put the names the board gives its non-copper stack layers and its mechanical layers into the
/// Board6 record, where the older keys hold them.
fn layer_names(rec: &mut PropRecord, b: &Board) {
    for l in &b.stack.layers {
        let Some(layer) = l.layer else { continue };
        let id = match layer {
            Layer::TopOverlay => 33,
            Layer::BottomOverlay => 34,
            Layer::TopPaste => 35,
            Layer::BottomPaste => 36,
            Layer::TopSolder => 37,
            Layer::BottomSolder => 38,
            _ => continue,
        };
        if !l.name.is_empty() {
            rec.set(&format!("LAYER{id}NAME"), &l.name);
        }
    }
    for (n, name) in &b.mechanical_names {
        if (1..=16).contains(n) && !name.is_empty() {
            rec.set(&format!("LAYER{}NAME", 56 + n), name);
        }
    }
}

/// ComponentBodies6 and its shape based twin for every footprint body of the parts `of`, each distinct STEP model
/// embedded once in Models.
pub(super) fn bodies(b: &Board, models: &[coppercraft_model::Model], of: impl Fn(&coppercraft_model::pcb::Component) -> bool, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let u = |v: i64| nm_to_units(v);
    let mil = |v: i64| build::mil(nm_to_units(v));
    let cv = Conv { cx: Ctx::new(file, doc, &[]), nets: 0 };
    let mut guids: BTreeMap<coppercraft_model::Id, (String, String)> = BTreeMap::new();
    let (mut skipped, mut unread, mut sized) = (0, BTreeSet::new(), BTreeSet::new());
    for c in b.components.iter().filter(|c| of(c)) {
        let Some(ci) = doc.components().iter().position(|r| r.get("SOURCEDESIGNATOR").as_deref() == Some(c.designator.as_str())) else {
            skipped += c.footprint.bodies.len();
            continue;
        };
        let pl = c.placement.xf();
        for body in &c.footprint.bodies {
            let Some((layer, v7)) = super::footprint_layer(&cv, pl.mirror.then(|| b.flip()), body.layer) else {
                skipped += 1;
                continue;
            };
            let model = body.model.and_then(|id| models.iter().find(|m| m.id == id && !m.step.is_empty()));
            if model.is_none() && body.has_model() {
                unread.insert(c.footprint.name.as_str());
            }
            if model.is_some() && body.placement.is_some_and(|p| p.scaled()) {
                sized.insert(c.footprint.name.as_str());
            }
            // Only there to carry a model, which is not in the project.
            if model.is_none() && body.outline.len() < 3 && body.height == 0 {
                continue;
            }
            let (guid, checksum) = model.map(|m| {
                guids
                    .entry(m.id)
                    .or_insert_with(|| {
                        if let Some(there) = embedded(doc, m) {
                            return there;
                        }
                        *report.added.entry("Models".into()).or_default() += 1;
                        embed_model(doc, m)
                    })
                    .clone()
            }).unzip();
            let param = |k: &str| body.params.iter().find(|p| p.name == k).map(|p| p.value.clone());
            // A body needs an outline: one with only a model gets a 1 mm square at the model.
            let at = body.placement.map(|p| p.offset).unwrap_or_default();
            let outline: Vec<Point> = if body.outline.len() >= 3 {
                body.outline.clone()
            } else {
                [(-1, -1), (1, -1), (1, 1), (-1, 1)].iter().map(|&(x, y)| Point { x: at.x + x * 500_000, y: at.y + y * 500_000 }).collect()
            };
            let verts: Vec<OutlineVertex> = outline.iter().map(|&p| pl.apply(p)).map(|p| OutlineVertex { x: u(p.x), y: u(p.y), arc: None }).collect();
            let kind = param("MODEL.MODELTYPE").unwrap_or_else(|| (if guid.is_some() { "1" } else { "0" }).into());
            let place = solids::place(&kind, body, model.is_some(), &verts, &pl);
            let f3 = |v: f64| format!("{v:.3}");
            let mut p: Vec<(String, String)> = vec![];
            let mut put = |k: &str, v: String| p.push((k.into(), v));
            put("V7_LAYER", v7);
            put("NAME", param("NAME").unwrap_or_else(|| " ".into()));
            put("KIND", "0".into());
            put("SUBPOLYINDEX", "-1".into());
            put("UNIONINDEX", "0".into());
            put("ARCRESOLUTION", "0.5mil".into());
            // The same in both streams: with TRUE in the second, Altium reads two bodies.
            put("ISSHAPEBASED", "FALSE".into());
            put("CAVITYHEIGHT", "0mil".into());
            put("STANDOFFHEIGHT", mil(body.standoff));
            put("OVERALLHEIGHT", mil(body.height));
            put("BODYPROJECTION", (if pl.mirror { "1" } else { "0" }).into());
            put("ARCRESOLUTION", "0.5mil".into());
            put("BODYCOLOR3D", param("BODYCOLOR3D").unwrap_or_else(|| "8421504".into()));
            put("BODYOPACITY3D", param("BODYOPACITY3D").unwrap_or_else(|| "1.000".into()));
            put("IDENTIFIER", param("IDENTIFIER").unwrap_or_default());
            put("TEXTURE", String::new());
            for k in ["TEXTURECENTERX", "TEXTURECENTERY", "TEXTURESIZEX", "TEXTURESIZEY"] {
                put(k, "0mil".into());
            }
            put("TEXTUREROTATION", "0.000".into());
            put("MODELID", guid.clone().unwrap_or_default());
            put("MODEL.CHECKSUM", checksum.unwrap_or_else(|| "0".into()));
            put("MODEL.EMBED", (if guid.is_some() { "TRUE" } else { "FALSE" }).into());
            put("MODEL.NAME", param("MODEL.NAME").or_else(|| model.map(|m| m.name.clone())).unwrap_or_default());
            put("MODEL.2D.X", build::mil(place.at.0));
            put("MODEL.2D.Y", build::mil(place.at.1));
            put("MODEL.2D.ROTATION", f3(place.angle));
            put("MODEL.3D.ROTX", f3(place.rotation[0]));
            put("MODEL.3D.ROTY", f3(place.rotation[1]));
            put("MODEL.3D.ROTZ", f3(place.rotation[2]));
            put("MODEL.3D.DZ", build::mil(place.dz));
            put("MODEL.SNAPCOUNT", "0".into());
            put("MODEL.MODELTYPE", kind.clone());
            match kind.as_str() {
                "1" => put("MODEL.MODELSOURCE", "Undefined".into()),
                "2" => {
                    put("MODEL.CYLINDER.RADIUS", param("MODEL.CYLINDER.RADIUS").unwrap_or_else(|| build::mil(place.radius)));
                    put("MODEL.CYLINDER.HEIGHT", param("MODEL.CYLINDER.HEIGHT").unwrap_or_else(|| mil(body.height - body.standoff)));
                }
                "3" => put("MODEL.SPHERE.RADIUS", build::mil(place.radius)),
                _ => {
                    put("MODEL.EXTRUDED.MINZ", mil(body.standoff));
                    put("MODEL.EXTRUDED.MAXZ", mil(body.height));
                }
            }
            let props = PropRecord::from_pairs(&p);
            for shape in [false, true] {
                let rec = build::body(layer, ci as u16, &props, &verts, shape);
                if shape { doc.shape_bodies_mut() } else { doc.bodies_mut() }.push(rec);
            }
            *report.added.entry("ComponentBodies6".into()).or_default() += 1;
        }
    }
    if skipped > 0 {
        report.warnings.push(format!("{file}: {skipped} 3D bodies have no Altium layer or component and are not written"));
    }
    let names = |s: &BTreeSet<&str>| s.iter().copied().collect::<Vec<_>>().join(", ");
    if !unread.is_empty() {
        report.warnings.push(format!("{file}: 3D models of footprint(s) {} are not in the project file and are not written: set the folder their paths name, or attach the STEP files to the parts (part.model.set) and run Update PCB", names(&unread)));
    }
    if !sized.is_empty() {
        report.warnings.push(format!("{file}: 3D models of footprint(s) {} are scaled, which Altium cannot do, and are written at their own size: scale the STEP files themselves", names(&sized)));
    }
}

/// The id and checksum of model `m` when the file has it already.
fn embedded(doc: &PcbDoc, m: &coppercraft_model::Model) -> Option<(String, String)> {
    let k = doc.models().iter().enumerate().position(|(k, r)| r.name().as_deref() == Some(m.name.as_str()) && doc.model_step(k).as_deref() == Some(&m.step[..]))?;
    let r = &doc.models()[k];
    Some((r.id()?, r.0.get("CHECKSUM").unwrap_or_else(|| "0".into())))
}

/// Store `m`'s STEP data in the board's Models, and return its GUID and checksum.
fn embed_model(doc: &mut PcbDoc, m: &coppercraft_model::Model) -> (String, String) {
    let (guid, checksum) = (model_guid(&m.step, m.id.0), solids::checksum(&m.step).to_string());
    let props = PropRecord::from_pairs(&[
        ("EMBED", "TRUE"),
        ("MODELSOURCE", "Undefined"),
        ("ID", guid.as_str()),
        ("ROTX", "0.000"),
        ("ROTY", "0.000"),
        ("ROTZ", "0.000"),
        ("DZ", "0"),
        ("CHECKSUM", checksum.as_str()),
        ("NAME", m.name.as_str()),
    ]);
    build::add_model(doc, props, &m.step);
    (guid, checksum)
}

/// An Altium style GUID for a model, from its STEP data and id.
fn model_guid(step: &[u8], seed: u64) -> String {
    let fnv = |basis: u64| step.iter().fold(basis ^ seed, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let (a, b) = (fnv(0xcbf2_9ce4_8422_2325), fnv(0x6c62_272e_07bb_0142));
    format!("{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}", a >> 32, (a >> 16) & 0xFFFF, a & 0xFFFF, b >> 48, b & 0xFFFF_FFFF_FFFF)
}

/// A board cutout: a multi-layer region marked ISBOARDCUTOUT, written both ways Altium keeps
/// regions (Regions6 points, ShapeBasedRegions6 arcs). `part` is the component it belongs to.
pub(super) fn cutout(c: &[Edge], part: Option<u16>, doc: &mut PcbDoc) {
    if c.len() < 2 && !matches!(c.first(), Some(Edge::Arc { .. })) {
        return;
    }
    let verts = outline(c);
    for shape in [false, true] {
        let props = PropRecord::from_pairs(&[
            ("V7_LAYER", "MULTILAYER"),
            ("NAME", " "),
            ("LAYER", "MULTILAYER"),
            ("KEEPOUT", "FALSE"),
            ("ISBOARDCUTOUT", "TRUE"),
            ("KIND", "0"),
            ("SUBPOLYINDEX", "-1"),
            ("UNIONINDEX", "0"),
            ("ARCRESOLUTION", "0.5mil"),
            ("ISSHAPEBASED", "FALSE"),
            ("CAVITYHEIGHT", "0mil"),
        ]);
        let mut reg = build::region(74, &props, &verts, shape);
        if part.is_some() {
            reg.set_component(part);
        }
        if shape { doc.shape_regions_mut() } else { doc.regions_mut() }.push(reg);
    }
}

/// Classes6: Altium's superclasses (every net, component, pad, layer...) and the board's net
/// and component classes. The model has no layer classes of its own.
fn classes(b: &Board, doc: &mut PcbDoc, file: &str) {
    let supers = [
        ("All Nets", 0),
        ("All Components", 1),
        ("All From-Tos", 2),
        ("All Pads", 3),
        ("All Layers", 4),
        ("Component Layers", 4),
        ("Electrical Layers", 4),
        ("Signal Layers", 4),
        ("All Differential Pairs", 6),
        ("All Polygons", 7),
    ];
    for (name, kind) in supers {
        doc.classes_mut().push(super::classes::record(file, name, kind, true, &[]));
    }
    for c in &b.classes {
        doc.classes_mut().push(super::classes::record(file, &c.name, super::classes::NET, false, &c.nets));
    }
    for c in &b.component_classes {
        doc.classes_mut().push(super::classes::record(file, &c.name, super::classes::COMPONENT, false, &c.components));
    }
    for c in &b.pair_classes {
        doc.classes_mut().push(super::classes::record(file, &c.name, super::classes::PAIR, false, &c.pairs));
    }
    for c in &b.pad_classes {
        doc.classes_mut().push(super::classes::record(file, &c.name, super::classes::PAD, false, &c.pads));
    }
    for c in &b.polygon_classes {
        doc.classes_mut().push(super::classes::record(file, &c.name, super::classes::POLYGON, false, &c.polygons));
    }
}

/// The solder mask rule to add, after all others, where a pad or open via has no expansion of its
/// own and no rule gives it one: such a pad says in Altium's file that it follows the rules.
fn mask_rule(b: &Board) -> Option<Rule> {
    let rules = Expansions::of(b);
    let bare = |i: &Item, part: Option<&PcbComponent>| match &i.kind {
        PcbKind::Pad(p) => matches!(p.layer, Layer::Copper(_) | Layer::MultiLayer) && rules.of_item(i, part).mask.is_none(),
        PcbKind::Via(v) => !v.mask.open.is_none() && rules.of_item(i, part).mask.is_none(),
        _ => false,
    };
    let found = b.items.iter().any(|i| bare(i, None)) || b.components.iter().any(|c| c.footprint.items.iter().any(|i| bare(i, Some(c))));
    found.then(|| {
        let name = (0..).map(|n| if n == 0 { "SolderMaskDefault".to_string() } else { format!("SolderMaskDefault_{n}") }).find(|n| b.rules.iter().all(|r| r.name() != n)).unwrap_or_default();
        let last = b.rules.iter().filter(|r| r.kind() == RuleKind::SolderMaskExpansion).map(Rule::priority).max().unwrap_or(0);
        let mut r = Rule::new(RuleKind::SolderMaskExpansion, &name, last + 1);
        r.set("EXPANSION", format!("{}mm", to_mm(MASK_GROWTH)));
        r
    })
}

/// Rules6: every rule as its own ordered properties after its 2 byte kind. Kinds with no known
/// Altium number (signal integrity, ours) are left out and named in a warning. `rules` are those
/// of `b`, with any the planes need. Each kind is numbered from 1 and has its first rule last:
/// Altium threw away the priorities of two boards with one of 77 and 85 and numbered the rules
/// again from the end of the file, and so the same rule wins.
fn rules(b: &Board, rules: &[Rule], doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let mut skipped = BTreeSet::new();
    // Those the import adds for the kinds an Altium file has no rule of, and will add again.
    let fillers = crate::pcb::fillers(&[]);
    let mut all: Vec<Rule> = rules.iter().filter(|r| !super::setup::filler(r, &fillers)).cloned().collect();
    let mut unwritten: Vec<(String, String)> = all.iter().filter_map(|r| Some((r.name().into(), super::setup::stale_sizes(r, b)?))).collect();
    if let Some(r) = mask_rule(b) {
        report.warnings.push(format!("{file}: no rule of the board gives some pads or open vias their solder mask expansion, so the rule {} was added with the {} mm our Gerbers use", r.name(), to_mm(MASK_GROWTH)));
        all.push(r);
    }
    crate::impedance::to_altium(&mut all, &b.impedance);
    all.sort_by_key(Rule::priority);
    let mut last: BTreeMap<String, i64> = BTreeMap::new();
    for r in &mut all {
        let n = last.entry(r.kind().name().to_string()).or_default();
        *n += 1;
        r.set_priority(*n);
    }
    all.reverse();
    for (i, r) in all.iter().enumerate() {
        let Some(code) = r.kind().rules6_code() else {
            skipped.insert(r.kind().name().to_string());
            continue;
        };
        let mut r = r.clone();
        if r.unique_id().is_empty() {
            r.set_unique_id(&letters(&format!("{file}/rule/{i}/{}", r.name()), 0));
        }
        if super::setup::by_boundary(&r) {
            unwritten.push((r.name().into(), super::setup::BOUNDARY_LOST.into()));
        }
        if super::setup::unchecked(&r) {
            unwritten.push((r.name().into(), super::setup::UNCHECKED.into()));
        }
        doc.rules_mut().push(super::setup::rule_record(code, &r));
    }
    report.lost(file, "the design rules", unwritten);
    super::setup::waivers(b, file, report);
    super::setup::missing_nets(doc, b, &Board::default(), file, report);
    if !skipped.is_empty() {
        let kinds: Vec<String> = skipped.into_iter().collect();
        report.warnings.push(format!("{file}: rules of kind {} have no Altium rule number and are not written", kinds.join(", ")));
    }
}

// ---------------------------------------------------------------------------------------------
// SchDoc

/// The file name a picture goes under in a SchDoc's `Storage`.
pub(super) fn picture_name(hash: &str) -> String {
    format!("picture-{}.png", &hash[..hash.len().min(12)])
}

/// An image record placing the picture stored as `name`.
pub(super) fn picture_record(m: &coppercraft_model::sch::Image, name: &str) -> Record {
    let (lo, hi) = (Point { x: m.a.x.min(m.b.x), y: m.a.y.min(m.b.y) }, Point { x: m.a.x.max(m.b.x), y: m.a.y.max(m.b.y) });
    R::new(T::Image).s("OWNERPARTID", -1).s("LINEWIDTH", 1).at(lo).corner(hi).flag("BORDERON", m.border).flag("KEEPASPECT", m.keep_aspect).flag("EMBEDIMAGE", true).text("FILENAME", name).done()
}

/// One picture's block in the `Storage` stream: a flagged length, 0xD0, the file name, then the
/// zlib-compressed bytes behind their own length.
pub(super) fn storage_block(name: &str, png: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    let _ = z.write_all(png);
    let z = z.finish().unwrap_or_default();
    let mut body = vec![0xD0, name.len().min(255) as u8];
    body.extend_from_slice(&name.as_bytes()[..name.len().min(255)]);
    body.extend_from_slice(&(z.len() as u32).to_le_bytes());
    body.extend_from_slice(&z);
    let mut out = (body.len() as u32 | 1 << 24).to_le_bytes().to_vec();
    out.extend(body);
    out
}

/// A `Storage` stream with `blocks` added after those already in `existing`.
pub(super) fn storage_stream(existing: Option<&[u8]>, blocks: &[Vec<u8>]) -> coppercraft_altium::Result<Vec<u8>> {
    let existing = existing.unwrap_or_default();
    let (old_header, rest) = match existing.get(..4) {
        Some(n) => {
            let len = (u32::from_le_bytes([n[0], n[1], n[2], n[3]]) & 0x00FF_FFFF) as usize;
            (existing.get(4..4 + len).unwrap_or_default(), existing.get(4 + len..).unwrap_or_default())
        }
        None => (&[][..], &[][..]),
    };
    let weight = String::from_utf8_lossy(old_header).split("WEIGHT=").nth(1).and_then(|w| w.trim_end_matches('\0').split('|').next().and_then(|w| w.parse::<usize>().ok())).unwrap_or(0);
    let header = R(vec![("HEADER".into(), b"Icon storage".to_vec())]).s("WEIGHT", weight + blocks.len()).done();
    let mut out = coppercraft_altium::sch::RecordStream { records: vec![header], trailing: vec![] }.encode()?;
    out.extend_from_slice(rest);
    blocks.iter().for_each(|b| out.extend_from_slice(b));
    Ok(out)
}

/// The unit for a sheet that has none of its own: mm (1) when something that connects is off the
/// 5 mil grid, else Altium's default (4). With the default, Altium leaves a wire that ends a few
/// nanometres from its pin unconnected, as they do on a sheet drawn in mm.
fn display_unit(recs: &[Record]) -> u8 {
    let connects = |r: &&Record| matches!(r.kind(), Some(T::Wire | T::Bus | T::BusEntry | T::Junction | T::Pin | T::PowerPort | T::NetLabel | T::Port | T::SheetSymbol));
    let off = |r: &Record| r.fields().iter().any(|(k, v)| k.ends_with("_FRAC") && v != b"50000");
    if recs.iter().filter(connects).any(off) { 1 } else { 4 }
}

/// A compile mask's record, with the fields AltiumSharp names for it.
pub(super) fn mask_record(a: Point, b: Point, style: &Style) -> Record {
    R::new(T::CompileMask).s("OWNERPARTID", -1).at(a).corner(b).s("COLOR", ink(style.color, LINE)).s("AREACOLOR", ink(style.fill, 16_448_250)).flag("ISSOLID", style.fill.is_some()).int("LINESTYLE", style.dash.to_altium()).done()
}

pub(super) mod added;
pub(super) mod alternates;
mod compile;
mod fit;
mod harness;
mod libs;
mod links;
use links::Links;
pub use libs::{Models, export_library, render_library};

fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::NoErc { violation: Some(_), .. } => "specific ERC waivers",
        _ => "objects of other kinds",
    }
}

#[cfg(test)]
mod tests;
