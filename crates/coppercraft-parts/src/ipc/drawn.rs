//! Footprints copied from the manufacturer's recommended land drawing rather than worked out by
//! the IPC equations: USB-C receptacles, crystals and oscillators, flat-lead diodes.

use super::*;

/// A 16 pin USB-C receptacle (USB 2.0) from the manufacturer's recommended land drawing. There
/// are no IPC equations for it: every number is taken as drawn. Y distances run from the front
/// edge of the contact pads (the edge nearer the opening) toward the opening, as the drawings
/// dimension them. The origin is the middle of the shell, the opening faces -Y, and the board
/// edge is marked where the drawing puts it so DRC lets the shell overhang.
///
/// Pads are named by their contacts as the drawings label them: A1B12, A4B9, B8, A5, B7, A6, A7,
/// B6, A8, B5, B4A9, B1A12 from left to right seen from the component side, and S1 for the
/// plated shell slots (the drawings give those no number). The pegs are unnamed holes.
pub(super) fn usbc(d: &mut Dims) -> Result<Footprint, String> {
    let pins = d.count("pins", None)?;
    if pins != 16 {
        return Err(format!("`usbc` makes the 16 pin USB 2.0 receptacle; {pins} pins is not built yet (draw it with part.footprint.edit)"));
    }
    let mut num = |k: &str| d.num_or(k, None);
    let (pitch, pad_w, power_w, pad_len) = (num("pitch")?, num("pad_w")?, num("power_w")?, num("pad_len")?);
    let (gnd, vbus) = (num("gnd_span")? / 2.0, num("vbus_span")? / 2.0);
    let (peg_x, peg_drill, peg_y) = (num("peg_span")? / 2.0, num("peg_drill")?, num("peg_y")?);
    let slot_x = num("slot_span")? / 2.0;
    let mut slot = |end: &str| -> Result<[f64; 5], String> {
        Ok([num(&format!("{end}_pad_w"))?, num(&format!("{end}_pad_l"))?, num(&format!("{end}_drill_w"))?, num(&format!("{end}_drill_l"))?, num(&format!("{end}_slot_y"))?])
    };
    let (rear, front) = (slot("rear")?, slot("front")?);
    let (edge_y, body_w, body_l, body_front_y) = (num("edge_y")?, num("body_w")?, num("body_l")?, num("body_front_y")?);
    for (what, s) in [("rear", rear), ("front", front)] {
        if s[2] > s[0] || s[3] > s[1] || s[2] > s[3] {
            return Err(format!("the {what} shell slot's drill ({} x {}) must fit inside its pad ({} x {}) and be longer than it is wide", s[2], s[3], s[0], s[1]));
        }
    }
    // Left to right from the component side: (name, x, width).
    let signals = ["B8", "A5", "B7", "A6", "A7", "B6", "A8", "B5"];
    let mut contacts = vec![("A1B12".to_string(), -gnd, power_w), ("A4B9".into(), -vbus, power_w)];
    contacts.extend(signals.iter().enumerate().map(|(i, n)| (n.to_string(), (i as f64 - 3.5) * pitch, pad_w)));
    contacts.extend([("B4A9".to_string(), vbus, power_w), ("B1A12".into(), gnd, power_w)]);
    for w in contacts.windows(2) {
        let gap = (w[1].1 - w[1].2 / 2.0) - (w[0].1 + w[0].2 / 2.0);
        if gap < PAD_GAP - 1e-6 {
            return Err(format!("pads {} and {} are {} mm apart, under the {PAD_GAP} mm minimum; check `pitch`, `pad_w`, `power_w`, `vbus_span` and `gnd_span`", w[0].0, w[1].0, round(gap)));
        }
    }
    // The pad front edge, with the origin in the middle of the shell.
    let y0 = body_front_y - body_l / 2.0;
    let mut it = Items::default();
    for (n, x, w) in &contacts {
        it.add(smd(n, mms(*x, y0 + pad_len / 2.0), mms(*w, pad_len)));
    }
    let hole = |diameter: f64, slot: Option<f64>, plated: bool| Some(Hole { diameter: nm(diameter), slot: slot.map(nm), plated });
    let mut pad = |name: &str, at: (f64, f64), size: (f64, f64), angle: f64, shape: PadShape, hole: Option<Hole>| {
        it.add(pcb::Kind::Pad(Pad { name: name.into(), at: mms(at.0, at.1), angle, layer: Layer::MultiLayer, shape, size: mms(size.0, size.1), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole, net: None }));
    };
    // The slots run along Y: the pad's length is turned 90 degrees, and its slot with it.
    for x in [-slot_x, slot_x] {
        for s in [rear, front] {
            pad("S1", (x, y0 - s[4]), (s[1], s[0]), 90.0, PadShape::RoundRect(100), hole(s[2], Some(s[3]), true));
        }
    }
    for x in [-peg_x, peg_x] {
        pad("", (x, y0 - peg_y), (peg_drill, peg_drill), 0.0, PadShape::Round, hole(peg_drill, None, false));
    }
    let (hw, hl) = (body_w / 2.0, body_l / 2.0);
    it.rect(-hw, hl, hw, -hl);
    let edge = y0 - edge_y;
    it.add(pcb::Kind::Track { layer: Layer::BOARD_EDGE, a: mms(-hw, edge), b: mms(hw, edge), width: nm(0.1) });
    d.body = Some(((-hw, -hl, hw, hl), d.density.pick(0.5, 0.25, 0.1)));
    let name = d.text("name").unwrap_or_else(|| "USB_C_Receptacle_16P".into());
    d.note("name", json!(name));
    let desc = format!("USB-C receptacle, USB 2.0, 16 pin, {pitch} mm pitch, shell {body_w} x {body_l} mm, board edge {} mm from the contacts; from the manufacturer's recommended land", round(edge_y));
    Ok(it.finish(&name, &desc))
}

/// The two families laid out from the manufacturer's recommended land as drawn.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Drawn {
    Crystal,
    FlatLead,
}

/// A land pattern copied from the datasheet's drawing (pad size and where the pads sit) rather than
/// worked out by the IPC equations: crystals and oscillators (OSCCC) and flat-lead diodes (SODFL).
/// A crystal has four pads (1 bottom left, counter-clockwise, as the drawings' top views number
/// them) or two (1 on the left); a diode has two, pad 1 the cathode.
pub(super) fn drawn_land(d: &mut Dims, family: Drawn) -> Result<Footprint, String> {
    let kind = if family == Drawn::Crystal { "osccc" } else { "sodfl" };
    let pins = if family == Drawn::Crystal { d.count("pins", Some(4))? } else { 2 };
    if pins != 4 && pins != 2 {
        return Err(format!("`osccc` makes 4 pad and 2 pad crystals and oscillators; {pins} pins is not one of them (draw it with part.footprint.edit)"));
    }
    let (pad_w, pad_h) = (d.num_or("pad_w", None)?, d.num_or("pad_h", None)?);
    // A drawing dimensions the pad centres, the gap between the pads or their outer edges: take whichever it gives.
    let pitch = |d: &mut Dims, axis: &str, pad: f64| -> Result<f64, String> {
        let keys = [format!("pitch_{axis}"), format!("gap_{axis}"), format!("outer_{axis}")];
        let given: Vec<usize> = (0..3).filter(|&i| d.get(&keys[i]).is_some()).collect();
        match given[..] {
            [0] => d.num_or(&keys[0], None),
            [1] => Ok(d.num_or(&keys[1], None)? + pad),
            [2] => Ok(d.num_or(&keys[2], None)? - pad),
            [] => Err(format!("`{kind}` needs `{}` ({}), `{}` ({}) or `{}` ({}) from the recommended land", keys[0], describe(&keys[0]), keys[1], describe(&keys[1]), keys[2], describe(&keys[2]))),
            _ => Err(format!("give one of `{}`, `{}` and `{}`: the drawing dimensions one of them", keys[0], keys[1], keys[2])),
        }
    };
    let px = pitch(d, "x", pad_w)?;
    let py = if pins == 4 { pitch(d, "y", pad_h)? } else { 0.0 };
    let (body_l, body_w) = (d.num_or("body_l", None)?, d.num_or("body_w", None)?);
    for (what, gap) in [("across the part", px - pad_w), ("between the rows", py - pad_h)].into_iter().take(if pins == 4 { 2 } else { 1 }) {
        if gap < PAD_GAP - 1e-6 {
            return Err(format!("the pads are {} mm apart {what}, under the {PAD_GAP} mm minimum; check the pad size against the pitch or gap", round(gap)));
        }
    }
    let (cx, cy) = (px / 2.0, py / 2.0);
    let mut it = Items::default();
    let at: &[(&str, f64, f64)] = if pins == 4 { &[("1", -cx, -cy), ("2", cx, -cy), ("3", cx, cy), ("4", -cx, cy)] } else { &[("1", -cx, 0.0), ("2", cx, 0.0)] };
    for (n, x, y) in at {
        it.add(smd(n, mms(*x, *y), mms(pad_w, pad_h)));
    }
    // Body edges as silk where they clear the pads (clipping removes the rest), and a pin 1 mark.
    let (bx, by) = (body_l / 2.0, (body_w / 2.0).max(cy + pad_h / 2.0) + 0.15);
    it.line((-bx, by), (bx, by));
    it.line((-bx, -by), (bx, -by));
    if pins == 4 {
        pin1_marker(&mut it, (-body_l / 2.0, -body_w / 2.0, body_l / 2.0, body_w / 2.0));
    } else if family == Drawn::FlatLead {
        // The cathode band, outside pad 1.
        let x = (-cx - pad_w / 2.0).min(-bx) - 0.15;
        it.line((x, by), (x, -by));
    }
    d.body = Some(((-body_l / 2.0, -body_w / 2.0, body_l / 2.0, body_w / 2.0), d.density.pick(0.5, 0.25, 0.1)));
    let (name, desc) = match family {
        Drawn::Crystal => (format!("Crystal_SMD_{body_l}x{body_w}mm_{pins}Pad"), format!("Crystal or oscillator, {body_l} x {body_w} mm, {pins} pad SMD; from the manufacturer's recommended land")),
        Drawn::FlatLead => (format!("D_SOD_{body_l}x{body_w}mm_FlatLead"), format!("Flat-lead diode, {body_l} x {body_w} mm, pad 1 cathode; from the manufacturer's recommended land")),
    };
    let name = d.text("name").unwrap_or(name);
    d.note("name", json!(name));
    Ok(it.finish(&name, &desc))
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn osccc_lays_the_datasheet_land_out_as_drawn() {
        let pads = |fp: &Footprint| fp.items.iter().filter_map(|i| match &i.kind { pcb::Kind::Pad(p) => Some((p.name.clone(), p.at.x, p.at.y, p.size.x, p.size.y)), _ => None }).collect::<Vec<_>>();
        // YXC YSX321SL: 1.4 x 1.2 pads, 0.8 across and 0.5 between the rows.
        let (fp, rec) = generate("osccc", &serde_json::from_str(OSCCC_EXAMPLE).unwrap()).unwrap();
        let (x, y, w, h) = (nm(1.1), nm(0.85), nm(1.4), nm(1.2));
        assert_eq!(pads(&fp), vec![("1".into(), -x, -y, w, h), ("2".into(), x, -y, w, h), ("3".into(), x, y, w, h), ("4".into(), -x, y, w, h)]);
        assert_eq!(rec["standard"], "the manufacturer's recommended land pattern, as drawn");
        // The same land given as pad centres.
        let by_pitch = json!({"pins": 4, "pad_w": 1.4, "pad_h": 1.2, "pitch_x": 2.2, "pitch_y": 1.7, "body_l": 3.2, "body_w": 2.5});
        assert_eq!(pads(&generate("osccc", &by_pitch).unwrap().0), pads(&fp));
        // YXC YST310S: two 1.0 x 1.80 pads 1.50 apart.
        let two = pads(&generate("osccc", &serde_json::from_str(YST310S).unwrap()).unwrap().0);
        assert_eq!(two, vec![("1".into(), nm(-1.25), 0, nm(1.0), nm(1.8)), ("2".into(), nm(1.25), 0, nm(1.0), nm(1.8))]);
        // The Abracon ABM8 land read into datasheet.rs: 1.3 x 1.05 pads, 1.0 across and 0.7 between the rows.
        let abm8 = generate("osccc", &json!({"pad_w": 1.3, "pad_h": 1.05, "gap_x": 1.0, "gap_y": 0.7, "body_l": 3.2, "body_w": 2.5})).unwrap().0;
        let land = crate::datasheet::lands().into_iter().find(|l| l.mpn == "ABM8 series").unwrap();
        assert!(crate::datasheet::compare(&abm8, &land).within(1e-6));
    }

    #[test]
    fn sodfl_lays_the_datasheet_land_out_as_drawn() {
        let pads = |fp: &Footprint| fp.items.iter().filter_map(|i| match &i.kind { pcb::Kind::Pad(p) => Some((p.name.clone(), p.at.x, p.at.y, p.size.x, p.size.y)), _ => None }).collect::<Vec<_>>();
        // onsemi ESD9B (SOD-923): 0.36 x 0.25 pads, 1.20 outer edge to outer edge, so centres 0.84 apart.
        let (fp, rec) = generate("sodfl", &serde_json::from_str(SODFL_EXAMPLE).unwrap()).unwrap();
        let (x, w, h) = (nm(0.42), nm(0.36), nm(0.25));
        assert_eq!(pads(&fp), vec![("1".into(), -x, 0, w, h), ("2".into(), x, 0, w, h)]);
        assert_eq!(rec["standard"], "the manufacturer's recommended land pattern, as drawn");
        // Narrower than the body, which the chip equations cannot give.
        assert!(w < nm(0.6));
        // The same land by pitch and by gap.
        for alt in [json!({"pad_w": 0.36, "pad_h": 0.25, "pitch_x": 0.84, "body_l": 0.8, "body_w": 0.6}), json!({"pad_w": 0.36, "pad_h": 0.25, "gap_x": 0.48, "body_l": 0.8, "body_w": 0.6})] {
            assert_eq!(pads(&generate("sodfl", &alt).unwrap().0), pads(&fp));
        }
        let e = generate("sodfl", &json!({"pad_w": 0.36, "pad_h": 0.25, "gap_x": 0.48, "outer_x": 1.2, "body_l": 0.8, "body_w": 0.6})).unwrap_err();
        assert!(e.contains("give one of"), "{e}");
    }

    #[test]
    fn osccc_refuses_what_it_cannot_build() {
        let e = |v: Value| generate("osccc", &v).unwrap_err();
        assert!(e(json!({"pins": 6, "pad_w": 1, "pad_h": 1, "gap_x": 1, "gap_y": 1, "body_l": 3, "body_w": 2})).contains("6 pins"));
        assert!(e(json!({"pad_w": 1.4, "pad_h": 1.2, "pitch_x": 2.2, "gap_x": 0.8, "gap_y": 0.5, "body_l": 3.2, "body_w": 2.5})).contains("give one of"));
        assert!(e(json!({"pad_w": 1.4, "pad_h": 1.2, "gap_y": 0.5, "body_l": 3.2, "body_w": 2.5})).contains("`gap_x`"));
        assert!(e(json!({"pad_w": 1.4, "pad_h": 1.2, "pitch_x": 1.5, "gap_y": 0.5, "body_l": 3.2, "body_w": 2.5})).contains("across the part"));
    }
}

#[cfg(test)]
mod usb_c {
    use super::*;

    type Pads = Vec<(String, f64, f64, f64, f64, Option<Hole>)>;

    fn pads(dims: &Value) -> (Footprint, Pads) {
        let (fp, _) = generate("usbc", dims).unwrap();
        let f = |c: i64| c as f64 / 1e6;
        let p = fp.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), f(p.at.x), f(p.at.y), f(p.size.x), f(p.size.y), p.hole.clone())),
            _ => None,
        }).collect();
        (fp, p)
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn edge_y(fp: &Footprint) -> f64 {
        fp.items.iter().find_map(|i| match &i.kind { pcb::Kind::Track { layer, a, .. } if *layer == Layer::BOARD_EDGE => Some(a.y as f64 / 1e6), _ => None }).unwrap()
    }

    /// GCT USB4105-GF-A recommended PCB layout: 12 x 1.15 mm contacts (8 x 0.30, 4 x 0.60),
    /// GND 6.40 and VBUS 4.80 apart; 4.18 from the contacts' front edge to the front slots, whose
    /// centres are 2.60 from the board edge; pegs 0.50 in front of the contacts, 5.78 apart,
    /// 0.65 drill; slots 8.64 apart, 2.10 x 1.00 pads over 1.70 x 0.60 drills at the rear and 1.80 x
    /// 1.00 over 1.40 x 0.60 at the front. The shell (7.35 long) is flush with the board edge.
    #[test]
    fn gct_usb4105_matches_its_land_drawing() {
        let dims: Value = serde_json::from_str(USBC_EXAMPLE).unwrap();
        let (fp, p) = pads(&dims);
        assert_eq!(fp.name, "USB_C_Receptacle_GCT_USB4105");
        // The contacts' front edge, with the origin mid shell: 6.78 - 7.35 / 2.
        let y0 = 3.105;
        let want = [("A1B12", -3.2, 0.6), ("A4B9", -2.4, 0.6), ("B8", -1.75, 0.3), ("A5", -1.25, 0.3), ("B7", -0.75, 0.3), ("A6", -0.25, 0.3), ("A7", 0.25, 0.3), ("B6", 0.75, 0.3), ("A8", 1.25, 0.3), ("B5", 1.75, 0.3), ("B4A9", 2.4, 0.6), ("B1A12", 3.2, 0.6)];
        for (g, w) in p.iter().zip(want) {
            assert!(g.0 == w.0 && near(g.1, w.1) && near(g.2, y0 + 0.575) && near(g.3, w.2) && near(g.4, 1.15) && g.5.is_none(), "{g:?} want {w:?}");
        }
        let slots: Vec<_> = p.iter().filter(|q| q.0 == "S1").map(|q| { let h = q.5.clone().unwrap(); (q.1, q.2, q.3, q.4, h.diameter, h.slot, h.plated) }).collect();
        assert_eq!(slots.len(), 4);
        for s in &slots {
            let (len, drill) = if near(s.1, y0) { (2.1, 1.7) } else { (1.8, 1.4) };
            assert!(near(s.0.abs(), 4.32) && (near(s.1, y0) || near(s.1, y0 - 4.18)) && near(s.2, len) && near(s.3, 1.0) && s.4 == nm(0.6) && s.5 == Some(nm(drill)) && s.6, "{s:?}");
        }
        let pegs: Vec<_> = p.iter().filter(|q| q.0.is_empty()).collect();
        assert_eq!(pegs.len(), 2);
        assert!(pegs.iter().all(|q| near(q.1.abs(), 2.89) && near(q.2, y0 - 0.5) && q.5.as_ref().is_some_and(|h| !h.plated && h.diameter == nm(0.65))), "{pegs:?}");
        // 4.18 + 2.60 in front of the contacts: the shell's front face.
        assert!(near(edge_y(&fp), -3.675));
    }

    /// HRO TYPE-C-31-M-12 recommended layout: the same contacts but 1.14 long (1.64 from their
    /// rear edge to the pegs, 0.50 from their front edge), 0.90 wide slot pads (2.00 rear, 1.70
    /// front) over 1.70 and 1.40 x 0.60 drills 8.65 apart, 0.60 pegs, and the board edge 5.79
    /// in front of the pegs: the shell overhangs it by 0.49.
    #[test]
    fn hro_type_c_31_m_12_overhangs_the_board_edge() {
        let mut dims: Value = serde_json::from_str(USBC_EXAMPLE).unwrap();
        for (k, v) in [("pad_len", 1.14), ("peg_drill", 0.6), ("slot_span", 8.65), ("rear_pad_w", 0.9), ("rear_pad_l", 2.0), ("front_pad_w", 0.9), ("front_pad_l", 1.7), ("edge_y", 6.29)] {
            dims[k] = json!(v);
        }
        let (fp, p) = pads(&dims);
        assert!(near(edge_y(&fp), 3.105 - 6.29));
        assert!(p.iter().any(|q| q.0 == "S1" && near(q.1, -4.325) && near(q.3, 1.7) && near(q.4, 0.9)));
    }

    #[test]
    fn refuses_what_it_cannot_build() {
        let mut dims: Value = serde_json::from_str(USBC_EXAMPLE).unwrap();
        dims["pins"] = json!(24);
        assert!(generate("usbc", &dims).unwrap_err().contains("16 pin"));
        let mut dims: Value = serde_json::from_str(USBC_EXAMPLE).unwrap();
        dims["power_w"] = json!(0.8);
        let e = generate("usbc", &dims).unwrap_err();
        assert!(e.contains("A4B9") && e.contains("vbus_span"), "{e}");
        let mut dims: Value = serde_json::from_str(USBC_EXAMPLE).unwrap();
        dims.as_object_mut().unwrap().remove("edge_y");
        assert!(generate("usbc", &dims).unwrap_err().contains("edge_y"));
    }
}
