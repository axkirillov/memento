use crate::commit;
use nvim_rpc::{Buffer, Client};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

fn tools() -> Value {
    json!([
        {
            "name": "read_buffer",
            "description": "Read the current text of the file's Neovim buffer, including edits that are not saved.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "edit_buffer",
            "description": "Replace one passage of the buffer. old_text must match exactly one place in the buffer, so include enough surrounding text. Nothing is written to disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "old_text": { "type": "string" },
                    "new_text": { "type": "string" }
                },
                "required": ["old_text", "new_text"]
            }
        },
        {
            "name": "write_buffer",
            "description": "Replace the whole text of the buffer. Prefer edit_buffer for small changes. Nothing is written to disk.",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }
        },
        {
            "name": "commit",
            "description": "Save the buffer to disk and commit the file to Git with the given message. Only this file is committed. Use it when the user asks you to commit.",
            "inputSchema": {
                "type": "object",
                "properties": { "message": { "type": "string" } },
                "required": ["message"]
            }
        }
    ])
}

fn call(socket: &str, path: &str, name: &str, arguments: &Value) -> Result<String, String> {
    let client = Client::connect(Path::new(socket))
        .map_err(|error| format!("Could not reach Neovim: {error}"))?;
    let buffer = Buffer::find(&client, path)?;
    let text = |key: &str| {
        arguments
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{key} is required"))
    };
    match name {
        "read_buffer" => Ok(buffer.text()),
        "edit_buffer" => {
            let old_text = text("old_text")?;
            let current = buffer.text();
            match current.matches(old_text).count() {
                _ if old_text.is_empty() => Err("old_text is empty".into()),
                0 => Err("old_text is not in the buffer. Call read_buffer and try again.".into()),
                1 => {
                    buffer
                        .replace_text(&client, &current.replacen(old_text, text("new_text")?, 1))?;
                    Ok("The buffer is edited. It is not saved.".into())
                }
                count => Err(format!(
                    "old_text matches {count} places. Include more surrounding text."
                )),
            }
        }
        "write_buffer" => {
            buffer.replace_text(&client, text("text")?)?;
            Ok("The buffer is replaced. It is not saved.".into())
        }
        "commit" => {
            let message = text("message")?;
            buffer.save(&client)?;
            commit::commit_with_message(path, message)
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

fn answer(socket: &str, path: &str, method: &str, params: &Value) -> Result<Value, Value> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or("2025-06-18".into()),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "memento", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            let (text, failed) = match call(socket, path, name, &arguments) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": failed }))
        }
        _ => Err(json!({ "code": -32601, "message": format!("Unknown method {method}") })),
    }
}

pub fn run(socket: &str, path: &str) {
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
            continue;
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(json!({}));
        let reply = match answer(socket, path, method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        };
        if writeln!(output, "{reply}")
            .and_then(|()| output.flush())
            .is_err()
        {
            return;
        }
    }
}
