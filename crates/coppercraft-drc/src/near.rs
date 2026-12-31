//! The checks for a few free items only.

use super::*;

/// What [`check`] finds about the free board items `ids`, looking only at copper, keepouts and
/// the board edge near them. For teardrops, whose other checks cannot name them.
pub fn check_near(board: &Board, ids: &HashSet<Id>) -> Vec<Violation> {
    if ids.is_empty() {
        return vec![];
    }
    let mut rules = effective_rules(board);
    for r in rules.iter_mut().filter(|r| silent(r) && r.kind() != RuleKind::DiffPairsRouting) {
        r.set_enabled(false);
    }
    let mut cx = Ctx::flatten(board, &rules);
    cx.pairs_near(ids);
    cx.edges_some(board, Some(ids));
    cx.keepouts_some(board, Some(ids));
    cx.out.retain(|v| v.items.iter().any(|r| matches!(r, ItemRef::Item(id) if ids.contains(id))));
    cx.out
}

impl Ctx<'_> {
    /// [`Ctx::pairs`]'s clearances and shorts, only for the free items `ids` and what lies near
    /// them. The same violations as the full sweep, for those items.
    fn pairs_near(&mut self, ids: &HashSet<Id>) {
        let clearances = Clearances::of(self.rules);
        let margin = clearances.reach().max(TOUCH as Coord);
        let tie_nets = self.tie_nets();
        let near = self.near(|_| true);
        let list: Vec<usize> = self.objs.iter().enumerate().filter(|(_, o)| matches!(&o.key, ItemRef::Item(id) if ids.contains(id))).map(|(i, _)| i).collect();
        let changed: HashSet<usize> = list.iter().copied().collect();
        if changed.is_empty() {
            return;
        }
        let mut closest = Nearest::default();
        let mut opened: HashMap<usize, HashSet<(usize, usize)>> = HashMap::new();
        for (done, &i) in list.iter().enumerate() {
            if done.is_multiple_of(32) {
                let _ = coppercraft_model::progress::report("Checking clearances", done, list.len());
            }
            let o = &self.objs[i];
            for j in near.at(o.layer, o.geo.bbox.inflate(margin)) {
                if j == i || changed.contains(&j) && j < i {
                    continue;
                }
                let (a, b) = if (self.objs[i].geo.bbox.min.x, i) < (self.objs[j].geo.bbox.min.x, j) { (i, j) } else { (j, i) };
                let same_net = self.infos[self.objs[a].info].net.is_some() && self.infos[self.objs[a].info].net == self.infos[self.objs[b].info].net;
                let none: HashSet<(usize, usize)> = HashSet::new();
                let opened: &HashSet<(usize, usize)> = if same_net {
                    let layer = self.objs[a].layer;
                    let set: &HashSet<(usize, usize)> = opened.entry(layer).or_insert_with(|| {
                        let mut idx: Vec<usize> = (0..self.objs.len()).filter(|&k| self.objs[k].layer == layer).collect();
                        idx.sort_by_key(|&k| self.objs[k].geo.bbox.min.x);
                        self.opened(&idx)
                    });
                    set
                } else {
                    &none
                };
                let Some((d, v)) = self.pair_fault(&clearances, &tie_nets, opened, margin, a, b) else { continue };
                closest.add(d, v);
            }
        }
        self.out.extend(closest.found);
    }
}
