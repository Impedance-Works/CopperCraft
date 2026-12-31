//! Port cross references: beside each port of a sheet that shows them, the sheets and zones where
//! its signal continues, like `[Power 3B]`. They are worked out from the design whenever a sheet is
//! drawn or printed, so they follow renamed sheets and moved ports; the sheet stores only whether
//! it shows them (Reports > Port Cross Reference > Add to Sheet / Remove From Sheet).

use crate::spelling::same;
use coppercraft_model::geom::{Point, mil, pt};
use coppercraft_model::sch::{Justify, Kind};
use coppercraft_model::{Id, Project};

/// One port's cross reference: the text and where it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct PortXref {
    pub port: Id,
    pub text: String,
    pub at: Point,
    pub justify: Justify,
}

/// `[Sheet 2B, ...]` for every other place a port named `name` on sheet `i` reaches: ports of that
/// name on other sheets, and entries of that name on the symbols that stand for sheet `i`.
pub fn label(project: &Project, i: usize, name: &str) -> Option<String> {
    let mut refs = vec![];
    for (k, sh) in project.sheets.iter().enumerate() {
        for it in &sh.items {
            let at = match &it.kind {
                Kind::Port(p) if k != i && same(&p.name, name) => p.at,
                Kind::SheetSymbol(ss) if crate::child_sheet(project, ss) == Some(i) && ss.entries.iter().any(|e| same(crate::channels::port_name(&e.name), name)) => ss.at,
                _ => continue,
            };
            let r = match coppercraft_model::frame::zone_at(project, k, at) {
                Some(z) => format!("{} {z}", sh.name),
                None => sh.name.clone(),
            };
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
    }
    (!refs.is_empty()).then(|| format!("[{}]", refs.join(", ")))
}

/// The cross references to draw on sheet `i`: none unless it shows them. Each goes beside the
/// port's end that no wire meets, 50 mil out.
pub fn port_xrefs(project: &Project, i: usize) -> Vec<PortXref> {
    let Some(sh) = project.sheets.get(i).filter(|s| s.port_xrefs) else { return vec![] };
    let wired: Vec<Point> = sh.items.iter().filter_map(|it| if let Kind::Wire { points, .. } = &it.kind { Some([points.first().copied(), points.last().copied()]) } else { None }).flatten().flatten().collect();
    let gap = mil(50.0);
    sh.items
        .iter()
        .filter_map(|it| {
            let Kind::Port(p) = &it.kind else { return None };
            let text = label(project, i, &p.name)?;
            let (at, justify) = if p.vertical {
                let top = pt(p.at.x, p.at.y + p.width);
                if wired.contains(&top) { (pt(p.at.x, p.at.y - gap), Justify::TopCentre) } else { (pt(p.at.x, top.y + gap), Justify::BottomCentre) }
            } else if wired.contains(&pt(p.at.x + p.width, p.at.y)) {
                (pt(p.at.x - gap, p.at.y), Justify::MiddleRight)
            } else {
                (pt(p.at.x + p.width + gap, p.at.y), Justify::MiddleLeft)
            };
            Some(PortXref { port: it.id, text, at, justify })
        })
        .collect()
}
