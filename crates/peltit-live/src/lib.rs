// SPDX-License-Identifier: Apache-2.0

//! The live link with Blender: a WebSocket that listens on this computer
//! only.
//!
//! The port and a key are written to a file in the folder of the user, so
//! only programs of the same user can read them. A key works once: the file
//! gets another as soon as one was used, and a program that lost the link
//! reads it again. Pages in a browser are turned away by their `Origin`.
//!
//! A program sends one thing at a time and waits for the answer. That keeps
//! a fast sender from flooding the window. See `docs/LINK.md`.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

/// Grows with changes that an older add-on would not understand.
pub const PROTOCOL: u32 = 1;
/// The largest model or map that is taken.
pub const MOST_BYTES: u64 = 2 << 30;
/// The most maps of one material.
const MOST_FILES: usize = 16;
/// What a stranger may send before it has shown the key.
const HELLO: usize = 4 << 10;
const HEADER: usize = 64 << 10;
/// Programs at the same time.
const MOST_GUESTS: usize = 8;
const PATIENCE: Duration = Duration::from_secs(5);
/// How long a half-sent model may stand still.
const PAUSE: Duration = Duration::from_secs(30);

/// Where a model goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    High,
    Low,
    Cage,
    Decals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    BaseColor,
    Metallic,
    Roughness,
    /// Green up.
    Normal,
    Emissive,
}

/// Why something was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// The window is in a tour or a dialog.
    Busy,
    /// An update of a model that was not sent into this project.
    NotLinked,
    /// The file could not be read as a model or a picture.
    Damaged,
    /// The disk refused.
    Disk,
    Internal,
}

/// A model as a binary glTF.
#[derive(Debug)]
pub struct Model {
    pub place: Place,
    pub name: String,
    /// Sent by itself after a change, not by a click.
    pub live: bool,
    pub bytes: Vec<u8>,
}

/// A material as PNG images.
#[derive(Debug)]
pub struct Material {
    pub name: String,
    pub maps: Vec<(Channel, Vec<u8>)>,
}

#[derive(Debug)]
pub enum Event {
    Joined { guest: u64, program: String },
    Left { guest: u64 },
    Model(Model, Ticket),
    Material(Material, Ticket),
}

/// The answer that the sender waits for. Dropped without one, it tells of a
/// fault.
#[derive(Debug)]
pub struct Ticket(Option<Sender<Result<(), Refusal>>>);

impl Ticket {
    pub fn answer(mut self, answer: Result<(), Refusal>) {
        self.send(answer);
    }

    fn send(&mut self, answer: Result<(), Refusal>) {
        if let Some(to) = self.0.take() {
            // The sender may be gone.
            let _ = to.send(answer);
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.send(Err(Refusal::Internal));
    }
}

/// What the file tells a program that wants to join.
#[derive(Debug, Serialize, Deserialize)]
struct Card {
    protocol: u32,
    port: u16,
    key: String,
}

#[derive(Deserialize)]
struct Hello {
    protocol: u32,
    key: String,
    #[serde(default)]
    program: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Header {
    Model {
        slot: Place,
        #[serde(default)]
        name: String,
        #[serde(default)]
        live: bool,
        bytes: u64,
    },
    Material {
        #[serde(default)]
        name: String,
        maps: Vec<MapHeader>,
    },
}

#[derive(Deserialize)]
struct MapHeader {
    channel: Channel,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply {
    Welcome {
        protocol: u32,
    },
    /// The add-on is older or newer than PeltIt.
    Version {
        protocol: u32,
    },
    Taken,
    Refused {
        reason: Refusal,
    },
}

type Tell = Box<dyn Fn(Event) + Send + Sync>;
type Socket = WebSocket<TcpStream>;

struct Shared {
    file: PathBuf,
    port: u16,
    key: Mutex<String>,
    guests: Mutex<HashMap<u64, TcpStream>>,
    next: AtomicU64,
    stop: AtomicBool,
    tell: Tell,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Listens until it is dropped.
pub struct Link {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Link {
    /// `file` is where programs find the port and the key.
    pub fn start(file: PathBuf, tell: impl Fn(Event) + Send + Sync + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let shared = Arc::new(Shared {
            port: listener.local_addr()?.port(),
            file,
            key: Mutex::default(),
            guests: Mutex::default(),
            next: AtomicU64::new(1),
            stop: AtomicBool::new(false),
            tell: Box::new(tell),
        });
        shared.renew(&mut lock(&shared.key))?;
        let own = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("link".to_owned())
            .spawn(move || own.listen(&listener))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for guests.
        let woken = TcpStream::connect((Ipv4Addr::LOCALHOST, self.shared.port)).is_ok();
        for guest in lock(&self.shared.guests).values() {
            let _ = guest.shutdown(Shutdown::Both);
        }
        if let Some(thread) = self.thread.take().filter(|_| woken) {
            let _ = thread.join();
        }
        // Another window may have written its own since.
        let ours = read_card(&self.shared.file).is_some_and(|c| c.port == self.shared.port);
        if ours {
            let _ = fs::remove_file(&self.shared.file);
        }
    }
}

fn read_card(file: &Path) -> Option<Card> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Writes a file that only this user can read, whole or not at all.
fn write_card(file: &Path, card: &Card) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let _ = fs::remove_file(&temporary);
    let mut how = fs::OpenOptions::new();
    how.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    let done = (|| {
        let mut out = how.open(&temporary)?;
        out.write_all(&serde_json::to_vec(card)?)?;
        drop(out);
        fs::rename(&temporary, file)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    done
}

fn new_key() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Takes as long wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn config(most: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(most))
        .max_frame_size(Some(most))
}

/// Text from outside, short and without control characters.
fn tidy(text: &str) -> String {
    let good = text.chars().filter(|c| !c.is_control());
    good.take(80).collect::<String>().trim().to_owned()
}

impl Shared {
    fn renew(&self, key: &mut String) -> io::Result<()> {
        *key = new_key()?;
        let card = Card {
            protocol: PROTOCOL,
            port: self.port,
            key: key.clone(),
        };
        write_card(&self.file, &card)
    }

    fn listen(self: &Arc<Self>, listener: &TcpListener) {
        for stream in listener.incoming() {
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            let Ok(stream) = stream else {
                // Out of handles, say: not a reason to spin.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let guest = self.next.fetch_add(1, Ordering::Relaxed);
            {
                let mut guests = lock(&self.guests);
                let Ok(own) = stream.try_clone() else {
                    continue;
                };
                if guests.len() >= MOST_GUESTS {
                    continue;
                }
                guests.insert(guest, own);
            }
            // The link may have ended between the two locks.
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            let shared = Arc::clone(self);
            let spawned = std::thread::Builder::new()
                .name("link guest".to_owned())
                .spawn(move || {
                    let joined = shared.greet(stream);
                    if let Some((mut socket, program)) = joined {
                        (shared.tell)(Event::Joined { guest, program });
                        while shared.serve(&mut socket).is_some() {}
                        let _ = socket.close(None);
                        let _ = socket.flush();
                        (shared.tell)(Event::Left { guest });
                    }
                    lock(&shared.guests).remove(&guest);
                });
            if spawned.is_err() {
                lock(&self.guests).remove(&guest);
            }
        }
    }

    /// Lets a program in that knows the key.
    fn greet(&self, stream: TcpStream) -> Option<(Socket, String)> {
        stream.set_read_timeout(Some(PATIENCE)).ok()?;
        stream.set_write_timeout(Some(PAUSE)).ok()?;
        stream.set_nodelay(true).ok()?;
        #[allow(clippy::result_large_err)] // As the library has it.
        let check = |request: &Request, response: Response| {
            if request.headers().contains_key("origin") {
                let mut no = ErrorResponse::new(None);
                *no.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                return Err(no);
            }
            Ok(response)
        };
        let mut socket =
            tungstenite::accept_hdr_with_config(stream, check, Some(config(HELLO))).ok()?;
        let hello: Hello = serde_json::from_str(&text(&mut socket)?).ok()?;
        {
            let mut key = lock(&self.key);
            if key.is_empty() || !same(&key, &hello.key) {
                return None;
            }
            if self.renew(&mut key).is_err() {
                // The old one is spent; without a file there is no other.
                key.clear();
            }
        }
        if hello.protocol != PROTOCOL {
            say(&mut socket, &Reply::Version { protocol: PROTOCOL });
            let _ = socket.close(None);
            let _ = socket.flush();
            return None;
        }
        say(&mut socket, &Reply::Welcome { protocol: PROTOCOL })?;
        Some((socket, tidy(&hello.program)))
    }

    /// Takes one thing and answers. None ends the talk.
    fn serve(&self, socket: &mut Socket) -> Option<()> {
        socket.get_ref().set_read_timeout(None).ok()?;
        limit(socket, HEADER);
        let header: Header = serde_json::from_str(&text(socket)?).ok()?;
        socket.get_ref().set_read_timeout(Some(PAUSE)).ok()?;
        let (send, answer): (_, Receiver<_>) = channel();
        let ticket = Ticket(Some(send));
        let event = match header {
            Header::Model {
                slot,
                name,
                live,
                bytes,
            } => {
                let model = Model {
                    place: slot,
                    name: tidy(&name),
                    live,
                    bytes: binary(socket, bytes)?,
                };
                Event::Model(model, ticket)
            }
            Header::Material { name, maps } => {
                let total = maps.iter().try_fold(0u64, |n, m| n.checked_add(m.bytes))?;
                if maps.is_empty() || maps.len() > MOST_FILES || total > MOST_BYTES {
                    return None;
                }
                let maps = maps.into_iter();
                let maps = maps.map(|m| Some((m.channel, binary(socket, m.bytes)?)));
                let material = Material {
                    name: tidy(&name),
                    maps: maps.collect::<Option<_>>()?,
                };
                Event::Material(material, ticket)
            }
        };
        (self.tell)(event);
        // A ticket always answers, at the latest when it is dropped.
        let reply = match answer.recv().unwrap_or(Err(Refusal::Internal)) {
            Ok(()) => Reply::Taken,
            Err(reason) => Reply::Refused { reason },
        };
        say(socket, &reply)
    }
}

fn limit(socket: &mut Socket, most: usize) {
    socket.set_config(|c| {
        c.max_message_size = Some(most);
        c.max_frame_size = Some(most);
    });
}

fn say(socket: &mut Socket, reply: &Reply) -> Option<()> {
    let text = serde_json::to_string(reply).ok()?;
    socket.send(Message::text(text)).ok()
}

fn next(socket: &mut Socket) -> Option<Message> {
    loop {
        match socket.read().ok()? {
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            Message::Close(_) => return None,
            message => return Some(message),
        }
    }
}

fn text(socket: &mut Socket) -> Option<String> {
    match next(socket)? {
        Message::Text(text) => Some(text.as_str().to_owned()),
        _ => None,
    }
}

/// A binary message of exactly the size that was told.
fn binary(socket: &mut Socket, bytes: u64) -> Option<Vec<u8>> {
    if bytes == 0 || bytes > MOST_BYTES {
        return None;
    }
    limit(socket, usize::try_from(bytes).ok()?);
    match next(socket)? {
        Message::Binary(data) if data.len() as u64 == bytes => Some(data.into()),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests;
