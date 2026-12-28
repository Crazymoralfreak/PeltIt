// SPDX-License-Identifier: Apache-2.0

//! PeltIt as a server: `peltit mcp`. One message is one line on the standard
//! streams. A program that connects can do what the assistant in the window
//! can, under the same rules of the user.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, Scope};
use std::time::{Duration, Instant};

use peltit_tools::{Call, Refusal, Tools, rules};
use serde_json::{Value, json};

use crate::protocol::{
    CAPABILITIES_KEY, INVALID_PARAMS, INVALID_REQUEST, LEGACY, METHOD_NOT_FOUND, MODERN,
    PARSE_ERROR, SERVER_KEY, UNSUPPORTED_VERSION, VERSION_KEY, failure, me, notification, response,
    supported,
};

/// The time between two words about the progress.
const PROGRESS: Duration = Duration::from_millis(500);
/// Tools that change nothing.
const READS: [&str; 7] = [
    "status",
    "list_files",
    "file_info",
    "list_library",
    "pipeline_guide",
    "read_project",
    "search_help",
];

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

struct State<'a, W> {
    tools: &'a Tools,
    out: Mutex<W>,
    /// The calls that run, by the id of the request.
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// The client has said `initialize`.
    greeted: AtomicBool,
}

impl<W: Write> State<'_, W> {
    fn send(&self, message: &Value) {
        let line = format!("{message}\n");
        let mut out = held(&self.out);
        let sent = out.write_all(line.as_bytes()).and_then(|()| out.flush());
        drop(out);
        if sent.is_err() {
            // Nobody waits for the results any more.
            self.stop_all();
        }
    }

    fn stop_all(&self) {
        for go_on in held(&self.running).values() {
            go_on.store(false, Ordering::Relaxed);
        }
    }
}

fn instructions(tools: &Tools) -> String {
    let rules = rules(&(tools.agents)());
    format!(
        "PeltIt makes game assets from 3D models: UV unwrapping, baking maps from a High-Poly to a Low-Poly, PBR materials, export to Unreal, Unity and Godot. Work is a pipeline in a .peltit project; read pipeline_guide, make it with edit_pipeline and run it with run_pipeline, or run a ready recipe from list_library. Pass absolute paths. {rules}"
    )
}

fn list(tools: &Tools) -> Value {
    let all = tools.specs().into_iter().map(|tool| {
        let reads = READS.contains(&tool.name.as_str());
        json!({
            "name": tool.name,
            "description": tool.description,
            "inputSchema": tool.schema,
            "annotations": { "readOnlyHint": reads, "openWorldHint": tool.name == "install_network" },
        })
    });
    json!({ "tools": all.collect::<Vec<_>>() })
}

/// A refusal is a result too, so the model reads why and tries another way.
fn told(done: Result<Value, Refusal>) -> Value {
    let failed = done.is_err();
    let text = done.unwrap_or_else(|e| e.told()).to_string();
    json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
}

/// Which era a request belongs to, or what is wrong with it.
fn is_modern<W>(
    state: &State<'_, W>,
    id: &Value,
    method: &str,
    meta: &Value,
) -> Result<bool, Value> {
    let Some(version) = meta.get(VERSION_KEY) else {
        let legacy =
            state.greeted.load(Ordering::Relaxed) || matches!(method, "initialize" | "ping");
        let text = format!("_meta lacks {VERSION_KEY}, and there was no initialize");
        return legacy
            .then_some(false)
            .ok_or_else(|| failure(id, INVALID_PARAMS, &text));
    };
    if version != MODERN {
        let mut wrong = failure(id, UNSUPPORTED_VERSION, "Unsupported protocol version");
        wrong["error"]["data"] = json!({ "supported": supported(), "requested": version });
        return Err(wrong);
    }
    if !meta[CAPABILITIES_KEY].is_object() {
        let text = format!("_meta lacks {CAPABILITIES_KEY}");
        return Err(failure(id, INVALID_PARAMS, &text));
    }
    Ok(true)
}

fn handle<'scope, W: Write + Send>(
    scope: &'scope Scope<'scope, '_>,
    state: &'scope State<'scope, W>,
    message: &Value,
) {
    let Some(method) = message["method"].as_str() else {
        if message.get("result").is_none() && message.get("error").is_none() {
            state.send(&failure(&Value::Null, INVALID_REQUEST, "not a request"));
        }
        return;
    };
    let params = &message["params"];
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        if method == "notifications/cancelled"
            && let Some(go_on) = held(&state.running).get(&params["requestId"].to_string())
        {
            go_on.store(false, Ordering::Relaxed);
        }
        return;
    };
    let modern = match is_modern(state, &id, method, &params["_meta"]) {
        Ok(modern) => modern,
        Err(wrong) => return state.send(&wrong),
    };
    let answer = |mut result: Value| {
        if modern {
            result["resultType"] = json!("complete");
        }
        state.send(&response(&id, &result));
    };
    let capabilities = json!({ "tools": {} });
    match method {
        "server/discover" if modern => answer(json!({
            "supportedVersions": supported(),
            "capabilities": capabilities,
            "instructions": instructions(state.tools),
            // The rules of the user may change at any time.
            "ttlMs": 0,
            "cacheScope": "private",
            "_meta": { SERVER_KEY: me() },
        })),
        "initialize" if !modern => {
            state.greeted.store(true, Ordering::Relaxed);
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let known = LEGACY.iter().find(|v| **v == asked);
            answer(json!({
                "protocolVersion": known.unwrap_or(&LEGACY[0]),
                "capabilities": capabilities,
                "serverInfo": me(),
                "instructions": instructions(state.tools),
            }));
        }
        "ping" => answer(json!({})),
        "tools/list" => {
            let mut all = list(state.tools);
            if modern {
                all["ttlMs"] = json!(3_600_000);
                all["cacheScope"] = json!("public");
            }
            answer(all);
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default().to_owned();
            if !state.tools.specs().iter().any(|t| t.name == name) {
                let text = format!("there is no tool called {name}");
                return state.send(&failure(&id, INVALID_PARAMS, &text));
            }
            let arguments = match &params["arguments"] {
                Value::Null => json!({}),
                given => given.clone(),
            };
            let token = params["_meta"].get("progressToken").cloned();
            let (key, go_on) = (id.to_string(), Arc::new(AtomicBool::new(true)));
            held(&state.running).insert(key.clone(), Arc::clone(&go_on));
            scope.spawn(move || {
                let last = Mutex::new((Instant::now(), 0.0f32));
                let share = |x: f32| {
                    let Some(token) = &token else {
                        return;
                    };
                    let mut last = held(&last);
                    // It must only grow.
                    if last.0.elapsed() >= PROGRESS && x > last.1 {
                        *last = (Instant::now(), x);
                        let params = json!({ "progressToken": token, "progress": x, "total": 1 });
                        state.send(&notification("notifications/progress", &params));
                    }
                };
                let call = Call {
                    go_on: &|| go_on.load(Ordering::Relaxed),
                    share: &share,
                };
                let mut result = told(state.tools.call(&name, &arguments, &call));
                held(&state.running).remove(&key);
                if modern {
                    result["resultType"] = json!("complete");
                }
                state.send(&response(&id, &result));
            });
        }
        // Clients of the older revisions look for them unasked.
        "resources/list" if !modern => answer(json!({ "resources": [] })),
        "prompts/list" if !modern => answer(json!({ "prompts": [] })),
        _ => {
            let text = format!("there is no method called {method}");
            state.send(&failure(&id, METHOD_NOT_FOUND, &text));
        }
    }
}

/// Serves until the input ends. Calls run side by side, and those that are
/// left at the end are cancelled.
pub fn serve(tools: &Tools, input: impl BufRead, out: impl Write + Send) {
    let state = State {
        tools,
        out: Mutex::new(out),
        running: Mutex::default(),
        greeted: AtomicBool::new(false),
    };
    thread::scope(|scope| {
        for line in input.lines() {
            let Ok(line) = line else {
                break;
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(Value::Array(batch)) => {
                    for message in &batch {
                        handle(scope, &state, message);
                    }
                }
                Ok(message) => handle(scope, &state, &message),
                Err(_) => state.send(&failure(&Value::Null, PARSE_ERROR, "invalid JSON")),
            }
        }
        state.stop_all();
    });
}
