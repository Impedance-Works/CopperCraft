//! Takes studio pictures of the first board of a command script, for the Home page and for
//! looking at the lighting: `cargo run -p coppercraft-3d --example studio -- design.json out-dir name`
//! writes `name.ppm` (the stage), `name.pgm` (its tracks), `name-card.pam` and `name.txt` (the main chip).

use coppercraft_3d::studio::{Picture, Shot, take};
use std::{error::Error, fs, path::Path, time::Instant};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [script, dir, name, ..] = &args[..] else { return Err("give a script, a folder and a name".into()) };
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
    let board = session.project.boards.first().ok_or("the script makes no board")?;
    let scene = coppercraft_3d::build(board, &coppercraft_models::StepModels::new(&session.project));
    let quick = std::env::var_os("STUDIO_QUICK").is_some();
    let shot = |s: Shot| if quick { Shot { width: s.width / 2, height: s.height / 2, ..s } } else { s };
    let out = |end: &str| Path::new(dir).join(format!("{name}{end}"));
    let start = Instant::now();
    let photo = |s: Shot| take(&scene, board, &shot(s)).ok_or("there is nothing to show");
    let Picture { width, height, rgba, tracks, chip } = photo(Shot::STAGE)?;
    println!("stage {:.1} s", start.elapsed().as_secs_f32());
    let rgb = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]);
    fs::write(out(".ppm"), format!("P6 {width} {height} 255\n").into_bytes().into_iter().chain(rgb).collect::<Vec<u8>>())?;
    fs::write(out(".pgm"), [format!("P5 {width} {height} 255\n").as_bytes(), &tracks].concat())?;
    fs::write(out(".txt"), format!("{:.4} {:.4}\n", chip.0, chip.1))?;
    let start = Instant::now();
    let card = photo(Shot::CARD)?;
    println!("card {:.1} s", start.elapsed().as_secs_f32());
    let head = format!("P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", card.width, card.height);
    fs::write(out("-card.pam"), [head.as_bytes(), &card.rgba].concat())?;
    Ok(())
}
