use super::*;

/// The USB-C LED board example, built from its script up to the first save.
pub(crate) fn usb_board() -> pcb::Board {
    let script: serde_json::Value = serde_json::from_str(include_str!("../../../examples/usb_led_board.json")).unwrap();
    let steps = script.as_array().unwrap();
    let at = steps.iter().position(|c| c["command"] == "project.save").unwrap_or(steps.len());
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::Value::Array(steps[..at].to_vec())).unwrap();
    (*s.project.boards[0]).clone()
}

fn tris(b: &Board3d, what: What) -> usize {
    b.pieces.iter().filter(|p| p.what == what).map(|p| p.mesh.triangles.len()).sum()
}

#[test]
fn the_usb_board_has_every_layer_and_a_body_for_every_component() {
    let board = usb_board();
    let b = build(&board, &NoModels);
    for m in [Material::Core, Material::Mask, Material::CoveredCopper, Material::Finish, Material::Plating, Material::Silk] {
        assert!(tris(&b, What::Board(m)) > 0, "no {m:?} triangles");
    }
    assert_eq!(b.bodies.len(), board.components.len());
    for (i, info) in b.bodies.iter().enumerate() {
        assert!(tris(&b, What::Body(i)) >= 12, "{} has no body", info.designator);
        assert!(matches!(info.source, Source::Generated { .. }), "{}: {:?}", info.designator, info.source);
    }
    for p in &b.pieces {
        assert_eq!(p.mesh.normals.len(), p.mesh.positions.len());
        assert_eq!(p.mesh.tri_face.len(), p.mesh.triangles.len());
        let n = p.mesh.positions.len() as u32;
        assert!(p.mesh.triangles.iter().flatten().all(|i| *i < n));
    }
    // The board is 1.58 mm of stack plus 0.02 mm of mask; the box spans the outline and the
    // tallest part (the USB-C receptacle, 3.2 mm) above the top copper.
    assert!((b.thickness - 1.6).abs() < 1e-6, "{}", b.thickness);
    let ext = coppercraft_render::outline_extent(&board);
    let (w, h) = (geo::mm(ext.width()), geo::mm(ext.height()));
    let size = b.bounds.max - b.bounds.min;
    assert!(size.x >= w - 1e-3 && size.x < w + 3.0, "{size:?} vs {w} x {h}");
    assert!(size.y >= h - 1e-3 && size.y < h + 3.0, "{size:?} vs {w} x {h}");
    assert!((b.bounds.max.z - (1.6 + board::COPPER + 4.3)).abs() < 0.01, "{:?}", b.bounds.max);
    assert!(b.bounds.min.z < -board::COPPER && b.bounds.min.z > -3.0, "{:?}", b.bounds.min);
}

#[test]
fn package_heights_follow_the_footprint() {
    let board = usb_board();
    let height = |d: &str| bodies::default_height(board.components.iter().find(|c| c.designator == d).unwrap());
    assert_eq!(height("R1"), 0.5);
    assert_eq!(height("U1"), 1.1);
    assert_eq!(height("J1"), 3.2);
    let b = build(&board, &NoModels);
    let r1 = b.bodies.iter().position(|i| i.designator == "R1").unwrap();
    let top = b.pieces.iter().filter(|p| p.what == What::Body(r1)).flat_map(|p| p.mesh.positions.iter().map(|v| v.z)).fold(f64::MIN, f64::max);
    assert!((top - (1.6 + board::COPPER + 0.5)).abs() < 1e-9, "{top}");
}

#[test]
fn a_bottom_side_part_hangs_below_the_board() {
    let mut board = usb_board();
    let c = board.components.iter_mut().find(|c| c.designator == "R1").unwrap();
    c.placement.mirror = true;
    let b = build(&board, &NoModels);
    let r1 = b.bodies.iter().position(|i| i.designator == "R1").unwrap();
    assert!(b.bodies[r1].bottom);
    let zs: Vec<f64> = b.pieces.iter().filter(|p| p.what == What::Body(r1)).flat_map(|p| p.mesh.positions.iter().map(|v| v.z)).collect();
    assert!(zs.iter().all(|z| *z <= -board::COPPER + 1e-9), "{zs:?}");
    assert!((zs.iter().copied().fold(f64::MAX, f64::min) + board::COPPER + 0.5).abs() < 1e-9);
}

#[test]
fn views_flip_and_render() {
    let b = build(&usb_board(), &NoModels);
    let top = camera(&b, "top", 1.5).unwrap();
    let mut twice = top;
    flip_board(&mut twice);
    assert!(twice.pitch < 0.0);
    flip_board(&mut twice);
    assert!((twice.pitch - top.pitch).abs() < 1e-12 && (twice.yaw - top.yaw).abs() < 1e-9);
    assert!(camera(&b, "sideways", 1.0).is_err());
    assert!(camera(&b, "30,45", 1.0).is_ok());
    let a = png(&b, "iso", 240, 160).unwrap();
    let f = png(&b, "flip", 240, 160).unwrap();
    assert!(a.starts_with(b"\x89PNG") && a != f);
    // A picture to look at: CF3D_SHOT=dir writes one per view there.
    if let Ok(dir) = std::env::var("CF3D_SHOT") {
        for v in ["iso", "top", "flip", "front", "flip iso"] {
            std::fs::write(std::path::Path::new(&dir).join(format!("usb-{}.png", v.replace(' ', "-"))), png(&b, v, 1200, 800).unwrap()).unwrap();
        }
    }
}

#[test]
fn a_click_from_above_picks_the_component_under_it_and_lights_only_it() {
    let board = usb_board();
    let b = build(&board, &NoModels);
    let i = board.components.iter().position(|c| c.designator == "U1").expect("U1");
    let at = board.components[i].placement.at;
    let (x, y) = (at.x as f64 / 1e6, at.y as f64 / 1e6);
    assert_eq!(pick(&b, Vec3::new(x, y, 50.0), Vec3::new(0.0, 0.0, -1.0)), Some(i));
    // A ray past the board's edge meets no body.
    assert_eq!(pick(&b, Vec3::new(-500.0, -500.0, 50.0), Vec3::new(0.0, 0.0, -1.0)), None);
    let lit = highlighted(&b, &[i]);
    for (p, q) in b.pieces.iter().zip(&lit.pieces) {
        assert_eq!(p.color != q.color, p.what == What::Body(i), "{:?}", p.what);
    }
}

#[test]
fn generated_bodies_stand_at_their_package_heights() {
    let board = usb_board();
    let b = build(&board, &NoModels);
    let top = b.thickness;
    for (des, h) in [("U1", 1.1), ("J1", 3.2), ("SW1", 4.3), ("C1", 0.5), ("R1", 0.5)] {
        let i = board.components.iter().position(|c| c.designator == des).unwrap_or_else(|| panic!("{des}"));
        let z = b.pieces.iter().filter(|p| p.what == What::Body(i)).flat_map(|p| p.mesh.positions.iter().map(|v| v.z)).fold(f64::MIN, f64::max);
        assert!((z - top - h).abs() < 0.06, "{des}: top at {z:.2} mm, expected {:.2}", top + h);
    }
}

/// The USB hub board's packages, placed from the library on a bare board.
fn hub_parts() -> pcb::Board {
    let mut s = coppercraft_engine::session();
    let steps = serde_json::json!([
        {"command": "project.new", "params": {"name": "Hub parts"}},
        {"command": "pcb.board.add", "params": {"name": "Hub parts"}},
        {"command": "pcb.outline.polygon", "params": {"board": 0, "points": [[0, 0], ["60mm", 0], ["60mm", "30mm"], [0, "30mm"]]}},
        {"command": "pcb.place.footprint", "params": {"part": "XTAL-3225", "at": ["8mm", "8mm"], "designator": "Y1"}},
        {"command": "pcb.place.footprint", "params": {"part": "XTAL-HC49-SMD", "at": ["22mm", "8mm"], "designator": "Y2"}},
        {"command": "pcb.place.footprint", "params": {"part": "SOT-223", "at": ["38mm", "8mm"], "designator": "U1"}},
        {"command": "pcb.place.footprint", "params": {"part": "TO-252", "at": ["50mm", "8mm"], "designator": "U2"}}
    ]);
    s.run_script(&steps).unwrap();
    // The USB-A receptacle is in the standard library, not the built-in one.
    s.library.add(coppercraft_parts::stdlib::usb());
    s.run("pcb.place.footprint", serde_json::json!({"part": "USB-A-RECEPTACLE-THT", "at": ["20mm", "17.5mm"], "rotation": 180, "designator": "J1"})).unwrap();
    (*s.project.boards[0]).clone()
}

#[test]
fn hub_packages_get_their_own_bodies_at_their_heights() {
    let board = hub_parts();
    let b = build(&board, &NoModels);
    let top = b.thickness + board::COPPER;
    let z = |des: &str, f: fn(f64, f64) -> f64, from: f64| {
        let i = board.components.iter().position(|c| c.designator == des).unwrap_or_else(|| panic!("{des}"));
        b.pieces.iter().filter(|p| p.what == What::Body(i)).flat_map(|p| p.mesh.positions.iter().map(|v| v.z)).fold(from, f)
    };
    for (des, h) in [("Y1", 0.8), ("Y2", 4.0), ("U1", 1.7), ("U2", 2.3), ("J1", 5.7)] {
        let hi = z(des, f64::max, f64::MIN);
        assert!((hi - top - h).abs() < 0.06, "{des}: top at {:.2} mm above the board, expected {h:.2}", hi - top);
    }
    // The USB-A's contacts and shell tabs go through the board.
    assert!(z("J1", f64::min, f64::MAX) < 0.0);
    let src = |des: &str| b.bodies.iter().find(|x| x.designator == des).map(|x| x.source.clone()).unwrap();
    assert!(matches!(src("Y1"), Source::Generated { .. }), "{:?}", src("Y1"));
    // The SOT-223's body sits between its pins and its tab, clear of both pads' outer ends.
    let i = board.components.iter().position(|c| c.designator == "U1").unwrap();
    let plastic: Vec<&Piece> = b.pieces.iter().filter(|p| p.what == What::Body(i) && p.color == bodies::PLASTIC).collect();
    let xs = plastic.iter().flat_map(|p| p.mesh.positions.iter().map(|v| v.x - 38.0));
    let (lo, hi) = xs.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    assert!(lo > -2.2 && hi < 2.2 && hi - lo > 3.0, "SOT-223 body from {lo:.2} to {hi:.2} mm");
}

/// A second build keeps the meshes of the parts that did not change and builds the moved one
/// again, and the result matches a build from scratch.
#[test]
fn a_rebuild_reuses_the_bodies_of_unchanged_parts() {
    let mut board = usb_board();
    let mut cache = BodyCache::default();
    let first = build_cached(&board, &NoModels, &mut cache);
    board.components[0].placement.at.x += 2_000_000;
    let second = build_cached(&board, &NoModels, &mut cache);
    let meshes = |b: &Board3d, i: usize| b.pieces.iter().filter(|p| p.what == What::Body(i)).map(|p| p.mesh.clone()).collect::<Vec<_>>();
    assert!(meshes(&first, 0).iter().zip(meshes(&second, 0)).all(|(a, b)| !Arc::ptr_eq(a, &b)), "the moved part is built again");
    for i in 1..board.components.len() {
        let (a, b) = (meshes(&first, i), meshes(&second, i));
        assert!(!a.is_empty() && a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| Arc::ptr_eq(a, b)), "{} was rebuilt", board.components[i].designator);
    }
    let fresh = build(&board, &NoModels);
    assert_eq!(fresh.pieces.len(), second.pieces.len());
    for (a, b) in fresh.pieces.iter().zip(&second.pieces) {
        assert!(a.what == b.what && a.mesh.positions.len() == b.mesh.positions.len() && a.mesh.positions.iter().zip(&b.mesh.positions).all(|(p, q)| p.x == q.x && p.y == q.y && p.z == q.z));
    }
    let same = |a: Vec3, b: Vec3| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-9;
    assert!(same(fresh.bounds.min, second.bounds.min) && same(fresh.bounds.max, second.bounds.max));
    let board_meshes = |b: &Board3d| b.pieces.iter().filter(|p| matches!(p.what, What::Board(_))).map(|p| p.mesh.clone()).collect::<Vec<_>>();
    assert!(board_meshes(&first).iter().zip(board_meshes(&second)).all(|(a, b)| !Arc::ptr_eq(a, &b)), "moving a part moves its pads, so the copper is built again");
    let third = build_cached(&board, &NoModels, &mut cache);
    let (a, b) = (board_meshes(&second), board_meshes(&third));
    assert!(!a.is_empty() && a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| Arc::ptr_eq(a, b)), "an unchanged board keeps its copper and core");

    let display = build_display_cached(&board, &NoModels, &mut cache);
    assert!(meshes(&third, 0).iter().zip(meshes(&display, 0)).all(|(a, b)| !Arc::ptr_eq(a, &b)));
    let display_again = build_display_cached(&board, &NoModels, &mut cache);
    assert!(meshes(&display, 0).iter().zip(meshes(&display_again, 0)).all(|(a, b)| Arc::ptr_eq(a, &b)));
}

/// A logo has no pads, so no body is made up over its art, unless the part gives a height.
#[test]
fn a_part_with_no_pads_gets_a_body_only_when_it_gives_a_height() {
    let mut board = hub_parts();
    let c = &mut board.components[0];
    c.footprint.bodies.clear();
    c.footprint.items.retain(|i| !matches!(i.kind, pcb::Kind::Pad(_)));
    c.params.clear();
    let has_body = |b: &pcb::Board| build(b, &NoModels).pieces.iter().any(|p| p.what == What::Body(0));
    assert!(!has_body(&board));
    // Altium writes a height of nought for a part with none.
    for (name, value, body) in [(pcb::COMPONENT_HEIGHT, "0mil", false), (pcb::COMPONENT_HEIGHT, "3mm", true), ("Height", "3mm", true)] {
        board.components[0].params = vec![coppercraft_model::Param { name: name.into(), value: value.into() }];
        assert_eq!(has_body(&board), body, "{name} {value}");
    }
}

/// A QFN's body is the 6 x 6 mm package its footprint name gives, not its courtyard, so the
/// pad toes show beyond it on all four sides.
#[test]
fn a_qfn_body_takes_the_package_size_from_its_name() {
    let mut board = hub_parts();
    let dims = serde_json::json!({"pins": 36, "pitch": 0.5, "body": [5.9, 6.1], "lead_len": [0.5, 0.75], "lead_w": [0.18, 0.3], "ep": [3.7, 3.7]});
    let (fp, _) = coppercraft_parts::ipc::generate("qfn", &dims).unwrap();
    assert!(fp.name.contains("6x6mm"), "{}", fp.name);
    board.components[0].footprint = fp;
    let b = build(&board, &NoModels);
    let at = &board.components[0].placement.at;
    let (cx, cy) = (at.x as f64 / 1e6, at.y as f64 / 1e6);
    let plastic = b.pieces.iter().filter(|p| p.what == What::Body(0) && p.color == bodies::PLASTIC).flat_map(|p| p.mesh.positions.iter());
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for v in plastic {
        for (k, x) in [v.x - cx, v.y - cy].into_iter().enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    for k in 0..2 {
        assert!((lo[k] + 3.0).abs() < 0.01 && (hi[k] - 3.0).abs() < 0.01, "QFN body from {:.2} to {:.2} mm", lo[k], hi[k]);
    }
}

#[test]
fn the_key_light_keeps_its_screen_direction_on_both_sides_of_the_board() {
    use solidcraft_viewport::vec::Vec3Ops;
    let b = build(&pcb::Board::default(), &NoModels);
    let cam = camera(&b, "top", 1.0).unwrap();
    let bottom = camera(&b, "bottom", 1.0).unwrap();
    let view_key = |cam: &Camera| {
        let (_, [_, key, _]) = gpu_view(&b, cam, 1.0);
        let key = Vec3::new(f64::from(key[0]), f64::from(key[1]), f64::from(key[2]));
        let (right, up, back) = cam.basis();
        [right.dot(key), up.dot(key), back.dot(key)]
    };
    let top = view_key(&cam);
    for (x, y) in top.into_iter().zip(view_key(&bottom)) {
        assert!((x - y).abs() < 1e-6);
    }
    assert!(top[1] > 0.0 && top[2] > 0.0);
}

/// Every model is the same 2 x 1 x 0.5 mm box with its corner at the origin.
struct BoxModels(Arc<Mesh>);

impl BoxModels {
    fn new() -> BoxModels {
        let mut b = geo::Builder::default();
        let (x, y, z) = (2.0, 1.0, 0.5);
        let p = |a: f64, b: f64, c: f64| Vec3::new(a, b, c);
        b.quad(p(0.0, 0.0, z), p(x, 0.0, z), p(x, y, z), p(0.0, y, z), Vec3::Z);
        b.quad(p(0.0, 0.0, 0.0), p(0.0, y, 0.0), p(x, y, 0.0), p(x, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
        b.quad(p(0.0, 0.0, 0.0), p(x, 0.0, 0.0), p(x, 0.0, z), p(0.0, 0.0, z), Vec3::new(0.0, -1.0, 0.0));
        BoxModels(Arc::new(b.mesh))
    }
}

impl Models for BoxModels {
    fn mesh(&self, _: &ModelRef) -> Option<Arc<Mesh>> {
        Some(self.0.clone())
    }
}

fn with_models(board: &mut pcb::Board) {
    for c in &mut board.components {
        c.footprint.bodies.iter_mut().for_each(|b| b.model = None);
        c.params.push(coppercraft_model::Param { name: "3D Model".into(), value: "box.step".into() });
    }
}

/// Parts that share a model share one mesh, each placed by its own map, and each lands where
/// copying the model into board space put it.
#[test]
fn parts_with_one_model_share_its_mesh() {
    let mut board = usb_board();
    with_models(&mut board);
    board.components[1].placement.mirror = true;
    board.components[2].placement.rotation = 30.0;
    let models = BoxModels::new();
    let b = build(&board, &models);
    let placed: Vec<&Piece> = b.pieces.iter().filter(|p| p.xf.is_some()).collect();
    assert_eq!(placed.len(), board.components.len());
    assert!(placed.iter().all(|p| Arc::ptr_eq(&p.mesh, &models.0)), "one mesh for every part");
    let t = b.thickness;
    for (i, c) in board.components.iter().enumerate() {
        let frame = bodies::Frame::new(c, t + board::COPPER, -board::COPPER);
        let p = placed.iter().find(|p| p.what == What::Body(i)).unwrap();
        let world = p.world();
        // A model with no placement of its own sits in the footprint frame as it is.
        let near = |a: Vec3, b: Vec3| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-5;
        assert!(world.positions.iter().zip(&models.0.positions).all(|(w, m)| near(*w, frame.p(*m))), "{} moved", c.designator);
        assert!(world.positions.iter().all(|v| v.x >= p.bounds.min.x - 1e-9 && v.x <= p.bounds.max.x + 1e-9 && v.z >= p.bounds.min.z - 1e-9 && v.z <= p.bounds.max.z + 1e-9));
    }
    // A ray straight down onto the middle of a placed part picks that part.
    let i = 2;
    let w = placed.iter().find(|p| p.what == What::Body(i)).unwrap().world();
    let mid = w.positions.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, v| Vec3::new(a.x + v.x, a.y + v.y, a.z + v.z));
    let n = w.positions.len() as f64;
    assert_eq!(pick(&b, Vec3::new(mid.x / n, mid.y / n, 50.0), Vec3::new(0.0, 0.0, -1.0)), Some(i));
}

/// Past the view's limits parts show their generated body instead of their model, and the
/// build says how many; forgetting them asks for the models again.
#[test]
fn limits_fall_back_to_generated_bodies_and_say_so() {
    let mut board = usb_board();
    with_models(&mut board);
    let models = BoxModels::new();
    let full = build(&board, &models);
    let drawn: usize = full.pieces.iter().map(|p| p.mesh.triangles.len()).sum();
    let parts = board.components.len();
    let mut cache = BodyCache { limits: Some(Limits { bytes: usize::MAX, triangles: drawn - 3 * models.0.triangles.len() }), ..BodyCache::default() };
    let b = build_cached(&board, &models, &mut cache);
    assert!(b.capped >= 3 && b.capped < parts, "{} of {parts} capped", b.capped);
    assert_eq!(b.missing, 0);
    assert_eq!(b.bodies.iter().filter(|i| matches!(i.source, Source::Generated { .. })).count(), b.capped);
    // Missing models are counted too.
    let none = build_cached(&board, &NoModels, &mut BodyCache::default());
    assert_eq!((none.missing, none.capped), (parts, 0));
    cache.limits = None;
    cache.retry();
    let again = build_cached(&board, &models, &mut cache);
    assert_eq!((again.missing, again.capped), (0, 0));
}

#[test]
fn a_part_capped_by_the_view_limits_returns_to_its_model_when_the_board_fits() {
    let mut board = usb_board();
    with_models(&mut board);
    let models = BoxModels::new();
    let full = build(&board, &models);
    let drawn: usize = full.pieces.iter().map(|p| p.mesh.triangles.len()).sum();
    let mut cache = BodyCache { limits: Some(Limits { bytes: usize::MAX, triangles: drawn - 3 * models.0.triangles.len() }), ..BodyCache::default() };
    let capped = build_cached(&board, &models, &mut cache);
    assert!(capped.capped >= 3);
    let i = (0..board.components.len()).find(|&i| matches!(capped.bodies[i].source, Source::Generated { .. })).expect("a capped part");
    let id = board.components[i].id;
    board.components.retain(|c| c.id == id);
    let again = build_cached(&board, &models, &mut cache);
    assert_eq!(again.capped, 0);
    assert!(matches!(again.bodies[0].source, Source::Model(_)), "{:?}", again.bodies[0].source);
}

#[test]
fn pending_models_have_no_placeholder_and_can_appear_without_changing_component_indices() {
    struct Pending;
    impl Models for Pending {
        fn mesh(&self, _: &ModelRef) -> Option<Arc<Mesh>> { None }
        fn status(&self, _: &ModelRef) -> ModelStatus { ModelStatus::Pending }
    }
    let mut board = usb_board();
    with_models(&mut board);
    let mut cache = BodyCache::default();
    let pending = build_display_cached(&board, &Pending, &mut cache);
    assert_eq!(pending.loading, board.components.len());
    assert_eq!(pending.missing, 0);
    assert_eq!(pending.bodies.len(), board.components.len());
    assert!(pending.pieces.iter().all(|piece| matches!(piece.what, What::Board(_))));
    cache.retry();
    let ready = build_display_cached(&board, &BoxModels::new(), &mut cache);
    assert_eq!(ready.loading, 0);
    for i in 0..board.components.len() {
        assert!(tris(&ready, What::Body(i)) > 0);
    }
}

#[test]
fn a_scoped_mask_rule_opens_the_mask_over_its_pads() {
    let mut b = usb_board();
    b.rules.retain(|r| r.kind() != pcb::RuleKind::SolderMaskExpansion);
    // The widest opening over R1's pads, which are kept to one part so nothing else is near.
    b.components.retain(|c| c.designator == "R1");
    b.items.clear();
    let width = |b: &pcb::Board| {
        let f = board::Flat::of(b);
        f.openings.iter().flatten().flatten().map(|c| c.iter().map(|p| p.x).max().unwrap() - c.iter().map(|p| p.x).min().unwrap()).max().unwrap()
    };
    let before = width(&b);
    let mut rule = pcb::Rule::new(pcb::RuleKind::SolderMaskExpansion, "R1Mask", 1);
    rule.set("EXPANSION", "0.1mm");
    rule.set_scope1("InComponent('R2')");
    b.rules.push(rule);
    assert_eq!(width(&b), before, "a rule for another part");
    b.rules.last_mut().unwrap().set_scope1("InComponent('R1')");
    assert!((width(&b) - before - 100_000).abs() <= 2, "{} then {}", before, width(&b));
}

#[test]
fn a_bare_via_opens_the_mask_and_a_tented_pad_closes_it() {
    let mut b = usb_board();
    let at = b.components[0].placement.at;
    b.components.clear();
    let via = |open| pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Via(pcb::Via { at, diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: pcb::ViaMask { open, expansion: None, protection: None } }) };
    let open = |b: &pcb::Board| board::Flat::of(b).openings.map(|o| !o.is_empty());
    let (tented, top) = (via(Default::default()), via(pcb::Sides { top: true, bottom: false }));
    b.items = vec![tented.into()];
    assert_eq!(open(&b), [false, false]);
    b.items = vec![top.into()];
    assert_eq!(open(&b), [true, false]);
}

/// How wide flat shapes are together, in nm.
fn width(shapes: &geo::Shapes) -> i64 {
    let x: Vec<i64> = shapes.iter().flatten().flatten().map(|p| p.x).collect();
    x.iter().max().unwrap() - x.iter().min().unwrap()
}

/// With no mask rule a pad and an open via open as wide in 3D as in the Gerbers.
#[test]
fn mask_openings_without_a_rule_are_those_of_the_gerbers() {
    use coppercraft_gerber::{Ap, Options, Prim, collect};
    let mut b = usb_board();
    let at = b.components[0].placement.at;
    b.components.clear();
    b.rules.clear();
    let top = pcb::Layer::Copper(0);
    let kinds = [
        pcb::Kind::Pad(pcb::Pad { name: "1".into(), at, angle: 0.0, layer: top, shape: pcb::PadShape::Round, size: coppercraft_model::geom::pt(1_000_000, 1_000_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
        pcb::Kind::Via(pcb::Via { at, diameter: 600_000, hole: 300_000, from: top, to: pcb::Layer::Copper(1), mask: pcb::ViaMask { open: pcb::Sides { top: true, bottom: false }, expansion: None, protection: None } }),
    ];
    for kind in kinds {
        b.items = vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind }.into()];
        let fab = collect(&b, &Options::default());
        let [Prim::Flash(_, Ap::C(wide))] = fab.mask[0][..] else { panic!("one round opening") };
        let shown = board::Flat::of(&b).openings;
        let drawn = width(&shown[0]);
        assert!((drawn - wide).abs() <= 2, "{drawn} in 3D, {wide} in the Gerbers");
    }
}

/// Silk prints over mask openings in 3D only when the board says not to cut it there.
#[test]
fn silk_over_mask_stays_on_the_board_in_3d() {
    use coppercraft_model::geom::{mm, pt};
    let c = [pt(0, 0), pt(mm(10.0), 0), pt(mm(10.0), mm(10.0)), pt(0, mm(10.0))];
    let outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let pad = pcb::Item {
        id: coppercraft_model::Id(1), origin: None, net: None,
        kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(mm(5.0), mm(5.0)), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm(2.0), mm(2.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
    };
    let silk = pcb::Item {
        id: coppercraft_model::Id(2), origin: None, net: None,
        kind: pcb::Kind::Track { layer: pcb::Layer::TopOverlay, a: pt(mm(1.0), mm(5.0)), b: pt(mm(9.0), mm(5.0)), width: mm(0.2) },
    };
    let mut b = pcb::Board { outline, items: vec![pad.into(), silk.into()], ..Default::default() };
    let cut = top_area(&build(&b, &NoModels), What::Board(Material::Silk));
    b.silk_over_mask = true;
    let kept = top_area(&build(&b, &NoModels), What::Board(Material::Silk));
    assert!(kept > cut + 0.2, "silk area {kept} kept, {cut} cut");
}

/// The area in mm2 of the flat faces at the top of the pieces of `what`.
fn top_area(b: &Board3d, what: What) -> f64 {
    let meshes: Vec<_> = b.pieces.iter().filter(|p| p.what == what).map(|p| p.world()).collect();
    let top = meshes.iter().flat_map(|m| m.positions.iter().map(|v| v.z)).fold(f64::MIN, f64::max);
    let mut area = 0.0;
    for m in &meshes {
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            if [a, b, c].iter().all(|v| (v.z - top).abs() < 1e-9) {
                area += ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0;
            }
        }
    }
    area
}

/// A cutout held by a footprint is a hole through the 3D board.
#[test]
fn a_footprint_cutout_is_cut_from_the_3d_board() {
    use coppercraft_model::geom::{Polygon, mm, pt};
    let plain = usb_board();
    let mut cut = plain.clone();
    let r1 = cut.components.iter_mut().find(|c| c.designator == "R1").unwrap();
    // 0.4 mm square between the resistor's pads.
    let ring = vec![pt(mm(-0.2), mm(-0.2)), pt(mm(0.2), mm(-0.2)), pt(mm(0.2), mm(0.2)), pt(mm(-0.2), mm(0.2))];
    r1.footprint.items.push(pcb::Item { id: coppercraft_model::Id(9_999), origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::MultiLayer, polygon: Polygon::new(ring), kind: pcb::RegionKind::BoardCutout } });
    let core = What::Board(Material::Core);
    let lost = top_area(&build(&plain, &NoModels), core) - top_area(&build(&cut, &NoModels), core);
    assert!((lost - 0.16).abs() < 1e-6, "{lost} mm2 cut, 0.16 expected");
}

/// Copper drawn on every layer (a through-hole pad's added shape) shows on both faces.
#[test]
fn multi_layer_copper_is_on_both_faces() {
    use coppercraft_model::geom::{Polygon, mm, pt};
    let c = [pt(0, 0), pt(mm(6.0), 0), pt(mm(6.0), mm(6.0)), pt(0, mm(6.0))];
    let mut b = pcb::Board { outline: (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect(), ..Default::default() };
    let ring = vec![pt(mm(2.0), mm(2.0)), pt(mm(4.0), mm(2.0)), pt(mm(4.0), mm(4.0)), pt(mm(2.0), mm(4.0))];
    b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::MultiLayer, polygon: Polygon::new(ring), kind: pcb::RegionKind::Copper } }.into());
    let flat = board::Flat::of(&b);
    assert!(flat.copper.iter().all(|c| !c.is_empty()));
}

#[test]
fn a_picture_is_no_larger_than_those_of_the_flat_board() {
    let b = build(&usb_board(), &NoModels);
    let size = |w, h| {
        let png = png(&b, "iso", w, h).unwrap();
        [16, 20].map(|at| u32::from_be_bytes(png[at..at + 4].try_into().unwrap()))
    };
    assert_eq!(size(240, 160), [240, 160]);
    assert_eq!(size(6000, 4000), [4096, 2731]);
    assert_eq!(size(4000, 6000), [2731, 4096]);
}

/// A pad shows copper on the faces its Gerbers have it on: none where a non-plated hole takes all
/// of it, and a bottom-side part's own top on the bottom.
#[test]
fn a_pad_with_a_hole_shows_copper_where_the_gerbers_have_it() {
    use coppercraft_model::geom::{BoardPlacement, Placement, mm, pt};
    let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
    let outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let mut b = pcb::Board { outline, ..Default::default() };
    for (top, bottom, plated, want) in [(3.0, 3.0, false, [false; 2]), (3.0, 5.0, false, [false, true]), (5.0, 3.0, false, [true, false]), (5.0, 4.0, true, [true; 2])] {
        for mirror in [false, true] {
            let shape = pcb::PadShape::Rect;
            let [size, under] = [top, bottom].map(|x| pt(mm(x), mm(x)));
            let hole = Some(pcb::Hole { diameter: mm(3.0), slot: None, plated });
            let pad = pcb::Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: pcb::Layer::MultiLayer, shape, size, bottom: Some((shape, under)), mid: None, expansion: Default::default(), hole, net: None };
            let items = vec![pcb::Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: pcb::Kind::Pad(pad) }];
            let footprint = pcb::Footprint { name: "T".into(), description: String::new(), items, bodies: vec![] };
            let placement = BoardPlacement::from_xf(Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror });
            b.components = vec![pcb::Component { id: coppercraft_model::Id(1), origin: None, part: Default::default(), designator: "H1".into(), placement, footprint, params: vec![], unique_id: "h".into(), locked: false }.into()];
            let want = if mirror { [want[1], want[0]] } else { want };
            let copper = board::Flat::of(&b).copper;
            let gerbers = coppercraft_gerber::collect(&b, &Default::default()).copper;
            assert_eq!((copper.each_ref().map(|c| !c.is_empty()), [0, 1].map(|l| !gerbers[l].is_empty())), (want, want), "{top} mm over {bottom} mm, plated {plated}, mirrored {mirror}");
            if plated {
                let sizes = if mirror { [bottom, top] } else { [top, bottom] };
                assert_eq!(copper.each_ref().map(width), sizes.map(mm), "mirrored {mirror}");
            }
        }
    }
}

/// KiCad shows nothing for a part without a model, such as a test point.
#[test]
fn a_kicad_part_that_names_no_model_has_no_invented_body() {
    let mut board = usb_board();
    let u1 = board.components.iter().position(|c| c.designator == "U1").unwrap();
    board.components[u1].footprint.bodies.clear();
    board.components[u1].params.clear();
    let shown = |b: &pcb::Board| tris(&build(b, &NoModels), What::Body(u1));
    assert!(shown(&board) > 0);
    board.components[u1].origin = Some(coppercraft_model::Origin { file: "a.kicad_pcb".into(), stream: String::new(), index: 0 });
    assert_eq!(shown(&board), 0);
    board.components[u1].footprint.bodies.push(pcb::Body { file: "gone.step".into(), ..pcb::Body::for_model(vec![], None) });
    assert!(shown(&board) > 0, "a model that is missing leaves a body in its place");
}

#[test]
fn a_studio_picture_shows_the_board_its_tracks_and_its_chip() {
    use crate::studio::{Shot, Studio, take};
    let b = usb_board();
    let scene = build(&b, &NoModels);
    let small = |s: Shot| Shot { width: 240, height: 150, rays: 4, ..s };
    let stage = take(&scene, &b, &small(Shot::STAGE)).unwrap();
    let at = |p: &crate::studio::Picture, x: f32, y: f32| {
        let i = ((y * p.height as f32) as usize * p.width + (x * p.width as f32) as usize) * 4;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2], p.rgba[i + 3]]
    };
    let table = at(&stage, 0.05, 0.9);
    assert!(table[3] == 255 && table[1] < 110, "a dark table reaches the corner: {table:?}");
    let (x, y) = stage.chip;
    assert!((0.29..0.95).contains(&x) && (0.1..0.7).contains(&y), "the chip is on the board: {x} {y}");
    let lit = stage.tracks.iter().filter(|t| **t > 100).count();
    assert!(lit > 20 && lit < stage.tracks.len() / 20, "{lit} pixels are tracks");
    assert!(stage.tracks[..240 * 10].iter().all(|t| *t == 0), "no tracks on the table");

    // One that was stopped goes on from any row, with the same picture.
    let studio = Studio::new(&scene, &b).unwrap();
    let tall = Shot { width: 160, height: 400, rays: 2, ..Shot::STAGE };
    let rows = |first, until: f32| {
        let (mut rows, last) = (vec![], std::sync::Mutex::new(0.0f32));
        let whole = studio.take(&tall, first, &|k| {
            let mut last = last.lock().unwrap();
            *last = last.max(k);
            k <= until
        }, |s| {
            rows.extend(s.rgba);
            true
        });
        (rows, whole, last.into_inner().unwrap())
    };
    let (all, whole, last) = rows(0, 1.0);
    assert!(whole && last == 1.0 && all.len() == 160 * 400 * 4);
    assert!(rows(230, 1.0).0 == all[160 * 230 * 4..]);
    let (some, whole, _) = rows(0, 0.8);
    assert!(!whole && !some.is_empty() && all.starts_with(&some));

    let card = take(&scene, &b, &small(Shot::CARD)).unwrap();
    assert_eq!(at(&card, 0.01, 0.01)[3], 0, "clear around the board");
    let green = at(&card, 0.42, 0.45);
    assert!(green[3] == 255 && green[1] > green[0], "solid where the board is: {green:?}");
    assert!(take(&assembled(vec![], vec![], 1.6, 0, 0, 0), &b, &Shot::CARD).is_none(), "nothing to show");
}

/// Whether any triangle of `m` covers `(x, y)` seen from above.
fn covers_point(m: &crate::Mesh, x: f64, y: f64) -> bool {
    m.triangles.iter().any(|t| {
        let p = t.map(|i| m.positions[i as usize]);
        let area = (p[1].x - p[0].x) * (p[2].y - p[0].y) - (p[1].y - p[0].y) * (p[2].x - p[0].x);
        if area.abs() < 1e-9 {
            return false;
        }
        let side = |a: Vec3, b: Vec3| (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
        let (u, v, w) = (side(p[0], p[1]), side(p[1], p[2]), side(p[2], p[0]));
        (u >= -1e-9 && v >= -1e-9 && w >= -1e-9) || (u <= 1e-9 && v <= 1e-9 && w <= 1e-9)
    })
}

/// Large, plated, unplated, slotted and edge holes stay round and open in the board's meshes.
#[test]
fn holes_are_round_and_open_in_the_3d_board() {
    use coppercraft_model::geom::{mm, pt};
    let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
    let outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let pad = |id: u64, x: f64, w: f64, h: f64, hole: pcb::Hole| pcb::Item {
        id: coppercraft_model::Id(id), origin: None, net: None,
        kind: pcb::Kind::Pad(pcb::Pad { name: String::new(), at: pt(mm(x), mm(10.0)), angle: 0.0, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round, size: pt(mm(w), mm(h)), bottom: None, mid: None, expansion: Default::default(), hole: Some(hole), net: None }),
    }.into();
    let mut b = pcb::Board { outline, ..Default::default() };
    b.items = vec![
        pad(1, 0.0, 2.0, 2.0, pcb::Hole { diameter: mm(2.0), slot: None, plated: false }),
        pad(2, 5.0, 3.2, 3.2, pcb::Hole { diameter: mm(3.2), slot: None, plated: false }),
        pad(3, 11.0, 2.4, 2.4, pcb::Hole { diameter: mm(1.2), slot: None, plated: true }),
        pad(4, 16.0, 2.0, 1.0, pcb::Hole { diameter: mm(0.5), slot: Some(mm(1.5)), plated: true }),
    ];
    let flat = board::Flat::of(&b);
    let contour_at = |cx: f64, cy: f64| {
        flat.holes.iter().position(|(c, _)| {
            let n = c.len() as f64;
            let (x, y) = (c.iter().map(|p| p.x as f64).sum::<f64>() / n / 1e6, c.iter().map(|p| p.y as f64).sum::<f64>() / n / 1e6);
            (x - cx).hypot(y - cy) < 0.1
        }).unwrap_or_else(|| panic!("no hole near ({cx}, {cy})"))
    };
    for (cx, r) in [(0.0, 1.0), (5.0, 1.6), (11.0, 0.6)] {
        let c = &flat.holes[contour_at(cx, 10.0)].0;
        assert!(c.len() >= 16, "hole at {cx} mm has only {} sides", c.len());
        for (i, p) in c.iter().enumerate() {
            let q = c[(i + 1) % c.len()];
            let (px, py) = (p.x as f64 / 1e6, p.y as f64 / 1e6);
            let (qx, qy) = (q.x as f64 / 1e6, q.y as f64 / 1e6);
            for (x, y) in [(px, py), ((px + qx) / 2.0, (py + qy) / 2.0)] {
                let d = (x - cx).hypot(y - 10.0);
                assert!((d - r).abs() <= 0.0011, "hole at {cx} mm strays {:.4} mm from its circle", (d - r).abs());
            }
        }
    }
    let slot = &flat.holes[contour_at(16.0, 10.0)].0;
    let dist = |x: f64, y: f64| {
        let t = ((x - 15.5) / 1.0).clamp(0.0, 1.0);
        (x - (15.5 + t)).hypot(y - 10.0)
    };
    for (i, p) in slot.iter().enumerate() {
        let q = slot[(i + 1) % slot.len()];
        let (px, py) = (p.x as f64 / 1e6, p.y as f64 / 1e6);
        let (qx, qy) = (q.x as f64 / 1e6, q.y as f64 / 1e6);
        for (x, y) in [(px, py), ((px + qx) / 2.0, (py + qy) / 2.0)] {
            let d = dist(x, y);
            assert!((d - 0.25).abs() <= 0.0011, "slot strays {:.4} mm from its shape", (d - 0.25).abs());
        }
    }
    let meshes = board::meshes(&flat, board::thickness(&b));
    for (x, y) in [(0.2, 10.0), (5.0, 10.0), (11.0, 10.0), (15.8, 10.0), (16.0, 10.0), (16.2, 10.0)] {
        for (m, mesh) in &meshes {
            assert!(!covers_point(mesh, x, y), "{m:?} covers the hole at ({x}, {y})");
        }
    }
}

/// Mounting holes stay open in 3D and through-hole leads are round or follow their slot.
#[test]
fn through_hole_leads_are_round_and_mounting_holes_stay_open() {
    use coppercraft_model::geom::{BoardPlacement, Placement, mm, pt};
    let track = |id: u64, a: coppercraft_geom::Point, b: coppercraft_geom::Point| pcb::Item {
        id: coppercraft_model::Id(id), origin: None, net: None,
        kind: pcb::Kind::Track { layer: pcb::Layer::COURTYARD, a, b, width: mm(0.05) },
    }.into();
    let pad = |id: u64, x: f64, w: f64, h: f64, hole: pcb::Hole| pcb::Item {
        id: coppercraft_model::Id(id), origin: None, net: None,
        kind: pcb::Kind::Pad(pcb::Pad { name: id.to_string(), at: pt(mm(x), 0), angle: 0.0, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round, size: pt(mm(w), mm(h)), bottom: None, mid: None, expansion: Default::default(), hole: Some(hole), net: None }),
    }.into();
    let items = vec![
        track(10, pt(0, 0), pt(mm(1.0), 0)),
        track(11, pt(0, mm(1.0)), pt(mm(1.0), mm(1.0))),
        pad(1, 5.0, 2.0, 2.0, pcb::Hole { diameter: mm(2.0), slot: None, plated: false }),
        pad(2, 10.0, 2.0, 2.0, pcb::Hole { diameter: mm(1.0), slot: None, plated: true }),
        pad(3, 15.0, 2.0, 1.0, pcb::Hole { diameter: mm(0.5), slot: Some(mm(1.5)), plated: true }),
    ];
    let footprint = pcb::Footprint { name: "TEST".into(), description: String::new(), items, bodies: vec![] };
    let placement = BoardPlacement::from_xf(Placement { at: pt(0, 0), rotation: 0.0, mirror: false });
    let component = pcb::Component { id: coppercraft_model::Id(1), origin: None, part: Default::default(), designator: "J1".into(), placement, footprint, params: vec![], unique_id: "j1".into(), locked: false };
    let frame = bodies::Frame::new(&component, 1.6 + board::COPPER, -board::COPPER);
    let body = bodies::generated(&component, &frame);

    assert!(!body.pieces.iter().any(|(_, m)| covers_point(m, 5.0, 0.0)), "the non-plated mounting hole is filled by a lead");
    let near = |x: f64| body.pieces.iter().flat_map(|(_, m)| m.positions.iter().copied()).filter(move |p| (p.x - x).abs() < 1.5 && p.y.abs() < 1.0).collect::<Vec<_>>();
    let pin = near(10.0);
    assert!(pin.iter().any(|p| p.z < 0.0), "the plated pin has no lead through the board");
    let far = pin.iter().map(|p| (p.x - 10.0).hypot(p.y)).fold(0.0, f64::max);
    assert!((far - 0.35).abs() < 0.002, "the pin is not round: furthest vertex {far:.3} mm from its centre");
    let slot = near(15.0);
    assert!(slot.iter().any(|p| p.z < 0.0), "the slotted pin has no lead through the board");
    let span = |k: usize| {
        let (lo, hi) = slot.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(if k == 0 { p.x - 15.0 } else { p.y }), hi.max(if k == 0 { p.x - 15.0 } else { p.y })));
        hi - lo
    };
    assert!((span(0) - 0.7 * 1.5).abs() < 0.02 && (span(1) - 0.7 * 0.5).abs() < 0.02, "the slotted pin is {:.2} x {:.2} mm, not the slot's shape", span(0), span(1));
}
