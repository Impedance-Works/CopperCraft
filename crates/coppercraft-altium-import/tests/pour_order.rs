//! Altium fills a pour that lies mostly inside a larger one before it, whatever their numbers say.
//! The import gives such pours the numbers for that, and the file keeps its own (#1202).

use coppercraft_altium::pcb::PcbDoc;
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, export_new, render};
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Net, NetId, Pour};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

/// A pour's net, corners in millimetres and number in the Altium file.
type P = (u32, [f64; 4], u32);
const BIG: P = (0, [0.0, 0.0, 30.0, 20.0], 3);
/// 78 % of it is inside BIG.
const MOST: P = (1, [10.0, -2.2, 20.0, 7.8], 7);
/// 40 % of it is.
const SOME: P = (1, [10.0, -6.0, 20.0, 4.0], 7);
const AWAY: P = (2, [40.0, 0.0, 50.0, 10.0], 8);

struct Made(PathBuf);

impl Drop for Made {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

/// An Altium board file with those pours, named by their place in the list.
fn file(name: &str, pours: &[P]) -> Made {
    let dir = std::env::temp_dir().join(format!("cc-pour-order-{}-{name}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    let nets = ["GND", "A", "B"].map(|n| Net { name: n.into() }).to_vec();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), nets, ..Default::default() };
    for (k, &(net, [x0, y0, x1, y1], order)) in pours.iter().enumerate() {
        let outline = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| pt(mm(x), mm(y))).into();
        let net = Some(NetId(net));
        let pour = Pour { name: format!("P{k}"), layer: Layer::Copper(0), outline, net, order, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 };
        b.items.push(Item { id: Id(9000 + k as u64), origin: None, net, kind: Kind::Pour(pour) }.into());
    }
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, &dir).unwrap();
    let made = Made(dir.join("B.PcbDoc"));
    assert_eq!(in_file(&std::fs::read(&made.0).unwrap()), pours.iter().map(|p| p.2).collect::<Vec<_>>());
    made
}

fn in_file(bytes: &[u8]) -> Vec<u32> {
    PcbDoc::from_bytes(bytes).unwrap().polygons().iter().map(|r| r.get_i64("POURINDEX").unwrap() as u32).collect()
}

fn read(f: &Made) -> Project {
    import(&f.0).unwrap().project
}

fn pours(p: &mut Project) -> Vec<&mut Pour> {
    p.boards[0].items.iter_mut().filter_map(|i| if let Kind::Pour(p) = &mut i.kind { Some(p) } else { None }).collect()
}

fn orders(p: &mut Project) -> Vec<u32> {
    pours(p).iter().map(|p| p.order).collect()
}

fn set(p: &mut Project, to: &[u32]) {
    pours(p).into_iter().zip(to).for_each(|(p, n)| p.order = *n);
}

/// The board file as it is written back over `src`.
fn back(p: &Project, src: &Path) -> (Vec<u8>, Report) {
    let (files, r) = render(p, src).unwrap();
    (files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, r)
}

#[test]
fn a_pour_mostly_inside_another_fills_before_it() {
    let f = file("most", &[BIG, MOST, AWAY]);
    let mut p = read(&f);
    assert_eq!(orders(&mut p), [7, 3, 8]);
    // Nothing is on the nets, and copper that joins nothing would go.
    pours(&mut p).into_iter().for_each(|p| p.remove_islands = false);
    coppercraft_pour::repour_all(&mut p.boards[0]).unwrap();
    let area = |p: &Pour| p.fill.iter().map(|g| g.area()).sum::<f64>() / 1e12;
    let mm2: Vec<f64> = pours(&mut p).iter().map(|p| area(p)).collect();
    assert!(mm2[1] > 95.0 && mm2[0] > 450.0, "{mm2:?}");
}

#[test]
fn three_in_each_other_fill_from_the_inside_out() {
    let f = file("chain", &[(0, BIG.1, 0), (1, [5.0, -2.0, 15.0, 8.0], 1), (2, [6.0, -3.0, 10.0, 7.0], 2)]);
    assert_eq!(orders(&mut read(&f)), [2, 1, 0]);
}

#[test]
fn other_pours_keep_their_numbers() {
    for (name, list) in [("some", vec![BIG, SOME, AWAY]), ("one-net", vec![BIG, (0, MOST.1, 7)]), ("before", vec![BIG, (1, MOST.1, 1)]), ("equal", vec![(1, MOST.1, 5), (0, BIG.1, 5)])] {
        assert_eq!(orders(&mut read(&file(name, &list))), list.iter().map(|p| p.2).collect::<Vec<_>>(), "{name}");
    }
}

/// Untouched, the file comes back as it was: from this import, and from a board saved before the
/// import changed any number.
#[test]
fn an_untouched_board_is_written_back_with_the_numbers_of_the_file() {
    let f = file("untouched", &[BIG, MOST, AWAY]);
    let was = std::fs::read(&f.0).unwrap();
    let mut p = read(&f);
    for numbers in [[7, 3, 8], [3, 7, 8]] {
        set(&mut p, &numbers);
        let (now, r) = back(&p, &f.0);
        assert!(now == was, "{numbers:?} changed the file");
        assert!(r.changed.is_empty() && r.warnings.is_empty(), "{numbers:?}: {r:?}");
    }
    // Another change leaves the numbers alone.
    set(&mut p, &[7, 3, 8]);
    pours(&mut p)[2].name = "X".into();
    let (now, r) = back(&p, &f.0);
    assert_eq!((in_file(&now), r.changed.get("Polygons6")), (vec![3, 7, 8], Some(&1)));
}

/// An order chosen here stays, and the file gets the whole of it.
#[test]
fn an_order_set_by_hand_wins() {
    let f = file("by-hand", &[BIG, MOST, AWAY]);
    let mut p = read(&f);
    set(&mut p, &[8, 7, 3]);
    let (now, r) = back(&p, &f.0);
    assert_eq!((in_file(&now), r.changed.get("Polygons6")), (vec![8, 7, 3], Some(&2)));
    set(&mut p, &[3, 7, 8]);
    let id = |p: &Project, k: usize| p.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Pour(_))).nth(k).unwrap().id;
    coppercraft_pour::repour_all(&mut p.boards[0]).unwrap();
    assert_eq!(coppercraft_pour::pour_ids(&p.boards[0]), [id(&p, 0), id(&p, 1), id(&p, 2)]);
    assert_eq!(in_file(&back(&p, &f.0).0), [3, 7, 8]);
}

/// A new pour has its number among those of the board, so the file gets these for the others too.
#[test]
fn a_new_pour_takes_the_numbers_of_the_board_along() {
    let f = file("new", &[BIG, MOST]);
    let mut p = read(&f);
    let mut it = (*p.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap()).clone();
    (it.id, it.origin) = (Id(99_999), None);
    if let Kind::Pour(p) = &mut it.kind {
        (p.name, p.order) = ("NEW".into(), 9);
    }
    p.boards[0].items.push(it);
    assert_eq!(in_file(&back(&p, &f.0).0), [7, 3, 9]);
}
