// SPDX-License-Identifier: Apache-2.0

//! Textures by a description: finds or starts ComfyUI, asks it for pictures
//! of the model and puts them on a layer of their own.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use eframe::egui::{self, Ui};
use glam::DVec3;
use peltit_ai::catalog;
use peltit_ai::comfy::{
    About, Comfy, Family, Fault, Models, Place, Running, families, free_port, places,
};
use peltit_ai::install::Store;
use peltit_i18n::Localizer;
use peltit_paint::{Body, Cast, Eye, Ink, Mark, Marks, Shot, Shots, What};
use peltit_project::{Slot, Worn};
use peltit_render::{Camera, Shading};
use peltit_settings::Comfy as How;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind, fold};
use peltit_work::describe::{By, From, Way, Wish, describe};

use crate::PeltItApp;
use crate::asset::{Ask, Asset};
use crate::journal::{Event, Level};
use crate::parameters::row;
use crate::runs::News;
use crate::tour::{self, Target};

/// Longer descriptions are not read by the networks anyway.
const LONGEST: usize = 600;

/// A ComfyUI that answers.
struct Found {
    comfy: Comfy,
    about: About,
    models: Models,
    /// It was started here and ends with this.
    running: Option<Box<Running>>,
}

pub enum Told {
    /// What was found, and what could be started.
    Looked(u64, Box<Result<Reached, Fault>>, Vec<(PathBuf, Place)>),
    Started(u64, Box<Result<Reached, Fault>>),
    Drawn(u64, Result<Vec<Shot>, Fault>),
    Doubts(Vec<Shot>, (f32, f32)),
}

pub struct Reached(Found);

#[derive(Default)]
enum Link {
    /// Nobody has looked yet.
    #[default]
    Unknown,
    Looking,
    Starting,
    Off(Option<Fault>),
    On(Box<Found>),
}

/// Pictures that are drawn just now.
struct Job {
    number: u64,
    cancelled: Arc<AtomicBool>,
    way: Arc<Mutex<Way>>,
    /// The middle and size of the model: another one does not take them.
    model: (DVec3, f64),
    name: String,
    /// The pictures that the new one joins.
    joins: Option<Vec<Shot>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Look,
    Start,
    /// Ends the one that was started here, or gives up starting it.
    Stop,
    /// From all sides, or from where the view stands.
    Draw {
        here: bool,
    },
    Cancel,
    ToAi,
}

#[derive(Default)]
pub struct Describe {
    /// The card is open.
    pub open: bool,
    pub words: String,
    unwanted: String,
    /// The same number gives the same pictures.
    seed: u64,
    keep_seed: bool,
    /// A picture from here covers what is there.
    anew: bool,
    link: Link,
    places: Vec<(PathBuf, Place)>,
    /// Of the search or start that is under way; news of older ones is late.
    number: u64,
    /// Gives up the start that is under way.
    given_up: Arc<AtomicBool>,
    job: Option<Job>,
    failed: Option<Fault>,
    /// How well the pictures of a layer fit.
    doubts: Option<(Vec<Shot>, (f32, f32))>,
    weighing: bool,
    how: How,
    changed: bool,
    pub act: Option<Act>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub fn comfy_fault(fault: &Fault, tr: &Localizer) -> String {
    match fault {
        Fault::Silent => tr.tr("comfy-fault-silent"),
        Fault::BadAddress => tr.tr("chat-fault-address"),
        Fault::Outside(host) => tr.tr_args("comfy-fault-outside", &[("host", host)]),
        Fault::Stranger => tr.tr("comfy-fault-stranger"),
        Fault::Status(code, text) => {
            let code = code.to_string();
            tr.tr_args("comfy-fault-status", &[("code", &code), ("reason", text)])
        }
        Fault::Step(step, text) => {
            tr.tr_args("comfy-fault-step", &[("step", step), ("reason", text)])
        }
        Fault::Memory => tr.tr("comfy-fault-memory"),
        Fault::Network(reason) => tr.tr_args("chat-fault-network", &[("reason", reason)]),
        Fault::BadAnswer(reason) => tr.tr_args("comfy-fault-answer", &[("reason", reason)]),
        Fault::Start(reason) => tr.tr_args("comfy-fault-start", &[("reason", reason)]),
        Fault::Cancelled => tr.tr("bake-error-cancelled"),
    }
}

fn error(ui: &mut Ui, fault: &Fault, tr: &Localizer) {
    let tone = controls::palette(ui).danger;
    let text = egui::RichText::new(comfy_fault(fault, tr)).size(13.0);
    ui.add(egui::Label::new(text.color(tone)).wrap().selectable(true));
}

/// The camera of the view as one that takes a square picture.
fn eye_of(camera: &Camera) -> Eye {
    let (_, up) = camera.right_up();
    Eye {
        at: camera.eye().as_vec3(),
        along: -camera.back().as_vec3(),
        up: up.as_vec3(),
        half: (camera.view_height() / 2.0 / camera.distance) as f32,
    }
}

/// The pictures of a layer: they are its first mark.
fn shots_of(layer: &Worn) -> Option<&Vec<Shot>> {
    match &layer.look.marks.0.first()?.what {
        What::Shots(shots) => Some(&shots.list),
        _ => None,
    }
}

fn mark(list: Vec<Shot>) -> Mark {
    Mark {
        what: What::Shots(Shots {
            list,
            fill: true,
            doubt: false,
        }),
        erase: false,
        ink: Ink::default(),
        seed: 0,
    }
}

fn percent(share: f32) -> String {
    let value = share * 100.0;
    if value > 0.0 && value < 1.0 {
        "<1".to_owned()
    } else {
        format!("{value:.0}")
    }
}

/// A field of several lines with its name above.
fn lines(ui: &mut Ui, text: &mut String, name: &str, hint: &str, rows: usize) {
    controls::hint(ui, name);
    let edit = egui::TextEdit::multiline(text)
        .hint_text(hint)
        .char_limit(LONGEST)
        .margin(egui::vec2(10.0, 7.0))
        .desired_rows(rows)
        .desired_width(f32::INFINITY);
    let edit = ui.add(edit);
    ui.ctx()
        .accesskit_node_builder(edit.id, |n| n.set_label(name));
}

impl Describe {
    pub fn new() -> Self {
        Self {
            // Tests must not find what is on the computer they run on.
            link: if cfg!(test) {
                Link::Off(None)
            } else {
                Link::Unknown
            },
            ..Self::default()
        }
    }

    /// Looks anew for ComfyUI when it is needed next.
    pub fn forget(&mut self) {
        // One that was started here goes on.
        if !matches!(&self.link, Link::On(f) if f.running.is_some()) {
            self.link = Link::Unknown;
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    #[cfg(test)]
    pub fn is_settled(&self) -> bool {
        self.job.is_none()
            && !self.weighing
            && !matches!(self.link, Link::Unknown | Link::Looking | Link::Starting)
    }

    /// Whether the ComfyUI that answers has the file of an item.
    pub fn has(&self, item: &catalog::Item) -> bool {
        let Link::On(found) = &self.link else {
            return false;
        };
        let all = found.models.checkpoints.iter();
        let mut all = all.chain(&found.models.controls);
        all.any(|n| n.rsplit(['/', '\\']).next() == Some(item.main))
    }

    /// Whether one can be started without a download.
    pub fn has_place(&self) -> bool {
        !self.places.is_empty() || matches!(self.link, Link::On(_))
    }

    /// The model that draws, and its kind.
    fn chosen(&self, models: &Models) -> Option<(Family, String)> {
        let own = &self.how.checkpoint;
        if models.checkpoints.contains(own)
            && let Some(family) = Models::family(own).filter(|f| models.can_draw(*f))
        {
            return Some((family, own.clone()));
        }
        let family = *families(models).first()?;
        Some((family, (*models.of(family).first()?).to_owned()))
    }

    /// The state of ComfyUI, and what can be done about it.
    pub fn state(&mut self, ui: &mut Ui, tr: &Localizer) {
        let p = controls::palette(ui);
        let mut act = None;
        match &self.link {
            Link::Unknown | Link::Looking => {
                act = matches!(self.link, Link::Unknown).then_some(Act::Look);
                row(ui, |ui| {
                    ui.spinner();
                    controls::hint(ui, &tr.tr("comfy-looking"));
                });
            }
            Link::Starting => {
                row(ui, |ui| {
                    ui.spinner();
                    controls::hint(ui, &tr.tr("comfy-starting"));
                });
                if ui.add(Button::new(tr.tr("bake-stop"))).clicked() {
                    act = Some(Act::Stop);
                }
            }
            Link::Off(fault) => {
                match fault {
                    Some(fault) => error(ui, fault, tr),
                    None if self.places.is_empty() => {
                        controls::hint(ui, &tr.tr("comfy-none"));
                    }
                    None => {
                        controls::hint(ui, &tr.tr("comfy-off"));
                    }
                }
                row(ui, |ui| {
                    if let Some((home, _)) = self.places.first() {
                        let start = Button::new(tr.tr("comfy-start"))
                            .icon(Icon::PLAY)
                            .kind(Kind::Primary);
                        let start = ui.add(start).on_hover_text(home.display().to_string());
                        if start.clicked() {
                            act = Some(Act::Start);
                        }
                    }
                    if ui.add(Button::new(tr.tr("comfy-look"))).clicked() {
                        act = Some(Act::Look);
                    }
                });
            }
            Link::On(found) => {
                row(ui, |ui| {
                    let name = format!("ComfyUI {}", found.about.version);
                    controls::badge(ui, &name, p.success);
                    controls::hint(ui, &found.about.card);
                });
                if found.running.is_some() {
                    let free = self.job.is_none();
                    let stop = Button::new(tr.tr("comfy-stop")).icon(Icon::STOP);
                    if ui.add_enabled(free, stop).clicked() {
                        act = Some(Act::Stop);
                    }
                }
            }
        }
        self.act = act.or(self.act);
    }

    /// Where ComfyUI is, on the page of the networks.
    pub fn address(&mut self, ui: &mut Ui, ask: &mut Option<Ask>, tr: &Localizer) {
        let before = self.how.clone();
        fold(ui, &tr.tr("comfy-where"), |ui| {
            let name = tr.tr("comfy-address");
            controls::hint(ui, &name);
            let edit = egui::TextEdit::singleline(&mut self.how.url)
                .hint_text("http://127.0.0.1:8188")
                .margin(egui::vec2(10.0, 7.0))
                .desired_width(320.0);
            let edit = ui.add(edit);
            ui.ctx()
                .accesskit_node_builder(edit.id, |n| n.set_label(&*name));
            controls::hint(ui, &tr.tr("comfy-address-hint"));
            controls::toggle(ui, &mut self.how.outside, &tr.tr("comfy-outside"));
            controls::hint(ui, &tr.tr("comfy-outside-hint"));
            row(ui, |ui| {
                let folder = Button::new(tr.tr("comfy-folder")).icon(Icon::FOLDER);
                if ui.add(folder).clicked() {
                    *ask = Some(Ask::ComfyFolder);
                }
                if let Some(home) = self.how.home.clone() {
                    controls::hint(ui, &home.display().to_string());
                    let name = tr.tr("comfy-folder-drop");
                    if controls::icon_button(ui, Icon::CLOSE, &name, false).clicked() {
                        self.how.home = None;
                    }
                }
            });
        });
        if self.how != before {
            self.changed = true;
            if (&self.how.home, self.how.outside) != (&before.home, before.outside) {
                self.forget();
            }
        }
    }

    /// The card among those of the brush.
    pub fn show(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        asset.paint.frame = false;
        let title = tr.tr("describe-title");
        if !self.open {
            let open = Button::new(title).icon(Icon::WAND);
            let open = ui.add(open);
            tour::mark(&open, Target::Describe);
            if open.clicked() {
                self.open = true;
            }
            return;
        }
        let card = ui.scope(|ui| {
            controls::card(ui, &title, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if !matches!(self.link, Link::On(_)) {
                    controls::hint(ui, &tr.tr("describe-hint"));
                    self.state(ui, tr);
                    if matches!(self.link, Link::Off(_)) && !self.has_place() {
                        self.ai_button(ui, tr);
                    }
                } else {
                    self.form(ui, asset, tr);
                }
                self.fit(ui, asset, tr);
                let close = Button::new(tr.tr("describe-close")).kind(Kind::Ghost);
                if self.job.is_none() && ui.add(close).clicked() {
                    self.open = false;
                }
            });
        });
        tour::mark(&card.response, Target::Describe);
    }

    fn ai_button(&mut self, ui: &mut Ui, tr: &Localizer) {
        let to = Button::new(tr.tr("ai-open")).icon(Icon::MODEL);
        if ui.add(to).clicked() {
            self.act = Some(Act::ToAi);
        }
    }

    fn form(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let Link::On(found) = &self.link else {
            return;
        };
        let models = found.models.clone();
        let Some((_, chosen)) = self.chosen(&models) else {
            controls::hint(ui, &tr.tr("describe-no-models"));
            self.ai_button(ui, tr);
            return;
        };
        if let Some(job) = &self.job {
            let way = *job.way.lock().unwrap_or_else(PoisonError::into_inner);
            let accent = controls::palette(ui).accent;
            controls::hint(ui, &job.name);
            ui.add(
                egui::ProgressBar::new(way.share)
                    .desired_height(8.0)
                    .fill(accent),
            );
            let (at, of) = (way.picture.max(1).to_string(), way.of.max(1).to_string());
            row(ui, |ui| {
                let args = [("number", at.as_str()), ("count", of.as_str())];
                controls::hint(ui, &tr.tr_args("describe-progress", &args));
                if ui.add(Button::new(tr.tr("bake-stop"))).clicked() {
                    self.act = Some(Act::Cancel);
                }
            });
            return;
        }
        let name = tr.tr("describe-words");
        lines(
            ui,
            &mut self.words,
            &name,
            "rusty iron armor, worn edges",
            3,
        );
        controls::hint(ui, &tr.tr("describe-english"));
        let names = [tr.tr("describe-fast"), tr.tr("describe-fine")];
        if let Some(i) = controls::segments(ui, &names, usize::from(self.how.fine)) {
            self.how.fine = i == 1;
            self.changed = true;
        }
        fold(ui, &tr.tr("describe-more"), |ui| {
            let name = tr.tr("describe-unwanted");
            lines(ui, &mut self.unwanted, &name, "scratches, rivets", 2);
            controls::hint(ui, &tr.tr("describe-model"));
            let short = |n: &str| n.trim_end_matches(".safetensors").to_owned();
            let button = ui.add(Button::new(short(&chosen)).icon(Icon::DOWN));
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(280.0);
                for family in families(&models) {
                    controls::hint(ui, family.name());
                    for name in models.of(family) {
                        if controls::menu_item(ui, &short(name), name == chosen).clicked() {
                            name.clone_into(&mut self.how.checkpoint);
                            self.changed = true;
                        }
                    }
                }
            });
            controls::toggle(ui, &mut self.keep_seed, &tr.tr("describe-seed"));
        });
        if let Some(fault) = &self.failed {
            error(ui, fault, tr);
        }
        let ready = !self.words.trim().is_empty();
        let all = Button::new(tr.tr("describe-all"))
            .icon(Icon::WAND)
            .kind(Kind::Primary);
        let all = ui.add_enabled(ready, all);
        if all
            .on_disabled_hover_text(tr.tr("describe-needs"))
            .clicked()
        {
            self.act = Some(Act::Draw { here: false });
        }
        let layer = asset.worn().get(asset.dress.picked);
        let has = layer.and_then(shots_of).is_some_and(|s| !s.is_empty());
        let here = Button::new(tr.tr("describe-here")).icon(Icon::EYE);
        let here = ui.add_enabled(ready, here);
        asset.paint.frame = here.hovered();
        if here
            .on_hover_text(tr.tr("describe-here-hint"))
            .on_disabled_hover_text(tr.tr("describe-needs"))
            .clicked()
        {
            self.act = Some(Act::Draw { here: true });
        }
        if has {
            controls::toggle(ui, &mut self.anew, &tr.tr("describe-anew"));
        }
    }

    /// How well the pictures of the picked layer fit together.
    fn fit(&self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let layer = asset.worn().get(asset.dress.picked);
        let Some(shots) = layer.and_then(shots_of) else {
            asset.paint.doubt = false;
            return;
        };
        ui.separator();
        if let Some((_, (unseen, apart))) = self.doubts.as_ref().filter(|d| d.0 == *shots) {
            let (unseen, apart) = (percent(*unseen), percent(*apart));
            let args = [("apart", apart.as_str()), ("unseen", unseen.as_str())];
            controls::hint(ui, &tr.tr_args("describe-doubts", &args));
        }
        controls::toggle(ui, &mut asset.paint.doubt, &tr.tr("describe-doubt"));
        if asset.paint.doubt {
            controls::hint(ui, &tr.tr("describe-doubt-hint"));
        }
    }
}

/// The folders for downloads, by the kinds ComfyUI knows.
fn own_models(store: &Store) -> Vec<(&'static str, PathBuf)> {
    let all = store
        .roots()
        .into_iter()
        .flat_map(|root| ["checkpoints", "controlnet"].map(|kind| (kind, root.join(kind))));
    all.filter(|(_, folder)| folder.is_dir()).collect()
}

/// The folders of the programs that were downloaded here.
fn own_places(how: &How, store: &Store) -> Vec<PathBuf> {
    let shown = how.home.clone().into_iter();
    let own = catalog::COMFY.into_iter().filter(|id| store.has(id));
    let own = own.filter_map(catalog::find).map(|i| store.folder(i));
    shown.chain(own).collect()
}

fn reach(comfy: Comfy, about: About) -> Result<Reached, Fault> {
    let models = comfy.models(&|| true)?;
    Ok(Reached(Found {
        comfy,
        about,
        models,
        running: None,
    }))
}

fn look(how: &How) -> Result<Reached, Fault> {
    if how.url.trim().is_empty() {
        let (comfy, about) = Comfy::look_around().ok_or(Fault::Silent)?;
        return reach(comfy, about);
    }
    let comfy = Comfy::new(&how.url, how.outside)?;
    let about = comfy.about(&|| true)?;
    reach(comfy, about)
}

fn start(
    place: &Place,
    models: &[(&str, PathBuf)],
    folder: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<Reached, Fault> {
    let port = free_port().ok_or_else(|| Fault::Start("no free port".to_owned()))?;
    let mut running = Running::start(place, port, models, folder)?;
    let about = running.wait(go_on)?;
    let mut found = reach(running.comfy.clone(), about)?;
    found.0.running = Some(Box::new(running));
    Ok(found)
}

/// A panic in a thread becomes a fault.
fn guarded<T>(work: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    done.unwrap_or_else(|_| Err(Fault::BadAnswer("internal error".to_owned())))
}

impl PeltItApp {
    pub(crate) fn tend_describe(&mut self, ctx: &egui::Context) {
        let own = &mut self.describe;
        if std::mem::take(&mut own.changed) {
            self.settings.comfy = own.how.clone();
        } else if own.how != self.settings.comfy {
            own.how = self.settings.comfy.clone();
        }
        match own.act.take() {
            None => {}
            Some(Act::Look) => self.look_for_comfy(ctx),
            Some(Act::Start) => self.start_comfy(ctx),
            Some(Act::Stop) => self.stop_comfy(),
            Some(Act::Draw { here }) => self.start_drawing(ctx, here),
            Some(Act::Cancel) => {
                // It is over when its thread says so.
                if let Some(job) = &own.job {
                    job.cancelled.store(true, Ordering::Relaxed);
                }
            }
            Some(Act::ToAi) => self.asset.to_ai = true,
        }
        self.weigh_shots(ctx);
    }

    fn look_for_comfy(&mut self, ctx: &egui::Context) {
        let own = &mut self.describe;
        if own.job.is_some() {
            return;
        }
        own.number += 1;
        own.link = Link::Looking;
        let (number, how) = (own.number, own.how.clone());
        let homes = own_places(&how, &self.networks.ai.store);
        self.runs.aside(ctx, move || {
            let done = guarded(|| look(&how));
            News::Described(Told::Looked(number, Box::new(done), places(&homes)))
        });
    }

    fn start_comfy(&mut self, ctx: &egui::Context) {
        let own = &mut self.describe;
        let (Some((_, place)), true) = (own.places.first().cloned(), own.job.is_none()) else {
            return;
        };
        own.number += 1;
        own.link = Link::Starting;
        own.given_up = Arc::default();
        let (number, given_up) = (own.number, Arc::clone(&own.given_up));
        let ai = Arc::clone(&self.networks.ai);
        self.runs.aside(ctx, move || {
            // The card is wanted whole.
            ai.rest();
            let folder = ai.store.root().join("comfyui-run");
            let go_on = || !given_up.load(Ordering::Relaxed);
            let models = own_models(&ai.store);
            let done = guarded(|| start(&place, &models, &folder, &go_on));
            News::Described(Told::Started(number, Box::new(done)))
        });
    }

    /// Ends the ComfyUI that was started here.
    pub(crate) fn stop_comfy(&mut self) {
        let own = &mut self.describe;
        own.given_up.store(true, Ordering::Relaxed);
        if matches!(&own.link, Link::On(f) if f.running.is_some()) {
            own.job = None;
            own.link = Link::Off(None);
        }
    }

    fn start_drawing(&mut self, ctx: &egui::Context, here: bool) {
        let own = &mut self.describe;
        let (Link::On(found), None) = (&own.link, &own.job) else {
            return;
        };
        let (Some((family, checkpoint)), Some(low)) =
            (own.chosen(&found.models), self.asset.model(Slot::Low))
        else {
            return;
        };
        if !own.keep_seed || own.seed == 0 {
            let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
            own.seed = u64::from(now.subsec_nanos()) + 1;
        }
        let wish = Wish {
            words: own.words.trim().to_owned(),
            unwanted: own.unwanted.trim().to_owned(),
            family,
            checkpoint,
            fine: own.how.fine,
            seed: own.seed,
        };
        let layer = self.asset.worn().get(self.asset.dress.picked);
        let before = layer.and_then(shots_of).filter(|_| here).cloned();
        let from = if here {
            From::Here {
                eye: eye_of(&self.asset.view.camera),
                anew: own.anew && before.is_some(),
            }
        } else {
            From::All
        };
        let job = Job {
            number: own.number,
            cancelled: Arc::default(),
            way: Arc::default(),
            model: low.surface.sphere(),
            name: wish.words.clone(),
            joins: before.clone(),
        };
        let (cancelled, way) = (Arc::clone(&job.cancelled), Arc::clone(&job.way));
        own.failed = None;
        own.job = Some(job);
        let (number, comfy, models) = (own.number, found.comfy.clone(), found.models.clone());
        let (scene, body, wake) = (Arc::clone(&low.scene), self.asset.body(), ctx.clone());
        self.runs.aside(ctx, move || {
            let go_on = || !cancelled.load(Ordering::Relaxed);
            let heard = |w: Way| {
                *way.lock().unwrap_or_else(PoisonError::into_inner) = w;
                wake.request_repaint();
            };
            let done = guarded(|| {
                let body = body.unwrap_or_else(|| Arc::new(Body::new(&scene)));
                let by = By {
                    comfy: &comfy,
                    go_on: &go_on,
                };
                let before = before.unwrap_or_default();
                describe(&by, &models, &body, &wish, from, &before, &heard)
            });
            News::Described(Told::Drawn(number, done))
        });
    }

    /// Finds out how well the pictures of the picked layer fit.
    fn weigh_shots(&mut self, ctx: &egui::Context) {
        let own = &mut self.describe;
        if !own.open || own.weighing || !self.asset.paint.on {
            return;
        }
        let layer = self.asset.worn().get(self.asset.dress.picked);
        let Some(shots) = layer.and_then(shots_of) else {
            return;
        };
        if own.doubts.as_ref().is_some_and(|d| d.0 == *shots) {
            return;
        }
        let Some(body) = self.asset.body() else {
            return;
        };
        own.weighing = true;
        let shots = shots.clone();
        self.runs.aside(ctx, move || {
            let work = || Ok(Cast::new(&body, &shots, false).doubts(&body));
            let done = guarded(work).unwrap_or_default();
            News::Described(Told::Doubts(shots, done))
        });
    }

    pub(crate) fn describe_told(&mut self, ctx: &egui::Context, told: Told) {
        let own = &mut self.describe;
        match told {
            Told::Looked(number, done, places) if number == own.number => {
                own.places = places;
                own.link = match *done {
                    Ok(found) => Link::On(Box::new(found.0)),
                    // Nothing at the usual places is no fault.
                    Err(Fault::Silent) if own.how.url.trim().is_empty() => Link::Off(None),
                    Err(e) => Link::Off(Some(e)),
                };
            }
            Told::Started(number, done) if number == own.number => {
                own.link = match *done {
                    Ok(found) => Link::On(Box::new(found.0)),
                    Err(Fault::Cancelled) => Link::Off(None),
                    Err(e) => Link::Off(Some(e)),
                };
            }
            // What came too late ends with this.
            Told::Looked(..) | Told::Started(..) => {}
            Told::Doubts(shots, doubts) => {
                own.weighing = false;
                own.doubts = Some((shots, doubts));
            }
            Told::Drawn(number, done) => {
                let Some(job) = own.job.take_if(|j| j.number == number) else {
                    return;
                };
                match done {
                    Ok(shots) => self.take_shots(ctx, &job, shots),
                    Err(Fault::Cancelled) => {}
                    Err(e) => {
                        if e == Fault::Silent {
                            own.link = Link::Off(Some(e.clone()));
                        }
                        let reason = e.to_string();
                        own.failed = Some(e);
                        self.note(Event::DrawFailed { reason });
                    }
                }
            }
        }
    }

    fn take_shots(&mut self, ctx: &egui::Context, job: &Job, shots: Vec<Shot>) {
        if job.joins.as_ref().is_some_and(|b| *b == shots) {
            let text = self.tr.tr("describe-nothing");
            self.say(Level::Info, text);
            return;
        }
        let model = self.asset.model(Slot::Low).map(|m| m.surface.sphere());
        if model != Some(job.model) {
            let text = self.tr.tr("describe-other-model");
            self.say(Level::Error, text);
            return;
        }
        let asset = &mut self.asset;
        let same = |l: &Worn| job.joins.is_some() && shots_of(l) == job.joins.as_ref();
        let joined = asset.worn().iter().position(same);
        let mut at = asset.dress.picked;
        let full = joined.is_none() && asset.worn().len() >= Worn::MOST;
        if full {
            let text = self.tr.tr("describe-full");
            self.say(Level::Error, text);
            return;
        }
        asset.change_worn(|layers| match joined {
            Some(i) => {
                let marks = &layers[i].look.marks;
                layers[i].look.marks = marks.changed(0, Some(mark(shots)));
                at = i;
            }
            None => {
                let name: String = job.name.chars().take(40).collect();
                let mut layer = Worn::painted(name, None);
                layer.look.marks = Marks::default().with(mark(shots));
                at = (at + 1).min(layers.len());
                layers.insert(at, layer);
            }
        });
        asset.dress.picked = at;
        asset.view.shading = Shading::Material;
        let name = job.name.clone();
        self.note(Event::Drawn { name });
        let text = self.tr.tr("describe-done");
        self.say(Level::Info, text);
        ctx.request_repaint();
    }
}
