//! Which of the board's rules hold for a pour and each piece of copper near it.

use super::*;
use coppercraft_model::pcb::NetId;
use coppercraft_model::rules::Clearances;
use coppercraft_shapes::{Info, Nets};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The board with its rules looked up once for every pour, on every thread.
pub(crate) struct Book<'a> {
    pub board: &'a Board,
    pub copper: Copper,
    /// The polygon connect rules, best priority first.
    pub connect: Vec<&'a Rule>,
    /// The board outline clearance rules, best priority first.
    edge: Vec<&'a Rule>,
    clear: Clearances<'a>,
    /// The gap of the rule for the whole board, which [`Settings::clearance`] stands for.
    wide: Coord,
    nets: OnceLock<Nets>,
    ranks: OnceLock<Vec<Option<usize>>>,
    edges: Mutex<HashMap<Coord, Arc<Edges>>>,
    areas: Mutex<HashMap<(Coord, Coord), Arc<Shapes>>>,
}

/// The board's outline and cutouts as closed loops.
pub(crate) struct Edges {
    pub outline: Vec<Vec<Point>>,
    pub cutouts: Vec<Vec<Point>>,
}

/// What `of` holds for `key`, or else `make` gives. Nothing waits for another thread's `make`: that may
/// itself hand work to the threads that would wait.
fn kept<K: std::hash::Hash + Eq, V>(of: &Mutex<HashMap<K, Arc<V>>>, key: K, make: impl FnOnce() -> V) -> Arc<V> {
    let open = || of.lock().unwrap_or_else(PoisonError::into_inner);
    let found = open().get(&key).cloned();
    found.unwrap_or_else(|| { let new = Arc::new(make()); open().entry(key).or_insert(new).clone() })
}

impl<'a> Book<'a> {
    pub fn of(board: &'a Board) -> Book<'a> {
        Book {
            board,
            copper: Copper::of(board),
            connect: of_kind(&board.rules, &RuleKind::PolygonConnect),
            edge: of_kind(&board.rules, &RuleKind::BoardOutlineClearance),
            clear: Clearances::of(&board.rules),
            wide: Settings::from_board(board).clearance,
            nets: OnceLock::new(),
            ranks: OnceLock::new(),
            edges: Mutex::default(),
            areas: Mutex::default(),
        }
    }

    pub fn edges(&self, tol: Coord) -> Arc<Edges> {
        kept(&self.edges, tol, || Edges { outline: super::loops(&self.board.outline, tol), cutouts: super::cutouts(self.board, tol) })
    }

    /// The board less its cutouts, shrunk by the edge clearance `edge`.
    pub fn area(&self, edge: Coord, tol: Coord) -> Arc<Shapes> {
        kept(&self.areas, (edge, tol), || super::board_area(&self.edges(tol), edge, tol))
    }

    /// Each item's place in the pour order, worked out once.
    fn ranks(&self) -> &[Option<usize>] {
        self.ranks.get_or_init(|| {
            let mut ranks = vec![None; self.board.items.len()];
            for (n, i) in order::sequence(self.board).into_iter().enumerate() {
                ranks[i] = Some(n);
            }
            ranks
        })
    }

    /// The place in the pour order of the pour at item index `idx`. None for anything else.
    pub fn rank(&self, idx: usize) -> Option<usize> {
        self.ranks()[idx]
    }

    /// The ids of the board's pours in pour order, from the ranks worked out for [`Self::rank`].
    pub fn ordered_ids(&self) -> Vec<Id> {
        let mut order: Vec<(usize, Id)> = self.ranks().iter().enumerate().filter_map(|(i, r)| Some(((*r)?, self.board.items[i].id))).collect();
        order.sort_unstable_by_key(|x| x.0);
        order.into_iter().map(|x| x.1).collect()
    }

    /// The object a piece of copper came from, and its part.
    pub fn source(&self, c: &Cu) -> Option<(&'a Item, Option<&'a Component>)> {
        match (c.footprint_item, c.item) {
            (Some((part, item)), _) => {
                let part = &*self.board.components[part];
                Some((&part.footprint.items[item], Some(part)))
            }
            (_, Some(item)) => Some((&*self.board.items[item], None)),
            _ => None,
        }
    }

    /// What `c`, which came from `item`, has in common with all that rules treat as they do it.
    pub fn alike(&self, c: &Cu, item: &Item) -> Alike {
        let (kind, own) = match &item.kind {
            // Two through vias with holes of one size are alike; a pad has its name, a pour its own too.
            Kind::Via(v) => (0, v.hole * 2 + i64::from(coppercraft_model::copper::through(&self.copper.0, v))),
            Kind::Pad(_) => (1, c.footprint_item.map_or(c.item, |f| Some(f.1)).map_or(0, |i| i as i64)),
            Kind::Pour(_) => (2, c.item.map_or(0, |i| i as i64)),
            Kind::Track { layer, .. } => (3, i64::from(*layer == Layer::KeepOut)),
            Kind::Arc { layer, .. } => (4, i64::from(*layer == Layer::KeepOut)),
            Kind::Fill { layer, .. } => (5, i64::from(*layer == Layer::KeepOut)),
            Kind::Region { .. } => (6, i64::from(c.role == Role::KeepOut)),
            Kind::Text(_) => (7, 0),
            Kind::Dimension(_) => (8, 0),
        };
        (kind * 2 + u8::from(matches!(c.role, Role::Hole(_))), c.net, c.footprint_item.map(|f| f.0), own)
    }

    fn describe(&self, item: &Item, part: Option<&Component>) -> Info {
        Info::item(self.board, self.nets.get_or_init(|| Nets::of(self.board)), &self.copper, item, part)
    }

    /// The object a piece of copper came from, as rules see it.
    pub fn info(&self, c: &Cu) -> Option<Info> {
        self.source(c).map(|(item, part)| self.describe(item, part))
    }

    /// The gap the pour at item index `idx` keeps to the board edge and cutouts: the pour's own
    /// when set; else the best priority BoardOutlineClearance rule that applies to it, `base` when
    /// the board has no such rule, or zero when none applies to the pour.
    pub fn edge_clearance(&self, idx: usize, base: &Settings) -> Coord {
        let item = &self.board.items[idx];
        let Kind::Pour(p) = &item.kind else { return base.edge_clearance };
        if p.settings.edge_clearance.is_some() || self.edge.is_empty() {
            return base.edge_clearance;
        }
        let pour = self.describe(item, None);
        let gap = self.edge.iter().copied().find(|r| r.applies(&pour, None)).and_then(|r| r.length("GAP")).map_or(0, |l| l.0);
        // Rule lengths are Altium's ten-thousandths of a mil, so 0.3 mm can read back as 11.811 mil,
        // 1 nm off: gaps that print the same as the base are the same gap, so saved pours stay current.
        if coppercraft_model::rules::format_length(gap) == coppercraft_model::rules::format_length(base.edge_clearance) { base.edge_clearance } else { gap }
    }

    /// The gaps the pour at item index `idx` keeps, where the board-level settings are `base`.
    pub fn gaps(&self, idx: usize, base: &Settings) -> Gaps<'_, 'a> {
        let item = &*self.board.items[idx];
        let own = if let Kind::Pour(p) = &item.kind { p.settings.clearance } else { None };
        let mut gaps = Gaps { book: self, facing: None, wide: base.clearance, own, known: RefCell::default() };
        if !self.clear.is_empty() && self.clear.uniform().is_none() {
            let pour = self.describe(item, None);
            gaps.facing = Some((self.clear.facing(&pour), pour));
        }
        gaps
    }
}

/// Objects no scope tells apart: their kind, net, part, and hole, keep-out or own identity.
pub(crate) type Alike = (u8, Option<NetId>, Option<usize>, i64);

/// The gap one pour keeps to each piece of copper that is not its own.
pub(crate) struct Gaps<'b, 'a> {
    pub book: &'b Book<'a>,
    /// The clearance rules that can cover the pour, and the pour as they see it. None when one gap
    /// holds for the whole board.
    facing: Option<(Clearances<'a>, Info)>,
    wide: Coord,
    /// The pour's own clearance: it widens what the rules ask, and stands alone without a rule.
    own: Option<Coord>,
    known: RefCell<Table<Alike, Coord>>,
}

impl Gaps<'_, '_> {
    /// The largest gap the pour can keep to anything.
    pub fn reach(&self) -> Coord {
        self.facing.as_ref().map_or(0, |f| f.0.reach()).max(self.wide).max(self.own.unwrap_or(0))
    }

    pub fn to(&self, c: &Cu) -> Coord {
        let Some((item, part)) = self.facing.as_ref().and_then(|_| self.book.source(c)) else { return self.with(None) };
        let hole = matches!(c.role, Role::Hole(_));
        *self.known.borrow_mut().entry(self.book.alike(c, item)).or_insert_with(|| self.ask(item, part, hole))
    }

    /// The gap to the other pour at item index `idx`.
    pub fn to_pour(&self, idx: usize) -> Coord {
        self.ask(&self.book.board.items[idx], None, false)
    }

    fn ask(&self, item: &Item, part: Option<&Component>, hole: bool) -> Coord {
        self.with(self.facing.as_ref().and_then(|(rules, pour)| rules.at_least(pour, &self.book.describe(item, part), hole)))
    }

    /// The gap when the scoped rules give `rule`, or say nothing.
    fn with(&self, rule: Option<Coord>) -> Coord {
        let wide = self.book.wide;
        let rule = if self.facing.is_some() { rule } else { (!self.book.clear.is_empty()).then_some(wide) };
        let Some(gap) = rule else { return self.own.unwrap_or(self.wide) };
        (if gap == wide { self.wide } else { gap }).max(self.own.unwrap_or(0))
    }
}
