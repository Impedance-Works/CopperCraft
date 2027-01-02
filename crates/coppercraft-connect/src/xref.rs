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
                Kind::SheetSymbol(ss) if crate::child_sheet(project, ss) == Some(i) => {
                    let Some(e) = ss.entries.iter().find(|e| same(crate::channels::port_name(&e.name), name)) else { continue };
                    crate::entry_point(ss, e)
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::mm;
    use coppercraft_model::sch::{Item, Port, Sheet, SheetEntry, SheetSymbol, Side};

    fn sheet(name: &str) -> Sheet {
        Sheet { name: name.into(), file: format!("{name}.SchDoc"), size: pt(279_400_000, 215_900_000), ..Default::default() }
    }

    fn add(s: &mut Sheet, kind: Kind) -> Id {
        let id = Id(s.items.len() as u64 + 1);
        s.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
        id
    }

    #[test]
    fn a_sheet_symbol_reference_uses_the_entry_zone() {
        let mut top = sheet("Top");
        let ss = SheetSymbol {
            at: pt(mm(20.0), mm(180.0)),
            size: pt(mm(200.0), mm(100.0)),
            name: "Child".into(),
            file: "Child.SchDoc".into(),
            entries: vec![SheetEntry { name: "SIG".into(), side: Side::Right, offset: mm(20.0), ..Default::default() }],
            ..Default::default()
        };
        let entry = crate::entry_point(&ss, &ss.entries[0]);
        add(&mut top, Kind::SheetSymbol(ss));
        let mut child = sheet("Child");
        add(&mut child, Kind::Port(Port { name: "SIG".into(), ..Default::default() }));
        let mut p = Project::new("t");
        p.sheets = vec![top.into(), child.into()];
        let symbol_zone = coppercraft_model::frame::zone_at(&p, 0, pt(mm(20.0), mm(180.0)));
        let entry_zone = coppercraft_model::frame::zone_at(&p, 0, entry);
        assert!(symbol_zone.is_some() && entry_zone.is_some() && symbol_zone != entry_zone, "{symbol_zone:?} {entry_zone:?}");
        assert_eq!(label(&p, 1, "SIG"), Some(format!("[Top {}]", entry_zone.unwrap())));
    }
}
