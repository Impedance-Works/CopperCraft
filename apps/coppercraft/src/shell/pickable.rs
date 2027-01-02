//! What can be picked now. [`pickable`] is the one rule: clicks, boxes, Select All, the lasso, Tab
//! cycling, the overlap list, hover, snapping and drags all ask it.

use super::Shell;
use super::panels::{Show, SingleStyle};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::Layer;
use serde_json::json;

/// Whether what is on layer `l` can be picked now: the layer is shown, and in single layer mode it
/// is the current one or holds the through pads and vias. The others are there to look at, whether
/// that mode hides them or draws them in grey.
pub(super) fn pickable(layers: &[super::Layer], active: usize, s: &Show, l: Layer) -> bool {
    let current = l == Layer::MultiLayer || layers.get(active).is_some_and(|x| x.id == l);
    (current || !s.single) && layers.iter().find(|x| x.id == l).is_none_or(|x| x.visible)
}

/// The copper layers of which nothing is drawn: those switched off, and in single layer mode the
/// other layers when it hides them. A connection line does not end on what is on these.
pub(super) fn undrawn(layers: &[super::Layer], active: usize, s: &Show) -> Vec<Layer> {
    let alone = s.single && s.single_style == SingleStyle::Hide;
    let other = |x: &super::Layer| layers.get(active).is_none_or(|a| a.id != x.id);
    layers.iter().filter(|x| matches!(x.id, Layer::Copper(_)) && (!x.visible || (alone && other(x)))).map(|x| x.id).collect()
}

/// [`undrawn`] for a board that may not be open yet. `current` are its layers when a canvas has them
/// already, else it opens as `views` left it; `active` is the current one of the canvas's layers.
pub(super) fn undrawn_at_open(views: &super::LayerViews, current: Option<&[super::Layer]>, board: &coppercraft_model::pcb::Board, active: Option<&super::Layer>, s: &Show) -> Vec<Layer> {
    let hidden = current.map_or_else(|| views.hidden(board), |l| l.iter().filter(|l| !l.visible).map(|l| l.id).collect());
    let alone = s.single && s.single_style == SingleStyle::Hide;
    let copper = (0..=u8::MAX).map(Layer::Copper).take(board.stack.copper_count());
    copper.filter(|l| hidden.contains(l) || (alone && active.is_some_and(|a| a.id != *l))).collect()
}

impl Shell {
    /// [`pickable`] on the active board.
    pub(super) fn can_pick(&self, l: Layer) -> bool {
        pickable(&self.layers, self.active_layer, &self.pn.show, l)
    }

    /// The net of the copper seen under `q` on the active board, the current layer first:
    /// `Some(None)` for copper on no net.
    pub(super) fn copper_net(&self, q: Point, tol: Coord) -> Option<Option<String>> {
        let index = self.board_index()?;
        let b = self.session.project.boards.get(index)?;
        let now = self.layers.get(self.active_layer).map(|l| l.id);
        let looks = super::panels::layer_looks(&self.layers, self.active_layer, &self.pn.show);
        let cache = self.pick_cache(index, b);
        let look = crate::view::Look { cache: &cache, active: now, shown: &|l| self.can_pick(l), single: self.pn.show.single, looks: &looks, drawn: &|k| self.pn.show.kinds[crate::view::object_kind(k)], on: &|_| true };
        Some(cache.seen_net(b, q, tol, &look)?.and_then(|n| b.net_name(n)).map(str::to_string))
    }

    /// Take out of a selection just made on the active board what cannot be picked now.
    pub(super) fn keep_pickable(&mut self) {
        let Some((index, b)) = self.board_index().and_then(|i| Some((i, self.session.project.boards.get(i)?))) else { return };
        let there = super::boxsel::showing(b, &|l| self.can_pick(l), self.pn.show.single);
        let items: Vec<Sel> = self.session.selection.iter().filter(|s| !matches!(s, Sel::Board { board, id } if *board == index && !there.contains(id))).copied().collect();
        if items.len() < self.session.selection.len() {
            let _ = self.session.run("edit.select", json!({"items": items}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::panels::SingleStyle;
    use super::super::tools::Click;
    use super::super::DocKind;
    use super::*;
    use coppercraft_model::geom::pt;

    const MM: i64 = 1_000_000;

    /// A top track and a bottom track crossing at (10, 10), a via at (14, 10), R1 (surface mount, on
    /// top) at (20, 10) and J1 (through pads) at (30, 10): the shell and their ids in that order.
    fn shell() -> (Shell, [u64; 5]) {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let mut track = |layer: u8, a: [i64; 2], b: [i64; 2]| s.session.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [a, b], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
        let top = track(0, [8 * MM, 10 * MM], [12 * MM, 10 * MM]);
        let bottom = track(1, [10 * MM, 8 * MM], [10 * MM, 12 * MM]);
        s.session.run("pcb.place.via", json!({"board": 0, "at": [14 * MM, 10 * MM], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [20 * MM, 10 * MM], "designator": "R1"})).unwrap();
        s.session.run("pcb.place.footprint", json!({"board": 0, "part": "HDR-1x04-2.54", "at": [30 * MM, 10 * MM], "designator": "J1"})).unwrap();
        s.session.selection.clear();
        let b = &s.session.project.boards[0];
        let (via, r1, j1) = (b.items.last().unwrap().id.0, b.components[0].id.0, b.components[1].id.0);
        (s, [top, bottom, via, r1, j1])
    }

    fn on(s: &mut Shell, l: Layer) {
        s.active_layer = s.layers.iter().position(|x| x.id == l).unwrap();
    }

    fn selected(s: &Shell) -> Vec<u64> {
        let mut ids: Vec<u64> = s.session.selection.iter().filter_map(|x| if let Sel::Board { id, .. } = x { Some(*id) } else { None }).collect();
        ids.sort_unstable();
        ids
    }

    fn styles(check: impl Fn(&mut Shell, [u64; 5], SingleStyle)) {
        for style in [SingleStyle::Hide, SingleStyle::GrayScale, SingleStyle::Monochrome] {
            let (mut s, ids) = shell();
            (s.pn.show.single, s.pn.show.single_style) = (true, style);
            check(&mut s, ids, style);
        }
    }

    #[test]
    fn shift_s_goes_through_the_single_layer_modes_and_back_to_all_layers() {
        use super::super::panels::SINGLE_MODES;
        let (mut s, _) = shell();
        let seen: Vec<_> = (0..4)
            .map(|_| {
                s.dispatch("pcb.view.single_layer_mode");
                let show = &s.pn.show;
                assert!(s.messages.last().unwrap().ends_with(SINGLE_MODES[show.single_mode()]), "{:?}", s.messages.last());
                (show.single, show.single_style, show.single_mode())
            })
            .collect();
        assert_eq!(seen, [(true, SingleStyle::Hide, 1), (true, SingleStyle::GrayScale, 2), (true, SingleStyle::Monochrome, 3), (false, SingleStyle::Hide, 0)]);
    }

    #[test]
    fn connection_lines_may_end_on_grey_copper_but_not_on_hidden_copper() {
        styles(|s, _, style| {
            on(s, Layer::Copper(0));
            let want: &[Layer] = if style == SingleStyle::Hide { &[Layer::Copper(1)] } else { &[] };
            assert_eq!(super::undrawn(&s.layers, s.active_layer, &s.pn.show), want, "{style:?}");
        });
    }

    #[test]
    fn a_box_in_single_layer_mode_takes_only_the_shown_layer() {
        styles(|s, [top, bottom, via, r1, j1], style| {
            let all = (pt(5 * MM, -5 * MM), pt(50 * MM, 30 * MM));
            for (layer, want) in [(Layer::Copper(0), [top, via, r1, j1].to_vec()), (Layer::Copper(1), [bottom, via, j1].to_vec())] {
                on(s, layer);
                for (a, b) in [all, (all.1, all.0)] {
                    s.session.selection.clear();
                    s.drag_begin(a, 0);
                    s.drag_end(b);
                    assert_eq!(selected(s), want, "{style:?} {layer:?}");
                    // No text on an overlay came along.
                    assert_eq!(s.session.selection.len(), want.len(), "{style:?} {layer:?}");
                }
            }
        });
    }

    #[test]
    fn select_all_in_single_layer_mode_takes_only_the_shown_layer() {
        styles(|s, [_, bottom, via, _, j1], style| {
            on(s, Layer::Copper(1));
            s.dispatch("edit.select.all");
            assert_eq!(selected(s), [bottom, via, j1], "{style:?}");
        });
        let (mut s, ids) = shell();
        s.dispatch("edit.select.all");
        assert_eq!(selected(&s), ids, "with every layer shown it takes everything");
    }

    #[test]
    fn clicks_tab_and_hover_in_single_layer_mode_take_only_the_shown_layer() {
        let cross = pt(10 * MM, 10 * MM);
        styles(|s, [top, bottom, via, r1, _], style| {
            let picks = |s: &Shell, q: Point| s.picks_at(q, 50_000);
            for (layer, want) in [(Layer::Copper(0), top), (Layer::Copper(1), bottom)] {
                on(s, layer);
                let want = Sel::Board { board: 0, id: want };
                assert_eq!(picks(s, cross), [want], "{style:?}");
                // The second click in the spot stays on it.
                for _ in 0..2 {
                    s.tool_click(cross, Click::Left, 50_000);
                    assert_eq!(s.session.selection, [want], "{style:?}");
                }
                assert_eq!(picks(s, pt(14 * MM, 10 * MM)), [Sel::Board { board: 0, id: via }], "{style:?}");
            }
            let r1_there = |s: &Shell, q| picks(s, q).iter().any(|p| matches!(p, Sel::Board { id, .. } | Sel::Part { id, .. } if *id == r1));
            assert!(!r1_there(s, pt(20 * MM, 10 * MM)), "{style:?}: a part on the other side is not there");
            on(s, Layer::Copper(0));
            let pad = crate::view::pads(&s.session.project.boards[0], &|id| id.0 == r1, &|_| true)[0].0;
            assert!(r1_there(s, pad), "{style:?}: a part is taken by its pads");
            assert!(!r1_there(s, pt(20 * MM, 10 * MM)), "{style:?}: not by its body, which is not on the layer");
        });
        let (mut s, [top, bottom, ..]) = shell();
        for (layer, want) in [(Layer::Copper(0), top), (Layer::Copper(1), bottom)] {
            on(&mut s, layer);
            assert_eq!(s.picks_at(cross, 50_000), [Sel::Board { board: 0, id: want }], "the selected layer is painted over the other, which is not there");
        }
    }

    #[test]
    fn a_pour_covers_when_it_is_drawn_whatever_the_selection_filter_lets_through() {
        let (mut s, [_, bottom, ..]) = shell();
        on(&mut s, Layer::Copper(0));
        let at = pt(10 * MM, 9 * MM);
        let outline = [(-3, -3), (3, -3), (3, 3), (-3, 3)].map(|(x, y)| at + pt(x * MM, y * MM)).to_vec();
        let kind = coppercraft_model::pcb::Kind::Pour(coppercraft_model::pcb::Pour {
            name: "GND".into(), layer: Layer::Copper(0), outline: outline.clone(), net: None, order: 0,
            remove_islands: false, settings: Default::default(),
            fill: vec![coppercraft_model::geom::Polygon { outline: outline.clone(), holes: vec![] }].into(), poured: 0,
        });
        let slot = crate::view::object_kind(&kind);
        s.session.project.boards[0].items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9001), origin: None, net: None, kind }.into());
        s.session.edits += 1;
        // Hidden in Layers and Display, the pour is not seen and cannot hide the bottom track.
        s.pn.show.kinds[slot] = false;
        assert_eq!(s.picks_at(at, 50_000), [Sel::Board { board: 0, id: bottom }], "hidden kind");
        // Shown, but left out by the Selection Filter, it is still drawn over the track.
        s.pn.show.kinds[slot] = true;
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                super::super::board_props::ONLY.set(None);
            }
        }
        let _restore = Restore;
        let polygons = super::super::board_props::OBJECTS.iter().position(|o| *o == "Polygons").unwrap() as u16;
        super::super::board_props::ONLY.set(Some(super::super::board_props::ALL & !(1 << polygons)));
        assert_eq!(s.picks_at(at, 50_000), [], "filtered kind");
    }

    #[test]
    fn snapping_in_single_layer_mode_ignores_the_other_layers() {
        styles(|s, [_, _, _, r1, _], style| {
            // The end of the top track, a little off the grid point.
            let (end, off) = (pt(8 * MM, 10 * MM), pt(8 * MM + 90_000, 10 * MM + 90_000));
            let pad = crate::view::pads(&s.session.project.boards[0], &|id| id.0 == r1, &|_| true)[0].0;
            on(s, Layer::Copper(0));
            assert!(s.board_snap(off, 0).0 == end && s.board_snap(off, 0).1.is_some() && s.board_snap(pad, 0).1.is_some(), "{style:?}");
            assert!(s.measure_snap(off, 0).1.is_some());
            on(s, Layer::Copper(1));
            assert!(s.board_snap(off, 0).1.is_none() && s.board_snap(pad, 0).1.is_none(), "{style:?}");
            assert!(s.measure_snap(off, 0).1.is_none(), "{style:?}");
            assert!(s.board_snap(pt(14 * MM + 90_000, 10 * MM), 0).1.is_some(), "{style:?}: vias are on every layer");
        });
    }
}
