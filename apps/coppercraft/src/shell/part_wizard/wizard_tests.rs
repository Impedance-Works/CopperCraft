use super::*;

#[test]
fn a_looked_up_soic_fills_its_body_size() {
    let mut w = Wizard::default();
    w.fill_from_hit(&json!({"mpn": "A123", "manufacturer": "Maker", "package": "SOIC-8_3.9x4.9mm", "lcsc": "C1"}));
    assert_eq!(w.generator_name(), "soic");
    assert_eq!((w.vals["body_w"].as_str(), w.vals["body_l"].as_str()), ("3.9", "4.9"));
    let dims = &w.params()["footprint"]["dims"];
    assert_eq!((dims["body_w"].clone(), dims["body_l"].clone()), (json!(3.9), json!(4.9)));
    assert_eq!(dims["pins"], json!(8));
}

#[test]
fn a_part_read_back_keeps_its_parameters_library_and_file() {
    let p = json!({
        "mpn": "X",
        "pins_csv": "1, A",
        "params": [{"name": "LCSC", "value": "C220679"}],
        "library": "Shared",
        "file": "shared.cclib",
        "footprint": {"generator": "soic", "pins": 8}
    });
    let w = Wizard::from_params(&p);
    assert!(w.params.contains("LCSC = C220679"), "parameters come back: {:?}", w.params);
    assert_eq!((w.library.as_str(), w.file.as_str()), ("Shared", "shared.cclib"));
    let back = w.params();
    assert_eq!(back["params"], json!([{"name": "LCSC", "value": "C220679"}]));
    assert_eq!(back["library"], "Shared");
    assert_eq!(back["file"], "shared.cclib");
}
