//! Fabrication output from a [`Board`]: Gerber X2 (RS-274X) copper, mask, paste, legend and
//! profile layers, Excellon drill files and a Gerber job file.

mod collect;
mod drill;
mod gbr;
pub mod read;
mod silkclip;
#[cfg(test)]
mod tests;

use coppercraft_geom::{Coord, mm, pt};
use coppercraft_model::expansion::{MASK_GROWTH, PASTE_GROWTH};
use coppercraft_model::pcb::Board;
use gbr::Gerber;
/// The flattened board the writers work from, for other exporters (IPC-2581).
pub use collect::{Collected, collect};
pub use collect::{blind_warning, fab_warnings, import_warnings, check_vias, via_span};
/// Board text, fab drawing tables and drills live in coppercraft-shapes, shared with the views and checks.
pub use coppercraft_shapes::{Drill, drills, font, span_name, table, ttf};
pub use gbr::{Ap, Attr, Prim};
pub use collect::Opener;
pub use silkclip::{Cut, silk_cuts, silk_warnings};
use std::path::{Path, PathBuf};
use rayon::prelude::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Mechanical layers left out of the default plot, as Altium's fab outputs leave them off: the
/// assembly drawing (13, where KiCad's F.Fab imports to), the board-edge marks in edge-connector
/// footprints (14) and the courtyards (15, and 16 for bottom-side parts). Mechanical 16 is also a
/// layer people draw on, so it is left out only when everything on it comes from footprints.
pub const NOT_FAB: [u8; 4] = [13, 14, 15, 16];

#[derive(Debug, Clone)]
pub struct Options {
    /// File name stem; empty means the board name.
    pub stem: String,
    /// Solder mask opening growth per side, for a pad no `SolderMaskExpansion` rule's scope matches.
    pub mask_expansion: Coord,
    /// Paste opening growth per side, for a pad no `PasteMaskExpansion` rule's scope matches.
    pub paste_expansion: Coord,
    /// Line width of the board profile.
    pub profile_width: Coord,
    /// Mechanical layers to plot, by number. None plots every mechanical layer that has objects on
    /// it (Altium's "Used On") except the assembly drawing (13), board-edge marks (14) and
    /// courtyards (15, 16), which a fab does not build; list them to plot them. 16 is plotted when
    /// the board has its own objects there, not only bottom-side parts' courtyards. Mechanical 9 (V-score) is written as `V_Score`, the rest as
    /// `Mechanical_<n>`; Mechanical 10 (outline marks) always goes in the profile.
    pub mechanical: Option<Vec<u8>>,
    /// Write coordinates from the board's absolute zero instead of its user origin
    /// (`BoardOptions::origin`, Edit > Origin > Set). Altium's Gerbers are relative to the user
    /// origin, so that is the default.
    pub absolute: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { stem: String::new(), mask_expansion: MASK_GROWTH, paste_expansion: PASTE_GROWTH, profile_width: mm(0.1), mechanical: None, absolute: false }
    }
}

/// Write every output file into `dir` (created if missing) and return their paths.
pub fn export(board: &Board, dir: &Path, opts: &Options) -> Result<Vec<PathBuf>, Error> {
    std::fs::create_dir_all(dir)?;
    let mut paths = vec![];
    for (name, text) in render(board, opts) {
        let p = dir.join(name);
        std::fs::write(&p, text)?;
        paths.push(p);
    }
    Ok(paths)
}

fn layer_file(prims: &[(Prim, Attr)], attrs: &[String]) -> String {
    let mut g = Gerber::new();
    // Regions first: their clear-polarity holes must not erase tracks and pads drawn later.
    for (p, a) in prims.iter().filter(|p| matches!(p.0, Prim::Region(_))) {
        g.add(p, a);
    }
    for (p, a) in prims.iter().filter(|p| !matches!(p.0, Prim::Region(_))) {
        g.add(p, a);
    }
    g.finish(attrs)
}

fn plain(prims: &[Prim], func: Option<&'static str>) -> Vec<(Prim, Attr)> {
    prims.iter().map(|p| (p.clone(), Attr { func, ..Default::default() })).collect()
}

/// A Gerber or drill file, with what the job file says of it.
#[derive(Debug, Clone)]
pub struct Plot {
    pub name: String,
    pub text: String,
    function: String,
    polarity: Option<&'static str>,
}

/// All output files as `(file name, contents)`, without touching the disk.
pub fn render(board: &Board, opts: &Options) -> Vec<(String, String)> {
    let plots = plot(board, opts);
    let job = job(board, &opts.stem, &plots.iter().collect::<Vec<_>>());
    plots.into_iter().map(|p| (p.name, p.text)).chain([job]).collect()
}

/// The start of every file name: `stem`, or the board's name when it is empty.
fn stem_of(board: &Board, stem: &str) -> String {
    let stem = if stem.is_empty() { &board.name } else { stem };
    // Fab upload tools (JLCPCB, PCBWay) choke on spaces and odd characters in file names.
    let stem: String = stem.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    if stem.is_empty() { "board".to_string() } else { stem }
}

/// The Gerber layers, then the drill files: all of [`render`] but the job file.
pub fn plot(board: &Board, opts: &Options) -> Vec<Plot> {
    let stem = stem_of(board, &opts.stem);
    let mut c = collect::collect(board, opts);
    if let Some(o) = board.options.as_ref().map(|o| o.origin).filter(|o| !opts.absolute && (o.x, o.y) != (0, 0)) {
        c.shift(pt(-o.x, -o.y));
    }
    let n = c.copper.len();
    // The job file names a layer's kind only: "Copper" of "Copper,L1,Top".
    let gerber = |suffix: &str, text: String, function: &str, polarity: &'static str| Plot { name: format!("{stem}-{suffix}.gbr"), text, function: function.split(',').next().unwrap_or("").into(), polarity: Some(polarity) };
    let copper = || c.copper.par_iter().enumerate().map(|(i, prims)| {
        let (suffix, side) = match i {
            0 => ("F_Cu".to_string(), "Top"),
            i if i == n - 1 => ("B_Cu".to_string(), "Bot"),
            i => (format!("In{i}_Cu"), "Inr"),
        };
        let function = format!("Copper,L{},{side}", i + 1);
        gerber(&suffix, layer_file(prims, &[format!("FileFunction,{function}"), "FilePolarity,Positive".into()]), &function, "Positive")
    }).collect::<Vec<_>>();
    let sides = ["F", "B"];
    let words = ["Top", "Bot"];
    let push = |files: &mut Vec<_>, suffix: &str, prims: &[Prim], function: String, pol: &'static str| {
        let func = function.starts_with("Profile").then_some("Profile");
        let text = layer_file(&plain(prims, func), &[format!("FileFunction,{function}"), format!("FilePolarity,{pol}")]);
        files.push(gerber(suffix, text, &function, pol));
    };
    let others = || {
        let mut files = vec![];
        for s in 0..2 {
            push(&mut files, &format!("{}_Mask", sides[s]), &c.mask[s], format!("Soldermask,{}", words[s]), "Negative");
            push(&mut files, &format!("{}_Paste", sides[s]), &c.paste[s], format!("Paste,{}", words[s]), "Positive");
            // Silk is clipped off the mask openings, as a fab would do (silk_warnings says where),
            // unless the board says to keep it there.
            let function = format!("Legend,{}", words[s]);
            let mask = if board.silk_over_mask { &[][..] } else { &c.mask[s][..] };
            let text = silkclip::clipped_file(&c.silk[s], mask, &[format!("FileFunction,{function}"), "FilePolarity,Positive".into()]);
            files.push(gerber(&format!("{}_Silkscreen", sides[s]), text, &function, "Positive"));
        }
        push(&mut files, "Edge_Cuts", &c.edge, "Profile,NP".into(), "Positive");
        // Mechanical layers in use, or the ones asked for. A panel's V-score lines (Mechanical 9)
        // get the name the fab's scoring machine looks for.
        for (n, prims) in &c.mech {
            let wanted = match &opts.mechanical {
                Some(l) => l.contains(n),
                None => !NOT_FAB.contains(n) || (*n == 16 && c.free_mech.contains(n)),
            };
            if prims.is_empty() || !wanted {
                continue;
            }
            let (name, function) = if *n == 9 { ("V_Score".to_string(), "Other,V-Score".to_string()) } else { (format!("Mechanical_{n}"), format!("Other,Mechanical {n}")) };
            push(&mut files, &name, prims, function, "Positive");
        }
        files
    };
    let (mut files, others) = rayon::join(copper, others);
    files.extend(others);
    files.extend(drill::files(&c.drills, n).into_iter().map(|(suffix, function, text)| Plot { name: format!("{stem}-{suffix}.drl"), text, function: format!("{function},Drill"), polarity: None }));
    files
}

/// The Gerber job file for `files`, as (file name, contents): the board, its stackup and what each
/// file is.
pub fn job(board: &Board, stem: &str, files: &[&Plot]) -> (String, String) {
    let stem = stem_of(board, stem);
    let mut bbox = coppercraft_geom::Rect::EMPTY;
    for e in board.outline.iter() {
        match e {
            coppercraft_model::pcb::Edge::Line { a, b } => {
                bbox.add(*a);
                bbox.add(*b);
            }
            coppercraft_model::pcb::Edge::Arc { arc } => bbox = bbox.union(arc.bbox()),
        }
    }
    let (w, h) = if bbox.is_empty() { (0.0, 0.0) } else { (coppercraft_geom::to_mm(bbox.width()), coppercraft_geom::to_mm(bbox.height())) };
    let thickness: Coord = board.thickness();
    let fab = board.fab.clone().unwrap_or_default();
    // The job file spec's finish names.
    let finish = match fab.finish.as_str() {
        "HASL" => "HAL SnPb",
        "HASL lead-free" => "HAL lead-free",
        "Immersion silver" => "Immersion Silver",
        "Immersion tin" => "Immersion Tin",
        f => f,
    };
    let mut stackup = vec![serde_json::json!({"Type": "Legend", "Color": fab.silk, "Name": "Top Silkscreen"}), serde_json::json!({"Type": "SolderPaste", "Name": "Top Paste"})];
    let masks = board.stack.layers.iter().any(|l| l.kind == coppercraft_model::pcb::StackKind::SolderMask);
    if !masks {
        stackup.push(serde_json::json!({"Type": "SolderMask", "Color": fab.mask, "Thickness": 0.01, "Name": "Top Solder Mask"}));
    }
    for l in &board.stack.layers {
        use coppercraft_model::pcb::StackKind as K;
        let t = coppercraft_geom::to_mm(l.thickness);
        stackup.push(match l.kind {
            K::Signal | K::Plane => serde_json::json!({"Type": "Copper", "Thickness": t, "Name": l.name}),
            K::Dielectric => {
                let mut d = serde_json::json!({"Type": "Dielectric", "Thickness": t, "Material": if l.material.is_empty() { "FR4" } else { l.material.as_str() }, "Name": l.name});
                if let Some(dk) = l.dielectric_constant {
                    d["DielectricConstant"] = dk.into();
                }
                d
            }
            K::SolderMask => serde_json::json!({"Type": "SolderMask", "Color": fab.mask, "Thickness": t, "Name": l.name}),
            // Legend and paste are listed once a side, outside the stack loop.
            K::Overlay | K::Paste => continue,
        });
    }
    if !masks {
        stackup.push(serde_json::json!({"Type": "SolderMask", "Color": fab.mask, "Thickness": 0.01, "Name": "Bottom Solder Mask"}));
    }
    stackup.push(serde_json::json!({"Type": "SolderPaste", "Name": "Bottom Paste"}));
    stackup.push(serde_json::json!({"Type": "Legend", "Color": fab.silk, "Name": "Bottom Silkscreen"}));
    let list: Vec<serde_json::Value> = files.iter().map(|f| {
        let mut v = serde_json::json!({"Path": f.name, "FileFunction": f.function});
        if let Some(p) = f.polarity {
            v["FilePolarity"] = p.into();
        }
        v
    }).collect();
    let v = serde_json::json!({
        "Header": {"GenerationSoftware": {"Vendor": "CopperCraft", "Application": "CopperCraft", "Version": env!("CARGO_PKG_VERSION")}},
        "GeneralSpecs": {
            "ProjectId": {"Name": stem},
            "Size": {"X": w, "Y": h},
            "LayerNumber": coppercraft_shapes::Copper::of(board).count(),
            "BoardThickness": coppercraft_geom::to_mm(thickness),
            "Finish": finish,
        },
        "FilesAttributes": list,
        "MaterialStackup": stackup,
    });
    (format!("{stem}-job.gbrjob"), serde_json::to_string_pretty(&v).unwrap_or_default())
}
