// SPDX-License-Identifier: Apache-2.0

//! The page of the assistant: a conversation with a language model that the
//! user has chosen. What it wants to change in the project it only proposes.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use eframe::egui::{self, Ui, vec2};
use egui_commonmark::CommonMarkCache;
use peltit_ai::chat::{ChatFault, Endpoint, Message, Reply, Role, Spec, ToolCall, host, is_here};
use peltit_i18n::{Language, Localizer};
use peltit_mcp::{Fault, Remote, Servers};
use peltit_project::Project;
use peltit_redact::Redactor;
use peltit_secrets::{SecretId, SecretStore};
use peltit_settings::{Paths, Permit, Settings};
use peltit_tools::assistant::{self as talk, Assistant as Talker, Model, Source};
use peltit_tools::chats::{self, Chat};
use peltit_tools::{Call, Host, Open, Refusal, Tools, edit};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};
use peltit_work::run::Runner;
use serde_json::Value;

use crate::assistant_setup::{Setup, server_fault};
use crate::journal::Level;
use crate::nodes;
use crate::parameters::row;
use crate::runs::News;
use crate::tour::{self, Target};
use crate::{PeltItApp, pages};

/// Text reads best in a column.
const COLUMN: f32 = 760.0;
const LIST: f32 = 240.0;
/// The most of a call that is shown.
const SHOWN: usize = 4000;

pub(crate) fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the threads of an answer see of the window.
#[derive(Default)]
pub(crate) struct Shared {
    pub settings: Mutex<Settings>,
    open: Mutex<Open>,
}

pub enum Told {
    /// The servers that did not answer: their names, and why.
    Unjoined(String, Fault),
    Message(Message),
    Starts(String),
    Share(f32),
    Proposal(Box<Proposal>),
    Question(Question),
    Over(Result<(), ChatFault>),
}

/// A change of the project that waits for the user.
pub struct Proposal {
    pub old: Project,
    pub new: Project,
    lines: Vec<Line>,
    reply: Sender<Result<(), Refusal>>,
}

/// A tool of another program that the model wants to use.
pub struct Question {
    server: String,
    server_id: String,
    tool: String,
    arguments: String,
    reply: Sender<bool>,
}

struct Work {
    number: u64,
    cancelled: Arc<AtomicBool>,
    /// The tool that runs, and its share.
    tool: Option<(String, f32)>,
    pub proposal: Option<Box<Proposal>>,
    pub question: Option<Question>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub struct Assistant {
    chats: Vec<Chat>,
    loaded: bool,
    pub chat: Chat,
    pub input: String,
    work: Option<Work>,
    next: u64,
    fault: Option<ChatFault>,
    unjoined: Vec<(String, Fault)>,
    list: bool,
    pub setup_open: bool,
    delete: Option<(String, String)>,
    cache: CommonMarkCache,
    pub(crate) setup: Setup,
    pub(crate) servers: Arc<Servers>,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) shared: Arc<Shared>,
    /// Its runs do not touch those of the window.
    runner: Arc<Mutex<Runner>>,
    /// Answers in place of a language model, for the tour.
    pub rehearsal: Option<Arc<dyn Model>>,
}

impl Assistant {
    pub fn new(ai: &Arc<peltit_ai::Ai>) -> Self {
        // The tests must not touch the keys of who runs them.
        #[cfg(test)]
        let secrets: Arc<dyn SecretStore> = Arc::new(peltit_secrets::MemoryStore::default());
        #[cfg(not(test))]
        let secrets: Arc<dyn SecretStore> = Arc::new(peltit_secrets::SystemStore);
        Self {
            chats: Vec::new(),
            loaded: false,
            chat: Chat::new(),
            input: String::new(),
            work: None,
            next: 0,
            fault: None,
            unjoined: Vec::new(),
            list: false,
            setup_open: false,
            delete: None,
            cache: CommonMarkCache::default(),
            setup: Setup::default(),
            servers: Arc::default(),
            secrets,
            shared: Arc::default(),
            runner: Arc::new(Mutex::new(Runner::new(Arc::clone(ai)))),
            rehearsal: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.work.is_some()
    }

    pub fn proposal(&self) -> Option<&Proposal> {
        self.work.as_ref()?.proposal.as_deref()
    }

    #[cfg(test)]
    pub fn asks(&self) -> bool {
        self.work.as_ref().is_some_and(|w| w.question.is_some())
    }

    pub fn stop(&mut self) {
        if let Some(work) = &mut self.work {
            work.cancelled.store(true, Ordering::Relaxed);
            // Who waits for an answer hears that there is none.
            work.proposal = None;
            work.question = None;
        }
    }

    /// Puts the conversation of the user aside for a tour.
    pub fn begin_rehearsal(&mut self) -> Chat {
        std::mem::replace(&mut self.chat, Chat::new())
    }

    pub fn rehearse(&mut self, answers: Rehearsal) {
        self.rehearsal = Some(Arc::new(answers));
        self.work = None;
        self.chat = Chat::new();
        self.fault = None;
        self.unjoined.clear();
    }

    pub fn end_rehearsal(&mut self, chat: Chat) {
        self.rehearsal = None;
        self.work = None;
        self.chat = chat;
        self.fault = None;
        self.setup_open = false;
    }

    /// Whether anything can answer.
    pub fn is_set(&self, settings: &Settings) -> bool {
        let chat = &settings.chat;
        let set = !chat.url.trim().is_empty() && !chat.model.trim().is_empty();
        set || self.rehearsal.is_some()
    }
}

/// A line of a proposal.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    sign: char,
    text: String,
}

/// What a change does to the graph, in words.
fn lines(old: &Project, new: &Project, tr: &Localizer) -> Vec<Line> {
    let (was, now) = (edit::shown(old), edit::shown(new));
    let fields = |of: &Value, id: u32| {
        let all = of["nodes"].as_array().into_iter().flatten();
        let mut all = all.filter(|n| n["id"] == id);
        all.next().and_then(Value::as_object).cloned()
    };
    let brief = |value: Option<&Value>| match value {
        None | Some(Value::Null) => "–".to_owned(),
        Some(Value::String(text)) => short(text, 80),
        Some(Value::Bool(true)) => tr.tr("word-yes"),
        Some(Value::Bool(false)) => tr.tr("word-no"),
        Some(Value::Array(all)) if all.iter().all(Value::is_string) => {
            let all: Vec<&str> = all.iter().filter_map(Value::as_str).collect();
            short(&all.join(", "), 80)
        }
        Some(value) => short(&value.to_string(), 80),
    };
    let name = |graph: &Project, id: u32| {
        let node = graph.node(id);
        node.map(|n| nodes::name(&n.op, tr)).unwrap_or_default()
    };
    let mut out = Vec::new();
    let mut say = |sign, text| out.push(Line { sign, text });
    for node in new.nodes() {
        let title = nodes::name(&node.op, tr);
        let after = fields(&now, node.id).unwrap_or_default();
        let before = fields(&was, node.id);
        let anew = before.is_none();
        let before = before.unwrap_or_else(|| {
            let usual = edit::kinds().into_iter().map(|k| edit::usual(&k.0));
            let mut usual = usual.filter(|u| u["op"] == after["op"]);
            let usual = usual.next().and_then(|u| u.as_object().cloned());
            usual.unwrap_or_default()
        });
        let mut keys: Vec<&String> = after.keys().chain(before.keys()).collect();
        keys.sort();
        keys.dedup();
        let keys = keys
            .into_iter()
            .filter(|k| !matches!(k.as_str(), "id" | "op" | "inputs"));
        let changed = keys.filter(|k| {
            let (a, b) = (before.get(*k), after.get(*k));
            a.unwrap_or(&Value::Null) != b.unwrap_or(&Value::Null)
        });
        let changed: Vec<String> = changed
            .map(|k| {
                let (from, to) = (brief(before.get(k)), brief(after.get(k)));
                let k = &field_key(k).map_or_else(|| k.clone(), |key| tr.tr(key));
                if anew {
                    format!("{k}: {to}")
                } else {
                    format!("{k}: {from} → {to}")
                }
            })
            .collect();
        if anew {
            let more = if changed.is_empty() {
                String::new()
            } else {
                format!(" ({})", changed.join(", "))
            };
            say('+', format!("{title}{more}"));
        } else if !changed.is_empty() {
            say('~', format!("{title}: {}", changed.join(", ")));
        }
    }
    for node in old.nodes().iter().filter(|n| new.node(n.id).is_none()) {
        say('−', nodes::name(&node.op, tr));
    }
    let wires = |graph: &Project| -> Vec<(u32, bool, u32)> {
        let all = graph.nodes().iter();
        all.flat_map(|n| n.inputs.iter().map(move |w| (w.node, w.no, n.id)))
            .collect()
    };
    let (was, now) = (wires(old), wires(new));
    for (from, _, to) in now.iter().filter(|w| !was.contains(w)) {
        say('+', format!("{} → {}", name(new, *from), name(new, *to)));
    }
    let gone = was.iter().filter(|w| !now.contains(w));
    // The joints of a node that goes, go with it.
    for (from, _, to) in gone.filter(|w| new.node(w.0).is_some() && new.node(w.2).is_some()) {
        say('−', format!("{} → {}", name(old, *from), name(old, *to)));
    }
    out
}

/// What the settings are called that change most often.
fn field_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "size" => "field-size",
        "maps" => "field-maps",
        "rays" => "field-rays",
        "samples" => "field-samples",
        "padding" => "field-padding",
        "denoise" => "field-denoise",
        "cpu" => "field-cpu",
        "reach" => "field-reach",
        "folder" => "field-folder",
        "name" => "field-name",
        "preset" => "field-preset",
        "triangles" => "field-triangles",
        "times" => "field-times",
        "path" => "field-path",
        "tiles" => "field-tiles",
        "slot" => "field-slot",
        _ => return None,
    })
}

fn short(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let cut: String = text.chars().take(most).collect();
    format!("{cut}…")
}

/// The window, as the tools of an answer see it.
struct Window {
    number: u64,
    shared: Arc<Shared>,
    news: Sender<News>,
    wake: egui::Context,
    language: Language,
}

impl Window {
    fn say(&self, told: Told) {
        let _ = self.news.send(News::Chat(self.number, told));
        self.wake.request_repaint();
    }
}

/// Waits until the user has answered or the work is cancelled.
fn wait<T>(answer: &Receiver<T>, go_on: &dyn Fn() -> bool) -> Option<T> {
    loop {
        match answer.recv_timeout(Duration::from_millis(50)) {
            Ok(answer) => return Some(answer),
            Err(RecvTimeoutError::Timeout) if go_on() => {}
            Err(_) => return None,
        }
    }
}

impl Host for Window {
    fn open(&self) -> Open {
        held(&self.shared.open).clone()
    }

    fn propose(&self, old: Project, new: Project, call: &Call<'_>) -> Result<(), Refusal> {
        let (reply, answer) = channel();
        let lines = lines(&old, &new, &Localizer::new(self.language));
        self.say(Told::Proposal(Box::new(Proposal {
            old,
            new,
            lines,
            reply,
        })));
        wait(&answer, &|| (call.go_on)()).unwrap_or_else(|| Err(Refusal::cancelled()))
    }
}

/// Takes keys and tokens out of what goes to a server elsewhere.
struct Careful {
    endpoint: Endpoint,
    redactor: Redactor,
}

impl Model for Careful {
    fn reply(
        &self,
        messages: &[Message],
        tools: &[Spec],
        go_on: &dyn Fn() -> bool,
    ) -> Result<Reply, ChatFault> {
        let clean = |m: &Message| Message {
            content: self.redactor.redact(&m.content),
            ..m.clone()
        };
        let messages: Vec<Message> = messages.iter().map(clean).collect();
        self.endpoint.reply(&messages, tools, go_on)
    }
}

/// All that an answer needs, taken from the window at its start.
struct Task {
    messages: Vec<Message>,
    tools: Tools,
    window: Arc<Window>,
    servers: Arc<Servers>,
    secrets: Arc<dyn SecretStore>,
    rehearsal: Option<Arc<dyn Model>>,
    cancelled: Arc<AtomicBool>,
}

impl Task {
    fn work(mut self) -> Result<(), ChatFault> {
        let settings = held(&self.window.shared.settings).clone();
        let go_on = || !self.cancelled.load(Ordering::Relaxed);
        let tools: Arc<dyn Source> = Arc::new(self.tools.clone());
        let mut sources = vec![tools];
        let model: Arc<dyn Model> = if let Some(model) = &self.rehearsal {
            Arc::clone(model)
        } else {
            let url = settings.chat.url.trim().to_owned();
            let host = host(&url).ok_or(ChatFault::BadAddress)?;
            let key = self.secrets.get(&SecretId::ChatKey(host)).ok().flatten();
            let endpoint = Endpoint {
                outside: settings.agents.outside,
                model: settings.chat.model.clone(),
                key,
                url,
            };
            self.join(&settings, &go_on);
            if is_here(&endpoint.url) {
                Arc::new(endpoint)
            } else {
                Arc::new(Careful {
                    endpoint,
                    redactor: Redactor::default(),
                })
            }
        };
        let shared = Arc::clone(&self.window.shared);
        let remote = Arc::new(Remote {
            servers: Arc::clone(&self.servers),
            secrets: Arc::clone(&self.secrets),
            settings: Arc::new(move || held(&shared.settings).clone()),
        });
        if self.rehearsal.is_none() {
            sources.push(Arc::clone(&remote) as Arc<dyn Source>);
        }
        let language = match self.window.language {
            Language::Russian => "Russian",
            Language::English => "English",
        };
        let talker = Talker {
            sources,
            prompt: talk::prompt(language, &peltit_tools::rules(&settings.agents)),
        };
        let window = Arc::clone(&self.window);
        let agrees = |asked: &ToolCall| {
            let Some((server, tool)) = remote.behind(&asked.name) else {
                return false;
            };
            let (reply, answer) = channel();
            window.say(Told::Question(Question {
                server: server.name,
                server_id: server.id,
                tool,
                arguments: pretty(&asked.arguments),
                reply,
            }));
            wait(&answer, &go_on).unwrap_or(false)
        };
        let last = Mutex::new(0.0f32);
        let tell = |told: talk::Told<'_>| match told {
            talk::Told::Message(message) => window.say(Told::Message(message.clone())),
            talk::Told::Starts(asked) => {
                *held(&last) = 0.0;
                window.say(Told::Starts(asked.name.clone()));
            }
            talk::Told::Share(x) => {
                let mut last = held(&last);
                // Not more pictures than an eye can tell apart.
                if (x - *last).abs() > 0.01 {
                    *last = x;
                    window.say(Told::Share(x));
                }
            }
        };
        talker.answer(&*model, &mut self.messages, &agrees, &go_on, &tell)
    }

    /// Connects the servers that are on, side by side.
    fn join(&self, settings: &Settings, go_on: &(dyn Fn() -> bool + Sync)) {
        self.servers.tidy(&settings.servers);
        std::thread::scope(|scope| {
            for server in settings.servers.iter().filter(|s| s.on) {
                scope.spawn(move || {
                    let outside = settings.agents.outside;
                    let joined = self.servers.join(server, &*self.secrets, outside, go_on);
                    if let Err(e) = joined
                        && e != Fault::Cancelled
                    {
                        self.window.say(Told::Unjoined(server.name.clone(), e));
                    }
                });
            }
        });
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

pub fn fault_text(fault: &ChatFault, tr: &Localizer) -> String {
    match fault {
        ChatFault::NotSet => tr.tr("chat-fault-not-set"),
        ChatFault::BadAddress => tr.tr("chat-fault-address"),
        ChatFault::Outside(host) => tr.tr_args("chat-fault-outside", &[("host", host)]),
        ChatFault::OpenLine => tr.tr("chat-fault-open-line"),
        ChatFault::Status(401 | 403, _) => tr.tr("chat-fault-key"),
        ChatFault::Status(code, text) => {
            let code = code.to_string();
            tr.tr_args("chat-fault-status", &[("code", &code), ("text", text)])
        }
        ChatFault::Network(reason) => tr.tr_args("chat-fault-network", &[("reason", reason)]),
        ChatFault::BadAnswer(reason) => tr.tr_args("chat-fault-answer", &[("reason", reason)]),
        ChatFault::Endless => tr.tr("chat-fault-endless"),
        ChatFault::Cancelled => tr.tr("chat-stopped"),
    }
}

fn tool_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "status" => "tool-status",
        "list_files" => "tool-list-files",
        "file_info" => "tool-file-info",
        "list_library" => "tool-list-library",
        "pipeline_guide" => "tool-pipeline-guide",
        "read_project" => "tool-read-project",
        "edit_pipeline" => "tool-edit-pipeline",
        "run_pipeline" => "tool-run-pipeline",
        "enlarge_images" => "tool-enlarge-images",
        "save_recipe" => "tool-save-recipe",
        "delete_recipe" => "tool-delete-recipe",
        "install_network" => "tool-install-network",
        "search_help" => "tool-search-help",
        _ => return None,
    })
}

fn tool_name(name: &str, tr: &Localizer) -> String {
    tool_key(name).map_or_else(|| name.replacen("__", ": ", 1), |key| tr.tr(key))
}

/// A call of a tool: a line that opens to what was asked and answered.
fn call_line(ui: &mut Ui, asked: &ToolCall, answer: Option<&Message>, tr: &Localizer) {
    let p = controls::palette(ui);
    let title = tool_name(&asked.name, tr);
    let failed = answer.is_some_and(|a| a.failed);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 34.0), egui::Sense::hover());
        let icon = egui::Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
        match answer {
            None => {
                ui.put(rect, egui::Spinner::new().size(14.0));
            }
            Some(_) if failed => Icon::WARN.paint(ui.painter(), icon, p.warning),
            Some(_) => Icon::CHECK.paint(ui.painter(), icon, p.success),
        }
        ui.vertical(|ui| {
            controls::fold(ui, &title, |ui| {
                let block = |ui: &mut Ui, text: &str| {
                    let text = egui::RichText::new(short(text, SHOWN))
                        .monospace()
                        .size(12.0);
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                };
                block(ui, &pretty(&asked.arguments));
                if let Some(answer) = answer {
                    ui.separator();
                    let value: Result<Value, _> = serde_json::from_str(&answer.content);
                    let error = value.as_ref().ok().and_then(|v| v["error"].as_str());
                    match (error, &value) {
                        (Some(error), _) => block(ui, error),
                        (None, Ok(value)) => block(ui, &pretty(value)),
                        (None, Err(_)) => block(ui, &answer.content),
                    }
                }
            });
        });
    });
}

/// A frame around something of the conversation that waits for the user.
fn asking<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = controls::palette(ui);
    egui::Frame::new()
        .fill(p.surface_raised)
        .stroke(egui::Stroke::new(1.5, p.accent))
        .corner_radius(peltit_ui_kit::CARD_RADIUS)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            body(ui)
        })
        .inner
}

fn conversation(
    ui: &mut Ui,
    messages: &[Message],
    cache: &mut CommonMarkCache,
    busy: bool,
    tr: &Localizer,
) {
    let p = controls::palette(ui);
    for (i, message) in messages.iter().enumerate() {
        match message.role {
            Role::User => {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let most = ui.available_width() * 0.85;
                    egui::Frame::new()
                        .fill(p.soft(p.accent))
                        .corner_radius(peltit_ui_kit::CARD_RADIUS)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_max_width(most);
                            let text = egui::RichText::new(&message.content);
                            let text = text.color(p.ink_on_soft(p.accent));
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        });
                });
            }
            Role::Assistant => {
                if !message.content.is_empty() {
                    ui.push_id(i, |ui| pages::markdown(ui, cache, &message.content));
                }
                let results = messages[i + 1..].iter();
                let results: Vec<&Message> = results.take_while(|m| m.role == Role::Tool).collect();
                let done =
                    |asked: &ToolCall| results.iter().find(|r| r.answers == asked.id).copied();
                // The one that runs has a line of its own below.
                let calls = message.calls.iter().map(|c| (c, done(c)));
                let calls: Vec<_> = calls.filter(|(_, a)| a.is_some() || !busy).collect();
                if calls.is_empty() {
                    continue;
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (n, (asked, answer)) in calls.into_iter().enumerate() {
                        ui.push_id((i, n), |ui| call_line(ui, asked, answer, tr));
                    }
                });
            }
            Role::Tool | Role::System => {}
        }
    }
}

enum Act {
    Send(String),
    Stop,
    Accept(bool),
    Answer { yes: bool, always: bool },
    New,
    Open(usize),
    Setup,
    Again,
}

impl PeltItApp {
    /// Lets the threads of an answer see the settings and the project of now.
    pub(crate) fn tend_assistant(&mut self) {
        {
            let mut settings = held(&self.assistant.shared.settings);
            if *settings != self.settings {
                *settings = self.settings.clone();
            }
        }
        if self.assistant.busy() {
            self.share_project();
        }
    }

    fn share_project(&self) {
        let mut open = held(&self.assistant.shared.open);
        let now = self.asset.history.now();
        if open.graph != *now {
            open.graph = now.clone();
        }
        if open.file != self.asset.file {
            open.file.clone_from(&self.asset.file);
        }
        let done = self.asset.fitting();
        let bake = done.and_then(|d| d.baked(0)).map(|b| {
            let mut told = peltit_work::tell::report(&b.report);
            told["draft"] = self.asset.fitting().is_some_and(|d| d.draft).into();
            told["the_project_has_changed_since"] = self.asset.bake_is_stale().into();
            told
        });
        if open.bake != bake {
            open.bake = bake;
        }
    }

    fn keep_chat(&mut self) {
        // A tour leaves nothing behind.
        if self.assistant.rehearsal.is_some() {
            return;
        }
        let own = &mut self.assistant;
        own.chat.touch();
        let chat = own.chat.clone();
        own.chats.retain(|c| c.id != chat.id);
        own.chats.insert(0, chat.clone());
        own.chats.truncate(chats::MOST);
        if let Some(saver) = &self.saver {
            saver.chat(chat);
        }
    }

    pub(crate) fn ask_assistant(&mut self, ctx: &egui::Context, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.assistant.busy() || !self.assistant.is_set(&self.settings) {
            return;
        }
        let message = Message::new(Role::User, text);
        self.assistant.chat.messages.push(message);
        self.keep_chat();
        self.answer(ctx);
    }

    /// Has the last message answered.
    fn answer(&mut self, ctx: &egui::Context) {
        self.share_project();
        let own = &mut self.assistant;
        own.fault = None;
        own.unjoined.clear();
        own.next += 1;
        let number = own.next;
        let cancelled = Arc::new(AtomicBool::new(false));
        own.work = Some(Work {
            number,
            cancelled: Arc::clone(&cancelled),
            tool: None,
            proposal: None,
            question: None,
        });
        let window = Arc::new(Window {
            number,
            shared: Arc::clone(&own.shared),
            news: self.runs.news.0.clone(),
            wake: ctx.clone(),
            language: self.tr.language(),
        });
        let shared = Arc::clone(&own.shared);
        let nowhere = || Paths::portable_in(Path::new(""));
        let task = Task {
            messages: own.chat.messages.clone(),
            tools: Tools {
                paths: self.paths.clone().unwrap_or_else(nowhere),
                ai: Arc::clone(&self.networks.ai),
                runner: Arc::clone(&own.runner),
                agents: Arc::new(move || held(&shared.settings).agents.clone()),
                host: Some(Arc::clone(&window) as Arc<dyn Host>),
            },
            window: Arc::clone(&window),
            servers: Arc::clone(&own.servers),
            secrets: Arc::clone(&own.secrets),
            rehearsal: own.rehearsal.clone(),
            cancelled,
        };
        std::thread::spawn(move || {
            let work = std::panic::AssertUnwindSafe(|| task.work());
            let done = std::panic::catch_unwind(work);
            let broken = || Err(ChatFault::BadAnswer("internal error".to_owned()));
            window.say(Told::Over(done.unwrap_or_else(|_| broken())));
        });
    }

    pub(crate) fn chat_told(&mut self, number: u64, told: Told) {
        let own = &mut self.assistant;
        let Some(work) = own.work.as_mut().filter(|w| w.number == number) else {
            return;
        };
        let stopped = work.cancelled.load(Ordering::Relaxed);
        match told {
            Told::Unjoined(name, fault) => own.unjoined.push((name, fault)),
            Told::Message(message) => {
                work.tool = None;
                own.chat.messages.push(message);
            }
            Told::Starts(name) => work.tool = Some((name, 0.0)),
            Told::Share(x) => {
                if let Some(tool) = &mut work.tool {
                    tool.1 = x;
                }
            }
            // Dropped, it answers that it was cancelled.
            Told::Proposal(_) | Told::Question(_) if stopped => {}
            Told::Proposal(proposal) => work.proposal = Some(proposal),
            Told::Question(question) => work.question = Some(question),
            Told::Over(done) => {
                own.work = None;
                own.fault = done.err();
                self.keep_chat();
                // It may have downloaded one, or kept a recipe.
                self.networks.look();
                self.asset.bake.can_clean = self.networks.ready(peltit_ai::catalog::OIDN);
                self.recipes.renew();
            }
        }
    }

    /// The answer of the user to a proposal. An accepted change is one step
    /// of the history.
    pub(crate) fn settle_proposal(&mut self, ctx: &egui::Context, yes: bool) {
        let work = self.assistant.work.as_mut();
        let Some(proposal) = work.and_then(|w| w.proposal.take()) else {
            return;
        };
        let answer = if !yes {
            Err(Refusal::new("declined", "the user declined this change"))
        } else if *self.asset.history.now() != proposal.old {
            let text = self.tr.tr("chat-changed-meanwhile");
            self.say(Level::Warning, text);
            let text = "the user changed the project meanwhile; read it again and propose anew";
            Err(Refusal::new("changed", text))
        } else {
            self.change_graph(ctx, proposal.new);
            // The next tool must see it.
            self.share_project();
            Ok(())
        };
        let _ = proposal.reply.send(answer);
    }

    fn answer_question(&mut self, yes: bool, always: bool) {
        let work = self.assistant.work.as_mut();
        let Some(question) = work.and_then(|w| w.question.take()) else {
            return;
        };
        if always {
            let mut servers = self.settings.servers.iter_mut();
            if let Some(server) = servers.find(|s| s.id == question.server_id) {
                server.tools.insert(question.tool, Permit::Allow);
            }
        }
        let _ = question.reply.send(yes);
    }

    pub(crate) fn assistant_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.assistant.loaded {
            self.assistant.loaded = true;
            if let Some(folder) = self.paths.as_ref().map(Paths::chats_dir) {
                self.assistant.chats = chats::list(&folder);
            }
        }
        let mut act = None;
        let busy = self.assistant.busy();
        let title = self.tr.tr("page-assistant");
        pages::header_with(ui, &title, |ui| {
            let (tr, own) = (&self.tr, &mut self.assistant);
            let setup = Button::new(tr.tr("chat-setup")).icon(Icon::GEAR);
            let setup = setup.kind(if own.setup_open {
                Kind::Primary
            } else {
                Kind::Plain
            });
            let setup = ui.add(setup);
            tour::mark(&setup, Target::ChatSetup);
            if setup.clicked() {
                act = Some(Act::Setup);
            }
            let list = Button::new(tr.tr("chat-list")).icon(Icon::LOG);
            let list = list.kind(if own.list { Kind::Primary } else { Kind::Plain });
            if ui.add(list).clicked() {
                own.list = !own.list;
                own.setup_open = false;
            }
            let anew = Button::new(tr.tr("chat-new")).icon(Icon::PLUS);
            let some = !own.chat.messages.is_empty() || own.setup_open;
            if ui.add_enabled(!busy && some, anew).clicked() {
                act = Some(Act::New);
            }
        });
        if self.assistant.setup_open {
            self.assistant_setup(ui);
        } else {
            if self.assistant.list {
                self.chat_list(ui, &mut act);
            }
            self.chat_input(ui, &mut act);
            self.chat_view(ui, &mut act);
        }
        match act {
            None => {}
            Some(Act::Send(text)) => self.ask_assistant(&ctx, &text),
            Some(Act::Stop) => self.assistant.stop(),
            Some(Act::Accept(yes)) => self.settle_proposal(&ctx, yes),
            Some(Act::Answer { yes, always }) => self.answer_question(yes, always),
            Some(Act::Setup) => {
                self.assistant.setup_open = !self.assistant.setup_open;
            }
            Some(Act::Again) => self.answer(&ctx),
            Some(Act::New) => self.show_chat(Chat::new()),
            Some(Act::Open(at)) => {
                if let Some(chat) = self.assistant.chats.get(at).cloned() {
                    self.show_chat(chat);
                }
            }
        }
        self.delete_chat_dialog(&ctx);
    }

    fn show_chat(&mut self, chat: Chat) {
        let own = &mut self.assistant;
        own.chat = chat;
        own.fault = None;
        own.unjoined.clear();
        own.setup_open = false;
    }

    fn chat_list(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let p = controls::palette(ui);
        let busy = self.assistant.busy();
        egui::Panel::left("chat-list")
            .resizable(false)
            .exact_size(LIST)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(12))
            .show(ui, |ui| {
                let (tr, own) = (&self.tr, &mut self.assistant);
                if own.chats.is_empty() {
                    controls::hint(ui, &tr.tr("chat-none"));
                }
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for (i, chat) in own.chats.iter().enumerate() {
                            ui.horizontal(|ui| {
                                let on = chat.id == own.chat.id;
                                let width = ui.available_width() - 40.0;
                                let time = day(chat.changed);
                                let open = |ui: &mut Ui| {
                                    controls::entry(ui, &chat.title, &time, on, width).clicked()
                                };
                                if ui.add_enabled_ui(!busy, open).inner && !on {
                                    *act = Some(Act::Open(i));
                                }
                                let name =
                                    tr.tr_args("chat-delete-named", &[("name", &chat.title)]);
                                let gone = |ui: &mut Ui| {
                                    controls::icon_button(ui, Icon::TRASH, &name, false).clicked()
                                };
                                if ui.add_enabled_ui(!(busy && on), gone).inner {
                                    own.delete = Some((chat.id.clone(), chat.title.clone()));
                                }
                            });
                        }
                    });
            });
    }

    fn delete_chat_dialog(&mut self, ctx: &egui::Context) {
        let Some((id, title)) = self.assistant.delete.clone() else {
            return;
        };
        let tr = &self.tr;
        let (mut yes, mut no) = (false, false);
        let answer = controls::dialog(
            ctx,
            "delete-chat",
            &tr.tr("chat-delete"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.label(tr.tr_args("chat-delete-text", &[("name", &title)]));
            },
            |ui| {
                let delete = Button::new(tr.tr("ai-remove")).kind(Kind::Danger);
                yes = ui.add(delete).clicked();
                no = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if yes {
            self.assistant.chats.retain(|c| c.id != id);
            if self.assistant.chat.id == id {
                self.show_chat(Chat::new());
            }
            if let Some(saver) = &self.saver {
                saver.drop_chat(id);
            }
        }
        if yes || no || answer == DialogAnswer::Dismissed {
            self.assistant.delete = None;
        }
    }

    fn chat_input(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let p = controls::palette(ui);
        let set = self.assistant.is_set(&self.settings);
        let busy = self.assistant.busy();
        let frame = egui::Frame::new()
            .fill(p.surface)
            .inner_margin(egui::Margin::symmetric(20, 12));
        egui::Panel::bottom("chat-input")
            .resizable(false)
            .show_separator_line(false)
            .frame(frame)
            .show(ui, |ui| {
                centred(ui, |ui| {
                    let (tr, own) = (&self.tr, &mut self.assistant);
                    let field = egui::Id::unique("chat-field");
                    // Enter sends, unless Shift is held.
                    let send = !busy
                        && ui.memory(|m| m.has_focus(field))
                        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                    let label = tr.tr("chat-ask");
                    ui.horizontal(|ui| {
                        let wide = ui.available_width() - 48.0;
                        let edit = egui::ScrollArea::vertical().max_height(140.0);
                        edit.show(ui, |ui| {
                            let edit = egui::TextEdit::multiline(&mut own.input)
                                .id(field)
                                .desired_rows(2)
                                .desired_width(wide)
                                .margin(vec2(12.0, 9.0))
                                .hint_text(&label);
                            let edit = ui.add_enabled(set, edit);
                            ui.ctx()
                                .accesskit_node_builder(edit.id, |n| n.set_label(label.clone()));
                        });
                        if busy {
                            let stop = tr.tr("bake-stop");
                            if controls::icon_button(ui, Icon::STOP, &stop, true).clicked() {
                                *act = Some(Act::Stop);
                            }
                        } else {
                            let can = set && !own.input.trim().is_empty();
                            let go = |ui: &mut Ui| {
                                let send = tr.tr("chat-send");
                                controls::icon_button(ui, Icon::SEND, &send, can).clicked()
                            };
                            if ui.add_enabled_ui(can, go).inner || (send && can) {
                                *act = Some(Act::Send(std::mem::take(&mut own.input)));
                            }
                        }
                    });
                    let url = self.settings.chat.url.trim();
                    let quiet = match host(url) {
                        Some(host) if !is_here(url) => {
                            tr.tr_args("chat-goes-to", &[("host", &host)])
                        }
                        _ => tr.tr("chat-may-err"),
                    };
                    controls::hint(ui, &quiet);
                });
            });
    }

    fn chat_view(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let p = controls::palette(ui);
        let set = self.assistant.is_set(&self.settings);
        let (tr, own) = (&self.tr, &mut self.assistant);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(!own.chat.messages.is_empty())
                    .show(ui, |ui| {
                        egui::Frame::new().inner_margin(20).show(ui, |ui| {
                            centred(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 12.0;
                                if own.chat.messages.is_empty() {
                                    welcome(ui, set, tr, act);
                                    return;
                                }
                                let busy = own.work.is_some();
                                let messages = &own.chat.messages;
                                conversation(ui, messages, &mut own.cache, busy, tr);
                                for (name, fault) in &own.unjoined {
                                    let text = server_fault(fault, tr);
                                    let args = [("name", name.as_str()), ("text", &text)];
                                    notice(ui, &tr.tr_args("chat-server-failed", &args));
                                }
                                if let Some(work) = &own.work {
                                    working(ui, work, tr, act);
                                }
                                if let Some(fault) = &own.fault {
                                    notice(ui, &fault_text(fault, tr));
                                    row(ui, |ui| {
                                        let again = Button::new(tr.tr("chat-again"));
                                        if ui.add(again.icon(Icon::LOOP)).clicked() {
                                            *act = Some(Act::Again);
                                        }
                                        let mine = !matches!(
                                            fault,
                                            ChatFault::Cancelled | ChatFault::Endless
                                        );
                                        let setup = Button::new(tr.tr("chat-setup"));
                                        if mine && ui.add(setup.icon(Icon::GEAR)).clicked() {
                                            *act = Some(Act::Setup);
                                        }
                                    });
                                }
                            });
                        });
                    });
            });
    }
}

fn day(seconds: u64) -> String {
    let time = i64::try_from(seconds).unwrap_or_default();
    let time = jiff::Timestamp::from_second(time).unwrap_or_default();
    let time = time.to_zoned_datetime(jiff::tz::TimeZone::system());
    time.strftime("%Y-%m-%d %H:%M").to_string()
}

/// A column in the middle of what is there.
fn centred(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let room = ui.available_width();
    let side = ((room - COLUMN) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.set_width(room.min(COLUMN));
            body(ui);
        });
    });
}

fn notice(ui: &mut Ui, text: &str) {
    let tone = controls::palette(ui).danger;
    let text = egui::RichText::new(text).size(13.0).color(tone);
    ui.add(egui::Label::new(text).wrap().selectable(true));
}

/// What stands where there is no conversation yet.
fn welcome(ui: &mut Ui, set: bool, tr: &Localizer, act: &mut Option<Act>) {
    ui.add_space(24.0);
    controls::heading(ui, &tr.tr("chat-welcome"), 22.0);
    if !set {
        ui.label(tr.tr("chat-needs-model"));
        let setup = Button::new(tr.tr("chat-choose-model"))
            .icon(Icon::GEAR)
            .kind(Kind::Primary);
        if ui.add(setup).clicked() {
            *act = Some(Act::Setup);
        }
        return;
    }
    ui.label(tr.tr("chat-welcome-text"));
    ui.add_space(8.0);
    let sharper = tr.tr("chat-example-sharper");
    for example in [
        tr.tr("chat-example-explain"),
        sharper.clone(),
        tr.tr("chat-example-build"),
        tr.tr("chat-example-help"),
    ] {
        let button = ui.add(Button::new(&*example).icon(Icon::CHAT));
        if example == sharper {
            tour::mark(&button, Target::ChatExamples);
        }
        if button.clicked() {
            *act = Some(Act::Send(example));
        }
    }
}

/// What the assistant does now, or waits for.
fn working(ui: &mut Ui, work: &Work, tr: &Localizer, act: &mut Option<Act>) {
    let p = controls::palette(ui);
    if let Some(proposal) = &work.proposal {
        let card = ui.scope(|ui| {
            asking(ui, |ui| {
                controls::heading(ui, &tr.tr("chat-proposal"), 15.0);
                for line in &proposal.lines {
                    let tone = match line.sign {
                        '+' => p.success,
                        '−' => p.danger,
                        _ => p.warning,
                    };
                    ui.horizontal_top(|ui| {
                        let sign = egui::RichText::new(line.sign).monospace().color(tone);
                        ui.label(sign);
                        ui.add(egui::Label::new(&line.text).wrap());
                    });
                }
                controls::hint(ui, &tr.tr("chat-proposal-hint"));
                row(ui, |ui| {
                    let yes = Button::new(tr.tr("chat-accept")).icon(Icon::CHECK);
                    if ui.add(yes.kind(Kind::Primary)).clicked() {
                        *act = Some(Act::Accept(true));
                    }
                    if ui.add(Button::new(tr.tr("chat-decline"))).clicked() {
                        *act = Some(Act::Accept(false));
                    }
                });
            });
        });
        tour::mark(&card.response, Target::ChatProposal);
    } else if let Some(question) = &work.question {
        asking(ui, |ui| {
            let args = [
                ("server", question.server.as_str()),
                ("tool", question.tool.as_str()),
            ];
            controls::heading(ui, &tr.tr_args("chat-question", &args), 15.0);
            controls::hint(ui, &tr.tr("chat-question-hint"));
            let text = egui::RichText::new(short(&question.arguments, SHOWN));
            ui.add(egui::Label::new(text.monospace().size(12.0)).wrap());
            row(ui, |ui| {
                let mut say = |yes, always| *act = Some(Act::Answer { yes, always });
                let yes = Button::new(tr.tr("chat-allow")).kind(Kind::Primary);
                if ui.add(yes).clicked() {
                    say(true, false);
                }
                if ui.add(Button::new(tr.tr("chat-allow-always"))).clicked() {
                    say(true, true);
                }
                if ui.add(Button::new(tr.tr("chat-decline"))).clicked() {
                    say(false, false);
                }
            });
        });
    } else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(16.0));
            let text = match &work.tool {
                Some((name, _)) => tool_name(name, tr),
                None => tr.tr("chat-thinks"),
            };
            controls::hint(ui, &text);
        });
        if let Some((_, share)) = work.tool.as_ref().filter(|t| t.1 > 0.0) {
            let bar = egui::ProgressBar::new(*share).desired_height(8.0);
            ui.add(bar.fill(p.accent));
        }
    }
}

/// Answers the first question of the tour without a language model: it
/// proposes a larger bake.
pub struct Rehearsal {
    /// The node of the bake.
    pub bake: u32,
    pub size: u32,
    pub done: String,
}

impl Model for Rehearsal {
    fn reply(
        &self,
        messages: &[Message],
        _: &[Spec],
        _: &dyn Fn() -> bool,
    ) -> Result<Reply, ChatFault> {
        let answered = messages.last().is_some_and(|m| m.role == Role::Tool);
        if answered {
            return Ok(Reply {
                content: self.done.clone(),
                calls: Vec::new(),
            });
        }
        let change = serde_json::json!({
            "do": "set", "node": self.bake, "values": { "size": self.size },
        });
        Ok(Reply {
            content: String::new(),
            calls: vec![ToolCall {
                id: "rehearsal".to_owned(),
                name: "edit_pipeline".to_owned(),
                arguments: serde_json::json!({ "changes": [change] }),
            }],
        })
    }
}
