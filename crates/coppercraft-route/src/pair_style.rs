//! The settings of a steered pair, each of which holds from where it is changed: what was laid
//! before keeps its width, gap, corners and vias. See [`crate::live_pair`].

use crate::live_pair::InteractivePair;
use crate::{Corner, InteractiveRoute, Mode, Pair};
use coppercraft_drc::Info;
use coppercraft_geom::{Coord, mm};
use coppercraft_model::pcb::NetId;
use coppercraft_model::rules::{ObjectKind, RuleKind, applicable};

/// The least copper around a hole when no rule says so.
const RING: Coord = 50_000;

/// The via a pair starts with when none is asked for.
pub(crate) fn first_via(r: &InteractiveRoute, pair: &Pair) -> (Coord, Coord) {
    r.ix.world.preferred_via(&r.ix.world.info(&r.board, ObjectKind::Via, Some(pair.pos), None, None)).unwrap_or((mm(0.6), mm(0.3)))
}

impl InteractivePair {
    pub fn set_mode(&mut self, m: Mode) {
        self.opts.mode = m;
    }
    pub fn set_corner(&mut self, c: Corner) {
        self.opts.corner = c;
        self.r.opts.corner = c;
        self.restyle();
    }
    /// The diameter and hole of the vias from here on; None takes the rules'.
    pub fn set_via(&mut self, via: Option<(Coord, Coord)>) {
        self.opts.via = via;
        self.via = via.unwrap_or_else(|| first_via(&self.r, &self.pair));
        self.via_infos = [self.pair.pos, self.pair.neg].map(|net| self.via_info(Some(net), self.via.1));
    }

    /// The smallest via the rules allow, with the hole of the usual one where that leaves it its ring.
    /// None when that is no smaller, or a size was asked for.
    pub(crate) fn least_via(&self) -> Option<(Coord, Coord)> {
        let [(least, hole), ..] = self.via_limits();
        let ring = applicable(&self.r.ix.world.rules, &RuleKind::MinimumAnnularRing, &self.via_infos[0], None).and_then(|r| r.length("MINIMUMRING")).map_or(RING, |l| l.0.max(RING));
        let size = |hole: Coord| least.map(|d| (d.max(hole + 2 * ring), hole));
        let small = [Some(self.via.1), hole.filter(|h| *h > 0 && *h < self.via.1)].into_iter().flatten().filter_map(size).min_by_key(|v| v.0)?;
        (self.opts.via.is_none() && small.0 < self.via.0).then_some(small)
    }
    pub fn set_via_spacing(&mut self, d: Option<Coord>) {
        self.opts.via_spacing = d;
    }
    pub fn set_ground_vias(&mut self, on: bool) {
        self.opts.ground_vias = on;
    }
    pub fn set_gather(&mut self, d: Option<Coord>) {
        self.opts.gather = d;
    }
    pub fn set_arc_radius(&mut self, r: Option<Coord>) {
        self.opts.arc_radius = r;
        self.restyle();
    }
    /// The width and gap from here on; None takes the rules' on each layer.
    pub fn set_size(&mut self, width: Option<Coord>, gap: Option<Coord>) -> Result<(), String> {
        self.allows(gap)?;
        (self.opts.width, self.opts.gap) = (width, gap);
        self.restyle();
        Ok(())
    }

    /// Refuse a gap the rules do not let the two tracks have here.
    pub(crate) fn allows(&self, gap: Option<Coord>) -> Result<(), String> {
        let least = self.min_gap(self.st.run.layer);
        match gap.filter(|g| *g < least) {
            Some(g) => Err(format!("a gap of {}mm is below the {}mm clearance between the two nets of {} (use a wider gap, or change the clearance rule)", g as f64 / 1e6, least as f64 / 1e6, self.pair.name)),
            None => Ok(()),
        }
    }

    /// The width, gap and arc radius a run on `layer` starts with now.
    pub(crate) fn wanted(&self, layer: usize) -> (Coord, Coord, Option<Coord>) {
        let (width, gap) = self.sizes(layer);
        (width, gap, self.opts.corner.arcs().then(|| self.opts.arc_radius.unwrap_or(4 * width)))
    }

    /// Carry on with the sizes and corners asked for now, in a new run when this one has others.
    pub(crate) fn restyle(&mut self) {
        let run = &self.st.run;
        let (width, gap, round) = self.wanted(run.layer);
        if self.st.done || (width, gap, round) == (run.width, run.gap, run.round) {
            return;
        }
        let layer = run.layer;
        if run.centre.is_empty() {
            self.open(layer, run.ends);
        } else if (width, gap) == (run.width, run.gap) && run.centre.len() <= 2 {
            // No corner yet that it could change.
            self.st.run.round = round;
            self.settle();
        } else if let Some(ends) = self.run_ends(run) {
            self.st.runs.push(self.st.run.clone());
            self.open(layer, ends);
        }
    }

    /// What the rules see of a via of `net` with a hole of this size.
    pub(crate) fn via_info(&self, net: Option<NetId>, hole: Coord) -> Info {
        self.r.ix.world.info(&self.r.board, ObjectKind::Via, net, None, Some(hole))
    }
}
