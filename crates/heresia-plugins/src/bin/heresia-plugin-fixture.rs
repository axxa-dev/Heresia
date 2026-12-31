//! Test-only plugin service. It echoes what it receives as operations so tests can
//! observe the host contract, and misbehaves on request to exercise fail-closed paths.
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    let mut reading_count = false;
    for line in stdin.lock().lines() {
        let event: Value = serde_json::from_str(&line?).unwrap_or(Value::Null);
        let reply = match event["event"].as_str() {
            Some("start") => {
                json!({"op": "upsert", "item": {"id": "status", "placement": "status", "title": "Fixture", "elements": [{"k": "text", "text": format!("settings {}", event["settings"])}]}})
            }
            Some("processes") => {
                json!({"op": "notify", "message": format!("processes reset={} added={} removed={}", event["reset"], event["added"].as_array().map_or(0, Vec::len), event["removed"].as_array().map_or(0, Vec::len))})
            }
            Some("process-count") => {
                reading_count = false;
                json!({"op": "notify", "message": format!("count {}", event["sample"]["total"])})
            }
            Some("operation-denied") if std::mem::take(&mut reading_count) => {
                json!({"op": "notify", "message": "operation denied"})
            }
            Some("action") => match event["action"].as_str() {
                Some("flood") => {
                    for _ in 0..5000 {
                        writeln!(out, r#"{{"op":"notify","message":"flood"}}"#)?;
                    }
                    out.flush()?;
                    continue;
                }
                Some("garbage") => {
                    writeln!(out, "not json")?;
                    json!({"op": "notify", "message": "after garbage"})
                }
                Some("unterminated") => {
                    out.write_all(&vec![b'x'; heresia_api::MAX_OPERATION_FRAME_BYTES + 1])?;
                    out.flush()?;
                    continue;
                }
                Some("exit") => return Ok(()),
                Some("request-control") => {
                    json!({"op": "command", "name": "navigate", "args": {"view": "apps"}})
                }
                Some("workspace-offer") => {
                    let id = event["target"]["id"].clone();
                    let elements = event["target"]["elements"].clone();
                    let placement = event["target"]["placement"].as_str().unwrap_or("workspace");
                    for operation in [
                        json!({"op":"set-setting", "key":"allow_page", "value":true}),
                        json!({"op":"upsert", "item":{"id":id,"placement":placement,"title":"Offered page","elements":elements}}),
                    ] {
                        serde_json::to_writer(&mut out, &operation)?;
                        out.write_all(b"\n")?;
                    }
                    json!({"op":"notify", "message":"offer sent"})
                }
                Some("read-count") => {
                    reading_count = true;
                    json!({"op": "read-process-count"})
                }
                Some(other) => {
                    json!({"op": "notify", "message": format!("action {other} target {}", event["target"])})
                }
                None => continue,
            },
            Some("stop") => return Ok(()),
            _ => continue,
        };
        serde_json::to_writer(&mut out, &reply)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}
