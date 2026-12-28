// SPDX-License-Identifier: Apache-2.0

//! What the assistant is made of: the language model, what it may touch,
//! the servers whose tools it uses, and how other programs come to PeltIt.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Ui};
use peltit_ai::chat::{ChatFault, Endpoint, host, is_here};
use peltit_i18n::Localizer;
use peltit_mcp::{Fault, secret};
use peltit_secrets::{SecretError, SecretId};
use peltit_settings::{Permit, Server};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::asset::Ask;
use crate::assistant::fault_text;
use crate::journal::Level;
use crate::parameters::{choice, row};
use crate::runs::News;
use crate::tour::{self, Target};
use crate::{PeltItApp, pages};

/// Programs that speak the protocol on this computer, with their addresses.
const LOCAL: [(&str, &str); 2] = [
    ("Ollama", "http://localhost:11434/v1"),
    ("LM Studio", "http://localhost:1234/v1"),
];

pub enum SetupNews {
    /// Whether there is a key for a host, as it was found.
    Key(String, Result<bool, SecretError>),
    /// The key of a host is kept, or removed.
    KeyKept(String, Result<bool, SecretError>),
    Models(String, Result<Vec<String>, ChatFault>),
    Joined(String, Result<(), Fault>),
    /// The secrets of a server are kept, now it may be used.
    Kept(Box<Server>, Result<(), SecretError>),
}

/// A server as it is typed.
struct Editor {
    server: Server,
    by_address: bool,
    args: String,
    /// The names and new values of the environment; an empty value leaves
    /// the one that is kept.
    env: Vec<(String, String)>,
    key: String,
    is_new: bool,
}

/// None while the server is asked.
type Offer = Option<Result<Vec<String>, ChatFault>>;

#[derive(Default)]
pub struct Setup {
    key: String,
    /// The host whose key was asked for, and whether there is one.
    has_key: Option<(String, Option<bool>)>,
    /// What the server at an address offers.
    models: Option<(String, Offer)>,
    editor: Option<Editor>,
    joining: BTreeSet<String>,
    failed: BTreeMap<String, Fault>,
    delete: Option<String>,
}

#[cfg(test)]
impl Setup {
    pub fn is_settled(&self) -> bool {
        self.joining.is_empty() && self.models.as_ref().is_none_or(|m| m.1.is_some())
    }

    pub fn has_key(&self) -> bool {
        self.has_key.as_ref().is_some_and(|k| k.1 == Some(true))
    }
}

pub fn server_fault(fault: &Fault, tr: &Localizer) -> String {
    match fault {
        Fault::Start(why) => tr.tr_args("server-fault-start", &[("reason", why)]),
        Fault::Gone(why) => tr.tr_args("server-fault-gone", &[("reason", why)]),
        Fault::Timeout => tr.tr("server-fault-timeout"),
        Fault::BadAddress => tr.tr("chat-fault-address"),
        Fault::Outside(host) => tr.tr_args("chat-fault-outside", &[("host", host)]),
        Fault::OpenLine => tr.tr("chat-fault-open-line"),
        Fault::Key => tr.tr("chat-fault-key"),
        Fault::Network(why) => tr.tr_args("chat-fault-network", &[("reason", why)]),
        Fault::Version(their) => tr.tr_args("server-fault-version", &[("version", their)]),
        Fault::Refused(why) => tr.tr_args("server-fault-refused", &[("reason", why)]),
        Fault::Cancelled => tr.tr("chat-stopped"),
    }
}

fn named(ui: &Ui, response: &egui::Response, name: &str) {
    ui.ctx()
        .accesskit_node_builder(response.id, |n| n.set_label(name));
}

/// A line of text with its name above it.
fn field(ui: &mut Ui, name: &str, text: &mut String, hint: &str, secret: bool) -> egui::Response {
    controls::hint(ui, name);
    let edit = egui::TextEdit::singleline(text)
        .password(secret)
        .hint_text(hint)
        .margin(egui::vec2(10.0, 7.0))
        .desired_width(f32::INFINITY);
    let edit = ui.add(edit);
    named(ui, &edit, name);
    edit
}

/// One of several short fields on a line.
fn brief<'t>(text: &'t mut String, hint: &str, secret: bool) -> egui::TextEdit<'t> {
    egui::TextEdit::singleline(text)
        .password(secret)
        .hint_text(hint)
        .margin(egui::vec2(10.0, 7.0))
        .desired_width(190.0)
}

fn error(ui: &mut Ui, text: &str) {
    let tone = controls::palette(ui).danger;
    let text = egui::RichText::new(text).size(13.0).color(tone);
    ui.add(egui::Label::new(text).wrap().selectable(true));
}

enum Act {
    Find,
    KeepKey,
    DropKey,
    Join(Server),
    Edit(Option<String>),
    Delete(String),
}

/// How another program starts PeltIt as its server.
fn recipe() -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("peltit"));
    let own = serde_json::json!({
        "mcpServers": { "peltit": { "command": exe, "args": ["mcp"] } },
    });
    serde_json::to_string_pretty(&own).unwrap_or_default()
}

impl PeltItApp {
    /// The folders of what is open now, which are not open to agents yet.
    fn own_folders(&self) -> Vec<PathBuf> {
        let now = self.asset.history.now();
        let mut out: Vec<PathBuf> = Vec::new();
        let files = peltit_project::Slot::ALL
            .into_iter()
            .filter_map(|s| now.source(s));
        let files = files.map(|s| s.path).chain(self.asset.file.clone());
        for folder in files.filter_map(|f| f.parent().map(Path::to_owned)) {
            let open = &self.settings.agents.folders;
            let known = open.iter().chain(&out).any(|o| folder.starts_with(o));
            if folder.is_absolute() && !known {
                out.push(folder);
            }
        }
        out
    }

    pub(crate) fn agent_folder(&mut self, folder: PathBuf) {
        let folders = &mut self.settings.agents.folders;
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }

    pub(crate) fn assistant_setup(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.look_for_key(&ctx);
        let mut act = None;
        pages::column(ui, |ui| {
            let model = self.tr.tr("chat-model-title");
            controls::card(ui, &model, |ui| self.model_card(ui, &mut act));
            let access = self.tr.tr("chat-access-title");
            let card = ui.scope(|ui| controls::card(ui, &access, |ui| self.access_card(ui)));
            tour::mark(&card.response, Target::ChatAccess);
            let servers = self.tr.tr("server-title");
            controls::card(ui, &servers, |ui| self.servers_card(ui, &mut act));
            let others = self.tr.tr("server-own-title");
            controls::card(ui, &others, |ui| {
                controls::hint(ui, &self.tr.tr("server-own-text"));
                let text = recipe();
                let code = egui::RichText::new(&text).monospace().size(12.0);
                ui.add(egui::Label::new(code).wrap().selectable(true));
                if ui.add(Button::new(self.tr.tr("server-own-copy"))).clicked() {
                    ui.ctx().copy_text(text);
                    let text = self.tr.tr("server-own-copied");
                    self.say(Level::Info, text);
                }
            });
        });
        match act {
            None => {}
            Some(Act::Find) => self.find_models(&ctx),
            Some(Act::KeepKey) => {
                let key = std::mem::take(&mut self.assistant.setup.key);
                self.keep_key(&ctx, Some(key));
            }
            Some(Act::DropKey) => self.keep_key(&ctx, None),
            Some(Act::Join(server)) => self.join_server(&ctx, server),
            Some(Act::Edit(id)) => self.edit_server(id),
            Some(Act::Delete(id)) => self.assistant.setup.delete = Some(id),
        }
        self.server_dialog(&ctx);
        self.delete_server_dialog(&ctx);
    }

    fn model_card(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let tr = &self.tr;
        let chat = &mut self.settings.chat;
        let setup = &mut self.assistant.setup;
        controls::hint(ui, &tr.tr("chat-model-text"));
        row(ui, |ui| {
            for (name, url) in LOCAL {
                if choice(ui, name, chat.url == url) && chat.url != url {
                    chat.url = url.to_owned();
                    chat.model.clear();
                    *act = Some(Act::Find);
                }
            }
        });
        let address = field(ui, &tr.tr("chat-address"), &mut chat.url, LOCAL[0].1, false);
        if address.lost_focus() && host(&chat.url).is_some() {
            *act = Some(Act::Find);
        }
        let far = host(&chat.url).filter(|_| !is_here(&chat.url));
        if let Some(host) = &far {
            controls::hint(ui, &tr.tr_args("chat-outside-hint", &[("host", host)]));
            let outside = &mut self.settings.agents.outside;
            controls::toggle(ui, outside, &tr.tr("access-outside"));
        }
        if host(&chat.url).is_some() {
            let has = setup.has_key.as_ref().and_then(|k| k.1).unwrap_or(false);
            let quiet = if has {
                tr.tr("secret-kept")
            } else {
                tr.tr("secret-none")
            };
            field(ui, &tr.tr("chat-key"), &mut setup.key, &quiet, true);
            row(ui, |ui| {
                let keep = Button::new(tr.tr("secret-keep"));
                let some = !setup.key.trim().is_empty();
                if ui.add_enabled(some, keep).clicked() {
                    *act = Some(Act::KeepKey);
                }
                let drop = Button::new(tr.tr("secret-drop")).kind(Kind::Ghost);
                if has && ui.add(drop).clicked() {
                    *act = Some(Act::DropKey);
                }
            });
        }
        field(ui, &tr.tr("chat-model"), &mut chat.model, "qwen3", false);
        let found = setup.models.as_ref().filter(|m| m.0 == chat.url);
        row(ui, |ui| {
            let waits = found.is_some_and(|m| m.1.is_none());
            let find = Button::new(tr.tr("chat-find-models")).icon(Icon::SEARCH);
            let can = !waits && host(&chat.url).is_some();
            if ui.add_enabled(can, find).clicked() {
                *act = Some(Act::Find);
            }
            if waits {
                ui.spinner();
            }
        });
        match found.and_then(|m| m.1.as_ref()) {
            Some(Ok(names)) if names.is_empty() => {
                controls::hint(ui, &tr.tr("chat-no-models"));
            }
            Some(Ok(names)) => {
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for name in names {
                            let on = *name == chat.model;
                            if controls::menu_item(ui, name, on).clicked() {
                                chat.model.clone_from(name);
                            }
                        }
                    });
            }
            Some(Err(e)) => error(ui, &fault_text(e, tr)),
            None => {}
        }
        controls::hint(ui, &tr.tr("chat-model-hint"));
    }

    fn access_card(&mut self, ui: &mut Ui) {
        let own = self.own_folders();
        let tr = &self.tr;
        let agents = &mut self.settings.agents;
        controls::hint(ui, &tr.tr("access-text"));
        if agents.folders.is_empty() {
            ui.label(tr.tr("access-none"));
        }
        let mut gone = None;
        for (i, folder) in agents.folders.iter().enumerate() {
            row(ui, |ui| {
                let name = folder.display().to_string();
                let label = tr.tr_args("access-close", &[("folder", &name)]);
                if controls::icon_button(ui, Icon::CLOSE, &label, false).clicked() {
                    gone = Some(i);
                }
                ui.add(egui::Label::new(name).truncate());
            });
        }
        if let Some(i) = gone {
            agents.folders.remove(i);
        }
        row(ui, |ui| {
            let add = Button::new(tr.tr("access-add")).icon(Icon::FOLDER);
            if ui.add(add).clicked() {
                self.asset.ask = Some(Ask::AgentFolder);
            }
            for folder in own {
                let name = folder.display().to_string();
                let text = tr.tr_args("access-add-own", &[("folder", &name)]);
                if ui.add(Button::new(text).icon(Icon::PLUS)).clicked() {
                    agents.folders.push(folder);
                }
            }
        });
        for (on, name, about) in [
            (
                &mut agents.overwrite,
                tr.tr("access-overwrite"),
                tr.tr("access-overwrite-text"),
            ),
            (
                &mut agents.delete,
                tr.tr("access-delete"),
                tr.tr("access-delete-text"),
            ),
            (
                &mut agents.download,
                tr.tr("access-download"),
                tr.tr("access-download-text"),
            ),
            (
                &mut agents.outside,
                tr.tr("access-outside"),
                tr.tr("access-outside-text"),
            ),
        ] {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                controls::toggle(ui, on, &name);
                controls::hint(ui, &about);
            });
        }
    }

    fn servers_card(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let p = controls::palette(ui);
        let tr = &self.tr;
        controls::hint(ui, &tr.tr("server-text"));
        let own = &self.assistant;
        for server in &mut self.settings.servers {
            ui.separator();
            let joined = own.servers.get(&server.id).filter(|_| server.on);
            let joining = own.setup.joining.contains(&server.id);
            row(ui, |ui| {
                let was = server.on;
                controls::toggle(ui, &mut server.on, &server.name);
                if server.on && !was {
                    *act = Some(Act::Join(server.clone()));
                }
                if joining {
                    ui.spinner();
                } else if let Some(client) = &joined {
                    let count = client.tools.len().to_string();
                    let text = tr.tr_args("server-joined", &[("count", &count)]);
                    controls::badge(ui, &text, p.success).on_hover_text(&client.name);
                }
                let edit = tr.tr_args("server-edit-named", &[("name", &server.name)]);
                if controls::icon_button(ui, Icon::GEAR, &edit, false).clicked() {
                    *act = Some(Act::Edit(Some(server.id.clone())));
                }
                let gone = tr.tr_args("server-delete-named", &[("name", &server.name)]);
                if controls::icon_button(ui, Icon::TRASH, &gone, false).clicked() {
                    *act = Some(Act::Delete(server.id.clone()));
                }
            });
            if let Some(fault) = own.setup.failed.get(&server.id).filter(|_| server.on) {
                error(ui, &server_fault(fault, tr));
            }
            if server.on && !joining && joined.is_none() {
                let join = Button::new(tr.tr("server-join")).icon(Icon::LOOP);
                if ui.add(join).clicked() {
                    *act = Some(Act::Join(server.clone()));
                }
            }
            if let Some(client) = &joined {
                let title = tr.tr_args("server-tools", &[("name", &server.name)]);
                controls::fold(ui, &title, |ui| {
                    for tool in &client.tools {
                        let now = server.tools.get(&tool.name).copied().unwrap_or_default();
                        let label = ui.label(&tool.name);
                        if !tool.description.is_empty() {
                            label.on_hover_text(&tool.description);
                        }
                        row(ui, |ui| {
                            for (permit, name) in [
                                (Permit::Ask, tr.tr("permit-ask")),
                                (Permit::Allow, tr.tr("permit-allow")),
                                (Permit::Deny, tr.tr("permit-deny")),
                            ] {
                                if choice(ui, &name, now == permit) {
                                    server.tools.insert(tool.name.clone(), permit);
                                }
                            }
                        });
                    }
                });
            }
        }
        let add = Button::new(tr.tr("server-add")).icon(Icon::PLUS);
        if ui.add(add).clicked() {
            *act = Some(Act::Edit(None));
        }
    }

    /// The keyring may be slow, so it is asked aside.
    fn look_for_key(&mut self, ctx: &egui::Context) {
        let Some(host) = host(&self.settings.chat.url) else {
            return;
        };
        let setup = &mut self.assistant.setup;
        if setup.has_key.as_ref().is_some_and(|k| k.0 == host) {
            return;
        }
        setup.has_key = Some((host.clone(), None));
        let secrets = Arc::clone(&self.assistant.secrets);
        self.runs.aside(ctx, move || {
            let there = secrets.get(&SecretId::ChatKey(host.clone()));
            News::Setup(SetupNews::Key(host, there.map(|k| k.is_some())))
        });
    }

    fn keep_key(&mut self, ctx: &egui::Context, key: Option<String>) {
        let Some(host) = host(&self.settings.chat.url) else {
            return;
        };
        let secrets = Arc::clone(&self.assistant.secrets);
        self.runs.aside(ctx, move || {
            let id = SecretId::ChatKey(host.clone());
            let done = match &key {
                Some(key) => secrets.set(&id, key.trim()),
                None => secrets.delete(&id),
            };
            News::Setup(SetupNews::KeyKept(host, done.map(|()| key.is_some())))
        });
    }

    fn find_models(&mut self, ctx: &egui::Context) {
        let url = self.settings.chat.url.clone();
        let Some(host) = host(&url) else {
            return;
        };
        self.assistant.setup.models = Some((url.clone(), None));
        let secrets = Arc::clone(&self.assistant.secrets);
        let outside = self.settings.agents.outside;
        self.runs.aside(ctx, move || {
            let endpoint = Endpoint {
                key: secrets.get(&SecretId::ChatKey(host)).ok().flatten(),
                model: String::new(),
                url: url.clone(),
                outside,
            };
            News::Setup(SetupNews::Models(url, endpoint.models(&|| true)))
        });
    }

    fn join_server(&mut self, ctx: &egui::Context, server: Server) {
        let own = &mut self.assistant;
        if !own.setup.joining.insert(server.id.clone()) {
            return;
        }
        own.setup.failed.remove(&server.id);
        let (servers, secrets) = (Arc::clone(&own.servers), Arc::clone(&own.secrets));
        let outside = self.settings.agents.outside;
        self.runs.aside(ctx, move || {
            let done = servers.join(&server, &*secrets, outside, &|| true);
            News::Setup(SetupNews::Joined(server.id, done.map(|_| ())))
        });
    }

    fn edit_server(&mut self, id: Option<String>) {
        let found = self
            .settings
            .servers
            .iter()
            .find(|s| Some(&s.id) == id.as_ref());
        let is_new = found.is_none();
        let server = found.cloned().unwrap_or_else(|| {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            Server {
                id: format!("{:x}", since.map(|d| d.as_millis()).unwrap_or_default()),
                on: true,
                ..Server::default()
            }
        });
        self.assistant.setup.editor = Some(Editor {
            by_address: !server.url.is_empty(),
            args: server.args.join("\n"),
            env: server
                .env
                .iter()
                .map(|n| (n.clone(), String::new()))
                .collect(),
            key: String::new(),
            is_new,
            server,
        });
    }

    fn server_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.assistant.setup.editor.take() else {
            return;
        };
        let tr = &self.tr;
        let title = if editor.is_new {
            tr.tr("server-add")
        } else {
            tr.tr("server-edit")
        };
        let (mut save, mut no) = (false, false);
        let whole = !editor.server.name.trim().is_empty()
            && if editor.by_address {
                host(&editor.server.url).is_some()
            } else {
                !editor.server.command.trim().is_empty()
            };
        let answer = controls::dialog(
            ctx,
            "server-editor",
            &title,
            &tr.tr("dialog-close"),
            540.0,
            |ui| editor.body(ui, tr),
            |ui| {
                let keep = Button::new(tr.tr("server-keep")).kind(Kind::Primary);
                save = ui.add_enabled(whole, keep).clicked();
                let cancel = Button::new(tr.tr("dialog-cancel")).kind(Kind::Ghost);
                no = ui.add(cancel).clicked();
            },
        );
        if save {
            self.keep_server(ctx, editor);
        } else if !no && answer == DialogAnswer::Open {
            self.assistant.setup.editor = Some(editor);
        }
    }

    /// The secrets first: a server without them would fail at once.
    fn keep_server(&self, ctx: &egui::Context, editor: Editor) {
        let (server, values) = editor.done();
        let secrets = Arc::clone(&self.assistant.secrets);
        self.runs.aside(ctx, move || {
            let mut kept = values.iter().filter(|v| !v.1.is_empty());
            let done = kept.try_for_each(|(id, value)| secrets.set(id, value));
            News::Setup(SetupNews::Kept(Box::new(server), done))
        });
    }

    fn delete_server_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.assistant.setup.delete.clone() else {
            return;
        };
        let found = self.settings.servers.iter().find(|s| s.id == id).cloned();
        let Some(server) = found else {
            self.assistant.setup.delete = None;
            return;
        };
        let tr = &self.tr;
        let (mut yes, mut no) = (false, false);
        let answer = controls::dialog(
            ctx,
            "delete-server",
            &tr.tr("server-delete"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.label(tr.tr_args("server-delete-text", &[("name", &server.name)]));
            },
            |ui| {
                let delete = Button::new(tr.tr("ai-remove")).kind(Kind::Danger);
                yes = ui.add(delete).clicked();
                no = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if yes {
            self.settings.servers.retain(|s| s.id != id);
            let (servers, secrets) = (
                Arc::clone(&self.assistant.servers),
                Arc::clone(&self.assistant.secrets),
            );
            // Its program may take a moment to end.
            std::thread::spawn(move || {
                servers.drop_one(&server.id);
                let names = server.env.iter().map(|n| Some(n.as_str()));
                for name in names.chain([None]) {
                    let _ = secrets.delete(&secret(&server, name));
                }
            });
        }
        if yes || no || answer == DialogAnswer::Dismissed {
            self.assistant.setup.delete = None;
        }
    }

    pub(crate) fn take_setup(&mut self, ctx: &egui::Context, news: SetupNews) {
        let keyring = |tr: &Localizer, e: &SecretError| {
            let (what, next) = e.message_keys();
            format!("{} {}", tr.tr(what), tr.tr(next))
        };
        let setup = &mut self.assistant.setup;
        match news {
            SetupNews::Key(host, Ok(there)) => {
                // A slow answer must not hide a key that was kept meanwhile.
                if let Some(key) = setup.has_key.as_mut().filter(|k| k.0 == host) {
                    key.1.get_or_insert(there);
                }
            }
            SetupNews::KeyKept(host, Ok(there)) => {
                if let Some(key) = setup.has_key.as_mut().filter(|k| k.0 == host) {
                    key.1 = Some(there);
                }
            }
            SetupNews::Key(_, Err(e)) | SetupNews::KeyKept(_, Err(e)) => {
                let text = keyring(&self.tr, &e);
                self.say(Level::Error, text);
            }
            SetupNews::Models(url, found) => {
                let Some(models) = setup.models.as_mut().filter(|m| m.0 == url) else {
                    return;
                };
                let chat = &mut self.settings.chat;
                if let Ok(names) = &found
                    && chat.url == url
                    && chat.model.is_empty()
                    && let Some(first) = names.first()
                {
                    chat.model.clone_from(first);
                }
                models.1 = Some(found);
            }
            SetupNews::Joined(id, done) => {
                setup.joining.remove(&id);
                if let Err(e) = done {
                    setup.failed.insert(id, e);
                }
            }
            SetupNews::Kept(_, Err(e)) => {
                let text = keyring(&self.tr, &e);
                self.say(Level::Error, text);
            }
            SetupNews::Kept(server, Ok(())) => {
                let server = *server;
                let mut all = self.settings.servers.iter_mut();
                match all.find(|s| s.id == server.id) {
                    Some(old) => old.clone_from(&server),
                    None => self.settings.servers.push(server.clone()),
                }
                // Its secrets may be new, so it begins anew.
                let servers = Arc::clone(&self.assistant.servers);
                let id = server.id.clone();
                std::thread::spawn(move || servers.drop_one(&id));
                if server.on {
                    self.join_server(ctx, server);
                }
            }
        }
    }
}

impl Editor {
    fn body(&mut self, ui: &mut Ui, tr: &Localizer) {
        let server = &mut self.server;
        field(
            ui,
            &tr.tr("server-name"),
            &mut server.name,
            "Blender",
            false,
        );
        row(ui, |ui| {
            for (by_address, name) in [
                (false, tr.tr("server-program")),
                (true, tr.tr("server-address")),
            ] {
                if choice(ui, &name, self.by_address == by_address) {
                    self.by_address = by_address;
                }
            }
        });
        if self.by_address {
            let hint = "https://example.com/mcp";
            field(ui, &tr.tr("chat-address"), &mut server.url, hint, false);
            let kept = tr.tr("secret-leave");
            let quiet = if self.is_new { "" } else { kept.as_str() };
            field(ui, &tr.tr("server-key"), &mut self.key, quiet, true);
            return;
        }
        field(
            ui,
            &tr.tr("server-command"),
            &mut server.command,
            "npx",
            false,
        );
        let label = tr.tr("server-args");
        controls::hint(ui, &label);
        let args = egui::TextEdit::multiline(&mut self.args)
            .desired_rows(3)
            .margin(egui::vec2(10.0, 7.0))
            .desired_width(f32::INFINITY);
        let args = ui.add(args);
        named(ui, &args, &label);
        controls::hint(ui, &tr.tr("server-env"));
        let mut gone = None;
        let (name_label, value_label) = (tr.tr("server-env-name"), tr.tr("server-env-value"));
        for (i, (name, value)) in self.env.iter_mut().enumerate() {
            row(ui, |ui| {
                let r = ui.add(brief(name, &name_label, false));
                named(ui, &r, &name_label);
                let quiet = if server.env.contains(name) {
                    tr.tr("secret-leave")
                } else {
                    value_label.clone()
                };
                let r = ui.add(brief(value, &quiet, true));
                named(ui, &r, &value_label);
                let label = tr.tr_args("server-env-remove", &[("name", name)]);
                if controls::icon_button(ui, Icon::CLOSE, &label, false).clicked() {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            self.env.remove(i);
        }
        let add = Button::new(tr.tr("server-env-add")).icon(Icon::PLUS);
        if ui.add(add).clicked() {
            self.env.push(Default::default());
        }
        controls::hint(ui, &tr.tr("server-program-hint"));
    }

    /// The server, and the secrets that go into the keyring.
    fn done(self) -> (Server, Vec<(SecretId, String)>) {
        let mut server = self.server;
        server.name = server.name.trim().to_owned();
        let mut values = Vec::new();
        if self.by_address {
            server.command.clear();
            server.args.clear();
            server.env.clear();
            server.url = server.url.trim().to_owned();
            values.push((secret(&server, None), self.key.trim().to_owned()));
        } else {
            server.url.clear();
            let args = self.args.lines().map(str::trim).filter(|a| !a.is_empty());
            server.args = args.map(str::to_owned).collect();
            let env = self.env.into_iter().map(|(n, v)| (n.trim().to_owned(), v));
            let env: Vec<_> = env
                .filter(|(n, _)| !n.is_empty() && !n.contains('='))
                .collect();
            server.env = env.iter().map(|e| e.0.clone()).collect();
            values.extend(env.into_iter().map(|(n, v)| (secret(&server, Some(&n)), v)));
        }
        (server, values)
    }
}
