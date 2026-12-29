// SPDX-License-Identifier: Apache-2.0

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use peltit_secrets::MemoryStore;
use peltit_settings::{Agents, Paths};
use peltit_tools::Tools;
use peltit_work::run::Runner;
use serde_json::json;

use super::*;
use crate::protocol::{CAPABILITIES_KEY, MODERN, VERSION_KEY};

const ROLE: &str = "PELTIT_TEST_SERVER";

fn tools(folder: &std::path::Path) -> Tools {
    let paths = Paths::portable_in(folder);
    let ai = Arc::new(peltit_ai::Ai::new(paths.models_dir()));
    let agents = Agents {
        folders: vec![folder.to_owned()],
        ..Agents::default()
    };
    Tools {
        runner: Arc::new(Mutex::new(Runner::new(Arc::clone(&ai)))),
        paths,
        ai,
        agents: Arc::new(move || agents.clone()),
        host: None,
    }
}

#[derive(Clone, Default)]
struct Page(Arc<Mutex<Vec<u8>>>);

impl Write for Page {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What the server says to these lines.
fn talk(messages: &[Value]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let text: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let page = Page::default();
    serve(&tools(dir.path()), Cursor::new(text), page.clone());
    let bytes = page.0.lock().unwrap().clone();
    let lines = bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    lines.map(|l| serde_json::from_slice(l).unwrap()).collect()
}

fn meta() -> Value {
    json!({ VERSION_KEY: MODERN, CAPABILITIES_KEY: {} })
}

#[test]
fn both_eras_are_served() {
    let answers = talk(&[
        json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": { "_meta": meta() } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "_meta": meta() } }),
    ]);
    assert_eq!(answers[0]["result"]["supportedVersions"][0], MODERN);
    assert_eq!(answers[0]["result"]["resultType"], "complete");
    assert!(answers[1]["result"]["tools"].as_array().unwrap().len() > 8);

    let answers = talk(&[
        json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": "b", "method": "tools/list" }),
    ]);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[0]["id"], "a");
    assert!(answers[1]["result"]["tools"][0]["inputSchema"].is_object());
}

#[test]
fn what_makes_no_sense_is_refused_with_its_number() {
    let mut other = meta();
    other[VERSION_KEY] = json!("2031-01-01");
    let answers = talk(&[
        json!({ "id": 1, "method": "tools/list" }),
        json!({ "id": 2, "method": "tools/list", "params": { "_meta": other } }),
        json!({ "id": 3, "method": "tools/list", "params": { "_meta": { VERSION_KEY: MODERN } } }),
        json!({ "id": 4, "method": "dance", "params": { "_meta": meta() } }),
        json!({ "id": 5, "method": "tools/call", "params": { "_meta": meta(), "name": "dance" } }),
        json!(7),
    ]);
    let codes: Vec<i64> = answers
        .iter()
        .map(|a| a["error"]["code"].as_i64().unwrap())
        .collect();
    assert_eq!(codes, [-32602, -32022, -32602, -32601, -32602, -32600]);
    assert_eq!(answers[1]["error"]["data"]["requested"], "2031-01-01");
}

/// Not a test: the others start this program as their server.
#[test]
#[ignore = "a server for the other tests"]
fn a_server_for_the_other_tests() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let input = std::io::stdin().lock();
    match role.as_str() {
        "own" => serve(&tools(dir.path()), input, std::io::stdout()),
        "dies" => {
            let _ = std::io::stderr().write_all(b"no licence found\n");
        }
        _ => {
            // One of the old ones, which asks its client back.
            let mut out = std::io::stdout();
            let mut say = |m: Value| writeln!(out, "{m}").unwrap();
            for line in input.lines().map_while(Result::ok) {
                let m: Value = serde_json::from_str(&line).unwrap();
                let id = m["id"].clone();
                match m["method"].as_str() {
                    Some("initialize") => {
                        say(json!({ "id": 99, "method": "ping" }));
                        say(json!({ "id": id, "result": {
                            "protocolVersion": "2024-11-05", "serverInfo": { "name": "Old" },
                        } }));
                    }
                    Some("tools/list") => say(json!({ "id": id, "result": { "tools": [
                        { "name": "wait" }, { "name": "secret" },
                    ] } })),
                    Some("tools/call") if m["params"]["name"] == "secret" => {
                        let text = std::env::var("TOKEN").unwrap_or_default();
                        say(json!({ "id": id, "result": { "content": [
                            { "type": "text", "text": text }, { "type": "image" },
                        ] } }));
                    }
                    Some("server/discover") if role == "old" => {
                        say(json!({ "id": id, "error": { "code": -32600, "message": "?" } }));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn program(role: &str) -> (Server, MemoryStore) {
    let exe = std::env::current_exe().unwrap();
    let args = "a_server_for_the_other_tests --ignored --nocapture";
    let server = Server {
        id: role.to_owned(),
        name: format!("My {role}"),
        on: true,
        command: exe.display().to_string(),
        args: args.split(' ').map(str::to_owned).collect(),
        env: vec![ROLE.to_owned(), "TOKEN".to_owned()],
        ..Server::default()
    };
    let secrets = MemoryStore::default();
    secrets.set(&secret(&server, Some(ROLE)), role).unwrap();
    secrets
        .set(&secret(&server, Some("TOKEN")), "s3cret")
        .unwrap();
    (server, secrets)
}

#[test]
fn a_server_of_today_and_an_old_one_are_used_alike() {
    let (server, secrets) = program("own");
    let servers = Servers::default();
    let client = servers.join(&server, &secrets, false, &|| true).unwrap();
    assert!(client.name.starts_with("PeltIt "));
    let status = client.call("status", &json!({}), &|| true).unwrap();
    assert!(
        status["text"]
            .as_str()
            .unwrap()
            .contains("may_replace_files")
    );
    let e = client.call("status", &json!({ "x": 1 }), &|| true);
    assert!(matches!(e, Err(Fault::Refused(why)) if why.contains("arguments")));
    // It is not started twice.
    let again = servers.join(&server, &secrets, false, &|| true).unwrap();
    assert!(Arc::ptr_eq(&client, &again));

    let (server, secrets) = program("old");
    let client = servers.join(&server, &secrets, false, &|| true).unwrap();
    assert_eq!(client.name, "Old");
    let told = client.call("secret", &json!({}), &|| true).unwrap();
    assert_eq!(
        told,
        json!({ "text": "s3cret", "attachments_not_shown": 1 })
    );
    let start = Instant::now();
    let go_on = || start.elapsed() < Duration::from_millis(200);
    let e = client.call("wait", &json!({}), &go_on).unwrap_err();
    assert_eq!(e, Fault::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(2));
}

/// It answers nothing to what it does not know.
#[test]
fn a_silent_old_server_is_greeted_in_its_way() {
    let (server, secrets) = program("silent");
    let client = Servers::default().join(&server, &secrets, false, &|| true);
    assert_eq!(client.unwrap().tools.len(), 2);
}

#[test]
fn a_server_that_fails_says_why() {
    let (mut server, secrets) = program("dies");
    let servers = Servers::default();
    let e = servers
        .join(&server, &secrets, false, &|| true)
        .err()
        .unwrap();
    assert!(
        matches!(&e, Fault::Gone(why) if why.contains("no licence found")),
        "{e}"
    );
    server.command = "peltit-no-such-program".to_owned();
    let e = servers
        .join(&server, &secrets, false, &|| true)
        .err()
        .unwrap();
    assert!(matches!(e, Fault::Start(_)));
    server.url = "https://mcp.example.com/mcp".to_owned();
    let e = servers
        .join(&server, &secrets, false, &|| true)
        .err()
        .unwrap();
    assert_eq!(e, Fault::Outside("mcp.example.com".to_owned()));
}

#[test]
fn the_user_decides_which_tools_of_others_are_used() {
    let (mut server, secrets) = program("old");
    let servers = Arc::new(Servers::default());
    servers.join(&server, &secrets, false, &|| true).unwrap();
    let settings = |server: &Server| {
        let settings = Settings {
            servers: vec![server.clone()],
            ..Settings::default()
        };
        Remote {
            servers: Arc::clone(&servers),
            secrets: Arc::new(MemoryStore::default()),
            settings: Arc::new(move || settings.clone()),
        }
    };
    let call = Call {
        go_on: &|| true,
        share: &|_| {},
    };
    let remote = settings(&server);
    let names: Vec<String> = remote.specs().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["My_old__wait", "My_old__secret"]);
    assert!(remote.asks("My_old__secret"));
    server.tools.insert("secret".to_owned(), Permit::Allow);
    server.tools.insert("wait".to_owned(), Permit::Deny);
    let remote = settings(&server);
    assert!(!remote.asks("My_old__secret"));
    assert_eq!(remote.specs().len(), 1);
    assert!(remote.call("My_old__secret", &json!({}), &call).is_ok());
    assert_eq!(
        remote
            .call("My_old__wait", &json!({}), &call)
            .unwrap_err()
            .code,
        "denied"
    );
    server.on = false;
    servers.tidy(&[server]);
    assert!(servers.get("old").is_none());
}

#[test]
fn names_of_tools_are_such_that_models_take_them() {
    let server = Server {
        name: "Мой сервер".to_owned(),
        id: "id7".to_owned(),
        ..Server::default()
    };
    assert_eq!(known_as(&server, "a.b"), "id7__a_b");
    let long = "x".repeat(80);
    let (a, b) = (
        known_as(&server, &format!("{long}1")),
        known_as(&server, &format!("{long}2")),
    );
    assert!(a != b && a.len() <= 64 && b.len() <= 64);
}

/// Answers each request by HTTP, and tells their heads and bodies.
fn web(answer: fn(&str, &Value) -> (&'static str, String)) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (send, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.to_lowercase();
                if let Some(n) = line.strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let (status, text) = answer(&head, &serde_json::from_slice(&body).unwrap());
            let _ = send.send(head);
            let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
            let _ = reader.get_mut().write_all((head + &text).as_bytes());
        }
    });
    (url, heard)
}

fn plain(message: &Value) -> String {
    let text = message.to_string();
    let length = text.len();
    format!("Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n{text}")
}

fn at(url: String) -> (Server, MemoryStore) {
    let server = Server {
        id: "web".to_owned(),
        name: "Web".to_owned(),
        on: true,
        url,
        ..Server::default()
    };
    let secrets = MemoryStore::default();
    secrets.set(&secret(&server, None), "key-1").unwrap();
    (server, secrets)
}

#[test]
fn a_server_of_today_is_reached_by_http() {
    let (url, heard) = web(|_, m| {
        let id = &m["id"];
        assert_eq!(m["params"]["_meta"][VERSION_KEY], MODERN);
        let result = match m["method"].as_str().unwrap() {
            "server/discover" => json!({ "supportedVersions": [MODERN] }),
            "tools/list" => json!({ "tools": [{ "name": "меч", "inputSchema": {
                "type": "object", "properties": { "region": { "x-mcp-header": "Region" } },
            } }] }),
            _ => json!({ "content": [{ "type": "text", "text": "cut" }] }),
        };
        ("200 OK", plain(&json!({ "id": id, "result": result })))
    });
    let (server, secrets) = at(url);
    let client = Servers::default()
        .join(&server, &secrets, false, &|| true)
        .unwrap();
    let told = client
        .call("меч", &json!({ "region": "eu" }), &|| true)
        .unwrap();
    assert_eq!(told["text"], "cut");
    let heads: Vec<String> = heard.try_iter().collect();
    assert_eq!(heads.len(), 3);
    assert!(
        heads
            .iter()
            .all(|h| h.contains("authorization: bearer key-1"))
    );
    assert!(
        heads
            .iter()
            .all(|h| h.contains("mcp-protocol-version: 2026-07-28"))
    );
    assert!(heads[2].contains("mcp-method: tools/call"));
    assert!(heads[2].contains("mcp-name: =?base64?") && heads[2].contains("mcp-param-region: eu"));
}

#[test]
fn an_old_server_is_reached_by_http_with_its_session() {
    let (url, heard) = web(|head, m| {
        let id = &m["id"];
        match m["method"].as_str().unwrap() {
            "server/discover" => ("400 Bad Request", "Content-Length: 2\r\n\r\nno".to_owned()),
            "initialize" => {
                let result = json!({ "protocolVersion": "2025-06-18" });
                let text = plain(&json!({ "id": id, "result": result }));
                ("200 OK", format!("Mcp-Session-Id: s1\r\n{text}"))
            }
            _ if !head.contains("mcp-session-id: s1") => ("400 Bad Request", plain(&json!({}))),
            "notifications/initialized" => ("202 Accepted", "Content-Length: 0\r\n\r\n".to_owned()),
            _ => {
                // As events, with others before the answer.
                let answer = json!({ "id": id, "result": { "tools": [{ "name": "a" }] } });
                let text = format!(
                    ": hello\n\ndata: {{\"method\":\"notifications/progress\"}}\n\nevent: message\ndata: {answer}\n\n"
                );
                (
                    "200 OK",
                    format!("Content-Type: text/event-stream\r\n\r\n{text}"),
                )
            }
        }
    });
    let (server, secrets) = at(url);
    let client = Servers::default()
        .join(&server, &secrets, false, &|| true)
        .unwrap();
    assert_eq!(client.tools[0].name, "a");
    let heads: Vec<String> = heard.try_iter().collect();
    assert!(heads[3].contains("mcp-protocol-version: 2025-06-18"));
}

#[test]
fn a_wrong_key_is_told_apart() {
    let (url, _heard) = web(|_, _| ("401 Unauthorized", "Content-Length: 0\r\n\r\n".to_owned()));
    let (server, secrets) = at(url);
    let e = Servers::default().join(&server, &secrets, false, &|| true);
    assert_eq!(e.err().unwrap(), Fault::Key);
}
