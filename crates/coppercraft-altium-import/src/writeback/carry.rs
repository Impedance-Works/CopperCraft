//! Moving a part's own objects with it when it moves, turns or changes side.

use super::*;

/// `(x, y)` turned by `deg`, exactly for quarter turns.
pub(super) fn turn(x: f64, y: f64, deg: f64) -> (f64, f64) {
    let d = norm(deg);
    if d == 0.0 {
        (x, y)
    } else if d == 90.0 {
        (-y, x)
    } else if d == 180.0 {
        (-x, -y)
    } else if d == 270.0 {
        (y, -x)
    } else {
        let (s, c) = d.to_radians().sin_cos();
        (x * c - y * s, x * s + y * c)
    }
}

/// The Altium layer `l` becomes when its component changes side, `None` when it stays.
pub(super) fn flipped(cv: &Conv, l: AL) -> Option<AL> {
    let m = cv.cx.layer(l);
    let f = cv.cx.flip(m);
    (f != m).then(|| cv.layer(f).map(|id| AL::from_v7_id(id as u32))).flatten()
}

/// The one byte Altium layer and its `V7_LAYER` name for a footprint object on `l`, of a part on
/// the other side of the board when there is a `flip`. It takes the file's [`Conv`], as
/// reading the layer stack again for each object is slow on a big board.
pub(super) fn footprint_layer(cv: &Conv, flip: Option<Flip>, l: Layer) -> Option<(u8, String)> {
    let al = AL::from_v7_id(cv.layer(flip.map_or(l, |f| l.other_side(f)))? as u32);
    Some((al.byte(), object_layer_name(al)?))
}

/// The `V7_LAYER` name of any layer a footprint object can be on.
pub(super) fn object_layer_name(l: AL) -> Option<String> {
    v7_name(l).or_else(|| {
        Some(match l {
            AL::Mechanical(k) => format!("MECHANICAL{k}"),
            AL::Plane(k) => format!("PLANE{k}"),
            AL::KeepOut => "KEEPOUT".into(),
            AL::MultiLayer => "MULTILAYER".into(),
            AL::DrillGuide => "DRILLGUIDE".into(),
            AL::DrillDrawing => "DRILLDRAWING".into(),
            _ => return None,
        })
    })
}

/// The `V7_LAYER` name of a signal, overlay, paste or solder layer.
pub(super) fn v7_name(l: AL) -> Option<String> {
    Some(match l {
        AL::Top => "TOP".into(),
        AL::Bottom => "BOTTOM".into(),
        AL::Mid(k) => format!("MID{k}"),
        AL::TopOverlay => "TOPOVERLAY".into(),
        AL::BottomOverlay => "BOTTOMOVERLAY".into(),
        AL::TopPaste => "TOPPASTE".into(),
        AL::BottomPaste => "BOTTOMPASTE".into(),
        AL::TopSolder => "TOPSOLDER".into(),
        AL::BottomSolder => "BOTTOMSOLDER".into(),
        _ => return None,
    })
}

/// Whether record `i` of `stream` is a keepout import revision `rev` read as a region.
fn keepout_region(doc: &PcbDoc, cv: &Conv, stream: &str, i: usize, rev: u32) -> bool {
    let layer = match stream {
        "Tracks6" => doc.tracks()[i].layer(),
        "Arcs6" => doc.arcs()[i].layer(),
        "Fills6" => doc.fills()[i].layer(),
        "Regions6" => doc.regions()[i].v7_layer().unwrap_or(doc.regions()[i].layer()),
        _ => return false,
    };
    keepout::is_region(rev, keepout::flagged(doc, stream, i), cv.cx.layer(layer))
}

/// Whether record `i` of `stream` is a part's graphic on an internal plane: from `rev` it is a
/// cutout here, and its record must still move with the part.
fn plane_void(doc: &PcbDoc, cv: &Conv, stream: &str, i: usize, rev: u32) -> bool {
    if rev < crate::pcb::PLANE_VOID_REV {
        return false;
    }
    let layer = match stream {
        "Tracks6" => doc.tracks()[i].layer(),
        "Arcs6" => doc.arcs()[i].layer(),
        "Fills6" => doc.fills()[i].layer(),
        _ => return false,
    };
    matches!(cv.cx.layer(layer), Layer::Plane(_))
}

/// How many keepouts on copper layers the file has, which a board from before
/// [`keepout::KEEPOUT_REV`] has as copper.
pub(super) fn copper_keepouts(doc: &PcbDoc, cv: &Conv) -> usize {
    let streams = [("Tracks6", doc.tracks().len()), ("Arcs6", doc.arcs().len()), ("Fills6", doc.fills().len()), ("Regions6", doc.regions().len())];
    streams.into_iter().map(|(s, n)| (0..n).filter(|&i| keepout_region(doc, cv, s, i, keepout::KEEPOUT_REV)).count()).sum()
}

/// Move record `i` of a keepout drawn as a track, arc or fill, which is a region here.
pub(super) fn move_keepout(doc: &mut PcbDoc, cv: &Conv, stream: &str, i: usize, m: &Move) {
    let flips = m.old.mirror != m.new.mirror;
    let r = |(x, y): (f64, f64)| (x.round() as i32, y.round() as i32);
    let p = |x: i32, y: i32| r(m.p(f64::from(x), f64::from(y)));
    let side = |l: AL| if flips { flipped(cv, l) } else { None };
    match stream {
        "Tracks6" => {
            let t = &mut doc.tracks_mut()[i];
            let (a, b) = (p(t.x1(), t.y1()), p(t.x2(), t.y2()));
            t.set_x1(a.0);
            t.set_y1(a.1);
            t.set_x2(b.0);
            t.set_y2(b.1);
            if let Some(l) = side(t.layer()) {
                t.set_layer(l);
            }
        }
        "Arcs6" => {
            let t = &mut doc.arcs_mut()[i];
            let (c, (s, e)) = (p(t.cx(), t.cy()), (t.start_angle(), t.end_angle()));
            t.set_cx(c.0);
            t.set_cy(c.1);
            // Seen from the other side it runs the other way; a full circle starts anywhere.
            if (e - s).abs() < 360.0 && s != e {
                let (s, e) = if flips { (e, s) } else { (s, e) };
                t.set_start_angle(m.angle(s));
                t.set_end_angle(m.angle(e));
            }
            if let Some(l) = side(t.layer()) {
                t.set_layer(l);
            }
        }
        "Fills6" => {
            let t = &mut doc.fills_mut()[i];
            let (x, y) = m.p((f64::from(t.x1()) + f64::from(t.x2())) / 2.0, (f64::from(t.y1()) + f64::from(t.y2())) / 2.0);
            let (w, h) = (f64::from(t.x2() - t.x1()).abs() / 2.0, f64::from(t.y2() - t.y1()).abs() / 2.0);
            let (a, b, turn) = (r((x - w, y - h)), r((x + w, y + h)), m.angle(t.rotation()));
            t.set_x1(a.0);
            t.set_y1(a.1);
            t.set_x2(b.0);
            t.set_y2(b.1);
            t.set_rotation(if flips { norm(turn - 180.0) } else { turn });
            if let Some(l) = side(t.layer()) {
                t.set_layer(l);
            }
        }
        _ => {}
    }
}

/// Records of a moved component that have no native twin to compare: regions, keepouts drawn as
/// something else (from import revision `rev` they are regions here) and 3D bodies
/// (both encodings), and designator or comment texts that are hidden. They move rigidly.
pub(super) fn carry(doc: &mut PcbDoc, cv: &Conv, ci: u16, m: Move, rev: u32, seen: &dyn Fn(u32) -> bool, report: &mut Report) {
    let f = |x, y| m.p(x, y);
    let angle = |a| m.angle(a);
    let flips = m.old.mirror != m.new.mirror;
    let rigid = ap::Rigid { f: &f, angle: &angle, mirrors: flips };
    // A flipped component's layers swap sides: the layer byte, and `V7_LAYER` when it is written.
    let side = |props: &mut PropRecord, now: AL| -> Option<u8> {
        let to = flipped(cv, props.get("V7_LAYER").and_then(|n| AL::from_v7_name(&n)).unwrap_or(now))?;
        // Only the name tells Mechanical 17 to 32 apart.
        if props.get("V7_LAYER").is_some() || to.id().is_none() {
            props.set("V7_LAYER", &object_layer_name(to)?);
        }
        Some(to.byte())
    };
    let count = |report: &mut Report, s: &str| *report.changed.entry(s.into()).or_default() += 1;
    for (shape, s) in [(false, "Regions6"), (true, "ShapeBasedRegions6")] {
        let rs = if shape { doc.shape_regions_mut() } else { doc.regions_mut() };
        for r in rs.iter_mut().filter(|r| r.component() == Some(ci)) {
            r.transform(shape, &rigid);
            let mut props = r.props();
            if flips && let Some(id) = side(&mut props, r.layer()) {
                r.set_layer_id(id);
                r.set_props(&props);
            }
            count(report, s);
        }
    }
    for (s, n) in [("Tracks6", doc.tracks().len()), ("Arcs6", doc.arcs().len()), ("Fills6", doc.fills().len())] {
        for i in 0..n {
            if owner_of(doc, s, i) == Some(ci) && (keepout_region(doc, cv, s, i, rev) || plane_void(doc, cv, s, i, rev)) {
                move_keepout(doc, cv, s, i, &m);
                count(report, s);
            }
        }
    }
    for (shape, s) in [(false, "ComponentBodies6"), (true, "ShapeBasedComponentBodies6")] {
        let bs = if shape { doc.shape_bodies_mut() } else { doc.bodies_mut() };
        for b in bs.iter_mut().filter(|b| b.component() == Some(ci)) {
            b.transform(shape, &rigid);
            let mut props = b.props();
            let len = |k: &str| props.get(k).and_then(|v| ap::units::parse_length(&v)).map(f64::from);
            let at = (len("MODEL.2D.X"), len("MODEL.2D.Y"));
            if let (Some(x), Some(y)) = at {
                let (x, y) = m.p(x, y);
                props.set("MODEL.2D.X", &fmt_mil(x.round() as i32));
                props.set("MODEL.2D.Y", &fmt_mil(y.round() as i32));
            }
            if let Some(r) = props.get_f64("MODEL.2D.ROTATION") {
                let like = props.get("MODEL.2D.ROTATION").unwrap_or_default();
                props.set("MODEL.2D.ROTATION", &fmt_float(m.angle(r), &like));
            }
            if flips && let Some(id) = side(&mut props, b.layer()) {
                b.set_layer_id(id);
            }
            b.set_props(&props);
            count(report, s);
        }
    }
    for (i, t) in doc.texts_mut().iter_mut().enumerate() {
        if t.component() == Some(ci) && !seen(i as u32) {
            let (x, y) = m.p(f64::from(t.x()), f64::from(t.y()));
            t.set_x(x.round() as i32);
            t.set_y(y.round() as i32);
            // Record angles, not frame angles: this is also right for a text that changes side.
            let turned = m.angle(t.rotation());
            if turned != norm(t.rotation()) {
                t.set_rotation(turned);
            }
            if flips {
                t.set_mirrored(!t.mirrored());
                if let Some(l) = flipped(cv, t.layer()) {
                    t.set_layer(l);
                }
            }
            count(report, "Texts6");
        }
    }
}
