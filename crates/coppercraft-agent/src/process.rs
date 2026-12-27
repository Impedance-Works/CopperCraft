//! The agent as a child process: threads read and write its pipes, so a slow agent never holds up
//! a frame. It gets a process group of its own, since it starts helpers (Node, the program it
//! wraps, our MCP server) that must end with it. Adapted from SolidCraft's `agent_chat/process.rs`
//! (Copyright (c) 2026 SolidCraft contributors, MIT OR Apache-2.0).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
#[cfg(windows)]
use std::process::Command;
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Longest line read from the agent; a longer one is dropped.
const MAX_LINE: u64 = 8 << 20;
/// Lines of the agent's error output kept to explain a failed start.
const TAIL: usize = 20;
/// How long it gets to end by itself, and then once asked to.
const GRACE: Duration = Duration::from_millis(1200);

#[derive(Debug)]
pub enum FromAgent {
    Line(String),
    /// It ended; the last lines of its error output.
    Ended(String),
}

/// The two ends of a running agent.
pub struct Link {
    to: Option<Sender<String>>,
    from: Receiver<FromAgent>,
    child: Option<Child>,
}

fn write_lines(lines: Receiver<String>, mut out: impl Write) {
    for line in lines {
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    // The sender is gone: `out` closes here, which tells the agent to end.
}

fn read_lines(from: impl Read, tx: &Sender<FromAgent>, wake: &dyn Fn()) {
    let mut from = BufReader::new(from);
    loop {
        let mut buf = vec![];
        match (&mut from).take(MAX_LINE).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) if buf.len() as u64 == MAX_LINE && !buf.ends_with(b"\n") => {
                while !buf.ends_with(b"\n") {
                    buf.clear();
                    if !matches!((&mut from).take(MAX_LINE).read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                        return;
                    }
                }
            }
            Ok(_) => {
                if tx.send(FromAgent::Line(String::from_utf8_lossy(&buf).into_owned())).is_err() {
                    return;
                }
                wake();
            }
        }
    }
}

impl Link {
    /// Start `argv` (program first) in `cwd`. `wake` is called when something arrives.
    pub fn spawn(argv: &[String], cwd: &Path, wake: impl Fn() + Send + 'static) -> Result<Link, String> {
        let (program, args) = argv.split_first().ok_or("no agent program")?;
        let mut cmd = crate::find::command(Path::new(program));
        cmd.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // The window's own control token is not the agent's business.
        cmd.env_remove("COPPERCRAFT_CONTROL_TOKEN");
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("{program} did not start: {e}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            end(child);
            return Err(format!("{program} has no input or output"));
        };
        let (to, lines) = channel();
        std::thread::spawn(move || write_lines(lines, stdin));
        let tail = Arc::new(Mutex::new(Vec::<String>::new()));
        let said = tail.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                if let Ok(mut t) = said.lock() {
                    if t.len() == TAIL {
                        t.remove(0);
                    }
                    t.push(String::from_utf8_lossy(&line).chars().take(300).collect());
                }
            }
        });
        let (tx, from) = channel();
        std::thread::spawn(move || {
            read_lines(stdout, &tx, &wake);
            // Let its last words arrive.
            std::thread::sleep(Duration::from_millis(100));
            let _ = tx.send(FromAgent::Ended(tail.lock().map(|t| t.join("\n")).unwrap_or_default()));
            wake();
        });
        Ok(Link { to: Some(to), from, child: Some(child) })
    }

    /// Talk to an agent on a thread of this process (tests).
    pub fn to_thread(agent: impl FnOnce(Box<dyn BufRead + Send>, Box<dyn Write + Send>) + Send + 'static, wake: impl Fn() + Send + 'static) -> std::io::Result<Link> {
        let (their_in, our_out) = std::io::pipe()?;
        let (our_in, their_out) = std::io::pipe()?;
        let (to, lines) = channel();
        std::thread::spawn(move || write_lines(lines, our_out));
        std::thread::spawn(move || agent(Box::new(BufReader::new(their_in)), Box::new(their_out)));
        let (tx, from) = channel();
        std::thread::spawn(move || {
            read_lines(our_in, &tx, &wake);
            let _ = tx.send(FromAgent::Ended(String::new()));
            wake();
        });
        Ok(Link { to: Some(to), from, child: None })
    }

    pub fn send(&self, message: &serde_json::Value) {
        if let Some(to) = &self.to {
            let _ = to.send(message.to_string());
        }
    }

    pub fn next(&self) -> Option<FromAgent> {
        self.from.try_recv().ok()
    }

    /// End the agent and what it started. `wait`: until it is gone (closing the app).
    pub fn close(&mut self, wait: bool) {
        self.to = None;
        let Some(child) = self.child.take() else { return };
        let ending = std::thread::spawn(move || end(child));
        if wait {
            let _ = ending.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close(true);
    }
}

fn gone(child: &mut Child, limit: Duration) -> bool {
    let start = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Its input is closed already, so a well-behaved agent ends by itself; the rest are stopped, by
/// the ids of what we started.
fn end(mut child: Child) {
    let ended = gone(&mut child, GRACE);
    #[cfg(unix)]
    if let Ok(group) = i32::try_from(child.id()) {
        use nix::sys::signal::{Signal, killpg};
        // Helpers can outlive the agent, and keep the group's id taken while they do.
        let group = nix::unistd::Pid::from_raw(group);
        if killpg(group, Signal::SIGTERM).is_ok() {
            if ended { std::thread::sleep(Duration::from_millis(200)) } else { gone(&mut child, GRACE); }
            let _ = killpg(group, Signal::SIGKILL);
        }
    }
    #[cfg(windows)]
    if !ended {
        let mut kill = Command::new("taskkill");
        std::os::windows::process::CommandExt::creation_flags(&mut kill, crate::find::NO_WINDOW);
        let _ = kill.args(["/T", "/F", "/PID", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = (ended, child.kill(), child.wait());
}
