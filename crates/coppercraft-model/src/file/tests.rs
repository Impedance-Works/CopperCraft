use super::*;
use crate::{Id, Model, Param, pcb, sch};
use coppercraft_geom::{BoardPlacement, mil, pt};
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh empty folder under the system temp dir.
pub fn scratch(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("coppercraft-model-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn component(id: u64, designator: &str, x: i64) -> pcb::Component {
    pcb::Component { part: Default::default(),
        id: Id(id),
        origin: None,
        designator: designator.into(),
        placement: BoardPlacement { at: pt(x, 2), rotation: 90.0, mirror: true },
        footprint: pcb::Footprint {
            name: "R0603".into(),
            description: "0603 \"chip\"\nresistor".into(),
            items: vec![pcb::Item {
                id: Id(0),
                origin: None,
                net: None,
                kind: pcb::Kind::Pad(pcb::Pad {
                    name: "1".into(),
                    at: pt(-mil(30.0), 0),
                    angle: 0.1,
                    layer: pcb::Layer::Copper(0),
                    shape: pcb::PadShape::RoundRect(25),
                    size: pt(mil(30.0), mil(35.0)),
                    bottom: None, mid: None, expansion: Default::default(),
                    hole: None,
                    net: Some(pcb::NetId(0)),
                }),
            }],
            bodies: vec![],
        },
        params: vec![Param { name: "Value".into(), value: "1k".into() }],
        unique_id: format!("U{id}"),
        locked: false,
    }
}

fn tag(t: &str) -> String {
    t.split('"').nth(3).unwrap().to_string()
}

fn test_via(mask: pcb::ViaMask) -> pcb::Item {
    pcb::Item { id: Id(900), origin: None, net: None, kind: pcb::Kind::Via(pcb::Via { at: pt(0, 0), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask }) }
}

pub fn sample() -> Project {
    let mut p = Project::new("Demo");
    p.params.push(Param { name: "Revision".into(), value: "A".into() });
    p.harness_types.push(sch::HarnessType { name: "SPI".into(), signals: vec!["SCK".into(), "MOSI".into()] });
    p.net_names.push(crate::NetName { sheets: "SCK".into(), board: "SPI0.SCK".into() });
    p.logo = b"\x89PNG not really".to_vec().into();
    for name in ["Power", "Power/IO: main"] {
        let id = p.new_id();
        p.sheets.push(sch::Sheet {
            id,
            name: name.into(),
            file: format!("{name}.SchDoc"),
            size: pt(mil(11000.0), mil(8500.0)),
            items: vec![
                sch::Item { id: Id(100 + id.0), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![pt(0, 0), pt(mil(100.0), 0)], style: Default::default() } }.into(),
                sch::Item { id: Id(200 + id.0), origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(-5, 7) } }.into(),
                sch::Item { id: Id(300 + id.0), origin: None, style: Default::default(), kind: sch::Kind::SignalHarness { points: vec![pt(0, 0), pt(mil(500.0), 0)], name: "SPI0".into(), width: None } }.into(),
                sch::Item { id: Id(400 + id.0), origin: None, style: Default::default(), kind: sch::Kind::HarnessConnector(sch::HarnessConnector { at: pt(0, 0), size: pt(mil(1000.0), mil(600.0)), type_name: "SPI".into(), side: sch::Side::Right, entries: vec![sch::HarnessEntry { name: "SCK".into(), offset: mil(200.0) }], exit: None }) }.into(),
            ],
            params: vec![],
            template: if name == "Power" { "Compact".into() } else { String::new() },
            system_font: if name == "Power" { sch::Font { size: mil(100.0), face: pcb::TextFont::TrueType { family: "Liberation Serif".into(), bold: false, italic: false } } } else { Default::default() },
            frame: if name == "Power" { sch::SheetFrame { x_zones: 6, y_zones: 4, margin: mil(200.0), border_color: Some(0x112233), sheet_color: Some(0xF0F8FF), hide_border: false, hide_zones: true } } else { Default::default() },
            // Round-trips the header flag that shows port cross references.
            port_xrefs: name == "Power",
            imported: u32::from(name == "Power"),
            guides: if name == "Power" { vec![sch::Guide { vertical: false, at: mil(-50.0) }, sch::Guide { vertical: true, at: mil(300.0) }] } else { vec![] },
            // What a device sheet's file had, by the id here.
            device_items: if name == "Power" { [(crate::Id(3), sch::DeviceItem { id: crate::Id(9), params: vec![crate::Param { name: "Value".into(), value: "10k".into() }], footprints: vec!["R_0603".into()], description: "Resistor".into(), attrs: sch::PartAttrs { locked: true, ..Default::default() }, pins: vec!["1".into(), "2".into()] }), (crate::Id(4), sch::DeviceItem { id: crate::Id(4), ..Default::default() })].into() } else { Default::default() },
            display_unit: (name == "Power").then_some(1),
        }.into());
    }
    let bid = p.new_id();
    p.boards.push(pcb::Board {
        id: bid,
        name: "Main".into(),
        imported: 1,
        nets: vec![pcb::Net { name: "GND".into() }, pcb::Net { name: "VCC".into() }],
        outline: vec![pcb::Edge::Line { a: pt(0, 0), b: pt(1000, 0) }, pcb::Edge::Line { a: pt(1000, 0), b: pt(0, 0) }],
        items: vec![pcb::Item {
            id: Id(10),
            origin: Some(crate::Origin { file: "a.PcbDoc".into(), stream: "Tracks6/Data".into(), index: 3 }),
            net: Some(pcb::NetId(0)),
            kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(mil(50.0), 0), width: mil(10.0) },
        }].into_iter().map(Into::into).collect::<Vec<_>>(),
        components: vec![component(11, "R1", 1), component(13, "R2", 5), component(14, "R3", 9)].into_iter().map(Into::into).collect::<Vec<_>>(),
        ..Default::default()
    }.into());
    p.models.push(Model::new(Id(12), "R0603.step".into(), b"ISO-10303-21; fake".to_vec()));
    p.next_id = 1000;
    p
}

/// Every file under `dir`, relative path to bytes.
pub fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

#[test]
fn round_trips_through_files_beside_the_project() {
    let dir = scratch("roundtrip");
    let p = sample();
    let header = save(&p, &dir).unwrap();
    assert_eq!(header, dir.join("Demo.ccprj"));
    let files = tree(&dir);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    for want in ["Demo.ccprj", "Power.ccsch", "Power_IO_ main.ccsch", "Main.ccpcb", LOGO_FILE] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    assert!(names.iter().any(|n| n.starts_with("models/") && n.ends_with(".step")), "{names:?}");
    for (name, bytes) in &files {
        if !name.starts_with("models/") && name != LOGO_FILE {
            let text = std::str::from_utf8(bytes).unwrap();
            assert!(text.ends_with('\n') && !text.contains('\r'), "{name}");
        }
    }
    assert_eq!(open(&header).unwrap(), p);
    assert_eq!(open(&dir).unwrap(), p);
    assert_eq!(save(&p, &header).unwrap(), header);
}

#[test]
fn project_font_round_trips() {
    let dir = scratch("font");
    let mut p = Project { net_names: vec![], ..sample() };
    p.font = pcb::TextFont::TrueType { family: "Roboto".into(), bold: true, italic: false };
    let header = save(&p, &dir).unwrap();
    assert_eq!(open(&header).unwrap(), p);
    let text = std::fs::read_to_string(&header).unwrap();
    assert!(text.contains(r#""font":{"kind":"true_type","family":"Roboto","bold":true}"#));
    // 0.2.1 would drop the font on the next save: the format tells it to say so instead.
    assert!(text.starts_with(r#"{"format":"ccprj 2","#), "{text}");
    assert!(!render(&sample(), &Previous::default(), &[], &scratch("nofont"), false).unwrap().header.contains("\"font\""));
}

#[test]
fn variant_flags_raise_the_project_format_and_round_trip() {
    let dir = scratch("variant-flags");
    let mut p = Project { net_names: vec![], ..sample() };
    let header = save(&p, &dir.join("Demo.ccprj")).unwrap();
    assert!(std::fs::read_to_string(&header).unwrap().starts_with(r#"{"format":"ccprj 1","#));
    p.variants.push(crate::StoredVariant {
        name: "Lite".into(),
        not_in_bom: vec![crate::PartRef::Legacy("R1".into())],
        not_in_pos_files: vec![crate::PartRef::Legacy("R2".into())],
        not_on_board: vec![crate::PartRef::Legacy("R3".into())],
        ..Default::default()
    });
    let text = save(&p, &header).unwrap();
    let saved = std::fs::read_to_string(&text).unwrap();
    assert!(saved.starts_with(r#"{"format":"ccprj 4","#), "{saved}");
    assert_eq!(open(&text).unwrap().variants, p.variants);
    p.kicad = Some(crate::KicadLink::default());
    p.font = pcb::TextFont::TrueType { family: "Roboto".into(), bold: true, italic: false };
    let text = save(&p, &header).unwrap();
    assert!(std::fs::read_to_string(&text).unwrap().starts_with(r#"{"format":"ccprj 4","#));
}

#[test]
fn a_project_from_kicad_is_not_opened_by_a_version_that_would_drop_its_files() {
    let header = |p: &Project| render(p, &Previous::default(), &[], &scratch("fromkicad"), false).unwrap().header;
    let mut p = Project { net_names: vec![], ..sample() };
    p.kicad = Some(crate::KicadLink::default());
    assert!(header(&p).starts_with(r#"{"format":"ccprj 3","#), "{}", header(&p));
}

#[test]
fn lines_are_one_per_object_and_canonical() {
    let r = render(&sample(), &Previous::default(), &[], &scratch("render"), false).unwrap();
    let pcb = String::from_utf8(r.files["Main.ccpcb"].clone()).unwrap();
    let lines: Vec<&str> = pcb.lines().collect();
    assert!(lines[0].starts_with(r#"{"format":"ccpcb 1","id":"#), "{}", lines[0]);
    // 2 outline edges, 2 nets, 3 components, 1 item.
    assert_eq!(lines.len(), 1 + 2 + 2 + 3 + 1, "{pcb}");
    assert!(lines[5].starts_with(r#"{"component":{"id":11,"#), "{}", lines[5]);
    assert!(lines[8].contains(r#""origin":{"file":"a.PcbDoc","stream":"Tracks6/Data","index":3}"#), "{}", lines[8]);
    assert!(r.header.starts_with("{\"format\":\"ccprj 4\",\"name\":\"Demo\",\"next_id\":1000}\n"), "{}", r.header);
    // Without the names of an imported board's nets, 0.2 can read it.
    let older = render(&Project { net_names: vec![], ..sample() }, &Previous::default(), &[], &scratch("render"), false).unwrap().header;
    assert!(!older.contains("net_name"), "{older}");
    assert!(older.starts_with("{\"format\":\"ccprj 1\","), "{older}");
}

#[test]
fn saving_twice_is_byte_identical() {
    let (a, b) = (scratch("twice-a"), scratch("twice-b"));
    save(&sample(), &a).unwrap();
    let first = tree(&a);
    save(&open(&a).unwrap(), &a).unwrap();
    assert_eq!(tree(&a), first);
    save(&open(&a).unwrap(), &b).unwrap();
    assert_eq!(tree(&b), first);
}

#[test]
fn moving_a_component_changes_one_line() {
    let dir = scratch("move");
    let mut p = sample();
    save(&p, &dir).unwrap();
    let before = std::fs::read_to_string(dir.join("Main.ccpcb")).unwrap();
    p.boards[0].components[1].placement.at = pt(123_456, -7);
    save(&p, &dir).unwrap();
    let after = std::fs::read_to_string(dir.join("Main.ccpcb")).unwrap();
    let (b, a): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    assert_eq!(a.len(), b.len());
    let changed: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(a[changed[0]].contains("\"designator\":\"R2\""));
}

#[test]
fn recorded_paths_are_kept_and_new_documents_go_beside() {
    let dir = scratch("paths");
    let mut p = sample();
    let header = save(&p, &dir).unwrap();
    // Move a sheet somewhere else by hand and point the project at it.
    std::fs::create_dir_all(dir.join("sch")).unwrap();
    std::fs::rename(dir.join("Power.ccsch"), dir.join("sch/Supply.ccsch")).unwrap();
    let text = std::fs::read_to_string(&header).unwrap().replace("\"path\":\"Power.ccsch\"", "\"path\":\"sch/Supply.ccsch\"");
    std::fs::write(&header, text).unwrap();
    assert_eq!(open(&header).unwrap(), p);
    p.sheets[0].name = "Renamed".into();
    let id = p.new_id();
    p.sheets.push(sch::Sheet { id, name: "Main".into(), ..Default::default() }.into());
    save(&p, &header).unwrap();
    let files = tree(&dir);
    assert!(files.contains_key("sch/Supply.ccsch") && !files.contains_key("Renamed.ccsch"));
    assert!(files.contains_key("Main.ccsch"), "{:?}", files.keys());
    // A second new sheet with the same name gets its id in the file name.
    let id2 = p.new_id();
    p.sheets.push(sch::Sheet { id: id2, name: "main".into(), ..Default::default() }.into());
    save(&p, &header).unwrap();
    assert!(tree(&dir).contains_key(&format!("main-{}.ccsch", id2.0)));
    assert_eq!(open(&header).unwrap(), p);
}

#[test]
fn removing_a_sheet_keeps_its_file_and_deleting_it_takes_only_that() {
    let dir = scratch("delete");
    let mut p = sample();
    let header = save(&p, &dir).unwrap();
    std::fs::write(dir.join("R.cclib"), "{}\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "mine\n").unwrap();
    let (power, was) = (dir.join("Power.ccsch"), tree(&dir));
    let id = p.sheets.remove(0).id;
    p.models.clear();
    save(&p, &header).unwrap();
    assert_eq!(tree(&dir)["Power.ccsch"], was["Power.ccsch"]);
    assert_eq!(open(&header).unwrap(), p);
    // Listed again and its deletion asked for.
    std::fs::write(&header, &was["Demo.ccprj"]).unwrap();
    std::fs::create_dir_all(dir.join("models")).unwrap();
    let step = was.keys().find(|k| k.ends_with(".step")).unwrap();
    std::fs::write(dir.join(step), &was[step]).unwrap();
    p.doomed.push(Doomed { id, file: place(&power) });
    save_own(&p, &header, &|f| std::fs::remove_file(f).map_err(|e| e.to_string())).unwrap();
    let files = tree(&dir);
    assert!(!files.contains_key("Power.ccsch"));
    assert!(files.contains_key("Power_IO_ main.ccsch"));
    assert!(!files.keys().any(|k| k.ends_with(".step")));
    assert!(files.contains_key("R.cclib") && files.contains_key("notes.txt"));
    p.doomed.clear();
    assert_eq!(open(&header).unwrap(), p);
}

/// A project opens without the file of a 3D model, and a save neither forgets the model nor
/// removes its file once it is back (#851).
#[test]
fn a_missing_model_file_leaves_the_project_open_and_the_model_listed() {
    let dir = scratch("missing-model");
    let p = sample();
    let header = save(&p, &dir).unwrap();
    let file = dir.join(format!("models/{}.step", p.models[0].sha256()));
    std::fs::remove_file(&file).unwrap();
    let open_bare = || open(&header).unwrap();
    let mut bare = open_bare();
    assert!(bare.models[0].missing() && !p.models[0].missing());
    assert_eq!((&bare.models[0].name, bare.models[0].sha256()), (&p.models[0].name, p.models[0].sha256()));
    bare.sheets[0].name = "Renamed".into();
    save(&bare, &header).unwrap();
    assert!(!file.exists(), "an empty file would hide that it is missing");
    let bare = open_bare();
    assert_eq!(bare.models[0].sha256(), p.models[0].sha256());
    std::fs::write(&file, &p.models[0].step).unwrap();
    save(&bare, &header).unwrap();
    assert_eq!(open_bare().models, p.models);
    // A sheet whose file is missing is left out and named (#1294).
    let sheet = tree(&dir).into_keys().find(|f| f.ends_with(".ccsch")).unwrap();
    std::fs::remove_file(dir.join(&sheet)).unwrap();
    let bare = open_bare();
    assert_eq!(bare.sheets.len() + 1, p.sheets.len());
    assert_eq!(missing_documents(&bare, &header).iter().map(|e| listed_name(&e.rel)).collect::<Vec<_>>(), [sheet]);
}

#[test]
fn a_hand_edited_project_cannot_make_save_delete_other_files() {
    let dir = scratch("guard");
    std::fs::write(dir.join("keep.txt"), "mine\n").unwrap();
    std::fs::write(dir.join("x.ccprj"), "{\"format\":\"ccprj 1\",\"name\":\"x\",\"next_id\":1}\n{\"sheet\":{\"id\":1,\"path\":\"keep.txt\"}}\n").unwrap();
    save(&Project::new("x"), &dir.join("x.ccprj")).unwrap();
    assert!(dir.join("keep.txt").exists());
    std::fs::write(dir.join("y.ccprj"), "{\"format\":\"ccprj 1\",\"name\":\"y\",\"next_id\":1}\n{\"sheet\":{\"id\":1,\"path\":\"/etc/hosts\"}}\n").unwrap();
    assert!(open(&dir.join("y.ccprj")).is_err());
}

/// A project may use a sheet of another folder, but that sheet is not its own to delete.
#[test]
fn a_save_deletes_nothing_outside_the_project_folder() {
    let root = scratch("outside");
    let dir = root.join("mine");
    std::fs::create_dir_all(root.join("theirs")).unwrap();
    let sheet = sch::Sheet { id: Id(1), name: "Main".into(), ..Default::default() };
    std::fs::write(root.join("theirs/Main.ccsch"), write_sheet(&sheet).unwrap()).unwrap();
    std::fs::write(root.join("theirs/box.step"), "mine\n").unwrap();
    let header = save(&Project::new("x"), &dir.join("x.ccprj")).unwrap();
    let lines = "{\"sheet\":{\"id\":1,\"path\":\"../theirs/Main.ccsch\"}}\n{\"model\":{\"id\":2,\"name\":\"box\",\"path\":\"models/../../theirs/box.step\"}}\n";
    std::fs::write(&header, std::fs::read_to_string(&header).unwrap() + lines).unwrap();
    std::fs::create_dir_all(dir.join("models")).unwrap();
    let mut p = open(&header).unwrap();
    assert_eq!((p.sheets.len(), p.models.len()), (1, 1));
    p.sheets.clear();
    p.models.clear();
    assert!(unlisted_by_save(&p, &header).is_empty(), "nor does it say so");
    save(&p, &header).unwrap();
    assert!(open(&header).unwrap().sheets.is_empty());
    assert!(root.join("theirs/Main.ccsch").is_file() && root.join("theirs/box.step").is_file(), "{:?}", tree(&root).keys());
}

/// Two branches that each draw on a sheet of their own hand out the same item ids.
#[test]
fn items_of_two_sheets_with_one_id_get_their_own_on_opening() {
    let dir = scratch("shared-item-ids");
    let mut p = sample();
    let mut twin = (*p.sheets[0]).clone();
    (twin.name, twin.id) = ("Twin".into(), Id(2000));
    p.sheets.push(twin.into());
    let header = save(&p, &dir).unwrap();
    let back = open(&header).unwrap();
    assert_eq!(back.sheets[0], p.sheets[0], "the first sheet keeps its ids");
    let ids: Vec<_> = back.sheets.iter().flat_map(|s| s.items.iter().map(|i| i.id)).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    let kinds = |p: &Project| p.sheets.last().unwrap().items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&back), kinds(&p));
    save(&back, &header).unwrap();
    assert_eq!(open(&header).unwrap(), back);
}

/// What merging two branches that each added a sheet leaves: the project gives the second a new
/// id, which its own file does not have yet.
#[test]
fn a_document_the_merge_gave_a_new_id_opens_and_saves_with_it() {
    let dir = scratch("merged-ids");
    let mut p = sample();
    let mut twin = (*p.sheets[0]).clone();
    twin.name = "Twin".into();
    twin.items.iter_mut().zip(2100..).for_each(|(i, id)| i.id = Id(id));
    p.sheets.push(twin.into());
    let own = p.sheets[0].id;
    p.sheets.last_mut().unwrap().id = Id(2000);
    let header = save(&p, &dir).unwrap();
    let twin = dir.join("Twin.ccsch");
    let text = std::fs::read_to_string(&twin).unwrap();
    std::fs::write(&twin, text.replacen("\"id\":2000", &format!("\"id\":{}", own.0), 1)).unwrap();
    let back = open(&header).unwrap();
    assert_eq!((back.sheets[0].id, back.sheets.last().unwrap().id), (own, Id(2000)));
    assert!(back.next_id > 2000);
    save(&back, &header).unwrap();
    assert_eq!(std::fs::read_to_string(&twin).unwrap(), text);

    // Merged by hand, both may be listed with one id: neither is saved over the other.
    let listed = std::fs::read_to_string(&header).unwrap();
    std::fs::write(&header, listed.replacen("\"id\":2000", &format!("\"id\":{}", own.0), 1)).unwrap();
    std::fs::write(&twin, text.replacen("\"id\":2000", &format!("\"id\":{}", own.0), 1)).unwrap();
    let back = open(&header).unwrap();
    assert_ne!(back.sheets.last().unwrap().id, own);
    save(&back, &header).unwrap();
    let again = open(&header).unwrap();
    assert_eq!(again, back);
    assert_eq!(again.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), p.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>());

    // Any other id is another file.
    std::fs::write(&twin, text.replacen("\"id\":2000", "\"id\":77", 1)).unwrap();
    assert!(open(&header).unwrap_err().to_string().contains("holds sheet id 77, but "));
}

#[test]
fn lone_documents_open_and_save_back() {
    let dir = scratch("lone");
    let p = sample();
    save(&p, &dir).unwrap();
    let sheet = dir.join("Power.ccsch");
    let lone = open(&sheet).unwrap();
    assert_eq!(lone.sheets, vec![p.sheets[0].clone()]);
    assert!(lone.next_id > p.sheets[0].items.iter().map(|i| i.id.0).max().unwrap());
    let before = std::fs::read(&sheet).unwrap();
    assert_eq!(save(&lone, &sheet).unwrap(), sheet);
    assert_eq!(std::fs::read(&sheet).unwrap(), before);
    let board = open(&dir.join("Main.ccpcb")).unwrap();
    assert_eq!(board.boards, p.boards);
    assert!(save(&p, &sheet).unwrap_err().to_string().contains(".ccprj"));
}

#[test]
fn newer_files_are_refused_plainly() {
    let dir = scratch("newer");
    std::fs::write(dir.join("x.ccprj"), "{\"format\":\"ccprj 9\",\"name\":\"x\",\"next_id\":1}\n").unwrap();
    let err = open(&dir.join("x.ccprj")).unwrap_err().to_string();
    assert!(err.contains("newer"), "{err}");
    std::fs::write(dir.join("s.ccsch"), "{\"format\":\"ccsch 5\"}\n").unwrap();
    let err = open(&dir.join("s.ccsch")).unwrap_err().to_string();
    assert!(err.contains("newer") && err.contains("update CopperCraft"), "{err}");
    std::fs::write(dir.join("s.ccsch"), "{\"format\":\"ccsch 0\"}\n").unwrap();
    assert!(open(&dir.join("s.ccsch")).is_err());
}

/// What 0.1.3 or an earlier version would drop without a word raises the number, so they refuse
/// the file (#936). Anything else keeps the number they read.
#[test]
fn only_a_document_an_older_version_would_damage_has_a_higher_number() {
    let p = sample();
    let (sheet, board) = (&*p.sheets[0], &*p.boards[0]);
    assert_eq!((tag(&sheet_text(sheet).unwrap()), tag(&board_text(board).unwrap())), ("ccsch 1".into(), "ccpcb 1".into()));

    let body = |file: &str, scale| pcb::Body { model: None, layer: pcb::Layer::TopOverlay, outline: vec![], standoff: 0, height: 0, params: vec![], placement: Some(pcb::ModelPlacement { offset: pt(0, 0), angle: 0.0, rotation: [0.0; 3], dz: 0, scale }), file: file.into(), origin: None };
    let sides = pcb::Sides { top: true, bottom: false };
    let waiver = pcb::DrcWaiver { kind: "clearance".into(), items: vec![], message: "m".into(), reason: "r".into() };
    type Edit<'a> = &'a dyn Fn(&mut pcb::Board);
    let kept: [Edit; 2] = [&|b| b.items.push(test_via(Default::default()).into()), &|b| b.components[0].footprint.bodies.push(body("", [1.0; 3]))];
    let lost: [Edit; 14] = [
        &|b| b.items.push(test_via(pcb::ViaMask { open: sides, expansion: None, protection: None }).into()),
        &|b| b.shelved.push(test_via(pcb::ViaMask { open: sides, expansion: None, protection: None }).into()),
        &|b| if let pcb::Kind::Pad(p) = &mut b.components[0].footprint.items[0].kind { p.expansion.tented = sides },
        &|b| b.components[0].footprint.bodies.push(body("${LIB}/a.step", [1.0; 3])),
        &|b| b.components[0].footprint.bodies.push(body("", [2.0; 3])),
        &|b| b.stackup = Some(Default::default()),
        &|b| b.stack.layers.push(pcb::StackLayer { layer: None, name: "L".into(), kind: pcb::StackKind::Signal, thickness: 1, material: String::new(), dielectric_constant: None, ply: None, altium: Some(1) }),
        &|b| b.options.get_or_insert_default().hidden_layers.push(pcb::Layer::TopOverlay),
        &|b| b.options.get_or_insert_default().waivers.push(waiver.clone()),
        &|b| b.pad_classes.push(pcb::PadClass { name: "P".into(), pads: vec![] }),
        &|b| b.polygon_classes.push(pcb::PolygonClass { name: "P".into(), polygons: vec![] }),
        &|b| b.layer_pairs.push((57, 58)),
        &|b| b.keepout_kinds.push(pcb::KeepOutKinds { id: Id(900), owner: crate::pcb::KeepOutOwner::Board, kinds: vec![] }),
        &|b| b.not_held.push("w".into()),
    ];
    let newest: [Edit; 2] = [
        &|b| { b.not_held.push("w".into()); b.own_settings.push(pcb::OwnSettings { id: Id(900) }) },
        &|b| b.items.push(test_via(pcb::ViaMask { protection: Some(pcb::ViaProtection::VII), ..Default::default() }).into()),
    ];
    for (k, (edit, want)) in kept.iter().map(|e| (e, "ccpcb 1")).chain(lost.iter().map(|e| (e, "ccpcb 2"))).chain(newest.iter().map(|e| (e, "ccpcb 4"))).enumerate() {
        let mut b = board.clone();
        edit(&mut b);
        let text = board_text(&b).unwrap();
        assert_eq!(tag(&text), want, "board {k}");
        assert_eq!(board_text(&parse_board(&text, "b").unwrap()).unwrap(), text, "board {k}");
    }

    // 0.2.0 reads `ccpcb 2`, and drops these from a polygon.
    let pour = |settings| pcb::Item { id: Id(900), origin: None, net: None, kind: pcb::Kind::Pour(pcb::Pour { name: "P".into(), layer: pcb::Layer::Copper(0), outline: vec![], net: None, order: 0, remove_islands: true, settings, fill: Default::default(), poured: 0 }) };
    let own = pcb::PourSettings::default();
    for (k, (settings, want)) in [(own, "ccpcb 1"), (pcb::PourSettings { min_island: Some(1), ..own }, "ccpcb 3"), (pcb::PourSettings { remove_dead: true, ..own }, "ccpcb 3")].into_iter().enumerate() {
        for shelved in [false, true] {
            let mut b = board.clone();
            if shelved { b.shelved.push(pour(settings).into()) } else { b.items.push(pour(settings).into()) }
            let text = board_text(&b).unwrap();
            assert_eq!((tag(&text).as_str(), board_text(&parse_board(&text, "b").unwrap()).unwrap()), (want, text.clone()), "pour {k}, shelved {shelved}");
        }
    }

    let mut s = sheet.clone();
    s.items.push(sch::Item { id: Id(901), origin: None, style: Default::default(), kind: sch::Kind::ParameterSet(sch::ParameterSet { at: pt(0, 0), angle: 0.0, name: String::new(), params: vec![], hidden: vec![], types: [("A".to_string(), sch::ParamType::Integer)].into() }) }.into());
    let text = sheet_text(&s).unwrap();
    assert_eq!((tag(&text), sheet_text(&parse_sheet(&text, "s").unwrap()).unwrap()), ("ccsch 2".into(), text));

    // 0.2.1 reads `ccsch 2`, and drops these from a part.
    let edits: [&dyn Fn(&mut sch::Component); 3] = [
        &|c| drop(c.attrs.channels.insert("12/40".into(), sch::ChannelPart { designator: "R7".into(), part: 1 })),
        &|c| c.symbol.pins[0].no_connect = true,
        &|c| c.symbol.pins[0].own_name = Some("PA0".into()),
    ];
    let pin = sch::Pin {
        number: "1".into(), name: "A".into(), at: pt(0, 0), length: 0, angle: 0.0, electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false,
        part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
    };
    let part = sch::Component {
        designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: sch::Symbol { pins: vec![pin], ..Default::default() }, lib_ref: "RES".into(),
        description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
    };
    // The library a part was placed from is safe to lose, so it does not raise the number.
    let mut s = sheet.clone();
    let mut c = part.clone();
    c.attrs.library = "Built-in".into();
    s.items.push(sch::Item { id: Id(902), origin: None, style: Default::default(), kind: sch::Kind::Component(c) }.into());
    let text = sheet_text(&s).unwrap();
    assert!(text.contains("\"library\":\"Built-in\""), "{text}");
    assert_eq!(tag(&text), "ccsch 1");

    for (k, edit) in edits.iter().enumerate() {
        let mut s = sheet.clone();
        let mut c = part.clone();
        edit(&mut c);
        s.items.push(sch::Item { id: Id(902), origin: None, style: Default::default(), kind: sch::Kind::Component(c) }.into());
        let text = sheet_text(&s).unwrap();
        assert_eq!((tag(&text), sheet_text(&parse_sheet(&text, "s").unwrap()).unwrap()), ("ccsch 3".into(), text), "part {k}");
    }
}

/// A board that keeps silkscreen over solder mask openings says so, and needs the newest number;
/// one that cuts it, as all did before, saves byte for byte as before.
#[test]
fn silk_over_mask_is_saved_only_when_kept_and_needs_ccpcb_6() {
    let mut b = pcb::Board { id: Id(1), name: "B".into(), file: "B.ccpcb".into(), ..Default::default() };
    let plain = board_text(&b).unwrap();
    assert_eq!(tag(&plain), "ccpcb 1");
    assert!(!plain.contains("silk_over_mask"), "{plain}");
    b.silk_over_mask = true;
    let text = board_text(&b).unwrap();
    assert_eq!(tag(&text), "ccpcb 6");
    assert!(text.contains(r#""silk_over_mask":true"#), "{text}");
    let back = parse_board(&text, "b").unwrap();
    assert!(back.silk_over_mask);
    assert_eq!(board_text(&back).unwrap(), text);
}

#[test]
fn a_dimension_in_centimetres_needs_the_newest_board_number() {
    let board = |unit| {
        let mut d = crate::dimension::Dimension::new(crate::dimension::DimKind::Linear, pcb::Layer::Mechanical(1), vec![]);
        d.unit = unit;
        let item = pcb::Item { id: Id(2), origin: None, net: None, kind: pcb::Kind::Dimension(d) };
        board_text(&pcb::Board { id: Id(1), name: "B".into(), file: "B.ccpcb".into(), items: vec![item.into()], ..Default::default() }).unwrap()
    };
    let text = board(crate::dimension::DimUnit::Cm);
    assert_eq!(tag(&text), "ccpcb 6");
    assert_eq!(board_text(&parse_board(&text, "b").unwrap()).unwrap(), text);
    assert_eq!(tag(&board(crate::dimension::DimUnit::Mm)), "ccpcb 1");
}

#[test]
fn a_harness_width_of_its_own_needs_the_newest_sheet_number() {
    let base = &*sample().sheets[0];
    let with = |width| {
        let mut s = base.clone();
        s.items.push(sch::Item { id: Id(903), origin: None, style: Default::default(), kind: sch::Kind::SignalHarness { points: vec![pt(0, 0), pt(100, 0)], name: String::new(), width } }.into());
        sheet_text(&s).unwrap()
    };
    let usual = with(None);
    assert_eq!(tag(&usual), "ccsch 1");
    assert!(!usual.lines().any(|l| l.contains("SignalHarness") && l.contains("width")), "{usual}");
    let wide = with(Some(sch::LineWidth::Large));
    assert_eq!(tag(&wide), SHEET_FORMAT);
    assert_eq!(sheet_text(&parse_sheet(&wide, "s").unwrap()).unwrap(), wide);
    // A newer font does not take the number back down.
    let mut s = parse_sheet(&wide, "s").unwrap();
    s.system_font.face = pcb::TextFont::TrueType { family: "Roboto".into(), bold: false, italic: false };
    assert_eq!(tag(&sheet_text(&s).unwrap()), SHEET_FORMAT);
}

#[test]
fn an_arrow_line_needs_the_newest_sheet_number() {
    let base = &*sample().sheets[0];
    let mut s = base.clone();
    let id = Id(base.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1);
    s.items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Shape(sch::Shape::ArrowLine { points: vec![pt(0, 0), pt(100, 0)], width: 254_000, start_arrow: true, end_arrow: false, head_size: 0 }) }.into());
    let text = sheet_text(&s).unwrap();
    assert_eq!(tag(&text), SHEET_FORMAT);
    assert_eq!(sheet_text(&parse_sheet(&text, "s").unwrap()).unwrap(), text);
    // One inside a part's symbol too.
    let mut s = base.clone();
    let arrow = sch::Shape::ArrowLine { points: vec![pt(0, 0), pt(100, 0)], width: 254_000, start_arrow: true, end_arrow: false, head_size: 1 };
    let part = sch::Component {
        designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: sch::Symbol { shapes: vec![arrow], ..Default::default() }, lib_ref: "RES".into(),
        description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
    };
    s.items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Component(part) }.into());
    assert_eq!(tag(&sheet_text(&s).unwrap()), SHEET_FORMAT);
}

#[test]
fn a_via_closed_inside_a_footprint_needs_the_newest_board_number() {
    let board = |protection| {
        let mut c = component(2, "U1", 0);
        c.footprint.items = vec![test_via(pcb::ViaMask { protection, ..Default::default() })];
        let b = pcb::Board { id: Id(1), name: "B".into(), file: "B.ccpcb".into(), components: vec![c.into()], ..Default::default() };
        board_text(&b).unwrap()
    };
    let text = board(Some(pcb::ViaProtection::VII));
    assert_eq!(tag(&text), "ccpcb 4");
    assert_eq!(board_text(&parse_board(&text, "b").unwrap()).unwrap(), text);
    assert_eq!(tag(&board(None)), "ccpcb 1");
}

#[test]
fn doc_names_match_what_save_writes() {
    let mut p = Project::new("LED Board");
    p.sheets.push(sch::Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), ..Default::default() }.into());
    p.boards.push(pcb::Board { id: Id(2), name: "LED Board".into(), file: "LED Board.PcbDoc".into(), ..Default::default() }.into());
    let fresh = doc_names(&p, None);
    assert_eq!((fresh.project.as_str(), fresh.sheets.as_slice(), fresh.boards.as_slice()), ("LED Board.ccprj", &["Main.ccsch".to_string()][..], &["LED Board.ccpcb".to_string()][..]));
    let dir = scratch("names");
    let header = save(&p, &dir).unwrap();
    // A rename keeps the saved file name, as save does.
    p.sheets[0].name = "Power".into();
    let saved = doc_names(&p, Some(&header));
    assert_eq!(saved.sheets, ["Main.ccsch"]);
    for (rel, _) in [&saved.sheets[..], &saved.boards[..]].concat().iter().map(|r| (r, ())) {
        assert!(dir.join(rel).is_file(), "{rel}");
    }
}

/// A new sheet never takes the name of a file the project does not list, on this save or a later one.
#[test]
fn a_new_document_leaves_a_file_of_its_name_alone() {
    let mut p = Project::new("LED Board");
    p.sheets.push(sch::Sheet { id: Id(1), name: "Main".into(), ..Default::default() }.into());
    let dir = scratch("theirs");
    let header = save(&p, &dir).unwrap();
    std::fs::write(dir.join("Power.ccsch"), "someone else's").unwrap();
    p.sheets.push(sch::Sheet { id: Id(2), name: "Power".into(), ..Default::default() }.into());
    assert_eq!(doc_names(&p, Some(&header)).sheets, ["Main.ccsch", "Power-2.ccsch"]);
    for _ in 0..2 {
        save(&p, &header).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("Power.ccsch")).unwrap(), "someone else's");
        assert_eq!(open(&header).unwrap().sheets.len(), 2);
        assert_eq!(doc_names(&p, Some(&header)).sheets, ["Main.ccsch", "Power-2.ccsch"]);
    }
}

#[test]
fn seen_names_only_the_files_that_changed() {
    let mut p = Project::new("LED Board");
    p.sheets.push(sch::Sheet { id: Id(1), name: "Main".into(), ..Default::default() }.into());
    let header = save(&p, &scratch("seen")).unwrap();
    let seen = Seen::now(&header);
    save(&p, &header).unwrap();
    assert!(seen.changed().is_empty(), "saving the same project changes nothing");
    let sheet = header.with_file_name("Main.ccsch");
    std::fs::write(&sheet, "changed").unwrap();
    assert_eq!(seen.changed(), std::slice::from_ref(&sheet));
    // A file longer than one read, and one letter near its end.
    let mut long = vec![b'a'; 700_000];
    std::fs::write(&sheet, &long).unwrap();
    let seen = Seen::now(&header);
    assert!(seen.changed().is_empty());
    long[699_000] = b'b';
    std::fs::write(&sheet, &long).unwrap();
    assert_eq!(seen.changed(), std::slice::from_ref(&sheet));
    std::fs::remove_file(&sheet).unwrap();
    assert!(seen.changed().is_empty(), "a file that is gone has nothing to lose");
}

#[test]
fn leaving_a_file_out_ignores_a_different_spelling_of_its_folder() {
    let mut p = Project::new("P");
    p.sheets.push(sch::Sheet { id: Id(1), name: "Main".into(), ..Default::default() }.into());
    let dir = scratch("seen-without");
    let header = save(&p, &dir).unwrap();
    let spelled = dir.join(".").join(header.file_name().unwrap());
    assert!(Seen::now(&header).newer(&spelled).is_empty());
    let sheet = header.with_file_name("Main.ccsch");
    let seen = Seen::now(&header).without(&[dir.join(".").join("Main.ccsch")]);
    std::fs::write(&sheet, "changed").unwrap();
    assert!(seen.changed().is_empty(), "{:?}", seen.changed());
}

#[test]
fn seen_and_own_files_cover_the_logo_and_pictures() {
    let mut p = Project::new("Pictures");
    let sheet = p.new_id();
    p.sheets.push(sch::Sheet { id: sheet, name: "Main".into(), ..Default::default() }.into());
    let hash = p.add_image(b"picture".to_vec());
    let image = sch::Image { a: pt(0, 0), b: pt(1000, 1000), hash: hash.clone(), keep_aspect: true, border: false };
    let id = p.new_id();
    p.sheets[0].items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Image(image) }.into());
    p.logo = b"logo".to_vec().into();
    let header = save(&p, &scratch("seen-pictures")).unwrap();
    let (logo, picture) = (header.with_file_name(LOGO_FILE), header.with_file_name(image_path(&hash)));
    let listed = own_files(&header);
    assert!(listed.contains(&logo) && listed.contains(&picture), "{listed:?}");
    let seen = Seen::now(&header);
    std::fs::write(&logo, b"changed logo").unwrap();
    std::fs::write(&picture, b"changed picture").unwrap();
    let mut changed = seen.changed();
    changed.sort();
    let mut want = vec![logo, picture];
    want.sort();
    assert_eq!(changed, want);
}

#[test]
fn text_fonts_round_trip_and_stroke_text_writes_no_font() {
    let mut p = sample();
    let text = |font: pcb::TextFont| pcb::Kind::Text(pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "T".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: false });
    let tt = pcb::TextFont::TrueType { family: "JetBrains Mono".into(), bold: false, italic: true };
    for font in [pcb::TextFont::Stroke, tt.clone()] {
        let id = p.new_id();
        p.boards[0].items.push(pcb::Item { id, origin: None, net: None, kind: text(font) }.into());
    }
    p.boards[0].options = Some(pcb::BoardOptions { text_font: pcb::TextFont::TrueType { family: "Inter".into(), bold: true, italic: false }, ..Default::default() });
    let s = board_text(&p.boards[0]).unwrap();
    let back = parse_board(&s, "").unwrap();
    assert_eq!(back, *p.boards[0]);
    let lines: Vec<&str> = s.lines().filter(|l| l.contains("\"T\"")).collect();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().filter(|l| l.contains("\"font\"")).count() == 1, "stroke text writes no font: {lines:?}");
    assert!(lines.iter().any(|l| l.contains("true_type") && l.contains("JetBrains Mono") && !l.contains("bold")), "{lines:?}");
}

#[test]
fn the_lock_of_copper_in_a_footprint_is_saved() {
    let track = pcb::Item { id: Id(3), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(1_000_000, 0), width: 200_000 } };
    let mut c = component(2, "U1", 0);
    c.footprint.items.push(track);
    let mut b = pcb::Board { id: Id(1), name: "B".into(), file: "B.ccpcb".into(), components: vec![c.into()], ..Default::default() };
    b.set_locked(Id(3), true);
    let back = parse_board(&board_text(&b).unwrap(), "b").unwrap();
    assert!(back.is_locked(Id(3)), "{:?}", back.locked);
}

#[test]
fn a_text_width_round_trips_and_raises_the_board_number_only_when_set() {
    let board = |width| {
        let mut b = pcb::Board::default();
        b.items = vec![pcb::Item {
            id: Id(1), origin: None, net: None,
            kind: pcb::Kind::Text(pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "W".into(), height: 1_000_000, width, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }),
        }.into()];
        b
    };
    let plain = board_text(&board(None)).unwrap();
    assert!(plain.starts_with(r#"{"format":"ccpcb 1","#) && !plain.contains("\"width\""), "{plain}");
    assert_eq!(board_text(&parse_board(&plain, "b").unwrap()).unwrap(), plain);
    let wide = board_text(&board(Some(2_000_000))).unwrap();
    assert!(wide.starts_with(r#"{"format":"ccpcb 6","#) && wide.contains(r#""width":2000000"#), "{wide}");
    assert_eq!(parse_board(&wide, "b").unwrap(), board(Some(2_000_000)));
    assert_eq!(board_text(&parse_board(&wide, "b").unwrap()).unwrap(), wide);
}

#[test]
fn a_font_the_last_release_lacks_raises_the_format_number() {
    let first = |s: &str| s.lines().next().unwrap().to_string();
    let tt = |family: &str| pcb::TextFont::TrueType { family: family.into(), bold: false, italic: false };
    let mut p = sample();
    let (sheet, board) = (first(&sheet_text(&p.sheets[0]).unwrap()), first(&board_text(&p.boards[0]).unwrap()));
    for (family, newest) in [("Inter", false), ("Comic Sans MS", false), ("Roboto", true), ("orbitron", false), ("VT323", true)] {
        p.sheets[0].system_font.face = tt(family);
        p.boards[0].options = Some(pcb::BoardOptions { text_font: tt(family), ..Default::default() });
        let (s, b) = (sheet_text(&p.sheets[0]).unwrap(), board_text(&p.boards[0]).unwrap());
        assert_eq!((first(&s).contains("ccsch 3"), first(&b).contains("ccpcb 4")), (newest, newest), "{family}");
        assert_eq!((parse_sheet(&s, "").unwrap(), parse_board(&b, "").unwrap()), ((*p.sheets[0]).clone(), (*p.boards[0]).clone()));
    }
    // Words that look like the setting are only words.
    p.sheets[0].system_font = Default::default();
    p.sheets[0].name = "\"family\":\"Roboto\"".into();
    assert!(!first(&sheet_text(&p.sheets[0]).unwrap()).contains("ccsch 3"));
    assert!(!sheet.contains("ccsch 3") && !board.contains("ccpcb 4"));
}

#[test]
fn schematic_text_fonts_round_trip_and_the_default_writes_none() {
    let mut p = sample();
    let tt = pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: true, italic: false };
    let label = |font| sch::Kind::NetLabel(sch::Label { at: pt(0, 0), text: "SDA".into(), angle: 0.0, size: 0, justify: Default::default(), font });
    let text = |font| sch::Kind::Text(sch::Text { at: pt(0, 0), text: "Note".into(), size: 1_270_000, angle: 0.0, justify: sch::Justify::BottomLeft, font });
    for kind in [label(pcb::TextFont::Stroke), label(tt.clone()), text(pcb::TextFont::Stroke), text(tt.clone())] {
        let id = p.new_id();
        p.sheets[0].items.push(sch::Item { id, origin: None, style: Default::default(), kind }.into());
    }
    let s = sheet_text(&p.sheets[0]).unwrap();
    assert_eq!(parse_sheet(&s, "").unwrap(), *p.sheets[0]);
    let lines: Vec<&str> = s.lines().filter(|l| l.contains("\"SDA\"") || l.contains("\"Note\"")).collect();
    assert_eq!((lines.len(), lines.iter().filter(|l| l.contains("Liberation Sans")).count()), (4, 2));
    assert_eq!(lines.iter().filter(|l| l.contains("\"font\"")).count(), 2, "the default font writes nothing: {lines:?}");
}

#[test]
fn part_text_and_pin_fonts_round_trip_and_raise_the_sheet_format() {
    let mut p = sample();
    let serif = pcb::TextFont::TrueType { family: "Roboto".into(), bold: true, italic: false };
    let mono = pcb::TextFont::TrueType { family: "JetBrains Mono".into(), bold: false, italic: false };
    let pin = sch::Pin {
        number: "1".into(), name: "A".into(), at: pt(0, 0), length: 0, angle: 0.0, electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false,
        part: 0, number_size: 0, name_size: 0, number_font: Some(mono.clone()), name_font: Some(serif.clone()), hidden_net: None, no_connect: false, own_name: None,
    };
    let shown = crate::params::ParamText { name: "Value".into(), at: pt(0, 0), size: 1_270_000, angle: 0.0, justify: Default::default(), show_name: false, font: Some(serif.clone()) };
    let part = sch::Component {
        designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: sch::Symbol { pins: vec![pin], ..Default::default() }, lib_ref: "RES".into(),
        description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: Some(vec![shown]), attrs: Default::default(),
    };
    let id = p.new_id();
    p.sheets[0].items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Component(part) }.into());
    let text = sheet_text(&p.sheets[0]).unwrap();
    assert!(text.starts_with("{\"format\":\"ccsch 4\","), "{text}");
    assert_eq!(text.matches("Roboto").count(), 2, "{text}");
    assert_eq!(text.matches("JetBrains Mono").count(), 1, "{text}");
    let back = parse_sheet(&text, "").unwrap();
    assert_eq!(back, *p.sheets[0]);
    assert_eq!(sheet_text(&back).unwrap(), text, "saving twice gives the same bytes");

    // A sheet with no font stored writes none of the new fields and keeps the old number.
    let mut plain = (*p.sheets[0]).clone();
    plain.items.pop();
    let old = sheet_text(&plain).unwrap();
    assert!(old.starts_with("{\"format\":\"ccsch 1\","), "{old}");
    assert!(!old.contains("Roboto") && !old.contains("JetBrains Mono"), "{old}");
}

#[test]
fn guides_frame_border_and_design_item_id_round_trip_and_files_without_them_still_load() {
    const KEYS: [&str; 4] = ["\"guides\"", "\"border_width\"", "\"clip\"", "\"design_item_id\""];
    let frame = sch::TextFrame { a: pt(0, 0), b: pt(mil(500.0), mil(300.0)), text: "Frame".into(), size: 1_270_000, border: true, fill: false, note: false, author: String::new(), font: Default::default(), color: None, style: sch::FrameStyle { no_wrap: true, ..Default::default() } };
    let part = sch::Component {
        designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: "RES".into(), description: String::new(), params: vec![], footprints: vec![],
        unique_id: String::new(), shown: None, attrs: sch::PartAttrs { locked: true, ..Default::default() },
    };
    let mut old = sch::Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), ..Default::default() };
    for (n, kind) in [sch::Kind::TextFrame(frame), sch::Kind::Component(part)].into_iter().enumerate() {
        old.items.push(sch::Item { id: Id(10 + n as u64), origin: None, style: Default::default(), kind }.into());
    }
    // A sheet that sets none of them is written exactly as before they existed.
    let before = sheet_text(&old).unwrap();
    assert!(KEYS.iter().all(|k| !before.contains(k)), "{before}");

    let mut new = old.clone();
    new.guides = vec![sch::Guide { vertical: false, at: mil(200.0) }, sch::Guide { vertical: true, at: mil(100.0) }];
    for item in &mut new.items {
        match &mut item.kind {
            sch::Kind::TextFrame(f) => (f.style.border_width, f.style.clip) = (Some(sch::LineWidth::Large), true),
            sch::Kind::Component(c) => c.attrs.design_item_id = "RES-0603-1K".into(),
            _ => unreachable!(),
        }
    }
    let after = sheet_text(&new).unwrap();
    assert!(KEYS.iter().all(|k| after.matches(k).count() == 1), "{after}");
    let back = parse_sheet(&after, "").unwrap();
    assert_eq!(back, new);
    assert_eq!(sheet_text(&back).unwrap(), after, "saving twice gives the same bytes");
    // New keys come last in their object, so the older keys keep their places.
    assert!(after.contains(r#""no_wrap":true,"border_width":"large","clip":true}"#) && after.contains(r#""locked":true,"design_item_id":"RES-0603-1K"}"#) && after.lines().next().unwrap().ends_with(r#""guides":[{"vertical":false,"at":5080000},{"vertical":true,"at":2540000}]}"#), "{after}");
    // A file written before the change opens, and saves back byte for byte.
    assert_eq!(parse_sheet(&before, "").unwrap(), old);
    assert_eq!(after.lines().zip(before.lines()).filter(|(a, b)| a != b).count(), 3, "the header and the two edited objects");
}

#[test]
fn drawing_order_round_trips_and_restacking_one_item_changes_its_line_only() {
    let mut p = sample();
    for n in 0..4 {
        let id = p.new_id();
        p.sheets[0].items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(n, 0) } }.into());
    }
    let before = sheet_text(&p.sheets[0]).unwrap();
    assert!(!before.contains("\"z\""), "items in Id order write no layer");
    let ids: Vec<Id> = p.sheets[0].items.iter().map(|i| i.id).collect();
    let n = ids.len();
    for (from, to) in [(0, n - 1), (n - 1, 0), (1, n - 1)] {
        let mut sheet = p.sheets[0].clone();
        let item = sheet.items.remove(from);
        sheet.items.insert(to, item);
        let s = sheet_text(&sheet).unwrap();
        assert_eq!(parse_sheet(&s, "").unwrap(), *sheet, "the order {from} -> {to} survives");
        assert_eq!(s.lines().zip(before.lines()).filter(|(a, b)| a != b).count(), 1, "one line changes: {s}");
    }
}

#[test]
fn legacy_schematic_without_layers_reads_items_in_file_order() {
    let mut project = sample();
    let sheet = &mut project.sheets[0];
    sheet.items.clear();
    for id in [Id(23), Id(37)] {
        sheet.items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(0, 0) } }.into());
    }
    // Write the original ccsch 1 record directly, without the new layer wrapper.
    let canonical = sheet_text(sheet).unwrap();
    let mut legacy = Doc(format!("{}\n", canonical.lines().next().unwrap()));
    for item in &sheet.items {
        legacy.line("item", item).unwrap();
    }
    assert_eq!(canonical, legacy.0);

    legacy.0.truncate(legacy.0.find('\n').unwrap() + 1);
    for item in sheet.items.iter().rev() {
        legacy.line("item", item).unwrap();
    }
    let restored = parse_sheet(&legacy.0, "legacy.ccsch").unwrap();
    let ids: Vec<_> = restored.items.iter().map(|item| item.id).collect();
    assert_eq!(ids, [Id(37), Id(23)]);
}

#[test]
fn restacking_an_already_layered_sheet_has_a_deterministic_round_trip() {
    let mut project = sample();
    let sheet = &mut project.sheets[0];
    sheet.items.clear();
    for id in [1, 3, 5, 2, 4, 6] {
        sheet.items.push(sch::Item { id: Id(id), origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(0, 0) } }.into());
    }
    let layered = sheet_text(sheet).unwrap();
    assert!(layered.contains("\"z\":"));
    let first = sheet.items.remove(0);
    sheet.items.push(first);
    let saved = sheet_text(sheet).unwrap();
    let restored = parse_sheet(&saved, "layered.ccsch").unwrap();
    let ids: Vec<_> = restored.items.iter().map(|item| item.id.0).collect();
    assert_eq!(ids, [3, 5, 2, 4, 6, 1]);
    assert_eq!(sheet_text(&restored).unwrap(), saved);
}


#[test]
fn pcb_round_trips_schematic_constraint_ownership() {
    let mut board = pcb::Board::default();
    let text = board_text(&board).unwrap();
    assert!(!text.contains("schematic_constraints"));
    assert!(parse_board(&text, "legacy.ccpcb").unwrap().schematic_constraints.is_empty());
    board.schematic_constraints = pcb::SchematicConstraints {
        pairs: vec![pcb::DiffPair { name: "USB".into(), positive: "USB_P".into(), negative: "USB_N".into() }],
        members: vec![pcb::NetClass { name: "HighSpeed".into(), nets: vec!["USB_P".into(), "USB_N".into()] }],
    };
    let text = board_text(&board).unwrap();
    assert_eq!(parse_board(&text, "board.ccpcb").unwrap().schematic_constraints, board.schematic_constraints);
}

/// A board saved when rooms had lines of their own opens with each as a RoomDefinition rule, and
/// saves back as rules only.
#[test]
fn an_old_room_line_is_read_as_a_room_rule() {
    let old = board_text(&pcb::Board::default()).unwrap() + r#"{"room":{"id":7,"name":"Power","bottom":true,"outline":[{"x":0,"y":0},{"x":5080000,"y":0},{"x":5080000,"y":2540000},{"x":0,"y":2540000}]}}"# + "\n";
    let board = parse_board(&old, "old.ccpcb").unwrap();
    assert_eq!(crate::rooms::rooms(&board), [("Power".to_string(), vec![pt(0, 0), pt(5_080_000, 0), pt(5_080_000, 2_540_000), pt(0, 2_540_000)])]);
    assert_eq!(board.rules[0].get("LAYER"), Some("BOTTOM"));
    let text = board_text(&board).unwrap();
    assert!(!text.contains("\"room\"") && text.contains("RoomDefinition"), "{text}");
    assert_eq!(crate::rooms::rooms(&parse_board(&text, "new.ccpcb").unwrap()), crate::rooms::rooms(&board));
}

/// Rule names are unique, and an older board could have a room called what a rule or another room
/// is: it is kept under a free name, and still holds the class it was named after.
#[test]
fn an_old_room_named_like_a_rule_is_kept_under_a_free_name() {
    let mut b = pcb::Board::default();
    b.rules.push(pcb::Rule::new(pcb::RuleKind::Width, "Power", 1));
    let room = |id: u32, name: &str, x: i64| format!(r#"{{"room":{{"id":{id},"name":"{name}","bottom":false,"outline":[{{"x":{x},"y":0}},{{"x":5080000,"y":0}},{{"x":5080000,"y":2540000}}]}}}}"#) + "\n";
    let old = board_text(&b).unwrap() + &room(7, "Power", 0) + &room(8, "Power 2", 254) + &room(9, "Power", 508);
    let board = parse_board(&old, "old.ccpcb").unwrap();
    let at = |x| vec![pt(x, 0), pt(5_080_000, 0), pt(5_080_000, 2_540_000)];
    let kept = [("Power 3".to_string(), at(0)), ("Power 2".to_string(), at(254)), ("Power 4".to_string(), at(508))];
    assert_eq!(crate::rooms::rooms(&board), kept);
    assert_eq!(board.rules.iter().map(|r| r.scope1()).collect::<Vec<_>>()[1..], ["InComponentClass('Power')", "InComponentClass('Power 2')", "InComponentClass('Power')"]);
    let renamed = |i: usize| board.rules[i].get("COMMENT").is_some_and(|c| c.contains("called Power until"));
    assert_eq!([renamed(1), renamed(2), renamed(3)], [true, false, true]);
    assert_eq!(crate::rooms::rooms(&parse_board(&board_text(&board).unwrap(), "new.ccpcb").unwrap()), kept, "saved and opened again");
}

/// Component classes are one line each after the net classes, written only when the board has
/// some, so a board without them saves exactly as it did before they existed (and such a file
/// still opens); saving twice gives the same bytes, and changing one class changes one line.
#[test]
fn component_classes_are_one_stable_line_each() {
    let mut board = pcb::Board { classes: vec![pcb::NetClass { name: "Power".into(), nets: vec!["VIN".into()] }], ..Default::default() };
    let old = board_text(&board).unwrap();
    assert!(!old.contains("component_class"), "{old}");
    assert!(parse_board(&old, "old.ccpcb").unwrap().component_classes.is_empty());
    board.component_classes = vec![
        pcb::ComponentClass { name: "Supply".into(), components: vec!["C1".into(), "U1".into()] },
        pcb::ComponentClass { name: "Empty".into(), components: vec![] },
    ];
    let text = board_text(&board).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|l| l.starts_with("{\"class\"")).unwrap();
    assert_eq!(lines[at + 1..at + 3], [r#"{"component_class":{"name":"Supply","components":["C1","U1"]}}"#, r#"{"component_class":{"name":"Empty","components":[]}}"#]);
    let back = parse_board(&text, "board.ccpcb").unwrap();
    assert_eq!(back.component_classes, board.component_classes);
    assert_eq!(board_text(&back).unwrap(), text);
    board.component_classes[0].components.push("U2".into());
    let edited = board_text(&board).unwrap();
    assert_eq!(edited.lines().zip(text.lines()).filter(|(a, b)| a != b).count(), 1);
    assert_eq!(edited.replace(r#","U2"]"#, "]"), text);
}

/// Differential pair classes are a line each, and only when a board has some.
#[test]
fn pair_classes_are_one_stable_line_each() {
    let mut board = pcb::Board::default();
    assert!(!board_text(&board).unwrap().contains("pair_class"));
    board.pair_classes = vec![pcb::PairClass { name: "USB".into(), pairs: vec!["D".into(), "SS".into()] }];
    let text = board_text(&board).unwrap();
    assert!(text.lines().any(|l| l == r#"{"pair_class":{"name":"USB","pairs":["D","SS"]}}"#), "{text}");
    let back = parse_board(&text, "board.ccpcb").unwrap();
    assert_eq!(back.pair_classes, board.pair_classes);
    assert_eq!(board_text(&back).unwrap(), text);
}

/// A board part with nothing but its id and designator.
fn part(id: u64, d: &str) -> crate::Shared<pcb::Component> { pcb::Component { part: Default::default(), id: Id(id), origin: None, designator: d.into(), placement: Default::default(), footprint: pcb::Footprint { name: "X".into(), description: String::new(), items: vec![], bodies: vec![] }, params: vec![], unique_id: String::new(), locked: false }.into() }

/// Classes stay on their parts when designators change (two may swap) and leave a part that is
/// deleted, unless another part took its designator in the same edit.
#[test]
fn component_classes_follow_renamed_and_deleted_parts() {
    let before = pcb::Board {
        components: vec![part(1, "R1"), part(2, "R2"), part(3, "C1"), part(4, "C2")],
        component_classes: vec![pcb::ComponentClass { name: "A".into(), components: vec!["C1".into(), "C2".into(), "R1".into(), "X9".into()] }, pcb::ComponentClass { name: "B".into(), components: vec!["r2".into()] }],
        ..Default::default()
    };
    // R1 and R2 swap, C1 is deleted, C2 is replaced by a new part of the same designator.
    let mut after = before.clone();
    after.components = vec![part(1, "R2"), part(2, "R1"), part(9, "C2")];
    after.follow_components(&before);
    assert_eq!(after.component_classes[0].components, ["C2", "R2", "X9"]);
    assert_eq!(after.component_classes[1].components, ["R1"]);
    assert_eq!(after.component_classes_of("r1"), ["B"]);
}

#[test]
fn a_class_member_follows_a_shared_designator_renamed_while_its_copy_is_deleted() {
    let before = pcb::Board {
        components: vec![part(1, "R1"), part(2, "R1")],
        component_classes: vec![pcb::ComponentClass { name: "A".into(), components: vec!["R1".into()] }],
        ..Default::default()
    };
    for kept in [1u64, 2] {
        let mut after = before.clone();
        after.components = vec![part(kept, "R2")];
        after.follow_components(&before);
        assert_eq!(after.component_classes[0].components, ["R2"], "part {kept} kept");
    }
}

#[test]
fn a_large_class_keeps_its_order_and_one_of_each_name_when_parts_change() {
    let names: Vec<String> = (0..2_000).map(|i| format!("R{i}")).collect();
    let before = pcb::Board {
        components: names.iter().enumerate().map(|(i, n)| part(i as u64 + 1, n)).collect(),
        component_classes: vec![pcb::ComponentClass { name: "A".into(), components: names.iter().cloned().chain(names.first().cloned()).collect() }],
        ..Default::default()
    };
    let mut after = before.clone();
    after.components[1] = part(2, "R1X");
    after.follow_components(&before);
    let mut want = names;
    want[1] = "R1X".into();
    assert_eq!(after.component_classes[0].components, want);
}

/// Pad and polygon classes are a line each, and only when a board has some.
#[test]
fn pad_and_polygon_classes_are_one_stable_line_each() {
    let mut board = pcb::Board::default();
    let text = board_text(&board).unwrap();
    assert!(!text.contains("pad_class") && !text.contains("polygon_class") && text.starts_with(r#"{"format":"ccpcb 1","#));
    board.pad_classes = vec![pcb::PadClass { name: "Hot".into(), pads: vec!["U1-3".into()] }];
    board.polygon_classes = vec![pcb::PolygonClass { name: "ToEdge".into(), polygons: vec!["edge_1".into()] }];
    let text = board_text(&board).unwrap();
    for line in [r#"{"pad_class":{"name":"Hot","pads":["U1-3"]}}"#, r#"{"polygon_class":{"name":"ToEdge","polygons":["edge_1"]}}"#] {
        assert!(text.lines().any(|l| l == line), "{text}");
    }
    let back = parse_board(&text, "board.ccpcb").unwrap();
    assert_eq!((&back.pad_classes, &back.polygon_classes), (&board.pad_classes, &board.polygon_classes));
    assert_eq!(board_text(&back).unwrap(), text);

    // 0.1.3 cannot read those lines, and the format tells it to say so. Either kind alone does.
    let other = pcb::Board { polygon_classes: std::mem::take(&mut board.polygon_classes), ..Default::default() };
    for b in [&back, &board, &other] {
        assert!(board_text(b).unwrap().starts_with(r#"{"format":"ccpcb 2","#));
    }
    // A file written before the number changed still opens; one from a later version is refused.
    let old = parse_board(&text.replacen("ccpcb 2", "ccpcb 1", 1), "board.ccpcb").unwrap();
    assert_eq!(board_text(&old).unwrap(), text);
    let e = parse_board(&text.replacen("ccpcb 2", "ccpcb 7", 1), "board.ccpcb").unwrap_err().to_string();
    assert!(e.contains("newer CopperCraft") && e.contains("`ccpcb 7`") && e.contains("`ccpcb 6`"), "{e}");
}

/// A pad stays in its class only when it is still the same pad: same item id and geometry. A
/// deleted pad leaves, and a new pad that reuses its id in another place does not inherit it.
#[test]
fn pad_classes_follow_geometry_not_reused_item_ids() {
    let pad = |name: &str, x: i64| pcb::Pad {
        name: name.into(), at: pt(x, 0), angle: 0.0, layer: pcb::Layer::Copper(0),
        shape: pcb::PadShape::Rect, size: pt(1_000_000, 1_000_000),
        bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
    };
    let with_pads = |id: u64, d: &str, pads: Vec<(u64, pcb::Pad)>| -> crate::Shared<pcb::Component> {
        let mut c = (*part(id, d)).clone();
        c.footprint.items = pads.into_iter().map(|(id, p)| pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Pad(p) }).collect();
        c.into()
    };
    let before = pcb::Board {
        components: vec![with_pads(1, "U1", vec![(1, pad("1", 0)), (2, pad("2", 2_000_000)), (3, pad("3", 4_000_000))])],
        pad_classes: vec![pcb::PadClass { name: "Hot".into(), pads: vec!["U1-1".into(), "U1-2".into(), "U1-3".into()] }],
        ..Default::default()
    };
    // 1 is renamed in place; 2 is deleted; 3's id is reused by a pad in another place.
    let mut after = pcb::Board {
        components: vec![with_pads(1, "U1", vec![(1, pad("A", 0)), (3, pad("C", 8_000_000))])],
        pad_classes: before.pad_classes.clone(),
        ..Default::default()
    };
    after.follow_components(&before);
    assert_eq!(after.pad_classes[0].pads, ["U1-A"]);
    assert_eq!(after.pad_classes_of("U1", "A"), ["Hot"]);
    assert!(after.pad_classes_of("U1", "C").is_empty() && after.pad_classes_of("U1", "2").is_empty());
}

/// The pads of a class follow their parts, also when one designator starts another (`U1`, `U1-3`).
#[test]
fn pad_classes_follow_renamed_and_deleted_parts() {
    let before = pcb::Board {
        components: vec![part(1, "U1"), part(2, "U2"), part(3, "U10"), part(4, "J1")],
        pad_classes: vec![pcb::PadClass { name: "Hot".into(), pads: ["U1-3", "u2-A-1", "U10-3", "J1-1"].map(String::from).into() }],
        ..Default::default()
    };
    assert_eq!((before.pad_classes_of("u1", "3"), before.pad_classes_of("U2", "a-1")), (vec!["Hot".to_string()], vec!["Hot".to_string()]));
    assert!(before.pad_classes_of("U1", "4").is_empty() && before.pad_classes_of("U", "1-3").is_empty());
    // U1 and U2 swap, and J1 is deleted.
    let mut after = before.clone();
    after.components = vec![part(1, "U2"), part(2, "U1"), part(3, "U10")];
    after.follow_components(&before);
    assert_eq!(after.pad_classes[0].pads, ["U2-3", "U1-A-1", "U10-3"]);
}

/// A class in the order Altium wrote it stays as it is when a part outside it is renamed, and
/// keeps its order when one of its own is.
#[test]
fn component_classes_keep_their_order_and_follow_the_part_not_its_copy() {
    let class = |name: &str, parts: &[&str]| pcb::ComponentClass { name: name.into(), components: parts.iter().map(|p| p.to_string()).collect() };
    let before = pcb::Board {
        components: vec![part(1, "C1"), part(2, "C2"), part(3, "C10"), part(4, "R1"), part(5, "R1")],
        component_classes: vec![class("Caps", &["C1", "C2", "C10", "C10"]), class("Mixed", &["R1", "C10", "C1"])],
        ..Default::default()
    };
    // The pasted copy of R1 gets its own designator: the member stays with the R1 that is left.
    let mut after = before.clone();
    after.components = vec![part(1, "C1"), part(2, "C2"), part(3, "C10"), part(4, "R1"), part(5, "R7")];
    after.follow_components(&before);
    assert_eq!(after.component_classes, before.component_classes);
    // C10 becomes C3: both classes follow in place, and Caps, untidy as it was, loses only the
    // repeat the rename would write twice.
    let was = after.clone();
    after.components = vec![part(1, "C1"), part(2, "C2"), part(3, "C3"), part(4, "R1"), part(5, "R7")];
    after.follow_components(&was);
    assert_eq!(after.component_classes, [class("Caps", &["C1", "C2", "C3"]), class("Mixed", &["R1", "C3", "C1"])]);
    // The copy is deleted while both are still R1: nothing leaves the class.
    let mut cut = before.clone();
    cut.components.pop();
    cut.follow_components(&before);
    assert_eq!(cut.component_classes, before.component_classes);
}

/// A model's file is named by the SHA-256 of its bytes. The hash is worked out once and kept
/// by copies; a project opened from disk takes it from the file name, so the next save names the
/// file the same without hashing it again.
#[test]
fn model_files_are_named_by_a_hash_worked_out_once() {
    use sha2::Digest;
    let p = sample();
    let want: String = sha2::Sha256::digest(&p.models[0].step).iter().map(|b| format!("{b:02x}")).collect();
    assert!(p.models[0].hash.0.get().is_none());
    assert_eq!(p.models[0].sha256(), want);
    let copy = p.models[0].clone();
    assert_eq!(copy.hash.0.get().map(String::as_str), Some(want.as_str()));
    assert_eq!(copy, Model::new(Id(12), "R0603.step".into(), b"ISO-10303-21; fake".to_vec()), "the remembered hash never makes models unequal");

    let dir = scratch("modelhash");
    let header = save(&p, &dir).unwrap();
    assert!(dir.join(format!("models/{want}.step")).is_file());
    let back = open(&header).unwrap();
    assert_eq!(back.models[0].hash.0.get().map(String::as_str), Some(want.as_str()), "taken from the file name");
    let before = tree(&dir);
    save(&back, &header).unwrap();
    assert_eq!(tree(&dir), before);
}

/// A project whose model files have other names than ours, such as a UUID each, opens with every
/// model. A save gives each file the name of its content, once, and leaves no second copy.
#[test]
fn a_project_with_uuid_model_files_keeps_every_model() {
    let dir = scratch("uuid-models");
    let mut p = sample();
    p.models.push(Model::new(Id(900), "{3F2504E0-4F89-41D3-9A0C-0305E82C3301}".into(), b"ISO-10303-21; two".to_vec()));
    p.models.push(Model::new(Id(901), "LED.step".into(), b"ISO-10303-21; fake".to_vec()));
    p.next_id = 902;
    let header = save(&p, &dir).unwrap();
    let saved = tree(&dir);
    let models = |t: &BTreeMap<String, Vec<u8>>| t.keys().filter(|f| f.starts_with("models/")).cloned().collect::<Vec<_>>();
    assert_eq!(models(&saved).len(), 2, "two models of the same content share a file");

    let mut text = std::fs::read_to_string(&header).unwrap();
    for (k, file) in models(&saved).into_iter().enumerate() {
        let old = format!("models/9b2c7a10-5d1e-4c77-8f0{k}-2a6d1be0c4f{k}.step");
        std::fs::rename(dir.join(&file), dir.join(&old)).unwrap();
        text = text.replace(&file, &old);
    }
    std::fs::write(&header, text).unwrap();

    let back = open(&header).unwrap();
    assert_eq!(back.models, p.models, "every model is there, by name and content");
    assert!(back.models.iter().all(|m| !m.missing()));
    save(&back, &header).unwrap();
    assert_eq!(tree(&dir), saved, "nothing lost, nothing twice");
    assert_eq!(open(&header).unwrap(), p);
}

/// Where names ignore case (macOS, Windows) `Main` and `main` are one file: a new sheet "main"
/// must not be written over the file that the removed "Main" keeps, nor go with it when that is deleted.
#[test]
fn a_sheet_replaced_by_one_differing_only_in_case_is_not_deleted() {
    let dir = scratch("case");
    let mut p = Project::new("Demo");
    let mut main = (*sample().sheets[0]).clone();
    (main.id, main.name) = (p.new_id(), "Main".into());
    p.sheets.push(main.clone().into());
    let file = save(&p, &dir.join("demo.ccprj")).unwrap();
    let (gone, was) = (main.id, tree(&dir));
    (main.id, main.name) = (p.new_id(), "main".into());
    p.sheets = vec![main.into()];
    p.left = save_own(&p, &file, &|_| panic!("nothing was to be deleted")).unwrap().left;
    assert_eq!(open(&file).unwrap().sheets[0].name, "main");
    assert_eq!(tree(&dir)["Main.ccsch"], was["Main.ccsch"]);
    p.doomed.push(Doomed { id: gone, file: place(&dir.join("Main.ccsch")) });
    save_own(&p, &file, &|f| std::fs::remove_file(f).map_err(|e| e.to_string())).unwrap();
    assert_eq!(open(&file).unwrap().sheets[0].name, "main");
    assert_eq!(tree(&dir).keys().filter(|k| k.ends_with(".ccsch")).count(), 1);
}

/// macOS also takes a Korean syllable written as one character or as its letters as one file name.
#[test]
fn a_sheet_replaced_by_one_spelled_in_other_unicode_characters_is_not_deleted() {
    let dir = scratch("unicode");
    let mut p = Project::new("Demo");
    let mut sheet = (*sample().sheets[0]).clone();
    (sheet.id, sheet.name) = (p.new_id(), "\u{ac00}".into());
    p.sheets.push(sheet.clone().into());
    let file = save(&p, &dir.join("demo.ccprj")).unwrap();
    (sheet.id, sheet.name) = (p.new_id(), "\u{1100}\u{1161}".into());
    p.sheets = vec![sheet.into()];
    save(&p, &file).unwrap();
    assert_eq!(open(&file).unwrap().sheets[0].name, "\u{1100}\u{1161}");
}

/// A lone sheet or board has nowhere to keep what belongs to the project, so saving it as one
/// is refused and writes nothing.
#[test]
fn a_lone_document_that_would_lose_project_data_is_refused() {
    let dir = scratch("lone-loss");
    let mut sheet = Project::new("s");
    sheet.sheets.push(sample().sheets[0].clone());
    let file = dir.join("s.ccsch");
    save(&sheet, &file).unwrap();
    let before = std::fs::read(&file).unwrap();
    let full = sample();
    let mut all: Vec<(&str, Project)> = vec![];
    let mut add = |what: &'static str, change: &dyn Fn(&mut Project)| {
        let mut p = sheet.clone();
        change(&mut p);
        all.push((what, p));
    };
    add("parameters", &|p| p.params = full.params.clone());
    add("variants", &|p| p.variants.push(Default::default()));
    add("harness types", &|p| p.harness_types = full.harness_types.clone());
    add("net names", &|p| p.net_names = full.net_names.clone());
    add("a font", &|p| p.font = pcb::TextFont::TrueType { family: "Roboto".into(), bold: false, italic: false });
    add("libraries", &|p| p.libraries.push(crate::LibraryPin { name: "vendor".into(), url: "git:x".into(), rev: String::new(), path: String::new() }));
    add("a logo", &|p| p.logo = full.logo.clone());
    add("images", &|p| drop(p.add_image(vec![1, 2, 3])));
    for (what, p) in &all {
        let e = save(p, &file).unwrap_err().to_string();
        assert!(e.contains(what) && e.contains(".ccprj"), "{what}: {e}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{what}");
    }
    // The project library the save itself writes beside the file is not a loss, and the link to the
    // Altium files is one that project.save tells of.
    let mut own = sheet.clone();
    own.altium = Some(Default::default());
    own.libraries.push(crate::LibraryPin { name: "project".into(), url: String::new(), rev: String::new(), path: "s.cclib".into() });
    save(&own, &file).unwrap();
}

/// Two unrelated projects share ids, so a plain save over another project's file would write
/// this project's sheet under the other one's file name; replacing takes none of its names.
#[test]
fn replacing_another_project_takes_none_of_its_file_names() {
    let dir = scratch("replacing");
    let project = |sheet: &str| {
        let mut p = Project::new("Demo");
        let mut s = (*sample().sheets[0]).clone();
        (s.id, s.name) = (p.new_id(), sheet.into());
        p.sheets.push(s.into());
        p
    };
    let file = save(&project("Theirs"), &dir.join("demo.ccprj")).unwrap();
    save_replacing(&project("Mine"), &file).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["Mine.ccsch", "demo.ccprj"]);
    assert_eq!(open(&file).unwrap().sheets[0].name, "Mine");
}

/// An item is read through its `type` tag, which cannot read a map whose keys are numbers.
#[test]
fn a_part_whose_display_modes_disagree_opens_again() {
    let modes = sch::DisplayModes { shown: 0, others: [(1, vec!["1".to_string(), "2".into()]), (2, vec![])].into() };
    let part = sch::Component {
        designator: "U1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: sch::Symbol { modes: Some(modes), ..Default::default() }, lib_ref: "CLK".into(), description: String::new(), params: vec![], footprints: vec![],
        unique_id: String::new(), shown: None, attrs: Default::default(),
    };
    let mut sheet = sch::Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), ..Default::default() };
    sheet.items.push(sch::Item { id: Id(10), origin: None, style: Default::default(), kind: sch::Kind::Component(part) }.into());
    assert_eq!(parse_sheet(&sheet_text(&sheet).unwrap(), "").unwrap(), sheet);
}

#[test]
fn what_is_known_is_found_for_a_project_named_without_a_folder() {
    let mut left = Left::default();
    left.know(Path::new("none-here.ccprj"), &[]);
    assert!(left.known(Path::new("")).is_some() && left.known(Path::new(".")).is_some());
}

/// A saved project, opened in `dir` with its list known, and the files it has.
fn saved_project(dir: &Path) -> (Project, PathBuf, BTreeMap<String, Vec<u8>>) {
    let mut p = sample();
    let header = save(&p, dir).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let files = tree(dir);
    (p, header, files)
}

/// The `.ccprj`, sheet and board names in `files`.
fn document_names(files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    files.keys().filter(|k| [PROJECT_EXT, SHEET_EXT, BOARD_EXT].iter().any(|e| has_ext(Path::new(k.as_str()), *e))).cloned().collect()
}

#[test]
fn a_missing_list_keeps_our_document_names() {
    let dir = scratch("gone-list");
    let (mut p, header, files) = saved_project(&dir);
    std::fs::remove_file(&header).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let after = tree(&dir);
    assert_eq!(document_names(&after), document_names(&files));
    assert_eq!(open(&header).unwrap(), p);
}

#[test]
fn an_unreadable_list_keeps_our_document_names() {
    let dir = scratch("bad-list");
    let (mut p, header, files) = saved_project(&dir);
    let text = std::fs::read_to_string(&header).unwrap();
    std::fs::write(&header, format!("<<<<<<< HEAD\n{text}=======\n>>>>>>> other\n")).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let after = tree(&dir);
    assert_eq!(document_names(&after), document_names(&files));
    assert_eq!(open(&header).unwrap(), p);
    assert!(!std::fs::read_to_string(&header).unwrap().contains("<<<<<<<"));
}

#[test]
fn removing_a_sheet_after_a_missing_list_leaves_other_files() {
    let dir = scratch("gone-list-remove");
    let (mut p, header, _) = saved_project(&dir);
    std::fs::write(dir.join("notes.txt"), "mine\n").unwrap();
    std::fs::remove_file(&header).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let removed = doc_names(&p, Some(&header)).sheets[0].clone();
    let before = tree(&dir);
    p.sheets.remove(0);
    std::fs::remove_file(&header).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let after = tree(&dir);
    let header_name = header.file_name().unwrap().to_string_lossy().into_owned();
    for (name, bytes) in &before {
        if name != &header_name {
            assert_eq!(after.get(name), Some(bytes), "{name}");
        }
    }
    assert!(!std::fs::read_to_string(&header).unwrap().contains(&format!("\"{removed}\"")));
    assert_eq!(open(&header).unwrap(), p);
}

#[test]
fn a_kept_document_without_its_file_stays_listed_with_a_warning() {
    let dir = scratch("kept-missing");
    let (p, header, _) = saved_project(&dir);
    let text = std::fs::read_to_string(&header).unwrap();
    let ghost = "Ghost.ccsch";
    std::fs::write(&header, format!("{text}{{\"sheet\":{{\"id\":5000,\"path\":\"{ghost}\"}}}}\n")).unwrap();
    let saved = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap();
    assert!(saved.warnings.iter().any(|w| w.contains(ghost) && w.contains("is missing") && w.contains(".ccprj") && w.contains("put it back")), "{:?}", saved.warnings);
    assert!(std::fs::read_to_string(&header).unwrap().contains(&format!("\"path\":\"{ghost}\"")));
    assert!(!dir.join(ghost).exists());
}

#[test]
fn a_kept_document_under_images_is_not_taken_for_a_picture() {
    let dir = scratch("kept-image-doc");
    let (p, header, _) = saved_project(&dir);
    let photo = sch::Sheet::new(Id(5000), "Photo", "Photo.ccsch".into());
    std::fs::create_dir_all(dir.join("images")).unwrap();
    std::fs::write(dir.join("images/Photo.ccsch"), write_sheet(&photo).unwrap()).unwrap();
    let text = std::fs::read_to_string(&header).unwrap();
    std::fs::write(&header, format!("{text}{{\"sheet\":{{\"id\":5000,\"path\":\"images/Photo.ccsch\"}}}}\n")).unwrap();
    save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap();
    let saved = std::fs::read_to_string(&header).unwrap();
    assert!(!saved.contains(r#""image":{"path":"images/Photo.ccsch"}"#), "{saved}");
    let back = open(&header).unwrap();
    assert_eq!(back.images, p.images);
    assert!(back.sheets.iter().any(|s| s.name == "Photo"), "{:?}", back.sheets.iter().map(|s| &s.name).collect::<Vec<_>>());
}

#[test]
fn a_missing_sheet_file_is_ours_when_the_autosave_knows_nothing() {
    let dir = scratch("recovered-missing-sheet");
    let (mut p, header, files) = saved_project(&dir);
    let sheet = doc_names(&p, Some(&header)).sheets[0].clone();
    std::fs::remove_file(dir.join(&sheet)).unwrap();
    let (known, _) = guess_known(&p, &header, &dir.join("autosave.ccprj"));
    p.left.knew(&header, known);
    let saved = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    assert_eq!(document_names(&tree(&dir)), document_names(&files));
    assert_eq!(std::fs::read_to_string(&header).unwrap().lines().filter(|l| l.contains(&format!("\"path\":\"{sheet}\""))).count(), 1);
    assert_eq!(open(&header).unwrap(), p);
}

/// #1246: somebody else's entry whose file is missing, with the id of a new document here and
/// another name, keeps its place in the list when the autosave knows nothing.
#[test]
fn a_missing_file_of_another_name_is_not_ours_when_the_autosave_knows_nothing() {
    for sheet in [true, false] {
        let dir = scratch(if sheet { "recovered-ghost-sheet" } else { "recovered-ghost-board" });
        let (mut p, header, _) = saved_project(&dir);
        let id = p.new_id();
        let (kind, ext) = if sheet { ("sheet", SHEET_EXT) } else { ("board", BOARD_EXT) };
        let ghost = format!("Theirs.{ext}");
        let text = std::fs::read_to_string(&header).unwrap();
        std::fs::write(&header, format!("{text}{{\"{kind}\":{{\"id\":{},\"path\":\"{ghost}\"}}}}\n", id.0)).unwrap();
        if sheet {
            p.sheets.push(sch::Sheet::new(id, "Mine", "Mine.ccsch".into()).into());
        } else {
            p.boards.push(pcb::Board::new(id, "Mine").into());
        }
        let (known, _) = guess_known(&p, &header, &dir.join("autosave.ccprj"));
        assert!(known.iter().all(|e| e.rel != ghost), "{known:?}");
        p.left.knew(&header, known);
        let saved = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap();
        assert!(saved.warnings.iter().any(|w| w.contains(&ghost) && w.contains("is missing")), "{:?}", saved.warnings);
        let now = std::fs::read_to_string(&header).unwrap();
        assert!(now.contains(&format!("\"path\":\"{ghost}\"")) && now.contains(&format!("\"path\":\"Mine.{ext}\"")), "{now}");
        assert!(dir.join(format!("Mine.{ext}")).is_file() && !dir.join(&ghost).exists());
    }
}

/// A document whose name was taken has its id in its file's name, which is still its own.
#[test]
fn a_missing_file_is_known_by_each_name_a_save_gives() {
    let dir = scratch("recovered-numbered");
    let (mut p, header, _) = saved_project(&dir);
    let id = p.new_id();
    p.sheets.push(sch::Sheet::new(id, "A/B", "A.ccsch".into()).into());
    let text = std::fs::read_to_string(&header).unwrap();
    let n = id.0;
    for (file, ours) in [("A_B".into(), true), ("a_b".into(), true), (format!("A_B-{n}"), true), (format!("A_B-{n}-2"), true), (format!("A_B-{n}-1"), false), (format!("A_B-{n}-0"), false), (format!("A_B-{n}-01"), false), (format!("A_B-{n}-02"), false), ("A_B-7".into(), false), (format!("A_B-{n}5"), false), ("A_Bus".into(), false), ("A".into(), false)] {
        let file: String = file;
        std::fs::write(&header, format!("{text}{{\"sheet\":{{\"id\":{n},\"path\":\"{file}.ccsch\"}}}}\n")).unwrap();
        let (known, _) = guess_known(&p, &header, &dir.join("autosave.ccprj"));
        assert_eq!(known.iter().any(|e| e.id == id), ours, "{file}");
    }
}

#[test]
fn a_save_to_a_new_folder_avoids_a_file_of_its_name() {
    let mut p = Project::new("Demo");
    let id = p.new_id();
    p.sheets.push(sch::Sheet { id, name: "Main".into(), ..Default::default() }.into());
    let from = scratch("new-folder-from");
    let header = save(&p, &from).unwrap();
    p.left = save_own(&p, &header, &|_| panic!("nothing was to be deleted")).unwrap().left;
    let dir = scratch("new-folder-to");
    std::fs::write(dir.join("Main.ccsch"), "someone else's").unwrap();
    let header = save(&p, &dir).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("Main.ccsch")).unwrap(), "someone else's");
    assert_eq!(doc_names(&p, Some(&header)).sheets, [format!("Main-{}.ccsch", id.0)]);
    assert_eq!(open(&header).unwrap(), p);
}

#[test]
fn via_protection_types_are_read_and_say_what_the_mask_needs() {
    use pcb::{Sides, ViaProtection as P};
    for p in P::ALL {
        assert_eq!((P::parse(p.code()), serde_json::to_value(p).unwrap()), (Some(p), p.code().into()));
    }
    assert_eq!(["type VI-b", "IPC-4761 Type VII", "ib", "VIII", "VIIa", ""].map(P::parse), [Some(P::VIb), Some(P::VII), Some(P::Ib), None, None, None]);
    let both = Sides { top: true, bottom: true };
    let below = Sides { top: false, bottom: true };
    assert_eq!([P::IVb, P::Ia, P::V, P::VII].map(|p| p.openings(both)), [Sides::default(), below, both, both]);
    assert_eq!(P::VIa.openings(Sides { top: true, bottom: false }), Sides { top: true, bottom: false }, "the open side is kept");
}

/// The builds before net names, which read `ccprj 1` (0.2.0), `ccprj 2` (0.2.2) or `ccprj 3` (0.2.4), say that the file is
/// newer instead of losing the names. They still read a project that has none.
#[test]
fn older_builds_refuse_a_project_with_net_names() {
    let read = |p: &Project, reads: &str| -> Result<(ProjectHeader, Vec<ProjectLine>), Error> {
        parse_doc(&render(p, &Previous::default(), &[], &scratch("render"), false).unwrap().header, reads, "Demo.ccprj")
    };
    let mut plain = Project { net_names: vec![], ..sample() };
    for reads in ["ccprj 1", "ccprj 2", "ccprj 3"] {
        let said = read(&sample(), reads).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(said.contains("Demo.ccprj was saved by a newer CopperCraft") && said.contains(&format!("format `ccprj 4`, this build reads `{reads}`")), "{said}");
        assert!(read(&plain, reads).is_ok());
    }
    plain.font = pcb::TextFont::TrueType { family: "Roboto".into(), bold: false, italic: false };
    assert!(read(&plain, "ccprj 1").is_err() && read(&plain, "ccprj 2").is_ok());
    plain.kicad = Some(crate::KicadLink::default());
    assert!(read(&plain, "ccprj 2").is_err() && read(&plain, "ccprj 3").is_ok());
}

/// A pattern's line: its settings, the run it replaced and the copper it owns.
fn tuned_board() -> pcb::Board {
    use crate::tuning::*;
    let track = |id: u64, a, b| pcb::Item { id: Id(id), origin: None, net: Some(pcb::NetId(0)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b, width: 200_000 } }.into();
    let settings = TuningSettings { size: TuningSize::Auto, amplitude: 800_000, space: 600_000, target: Some(12_000_000), target_from: TargetFrom::Rules, ..Default::default() };
    pcb::Board {
        id: Id(1),
        nets: vec![pcb::Net { name: "CLK".into() }],
        items: vec![track(3, pt(0, 0), pt(0, 800_000)), track(2, pt(0, 800_000), pt(800_000, 800_000)), track(4, pt(800_000, 800_000), pt(800_000, 0))],
        tunings: vec![Tuning { id: Id(5), origin: None, settings, lanes: vec![Lane { base: vec![Straight { a: pt(0, 0), b: pt(800_000, 0), width: 200_000 }], members: vec![Id(3), Id(2), Id(4)] }] }],
        ..Default::default()
    }
}

#[test]
fn a_tuning_pattern_is_one_line_and_saves_the_same_twice() {
    let b = tuned_board();
    let text = write_board(&b).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with(r#"{"tuning":{"id":5,"#)).count(), 1, "{text}");
    let back = read_board(&text).unwrap();
    assert_eq!(back.tunings, b.tunings);
    assert_eq!(write_board(&back).unwrap(), text);
    let project = Project { boards: vec![b.clone().into()], ..Project::new("P") };
    assert_eq!(max_id(&project), 5);
    // A board without patterns has nothing new in its file.
    let plain = write_board(&pcb::Board { tunings: vec![], ..b }).unwrap();
    assert_eq!((tag(&text).as_str(), tag(&plain).as_str(), plain.contains("tuning")), ("ccpcb 5", "ccpcb 1", false));
}

#[test]
fn locked_board_objects_are_a_line_each_and_only_then() {
    let mut b = pcb::Board { items: vec![test_via(Default::default()).into()], ..Default::default() };
    let plain = board_text(&b).unwrap();
    assert!(!plain.contains("locked") && plain.starts_with(r#"{"format":"ccpcb 1","#), "{plain}");
    // A lock whose object is gone is not written, and does not raise the number.
    b.locked.push(pcb::Locked { id: Id(77) });
    assert_eq!(board_text(&b).unwrap(), plain);
    b.locked = vec![pcb::Locked { id: b.items[0].id }];
    let text = board_text(&b).unwrap();
    assert!(text.lines().any(|l| l == format!(r#"{{"locked":{{"id":{}}}}}"#, b.items[0].id.0)), "{text}");
    assert_eq!(tag(&text), "ccpcb 6");
    let back = parse_board(&text, "b").unwrap();
    assert_eq!(back.locked, b.locked);
    assert_eq!(board_text(&back).unwrap(), text);
    // An old file with no locked lines reads as unlocked and saves the same.
    assert!(parse_board(&plain, "b").unwrap().locked.is_empty());
}

#[test]
fn a_reopened_lone_board_does_not_reuse_ids_of_its_other_objects() {
    let mut b = pcb::Board { id: Id(1), name: "B".into(), ..Default::default() };
    b.stripped.push(pcb::Stripped { id: Id(20), pad: None, layers: vec![pcb::Layer::Copper(1)] });
    b.keepout_kinds.push(pcb::KeepOutKinds { id: Id(30), kinds: vec![pcb::KeptOut::Via], owner: pcb::KeepOutOwner::Board });
    b.own_settings.push(pcb::OwnSettings { id: Id(40) });
    b.options = Some(pcb::BoardOptions { splits: vec![pcb::SplitLine { id: Id(50), a: pt(0, 0), b: pt(1, 1) }], ..Default::default() });
    let mut p = Project::new("P");
    p.boards.push(b.into());
    let dir = scratch("lone-ids");
    let file = save(&p, &dir.join("b.ccpcb")).unwrap();
    assert_eq!(open(&file).unwrap().next_id, 51);
}

#[test]
fn a_pattern_that_lost_copper_in_a_merge_opens_as_tracks() {
    let text = write_board(&tuned_board()).unwrap();
    let less: String = text.lines().filter(|l| !l.starts_with(r#"{"item":{"id":2,"#)).map(|l| format!("{l}\n")).collect();
    let b = read_board(&less).unwrap();
    assert_eq!((b.items.len(), b.tunings.len()), (2, 0));
}

#[test]
fn a_pattern_with_no_members_or_lanes_opens_as_tracks() {
    use crate::tuning::*;
    let mut b = tuned_board();
    b.tunings[0].lanes[0].members.clear();
    b.tunings[0].lanes[0].base = vec![Straight { a: pt(0, 0), b: pt(0, 0), width: 200_000 }];
    let back = read_board(&write_board(&b).unwrap()).unwrap();
    assert_eq!((back.items.len(), back.tunings.len()), (3, 0));
    b.tunings[0].lanes.clear();
    let back = read_board(&write_board(&b).unwrap()).unwrap();
    assert_eq!((back.items.len(), back.tunings.len()), (3, 0));
}

/// Entries of 0.2 named no owner. One goes to the only keepout with its id; with two, neither has it.
#[test]
fn a_keepout_entry_keeps_its_owner_and_an_old_one_gets_the_only_one() {
    use pcb::{KeepOutKinds, KeepOutOwner, KeptOut};
    let area = |id| pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::Copper(0), polygon: Default::default(), kind: pcb::RegionKind::KeepOut } };
    let part = |id, items| pcb::Component { id: Id(id), origin: None, designator: format!("U{id}"), placement: Default::default(), footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into();
    let mut b = pcb::Board { items: vec![area(1).into(), area(2).into()], components: vec![part(10, vec![area(2), area(3)])], ..Default::default() };
    let entry = |id, owner| KeepOutKinds { id: Id(id), kinds: vec![KeptOut::Via], owner };
    b.keepout_kinds = vec![entry(1, KeepOutOwner::Unknown), entry(2, KeepOutOwner::Unknown), entry(3, KeepOutOwner::Unknown)];
    b.own_keepout_kinds();
    assert_eq!(b.keepout_kinds, [entry(1, KeepOutOwner::Board), entry(3, KeepOutOwner::Component(Id(10)))]);
    // Saved and read as written, and the format says an older version would lose whose they are.
    b.keepout_kinds = vec![entry(2, KeepOutOwner::Board), entry(2, KeepOutOwner::Component(Id(10)))];
    let text = write_board(&b).unwrap();
    assert!(text.contains("\"format\":\"ccpcb 6\""), "{text}");
    let back = read_board(&text).unwrap();
    assert_eq!((&back.keepout_kinds, write_board(&back).unwrap()), (&b.keepout_kinds, text));
}

#[test]
fn an_old_boards_entries_go_to_every_copy_of_a_part_and_nothing_else_changes() {
    use pcb::{KeepOutKinds, KeepOutOwner, KeptOut};
    let area = |id| pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::Copper(0), polygon: Default::default(), kind: pcb::RegionKind::KeepOut } };
    let part = |id, footprint: &str, items| pcb::Component { id: Id(id), origin: None, designator: format!("U{id}"), placement: Default::default(), footprint: pcb::Footprint { name: footprint.into(), items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into();
    let entry = |id, owner| KeepOutKinds { id: Id(id), kinds: vec![KeptOut::Via], owner };
    // Id 2 is in two copies of one footprint, 3 in the board and a part, 4 in different footprints,
    // 5 in two copies and on the board's shelf, 6 in two parts whose shapes differ.
    let other = |id| pcb::Item { kind: pcb::Kind::Region { layer: pcb::Layer::Copper(1), polygon: Default::default(), kind: pcb::RegionKind::KeepOut }, ..area(id) };
    let mut b = pcb::Board {
        items: vec![area(1).into(), area(3).into()],
        components: vec![part(10, "ANT", vec![area(2), area(3), area(5), area(6)]), part(11, "ANT", vec![area(2), area(5), other(6)]), part(12, "A", vec![area(4)]), part(13, "B", vec![area(4)])],
        shelved: vec![area(5).into()],
        ..Default::default()
    };
    b.keepout_kinds = [1, 2, 3, 4, 5, 6, 9].map(|id| entry(id, KeepOutOwner::Unknown)).into();
    let old = write_board(&b).unwrap();
    let new = write_board(&read_board(&old).unwrap()).unwrap();
    let rest = |t: &str| t.lines().skip(1).filter(|l| !l.contains("keepout_kinds")).map(String::from).collect::<Vec<_>>();
    assert_eq!(rest(&old), rest(&new));
    assert_eq!(write_board(&read_board(&new).unwrap()).unwrap(), new);
    let copies = [10, 11].map(|c| entry(2, KeepOutOwner::Component(Id(c))));
    assert_eq!(read_board(&new).unwrap().keepout_kinds, [vec![entry(1, KeepOutOwner::Board)], copies.to_vec()].concat());
    assert_eq!(b.own_keepout_kinds(), [Id(3), Id(4), Id(5), Id(6)]);
    // Opening says which were dropped.
    let file = std::env::temp_dir().join(format!("cc-unowned-{}.ccpcb", std::process::id()));
    std::fs::write(&file, &old).unwrap();
    let opened = open(&file);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(opened.unwrap().unowned_kinds.iter().map(|(_, id)| *id).collect::<Vec<_>>(), [Id(3), Id(4), Id(5), Id(6)]);
}

#[test]
fn a_new_footprint_with_ids_of_its_own_keeps_the_kinds_of_the_keepouts_it_still_has() {
    use pcb::{KeepOutKinds, KeepOutOwner, KeptOut};
    let area = |id, layer| pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::Copper(layer), polygon: Default::default(), kind: pcb::RegionKind::KeepOut } };
    let of = |items| pcb::Footprint { items, ..Default::default() };
    let entry = |id, kind| KeepOutKinds { id: Id(id), kinds: vec![kind], owner: KeepOutOwner::Component(Id(1)) };
    // Two alike keep their order, and the one whose layer changed loses its entry.
    let mut all = vec![entry(2, KeptOut::Via), entry(3, KeptOut::Track), entry(4, KeptOut::Via)];
    KeepOutKinds::footprint_replaced(&mut all, Id(1), &of(vec![area(2, 0), area(3, 0), area(4, 1)]), &of(vec![area(12, 0), area(13, 0), area(14, 2)]));
    assert_eq!(all, [entry(12, KeptOut::Via), entry(13, KeptOut::Track)]);
}
