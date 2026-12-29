//! `coppercraft-cli mcp setup`: adds the MCP server to the AI tools on this computer, each in its own way.

use crate::settings;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const NAME: &str = "coppercraft";
const TOOLS: &str = "claude-code, claude-desktop, codex, cursor, vscode, gemini, opencode";

/// How a tool takes a server.
enum How {
    /// Its own command, which knows where its settings are: the arguments that remove one, and those that add one.
    Own { program: Option<PathBuf>, name: &'static str, remove: Vec<String>, add: Vec<String> },
    /// A settings file, the folder that shows the tool is here, and the entry with the names of the lists it is in.
    File { path: PathBuf, folder: PathBuf, keys: Vec<&'static str>, entry: Value },
}

struct Tool {
    id: &'static str,
    title: &'static str,
    how: How,
}

/// The folders the tools keep their settings in.
struct Places {
    home: PathBuf,
    config: PathBuf,
    /// opencode takes the Linux place on every system.
    xdg: PathBuf,
}

impl Places {
    fn here() -> Result<Self, String> {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok_or("this account has no home folder, so the AI tools' settings cannot be found: use --print")?;
        let xdg = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let config = if cfg!(windows) {
            var("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"))
        } else if cfg!(target_os = "macos") {
            home.join("Library/Application Support")
        } else {
            xdg.clone()
        };
        Ok(Self { home, config, xdg })
    }
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(String::from).collect()
}

/// Every tool we know, for a server that starts with `server` (the program, then its arguments).
fn tools(places: &Places, server: &[String]) -> Vec<Tool> {
    // Tools that load the whole list at once get the short one; every command still runs through it.
    let short = [server, &["--core".to_string()]].concat();
    let own = |name: &'static str, remove: &str, add: &str, server: &[String]| How::Own {
        program: find(name),
        name,
        remove: words(remove),
        add: [words(add), server.to_vec()].concat(),
    };
    let file = |path: PathBuf, keys: &[&'static str], entry: Value| How::File { folder: path.parent().unwrap_or(&path).into(), path, keys: [keys, &[NAME]].concat(), entry };
    let entry = json!({"command": short[0], "args": short[1..]});
    let opencode = places.xdg.join("opencode");
    let opencode = ["opencode.jsonc", "opencode.json"].map(|f| opencode.join(f)).into_iter().find(|p| p.is_file()).unwrap_or_else(|| opencode.join("opencode.json"));
    // opencode 2 has its servers one list deeper and still reads the older form, so follow what the file has.
    let deeper = std::fs::read_to_string(&opencode).is_ok_and(|t| matches!(settings::get(&t, &["mcp", "servers"]), Ok(Some(v)) if v.is_object() && v.get("type").is_none()));
    vec![
        Tool { id: "claude-code", title: "Claude Code", how: own("claude", "mcp remove --scope user coppercraft", "mcp add --scope user coppercraft --", server) },
        Tool { id: "claude-desktop", title: "Claude Desktop", how: file(places.config.join("Claude/claude_desktop_config.json"), &["mcpServers"], entry.clone()) },
        Tool { id: "codex", title: "Codex", how: own("codex", "mcp remove coppercraft", "mcp add coppercraft --", &short) },
        Tool { id: "cursor", title: "Cursor", how: file(places.home.join(".cursor/mcp.json"), &["mcpServers"], entry) },
        Tool { id: "vscode", title: "VS Code", how: file(places.config.join("Code/User/mcp.json"), &["servers"], json!({"type": "stdio", "command": short[0], "args": short[1..]})) },
        Tool { id: "gemini", title: "Gemini CLI", how: own("gemini", "mcp remove --scope user coppercraft", "mcp add --scope user coppercraft", &short) },
        Tool { id: "opencode", title: "opencode", how: file(opencode, if deeper { &["mcp", "servers"] } else { &["mcp"] }, json!({"type": "local", "command": short})) },
    ]
}

/// A program on the PATH. npm's are `.cmd` files on Windows, which the system finds only by their full name.
fn find(name: &str) -> Option<PathBuf> {
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?).flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}")))).find(|p| p.is_file())
}

/// How another program starts this server: by a path that stays, and by the name that makes it the command line.
fn server() -> Result<Vec<String>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("where this program is cannot be told: {e}"))?;
    let text = |p: &Path| p.to_str().map(String::from).ok_or_else(|| format!("{} has letters that settings files cannot hold: move CopperCraft to another folder", p.display()));
    // An AppImage is unpacked to a new folder at each start; the file itself stays.
    if let (Some(image), Some(folder)) = (std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR"))
        && exe.starts_with(&folder)
    {
        return Ok(vec![text(Path::new(&image))?, "--cli".into(), "mcp".into()]);
    }
    if exe.components().any(|c| c.as_os_str() == "AppTranslocation" || c.as_os_str() == "Volumes") {
        return Err("CopperCraft runs from a place that goes away: move it to the Applications folder, open it once, then run this again".into());
    }
    // The system tells the program behind the link, which by its own name opens a window.
    let cli = if crate::is_name(exe.as_os_str()) { exe } else { exe.with_file_name(if cfg!(windows) { "coppercraft-cli.exe" } else { "coppercraft-cli" }) };
    if !cli.is_file() {
        return Err(format!("{} is missing: install CopperCraft again", cli.display()));
    }
    Ok(vec![text(&cli)?, "mcp".into()])
}

/// One thing to do, already worked out, so that nothing is written before all of it was shown.
enum Step {
    Run { program: PathBuf, remove: Vec<String>, add: Option<Vec<String>> },
    Write { path: PathBuf, text: String },
}

fn quoted(program: &str, args: &[String]) -> String {
    let word = |w: &str| if w.contains(|c: char| c.is_whitespace() || "'\\$&()".contains(c)) { format!("\"{w}\"") } else { w.to_string() };
    std::iter::once(program).chain(args.iter().map(String::as_str)).map(word).collect::<Vec<_>>().join(" ")
}

/// What a person adds by hand.
fn by_hand(tool: &Tool) -> String {
    match &tool.how {
        How::Own { name, add, .. } => format!("run: {}", quoted(name, add)),
        How::File { path, keys, entry, .. } => {
            let whole = keys.iter().rev().fold(entry.clone(), |v, k| json!({ *k: v }));
            format!("add to {}:\n{}", path.display(), serde_json::to_string_pretty(&whole).unwrap_or_default())
        }
    }
}

/// What to do for one tool, with the line that says it. No step: there is nothing to change.
fn plan(tool: &Tool, remove: bool) -> Result<(String, Option<Step>), String> {
    let (path, keys, entry) = match &tool.how {
        How::Own { program, name, remove: out, add } => {
            let program = program.clone().ok_or_else(|| format!("`{name}` is not on the PATH"))?;
            let said = format!("run: {}", quoted(name, if remove { out } else { add }));
            return Ok((said, Some(Step::Run { program, remove: out.clone(), add: (!remove).then(|| add.clone()) })));
        }
        How::File { path, keys, entry, .. } => (path, keys, entry),
    };
    let unread = |e: String| format!("{} was left alone, because it cannot be read: {e}", path.display());
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(unread(e.to_string())),
    };
    let old = settings::get(&text, keys).map_err(unread)?;
    if remove {
        return Ok(match settings::unset(&text, keys).map_err(unread)? {
            Some(text) => (format!("take {} out of {}", keys.join("."), path.display()), Some(Step::Write { path: path.clone(), text })),
            None => ("is not set up".into(), None),
        });
    }
    if old.as_ref() == Some(entry) {
        return Ok(("is already set up".into(), None));
    }
    let text = settings::set(&text, keys, entry).map_err(unread)?;
    let what = if old.is_some() { "change" } else { "add" };
    Ok((format!("{what} {} in {}:\n    {entry}", keys.join("."), path.display()), Some(Step::Write { path: path.clone(), text })))
}

fn run(step: &Step) -> Result<(), String> {
    match step {
        Step::Run { program, remove, add } => {
            let call = |args: &[String]| {
                let out = Command::new(program).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{} did not start: {e}", program.display()))?;
                let said = [out.stderr, out.stdout].map(|t| String::from_utf8_lossy(&t).trim().to_string());
                if out.status.success() { Ok(()) } else { Err(said.into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| "it failed and did not say why".into())) }
            };
            let removed = call(remove);
            // An older entry may name another place, and some tools refuse a name they have: so it goes first, if there is one.
            add.as_ref().map_or(removed, |add| call(add))
        }
        Step::Write { path, text } => {
            let write = || {
                // A link stays a link, and a stop halfway leaves the old file.
                let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                // A tool asked for by name may not have made its folder yet.
                path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
                let new = path.with_extension(format!("coppercraft-{}", std::process::id()));
                let fill = || {
                    let mut file = std::fs::File::create(&new)?;
                    // Before the text goes in: these files can hold the keys of other servers.
                    if let Ok(old) = std::fs::metadata(&path) {
                        file.set_permissions(old.permissions())?;
                    }
                    file.write_all(text.as_bytes())?;
                    file.sync_all()?;
                    drop(file);
                    std::fs::rename(&new, &path)
                };
                fill().inspect_err(|_| drop(std::fs::remove_file(&new)))
            };
            write().map_err(|e: std::io::Error| format!("{} could not be written: {e}", path.display()))
        }
    }
}

/// The options of `mcp setup`.
#[derive(Default)]
struct Options {
    print: bool,
    remove: bool,
    yes: bool,
    only: Vec<String>,
}

fn options(mut args: Vec<String>) -> Result<Options, String> {
    let mut o = Options::default();
    while let Some(id) = crate::flag(&mut args, "--tool")? {
        if !TOOLS.split(", ").any(|t| t == id) {
            return Err(format!("no AI tool `{id}`: use one of {TOOLS}"));
        }
        o.only.push(id);
    }
    for a in args {
        match a.as_str() {
            "--print" => o.print = true,
            "--remove" => o.remove = true,
            "--yes" => o.yes = true,
            _ => return Err(format!("mcp setup does not take `{a}`: use --print, --remove, --yes or --tool <name>")),
        }
    }
    Ok(o)
}

pub fn main(args: Vec<String>) -> Result<(), String> {
    let o = options(args)?;
    let mut tools = tools(&Places::here()?, &server()?);
    tools.retain(|t| o.only.is_empty() || o.only.iter().any(|id| id == t.id));
    if o.print {
        for t in &tools {
            println!("{}\n{}\n", t.title, by_hand(t));
        }
        return Ok(());
    }
    // A tool asked for by name is set up also when nothing shows it is here.
    tools.retain(|t| {
        !o.only.is_empty()
            || match &t.how {
                How::Own { program, .. } => program.is_some(),
                How::File { folder, .. } => folder.is_dir(),
            }
    });
    if tools.is_empty() {
        return Err(format!("found none of these AI tools: {TOOLS}. Install one, name it with --tool, or use --print for the settings to copy"));
    }
    let (mut steps, mut failed) = (vec![], vec![]);
    for t in &tools {
        match plan(t, o.remove) {
            Ok((said, step)) => {
                println!("{}: {said}", t.title);
                steps.extend(step.map(|s| (t, s)));
            }
            Err(e) => {
                println!("{}: {e}", t.title);
                failed.push(t);
            }
        }
    }
    if !steps.is_empty() && !o.yes && !agreed()? {
        println!("Nothing was changed.");
        return Ok(());
    }
    for (t, step) in &steps {
        match run(step) {
            Ok(()) => println!("{}: done", t.title),
            Err(e) => {
                println!("{}: {e}", t.title);
                failed.push(t);
            }
        }
    }
    if !failed.is_empty() {
        if !o.remove {
            failed.iter().for_each(|t| println!("\n{}, by hand: {}", t.title, by_hand(t)));
        }
        return Err(format!("not done for {}", failed.iter().map(|t| t.title).collect::<Vec<_>>().join(", ")));
    }
    if !steps.is_empty() && !o.remove {
        println!("\nStart the tool again, then describe the board you want.");
    }
    Ok(())
}

fn agreed() -> Result<bool, String> {
    if !std::io::stdin().is_terminal() {
        return Err("nothing was changed, because there is nobody to ask: add --yes to make these changes".into());
    }
    print!("\nMake these changes? [y/N] ");
    std::io::stdout().flush().ok();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}
