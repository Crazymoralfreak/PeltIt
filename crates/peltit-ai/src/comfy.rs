// SPDX-License-Identifier: Apache-2.0

//! Talking to ComfyUI, a program of its own that draws pictures. It has
//! another licence, so nothing of it is here: only its HTTP interface is used.

mod graph;
mod host;

use std::io::{ErrorKind, Read as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use peltit_update::{agent, ureq};
use serde_json::{Value, json};

use crate::chat::{ChatFault, host as host_of, may_talk};

pub use graph::{Control, Drawing, Family, Init, Models, families, graph};
pub use host::{Place, Running, free_port, places};

/// Where it usually answers: by itself, and as a desktop program.
pub const PORTS: [u16; 3] = [8188, 8000, 8001];
const SHORT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(50);
/// How often it is asked whether a picture is ready.
const ASK: Duration = Duration::from_millis(400);
const MOST: u64 = 256 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing answers at the address.
    Silent,
    BadAddress,
    /// It is not on this computer, and that is not allowed.
    Outside(String),
    /// Something else answers there.
    Stranger,
    Status(u16, String),
    /// A step failed: its name and what it says.
    Step(String, String),
    /// The graphics card has too little memory.
    Memory,
    Network(String),
    BadAnswer(String),
    /// It could not be started, or ended at once.
    Start(String),
    Cancelled,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Silent => write!(f, "ComfyUI does not answer"),
            Fault::BadAddress => write!(f, "the address makes no sense"),
            Fault::Outside(host) => write!(f, "{host} is not on this computer"),
            Fault::Stranger => write!(f, "what answers there is not ComfyUI"),
            Fault::Status(code, text) => write!(f, "ComfyUI answered {code}: {text}"),
            Fault::Step(step, text) => write!(f, "{step} failed: {text}"),
            Fault::Memory => write!(f, "the graphics card has too little memory"),
            Fault::Network(reason) => write!(f, "{reason}"),
            Fault::BadAnswer(reason) => write!(f, "the answer makes no sense: {reason}"),
            Fault::Start(reason) => write!(f, "ComfyUI did not start: {reason}"),
            Fault::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Fault {}

/// What is known of a server that answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub version: String,
    /// The graphics card and its memory in bytes.
    pub card: String,
    pub memory: u64,
}

/// How far a picture is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub done: u32,
    pub all: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Comfy {
    url: String,
}

struct Answer {
    status: u16,
    bytes: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Result<Value, Fault> {
        serde_json::from_slice(&self.bytes).map_err(|e| Fault::BadAnswer(e.to_string()))
    }

    fn well(self) -> Result<Self, Fault> {
        if (200..300).contains(&self.status) {
            return Ok(self);
        }
        let text = String::from_utf8_lossy(&self.bytes);
        Err(Fault::Status(self.status, short(&text)))
    }
}

/// The first line that says something, not too long.
fn short(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or_default().chars().take(300).collect()
}

/// Sends something and waits for all of the answer.
fn exchange(url: &str, body: Option<(&str, &[u8])>, whole: Duration) -> Result<Answer, Fault> {
    let network = |e: ureq::Error| match e {
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => Fault::Silent,
        ureq::Error::Io(e) if e.kind() == ErrorKind::ConnectionRefused => Fault::Silent,
        e => Fault::Network(e.to_string()),
    };
    let agent = agent(Some(whole));
    let mut answer = match body {
        Some((kind, bytes)) => {
            let request = agent.post(url).header("Content-Type", kind).config();
            let request = request.http_status_as_error(false).max_redirects(0);
            request.build().send(bytes)
        }
        None => {
            let request = agent.get(url).config();
            let request = request.http_status_as_error(false).max_redirects(0);
            request.build().call()
        }
    }
    .map_err(network)?;
    let status = answer.status().as_u16();
    let mut bytes = Vec::new();
    let reader = answer.body_mut().as_reader();
    let read = reader.take(MOST).read_to_end(&mut bytes);
    read.map_err(|e| Fault::Network(e.to_string()))?;
    Ok(Answer { status, bytes })
}

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b.into());
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A number that no other picture of this computer has.
fn number() -> u64 {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    (now.as_nanos() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ count
}

impl Comfy {
    /// `outside`: servers that are not on this computer are allowed.
    pub fn new(url: &str, outside: bool) -> Result<Self, Fault> {
        may_talk(url, false, outside).map_err(|e| match e {
            ChatFault::Outside(host) => Fault::Outside(host),
            _ => Fault::BadAddress,
        })?;
        Ok(Self {
            url: url.trim().trim_end_matches('/').to_owned(),
        })
    }

    pub fn at_port(port: u16) -> Self {
        Self {
            url: format!("http://127.0.0.1:{port}"),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The first ComfyUI that answers at a usual port of this computer.
    pub fn look_around() -> Option<(Self, About)> {
        PORTS.into_iter().find_map(|port| {
            // Nobody there is told at once, without a request.
            let at = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            TcpStream::connect_timeout(&at, Duration::from_millis(300)).ok()?;
            let comfy = Self::at_port(port);
            comfy.about(&|| true).ok().map(|about| (comfy, about))
        })
    }

    /// Asks aside, so what is cancelled returns at once.
    fn ask(
        &self,
        what: &str,
        body: Option<(&str, Vec<u8>)>,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Answer, Fault> {
        let url = format!("{}/{what}", self.url);
        let kind = body.as_ref().map(|b| b.0.to_owned());
        let bytes = body.map(|b| b.1);
        let (send, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let body = kind.as_deref().zip(bytes.as_deref());
            let _ = send.send(exchange(&url, body, SHORT));
        });
        loop {
            if !go_on() {
                return Err(Fault::Cancelled);
            }
            match heard.recv_timeout(POLL) {
                Ok(done) => return done,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Fault::Network("internal error".to_owned()));
                }
            }
        }
    }

    fn post(&self, what: &str, body: &Value, go_on: &dyn Fn() -> bool) -> Result<Answer, Fault> {
        let body = body.to_string().into_bytes();
        self.ask(what, Some(("application/json", body)), go_on)
    }

    pub fn about(&self, go_on: &dyn Fn() -> bool) -> Result<About, Fault> {
        let answer = self.ask("system_stats", None, go_on)?;
        let stats = answer.well().and_then(|a| a.json());
        let stats = stats.map_err(|_| Fault::Stranger)?;
        let Some(version) = stats["system"]["comfyui_version"].as_str() else {
            return Err(Fault::Stranger);
        };
        let card = &stats["devices"][0];
        // "cuda:0 NVIDIA GeForce RTX 4070 : cudaMallocAsync"
        let name = card["name"].as_str().unwrap_or_default();
        let name = name.split_once(' ').map_or(name, |(_, n)| n);
        let name = name.rsplit_once(" : ").map_or(name, |(n, _)| n);
        Ok(About {
            version: version.to_owned(),
            card: name.to_owned(),
            memory: card["vram_total"].as_u64().unwrap_or(0),
        })
    }

    /// What may be chosen for an input of a step: the files of a kind.
    pub fn choices(
        &self,
        step: &str,
        input: &str,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Vec<String>, Fault> {
        let answer = self.ask(&format!("object_info/{step}"), None, go_on)?;
        let answer = answer.well()?.json()?;
        let of = &answer[step]["input"]["required"][input];
        // Newer ones name the kind first and list the files behind it.
        let list = of[0].as_array().or_else(|| of[1]["options"].as_array());
        let names = list.into_iter().flatten().filter_map(Value::as_str);
        Ok(names.map(str::to_owned).collect())
    }

    pub fn models(&self, go_on: &dyn Fn() -> bool) -> Result<Models, Fault> {
        Ok(Models {
            checkpoints: self.choices("CheckpointLoaderSimple", "ckpt_name", go_on)?,
            controls: self.choices("ControlNetLoader", "control_net_name", go_on)?,
        })
    }

    /// Puts a picture among its temporary files; gives the name for a graph.
    pub fn upload(&self, png: &[u8], go_on: &dyn Fn() -> bool) -> Result<String, Fault> {
        let (name, line) = (format!("peltit-{:016x}.png", number()), number());
        let line = format!("----peltit{line:016x}");
        let mut body = Vec::with_capacity(png.len() + 600);
        for (field, value) in [("type", "temp"), ("overwrite", "true")] {
            let part = format!(
                "--{line}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            );
            body.extend(part.as_bytes());
        }
        let head = format!(
            "--{line}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{name}\"\r\nContent-Type: image/png\r\n\r\n"
        );
        body.extend(head.as_bytes());
        body.extend(png);
        body.extend(format!("\r\n--{line}--\r\n").as_bytes());
        let kind = format!("multipart/form-data; boundary={line}");
        let answer = self.ask("upload/image", Some((&kind, body)), go_on)?;
        let answer = answer.well()?.json()?;
        let name = answer["name"].as_str().unwrap_or(&name);
        Ok(format!("{name} [temp]"))
    }

    /// Runs a graph and gives the pictures that it shows. `heard` hears how
    /// far it is.
    pub fn draw(
        &self,
        graph: &Value,
        go_on: &(dyn Fn() -> bool + Sync),
        heard: &(dyn Fn(Step) + Sync),
    ) -> Result<Vec<Vec<u8>>, Fault> {
        let client = format!("peltit-{:016x}", number());
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let listener = scope.spawn(|| self.listen(&client, &over, heard));
            let done = self.run(graph, &client, go_on);
            over.store(true, Ordering::Relaxed);
            let _ = listener.join();
            done
        })
    }

    fn run(
        &self,
        graph: &Value,
        client: &str,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Vec<Vec<u8>>, Fault> {
        let body = json!({ "prompt": graph, "client_id": client });
        let answer = self.post("prompt", &body, go_on)?;
        if !(200..300).contains(&answer.status) {
            return Err(refused(&answer));
        }
        let answer = answer.json()?;
        let Some(id) = answer["prompt_id"].as_str() else {
            return Err(Fault::BadAnswer("it has no number".to_owned()));
        };
        let mut failed = 0;
        loop {
            let start = std::time::Instant::now();
            while start.elapsed() < ASK {
                if !go_on() {
                    self.stop(id);
                    return Err(Fault::Cancelled);
                }
                std::thread::sleep(POLL);
            }
            // Loading a large model it may be deaf for a while.
            let history = match self.ask(&format!("history/{id}"), None, go_on) {
                Ok(answer) => answer.well()?.json()?,
                Err(Fault::Cancelled) => {
                    self.stop(id);
                    return Err(Fault::Cancelled);
                }
                Err(e) => {
                    failed += 1;
                    if e == Fault::Silent && failed > 3 || failed > 30 {
                        return Err(e);
                    }
                    continue;
                }
            };
            failed = 0;
            let entry = &history[id];
            if entry.is_null() {
                continue;
            }
            if entry["status"]["status_str"] == "error" {
                return Err(broken(&entry["status"]["messages"]));
            }
            return self.fetch(&entry["outputs"], go_on);
        }
    }

    fn fetch(&self, outputs: &Value, go_on: &dyn Fn() -> bool) -> Result<Vec<Vec<u8>>, Fault> {
        let mut out = Vec::new();
        let steps = outputs.as_object().into_iter().flat_map(|m| m.values());
        for file in steps.filter_map(|s| s["images"].as_array()).flatten() {
            let part = |key: &str| escaped(file[key].as_str().unwrap_or_default());
            let what = format!(
                "view?filename={}&subfolder={}&type={}",
                part("filename"),
                part("subfolder"),
                part("type")
            );
            out.push(self.ask(&what, None, go_on)?.well()?.bytes);
        }
        if out.is_empty() {
            return Err(Fault::BadAnswer("it has no picture".to_owned()));
        }
        Ok(out)
    }

    /// Takes a picture out of the queue. What somebody else is drawing there
    /// goes on.
    fn stop(&self, id: &str) {
        let all = || true;
        let _ = self.post("queue", &json!({ "delete": [id] }), &all);
        let queue = self.ask("queue", None, &all).and_then(|a| a.json());
        let queue = queue.unwrap_or_default();
        let running = queue["queue_running"].as_array().into_iter().flatten();
        if running.into_iter().any(|r| r[1] == id) {
            let _ = self.post("interrupt", &json!({ "prompt_id": id }), &all);
        }
    }

    /// Lets go of the memory of the graphics card.
    pub fn rest(&self) {
        let body = json!({ "unload_models": true, "free_memory": true });
        let _ = self.post("free", &body, &|| true);
    }

    /// Hears of the steps until it is `over`. Without them the pictures come
    /// too, so what goes wrong here is no fault.
    fn listen(&self, client: &str, over: &AtomicBool, heard: &(dyn Fn(Step) + Sync)) {
        let Some(at) = self.url.strip_prefix("http://") else {
            return;
        };
        let place = at.split('/').next().unwrap_or(at);
        let with_port = if place
            .rsplit_once(':')
            .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
        {
            place.to_owned()
        } else {
            format!("{place}:80")
        };
        let found = with_port.to_socket_addrs().ok().and_then(|mut a| a.next());
        let stream = found.and_then(|a| TcpStream::connect_timeout(&a, SHORT / 4).ok());
        let Some(stream) = stream.filter(|_| host_of(&self.url).is_some()) else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let reader = stream.try_clone();
        let url = format!("ws://{at}/ws?clientId={client}");
        let Ok((mut socket, _)) = tungstenite::client(url, stream) else {
            return;
        };
        if let Ok(reader) = reader {
            let _ = reader.set_read_timeout(Some(POLL * 2));
        }
        while !over.load(Ordering::Relaxed) {
            match socket.read() {
                Ok(tungstenite::Message::Text(text)) => {
                    if let Some(step) = step_of(&text) {
                        heard(step);
                    }
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
        }
    }
}

fn step_of(text: &str) -> Option<Step> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value["type"] != "progress" {
        return None;
    }
    let count = |key: &str| u32::try_from(value["data"][key].as_u64()?).ok();
    let (done, all) = (count("value")?, count("max")?);
    (all > 1).then_some(Step { done, all })
}

/// Why a graph was not taken: the first input that is wrong says most.
fn refused(answer: &Answer) -> Fault {
    let Ok(value) = answer.json() else {
        return Fault::Status(
            answer.status,
            short(&String::from_utf8_lossy(&answer.bytes)),
        );
    };
    let nodes = value["node_errors"].as_object();
    let first = nodes.and_then(|n| {
        n.values().find_map(|node| {
            let error = node["errors"].get(0)?;
            let text = |key: &str| error[key].as_str().unwrap_or_default().to_owned();
            let step = node["class_type"].as_str().unwrap_or("?").to_owned();
            let said = format!("{} {}", text("message"), text("details"));
            Some(Fault::Step(step, short(&said)))
        })
    });
    first.unwrap_or_else(|| {
        let error = &value["error"];
        let said = error["message"].as_str().or(error.as_str());
        Fault::Status(answer.status, short(said.unwrap_or_default()))
    })
}

/// Why a graph broke off.
fn broken(messages: &Value) -> Fault {
    let all = messages.as_array().into_iter().flatten();
    let mut stopped = false;
    for message in all {
        let what = &message[1];
        match message[0].as_str() {
            Some("execution_interrupted") => stopped = true,
            Some("execution_error") => {
                let text = |key: &str| what[key].as_str().unwrap_or_default();
                let (kind, said) = (text("exception_type"), text("exception_message"));
                if kind.contains("OutOfMemory") || said.contains("out of memory") {
                    return Fault::Memory;
                }
                return Fault::Step(text("node_type").to_owned(), short(said));
            }
            _ => {}
        }
    }
    if stopped {
        return Fault::Cancelled;
    }
    Fault::BadAnswer("it does not say why it broke off".to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
