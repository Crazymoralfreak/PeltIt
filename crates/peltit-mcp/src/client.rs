// SPDX-License-Identifier: Apache-2.0

//! A client of other servers: programs that talk over their standard
//! streams, and addresses that are reached by HTTP.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use peltit_ai::chat::{ChatFault, may_talk};
use peltit_settings::Server;
use peltit_update::{agent, ureq};
use serde_json::{Value, json};

use crate::protocol::{
    HEADER_MISMATCH, LEGACY, METHOD_NOT_FOUND, MISSING_CAPABILITY, MODERN, SERVER_KEY,
    UNSUPPORTED_VERSION, failure, header, me, notification, request, response, signed, wanted,
};

/// `npx` may have to download the server first.
const GREETING: Duration = Duration::from_secs(60);
/// After it a silent server is greeted in the older way too.
const PROBE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 6 });
const CALL: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(50);
const PAGES: usize = 50;
const TOOLS: usize = 500;
const MOST: u64 = 64 << 20;
/// The most text of a result, in bytes.
const TEXT: usize = 64_000;
/// The last words of a program that has failed.
const WORDS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The program did not start.
    Start(String),
    /// The server has ended or let go, with its last words.
    Gone(String),
    Timeout,
    BadAddress,
    Outside(String),
    OpenLine,
    /// The address wants a key, or another one.
    Key,
    Network(String),
    /// No revision that both sides know.
    Version(String),
    /// The server says no.
    Refused(String),
    Cancelled,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Start(why) => write!(f, "the server did not start: {why}"),
            Fault::Gone(why) if why.is_empty() => write!(f, "the server has ended"),
            Fault::Gone(why) => write!(f, "the server has ended: {why}"),
            Fault::Timeout => write!(f, "the server does not answer"),
            Fault::BadAddress => write!(f, "the address makes no sense"),
            Fault::Outside(host) => write!(f, "{host} is not on this computer"),
            Fault::OpenLine => write!(f, "a key is sent only over https"),
            Fault::Key => write!(f, "the server wants another key"),
            Fault::Network(why) | Fault::Refused(why) => write!(f, "{why}"),
            Fault::Version(their) => write!(f, "the server speaks {their}, which is not known"),
            Fault::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Fault {}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

/// A server with its secrets, ready to be called.
#[derive(Clone, Default)]
pub struct Target {
    pub server: Server,
    pub env: Vec<(String, String)>,
    pub key: Option<String>,
    /// Addresses outside this computer are allowed.
    pub outside: bool,
}

pub(crate) type GoOn<'a> = &'a (dyn Fn() -> bool + Sync);

/// The program of a server. It ends with it.
struct Process {
    child: Child,
    stdin: Option<ChildStdin>,
    incoming: Receiver<Value>,
    words: Arc<Mutex<String>>,
}

struct Http {
    url: String,
    key: Option<String>,
    session: Option<String>,
    version: Option<&'static str>,
}

enum Link {
    Process(Process),
    Http(Http),
}

fn start(target: &Target) -> Result<Child, Fault> {
    let program = target.server.command.trim();
    if program.is_empty() {
        return Err(Fault::Start("no program is given".to_owned()));
    }
    let mut names = vec![program.to_owned()];
    if cfg!(windows) && Path::new(program).extension().is_none() {
        // `npx` is a script there.
        names.extend(["cmd", "bat"].map(|end| format!("{program}.{end}")));
    }
    let mut last = String::new();
    for name in names {
        let mut command = Command::new(&name);
        peltit_system::with_search_path(&mut command);
        command
            .args(&target.server.args)
            .envs(target.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(e) => {
                last = e.to_string();
                if e.kind() != ErrorKind::NotFound {
                    break;
                }
            }
        }
    }
    Err(Fault::Start(last))
}

/// Reads one line, but not more than fits into the memory. False at the end.
fn line(from: &mut impl BufRead, into: &mut Vec<u8>) -> bool {
    into.clear();
    let read = from.by_ref().take(MOST).read_until(b'\n', into);
    read.is_ok_and(|n| n > 0 && (n as u64) < MOST)
}

impl Process {
    fn new(target: &Target) -> Result<Self, Fault> {
        let mut child = start(target)?;
        let stdin = child.stdin.take();
        let (send, incoming) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            thread::spawn(move || {
                let (mut out, mut bytes) = (BufReader::new(out), Vec::new());
                while line(&mut out, &mut bytes) {
                    // What is no JSON is stray output of the program.
                    let Ok(message) = serde_json::from_slice(&bytes) else {
                        continue;
                    };
                    if send.send(message).is_err() {
                        break;
                    }
                }
            });
        }
        let words = Arc::new(Mutex::new(String::new()));
        if let Some(err) = child.stderr.take() {
            let words = Arc::clone(&words);
            thread::spawn(move || {
                let (mut err, mut bytes) = (BufReader::new(err), Vec::new());
                while line(&mut err, &mut bytes) {
                    let mut words = words.lock().unwrap_or_else(PoisonError::into_inner);
                    words.push_str(&String::from_utf8_lossy(&bytes));
                    let from = words.ceil_char_boundary(words.len().saturating_sub(WORDS));
                    words.drain(..from);
                }
            });
        }
        Ok(Self {
            child,
            stdin,
            incoming,
            words,
        })
    }

    fn gone(&self) -> Fault {
        // Its last words may still be on the way.
        thread::sleep(POLL);
        let words = self.words.lock().unwrap_or_else(PoisonError::into_inner);
        Fault::Gone(words.trim().to_owned())
    }

    fn write(&mut self, message: &Value) -> Result<(), Fault> {
        let line = format!("{message}\n");
        let sent = self.stdin.as_mut().is_some_and(|stdin| {
            let written = stdin.write_all(line.as_bytes());
            written.and_then(|()| stdin.flush()).is_ok()
        });
        if sent { Ok(()) } else { Err(self.gone()) }
    }

    /// Waits for the answer to one of the requests.
    fn wait(&mut self, ids: &[u64], until: Instant, go_on: GoOn<'_>) -> Result<Value, Fault> {
        loop {
            if !go_on() {
                for id in ids {
                    let about = json!({ "requestId": id, "reason": "cancelled by the user" });
                    let _ = self.write(&notification("notifications/cancelled", &about));
                }
                return Err(Fault::Cancelled);
            }
            if Instant::now() >= until {
                return Err(Fault::Timeout);
            }
            let message = match self.incoming.recv_timeout(POLL) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(self.gone()),
            };
            if let Some(method) = message["method"].as_str() {
                // Older servers ask their client too.
                if let Some(id) = message.get("id").filter(|id| !id.is_null()) {
                    let answer = match method {
                        "ping" => response(id, &json!({})),
                        "roots/list" => response(id, &json!({ "roots": [] })),
                        _ => failure(id, METHOD_NOT_FOUND, "not supported"),
                    };
                    self.write(&answer)?;
                }
            } else if message["id"].as_u64().is_some_and(|id| ids.contains(&id)) {
                return Ok(message);
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // A closed input asks the program to end.
        self.stdin = None;
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What came over HTTP: the status, the answer and the session.
struct Heard {
    status: u16,
    message: Option<Value>,
    session: Option<String>,
}

fn is_answer(message: &Value, id: u64) -> bool {
    message.get("method").is_none()
        && (message["id"].as_u64() == Some(id) || message["id"].is_null())
}

/// Finds the answer among the events of a stream.
fn from_events(from: impl Read, id: u64, wanted: &AtomicBool) -> Option<Value> {
    let (mut from, mut bytes) = (BufReader::new(from), Vec::new());
    let mut data = String::new();
    while wanted.load(Ordering::Relaxed) && line(&mut from, &mut bytes) {
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches(['\r', '\n']);
        if let Some(rest) = text.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
        } else if text.is_empty() {
            let event: Option<Value> = serde_json::from_str(&std::mem::take(&mut data)).ok();
            if let Some(event) = event.filter(|e| is_answer(e, id)) {
                return Some(event);
            }
        }
    }
    None
}

fn exchange(
    url: &str,
    headers: &[(String, String)],
    body: &str,
    id: Option<u64>,
    whole: Duration,
    still: &AtomicBool,
) -> Result<Heard, Fault> {
    let network = |e: ureq::Error| Fault::Network(e.to_string());
    let agent = agent(Some(whole));
    let mut post = agent.post(url);
    for (name, value) in headers {
        post = post.header(name, value);
    }
    // The key and the arguments are for this address only.
    let post = post.config().http_status_as_error(false).max_redirects(0);
    let answer = post.build().send(body).map_err(network)?;
    let status = answer.status().as_u16();
    let named = |name: &str| answer.headers().get(name)?.to_str().ok().map(str::to_owned);
    let session = named("mcp-session-id");
    let kind = named("content-type").unwrap_or_default();
    let from = answer.into_body().into_reader().take(MOST);
    let message = match id {
        None => None,
        Some(id) if kind.starts_with("text/event-stream") => from_events(from, id, still),
        Some(id) => {
            let mut from = from;
            let mut bytes = Vec::new();
            let read = from.read_to_end(&mut bytes);
            read.map_err(|e| Fault::Network(e.to_string()))?;
            match serde_json::from_slice(&bytes) {
                Ok(Value::Array(all)) => all.into_iter().find(|m| is_answer(m, id)),
                Ok(one) => Some(one).filter(|m| is_answer(m, id)),
                Err(_) => None,
            }
        }
    };
    Ok(Heard {
        status,
        message,
        session,
    })
}

impl Http {
    fn send(
        &mut self,
        message: &Value,
        more: Vec<(String, String)>,
        whole: Duration,
        go_on: GoOn<'_>,
    ) -> Result<Heard, Fault> {
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let mut headers = vec![
            pair("Content-Type", "application/json"),
            pair("Accept", "application/json, text/event-stream"),
        ];
        if let Some(version) = self.version {
            headers.push(pair("MCP-Protocol-Version", version));
        }
        if let Some(session) = &self.session {
            headers.push(pair("Mcp-Session-Id", session));
        }
        if let Some(key) = &self.key {
            headers.push(pair("Authorization", &format!("Bearer {key}")));
        }
        headers.extend(more);
        let (url, body, id) = (
            self.url.clone(),
            message.to_string(),
            message["id"].as_u64(),
        );
        let still = Arc::new(AtomicBool::new(true));
        let (send, heard) = mpsc::channel();
        let wanted = Arc::clone(&still);
        // Aside, so a cancelled call returns at once.
        thread::spawn(move || {
            let _ = send.send(exchange(&url, &headers, &body, id, whole, &wanted));
        });
        loop {
            if !go_on() {
                still.store(false, Ordering::Relaxed);
                return Err(Fault::Cancelled);
            }
            match heard.recv_timeout(POLL) {
                Ok(done) => {
                    let done = done?;
                    if done.session.is_some() {
                        self.session.clone_from(&done.session);
                    }
                    return Ok(done);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Fault::Gone(String::new())),
            }
        }
    }

    /// Asks, and tells a refusal by HTTP from an answer.
    fn ask(
        &mut self,
        message: &Value,
        more: Vec<(String, String)>,
        whole: Duration,
        go_on: GoOn<'_>,
    ) -> Result<Value, Fault> {
        let heard = self.send(message, more, whole, go_on)?;
        match (heard.status, heard.message) {
            (401 | 403, _) => Err(Fault::Key),
            (404, None) if self.session.is_some() => Err(Fault::Gone(String::new())),
            (_, Some(answer)) => Ok(answer),
            (status, None) if !(200..300).contains(&status) => {
                Err(Fault::Refused(format!("the server answered {status}")))
            }
            _ => Err(Fault::Gone(String::new())),
        }
    }
}

fn result(answer: &Value) -> Result<Value, Fault> {
    match answer.get("error").filter(|e| !e.is_null()) {
        Some(e) => {
            let text = e["message"].as_str().unwrap_or("it says no");
            Err(Fault::Refused(text.chars().take(WORDS).collect()))
        }
        None => Ok(answer["result"].clone()),
    }
}

/// Whether an answer to `server/discover` comes from a server of today, and
/// whether both know the same revision.
fn is_modern(answer: &Value) -> Result<bool, Fault> {
    let versions = |list: &Value| -> Vec<String> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(|v| v.as_str().map(str::to_owned)).collect()
    };
    let code = answer["error"]["code"].as_i64();
    let theirs = match code {
        Some(UNSUPPORTED_VERSION) => versions(&answer["error"]["data"]["supported"]),
        Some(HEADER_MISMATCH | MISSING_CAPABILITY) => {
            return Err(result(answer).err().unwrap_or(Fault::Timeout));
        }
        Some(_) => return Ok(false),
        None if answer["result"]["supportedVersions"].is_array() => {
            versions(&answer["result"]["supportedVersions"])
        }
        None => return Ok(false),
    };
    if theirs.iter().any(|v| v == MODERN) {
        Ok(true)
    } else if theirs.iter().any(|v| LEGACY.contains(&v.as_str())) {
        Ok(false)
    } else {
        Err(Fault::Version(theirs.join(", ")))
    }
}

/// A server that has been greeted.
pub struct Client {
    pub tools: Vec<Tool>,
    /// The name and the version that the server gives itself.
    pub name: String,
    modern: bool,
    link: Mutex<Link>,
    next: AtomicU64,
}

impl Client {
    pub fn connect(target: &Target, go_on: GoOn<'_>) -> Result<Self, Fault> {
        let url = target.server.url.trim();
        let mut link = if url.is_empty() {
            Link::Process(Process::new(target)?)
        } else {
            may_talk(url, target.key.is_some(), target.outside).map_err(|e| match e {
                ChatFault::Outside(host) => Fault::Outside(host),
                ChatFault::OpenLine => Fault::OpenLine,
                _ => Fault::BadAddress,
            })?;
            Link::Http(Http {
                url: url.to_owned(),
                key: target.key.clone(),
                session: None,
                version: None,
            })
        };
        let (modern, hello) = greet(&mut link, go_on)?;
        let about = if modern {
            &hello["_meta"][SERVER_KEY]
        } else {
            &hello["serverInfo"]
        };
        let word = |key: &str| about[key].as_str().unwrap_or_default();
        let name = format!("{} {}", word("name"), word("version"));
        let mut client = Self {
            tools: Vec::new(),
            name: name.trim().chars().take(100).collect(),
            modern,
            link: Mutex::new(link),
            next: AtomicU64::new(3),
        };
        client.tools = client.list(go_on)?;
        Ok(client)
    }

    fn ask(
        &self,
        method: &str,
        params: Value,
        more: Vec<(String, String)>,
        whole: Duration,
        go_on: GoOn<'_>,
    ) -> Result<Value, Fault> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let params = if self.modern { signed(params) } else { params };
        let message = request(id, method, &params);
        let mut link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = match &mut *link {
            Link::Process(process) => {
                process.write(&message)?;
                process.wait(&[id], Instant::now() + whole, go_on)?
            }
            Link::Http(http) => {
                let mut headers = Vec::new();
                if self.modern {
                    headers.push(("Mcp-Method".to_owned(), method.to_owned()));
                    headers.extend(more);
                }
                http.ask(&message, headers, whole, go_on)?
            }
        };
        let result = result(&answer)?;
        match result["resultType"].as_str() {
            None | Some("complete") => Ok(result),
            Some(_) => Err(Fault::Refused(
                "the server asks for more, which PeltIt cannot answer".to_owned(),
            )),
        }
    }

    fn list(&self, go_on: GoOn<'_>) -> Result<Vec<Tool>, Fault> {
        let (mut tools, mut params) = (Vec::new(), json!({}));
        for _ in 0..PAGES {
            let page = self.ask("tools/list", params, Vec::new(), GREETING, go_on)?;
            for tool in page["tools"].as_array().into_iter().flatten() {
                let Some(name) = tool["name"].as_str().filter(|n| !n.is_empty()) else {
                    continue;
                };
                let about = tool["description"].as_str().unwrap_or_default();
                let schema = Some(&tool["inputSchema"]).filter(|s| s.is_object());
                tools.push(Tool {
                    name: name.to_owned(),
                    description: about.chars().take(4000).collect(),
                    schema: schema.cloned().unwrap_or(json!({ "type": "object" })),
                });
            }
            match page["nextCursor"].as_str() {
                Some(next) if tools.len() < TOOLS => params = json!({ "cursor": next }),
                _ => break,
            }
        }
        tools.truncate(TOOLS);
        Ok(tools)
    }

    /// Calls a tool, and gives its words back.
    pub fn call(&self, name: &str, arguments: &Value, go_on: GoOn<'_>) -> Result<Value, Fault> {
        let arguments = match arguments {
            Value::Object(_) => arguments.clone(),
            _ => json!({}),
        };
        let mut more = vec![("Mcp-Name".to_owned(), header(name))];
        if let Some(tool) = self.tools.iter().find(|t| t.name == name) {
            more.extend(wanted(&tool.schema, &arguments));
        }
        let params = json!({ "name": name, "arguments": arguments });
        read(&self.ask("tools/call", params, more, CALL, go_on)?)
    }
}

/// Finds out in which way the server wants to be greeted, and greets it.
fn greet(link: &mut Link, go_on: GoOn<'_>) -> Result<(bool, Value), Fault> {
    let discover = request(1, "server/discover", &signed(json!({})));
    let hello = json!({ "protocolVersion": LEGACY[0], "capabilities": {}, "clientInfo": me() });
    let initialize = request(2, "initialize", &hello);
    let until = Instant::now() + GREETING;
    let greeted = match link {
        Link::Process(process) => {
            process.write(&discover)?;
            let first = match process.wait(&[1], Instant::now() + PROBE, go_on) {
                Err(Fault::Timeout) => None,
                other => Some(other?),
            };
            if let Some(first) = &first
                && is_modern(first)?
            {
                return Ok((true, first["result"].clone()));
            }
            process.write(&initialize)?;
            let ids: &[u64] = if first.is_some() { &[2] } else { &[1, 2] };
            let mut answer = process.wait(ids, until, go_on)?;
            if answer["id"] == 1 {
                // It was only slow to start.
                if is_modern(&answer)? {
                    return Ok((true, answer["result"].clone()));
                }
                answer = process.wait(&[2], until, go_on)?;
            }
            answer
        }
        Link::Http(http) => {
            http.version = Some(MODERN);
            let method = vec![("Mcp-Method".to_owned(), "server/discover".to_owned())];
            match http.ask(&discover, method, GREETING, go_on) {
                Ok(first) if is_modern(&first)? => {
                    return Ok((true, first["result"].clone()));
                }
                Ok(_) | Err(Fault::Refused(_) | Fault::Gone(_)) => {}
                Err(e) => return Err(e),
            }
            (http.version, http.session) = (None, None);
            http.ask(&initialize, Vec::new(), GREETING, go_on)?
        }
    };
    let hello = result(&greeted)?;
    let version = hello["protocolVersion"].as_str().unwrap_or_default();
    let Some(known) = LEGACY.into_iter().find(|v| *v == version) else {
        return Err(Fault::Version(version.chars().take(40).collect()));
    };
    let ready = notification("notifications/initialized", &json!({}));
    match link {
        Link::Process(process) => process.write(&ready)?,
        Link::Http(http) => {
            http.version = Some(known);
            http.send(&ready, Vec::new(), GREETING, go_on)?;
        }
    }
    Ok((false, hello))
}

/// The words of a result. Pictures are only counted.
fn read(result: &Value) -> Result<Value, Fault> {
    let parts = result["content"].as_array().into_iter().flatten();
    let (texts, others): (Vec<&Value>, Vec<&Value>) = parts.partition(|p| p["type"] == "text");
    let texts: Vec<&str> = texts.iter().filter_map(|p| p["text"].as_str()).collect();
    let mut text = texts.join("\n");
    text.truncate(text.floor_char_boundary(TEXT));
    if result["isError"].as_bool().unwrap_or(false) {
        return Err(Fault::Refused(text));
    }
    if text.is_empty() && result["structuredContent"].is_object() {
        return Ok(result["structuredContent"].clone());
    }
    let mut out = json!({ "text": text });
    if !others.is_empty() {
        out["attachments_not_shown"] = json!(others.len());
    }
    Ok(out)
}
