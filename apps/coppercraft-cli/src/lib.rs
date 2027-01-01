//! coppercraft-cli: the same commands as the app, without a window. The installed app is also this program when
//! started by this name, so the packages carry the engine once.

mod settings;
mod setup;

use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = concat!("coppercraft-cli <command>

  run <script.json> [--open <project>] [--save <project>] [--overwrite] [--strict] [--timing]
        run a command script (a JSON array of {command, params}). After `N steps ok` comes one
        line for each sch.erc, pcb.drc or design.check step that found errors or warnings.
        --strict exits 1 when such a step found errors or design.check is not ready (the
        project is still saved); --timing prints the time to open, to run each step and to
        save to stderr
  do <command> [params-json] [--open <project>] [--save <project>] [--overwrite]
        run one command
  commands [--json]          list every command (with example params as JSON)
  netlist <project>          the schematic's nets
  convert <x.PrjPcb|x.SchDoc|x.PcbDoc|x.kicad_pro|x.kicad_pcb|x.kicad_sch> <out-dir> [--overwrite]
        import an Altium or KiCad design and write it as a .ccprj project in <out-dir>
        (a KiCad design keeps its KiCad files beside the project for a later export)
  lib import-kicad <symbols.kicad_sym> <footprints.pretty>... [--out <library.cclib>] [--only <name>]... [--footprint <name>]
        convert a KiCad symbol library and its footprint folders into one unverified .cclib file
        (--out defaults to ./<symbol library name>.cclib; --only picks symbols by name; --footprint forces one footprint)
  lib import-altium <x.SchLib|x.PcbLib|x.IntLib|x.SchDoc|x.PcbDoc|x.PrjPcb>... [--out <library.cclib>] [--only <name>]...
        convert Altium libraries, or the parts placed in a design, into one unverified .cclib file
        (each footprint stored once; --out defaults to ./<first file name>.cclib; --only picks symbols)
  lib generate --out <dir> [--only <prefix>]...
        write CopperCraft's standard parts library (one .cclib per family, library.json, README)
        into <dir>, generated from parameters so it rebuilds byte for byte (--only passives/ ...)
  compare <ours-dir> <reference-dir> [--json] [--xor-mm2 <n>] [--dpi <n>]
        compare two sets of output files (PDF pixels, Gerber and drill shapes, apertures and X2
        attributes, BOM and pick-and-place CSV rows, netlists); prints counts and pass/fail only,
        exits 1 when anything differs
  merge-driver <base> <ours> <theirs>
        git's merge driver for .ccprj/.ccsch/.ccpcb: merges objects by id, writes <ours>
  mcp [--project <project>] [--all] [--attach [--port <port>]]
        serve MCP over stdio for agents. It lists five tools, and every command runs through
        them; --all lists each command as its own tool too. Without a window by default;
        --attach drives the open CopperCraft window instead, so you watch each command land
        and can undo it there (--port picks the window, default the last one)
  mcp setup [--print] [--remove] [--yes] [--tool <name>]...
        add that server to the AI tools on this computer (Claude Code, Claude Desktop, Codex,
        Cursor, VS Code, Gemini CLI, opencode): shows each change and asks first. --print only
        shows the settings to copy, --remove takes them out again, --yes does not ask
  --version                  the version of CopperCraft

A <project> is a .ccprj (its .ccsch/.ccpcb documents sit beside it); --save also takes a
folder. --open also reads a lone .ccsch/.ccpcb. --save and convert replace an existing
project that was not the one opened only with --overwrite.

CopperCraft is free software under ", env!("CARGO_PKG_LICENSE"), ", without any warranty.
Source code: ", env!("CARGO_PKG_REPOSITORY"), "
");

/// Whether this process was started as `coppercraft-cli` (a link to the app, or a copy of it).
pub fn called() -> bool {
    std::env::args_os().next().is_some_and(|a| is_name(&a))
}

fn is_name(program: &std::ffi::OsStr) -> bool {
    std::path::Path::new(program).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("coppercraft-cli"))
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Pull `--name value` or `--name=value` out of the arguments.
fn flag(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let eq = format!("{name}=");
    if let Some(i) = args.iter().position(|a| a.starts_with(&eq)) {
        let value = args.remove(i);
        let value = value[eq.len()..].to_string();
        return if value.is_empty() { Err(format!("{name} needs a value: write `{name} <value>`, or leave {name} out")) } else { Ok(Some(value)) };
    }
    let Some(i) = args.iter().position(|a| a == name) else { return Ok(None) };
    args.remove(i);
    if args.get(i).is_none_or(|v| v.starts_with("--")) {
        return Err(format!("{name} needs a value: write `{name} <value>`, or leave {name} out"));
    }
    Ok(Some(args.remove(i)))
}

/// Refuse arguments beyond the `used` a command takes, naming a leftover option when there is one.
fn no_extra(cmd: &str, args: &[String], used: usize, takes: &str) -> Result<(), String> {
    let Some(extra) = args.get(used) else { return Ok(()) };
    let a = args.iter().skip(1).find(|a| a.starts_with("--")).unwrap_or(extra);
    Err(format!("{cmd} does not take `{a}`: use {takes}"))
}

/// Refuse what a command does not take, rather than letting a mistyped option do nothing.
fn check_extra(cmd: &str, args: &[String]) -> Result<(), String> {
    let (used, takes) = match cmd {
        "run" => (2, "run <script.json> [--open <project>] [--save <project>] [--overwrite] [--strict] [--timing]"),
        "do" => (3, "do <command> [params-json] [--open <project>] [--save <project>] [--overwrite]"),
        "commands" => (1, "commands [--json]"),
        "netlist" => (2, "netlist <project>"),
        "convert" => (3, "convert <file> <out-dir> [--overwrite]"),
        "merge-driver" => (4, "merge-driver <base> <ours> <theirs>"),
        _ => return Ok(()),
    };
    if cmd == "do" && args.len() <= used && let Some(a) = args.get(2).filter(|a| a.starts_with("--")) {
        return Err(format!("do does not take `{a}`: use {takes}"));
    }
    no_extra(cmd, args, used, takes)
}

/// Refuse options a `lib` subcommand does not take.
fn check_lib_extra(sub: &str, args: &[String], footprint: Option<&String>) -> Result<(), String> {
    if sub == "generate" {
        if let Some(a) = args.get(2) {
            return Err(format!("lib generate does not take `{a}`: use --out <dir> and --only <prefix>"));
        }
        return Ok(());
    }
    if sub == "import-altium" {
        if let Some(f) = footprint {
            return Err(format!("lib import-altium does not take `--footprint {f}`: --footprint is for lib import-kicad"));
        }
        if let Some(a) = args.iter().skip(2).find(|a| a.starts_with("--")) {
            return Err(format!("lib import-altium does not take `{a}`: give files, --out <library.cclib> or --only <name>"));
        }
        return Ok(());
    }
    if let Some(a) = args.iter().skip(2).find(|a| a.starts_with("--")) {
        return Err(format!("lib import-kicad does not take `{a}`: give a symbol file, footprint folders, --out <library.cclib>, --only <name> or --footprint <name>"));
    }
    Ok(())
}

fn session(open: Option<String>) -> Result<Session, String> {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(coppercraft_engine::altium_originals());
    if let Some(p) = open {
        let t = std::time::Instant::now();
        let project = coppercraft_model::file::open(std::path::Path::new(&p)).map_err(|e| format!("{p}: {e}"))?;
        s.replace(project, Some(PathBuf::from(p)));
        timing("open", t);
    }
    Ok(s)
}

/// With `--timing`, print how long a phase took to stderr, as `timing <ms> <phase>`.
static TIMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn timing(what: &str, since: std::time::Instant) {
    if TIMING.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("timing {:.3} {what}", since.elapsed().as_secs_f64() * 1e3);
    }
}

fn warnings(r: &Value) {
    for w in r["warnings"].as_array().into_iter().flatten() {
        eprintln!("warning: {}", w.as_str().unwrap_or_default());
    }
}

fn finish(s: &mut Session, save: Option<String>, overwrite: bool) -> Result<(), String> {
    if let Some(p) = save {
        let t = std::time::Instant::now();
        let out = s.run("project.save", json!({"path": p, "overwrite": overwrite})).map_err(|e| format!("{e}{}", if overwrite { "" } else { " (--overwrite from the command line)" }))?;
        timing("save", t);
        eprintln!("saved {}", out["path"].as_str().unwrap_or(&p));
    }
    Ok(())
}

fn run(mut args: Vec<String>) -> Result<(), String> {
    let open = flag(&mut args, "--open")?;
    let save = flag(&mut args, "--save")?;
    let overwrite = args.iter().any(|a| a == "--overwrite");
    let json_out = args.iter().any(|a| a == "--json");
    let timing = args.iter().any(|a| a == "--timing");
    TIMING.store(timing, std::sync::atomic::Ordering::Relaxed);
    let strict = args.iter().any(|a| a == "--strict");
    args.retain(|a| a != "--json" && a != "--timing" && a != "--strict" && a != "--overwrite");
    let unused = [(open.is_some(), "--open"), (save.is_some(), "--save"), (json_out, "--json"), (timing, "--timing"), (strict, "--strict"), (overwrite, "--overwrite")]
        .into_iter().find_map(|(given, name)| given.then_some(name));
    let Some(cmd) = args.first().cloned() else {
        print!("{HELP}");
        return Ok(());
    };
    check_extra(&cmd, &args)?;
    match cmd.as_str() {
        "run" => {
            let path = args.get(1).ok_or("run needs a script file")?;
            let script: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
            let mut s = session(open)?;
            let out = if TIMING.load(std::sync::atomic::Ordering::Relaxed) {
                // Step by step, so each one is timed; the same as run_script otherwise.
                let mut out = vec![];
                for (i, step) in script.as_array().ok_or("a script is a JSON array of steps")?.iter().enumerate() {
                    let id = step.get("command").and_then(Value::as_str).ok_or_else(|| format!("step {}: no `command`", i + 1))?;
                    let t = std::time::Instant::now();
                    out.push(s.run(id, step.get("params").cloned().unwrap_or(json!({}))).map_err(|e| format!("step {} ({id}): {e}", i + 1))?);
                    timing(&format!("step {} {id}", i + 1), t);
                }
                out
            } else {
                s.run_script(&script).map_err(|e| e.to_string())?
            };
            eprintln!("{} steps ok", out.len());
            let checks = coppercraft_engine::script_checks(&script, &out);
            for c in &checks {
                eprintln!("{}", coppercraft_engine::check_line(c));
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            }
            finish(&mut s, save, overwrite)?;
            let failed: Vec<String> = checks.iter().filter(|c| coppercraft_engine::check_fails(c)).map(|c| format!("step {} ({})", c["step"], c["command"].as_str().unwrap_or_default())).collect();
            if strict && !failed.is_empty() {
                return Err(format!("--strict: {} found errors; fix what the step reports (run it with `do` for the list), or leave --strict out", failed.join(", ")));
            }
            Ok(())
        }
        "do" => {
            let id = args.get(1).ok_or("do needs a command id")?;
            let params: Value = match args.get(2) {
                Some(p) => serde_json::from_str(p).map_err(|e| format!("params: {e}"))?,
                None => json!({}),
            };
            let mut s = session(open)?;
            let out = s.run(id, params).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
            finish(&mut s, save, overwrite)
        }
        "compare" => {
            let mut tol = coppercraft_outjob::compare::Tolerance::default();
            if let Some(v) = flag(&mut args, "--xor-mm2")? {
                tol.xor_mm2 = v.parse().map_err(|_| format!("--xor-mm2 needs a number, not {v}"))?;
            }
            if let Some(v) = flag(&mut args, "--dpi")? {
                tol.dpi = v.parse().map_err(|_| format!("--dpi needs a whole number, not {v}"))?;
            }
            no_extra("compare", &args, 3, "compare <ours-dir> <reference-dir> [--json] [--xor-mm2 <n>] [--dpi <n>]")?;
            let (Some(a), Some(b)) = (args.get(1), args.get(2)) else { return Err("compare needs <ours-dir> and <reference-dir>".into()) };
            let rep = coppercraft_outjob::compare::compare(std::path::Path::new(a), std::path::Path::new(b), tol)?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                print!("{}", rep.text());
            }
            if rep.passed() { Ok(()) } else { Err("the outputs differ".into()) }
        }
        "commands" => {
            let s = coppercraft_engine::session();
            if json_out {
                let all: Vec<Value> = s
                    .commands()
                    .iter()
                    .map(|c| {
                        let mut o = json!({"id": c.id, "title": c.title, "help": c.help, "edits": c.edits, "example": (c.example)()});
                        if let Some(p) = coppercraft_engine::params::stated(c.id) {
                            o["params"] = coppercraft_engine::params::schema(p);
                        }
                        o
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&all).unwrap());
            } else {
                for c in s.commands() {
                    println!("{:<28} {}", c.id, c.help);
                }
            }
            Ok(())
        }
        "netlist" => {
            let Some(source) = args.get(1).cloned().or(open) else {
                return Err("netlist needs a project: netlist <project> (or --open <project>)".into());
            };
            let s = session(Some(source))?;
            let n = coppercraft_connect::netlist(&s.project);
            if json_out {
                println!("{}", serde_json::to_string_pretty(&n).unwrap());
            } else {
                for net in &n.nets {
                    println!("{:<16} {}", net.name, net.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<Vec<_>>().join(" "));
                }
                for w in &n.warnings {
                    eprintln!("warning: {w}");
                }
            }
            Ok(())
        }
        "convert" => {
            let (Some(src), Some(out)) = (args.get(1), args.get(2)) else { return Err("convert needs an Altium or KiCad file and an output folder: convert design.PrjPcb out/".into()) };
            let mut s = session(None)?;
            let t = std::time::Instant::now();
            let kicad = std::path::Path::new(src).extension().is_some_and(|e| ["kicad_pro", "kicad_pcb", "kicad_sch"].iter().any(|k| e == *k));
            let r = s.run(if kicad { "project.import_kicad" } else { "project.import_altium" }, json!({"path": src})).map_err(|e| e.to_string())?;
            timing("import", t);
            std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
            let t = std::time::Instant::now();
            let to = coppercraft_model::file::destination(&s.project, std::path::Path::new(out)).map_err(|e| format!("{out}: {e}"))?;
            if to.is_file() && !overwrite {
                return Err(format!("{} already exists: choose another folder, or add --overwrite to replace that project", to.display()));
            }
            let save = if to.is_file() { coppercraft_model::file::save_replacing } else { coppercraft_model::file::save };
            let first_copies = coppercraft_engine::altium_kept::first_copies(&to);
            let uncopied = coppercraft_engine::altium_kept::before_save(&mut s, &to);
            let written = save(&s.project, std::path::Path::new(out)).map_err(|e| format!("{out}: {e}"))?;
            s.path = Some(written.clone());
            let mut kept = json!({});
            coppercraft_engine::commands::kicad_keep::after_save(&s, None, &mut kept);
            warnings(&kept);
            // The project does not say which folder of this computer it came from.
            if let Some(Err(e)) = s.project.altium.as_ref().map(|l| l.remember(&coppercraft_engine::altium_originals(), &written)) {
                eprintln!("warning: where the Altium files are could not be kept ({e}): give project.find_altium that place as `source`");
            }
            coppercraft_engine::altium_kept::after_save(&s, &written);
            timing("save", t);
            if let Some(note) = first_copies.then(|| coppercraft_engine::altium_kept::told(&written)).flatten() {
                eprintln!("info: {note}");
            }
            if let Some(w) = uncopied {
                eprintln!("warning: {w}");
            }
            warnings(&r);
            for i in r["info"].as_array().into_iter().flatten() {
                eprintln!("info: {}", i.as_str().unwrap_or_default());
            }
            let n = |k: &str| r[k].as_u64().unwrap_or(0);
            eprintln!("{} sheets, {} boards, {} schematic components, {} board components, {} tracks, {} vias, {} pours, {} nets", n("sheets"), n("boards"), n("sheet_components"), n("board_components"), n("tracks"), n("vias"), n("pours"), n("nets"));
            println!("{}", written.display());
            Ok(())
        }
        "lib" => {
            let sub = args.get(1).cloned().unwrap_or_default();
            if sub != "import-kicad" && sub != "import-altium" && sub != "generate" {
                return Err("lib takes a subcommand: lib import-kicad <symbols.kicad_sym> <footprints.pretty>..., lib import-altium <x.SchLib|x.PcbLib|x.IntLib|x.PrjPcb>... [--out <library.cclib>] or lib generate --out <dir>".into());
            }
            let out = flag(&mut args, "--out")?;
            if sub == "generate" {
                let Some(out) = out else { return Err("lib generate needs --out <dir>, the folder to write the standard library into".into()) };
                let mut only = Vec::new();
                while let Some(o) = flag(&mut args, "--only")? {
                    only.push(o);
                }
                check_lib_extra(&sub, &args, None)?;
                let r = coppercraft_engine::session().run("library.generate.standard", json!({"out": out, "only": only})).map_err(|e| e.to_string())?;
                for f in r["manifest"]["files"].as_array().into_iter().flatten() {
                    eprintln!("{:>5} parts {:>4} footprints  {}", f["parts"], f["footprints"], f["path"].as_str().unwrap_or_default());
                }
                println!("{}", r["out"].as_str().unwrap_or(&out));
                return Ok(());
            }
            let footprint = flag(&mut args, "--footprint")?;
            let mut only = Vec::new();
            while let Some(o) = flag(&mut args, "--only")? {
                only.push(o);
            }
            if sub == "import-altium" {
                let files: Vec<&String> = args[2..].iter().collect();
                let Some(first) = files.first() else { return Err("lib import-altium needs at least one file: lib import-altium Parts.SchLib Parts.PcbLib (or a .IntLib, or a .PrjPcb to harvest a design's parts)".into()) };
                check_lib_extra(&sub, &args, footprint.as_ref())?;
                let out = out.unwrap_or_else(|| format!("{}.cclib", std::path::Path::new(first).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "library".into())));
                let mut s = coppercraft_engine::session();
                let r = s.run("library.import.altium", json!({"files": files, "out": out, "only": only})).map_err(|e| e.to_string())?;
                warnings(&r);
                eprintln!("{} parts imported ({} footprints), {} skipped", r["imported"], r["footprints"], r["skipped_count"]);
                for k in r["skipped"].as_array().into_iter().flatten() {
                    eprintln!("skipped: {}: {}", k["symbol"].as_str().unwrap_or_default(), k["reason"].as_str().unwrap_or_default());
                }
                println!("{}", r["out"].as_str().unwrap_or(&out));
                return Ok(());
            }
            let (Some(symbols), true) = (args.get(2), args.len() > 3) else { return Err("lib import-kicad needs a symbol file and at least one footprint folder: lib import-kicad Device.kicad_sym Resistor_SMD.pretty".into()) };
            check_lib_extra(&sub, &args, None)?;
            let footprints: Vec<&String> = args[3..].iter().collect();
            let out = out.unwrap_or_else(|| format!("{}.cclib", std::path::Path::new(symbols).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "library".into())));
            let mut params = json!({"symbols": symbols, "footprints": footprints, "out": out, "only": only});
            if let Some(f) = footprint {
                params["footprint"] = json!(f);
            }
            let mut s = coppercraft_engine::session();
            let r = s.run("library.import.kicad", params).map_err(|e| e.to_string())?;
            warnings(&r);
            eprintln!("{} parts imported, {} skipped", r["imported"], r["skipped_count"]);
            for k in r["skipped"].as_array().into_iter().flatten() {
                eprintln!("skipped: {k}");
            }
            println!("{}", r["out"].as_str().unwrap_or(&out));
            Ok(())
        }
        "merge-driver" => {
            let [base, ours, theirs] = [1, 2, 3].map(|i| args.get(i).map(PathBuf::from));
            let (Some(base), Some(ours), Some(theirs)) = (base, ours, theirs) else { return Err("merge-driver needs three files: base, ours, theirs (git passes %O %A %B)".into()) };
            let conflicts = coppercraft_vcs::merge::merge_files(&base, &ours, &theirs).map_err(|e| format!("merge-driver: {e}"))?;
            if conflicts.is_empty() {
                return Ok(());
            }
            let marked = std::fs::read_to_string(&ours).is_ok_and(|t| t.contains("<<<<<<< "));
            let fix = if marked { " Unless it says how, edit the file, keep one side between the <<<<<<< and >>>>>>> markers, then save." } else { "" };
            Err(format!("{} conflict(s): {}.{fix}", conflicts.len(), conflicts.join("; ")))
        }
        "mcp" if args.get(1).is_some_and(|a| a == "setup") => {
            if let Some(a) = unused {
                return Err(format!("mcp setup does not take `{a}`: use --print, --remove, --yes or --tool <name>"));
            }
            setup::main(args.split_off(2))
        }
        "mcp" => {
            let project = flag(&mut args, "--project")?.map(PathBuf::from);
            let port = match flag(&mut args, "--port")? {
                Some(p) => Some(p.parse::<u16>().map_err(|_| format!("--port takes a port number like 27879, not `{p}`"))?),
                None => None,
            };
            let attach = args.iter().any(|a| a == "--attach");
            // The core tools unless every command is asked for. `--core`, the old way to say so, is still taken.
            let core = !args.iter().any(|a| a == "--all");
            let unknown = args.iter().skip(1).map(String::as_str).find(|a| !["--all", "--core", "--attach"].contains(a));
            if let Some(a) = unknown.or(unused).or((port.is_some() && !attach).then_some("--port without --attach")) {
                return Err(format!("mcp does not take `{a}`: use --project <project>, --all, or --attach with --port <port>"));
            }
            if attach {
                if project.is_some() {
                    return Err("--attach drives the project open in the window; open it there (File > Open) instead of --project".into());
                }
                return coppercraft_mcp::serve_stdio_attached(port, core);
            }
            coppercraft_mcp::serve_stdio(project.as_deref(), core)
        }
        "version" | "--version" | "-V" => {
            println!("coppercraft-cli {}", coppercraft_update::version::label());
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`\n\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_name_starts_the_command_line() {
        for (program, cli) in [("coppercraft-cli", true), ("/usr/bin/coppercraft-cli", true), ("CopperCraft-CLI.exe", true), ("/usr/bin/coppercraft", false), ("/x/coppercraft-cli/coppercraft", false), ("", false)] {
            assert_eq!(is_name(program.as_ref()), cli, "{program}");
        }
    }

    #[test]
    fn an_option_with_no_value_is_refused() {
        for args in [&["do", "x", "--save"][..], &["do", "x", "--save", "--json"], &["do", "x", "--open"]] {
            let e = run(args.iter().map(|a| a.to_string()).collect()).unwrap_err();
            assert!(e.contains("needs a value"), "{args:?}: {e}");
        }
    }

    #[test]
    fn netlist_needs_a_project() {
        let e = run(vec!["netlist".into()]).unwrap_err();
        assert!(e.contains("netlist needs a project"), "{e}");
    }
}
