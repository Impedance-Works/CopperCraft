//! Calibrates the schematic symbol transform against KiCad: every rotation and mirror of an
//! asymmetric symbol must leave its pins exactly where the model's placement puts them.

mod common;
use coppercraft_model::geom::{Placement, mm, pt};
use coppercraft_model::sch::{Kind, Sheet};
use coppercraft_model::{Id, Project};
use common::*;

#[test]
fn symbol_orientation_matches_the_model() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("symbol_orientation_matches_the_model", "kicad-cli");
        return;
    };
    let mut sym = resistor_symbol();
    sym.pins.push(pin("3", pt(mm(2.54), mm(2.54)), 90.0));
    let mut items = vec![];
    let mut id = 1;
    let mut expect = vec![];
    for (k, (rot, mirror)) in [0.0, 90.0, 180.0, 270.0].into_iter().flat_map(|r| [(r, false), (r, true)]).enumerate() {
        let at = pt(mm(60.0 + 50.0 * (k % 4) as f64), mm(60.0 + 50.0 * (k / 4) as f64));
        let pl = Placement { at, rotation: rot, mirror };
        let mut c = resistor(&format!("R{}", k + 1), "1k", at, &format!("u{k}"));
        c.symbol = sym.clone();
        c.placement = pl;
        c.lib_ref = "ASYM".into();
        items.push(item(id, Kind::Component(c)));
        id += 1;
        for p in &sym.pins {
            let w = pl.apply(p.hot());
            let name = format!("P{}_{}", k + 1, p.number);
            items.push(label(id, w, &name));
            id += 1;
            expect.push((name, format!("R{}", k + 1), p.number.clone()));
        }
    }
    let mut project = Project::new("orient");
    project.sheets.push(Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: items.into_iter().map(Into::into).collect::<Vec<_>>(), params: vec![], template: String::new(), ..Default::default() }.into());
    let dir = temp_dir("orient");
    let files = coppercraft_kicad::write_project(&project, &dir, "orient").unwrap();
    let nets = netlist(&cli, &files.root_sheet, &dir.join("n.net"));
    let mut bad = vec![];
    for (name, r, p) in &expect {
        let found = nets.iter().find(|(n, _)| n.ends_with(name.as_str()));
        match found {
            Some((_, nodes)) if nodes.contains(&(r.clone(), p.clone())) => {}
            other => bad.push(format!("{name}: want {r}.{p}, got {:?}", other.map(|o| &o.1))),
        }
    }
    assert!(bad.is_empty(), "orientation mismatches:\n{}", bad.join("\n"));
}
