// SPDX-License-Identifier: Apache-2.0

//! The live link with Blender in the window: models and materials that come
//! in, and the dialog that turns the link on.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use peltit_graph::{Channel, ImageKind};
use peltit_live::{Link, Material, Model, Place, Refusal, Ticket};
use peltit_material::{Bytes, Draft};
use peltit_project::{Slot, Source};
use peltit_settings::Paths;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::asset::{Ask, slot_key};
use crate::journal::Level;
use crate::runs::News;

macro_rules! part {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../../../blender/peltit_link/", $name)),
        )
    };
}

/// The add-on, as Blender installs it.
const ADDON: [(&str, &str); 7] = [
    part!("blender_manifest.toml"),
    part!("__init__.py"),
    part!("client.py"),
    part!("glb.py"),
    part!("maps.py"),
    part!("words.py"),
    part!("LICENSE"),
];
pub const ADDON_FILE: &str = "peltit_link.zip";

/// What the button on the asset page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Off,
    Waits,
    Joined,
}

impl State {
    pub fn text_key(self) -> &'static str {
        match self {
            State::Off => "link-off",
            State::Waits => "link-waits",
            State::Joined => "link-joined",
        }
    }
}

pub enum Told {
    Link(peltit_live::Event),
    /// The file of a model is on the disk, or is not.
    Written(Box<Written>),
    /// A material is ready for the library.
    Draft(Box<(Result<Draft, Refusal>, Ticket)>),
}

pub struct Written {
    era: u64,
    slot: Slot,
    path: PathBuf,
    name: String,
    ticket: Ticket,
    result: Result<(), String>,
}

/// A model that is being read.
struct Pending {
    job: u64,
    slot: Slot,
    name: String,
    ticket: Ticket,
    /// The maps that were there are to be baked again, as a draft or not.
    rebake: Option<bool>,
}

#[derive(Default)]
pub struct Blender {
    server: Option<Link>,
    /// Where programs find it; the usual place if None.
    pub card: Option<PathBuf>,
    guests: BTreeMap<u64, String>,
    /// Which file each place was sent, in the project that is open now.
    fed: HashMap<Slot, PathBuf>,
    era: u64,
    /// The folder of what comes in while the project has no file.
    loose: Option<PathBuf>,
    pending: Vec<Pending>,
    /// What came last: its name, its place and the time.
    last: Option<(String, Slot, String)>,
    pub open: bool,
}

fn slot_of(place: Place) -> Slot {
    match place {
        Place::High => Slot::High,
        Place::Low => Slot::Low,
        Place::Cage => Slot::Cage,
        Place::Decals => Slot::Decals,
    }
}

/// A name that every system takes for a file.
fn safe_name(name: &str) -> String {
    let good = |c: char| {
        if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
            c
        } else {
            '_'
        }
    };
    let name: String = name.chars().take(60).map(good).collect();
    let name = name.trim();
    if name.is_empty() {
        "model".to_owned()
    } else {
        name.to_owned()
    }
}

/// The name of the file of a model; its end tells the place, as elsewhere.
fn model_name(name: &str, slot: Slot) -> String {
    let end = match slot {
        Slot::High => "high",
        Slot::Low => "low",
        Slot::Cage => "cage",
        Slot::Decals => "decals",
    };
    format!("{}_{end}.glb", safe_name(name))
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("new");
    let done = std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    done
}

/// The maps of Blender as a material for the library.
fn draft(material: Material) -> Result<Draft, Refusal> {
    use peltit_live::Channel as From;
    let mut draft = Draft::new(&material.name);
    for (from, bytes) in material.maps {
        let (channel, kind, end) = match from {
            From::BaseColor => (Channel::BaseColor, ImageKind::Color, "BaseColor"),
            From::Metallic => (Channel::Metallic, ImageKind::Grey, "Metallic"),
            From::Roughness => (Channel::Roughness, ImageKind::Grey, "Roughness"),
            From::Normal => (Channel::Normal, ImageKind::NormalGl, "Normal"),
            From::Emissive => (Channel::Emissive, ImageKind::Color, "Emissive"),
        };
        peltit_texture::Image::parse(&bytes, false).map_err(|_| Refusal::Damaged)?;
        let stem = format!("{}_{end}", safe_name(&material.name));
        let path = draft.file(&stem, "png", Bytes::Here(bytes));
        draft.channel(channel, path, kind, false);
    }
    Ok(draft)
}

pub(crate) fn addon() -> std::io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in ADDON {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

impl PeltItApp {
    /// The folder for files that belong to the project: beside it, or among
    /// the data of the program while it has no file.
    pub(crate) fn project_files(&mut self) -> Option<PathBuf> {
        if let Some(file) = &self.asset.file
            && !peltit_work::files::is_network(file)
        {
            let name = format!("{}_files", file.file_stem()?.to_string_lossy());
            return Some(file.with_file_name(name));
        }
        if self.link.loose.is_none() {
            let root = self.paths.as_ref()?.received_dir();
            let now = jiff::ZonedDateTime::now()
                .strftime("%Y-%m-%d %H-%M-%S")
                .to_string();
            // Two windows may ask in the same second.
            let mut names = (0..).map(|i| {
                if i == 0 {
                    now.clone()
                } else {
                    format!("{now} {i}")
                }
            });
            self.link.loose = names.find_map(|n| {
                let folder = root.join(n);
                (!folder.exists()).then_some(folder)
            });
        }
        self.link.loose.clone()
    }

    /// Runs in every frame: turns the link on and off as the settings say.
    pub(crate) fn tend_link(&mut self, ctx: &egui::Context) {
        // During a tour the project of the user is put aside, with its jobs.
        if self.stash.is_none() {
            if self.link.era != self.asset.era {
                self.link.era = self.asset.era;
                self.link.fed.clear();
                self.link.loose = None;
            }
            // A job that is gone was cancelled with its project.
            let jobs = &self.asset.jobs;
            self.link
                .pending
                .retain(|p| jobs.iter().any(|j| j.number() == p.job));
        }
        if self.settings.link.on && self.link.server.is_none() {
            let (send, wake) = (self.runs.news.0.clone(), ctx.clone());
            let tell = move |event| {
                let _ = send.send(News::Link(Told::Link(event)));
                wake.request_repaint();
            };
            let card = self.link.card.clone().or_else(Paths::link_file);
            let started = card.map(|c| Link::start(c, tell));
            match started {
                Some(Ok(server)) => self.link.server = Some(server),
                failed => {
                    self.settings.link.on = false;
                    let reason = failed.and_then(Result::err);
                    let reason = reason.map(|e| e.to_string()).unwrap_or_default();
                    let text = self.tr.tr_args("link-failed", &[("reason", &reason)]);
                    self.say(Level::Error, text);
                }
            }
        } else if !self.settings.link.on && self.link.server.is_some() {
            self.link.server = None;
            self.link.guests.clear();
        }
        self.asset.link = match (&self.link.server, self.link.guests.is_empty()) {
            (None, _) => State::Off,
            (Some(_), true) => State::Waits,
            (Some(_), false) => State::Joined,
        };
        if std::mem::take(&mut self.asset.to_link) {
            self.link.open = true;
        }
    }

    pub(crate) fn link_told(&mut self, ctx: &egui::Context, told: Told) {
        use peltit_live::Event;
        match told {
            Told::Link(Event::Joined { guest, program }) => {
                // One that came in while the link was turned off.
                if self.link.server.is_some() {
                    let text = self.tr.tr_args("link-came", &[("name", &program)]);
                    self.say(Level::Info, text);
                    self.link.guests.insert(guest, program);
                }
            }
            Told::Link(Event::Left { guest }) => {
                self.link.guests.remove(&guest);
            }
            Told::Link(Event::Model(model, ticket)) => self.take_model(ctx, model, ticket),
            Told::Link(Event::Material(material, ticket)) => {
                self.runs.aside(ctx, move || {
                    let work = std::panic::AssertUnwindSafe(|| draft(material));
                    let made = std::panic::catch_unwind(work);
                    let made = made.unwrap_or(Err(Refusal::Internal));
                    News::Link(Told::Draft(Box::new((made, ticket))))
                });
            }
            Told::Draft(made) => {
                let (made, ticket) = *made;
                ticket.answer(made.map(|draft| {
                    self.layouts.open(crate::layout::Panel::Materials);
                    self.shelf.add(ctx, vec![draft], None);
                }));
            }
            Told::Written(written) => self.model_written(ctx, *written),
        }
    }

    fn take_model(&mut self, ctx: &egui::Context, model: Model, ticket: Ticket) {
        if self.tour.is_some() || self.stash.is_some() {
            ticket.answer(Err(Refusal::Busy));
            return;
        }
        let slot = slot_of(model.place);
        let now = self.asset.history.now().source(slot).map(|s| s.path);
        // An update goes only where its model still is: another project may
        // be open, or the user may have put another model there.
        let fed = self.link.fed.get(&slot).filter(|f| now.as_ref() == Some(f));
        let path = if model.live {
            let Some(path) = fed else {
                ticket.answer(Err(Refusal::NotLinked));
                return;
            };
            path.clone()
        } else {
            let Some(folder) = self.project_files() else {
                ticket.answer(Err(Refusal::Disk));
                return;
            };
            folder.join(model_name(&model.name, slot))
        };
        let era = self.asset.era;
        self.runs.aside(ctx, move || {
            let result = write(&path, &model.bytes);
            let result = result.map_err(|e| format!("{}: {e}", path.display()));
            News::Link(Told::Written(Box::new(Written {
                era,
                slot,
                path,
                name: model.name,
                ticket,
                result,
            })))
        });
    }

    fn model_written(&mut self, ctx: &egui::Context, written: Written) {
        let Written {
            era,
            slot,
            path,
            name,
            ticket,
            result,
        } = written;
        if self.stash.is_some() {
            ticket.answer(Err(Refusal::Busy));
            return;
        }
        if era != self.asset.era {
            ticket.answer(Err(Refusal::NotLinked));
            return;
        }
        if let Err(reason) = result {
            let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
            self.say(Level::Error, text);
            ticket.answer(Err(Refusal::Disk));
            return;
        }
        let old = self.asset.history.now().source(slot);
        let rebake = self.asset.had_maps().filter(|_| self.settings.link.rebake);
        let job = if old.as_ref().is_some_and(|o| o.path == path) {
            self.asset.reread(ctx, &path, slot)
        } else {
            // What was set for the model that it replaces is still wanted.
            let fed = self.link.fed.get(&slot);
            let same = old.filter(|o| fed == Some(&o.path) && o.reduce.is_none());
            let source = match same {
                Some(old) => Source {
                    path: path.clone(),
                    ..old
                },
                None => Source {
                    path: path.clone(),
                    more: Vec::new(),
                    frame: None,
                    repair: None,
                    reduce: None,
                },
            };
            Some(self.asset.read_new(ctx, source, slot))
        };
        self.link.fed.insert(slot, path);
        if let Some(job) = job {
            self.link.pending.push(Pending {
                job,
                slot,
                name,
                ticket,
                rebake,
            });
        }
    }

    /// A model was read; `good` if it could be.
    pub(crate) fn link_read(&mut self, job: u64, good: bool) {
        let Some(at) = self.link.pending.iter().position(|p| p.job == job) else {
            return;
        };
        let done = self.link.pending.remove(at);
        if good {
            let time = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
            self.link.last = Some((done.name, done.slot, time));
            if let Some(draft) = done.rebake {
                self.asset.bake_again(draft);
            }
            done.ticket.answer(Ok(()));
        } else {
            done.ticket.answer(Err(Refusal::Damaged));
        }
    }

    pub(crate) fn save_addon(&mut self, file: PathBuf) {
        let done = addon().and_then(|bytes| write(&file, &bytes));
        match done {
            Ok(()) => {
                if let Some(folder) = file.parent() {
                    peltit_system::open_path(folder);
                }
            }
            Err(e) => {
                let reason = e.to_string();
                let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                self.say(Level::Error, text);
            }
        }
    }

    pub(crate) fn link_dialog(&mut self, ctx: &egui::Context) {
        if !self.link.open {
            return;
        }
        let (tr, link) = (&self.tr, &self.link);
        let mut how = self.settings.link;
        let (mut save, mut close) = (false, false);
        let state = self.asset.link;
        let answer = controls::dialog(
            ctx,
            "link",
            &tr.tr("link-title"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                controls::toggle(ui, &mut how.on, &tr.tr("link-on"));
                status(ui, link, state, tr);
                controls::toggle(ui, &mut how.rebake, &tr.tr("link-rebake"));
                ui.separator();
                ui.label(tr.tr("link-addon"));
                controls::hint(ui, &tr.tr("link-addon-steps"));
                let button = Button::new(tr.tr("link-addon-save")).icon(Icon::DOWNLOAD);
                save = ui.add(button).clicked();
                controls::hint(ui, &tr.tr("link-private"));
            },
            |ui| {
                let button = Button::new(tr.tr("dialog-close")).kind(Kind::Primary);
                close = ui.add(button).clicked();
            },
        );
        self.settings.link = how;
        if save {
            self.asset.ask = Some(Ask::AddonAs);
        }
        self.link.open = answer == DialogAnswer::Open && !close;
    }
}

fn status(ui: &mut Ui, link: &Blender, state: State, tr: &peltit_i18n::Localizer) {
    let p = controls::palette(ui);
    let tone = match state {
        State::Off => p.text_muted,
        State::Waits => p.warning,
        State::Joined => p.success,
    };
    ui.horizontal(|ui| {
        controls::badge(ui, &tr.tr(state.text_key()), tone);
        let names: Vec<&str> = link.guests.values().map(String::as_str).collect();
        let text = match state {
            State::Joined => names.join(", "),
            State::Waits => tr.tr("link-waits-hint"),
            State::Off => String::new(),
        };
        controls::hint(ui, &text);
    });
    if let Some((name, slot, time)) = &link.last {
        let slot = tr.tr(slot_key(*slot));
        let args = [
            ("name", name.as_str()),
            ("slot", slot.as_str()),
            ("time", time.as_str()),
        ];
        controls::hint(ui, &tr.tr_args("link-last", &args));
    }
}

/// Opens the dialog, and shows how the link is.
pub fn button(ui: &mut Ui, asset: &mut crate::asset::Asset, tr: &peltit_i18n::Localizer) {
    let button = Button::new(tr.tr("link-name"))
        .icon(Icon::LINK)
        .kind(Kind::Ghost);
    let button = ui.add(button).on_hover_text(tr.tr("link-hint"));
    crate::tour::mark(&button, crate::tour::Target::Link);
    if button.clicked() {
        asset.to_link = true;
    }
    let p = controls::palette(ui);
    let tone = match asset.link {
        State::Off => return,
        State::Waits => p.warning,
        State::Joined => p.success,
    };
    controls::badge(ui, &tr.tr(asset.link.text_key()), tone);
}
