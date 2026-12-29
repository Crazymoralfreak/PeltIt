// SPDX-License-Identifier: Apache-2.0

//! Talking to a language model by the protocol of OpenAI, which Ollama, LM
//! Studio, llama.cpp and many services speak.

use std::io::Read as _;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use peltit_update::{agent, ureq};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A local model may think for minutes.
const CHAT: Duration = Duration::from_secs(600);
const LIST: Duration = Duration::from_secs(15);
/// How often a waiting request asks whether it is still wanted.
const POLL: Duration = Duration::from_millis(50);
const MOST: u64 = 32 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    #[default]
    User,
    Assistant,
    Tool,
}

/// The model asks for a tool.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub role: Role,
    pub content: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ToolCall>,
    /// For the result of a tool: the call that it answers.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub answers: String,
    /// The tool has failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

impl Message {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            ..Self::default()
        }
    }
}

/// A tool that the model may ask for.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments.
    pub schema: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub content: String,
    pub calls: Vec<ToolCall>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatFault {
    /// No address or no model is chosen.
    NotSet,
    BadAddress,
    /// The server is not on this computer, and that is not allowed.
    Outside(String),
    /// The key would go over an open line.
    OpenLine,
    /// The server says no, with its number and words.
    Status(u16, String),
    Network(String),
    BadAnswer(String),
    /// The model called tools again and again without an answer.
    Endless,
    Cancelled,
}

impl std::fmt::Display for ChatFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChatFault::NotSet => write!(f, "no language model is chosen"),
            ChatFault::BadAddress => write!(f, "the address makes no sense"),
            ChatFault::Outside(host) => write!(f, "{host} is not on this computer"),
            ChatFault::OpenLine => write!(f, "a key is sent only over https"),
            ChatFault::Status(code, text) => write!(f, "the server answered {code}: {text}"),
            ChatFault::Network(reason) => write!(f, "{reason}"),
            ChatFault::BadAnswer(reason) => write!(f, "the answer makes no sense: {reason}"),
            ChatFault::Endless => write!(f, "the model did not come to an end"),
            ChatFault::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for ChatFault {}

/// The host of an address, without its port.
pub fn host(url: &str) -> Option<String> {
    let uri: ureq::http::Uri = url.trim().parse().ok()?;
    matches!(uri.scheme_str(), Some("http" | "https")).then_some(())?;
    // `user:password@host` would hide where it goes.
    if uri.authority()?.as_str().contains('@') {
        return None;
    }
    let host = uri.host()?.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// Whether `url` is on this computer.
pub fn is_here(url: &str) -> bool {
    host(url).is_some_and(|h| {
        let ip: Option<std::net::IpAddr> = h.parse().ok();
        h == "localhost" || ip.is_some_and(|i| i.is_loopback())
    })
}

/// Whether `url` may be talked to, with a key or without one.
pub fn may_talk(url: &str, key: bool, outside: bool) -> Result<(), ChatFault> {
    let host = host(url).ok_or(ChatFault::BadAddress)?;
    if is_here(url) {
        return Ok(());
    }
    if !outside {
        return Err(ChatFault::Outside(host));
    }
    if key && !url.trim().to_lowercase().starts_with("https://") {
        return Err(ChatFault::OpenLine);
    }
    Ok(())
}

/// Where the model is, and what is needed to reach it.
#[derive(Clone, Default)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
    pub key: Option<String>,
    /// Servers outside this computer are allowed.
    pub outside: bool,
}

fn wire(message: &Message) -> Value {
    let content = &message.content;
    match message.role {
        Role::Tool => {
            json!({ "role": "tool", "tool_call_id": message.answers, "content": content })
        }
        Role::Assistant if !message.calls.is_empty() => {
            let calls = message.calls.iter().map(|call| {
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": { "name": call.name, "arguments": call.arguments.to_string() },
                })
            });
            let calls: Vec<Value> = calls.collect();
            json!({ "role": "assistant", "content": content, "tool_calls": calls })
        }
        role => json!({ "role": role, "content": content }),
    }
}

/// Takes out the thoughts that some models print before the answer.
fn without_thoughts(text: &str) -> String {
    let (mut rest, mut out) = (text, String::new());
    while let Some((before, after)) = rest.split_once("<think>") {
        out.push_str(before);
        rest = after.split_once("</think>").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn understood(answer: &Value) -> Result<Reply, ChatFault> {
    let message = &answer["choices"][0]["message"];
    if message.is_null() {
        let reason = answer["error"]["message"].as_str();
        let reason = reason.unwrap_or("it has no message");
        return Err(ChatFault::BadAnswer(reason.to_owned()));
    }
    let content = match &message["content"] {
        Value::String(text) => without_thoughts(text),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    };
    let asked = message["tool_calls"].as_array().into_iter().flatten();
    let calls = asked.enumerate().filter_map(|(i, call)| {
        let function = &call["function"];
        let arguments = match &function["arguments"] {
            Value::Null => json!({}),
            Value::String(text) if text.trim().is_empty() => json!({}),
            // What is no JSON is given back to the model by the tool.
            Value::String(text) => {
                serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
            }
            other => other.clone(),
        };
        let id = call["id"].as_str().filter(|id| !id.is_empty());
        Some(ToolCall {
            id: id.map_or_else(|| format!("call_{i}"), str::to_owned),
            name: function["name"].as_str()?.to_owned(),
            arguments,
        })
    });
    Ok(Reply {
        content,
        calls: calls.collect(),
    })
}

impl Endpoint {
    /// Asks the server, and waits aside, so a cancelled request returns at
    /// once.
    fn ask(
        &self,
        what: &str,
        body: Option<Value>,
        whole: Duration,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Value, ChatFault> {
        let base = self.url.trim().trim_end_matches('/');
        may_talk(base, self.key.is_some(), self.outside)?;
        let (url, key) = (format!("{base}/{what}"), self.key.clone());
        let (send, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(exchange(&url, key.as_deref(), body.as_ref(), whole));
        });
        loop {
            if !go_on() {
                return Err(ChatFault::Cancelled);
            }
            match heard.recv_timeout(POLL) {
                Ok(done) => return done,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ChatFault::Network("internal error".to_owned()));
                }
            }
        }
    }

    /// The next message of the model.
    pub fn reply(
        &self,
        messages: &[Message],
        tools: &[Spec],
        go_on: &dyn Fn() -> bool,
    ) -> Result<Reply, ChatFault> {
        if self.url.trim().is_empty() || self.model.trim().is_empty() {
            return Err(ChatFault::NotSet);
        }
        let mut body = json!({
            "model": self.model.trim(),
            "messages": messages.iter().map(wire).collect::<Vec<_>>(),
            "stream": false,
        });
        if !tools.is_empty() {
            let tools = tools.iter().map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.schema,
                    },
                })
            });
            body["tools"] = tools.collect();
        }
        understood(&self.ask("chat/completions", Some(body), CHAT, go_on)?)
    }

    /// The models that the server has.
    pub fn models(&self, go_on: &dyn Fn() -> bool) -> Result<Vec<String>, ChatFault> {
        let answer = self.ask("models", None, LIST, go_on)?;
        let Some(all) = answer["data"].as_array() else {
            return Err(ChatFault::BadAnswer("it has no list of models".to_owned()));
        };
        let names = all.iter().filter_map(|m| m["id"].as_str());
        let mut names: Vec<String> = names.map(str::to_owned).collect();
        names.sort();
        Ok(names)
    }
}

fn exchange(
    url: &str,
    key: Option<&str>,
    body: Option<&Value>,
    whole: Duration,
) -> Result<Value, ChatFault> {
    let network = |e: ureq::Error| ChatFault::Network(e.to_string());
    let bearer = key.map(|k| format!("Bearer {k}"));
    // The words of a refusal are worth reading, and nothing is followed to
    // another place: the key and the conversation are for this one.
    let agent = agent(Some(whole));
    let mut answer = match body {
        Some(body) => {
            let mut request = agent.post(url).header("Content-Type", "application/json");
            if let Some(bearer) = &bearer {
                request = request.header("Authorization", bearer);
            }
            let request = request
                .config()
                .http_status_as_error(false)
                .max_redirects(0);
            request.build().send(body.to_string())
        }
        None => {
            let mut request = agent.get(url);
            if let Some(bearer) = &bearer {
                request = request.header("Authorization", bearer);
            }
            let request = request
                .config()
                .http_status_as_error(false)
                .max_redirects(0);
            request.build().call()
        }
    }
    .map_err(network)?;
    let status = answer.status().as_u16();
    let mut bytes = Vec::new();
    let reader = answer.body_mut().as_reader();
    let read = reader.take(MOST).read_to_end(&mut bytes);
    read.map_err(|e| ChatFault::Network(e.to_string()))?;
    let parsed: Result<Value, _> = serde_json::from_slice(&bytes);
    if !(200..300).contains(&status) {
        let own = parsed.ok();
        let own = own.as_ref().and_then(|v| {
            let error = &v["error"];
            error["message"].as_str().or(error.as_str())
        });
        let text = String::from_utf8_lossy(&bytes);
        let text = own.unwrap_or(text.trim()).chars().take(300).collect();
        return Err(ChatFault::Status(status, text));
    }
    parsed.map_err(|e| ChatFault::BadAnswer(e.to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A server that answers once, and tells what it was asked.
    fn server(status: &'static str, answer: String) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (send, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            send.send(head + &String::from_utf8(body).unwrap()).unwrap();
            let length = answer.len();
            let text = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{answer}");
            reader.get_mut().write_all(text.as_bytes()).unwrap();
        });
        (url, heard)
    }

    fn at(url: String) -> Endpoint {
        Endpoint {
            url,
            model: "small".to_owned(),
            key: Some("secret".to_owned()),
            outside: false,
        }
    }

    #[test]
    fn a_reply_with_tools_is_understood() {
        let answer = json!({ "choices": [{ "message": {
            "content": "<think>hm</think> Sure.",
            "tool_calls": [
                { "id": "a", "function": { "name": "bake", "arguments": "{\"size\": 640}" } },
                { "function": { "name": "list", "arguments": "" } },
                { "function": { "name": "odd", "arguments": "not json" } },
            ],
        } }] });
        let (url, heard) = server("200 OK", answer.to_string());
        let tool = Spec {
            name: "bake".to_owned(),
            description: "Bakes".to_owned(),
            schema: json!({ "type": "object" }),
        };
        let mut result = Message::new(Role::Tool, "done");
        result.answers = "call_1".to_owned();
        let messages = [Message::new(Role::User, "Hi"), result];
        let reply = at(url).reply(&messages, &[tool], &|| true).unwrap();
        assert_eq!(reply.content, "Sure.");
        assert_eq!(reply.calls[0].arguments["size"], 640);
        assert_eq!(reply.calls[1].id, "call_1");
        assert_eq!(reply.calls[1].arguments, json!({}));
        assert_eq!(reply.calls[2].arguments, "not json");
        let asked = heard.recv().unwrap();
        assert!(asked.starts_with("POST /v1/chat/completions"));
        assert!(
            asked
                .to_lowercase()
                .contains("authorization: bearer secret")
        );
        assert!(asked.contains("\"tool_call_id\":\"call_1\""));
    }

    #[test]
    fn a_refusal_keeps_the_words_of_the_server() {
        let answer = json!({ "error": { "message": "no such model" } });
        let (url, _heard) = server("404 Not Found", answer.to_string());
        let e = at(url).reply(&[], &[], &|| true).unwrap_err();
        assert_eq!(e, ChatFault::Status(404, "no such model".to_owned()));
    }

    #[test]
    fn a_cancelled_request_returns_at_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let start = std::time::Instant::now();
        let e = at(url).models(&|| false).unwrap_err();
        assert_eq!(e, ChatFault::Cancelled);
        assert!(start.elapsed().as_secs() < 2);
    }

    #[test]
    fn nothing_leaves_the_computer_unasked() {
        for here in [
            "http://localhost:11434/v1",
            "http://127.0.0.1",
            "http://[::1]:80/",
        ] {
            assert_eq!(may_talk(here, true, false), Ok(()), "{here}");
        }
        let far = "https://api.example.com/v1";
        let host = "api.example.com".to_owned();
        assert_eq!(may_talk(far, true, false), Err(ChatFault::Outside(host)));
        assert_eq!(may_talk(far, true, true), Ok(()));
        let open = "http://192.168.0.7:1234/v1";
        assert_eq!(may_talk(open, true, true), Err(ChatFault::OpenLine));
        assert_eq!(may_talk(open, false, true), Ok(()));
        for odd in [
            "",
            "ftp://localhost",
            "http://localhost@evil.example",
            "localhost",
        ] {
            assert_eq!(
                may_talk(odd, false, true),
                Err(ChatFault::BadAddress),
                "{odd}"
            );
        }
        assert!(!is_here("http://localhost.evil.example"));
    }
}
