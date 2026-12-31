//! MCP attached to the open window: a tool call through `coppercraft_mcp`'s attach mode lands in the
//! running app (automated mode, its own control port and token), the app's design is what a
//! screenshot then shows, and undo in the app takes it back. Skipped where no window can open.
//! COPPERCRAFT_NO_PROMPT makes the run headless (`splash::headless`): the window opens off
//! screen, never activates, and on macOS has no Dock icon, so the test never takes focus.

use serde_json::{Value, json};
use solidcraft_mcp_server::Tools;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn text(v: &Value) -> String {
    v["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// Whether this machine can open a window: X11 or Wayland on Linux; the desktop elsewhere.
#[cfg(target_os = "linux")]
fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

#[cfg(not(target_os = "linux"))]
fn has_display() -> bool {
    true
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_tool_call_lands_in_the_open_window() {
    if !has_display() {
        coppercraft_skips::skip("a_tool_call_lands_in_the_open_window", "a display");
        return;
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-attach-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let file = dir.join("board").join("LED Board.ccprj");
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s.run("project.save", json!({"path": file})).unwrap();

    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let token = format!("{:064x}", u128::from(nanos) * 7919 + 12345);
    let app_stderr = dir.join("app.stderr");
    let app = Command::new(env!("CARGO_BIN_EXE_coppercraft"))
        .arg(&file)
        .env("HOME", dir.join("home"))
        .env("COPPERCRAFT_NO_PROMPT", "1")
        .env("COPPERCRAFT_CONTROL_PORT", port.to_string())
        .env("COPPERCRAFT_CONTROL_TOKEN", &token)
        .env("COPPERCRAFT_CONTROL_DIR", dir.join("control"))
        .stdout(Stdio::null())
        .stderr(Stdio::from(std::fs::File::create(&app_stderr).unwrap()))
        .spawn()
        .unwrap();
    let mut app = Kill(app);

    let mut tools = coppercraft_mcp::CoppercraftTools::new(s);
    tools.attached = Some(coppercraft_mcp::attach::Attached::new(Some(port), Some(&token)).unwrap());
    // Wait for the window to listen; a machine with no display skipped above.
    let start = Instant::now();
    let mut last_error = String::new();
    let first = loop {
        let r = tools.call("call_command", &json!({"id": "project.summary"}));
        if r["isError"] != json!(true) {
            break r;
        }
        last_error = text(&r);
        if let Some(status) = app.0.try_wait().unwrap() {
            let why = std::fs::read_to_string(&app_stderr).unwrap_or_default();
            let why = why.trim();
            if status.code() == Some(1) && (why.contains("WGPU error") || why.contains("winit")) {
                let _ = std::fs::remove_dir_all(&dir);
                coppercraft_skips::skip("a_tool_call_lands_in_the_open_window", if why.contains("WGPU error") { "a graphics driver" } else { "a display" });
                return;
            }
            panic!(
                "the app exited before its control port answered ({status}): {last_error}{}",
                if why.is_empty() { String::new() } else { format!("; the app said: {why}") }
            );
        }
        assert!(start.elapsed() <= Duration::from_secs(60), "the app is still running but did not answer on its control port within 60 seconds: {last_error}");
        std::thread::sleep(Duration::from_millis(250));
    };
    let summary: Value = serde_json::from_str(&text(&first)).unwrap();
    assert_eq!(summary["name"], "LED Board", "{summary}");
    assert!(summary["undo"].is_null(), "{summary}");

    // An edit through MCP lands in the window: the screenshot (drawn from the window's design)
    // shows R1 moved. The edit ran in the window, not in the local session behind the tools
    // (the screenshot then syncs that session from the window).
    let r1_at = |t: &coppercraft_mcp::CoppercraftTools| {
        t.session.project.boards.iter().flat_map(|b| &b.components).find(|c| c.designator == "R1").map(|c| (c.placement.at.x, c.placement.at.y))
    };
    let local_before = r1_at(&tools);
    assert!(local_before.is_some(), "the local session starts with R1 from the saved board");
    let r = tools.call("pcb_component_place", &json!({"board": 0, "designator": "R1", "at": ["30mm", "4mm"]}));
    assert_ne!(r["isError"], json!(true), "{r}");
    assert_eq!(r1_at(&tools), local_before, "the edit must land in the window, not in the local session");
    let shot = tools.call("screenshot", &json!({"doc": "board:0", "size": 200}));
    let caption = shot["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<String>();
    assert!(caption.contains("R1 at (30.000, 4.000) mm"), "{caption}");
    let summary: Value = serde_json::from_str(&text(&tools.call("call_command", &json!({"id": "project.summary"})))).unwrap();
    assert!(summary["undo"].is_string() && summary["dirty"] == json!(true), "{summary}");

    // Undo in the window takes it back.
    let r = tools.call("edit_undo", &json!({}));
    assert_ne!(r["isError"], json!(true), "{r}");
    let shot = tools.call("screenshot", &json!({"doc": "board:0", "size": 200}));
    let caption = shot["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<String>();
    assert!(!caption.contains("R1 at (30.000, 4.000) mm"), "{caption}");

    // A failed command says why, and changes nothing.
    let r = tools.call("pcb_component_place", &json!({"board": 0, "designator": "R99", "at": [0, 0]}));
    assert_eq!(r["isError"], json!(true), "{r}");
    assert!(text(&r).contains("R99"), "{r}");

    drop(app);
    std::fs::remove_dir_all(&dir).ok();
}
