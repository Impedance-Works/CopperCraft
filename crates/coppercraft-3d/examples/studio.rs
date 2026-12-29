//! Takes studio pictures of the first board of a command script, for the Home page and for
//! looking at the lighting: `cargo run -p coppercraft-3d --example studio -- design.json out-dir name`
//! writes `name-card.pam`, and with `all` after the name also `name.ppm` (the stage), `name.pgm` (its
//! tracks) and `name.txt` (the main chip). With `mesh` it writes only the meshes, for Blender:
//! `name.json` says what is in `name.bin`. A saved project (`.ccprj`) does instead of a script, and
//! with `count` it says what the scene is made of and how long that took.

use coppercraft_3d::studio::{Picture, Shot, take};
use coppercraft_3d::{Board3d, What};
use std::{error::Error, fs, path::Path, time::Instant};

/// Every piece's points, normals and triangles, one piece after another as 32-bit numbers in mm.
fn write_meshes(scene: &Board3d, to: &Path) -> Result<(), Box<dyn Error>> {
    let (mut data, mut pieces) = (Vec::<u8>::new(), vec![]);
    for piece in &scene.pieces {
        let mesh = piece.world();
        let what = match piece.what {
            What::Board(m) => format!("{m:?}"),
            What::Body(i) => scene.bodies[i].designator.clone(),
        };
        let normals = if mesh.normals.len() == mesh.positions.len() { &mesh.normals[..] } else { &[] };
        for v in mesh.positions.iter().chain(normals) {
            data.extend([v.x, v.y, v.z].into_iter().flat_map(|n| (n as f32).to_le_bytes()));
        }
        data.extend(mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
        pieces.push(serde_json::json!({"what": what, "rgb": [piece.color.0, piece.color.1, piece.color.2], "vertices": mesh.positions.len(), "normals": normals.len(), "triangles": mesh.triangles.len()}));
    }
    let (min, max) = (scene.bounds.min, scene.bounds.max);
    fs::write(to.with_extension("bin"), data)?;
    fs::write(to.with_extension("json"), serde_json::json!({"pieces": pieces, "min": [min.x, min.y, min.z], "max": [max.x, max.y, max.z]}).to_string())?;
    Ok(())
}

/// The project the command script `script` makes.
fn made_by(script: &str, dir: &str, name: &str) -> Result<coppercraft_model::Project, Box<dyn Error>> {
    let mut session = coppercraft_engine::session();
    let scratch = Path::new(dir).join("project").join(name);
    fs::create_dir_all(&scratch)?;
    for mut step in serde_json::from_slice::<Vec<serde_json::Value>>(&fs::read(script)?)? {
        let command = step["command"].as_str().unwrap_or_default();
        let template = command == "project.add_template" && step["params"]["kind"] == "outjob";
        if command.starts_with("export.") || command == "outjob.run" || template {
            continue;
        }
        // Some steps need a saved project: it goes in the output folder, not beside the script.
        if command == "project.save" {
            step["params"]["path"] = scratch.join(format!("{name}.ccprj")).to_string_lossy().into();
        }
        session.run_script(&serde_json::json!([step]))?;
    }
    Ok(session.project.clone())
}

/// Triangles by what they are of, placed and with each shared mesh once.
fn count(scene: &Board3d) {
    let mut seen = std::collections::HashSet::new();
    let mut sums = std::collections::BTreeMap::<String, [usize; 3]>::new();
    for p in &scene.pieces {
        let what = match p.what {
            What::Board(m) => format!("{m:?}"),
            What::Body(i) => if scene.bodies[i].bottom { "parts below" } else { "parts on top" }.into(),
        };
        let sum = sums.entry(what).or_default();
        let n = p.mesh.triangles.len();
        sum[0] += 1;
        sum[1] += n;
        sum[2] += if seen.insert(std::sync::Arc::as_ptr(&p.mesh)) { n } else { 0 };
    }
    println!("{:>14} {:>8} {:>10} {:>10}", "", "pieces", "triangles", "once each");
    sums.iter().for_each(|(what, [pieces, all, once])| println!("{what:>14} {pieces:>8} {all:>10} {once:>10}"));
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [script, dir, name, ..] = &args[..] else { return Err("give a script, a folder and a name".into()) };
    let project = if script.ends_with(".ccprj") { coppercraft_model::file::open(Path::new(script))? } else { made_by(script, dir, name)? };
    let start = Instant::now();
    let board = project.boards.first().ok_or("the script makes no board")?;
    let scene = coppercraft_3d::build(board, &coppercraft_models::StepModels::for_display(&project));
    println!("scene {:.1} s", start.elapsed().as_secs_f32());
    if args.get(3).is_some_and(|a| a == "count") {
        count(&scene);
        return Ok(());
    }
    if args.get(3).is_some_and(|a| a == "mesh") {
        return write_meshes(&scene, &Path::new(dir).join(name));
    }
    let quick = std::env::var_os("STUDIO_QUICK").is_some();
    let shot = |s: Shot| if quick { Shot { width: s.width / 2, height: s.height / 2, ..s } } else { s };
    let out = |end: &str| Path::new(dir).join(format!("{name}{end}"));
    let photo = |s: Shot| take(&scene, board, &shot(s)).ok_or("there is nothing to show");
    if args.get(3).is_some_and(|a| a == "all") {
        let start = Instant::now();
        let Picture { width, height, rgba, tracks, chip } = photo(Shot::STAGE)?;
        println!("stage {:.1} s", start.elapsed().as_secs_f32());
        let rgb = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]);
        fs::write(out(".ppm"), format!("P6 {width} {height} 255\n").into_bytes().into_iter().chain(rgb).collect::<Vec<u8>>())?;
        fs::write(out(".pgm"), [format!("P5 {width} {height} 255\n").as_bytes(), &tracks].concat())?;
        fs::write(out(".txt"), format!("{:.4} {:.4}\n", chip.0, chip.1))?;
    }
    let start = Instant::now();
    let card = photo(Shot::CARD)?;
    println!("card {:.1} s", start.elapsed().as_secs_f32());
    let head = format!("P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", card.width, card.height);
    fs::write(out("-card.pam"), [head.as_bytes(), &card.rgba].concat())?;
    Ok(())
}
