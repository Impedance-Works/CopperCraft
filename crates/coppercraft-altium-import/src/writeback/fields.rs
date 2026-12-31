//! The number and text fields of one Altium object: read them, compare them and put new ones in.

use super::*;

/// The fields we write back for one object, in board space and Altium units, or `None` with the
/// reason it cannot be written.
pub(super) fn fields(cv: &Conv, it: &Item, pl: Option<Placement>) -> Result<Vec<f64>, String> {
    let lay = |l: Layer| cv.side(pl, l).ok_or_else(|| format!("layer {} has no Altium layer in this file", l.word()));
    let net = cv.net(it.net).ok_or_else(|| "its net is new (add the net in Altium first)".to_string())?;
    Ok(match &it.kind {
        Kind::Track { layer, a, b, width } => {
            let (a, b) = (at(pl, *a), at(pl, *b));
            vec![lay(*layer)?, net, u(a.x), u(a.y), u(b.x), u(b.y), u(*width)]
        }
        Kind::Arc { layer, arc, width } => {
            let mut a = *arc;
            if let Some(pl) = pl {
                a = Arc { centre: pl.apply(a.centre), radius: a.radius, start: pl.angle(a.start), sweep: if pl.mirror { -a.sweep } else { a.sweep } };
            }
            if a.sweep < 0.0 {
                (a.start, a.sweep) = (a.start + a.sweep, -a.sweep);
            }
            let start = norm(a.start);
            let end = if a.sweep >= 360.0 { start + 360.0 } else { norm(start + a.sweep) };
            vec![lay(*layer)?, net, u(a.centre.x), u(a.centre.y), u(a.radius), start, end, u(*width)]
        }
        Kind::Via(v) => {
            let p = at(pl, v.at);
            // A part's via may end on an internal plane, held by its place in the stack once the
            // part has been on the bottom ([`Ctx::flip_via`]).
            let id = |l: Layer| if pl.is_some() { cv.cx.place(l).map(|k| f64::from(cv.cx.copper[k])) } else { cv.layer(l) };
            let l = |l: Layer| id(l).ok_or_else(|| format!("layer {} has no Altium layer in this file", l.word()));
            let v = if pl.is_some_and(|pl| pl.mirror) { v.flipped(|l| cv.cx.flip_via(l)) } else { v.clone() };
            let tented = |open: bool| f64::from(u8::from(!open));
            vec![net, u(p.x), u(p.y), u(v.diameter), u(v.hole), l(v.from)?, l(v.to)?, tented(v.mask.open.top), tented(v.mask.open.bottom), v.mask.expansion.map_or(UNSET, u)]
        }
        Kind::Pad(p) => {
            let q = at(pl, p.at);
            // The model's stacks are footprint sides; on a bottom part they land the other way up.
            let (fp_top, fp_bottom) = ((p.shape, p.size), p.bottom.unwrap_or((p.shape, p.size)));
            let ((ts, tz), (bs, bz)) = if pl.is_some_and(|pl| pl.mirror) { (fp_bottom, fp_top) } else { (fp_top, fp_bottom) };
            let (ms, mz) = if p.mid_layers.is_some() {
                let main = cv.cx.copper.iter().position(|&id| id == 2).filter(|&k| k > 0 && k + 1 < cv.cx.copper.len());
                main.map_or_else(|| p.mid_layers.as_ref().and_then(|v| v.first().copied()).or(p.mid).unwrap_or(fp_top), |k| p.inner_at(k))
            } else {
                p.mid.unwrap_or(fp_top)
            };
            let hole = p.hole.as_ref();
            let tented = if pl.is_some_and(|pl| pl.mirror) { p.expansion.tented.swapped() } else { p.expansion.tented };
            vec![
                u(q.x),
                u(q.y),
                pl.map_or(p.angle, |pl| pl.angle(p.angle)),
                net,
                lay(p.layer)?,
                u(tz.x),
                u(tz.y),
                shape_code(ts),
                corner(ts),
                u(bz.x),
                u(bz.y),
                shape_code(bs),
                hole.map_or(0.0, |h| u(h.diameter)),
                // Altium's pads without a hole say plated too.
                f64::from(u8::from(hole.is_none_or(|h| h.plated))),
                p.expansion.mask.map_or(UNSET, u),
                p.expansion.paste.map_or(UNSET, u),
                u(mz.x),
                u(mz.y),
                shape_code(ms),
                f64::from(u8::from(tented.top)),
                f64::from(u8::from(tented.bottom)),
                corner(bs),
                corner(ms),
            ]
        }
        Kind::Text(t) => {
            let q = at(pl, t.at);
            let mirror = t.mirror ^ pl.is_some_and(|pl| pl.mirror);
            vec![u(q.x), u(q.y), pl.map_or(t.angle, |pl| norm(if pl.mirror { pl.rotation - t.angle } else { pl.rotation + t.angle })), net, lay(t.layer)?, u(t.height), u(t.stroke), f64::from(u8::from(mirror))]
        }
        Kind::Fill { layer, a, b, angle } => {
            let (mut a, mut b, mut ang) = (*a, *b, *angle);
            if let Some(pl) = pl {
                let c = pl.apply(pt((a.x + b.x) / 2, (a.y + b.y) / 2));
                let h = pt((b.x - a.x).abs() / 2, (b.y - a.y).abs() / 2);
                (a, b) = (c - h, c + h);
                ang = norm(if pl.mirror { -ang } else { ang } + pl.rotation);
            }
            vec![lay(*layer)?, net, u(a.x), u(a.y), u(b.x), u(b.y), ang]
        }
        _ => return Err("this kind of object is not written back yet".into()),
    })
}

/// What Altium stack mode a pad needs: 0 one size on every layer, 1 top, middle and bottom, 2
/// each inner layer its own. `mirror`: the part is on the bottom in the file.
pub(super) fn stack_mode(p: &Pad, mirror: bool) -> u8 {
    let top = (p.shape, p.size);
    let bottom = p.bottom.unwrap_or(top);
    let (board_top, board_bottom) = if mirror { (bottom, top) } else { (top, bottom) };
    let own: Vec<(PadShape, Point)> = match &p.mid_layers {
        Some(v) if !v.is_empty() => v.clone(),
        _ => vec![p.mid.unwrap_or(top)],
    };
    if own.iter().any(|s| *s != own[0]) {
        return 2;
    }
    if own[0] == board_top && board_bottom == board_top { 0 } else { 1 }
}

/// Altium's pad shape byte (rounded rectangles are 9 in the per-layer block).
pub(super) fn shape_code(s: PadShape) -> f64 {
    match s {
        PadShape::Round => 1.0,
        PadShape::Rect => 2.0,
        PadShape::Octagon => 3.0,
        PadShape::RoundRect(_) => 9.0,
    }
}

pub(super) fn corner(s: PadShape) -> f64 {
    if let PadShape::RoundRect(r) = s { f64::from(r) } else { 0.0 }
}

/// Whether `k` differs from `like` in something [`fields`] (and the pad name) does not cover:
/// a slot or a text string.
pub(super) fn other_fields_differ(k: &Kind, like: &Kind) -> bool {
    match (k, like) {
        (Kind::Pad(a), Kind::Pad(b)) => a.hole.as_ref().and_then(|h| h.slot) != b.hole.as_ref().and_then(|h| h.slot),
        (Kind::Text(_), Kind::Text(_)) | (Kind::Track { .. }, Kind::Track { .. }) | (Kind::Arc { .. }, Kind::Arc { .. }) | (Kind::Via(_), Kind::Via(_)) | (Kind::Fill { .. }, Kind::Fill { .. }) => false,
        _ => true,
    }
}

pub(super) fn set_net<P: Primitive>(p: &mut P, v: f64) {
    p.set_net((v >= 0.0).then_some(v as u16));
}

/// Write field `k` of a record of `stream` (indices as in [`fields`]).
pub(super) fn put(doc: &mut PcbDoc, stream: &str, i: usize, k: usize, v: f64) {
    let iv = v as i32;
    match stream {
        "Tracks6" => {
            let t = &mut doc.tracks_mut()[i];
            match k {
                0 => _ = t.set_layer(AL::from_v7_id(v as u32)),
                1 => set_net(t, v),
                2 => t.set_x1(iv),
                3 => t.set_y1(iv),
                4 => t.set_x2(iv),
                5 => t.set_y2(iv),
                _ => t.set_width(iv),
            }
        }
        "Arcs6" => {
            let t = &mut doc.arcs_mut()[i];
            match k {
                0 => _ = t.set_layer(AL::from_v7_id(v as u32)),
                1 => set_net(t, v),
                2 => t.set_cx(iv),
                3 => t.set_cy(iv),
                4 => t.set_radius(iv),
                5 => t.set_start_angle(v),
                6 => t.set_end_angle(v),
                _ => t.set_width(iv),
            }
        }
        "Vias6" => {
            let t = &mut doc.vias_mut()[i];
            let was = (t.tented(), t.mask_from_rule());
            match k {
                0 => set_net(t, v),
                1 => t.set_x(iv),
                2 => t.set_y(iv),
                3 => t.set_diameter(iv),
                4 => t.set_hole(iv),
                5 => {
                    let to = t.to_layer_id();
                    t.set_layers(v as u8, to);
                }
                6 => {
                    let from = t.from_layer_id();
                    t.set_layers(from, v as u8);
                }
                7 => t.set_tented(v != 0.0, t.tented().1),
                8 => t.set_tented(t.tented().0, v != 0.0),
                _ => t.set_mask_expansion((v != UNSET).then_some(iv)),
            }
            if (t.tented(), t.mask_from_rule()) != was {
                t.own_tenting();
            }
        }
        "Pads6" => {
            let t = &mut doc.pads_mut()[i];
            // The main record keeps rounded rectangles as round; the per-layer block (32 slots:
            // top, 30 inner, bottom) has the real shape at 532 and corner radius at 564.
            let main = |v: f64| if v == 9.0 { 1 } else { v as u8 };
            // A slot along the pad's Y was read as the pad turned a quarter with its sizes swapped.
            let turned = t.slot_along_y();
            let k = match k {
                5 | 9 | 16 if turned => k + 1,
                6 | 10 | 17 if turned => k - 1,
                k => k,
            };
            match k {
                0 => t.set_x(iv),
                1 => t.set_y(iv),
                2 => t.set_rotation(if turned { (v - 90.0).rem_euclid(360.0) } else { v }),
                3 => set_net(t, v),
                4 => _ = t.set_layer(AL::from_v7_id(v as u32)),
                5 => t.set_top_size_x(iv),
                6 => t.set_top_size_y(iv),
                7 => {
                    t.set_shapes(main(v), t.mid_shape(), t.bottom_shape());
                    t.patch_size_shape(532, &[v as u8]);
                }
                8 => _ = t.patch_size_shape(564, &[v as u8]),
                9 => t.set_bottom_size_x(iv),
                10 => t.set_bottom_size_y(iv),
                11 => {
                    t.set_shapes(t.top_shape(), t.mid_shape(), main(v));
                    t.patch_size_shape(563, &[v as u8]);
                }
                12 => t.set_hole(iv),
                13 => t.set_plated(v != 0.0),
                // Expansion values (paste 86, mask 90) and modes (101, 102): 2 manual, 1 rules.
                14 => {
                    t.patch(102, &[if v == UNSET { 1 } else { 2 }]);
                    if v != UNSET {
                        t.patch(90, &iv.to_le_bytes());
                    }
                }
                15 => {
                    t.patch(101, &[if v == UNSET { 1 } else { 2 }]);
                    if v != UNSET {
                        t.patch(86, &iv.to_le_bytes());
                    }
                }
                // The inner layers: the top's size and shape unless the pad has its own.
                16 => t.set_mid_size_x(iv),
                17 => t.set_mid_size_y(iv),
                18 => {
                    t.set_shapes(t.top_shape(), main(v), t.bottom_shape());
                    t.patch_size_shape(533, &[v as u8; 30]);
                }
                19 => t.set_tented(v != 0.0, t.tented().1),
                20 => t.set_tented(t.tented().0, v != 0.0),
                21 => _ = t.patch_size_shape(595, &[v as u8]),
                _ => _ = t.patch_size_shape(565, &[v as u8; 30]),
            }
        }
        "Texts6" => {
            let t = &mut doc.texts_mut()[i];
            match k {
                0 => t.set_x(iv),
                1 => t.set_y(iv),
                2 => t.set_rotation(v),
                3 => set_net(t, v),
                4 => _ = t.set_layer(AL::from_v7_id(v as u32)),
                5 => t.set_height(iv),
                6 => t.set_stroke_width(iv),
                _ => t.set_mirrored(v != 0.0),
            }
        }
        "Fills6" => {
            let t = &mut doc.fills_mut()[i];
            match k {
                0 => _ = t.set_layer(AL::from_v7_id(v as u32)),
                1 => set_net(t, v),
                2 => t.set_x1(iv),
                3 => t.set_y1(iv),
                4 => t.set_x2(iv),
                5 => t.set_y2(iv),
                _ => t.set_rotation(v),
            }
        }
        _ => {}
    }
}

/// Altium's float format in property records (` 9.00000000000000E+0001`), or plain digits when
/// the original value was written that way.
pub(super) fn fmt_float(v: f64, like: &str) -> String {
    if !like.contains(['E', 'e']) {
        let s = format!("{v:.6}");
        return s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if v == 0.0 {
        return " 0.00000000000000E+0000".into();
    }
    let e = v.abs().log10().floor() as i32;
    let m = v.abs() / 10f64.powi(e);
    let (m, e) = if format!("{m:.14}").starts_with("10") { (m / 10.0, e + 1) } else { (m, e) };
    format!("{}{m:.14}E{}{:04}", if v < 0.0 { '-' } else { ' ' }, if e < 0 { '-' } else { '+' }, e.abs())
}

/// A length in mil the way Altium writes it (`4370mil`, `4370.5mil`).
pub(super) fn fmt_mil(units: i32) -> String {
    let s = format!("{:.4}", f64::from(units) / 10_000.0);
    format!("{}mil", s.trim_end_matches('0').trim_end_matches('.'))
}

/// Set the string of Texts6 record `i`: the narrow copy and its WideStrings6 twin.
/// The Altium font of a text: (name, bold, italic) for TrueType, none for stroke.
pub(super) fn true_type(t: &coppercraft_model::pcb::Text) -> Option<(&str, bool, bool)> {
    match &t.font {
        coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => None,
        coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => Some((family.as_str(), *bold, *italic)),
    }
}

pub(super) fn set_text_string(doc: &mut PcbDoc, i: usize, s: &str) {
    let narrow: String = s.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
    let t = &mut doc.texts_mut()[i];
    t.set_text(&narrow);
    if let Some(w) = t.wide_index()
        && let Some(w) = doc.wide_strings_mut().iter_mut().find(|x| x.index() == w)
    {
        w.set_text(s);
    }
}

/// Whether Texts6 record `i` is a component's designator (`Some(true)`) or comment
/// (`Some(false)`) string, which follow the component rather than the text item.
pub(super) fn special_text(doc: &PcbDoc, i: usize) -> Option<bool> {
    let t = doc.texts().get(i)?;
    t.component()?;
    let m = t.prim().sub(0);
    if m.get(41) == Some(&1) {
        Some(true)
    } else if m.get(40) == Some(&1) {
        Some(false)
    } else {
        None
    }
}

/// A boolean property in the case style the record already uses (`TRUE`, `True`).
pub(super) fn set_bool(rec: &mut PropRecord, key: &str, v: bool) {
    let lower = rec.get(key).is_some_and(|l| l.chars().any(|c| c.is_ascii_lowercase()));
    let s = if v { "TRUE" } else { "FALSE" };
    rec.set(key, &if lower { s[..1].to_string() + &s[1..].to_ascii_lowercase() } else { s.to_string() });
}

pub(super) fn param<'a>(c: &'a coppercraft_model::pcb::Component, name: &str) -> Option<&'a str> {
    c.params.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
}

fn comment(c: &coppercraft_model::pcb::Component) -> Option<&str> {
    super::part_texts::comment(c).or_else(|| param(c, "Comment"))
}

/// Altium separates the values of a record with `|`, so a part's texts cannot hold one.
pub(super) fn bars(file: &str, c: &coppercraft_model::pcb::Component) -> Option<String> {
    let has = c.designator.contains('|') || c.footprint.name.contains('|') || param(c, "Description").is_some_and(|d| d.contains('|'));
    has.then(|| format!("{file}: part {} has a | in its designator, description or footprint name, which Altium's records cannot hold: it was written as ?", c.designator))
}

/// Write the properties of a kept component that are not its placement: designator (with its
/// designator texts), comment (with its comment texts), description and lock.
pub(super) fn put_component_props(doc: &mut PcbDoc, i: usize, c: &coppercraft_model::pcb::Component, was: &coppercraft_model::pcb::Component, file: &str, report: &mut Report) -> bool {
    let mut any = false;
    if (&c.designator, param(c, "Description")) != (&was.designator, param(was, "Description")) {
        report.warnings.extend(bars(file, c));
    }
    let texts = |doc: &PcbDoc, designator: bool, old: &str| -> Vec<usize> {
        (0..doc.texts().len()).filter(|&t| doc.texts()[t].component() == Some(i as u16) && special_text(doc, t) == Some(designator) && doc.text_string(&doc.texts()[t]) == old).collect()
    };
    if c.designator != was.designator {
        // A part of a repeated sheet has two names: its own on the board and the one on the sheet.
        let shown = crate::pcb::names(doc).swap_remove(i).unwrap_or_else(|| was.designator.clone());
        let sheet = doc.designator(i).unwrap_or_else(|| shown.clone());
        let source = if sheet == shown { Some(c.designator.as_str()) } else { shown.strip_prefix(sheet.as_str()).and_then(|channel| c.designator.strip_suffix(channel)).filter(|d| !d.is_empty()) };
        if let Some(source) = source.filter(|s| *s != sheet) {
            doc.components_mut()[i].set("SOURCEDESIGNATOR", source);
        }
        for t in texts(doc, true, &shown) {
            set_text_string(doc, t, &c.designator);
            *report.changed.entry("Texts6".into()).or_default() += 1;
        }
        any = true;
    }
    if let (Some(new), Some(old)) = (comment(c), comment(was))
        && new != old
    {
        for t in texts(doc, false, old) {
            set_text_string(doc, t, new);
            *report.changed.entry("Texts6".into()).or_default() += 1;
        }
    }
    if param(c, "Description") != param(was, "Description") {
        doc.components_mut()[i].set("SOURCEDESCRIPTION", param(c, "Description").unwrap_or_default());
        any = true;
    }
    // A project imported before the height was read has none, which leaves Altium's.
    if let Some(h) = param(c, COMPONENT_HEIGHT).filter(|h| param(was, COMPONENT_HEIGHT) != Some(*h)) {
        doc.components_mut()[i].set("HEIGHT", h);
        any = true;
    }
    if c.locked != was.locked {
        set_bool(&mut doc.components_mut()[i], "LOCKED", c.locked);
        any = true;
    }
    let other = |c: &coppercraft_model::pcb::Component| c.params.iter().filter(|p| !["Comment", "Description", COMPONENT_KIND, COMPONENT_HEIGHT].iter().any(|n| p.name.eq_ignore_ascii_case(n))).map(|p| (p.name.clone(), p.value.clone())).collect::<Vec<_>>();
    if other(c) != other(was) || (param(c, "Comment").is_none() && param(was, "Comment").is_some()) {
        report.warnings.push(format!("{file}: parameters of {} other than Comment and Description are not written back to the PcbDoc yet (they live on the schematic: change them there)", c.designator));
    }
    any |= put_part_type(&mut doc.components_mut()[i], c, was, file, report);
    // A part added again under its old name can come with a new part on the sheet.
    if c.unique_id.starts_with('\\') && c.unique_id != was.unique_id {
        doc.components_mut()[i].set("SOURCEUNIQUEID", &c.unique_id);
        any = true;
    }
    if c.footprint.name != was.footprint.name || parts::swapped(c, was) {
        parts::name_footprint(doc, i, c);
        any = true;
    }
    any
}

/// Write a board part's Type when it changed. A project imported before the Type was read has
/// none on its parts, so losing it is reported and Altium's stays.
pub(super) fn put_part_type(rec: &mut PropRecord, c: &coppercraft_model::pcb::Component, was: &coppercraft_model::pcb::Component, file: &str, report: &mut Report) -> bool {
    if c.kind() == was.kind() {
        return false;
    }
    match c.kind().map(crate::part_type::field) {
        Some(Ok(Some((k, n)))) => {
            crate::part_type::FIELDS.iter().for_each(|f| _ = rec.remove(f));
            rec.set(k, &n.to_string());
            true
        }
        _ => {
            report.warnings.push(format!("{file}: the Type of {} is not written back, and stays as Altium has it: change it there", c.designator));
            false
        }
    }
}

/// Move a Components6 record to `pl`, flipping it to the other side when its mirror changed.
pub(super) fn put_component(rec: &mut PropRecord, old: BoardPlacement, pl: BoardPlacement) {
    if old.mirror != pl.mirror {
        let lower = rec.get("LAYER").is_some_and(|l| l.chars().any(|c| c.is_ascii_lowercase()));
        let side = if pl.mirror { "BOTTOM" } else { "TOP" };
        rec.set("LAYER", &if lower { side[..1].to_string() + &side[1..].to_ascii_lowercase() } else { side.to_string() });
    }
    if old.at.x != pl.at.x {
        rec.set("X", &fmt_mil(ap::nm_to_units(pl.at.x)));
    }
    if old.at.y != pl.at.y {
        rec.set("Y", &fmt_mil(ap::nm_to_units(pl.at.y)));
    }
    if old.rotation != pl.rotation {
        let like = rec.get("ROTATION").unwrap_or_default();
        rec.set("ROTATION", &fmt_float(norm(pl.rotation), &like));
    }
}
