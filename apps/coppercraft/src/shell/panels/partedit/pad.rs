//! Properties for the pad selected in the footprint editor, with its stack: mask and paste
//! expansion, slot and plating, and its own size inside the board and on the bottom.

use super::super::objects::{shape_choices, shape_name};
use super::super::super::props::{Ed, Field, pair, text, unit_of};
use super::super::with_unit;
use super::mm_num;
use crate::shell::Shell;
use crate::shell::prop_rows as rows;
use coppercraft_model::pcb::{Kind, Pad, PadShape};
use coppercraft_parts::Part;
use egui::Ui;
use serde_json::{Value, json};

/// The text fields a pad shows: label, key for [`change`], the value now and a hint.
fn fields(pad: &Pad) -> Vec<(&'static str, &'static str, String, &'static str)> {
    let hole = pad.hole.as_ref().map_or("0".to_string(), |h| mm_num(h.diameter));
    vec![
        ("Name", "name", pad.name.clone(), ""),
        ("X (mm)", "x", mm_num(pad.at.x), ""),
        ("Y (mm)", "y", mm_num(pad.at.y), ""),
        ("Width (mm)", "w", mm_num(pad.size.x), ""),
        ("Height (mm)", "h", mm_num(pad.size.y), ""),
        ("Hole (mm)", "hole", hole, "0 makes it a surface pad"),
        ("Angle (deg)", "angle", format!("{}", pad.angle), ""),
    ]
}

/// The text fields of the pad's stack that apply to it as it is: a slot needs a hole and a corner
/// a rounded rectangle.
fn stack_fields(pad: &Pad) -> Vec<(&'static str, &'static str, String, &'static str)> {
    const EXPANSION: &str = "How far the opening reaches past the copper; a negative number shrinks it, and rule follows the board rules";
    let expansion = |e: Option<i64>| e.map_or("rule".to_string(), mm_num);
    let mut v = vec![];
    if let PadShape::RoundRect(c) = pad.shape {
        v.push(("Corner (%)", "corner", c.to_string(), "0 is square and 100 has fully round ends"));
    }
    v.push(("Mask opening (mm)", "mask", expansion(pad.expansion.mask), EXPANSION));
    v.push(("Paste exp. (mm)", "paste", expansion(pad.expansion.paste), EXPANSION));
    if let Some(h) = &pad.hole {
        v.push(("Slot (mm)", "slot", h.slot.map_or("0".to_string(), mm_num), "The length of a slotted hole along the pad's own X axis; 0 is a round hole"));
    }
    v
}

const SHAPES: &[(&str, &str)] = &[("Round", "\"round\""), ("Rectangular", "\"rect\""), ("Octagonal", "\"octagon\""), ("Rounded Rectangle", "\"roundrect\"")];

/// The pad shape with command name `key`.
pub(super) fn shape_of(key: &str) -> Option<PadShape> {
    Some(match key {
        "round" => PadShape::Round,
        "rect" => PadShape::Rect,
        "octagon" => PadShape::Octagon,
        "roundrect" => PadShape::RoundRect(25),
        _ => return None,
    })
}

/// The command name part.pad commands use for `shape`.
pub(super) fn shape_key(shape: PadShape) -> &'static str {
    match shape {
        PadShape::Round => "round",
        PadShape::Rect => "rect",
        PadShape::Octagon => "octagon",
        PadShape::RoundRect(_) => "roundrect",
    }
}

/// The rows this pad has in the Properties of several: all but its name, which is its own.
pub(super) fn shared_fields(pad: &Pad) -> Vec<Field> {
    let f = |label: &str, prop: &str, ed: Ed, now: String| Field { section: "Pads", label: label.into(), prop: prop.into(), ed, now, choices: vec![] };
    let shape = match pad.shape {
        PadShape::Round => "round",
        PadShape::Rect => "rect",
        PadShape::Octagon => "octagon",
        PadShape::RoundRect(_) => "roundrect",
    };
    let mut rows: Vec<Field> = fields(pad).into_iter().filter(|r| r.1 != "name").map(|(label, key, now, _)| f(label, key, Ed::Text, now)).collect();
    rows.push(f("Shape", "shape", Ed::Pick(SHAPES), json!(shape).to_string()));
    rows.extend(stack_fields(pad).into_iter().map(|(label, key, now, _)| f(label, key, Ed::Text, now)));
    if let Some(h) = &pad.hole {
        rows.push(f("Plated", "plated", Ed::Check, h.plated.to_string()));
    }
    rows
}

/// The `part.pad.set` fields for `v` typed into field `key`. The half of a size or place that was
/// not typed goes back to the nanometre.
pub(super) fn change(pad: &Pad, key: &str, v: &str) -> Value {
    let v = v.trim();
    let len = || with_unit(v, true);
    let number = || v.parse::<f64>().map_or_else(|_| json!(v), |n| json!(n));
    let side = |s: Option<(PadShape, coppercraft_model::geom::Point)>| s.map_or(pad.size, |s| s.1);
    match key {
        "x" => json!({"at": [len(), pad.at.y]}),
        "y" => json!({"at": [pad.at.x, len()]}),
        "w" => json!({"size": [len(), pad.size.y]}),
        "h" => json!({"size": [pad.size.x, len()]}),
        "mid_w" => json!({"mid_size": [len(), side(pad.mid).y]}),
        "mid_h" => json!({"mid_size": [side(pad.mid).x, len()]}),
        "bottom_w" => json!({"bottom_size": [len(), side(pad.bottom).y]}),
        "bottom_h" => json!({"bottom_size": [side(pad.bottom).x, len()]}),
        "hole" | "slot" => json!({key: len()}),
        "mask" | "paste" => json!({key: if v.is_empty() { "rule".into() } else { len() }}),
        "angle" => json!({"angle": number()}),
        "corner" => json!({"corner": v.parse::<u8>().map_or_else(|_| json!(v), |n| json!(n))}),
        k => json!({k: v}),
    }
}

fn pads_named(part: &Part, name: &str) -> usize {
    part.footprint.items.iter().filter(|i| matches!(&i.kind, Kind::Pad(q) if q.name == name)).count()
}

impl Shell {
    pub(super) fn pe_pad_props(&mut self, ui: &mut Ui, part: &Part, (item, pad): (u64, &Pad)) {
        let n = &pad.name;
        let same = pads_named(part, n);
        let hole = if pad.hole.is_some() { "through-hole" } else { "surface" };
        if rows::header_delete(ui, &format!("Pad {n}"), &format!("{}{} x {} mm, {hole}", if same > 1 { format!("One of {same}, ") } else { String::new() }, mm_num(pad.size.x), mm_num(pad.size.y)), "Delete pad") {
            self.pe_command("edit.delete");
            return;
        }
        let id = format!("pad.{n}.{item}");
        let own = fields(pad);
        let mut set = None;
        rows::section(ui, |ui| {
            line(ui, &id, pad, &own[0], &mut set);
            shape(ui, "Shape", (Some(pad.shape), None), |k| set = Some(json!({"shape": k})));
        });
        rows::section(ui, |ui| {
            for (label, tip, a, b) in [("Position", "The middle of the pad from the footprint's origin, in mm", (&own[1], "X"), (&own[2], "Y")), ("Size", "In mm", (&own[3], "W"), (&own[4], "H"))] {
                if let Some((key, v)) = pair(ui, (label, tip), &id, [(a.0.1, &a.0.2, a.1), (b.0.1, &b.0.2, b.1)]) {
                    set = Some(change(pad, key, &v));
                }
            }
            line(ui, &id, pad, &own[6], &mut set);
            line(ui, &id, pad, &own[5], &mut set);
        });
        rows::section(ui, |ui| {
            rows::heading(ui, "Stack");
            stack_fields(pad).iter().for_each(|f| line(ui, &id, pad, f, &mut set));
            let Some(hole) = &pad.hole else { return };
            if let Some(on) = rows::toggle(ui, "Plated", "Copper lines the hole and joins the layers", hole.plated) {
                set = Some(json!({"plated": on}));
            }
            for (label, side, [w, h, size, key]) in [("Inner layers", pad.mid, ["mid_w", "mid_h", "mid_size", "mid_shape"]), ("Bottom side", pad.bottom, ["bottom_w", "bottom_h", "bottom_size", "bottom_shape"])] {
                shape(ui, label, (side.map(|s| s.0), Some("Same as top")), |k| set = Some(if k.is_empty() { json!({size: [0, 0]}) } else { json!({key: k}) }));
                if let Some((_, z)) = side
                    && let Some((key, v)) = pair(ui, ("Size", "In mm"), &id, [(w, &mm_num(z.x), "W"), (h, &mm_num(z.y), "H")])
                {
                    set = Some(change(pad, key, &v));
                }
            }
        });
        if let Some(p) = set {
            self.pe_set_pad((item, pad), p);
        }
    }

    /// Change the pad shown, and no other that shares its name.
    fn pe_set_pad(&mut self, (item, pad): (u64, &Pad), mut p: Value) {
        (p["pad"], p["id"]) = (json!(pad.name), json!(item));
        self.pe_run("part.pad.set", p);
    }
}

/// One text field of a pad.
fn line(ui: &mut Ui, id: &str, pad: &Pad, (label, key, now, hint): &(&str, &str, String, &str), set: &mut Option<Value>) {
    let (label, unit) = unit_of(label);
    if let Some(v) = rows::row(ui, label, hint, |ui| text(ui, &format!("{id}.{key}"), ui.available_width(), now, unit)) {
        *set = Some(change(pad, key, &v));
    }
}

/// A pad shape's row: the shape now, or `none` for a pad with none of its own there.
fn shape(ui: &mut Ui, label: &str, (now, none): (Option<PadShape>, Option<&str>), picked: impl FnOnce(&'static str)) {
    let mut out = None;
    rows::row(ui, label, "", |ui| {
        rows::dropdown(ui, ui.available_width(), now.map_or(none.unwrap_or_default(), |s| shape_name(s)), |ui| out = shape_choices(ui, now, none));
    });
    if let Some(k) = out {
        picked(k);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PeSel, pad};
    use super::*;
    use coppercraft_model::geom::pt;

    #[test]
    fn every_stack_field_reaches_the_pad_and_leaves_the_rest_alone() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.pe_open(json!({"part": "HDR-1x02-2.54", "as": "HDR"}));
        let now = |s: &Shell| pad(&s.pe_active().unwrap().0, "1").unwrap().clone();
        let set = |s: &mut Shell, key: &str, v: &str| {
            let mut p = change(&now(s), key, v);
            p["pad"] = json!("1");
            s.pe_run("part.pad.set", p).is_some()
        };
        assert!(s.pe_run("part.pad.set", json!({"pad": "1", "size": [1_712_345, 1_623_457], "shape": "roundrect"})).is_some());
        // Typing one half keeps the other to the nanometre, and a unit may be typed.
        assert!(set(&mut s, "w", "80mil"));
        assert_eq!(now(&s).size, pt(2_032_000, 1_623_457));
        for (key, v) in [("corner", "40"), ("mask", "0.05"), ("paste", "-0.1"), ("slot", "1.5"), ("mid_w", "1.6"), ("mid_h", "1.35"), ("bottom_h", "1.8")] {
            assert!(set(&mut s, key, v), "{key}");
        }
        let p = now(&s);
        assert_eq!(p.shape, PadShape::RoundRect(40));
        assert_eq!((p.expansion.mask, p.expansion.paste), (Some(50_000), Some(-100_000)));
        assert_eq!(p.hole.as_ref().unwrap().slot, Some(1_500_000));
        assert_eq!((p.mid.unwrap().1, p.bottom.unwrap().1), (pt(1_600_000, 1_350_000), pt(2_032_000, 1_800_000)));
        // The fields then show what was set.
        let fields = stack_fields(&p);
        assert!(fields.iter().find(|f| f.1 == "slot").unwrap().3.contains("X axis"));
        let shown = fields.into_iter().map(|f| (f.1, f.2)).collect::<Vec<_>>();
        assert_eq!(shown, [("corner", "40"), ("mask", "0.05"), ("paste", "-0.1"), ("slot", "1.5")].map(|(k, v)| (k, v.to_string())));
        assert!(set(&mut s, "mask", ""));
        assert_eq!(now(&s).expansion.mask, None);
        // A size too small for the hole is refused and changes nothing.
        let before = now(&s);
        assert!(!set(&mut s, "mid_w", "0.1"));
        assert_eq!(now(&s), before);
    }

    /// A thermal pad (3 x 2 mm) over three vias, all named 17, and pin 17: the footprint tab is open.
    fn thermal() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.pe_run("part.pad.add", json!({"name": "17", "at": [0, 0], "size": ["3mm", "2mm"]})).unwrap();
        s.pe_run("part.pad.array", json!({"start": 1, "at": ["-1mm", 0], "count": 3, "pitch": ["1mm", 0], "size": ["0.5mm", "0.5mm"], "shape": "round", "hole": "0.2mm"})).unwrap();
        for i in &mut s.session.editing[0].footprint.items {
            if let Kind::Pad(q) = &mut i.kind {
                q.name = "17".into();
            }
        }
        s.dispatch("part.tool.select");
        s
    }

    fn part(s: &Shell) -> Part {
        s.pe_active().unwrap().0
    }

    #[test]
    fn an_edit_of_a_picked_thermal_pad_leaves_its_vias_alone() {
        let mut s = thermal();
        let before = part(&s).footprint;
        let id = |n: usize| before.items[n].id.0;
        let edit = |s: &mut Shell, key: &str, v: &str| {
            let [PeSel::Pad(id)] = s.pn.pe.sel[..] else { panic!("one pad is picked: {:?}", s.pn.pe.sel) };
            let q = super::super::pad_item(&part(s), id).unwrap().clone();
            s.pe_set_pad((id, &q), change(&q, key, v));
        };
        // Zoomed out, the vias are within reach of the click, but it is on the pad.
        s.pe_click(pt(1_400_000, 900_000), true, 2_000_000);
        assert_eq!(s.pn.pe.sel, [PeSel::Pad(id(0))]);
        for (key, v) in [("w", "3.4"), ("angle", "90"), ("shape", "rect"), ("y", "0.1")] {
            edit(&mut s, key, v);
        }
        let now = part(&s).footprint;
        let ep = pad(&part(&s), "17").unwrap().clone();
        assert_eq!((ep.size, ep.angle, ep.shape, ep.at), (pt(3_400_000, 2_000_000), 90.0, PadShape::Rect, pt(0, 100_000)));
        assert_eq!(now.items[1..], before.items[1..]);
        // A via over the pad is the one a click there picks, and it can leave the group.
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(s.pn.pe.sel, [PeSel::Pad(id(2))]);
        edit(&mut s, "name", "V");
        assert_eq!((pads_named(&part(&s), "17"), pads_named(&part(&s), "V")), (3, 1));
        assert_eq!(s.pn.pe.sel, [PeSel::Pad(id(2))], "it stays picked");
        for _ in 0..5 {
            s.dispatch("edit.undo");
        }
        assert_eq!(part(&s).footprint, before);
    }

    #[test]
    fn a_picked_via_is_copied_moved_and_deleted_without_the_thermal_pad() {
        let mut s = thermal();
        let before = part(&s).footprint;
        s.pe_click(pt(1_000_000, 0), true, 1_000);
        s.dispatch("edit.duplicate");
        let [PeSel::Pad(copy)] = s.pn.pe.sel[..] else { panic!("the copy is picked: {:?}", s.pn.pe.sel) };
        let q = super::super::pad_item(&part(&s), copy).unwrap().clone();
        assert_eq!((part(&s).footprint.items.len(), q.name.as_str(), q.size), (5, "18", pt(500_000, 500_000)));
        s.dispatch("edit.undo");
        s.pe_click(pt(1_000_000, 0), true, 1_000);
        s.pe_drag_begin(pt(1_000_000, 0), 1_000);
        s.pe_drag_end(pt(1_000_000, 5_000_000));
        let now = part(&s).footprint;
        assert_ne!(now.items[3], before.items[3]);
        assert_eq!(now.items[..3], before.items[..3]);
        // With Ctrl held it goes exactly as far as the pointer, off the grid.
        s.dispatch("edit.undo");
        s.pe_click(pt(1_000_000, 0), true, 1_000);
        s.pe_drag_begin(pt(1_000_000, 0), 1_000);
        s.opts.ctrl = true;
        s.pe_drag_end(pt(1_012_345, 5_000_067));
        s.opts.ctrl = false;
        let at = |i: &coppercraft_model::pcb::Item| match &i.kind {
            Kind::Pad(p) => p.at,
            Kind::Via(v) => v.at,
            _ => unreachable!(),
        };
        assert_eq!(at(&part(&s).footprint.items[3]) - at(&before.items[3]), pt(12_345, 5_000_067));
        s.dispatch("edit.delete");
        assert_eq!(part(&s).footprint.items, before.items[..3]);
        s.dispatch("edit.undo");
        s.dispatch("edit.undo");
        assert_eq!(part(&s).footprint, before);
        // All of them together keep one name between them.
        s.dispatch("edit.select.all");
        assert_eq!(s.pn.pe.sel.len(), 4);
        s.dispatch("edit.duplicate");
        assert_eq!((s.pn.pe.sel.len(), pads_named(&part(&s), "18")), (4, 4));
    }
}
