//! A small KiCad 10 project with one of each kind of object, for the tests of saving.

use std::path::{Path, PathBuf};

/// The id of the `n`th object.
pub fn uid(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

fn part(first: u32, designator: &str, lib: &str, side: &str, at: &str, turn: u32) -> String {
    let (mirror, u) = (if side == "B" { "\n\t\t\t\t(justify mirror)" } else { "" }, |k: u32| uid(first + k));
    let field = |k: u32, name: &str, value: &str, layer: &str, y: &str, hide: &str| {
        format!("\t\t(property \"{name}\" \"{value}\"\n\t\t\t(at 0 {y} {turn})\n\t\t\t(layer \"{side}.{layer}\")\n{hide}\t\t\t(uuid \"{}\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t\t(thickness 0.15)\n\t\t\t\t){mirror}\n\t\t\t)\n\t\t)\n", u(k))
    };
    let pad = |k: u32, name: &str, x: &str, net: &str| {
        format!("\t\t(pad \"{name}\" smd roundrect\n\t\t\t(at {x} 0 {turn})\n\t\t\t(size 1 1.45)\n\t\t\t(layers \"{side}.Cu\" \"{side}.Mask\" \"{side}.Paste\")\n\t\t\t(roundrect_rratio 0.25)\n\t\t\t(net \"{net}\")\n\t\t\t(pintype \"passive\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", u(k))
    };
    let line = |k: u32, y: &str| format!("\t\t(fp_line\n\t\t\t(start -0.25 {y})\n\t\t\t(end 0.25 {y})\n\t\t\t(stroke\n\t\t\t\t(width 0.12)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t\t(layer \"{side}.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", u(k));
    [
        format!("\t(footprint \"{lib}\"\n\t\t(layer \"{side}.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {at}{})\n\t\t(descr \"0805, not ours\")\n\t\t(tags \"resistor\")\n", u(0), if turn == 0 { String::new() } else { format!(" {turn}") }),
        field(1, "Reference", designator, "SilkS", "-1.65", ""),
        field(2, "Value", "10k", "Fab", "1.65", ""),
        field(3, "Datasheet", "", "Fab", "0", "\t\t\t(hide yes)\n"),
        field(4, "Description", "Resistor", "Fab", "0", "\t\t\t(hide yes)\n"),
        "\t\t(attr smd)\n".into(),
        line(5, "-0.735"),
        line(6, "0.735"),
        pad(7, "1", "-0.9125", "GND"),
        pad(8, "2", "0.9125", "/A"),
        "\t\t(embedded_fonts no)\n\t)\n".into(),
    ].concat()
}

/// A teardrop, to which KiCad gives no id.
fn teardrop(a: &str, b: &str, c: &str) -> String {
    let pts = format!("(pts\n\t\t\t\t(xy {a}) (xy {b}) (xy {c})\n\t\t\t)");
    format!("\t(zone\n\t\t(net \"/A\")\n\t\t(layer \"F.Cu\")\n\t\t(hatch edge 0.5)\n\t\t(priority 30000)\n\t\t(attr\n\t\t\t(teardrop\n\t\t\t\t(type padvia)\n\t\t\t)\n\t\t)\n\t\t(connect_pads yes\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.0254)\n\t\t(fill yes\n\t\t\t(island_removal_mode 1)\n\t\t)\n\t\t(polygon\n\t\t\t{pts}\n\t\t)\n\t\t(filled_polygon\n\t\t\t(layer \"F.Cu\")\n\t\t\t{pts}\n\t\t)\n\t)\n")
}

/// The board: two parts, one of them on the bottom, and what is between them.
pub fn board() -> String {
    let line = |k: u32, a: &str, b: &str| format!("\t(gr_line\n\t\t(start {a})\n\t\t(end {b})\n\t\t(stroke\n\t\t\t(width 0.05)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)\n", uid(k));
    [
        "(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(9 \"F.Adhes\" user \"F.Adhesive\")\n\t\t(11 \"B.Adhes\" user \"B.Adhesive\")\n\t\t(13 \"F.Paste\" user)\n\t\t(15 \"B.Paste\" user)\n\t\t(5 \"F.SilkS\" user \"F.Silkscreen\")\n\t\t(7 \"B.SilkS\" user \"B.Silkscreen\")\n\t\t(1 \"F.Mask\" user)\n\t\t(3 \"B.Mask\" user)\n\t\t(25 \"Edge.Cuts\" user)\n\t\t(27 \"Margin\" user)\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n\t\t(29 \"B.CrtYd\" user \"B.Courtyard\")\n\t\t(35 \"F.Fab\" user)\n\t\t(33 \"B.Fab\" user)\n\t)\n\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(allow_soldermask_bridges_in_footprints no)\n\t)\n".to_string(),
        part(100, "R1", "Resistor_SMD:R_0805_2012Metric", "F", "110 105", 0),
        part(200, "R2", "Resistor_SMD:R_0805_2012Metric", "B", "120 110", 90),
        line(1, "100 100", "130 100"),
        line(2, "130 100", "130 120"),
        line(3, "130 120", "100 120"),
        line(4, "100 120", "100 100"),
        format!("\t(gr_text \"Rev  1\"\n\t\t(at 103 118 0)\n\t\t(layer \"F.SilkS\")\n\t\t(uuid \"{}\")\n\t\t(effects\n\t\t\t(font\n\t\t\t\t(size 1 1)\n\t\t\t\t(thickness 0.15)\n\t\t\t)\n\t\t\t(justify left bottom)\n\t\t)\n\t)\n", uid(5)),
        format!("\t(segment\n\t\t(start 110.9125 105)\n\t\t(end 114 105)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", uid(6)),
        format!("\t(arc\n\t\t(start 114 105)\n\t\t(mid 115.414214 105.585786)\n\t\t(end 116 107)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", uid(7)),
        format!("\t(via\n\t\t(at 116 107)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", uid(8)),
        format!("\t(zone\n\t\t(net \"GND\")\n\t\t(layer \"B.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"ground\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0.2)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(fill yes\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 101 101) (xy 108 101) (xy 108 108) (xy 101 108)\n\t\t\t)\n\t\t)\n\t\t(filled_polygon\n\t\t\t(layer \"B.Cu\")\n\t\t\t(pts\n\t\t\t\t(xy 101 101) (xy 108 101) (xy 108 108) (xy 101 108)\n\t\t\t)\n\t\t)\n\t)\n", uid(9)),
        teardrop("110.9125 104.6", "112 105", "110.9125 105.4"),
        teardrop("115.7 107", "115 106", "115.9 106.8"),
        // KiCad itself has written files in which two objects have one id.
        format!("\t(gr_circle\n\t\t(center 125 115)\n\t\t(end 126 115)\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type solid)\n\t\t)\n\t\t(fill no)\n\t\t(layer \"F.Fab\")\n\t\t(uuid \"{}\")\n\t)\n", uid(11)).repeat(2),
        format!("\t(group \"pair\"\n\t\t(uuid \"{}\")\n\t\t(members \"{}\" \"{}\")\n\t)\n", uid(10), uid(6), uid(7)),
        "\t(embedded_fonts no)\n)\n".into(),
    ].concat()
}

/// A schematic with one label, and a sheet symbol for each of the files `below`.
pub fn sheet(first: u32, below: &[&str]) -> String {
    let symbols: Vec<String> = below.iter().zip(1..).map(|(file, k)| {
        let field = |name: &str, value: &str, y: u32| format!("\t\t(property \"{name}\" \"{value}\"\n\t\t\t(at 50 {y} 0)\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1.27 1.27)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n");
        format!("\t(sheet\n\t\t(at 50 {})\n\t\t(size 20 10)\n\t\t(stroke\n\t\t\t(width 0.1524)\n\t\t\t(type solid)\n\t\t)\n\t\t(fill\n\t\t\t(color 0 0 0 0.0000)\n\t\t)\n\t\t(uuid \"{}\")\n{}{}\t)\n", 30 * k, uid(first + k), field("Sheetname", &format!("Below {k}"), 30 * k - 1), field("Sheetfile", file, 30 * k + 11))
    }).collect();
    format!("(kicad_sch\n\t(version 20260306)\n\t(generator \"eeschema\")\n\t(generator_version \"10.0\")\n\t(uuid \"{}\")\n\t(paper \"A4\")\n\t(lib_symbols)\n\t(text \"note  {first}\"\n\t\t(exclude_from_sim no)\n\t\t(at 20 20 0)\n\t\t(effects\n\t\t\t(font\n\t\t\t\t(size 1.27 1.27)\n\t\t\t)\n\t\t)\n\t\t(uuid \"{}\")\n\t)\n{}\t(sheet_instances\n\t\t(path \"/\"\n\t\t\t(page \"1\")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)\n", uid(first), uid(first + 90), symbols.concat())
}

/// Write the project into a new folder in `dir`. Returns the path of its project file.
pub fn project(dir: &Path) -> PathBuf {
    let dir = dir.join("project");
    let put = |name: &str, text: &str| {
        let to = dir.join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    };
    put("small.kicad_pcb", &board());
    put("small.kicad_sch", &sheet(1000, &["sub/below.kicad_sch"]));
    put("sub/below.kicad_sch", &sheet(2000, &[]));
    put("small.kicad_pro", "{\n  \"meta\": {\n    \"filename\": \"small.kicad_pro\",\n    \"version\": 3\n  },\n  \"unknown\":   [1, 2.50]\n}\n");
    put("small.kicad_dru", "(version 1)\n# a note\n");
    put("fp-lib-table", "(fp_lib_table\n  (version 7)\n  (lib (name \"own\")(type \"KiCad\")(uri \"${KIPRJMOD}/own.pretty\")(options \"\")(descr \"\"))\n)\n");
    put("own.pretty/one.kicad_mod", "(footprint \"one\" (version 20260206) (generator \"pcbnew\") (layer \"F.Cu\"))\n");
    put("notes.txt", "not of the project\n");
    dir.join("small.kicad_pro")
}
