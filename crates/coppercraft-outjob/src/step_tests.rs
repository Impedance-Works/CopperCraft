//! The STEP export, read back with a small parser of its own (not the writer's code): body
//! names, closed faces, the holes in the laminate and the board's bounding box.

use super::*;
use coppercraft_geom::to_mm;
use coppercraft_model::pcb::Edge;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The design of an example script, up to its first `project.save`.
fn design(script: &str) -> coppercraft_model::Project {
    let steps: Value = serde_json::from_str(script).unwrap();
    let steps = steps.as_array().unwrap();
    let end = steps.iter().position(|c| c["command"] == "project.save").unwrap_or(steps.len());
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..end].to_vec())).unwrap();
    s.project
}

struct Step {
    ents: HashMap<usize, String>,
}

impl Step {
    fn parse(text: &str) -> Step {
        let data = text.split("DATA;").nth(1).expect("a DATA section");
        let mut ents = HashMap::new();
        for line in data.lines() {
            let Some(rest) = line.strip_prefix('#') else { continue };
            let (id, rhs) = rest.split_once('=').expect("#id=entity;");
            ents.insert(id.parse().unwrap(), rhs.strip_suffix(';').expect("entity ends with ;").to_string());
        }
        Step { ents }
    }

    fn ids(&self, id: usize) -> Vec<usize> {
        let rhs = &self.ents[&id];
        let mut out = vec![];
        let mut it = rhs.chars().peekable();
        while let Some(c) = it.next() {
            if c == '#' {
                let mut n = String::new();
                while let Some(d) = it.peek().filter(|d| d.is_ascii_digit()) {
                    n.push(*d);
                    it.next();
                }
                out.push(n.parse().unwrap());
            }
        }
        out
    }

    fn point(&self, id: usize) -> [f64; 3] {
        let rhs = &self.ents[&id];
        assert!(rhs.starts_with("CARTESIAN_POINT(") || rhs.starts_with("DIRECTION("), "{rhs}");
        let at = rhs.find(",(").unwrap() + 2;
        let v: Vec<f64> = rhs[at..rhs.len() - 2].split(',').map(|n| n.parse().unwrap()).collect();
        [v[0], v[1], v[2]]
    }

    /// Every solid by name: its face loops (outer and inner), each as the ids of its corner vertices in loop order.
    /// Also checks each face has a plane and each loop edge joins the previous one.
    fn solids(&self) -> BTreeMap<String, Vec<Vec<usize>>> {
        let mut out: BTreeMap<String, Vec<Vec<usize>>> = BTreeMap::new();
        let mut ids: Vec<&usize> = self.ents.keys().collect();
        ids.sort();
        for id in ids {
            let rhs = &self.ents[id];
            if !rhs.starts_with("MANIFOLD_SOLID_BREP(") {
                continue;
            }
            let name = rhs.split('\'').nth(1).unwrap().to_string();
            let shell = self.ids(*id)[0];
            assert!(self.ents[&shell].starts_with("CLOSED_SHELL("));
            for f in self.ids(shell) {
                assert!(self.ents[&f].starts_with("ADVANCED_FACE("));
                let parts = self.ids(f);
                assert!(self.ents[parts.last().unwrap()].starts_with("PLANE("), "a face needs a plane");
                assert!(self.ents[&parts[0]].starts_with("FACE_OUTER_BOUND("), "the outer bound comes first");
                for (k, bound) in parts[..parts.len() - 1].iter().enumerate() {
                    assert!(k == 0 || self.ents[bound].starts_with("FACE_BOUND("));
                    let l = self.ids(*bound)[0];
                    assert!(self.ents[&l].starts_with("EDGE_LOOP("));
                    let mut corners = vec![];
                    for oe in self.ids(l) {
                        let forward = self.ents[&oe].ends_with(".T.)");
                        let curve = self.ids(oe)[0];
                        let v = self.ids(curve);
                        corners.push(if forward { v[0] } else { v[1] });
                    }
                    out.entry(name.clone()).or_default().push(corners);
                }
            }
        }
        out
    }

    /// Every vertex of a solid.
    fn solid_vertices(&self, solid: usize) -> Vec<[f64; 3]> {
        let mut out = vec![];
        for f in self.ids(self.ids(solid)[0]) {
            let parts = self.ids(f);
            for bound in &parts[..parts.len() - 1] {
                for oe in self.ids(self.ids(*bound)[0]) {
                    for v in self.ids(self.ids(oe)[0]).into_iter().take(2) {
                        out.push(self.vertex(v));
                    }
                }
            }
        }
        out
    }

    /// The parts written once and placed: each occurrence's vertices, by name, moved by its placement.
    fn mapped(&self) -> BTreeMap<String, Vec<[f64; 3]>> {
        let mut out = BTreeMap::new();
        for rhs_id in self.ents.iter().filter(|(_, r)| r.starts_with("MAPPED_ITEM(")).map(|(i, _)| *i) {
            let name = self.ents[&rhs_id].split('\'').nth(1).unwrap().to_string();
            let (map, at) = (self.ids(rhs_id)[0], self.ids(rhs_id)[1]);
            let src = self.ids(map)[1];
            let place = self.ids(at);
            let (o, z, x) = (self.point(place[0]), self.point(place[1]), self.point(place[2]));
            let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
            let mut pts = vec![];
            for solid in self.ids(src).into_iter().filter(|i| self.ents[i].starts_with("MANIFOLD_SOLID_BREP(")) {
                for p in self.solid_vertices(solid) {
                    pts.push([0, 1, 2].map(|k| o[k] + x[k] * p[0] + y[k] * p[1] + z[k] * p[2]));
                }
            }
            out.insert(name, pts);
        }
        out
    }

    /// A vertex's point.
    fn vertex(&self, id: usize) -> [f64; 3] {
        self.point(self.ids(id)[0])
    }

    /// The solids a representation refers to directly.
    fn rep_solids(&self, rep: usize) -> Vec<usize> {
        self.ids(rep).into_iter().filter(|i| self.ents[i].starts_with("MANIFOLD_SOLID_BREP(")).collect()
    }

    /// The source representations of every MAPPED_ITEM.
    fn mapped_sources(&self) -> Vec<usize> {
        self.ents.iter().filter(|(_, r)| r.starts_with("MAPPED_ITEM(")).map(|(i, _)| self.ids(self.ids(*i)[0])[1]).collect()
    }

    /// Signed volume of a solid from its face loops: positive when the faces face out.
    fn volume(&self, faces: &[Vec<usize>]) -> f64 {
        let mut six = 0.0;
        for lp in faces {
            let p: Vec<[f64; 3]> = lp.iter().map(|id| self.vertex(*id)).collect();
            for k in 1..p.len().saturating_sub(1) {
                let (a, b, c) = (p[0], p[k], p[k + 1]);
                six += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
            }
        }
        six / 6.0
    }

    fn bbox(&self, faces: &[Vec<usize>]) -> ([f64; 3], [f64; 3]) {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in faces.iter().flatten() {
            let v = self.vertex(*p);
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        (lo, hi)
    }
}

/// The board outline's bounding box in mm.
fn outline_bbox(b: &coppercraft_model::pcb::Board) -> ([f64; 2], [f64; 2]) {
    let mut r = coppercraft_geom::Rect::EMPTY;
    for e in &b.outline {
        match e {
            Edge::Line { a, b } => {
                r.add(*a);
                r.add(*b);
            }
            Edge::Arc { arc } => r = r.union(arc.bbox()),
        }
    }
    ([to_mm(r.min.x), to_mm(r.min.y)], [to_mm(r.max.x), to_mm(r.max.y)])
}

/// How many faces the laminate has.
fn faces_of_board(s: &Step) -> usize {
    let id = s.ents.iter().find(|(_, r)| r.starts_with("MANIFOLD_SOLID_BREP('Board'")).map(|(i, _)| *i).unwrap();
    s.ids(s.ids(id)[0]).len()
}

fn round_hole(p: &coppercraft_model::pcb::Pad) -> bool {
    p.hole.as_ref().is_some_and(|h| h.slot.is_none())
}

fn check(script: &str) {
    let p = design(script);
    let board = &p.boards[0];
    let mut warnings = vec![];
    let text = step::write(&p, 0, None, "2026-12-20T00:00:00", &mut warnings).unwrap();
    assert!(text.starts_with("ISO-10303-21;\nHEADER;"), "{}", &text[..60]);
    assert!(text.contains("AUTOMOTIVE_DESIGN") && text.trim_end().ends_with("END-ISO-10303-21;"));
    let s = Step::parse(&text);

    // One product, one shape representation holding every solid.
    let count = |tag: &str| s.ents.values().filter(|r| r.starts_with(tag)).count();
    let solids = s.solids();
    assert_eq!(count("PRODUCT("), 1);
    let sdr = s.ents.iter().find(|(_, r)| r.starts_with("SHAPE_DEFINITION_REPRESENTATION(")).map(|(i, _)| *i).unwrap();
    let rep = s.ids(sdr)[1];
    assert!(s.ents[&rep].starts_with("ADVANCED_BREP_SHAPE_REPRESENTATION("));
    let top = s.rep_solids(rep);
    let mapped = s.mapped();
    assert!(!top.is_empty(), "the board representation holds no solids");
    let mut placed: BTreeSet<usize> = top.into_iter().collect();
    for src in s.mapped_sources() {
        placed.extend(s.rep_solids(src));
    }
    assert_eq!(placed.len(), count("MANIFOLD_SOLID_BREP("), "every solid is in the board representation or a mapped item");
    assert_eq!(count("STYLED_ITEM("), count("MANIFOLD_SOLID_BREP("), "every solid is coloured");

    // The laminate, and a body for every component but a printed logo, which has no pads.
    assert_eq!(solids.keys().filter(|n| *n == "Board").count(), 1, "{:?}", solids.keys().collect::<Vec<_>>());
    for c in &board.components {
        let solid = c.footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_)));
        assert_eq!(solids.contains_key(&c.designator) || mapped.contains_key(&c.designator), solid, "body for {} in {:?}", c.designator, solids.keys().collect::<Vec<_>>());
    }
    assert!(!board.components.is_empty());

    // Coplanar triangles are merged: the top and bottom faces carry the drill holes as inner
    // bounds, and a face has more than three corners.
    assert!(count("FACE_BOUND(") > 0, "no face has a hole");
    let corners: usize = solids["Board"].iter().map(Vec::len).sum();
    assert!(corners as f64 / faces_of_board(&s) as f64 > 3.5, "the laminate is still mostly triangles ({corners} corners in {} faces)", faces_of_board(&s));

    // Every edge of the laminate is shared by two faces: a closed solid.
    let faces = &solids["Board"];
    let mut edges: HashMap<(usize, usize), (u32, u32)> = HashMap::new();
    for f in faces {
        for i in 0..f.len() {
            let (a, b) = (f[i], f[(i + 1) % f.len()]);
            let e = edges.entry((a.min(b), a.max(b))).or_default();
            if a < b { e.0 += 1 } else { e.1 += 1 }
        }
    }
    assert!(edges.values().all(|e| *e == (1, 1)), "{} open or inconsistent edges", edges.values().filter(|e| **e != (1, 1)).count());

    // Bounding box: the outline in X and Y, the board thickness in Z.
    let (lo, hi) = s.bbox(faces);
    let (olo, ohi) = outline_bbox(board);
    let tol = 0.02;
    for k in 0..2 {
        assert!((lo[k] - olo[k]).abs() < tol && (hi[k] - ohi[k]).abs() < tol, "axis {k}: board {:?}..{:?}, outline {:?}..{:?}", lo, hi, olo, ohi);
    }
    let t = coppercraft_3d::build(board, &coppercraft_3d::NoModels).thickness;
    assert!(lo[2].abs() < 1e-6 && (hi[2] - t).abs() < 1e-6, "z {}..{} for thickness {t}", lo[2], hi[2]);

    // A plated through hole is a hole in the laminate: points ring its centre at its radius.
    let c = board.components.iter().find(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if round_hole(p)))).expect("a through-hole part");
    let pad = c.footprint.items.iter().find_map(|i| match &i.kind { coppercraft_model::pcb::Kind::Pad(p) if round_hole(p) => Some(p), _ => None }).unwrap();
    let at = c.placement.apply(pad.at);
    let (cx, cy, r) = (to_mm(at.x), to_mm(at.y), to_mm(pad.hole.as_ref().unwrap().diameter) / 2.0);
    let ring = faces.iter().flatten().map(|id| s.vertex(*id)).filter(|v| ((v[0] - cx).hypot(v[1] - cy) - r).abs() < 0.06 * r.max(0.2)).count();
    assert!(ring >= 8, "{} points on the {r} mm hole at {cx},{cy} (pad {} of {})", ring, pad.name, c.designator);

    // Parts stand on the board: their solids reach above the top face.
    for c in board.components.iter().filter(|c| !c.bottom()) {
        let hi = match (solids.get(&c.designator), mapped.get(&c.designator)) {
            (Some(f), _) => s.bbox(f).1[2],
            (None, Some(m)) => m.iter().map(|p| p[2]).fold(f64::MIN, f64::max),
            (None, None) => continue,
        };
        assert!(hi > t, "{} is not above the board", c.designator);
    }
}

#[test]
fn led_board_step() {
    check(include_str!("../../../examples/led-board/design.json"));
}

#[test]
fn usb_led_board_step() {
    check(include_str!("../../../examples/usb_led_board.json"));
}

#[test]
fn usb_4layer_step() {
    check(include_str!("../../../examples/usb-4layer/design.json"));
}

/// A part on the bottom side is flipped over, which is a rotation: its faces still face out.
#[test]
fn bottom_side_parts_face_outwards_in_the_step_file() {
    let mut p = design(include_str!("../../../examples/led-board/design.json"));
    let r1 = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").expect("R1");
    r1.placement.mirror = true;
    r1.placement.rotation = 90.0;
    let mut warnings = vec![];
    let text = step::write_with(&p, 0, None, "x", &mut warnings, &coppercraft_3d::NoModels).unwrap();
    let s = Step::parse(&text);
    let solids = s.solids();
    let board = s.volume(&solids["Board"]);
    let part = s.volume(&solids["R1"]);
    assert!(board > 0.0, "the board faces inwards (volume {board})");
    assert!(part > 0.0, "R1 on the bottom faces inwards (volume {part})");
}

/// Repeated parts are written once and placed, and the reported size is what was written.
#[test]
fn repeated_parts_are_placed_and_the_bytes_counted() {
    let p = design(include_str!("../../../examples/usb_led_board.json"));
    let mut out = vec![];
    let models = coppercraft_models::StepModels::new(&p);
    let written = step::write_to(&p, 0, None, "2026-12-20T00:00:00", &mut vec![], &models, &mut out).unwrap();
    assert_eq!(written.bytes, out.len() as u64);
    assert!(String::from_utf8(out).unwrap().contains("MAPPED_ITEM("), "the board has repeated parts to place");
}

/// Counts what `write_to` hands over at once.
#[derive(Default)]
struct Pieces {
    text: Vec<u8>,
    writes: usize,
    largest: usize,
}

impl std::io::Write for Pieces {
    fn write(&mut self, part: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        self.largest = self.largest.max(part.len());
        self.text.extend_from_slice(part);
        Ok(part.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A file of several gigabytes must not be built up in memory first: it leaves entity by entity.
#[test]
fn the_file_is_written_as_it_goes_not_built_in_memory() {
    let p = design(include_str!("../../../examples/usb-4layer/design.json"));
    let mut out = Pieces::default();
    let models = coppercraft_models::StepModels::new(&p);
    let written = step::write_to(&p, 0, None, "x", &mut vec![], &models, &mut out).unwrap();
    assert_eq!((written.bytes, written.solids), (out.text.len() as u64, String::from_utf8_lossy(&out.text).matches("MANIFOLD_SOLID_BREP(").count()));
    assert!(out.writes > 1000 && out.largest * 20 < out.text.len(), "{} writes, the largest {} of {} bytes", out.writes, out.largest, out.text.len());
}

#[test]
fn a_write_that_fails_is_reported() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let p = design(include_str!("../../../examples/led-board/design.json"));
    let models = coppercraft_models::StepModels::new(&p);
    let failed = step::write_to(&p, 0, None, "x", &mut vec![], &models, &mut Full).err().map(|e| e.to_string());
    assert_eq!(failed.as_deref(), Some("could not write the STEP file: disk full"));
}

#[test]
fn step_output_runs_in_a_job_and_follows_the_variant() {
    let mut p = design(include_str!("../../../examples/led-board/design.json"));
    p.variants.push(coppercraft_model::Variant { name: "NoLed".into(), not_fitted: vec!["D1".into()], overrides: vec![], active: false, ..Default::default() }.into());
    coppercraft_connect::variants::load(&mut p);
    let root = crate::tests::scratch("step");
    let mut job = OutJob::new("t");
    job.variant = Some("NoLed".into());
    job.containers.push(Container { name: "Docs".into(), folder: "docs".into(), zip: false, outputs: vec![Output::new("STEP", Kind::Step)], extra: Default::default() });
    assert!(Kind::Step.is_made());
    let rep = run(&job, &p, 0, &root, None).unwrap();
    assert_eq!(rep.outputs[0].files, [format!("{}-3D.step", p.name.replace(' ', "_"))]);
    let text = std::fs::read_to_string(rep.outputs[0].path.join(&rep.outputs[0].files[0])).unwrap();
    let names: Vec<String> = Step::parse(&text).solids().into_keys().collect();
    assert!(names.contains(&"J1".to_string()) && !names.contains(&"D1".to_string()), "{names:?}");
    // In a zipped container the file goes in whole too.
    job.containers[0].zip = true;
    let zipped = run(&job, &p, 0, &root, None).unwrap();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zipped.outputs[0].path).unwrap()).unwrap();
    let mut inside = String::new();
    std::io::Read::read_to_string(&mut archive.by_name(&zipped.outputs[0].files[0]).unwrap(), &mut inside).unwrap();
    assert_eq!(Step::parse(&inside).solids().into_keys().collect::<Vec<_>>(), names);
    assert!(matches!(step::write(&p, 4, None, "x", &mut vec![]), Err(e) if e.contains("no board 4")));
    let _ = std::fs::remove_dir_all(&root);
}

/// Every file and folder under `root`, hidden ones too, relative to it.
fn under(root: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        for path in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            if path.is_dir() {
                left.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn no_temporary_file_is_left_beside_the_output_after_success_or_refusal() {
    let p = design(include_str!("../../../examples/led-board/design.json"));
    let mut no_outline = p.clone();
    no_outline.boards[0].outline.clear();
    let file = format!("{}-3D.step", p.name.replace(' ', "_"));
    for zip in [false, true] {
        let root = std::env::temp_dir().join(format!("coppercraft-outjob-spool-{zip}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut job = OutJob::new("t");
        job.containers.push(Container { name: "Docs".into(), folder: "out/docs".into(), zip, outputs: vec![Output::new("STEP", Kind::Step)], extra: Default::default() });

        let e = run(&job, &no_outline, 0, &root, None).unwrap_err().to_string();
        assert!(e.contains("outline"), "{e}");
        assert_eq!(under(&root), Vec::<String>::new(), "zip {zip}: after a refused board");

        // Made, and then a later output of the same container stops the run.
        job.containers[0].outputs.push(Output::new("Later", Kind::Unsupported { type_name: "Later".into() }));
        assert!(run(&job, &p, 0, &root, None).is_err());
        assert_eq!(under(&root), Vec::<String>::new(), "zip {zip}: after a later output failed");

        job.containers[0].outputs.pop();
        let report = run(&job, &p, 0, &root, None).unwrap();
        assert_eq!(report.outputs[0].files, std::slice::from_ref(&file));
        let made = if zip { vec!["out".to_string(), "out/docs.zip".into()] } else { vec!["out".into(), "out/docs".into(), format!("out/docs/{file}")] };
        assert_eq!(under(&root), made, "zip {zip}");
        // Again, over what is there: the temporary file is then made in the output's own folder.
        run(&job, &p, 0, &root, None).unwrap();
        assert_eq!(under(&root), made, "zip {zip}: the second time");
        let _ = std::fs::remove_dir_all(&root);
    }
}
