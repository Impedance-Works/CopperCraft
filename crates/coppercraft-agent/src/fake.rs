//! A scripted agent for tests, so that no test calls a real model. It speaks the same protocol
//! and does what the request's words ask:
//! `say X` streams X in two pieces (`\n` is a new line); `tool T {json}` asks to use our tool T; `read PATH` asks to
//! read a file; `wait` works until it is stopped; `hang` ignores being stopped; `die` ends.
//! Started with `signed-out` it wants a login.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// Serve one client. `run` carries out an allowed tool call and gives its text, or its error.
pub fn serve(input: impl BufRead, mut out: impl Write, signed_out: bool, mut run: impl FnMut(&str, Value) -> Result<String, String>) {
    let mut lines = input.lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok());
    let mut send = |v: Value| {
        let _ = writeln!(out, "{v}").and_then(|()| out.flush());
    };
    let update = |u: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": u}});
    while let Some(m) = lines.next() {
        let id = m["id"].clone();
        let reply = |r: Value| json!({"jsonrpc": "2.0", "id": id, "result": r});
        match m["method"].as_str() {
            Some("initialize") => send(reply(json!({"protocolVersion": 1, "agentCapabilities": {}}))),
            Some("session/new") if signed_out => send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}})),
            Some("session/new") => send(reply(json!({"sessionId": "s1"}))),
            Some("session/prompt") => {
                let text = m["params"]["prompt"][0]["text"].as_str().unwrap_or("").to_string();
                let mut stop = "end_turn";
                for (n, line) in text.lines().enumerate() {
                    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
                    let call = format!("call-{id}-{n}");
                    match word {
                        "say" => {
                            let rest = rest.replace("\\n", "\n");
                            let mut mid = rest.len() / 2;
                            while !rest.is_char_boundary(mid) {
                                mid -= 1;
                            }
                            let (a, b) = rest.split_at(mid);
                            for t in [a, b] {
                                send(update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": t}})));
                            }
                        }
                        "tool" | "read" => {
                            let (tool, input) = rest.split_once(' ').unwrap_or((rest, "{}"));
                            let (title, kind, input) = if word == "read" {
                                (format!("Read {rest}"), "read", json!({"file_path": rest}))
                            } else {
                                (format!("mcp__{}__{tool}", crate::wire::SERVER), "other", serde_json::from_str(input).unwrap_or(Value::Null))
                            };
                            send(update(json!({"sessionUpdate": "tool_call", "toolCallId": call, "title": title, "kind": kind, "status": "pending", "rawInput": input})));
                            send(json!({"jsonrpc": "2.0", "id": call, "method": "session/request_permission", "params": {"sessionId": "s1",
                                "toolCall": {"toolCallId": call, "title": title, "kind": kind, "rawInput": input},
                                "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}, {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}));
                            let answer = lines.find(|l| l["id"] == json!(call)).unwrap_or(Value::Null);
                            let done = if answer["result"]["outcome"]["optionId"] == "yes" { run(if word == "read" { "read" } else { tool }, input) } else { Err("not allowed".into()) };
                            let (status, text) = done.map_or_else(|e| ("failed", e), |t| ("completed", t));
                            send(update(json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": status, "content": [{"type": "content", "content": {"type": "text", "text": text}}]})));
                        }
                        "wait" => {
                            if lines.find(|l| l["method"] == "session/cancel").is_none() {
                                return;
                            }
                            stop = "cancelled";
                            break;
                        }
                        "hang" => while lines.next().is_some() {},
                        "die" => return,
                        _ => {}
                    }
                }
                send(reply(json!({"stopReason": stop})));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn say_splits_text_on_a_character_boundary() {
        let prompt = json!({"jsonrpc": "2.0", "id": 2, "method": "session/prompt", "params": {"prompt": [{"text": "say é"}]}});
        let mut out = Vec::new();
        serve(std::io::Cursor::new(format!("{prompt}\n")), &mut out, false, |_, _| Ok(String::new()));
        let text = String::from_utf8(out).unwrap();
        let chunks: Vec<String> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["method"] == "session/update")
            .filter_map(|v| v["params"]["update"]["content"]["text"].as_str().map(str::to_string))
            .collect();
        assert_eq!(chunks.concat(), "é");
        assert_eq!(chunks.len(), 2, "say streams text in two pieces");
    }
}
