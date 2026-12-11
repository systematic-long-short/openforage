use std::collections::BTreeMap;
use std::io::{BufRead, Write};

use forager_core::Kernel;
use forager_types::Exit;
use serde_json::{Value, json};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const PARSE_ERROR: i64 = -32700;
const UNKNOWN_METHOD: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;

struct Server {
    kernel: Kernel,
    names: BTreeMap<String, String>,
}

pub fn serve() -> Exit {
    let kernel = match Kernel::start() {
        Ok(kernel) => kernel,
        Err(error) => {
            eprintln!("forager: {error}");
            return Exit::NeedsAction;
        }
    };
    let mut server = Server {
        kernel,
        names: BTreeMap::new(),
    };
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let Ok(n) = input.read_until(b'\n', &mut raw) else {
            break;
        };
        if n == 0 {
            break;
        }
        let reply = match std::str::from_utf8(&raw) {
            Ok(line) => match server.answer(line) {
                Some(reply) => reply,
                None => continue,
            },
            Err(_) => error(&Value::Null, PARSE_ERROR, "the message is not valid UTF-8"),
        };
        if writeln!(output, "{reply}")
            .and_then(|()| output.flush())
            .is_err()
        {
            break;
        }
    }
    Exit::Done
}

impl Server {
    fn answer(&mut self, line: &str) -> Option<Value> {
        if line.trim().is_empty() {
            return None;
        }
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return Some(error(&Value::Null, PARSE_ERROR, "the message is not JSON"));
        };
        let id = request.get("id")?.clone();
        let params = &request["params"];
        let reply = match request["method"].as_str().unwrap_or_default() {
            "initialize" => ok(&id, &initialize(params)),
            "ping" => ok(&id, &json!({})),
            "tools/list" => match self.tools_list() {
                Ok(tools) => ok(&id, &tools),
                Err(message) => error(&id, INTERNAL_ERROR, &message),
            },
            "tools/call" => ok(&id, &self.tools_call(params)),
            _ => error(&id, UNKNOWN_METHOD, "unknown method"),
        };
        Some(reply)
    }

    fn tools_list(&mut self) -> Result<Value, String> {
        let tools = self.call("tools.list", json!({"caller": "mcp"}))?;
        let mut served = Vec::new();
        for tool in tools.as_array().into_iter().flatten() {
            let Some(dotted) = tool["name"].as_str() else {
                continue;
            };
            let name = dotted.replace('.', "_");
            self.names.insert(name.clone(), dotted.to_owned());
            served.push(json!({"name": name, "description": tool["description"], "inputSchema": tool["input"]}));
        }
        Ok(json!({"tools": served}))
    }

    fn tools_call(&mut self, params: &Value) -> Value {
        if self.names.is_empty() {
            let _ = self.tools_list();
        }
        let asked = params["name"].as_str().unwrap_or_default();
        let Some(dotted) = self.names.get(asked).cloned() else {
            return content(
                &format!("unknown tool {asked}; tools/list lists the tools"),
                true,
            );
        };
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        match self.call(
            "tools.call",
            json!({"tool": dotted, "args": arguments, "caller": "mcp"}),
        ) {
            Ok(value) => content(&value.to_string(), false),
            Err(message) => content(&message, true),
        }
    }

    fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        match self.kernel.call(name, args) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(failure)) => Err(failure.message),
            Err(error) => Err(error.to_string()),
        }
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or_default();
    let version = VERSIONS
        .iter()
        .find(|known| **known == asked)
        .unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "forager", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn content(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn ok(id: &Value, result: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
