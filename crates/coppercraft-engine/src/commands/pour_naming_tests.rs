use crate::Session;
use coppercraft_model::pcb;
use serde_json::json;

#[test]
fn a_new_pour_takes_the_next_name_above_every_pour_in_use() {
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    let area = json!([["2mm", "2mm"], ["10mm", "2mm"], ["10mm", "10mm"], ["2mm", "10mm"]]);
    let add = |s: &mut Session, name: Option<&str>| {
        let mut p = json!({"layer": "top", "points": area.clone(), "settings": {"remove_islands": false}});
        if let Some(name) = name {
            p["name"] = json!(name);
        }
        let id = s.run("pcb.pour.add", p).unwrap()["id"].as_u64().unwrap();
        let pcb::Kind::Pour(pour) = &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind else { unreachable!() };
        (id, pour.name.clone())
    };
    let (first, name) = add(&mut s, None);
    assert_eq!(name, "Polygon 1");
    assert_eq!(add(&mut s, None).1, "Polygon 2");
    s.run("pcb.pour.remove", json!({"board": 0, "id": first})).unwrap();
    assert_eq!(add(&mut s, None).1, "Polygon 3", "no two pours share a name after a delete");
    assert_eq!(add(&mut s, Some("GND plane")).1, "GND plane", "a given name is left alone");
    assert_eq!(add(&mut s, None).1, "Polygon 4");
    let (shelved, _) = add(&mut s, None);
    s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [shelved]})).unwrap();
    assert_eq!(add(&mut s, None).1, "Polygon 6", "a shelved pour's name is still in use");
}
