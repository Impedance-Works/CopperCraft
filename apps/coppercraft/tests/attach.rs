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

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_tool_call_lands_in_the_open_window() {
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
    let app = Command::new(env!("CARGO_BIN_EXE_coppercraft"))
        .arg(&file)
        .env("HOME", dir.join("home"))
        .env("COPPERCRAFT_NO_PROMPT", "1")
        .env("COPPERCRAFT_CONTROL_PORT", port.to_string())
        .env("COPPERCRAFT_CONTROL_TOKEN", &token)
        .env("COPPERCRAFT_CONTROL_DIR", dir.join("control"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut app = Kill(app);

    let mut tools = coppercraft_mcp::CoppercraftTools::new(coppercraft_engine::session());
    tools.attached = Some(coppercraft_mcp::attach::Attached::new(Some(port), Some(&token)).unwrap());
    // Wait for the window to listen (it may not open at all on a machine with no display).
    let start = Instant::now();
    let first = loop {
        let r = tools.call("call_command", &json!({"id": "project.summary"}));
        if r["isError"] != json!(true) {
            break r;
        }
        if app.0.try_wait().unwrap().is_some() || start.elapsed() > Duration::from_secs(60) {
            coppercraft_skips::skip("a_tool_call_lands_in_the_open_window", "a window");
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let summary: Value = serde_json::from_str(&text(&first)).unwrap();
    assert_eq!(summary["name"], "LED Board", "{summary}");
    assert!(summary["undo"].is_null(), "{summary}");

    // An edit through MCP lands in the window: the screenshot (drawn from the window's design)
    // shows R1 moved. The edit ran in the window, not in the headless session behind the tools
    // (the screenshot then syncs that session from the window).
    let r = tools.call("pcb_component_place", &json!({"board": 0, "designator": "R1", "at": ["30mm", "4mm"]}));
    assert_ne!(r["isError"], json!(true), "{r}");
    assert!(tools.session.project.boards.iter().flat_map(|b| &b.components).all(|c| c.placement.at.x != 30_000_000));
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
