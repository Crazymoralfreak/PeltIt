// SPDX-License-Identifier: Apache-2.0

//! The dialog «Show»: a turning picture of the asset, and files made of it
//! for a portfolio. A thread of its own draws both with the same code.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui::{self, Sense, TextureHandle, Ui, Vec2};
use glam::dvec2;
use peltit_i18n::Localizer;
use peltit_project::{Slot, Worn};
use peltit_render::{Place, Skin, StandardView, Surface};
use peltit_show::{Error, Picture, Shot, Show, ShowBack, ShowDress, ShowFile, ShowWhat, Stage};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::asset::{Ask, file_name};
use crate::bake::own_file;
use crate::dress::{Fault, fault_text};
use crate::journal::Level;
use crate::parameters::{choice, row};
use crate::runs::News;
use crate::tour::{self, Target};
use crate::uv_card::number;

const WIDTH: f32 = 860.0;
/// The side of the picture in the dialog, in points.
const PREVIEW: f32 = 380.0;

/// What the thread of the dialog is asked for.
enum Work {
    Dress(Arc<Surface>, Box<Skin>),
    /// The model, how far it has turned, and how fine.
    Look(Shot, f64, u32),
    Record(Shot, PathBuf),
}

/// The model with the tangents of its maps, and the maps.
type Dressed = (Arc<Surface>, Box<Skin>);

pub enum Told {
    /// Whether films can be written here.
    Films(bool),
    Dressed(Result<Dressed, (Fault, Vec<Worn>)>),
    /// The model in its materials is on the card.
    Ready,
    Picture(Picture),
    Share(f32),
    Written(Result<Vec<PathBuf>, Error>),
    Failed(Error),
}

pub struct Showing {
    number: u64,
    /// The name of the asset, for the files.
    name: String,
    shot: Shot,
    work: Sender<Work>,
    /// Waited for at the end, so no half of a file is left.
    thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    films: bool,
    /// The materials are on their way: the picture is clay until then.
    dressing: bool,
    dressed: bool,
    failed: Option<String>,
    picture: Option<TextureHandle>,
    asked: Option<(Shot, f64, u32, bool)>,
    waits: bool,
    plays: bool,
    way: f64,
    share: Option<f32>,
    written: Vec<PathBuf>,
}

impl Drop for Showing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.work = channel().0;
        if self.share.is_some()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

/// Draws and writes until the dialog is gone.
fn run(
    (device, queue): (eframe::wgpu::Device, eframe::wgpu::Queue),
    first: &Surface,
    work: &Receiver<Work>,
    stop: &AtomicBool,
    tell: &dyn Fn(Told),
) {
    tell(Told::Films(peltit_show::can_film()));
    let make = |surface: &Surface, skin: Option<&Skin>| {
        Stage::new(device.clone(), queue.clone(), surface, skin)
    };
    let mut stage = match make(first, None) {
        Ok(stage) => stage,
        Err(e) => return tell(Told::Failed(e)),
    };
    while let Ok(work) = work.recv() {
        match work {
            Work::Dress(surface, skin) => match make(&surface, Some(&skin)) {
                Ok(dressed) => {
                    stage = dressed;
                    tell(Told::Ready);
                }
                Err(e) => tell(Told::Failed(e)),
            },
            Work::Look(shot, way, fine) => tell(match stage.look(&shot, way, fine) {
                Ok(picture) => Told::Picture(picture),
                Err(e) => Told::Failed(e),
            }),
            Work::Record(shot, to) => {
                let share = |x| tell(Told::Share(x));
                let go_on = || !stop.load(Ordering::Relaxed);
                let done = peltit_show::record(&mut stage, &shot, &to, &share, &go_on);
                tell(Told::Written(done));
            }
        }
    }
}

fn error_text(e: &Error, tr: &Localizer) -> String {
    match e {
        Error::TooLarge => tr.tr("show-error-large"),
        Error::NoFilm => tr.tr("show-no-films"),
        Error::Stopped => tr.tr("show-stopped"),
        Error::Card(reason) | Error::Film(reason) => {
            tr.tr_args("show-error", &[("reason", reason)])
        }
        Error::File(reason) => tr.tr_args("show-error", &[("reason", &reason.to_string())]),
    }
}

fn side_key(view: StandardView) -> &'static str {
    crate::view3d::view_key(view)
}

impl Showing {
    /// Settings the file can hold, as they are drawn.
    fn sound(&self, how: Show) -> Shot {
        let mut shot = Shot { how, ..self.shot }.sound();
        if !self.dressed && shot.how.dress == ShowDress::Material {
            shot.how.dress = ShowDress::Clay;
        }
        shot
    }

    fn preview(&mut self, ui: &mut Ui, how: Show, tr: &Localizer) {
        let (rect, held) = ui.allocate_exact_size(Vec2::splat(PREVIEW), Sense::click_and_drag());
        let p = controls::palette(ui);
        ui.painter()
            .rect_filled(rect, peltit_ui_kit::RADIUS, p.surface_sunken);
        let name = tr.tr("show-preview");
        held.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, &name));
        if held.dragged() {
            let by = held.drag_delta();
            self.shot
                .camera
                .orbit(dvec2(f64::from(by.x), f64::from(by.y)));
        }
        if held.hovered() {
            let icon = if held.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            ui.set_cursor_icon(icon);
        }
        let turns = how.what == ShowWhat::Turn;
        if turns && self.plays && self.share.is_none() {
            let time = f64::from(ui.input(|i| i.stable_dt.min(0.1)));
            self.way = (self.way + time / f64::from(how.seconds.max(1))).fract();
            ui.ctx().request_repaint_after(Duration::from_millis(
                1000 / u64::from(how.rate.clamp(10, 60)),
            ));
        }
        let mut shot = self.sound(how);
        let real = Vec2::new(shot.how.width as f32, shot.how.height as f32);
        let shown = real * (PREVIEW / real.max_elem());
        let pixels = shown * ui.pixels_per_point();
        shot.how.width = (pixels.x.round() as u32).max(8);
        shot.how.height = (pixels.y.round() as u32).max(8);
        if how.what == ShowWhat::Sides
            && let Some(view) = StandardView::ALL.get(self.side())
        {
            shot.camera.set_view(*view);
        }
        let way = if turns { self.way } else { 0.0 };
        let calm = !(turns && self.plays || held.dragged());
        let ask = (shot, way, if calm { 2 } else { 1 }, self.dressed);
        if !self.waits && self.share.is_none() && self.asked != Some(ask) {
            self.waits = self.work.send(Work::Look(ask.0, ask.1, ask.2)).is_ok();
            self.asked = Some(ask);
        }
        let at = egui::Rect::from_center_size(rect.center(), shown);
        if how.back == ShowBack::Clear && how.file != ShowFile::Mp4 {
            checks(ui.painter(), at, &p);
        }
        match &self.picture {
            Some(picture) => egui::Image::new(picture).paint_at(ui, at),
            None => {
                let middle = egui::Rect::from_center_size(rect.center(), Vec2::splat(24.0));
                ui.put(middle, egui::Spinner::new());
            }
        }
        match how.what {
            ShowWhat::Turn => {
                row(ui, |ui| {
                    let (icon, text) = if self.plays {
                        (Icon::STOP, tr.tr("show-pause"))
                    } else {
                        (Icon::PLAY, tr.tr("show-play"))
                    };
                    if controls::icon_button(ui, icon, &text, false).clicked() {
                        self.plays = !self.plays;
                    }
                    let mut degrees = self.way * 360.0;
                    let slider = egui::Slider::new(&mut degrees, 0.0..=360.0).show_value(false);
                    ui.spacing_mut().slider_width = PREVIEW - 60.0;
                    let slider = ui.add(slider);
                    let name = tr.tr("show-way");
                    ui.ctx()
                        .accesskit_node_builder(slider.id, |n| n.set_label(name));
                    if slider.changed() {
                        (self.way, self.plays) = (degrees / 360.0, false);
                    }
                });
            }
            ShowWhat::Sides => {
                row(ui, |ui| {
                    for (i, view) in StandardView::ALL.into_iter().enumerate() {
                        if choice(ui, &tr.tr(side_key(view)), self.side() == i) {
                            self.way = (i as f64 + 0.5) / StandardView::ALL.len() as f64;
                        }
                    }
                });
            }
            ShowWhat::Picture => {
                row(ui, |ui| {
                    let button = Button::new(tr.tr("show-view")).icon(Icon::DOWN);
                    let button = ui.add(button);
                    egui::Popup::menu(&button).show(|ui| {
                        for view in StandardView::ALL {
                            if controls::menu_item(ui, &tr.tr(side_key(view)), false).clicked() {
                                self.shot.camera.set_view(view);
                            }
                        }
                    });
                });
            }
        }
        if how.what != ShowWhat::Sides {
            controls::hint(ui, &tr.tr("show-drag"));
        }
    }

    fn side(&self) -> usize {
        let count = StandardView::ALL.len();
        ((self.way * count as f64) as usize).min(count - 1)
    }

    fn controls(&mut self, ui: &mut Ui, how: &mut Show, clay_only: bool, tr: &Localizer) {
        let whats = [ShowWhat::Turn, ShowWhat::Picture, ShowWhat::Sides];
        let names = [
            tr.tr("show-turn"),
            tr.tr("show-picture"),
            tr.tr("show-sides"),
        ];
        let on = whats.iter().position(|w| *w == how.what).unwrap_or(0);
        if let Some(i) = controls::segments(ui, &names, on) {
            how.what = whats[i];
        }
        let turns = how.what == ShowWhat::Turn;
        if turns {
            controls::hint(ui, &tr.tr("show-file"));
            row(ui, |ui| {
                for (file, name) in [
                    (ShowFile::Gif, "GIF".to_owned()),
                    (ShowFile::Mp4, "MP4".to_owned()),
                    (ShowFile::Frames, tr.tr("show-frames")),
                ] {
                    let there = self.films || file != ShowFile::Mp4;
                    let part = ui.add_enabled_ui(there, |ui| {
                        if choice(ui, &name, how.file == file) {
                            how.file = file;
                        }
                    });
                    if !there {
                        part.response.on_hover_text(tr.tr("show-no-films"));
                    }
                }
            });
        }
        controls::hint(ui, &tr.tr("show-size"));
        row(ui, |ui| {
            for (w, h) in [(640, 640), (1080, 1080), (1920, 1080), (1080, 1920)] {
                if choice(ui, &format!("{w} × {h}"), (how.width, how.height) == (w, h)) {
                    (how.width, how.height) = (w, h);
                }
            }
        });
        row(ui, |ui| {
            let range = f64::from(peltit_show::LEAST)..=f64::from(peltit_show::MOST);
            for (name, side) in [
                (tr.tr("show-width"), &mut how.width),
                (tr.tr("show-height"), &mut how.height),
            ] {
                if let Some(n) = number(ui, &name, f64::from(*side), range.clone(), 0) {
                    *side = n as u32;
                }
            }
        });
        if turns {
            row(ui, |ui| {
                let range = 1.0..=f64::from(peltit_show::LONGEST);
                if let Some(n) =
                    number(ui, &tr.tr("show-seconds"), f64::from(how.seconds), range, 0)
                {
                    how.seconds = n as u32;
                }
                controls::hint(ui, &tr.tr("show-rate"));
                let now = self.sound(*how).how.rate;
                for rate in peltit_show::RATES {
                    // Frames of a GIF last whole hundredths of a second.
                    let fits = how.file != ShowFile::Gif || 100 % rate == 0;
                    if fits && choice(ui, &rate.to_string(), now == rate) {
                        how.rate = rate;
                    }
                }
            });
        }
        ui.separator();
        controls::hint(ui, &tr.tr("show-dress"));
        row(ui, |ui| {
            for (dress, name) in [
                (ShowDress::Material, tr.tr("show-material")),
                (ShowDress::Clay, tr.tr("show-clay")),
                (ShowDress::Wires, tr.tr("show-wires")),
            ] {
                ui.add_enabled_ui(!(clay_only && dress == ShowDress::Material), |ui| {
                    let on = how.dress == dress
                        || clay_only
                            && dress == ShowDress::Clay
                            && how.dress == ShowDress::Material;
                    if choice(ui, &name, on) {
                        how.dress = dress;
                    }
                });
            }
        });
        if clay_only {
            controls::hint(ui, &tr.tr("show-no-material"));
        }
        controls::hint(ui, &tr.tr("show-back"));
        row(ui, |ui| {
            let film = turns && how.file == ShowFile::Mp4;
            for (back, name) in [
                (ShowBack::Shades, tr.tr("show-shades")),
                (ShowBack::Plain, tr.tr("show-plain")),
                (ShowBack::Clear, tr.tr("show-clear")),
            ] {
                ui.add_enabled_ui(!(film && back == ShowBack::Clear), |ui| {
                    if choice(ui, &name, self.sound(*how).how.back == back) {
                        how.back = back;
                    }
                });
            }
            let names = [tr.tr("show-colour-top"), tr.tr("show-colour-bottom")];
            let count = match self.sound(*how).how.back {
                ShowBack::Shades => 2,
                ShowBack::Plain => 1,
                ShowBack::Clear => 0,
            };
            for (colour, name) in how.colours.iter_mut().zip(names).take(count) {
                let button = ui.color_edit_button_srgb(colour).on_hover_text(&name);
                ui.ctx()
                    .accesskit_node_builder(button.id, |n| n.set_label(name));
            }
        });
        let slider = |ui: &mut Ui, name: String, value: &mut u32, most: u32| {
            row(ui, |ui| {
                let label = controls::hint(ui, &name).id;
                ui.add(egui::Slider::new(value, 0..=most).suffix(" %"))
                    .labelled_by(label);
            });
        };
        let gif = turns && how.file == ShowFile::Gif;
        if !(gif && how.back == ShowBack::Clear) {
            slider(ui, tr.tr("show-shadow"), &mut how.shadow, 100);
        }
        controls::fold(ui, &tr.tr("show-more"), |ui| {
            controls::toggle(ui, &mut how.whole, &tr.tr("show-whole"));
            if how.whole {
                slider(ui, tr.tr("show-margin"), &mut how.margin, 40);
            }
            if turns {
                controls::toggle(ui, &mut how.clockwise, &tr.tr("show-clockwise"));
                controls::toggle(ui, &mut how.light, &tr.tr("show-light-turns"));
            }
            controls::hint(ui, &tr.tr("show-light"));
            row(ui, |ui| {
                for place in Place::ALL {
                    let name = tr.tr(crate::view3d::place_key(place));
                    if choice(ui, &name, self.shot.place == place) {
                        self.shot.place = place;
                    }
                }
            });
            row(ui, |ui| {
                let mut degrees = self.shot.turn.to_degrees().rem_euclid(360.0);
                let label = controls::hint(ui, &tr.tr("light-turn")).id;
                let slider = egui::Slider::new(&mut degrees, 0.0..=360.0)
                    .suffix("°")
                    .max_decimals(0);
                if ui.add(slider).labelled_by(label).changed() {
                    self.shot.turn = degrees.to_radians();
                }
            });
        });
    }
}

/// What a picture without a background lies on.
fn checks(painter: &egui::Painter, rect: egui::Rect, p: &peltit_ui_kit::Palette) {
    const SIDE: f32 = 10.0;
    painter.rect_filled(rect, 0, p.surface);
    let painter = painter.with_clip_rect(rect);
    for y in 0..(rect.height() / SIDE).ceil() as usize {
        for x in (y % 2..(rect.width() / SIDE).ceil() as usize).step_by(2) {
            let at = rect.min + Vec2::new(x as f32, y as f32) * SIDE;
            let cell = egui::Rect::from_min_size(at, Vec2::splat(SIDE));
            painter.rect_filled(cell, 0, p.surface_raised);
        }
    }
}

impl PeltItApp {
    pub(crate) fn show_button(&mut self, ui: &mut Ui) {
        let ready = self.asset.visible().is_some() && self.asset.view.render.is_some();
        let button = Button::new(self.tr.tr("show-open")).icon(Icon::IMAGE);
        let button = ui.add_enabled(ready, button);
        tour::mark(&button, Target::Show);
        if button.on_hover_text(self.tr.tr("show-hint")).clicked() {
            self.open_show(&ui.ctx().clone());
        }
    }

    pub(crate) fn open_show(&mut self, ctx: &egui::Context) {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let asset = &self.asset;
        let (Some(model), Some(render)) = (asset.visible(), &asset.view.render) else {
            return;
        };
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let (send, work) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let tell = {
            let (send, wake) = (self.runs.news.0.clone(), ctx.clone());
            move |told| {
                let _ = send.send(News::Show(number, told));
                wake.request_repaint();
            }
        };
        let whole = (asset.shown == Slot::Low && asset.proposal.is_none())
            .then(|| asset.whole_order())
            .flatten();
        let dressing = whole.is_some();
        if let Some((order, low, bake)) = whole {
            let (tell, stop) = (tell.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                let layers = order.layers.clone();
                let make = || {
                    let go_on = || !stop.load(Ordering::Relaxed);
                    crate::dress::whole(order, &low, bake.as_deref(), &go_on)
                };
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make));
                let done = done.unwrap_or(Err(Fault::Internal));
                let done = done.map_err(|e| (e, layers));
                tell(Told::Dressed(
                    done.map(|(surface, skin)| (surface, Box::new(skin))),
                ));
            });
        }
        let thread = {
            let card = (render.device.clone(), render.queue.clone());
            let (first, stop) = (Arc::clone(&model.surface), Arc::clone(&stop));
            std::thread::spawn(move || {
                let work = || run(card, &first, &work, &stop, &tell);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                    tell(Told::Failed(Error::Card("internal error".to_owned())));
                }
            })
        };
        self.showing = Some(Showing {
            number,
            name: asset.maps_name(),
            shot: Shot {
                how: self.settings.show,
                camera: asset.view.camera,
                place: asset.view.place,
                turn: asset.view.turn,
            },
            work: send,
            thread: Some(thread),
            stop,
            films: false,
            dressing,
            dressed: false,
            failed: None,
            picture: None,
            asked: None,
            waits: false,
            plays: self.settings.animations,
            way: 0.0,
            share: None,
            written: Vec::new(),
        });
    }

    pub(crate) fn show_told(&mut self, ctx: &egui::Context, number: u64, told: Told) {
        let tr = &self.tr;
        let Some(show) = self.showing.as_mut().filter(|s| s.number == number) else {
            return;
        };
        match told {
            Told::Films(can) => show.films = can,
            Told::Dressed(Ok((surface, skin))) => {
                let _ = show.work.send(Work::Dress(surface, skin));
            }
            Told::Dressed(Err((e, layers))) => {
                (show.dressing, show.failed) = (false, Some(fault_text(&e, &layers, tr)));
            }
            Told::Ready => (show.dressing, show.dressed) = (false, true),
            Told::Picture(picture) => {
                show.waits = false;
                let size = [picture.width as usize, picture.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture.pixels);
                match &mut show.picture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    none => {
                        let look = egui::TextureOptions::LINEAR;
                        *none = Some(ctx.load_texture("show", image, look));
                    }
                }
            }
            Told::Share(share) => show.share = Some(share),
            Told::Written(done) => {
                show.share = None;
                match done {
                    Ok(files) => show.written = files,
                    Err(Error::Stopped) => {}
                    Err(e) => show.failed = Some(error_text(&e, tr)),
                }
            }
            Told::Failed(e) => {
                (show.waits, show.dressing) = (false, false);
                show.failed = Some(error_text(&e, tr));
            }
        }
    }

    pub(crate) fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut show) = self.showing.take() else {
            return;
        };
        let tr = &self.tr;
        let mut how = self.settings.show;
        let before = how;
        let share = show.share;
        let writes = share.is_some();
        let shot = show.sound(how);
        let waits = how.dress == ShowDress::Material && show.dressing;
        let ready = !waits && show.picture.is_some();
        let written = show.written.clone();
        let clay_only = !show.dressing && !show.dressed;
        let (mut go, mut stop, mut no, mut folder) = (false, false, false, false);
        let answer = controls::dialog(
            ctx,
            "show",
            &tr.tr("show-title"),
            &tr.tr("dialog-close"),
            WIDTH,
            |ui| {
                if let Some(text) = &show.failed {
                    let text = egui::RichText::new(text).color(controls::palette(ui).danger);
                    ui.add(egui::Label::new(text).wrap());
                }
                ui.add_enabled_ui(!writes, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        ui.allocate_ui(Vec2::new(PREVIEW, 0.0), |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.set_width(PREVIEW);
                                show.preview(ui, how, tr);
                            });
                        });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            show.controls(ui, &mut how, clay_only, tr);
                        });
                    });
                });
            },
            |ui| {
                if let Some(share) = share {
                    let button = Button::new(tr.tr("bake-stop")).icon(Icon::STOP);
                    stop = ui.add(button).clicked();
                    let fill = controls::palette(ui).accent;
                    ui.add(egui::ProgressBar::new(share).desired_height(8.0).fill(fill));
                    return;
                }
                let button = Button::new(tr.tr("show-write")).icon(Icon::EXPORT);
                let button = ui.add_enabled(ready, button.kind(Kind::Primary));
                go = button.clicked();
                no = ui.add(Button::new(tr.tr("dialog-close"))).clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if waits {
                        ui.spinner();
                        controls::hint(ui, &tr.tr("show-dressing"));
                    } else if let Some(file) = written.first() {
                        let button = Button::new(tr.tr("export-show")).icon(Icon::FOLDER);
                        folder = ui.add(button).clicked();
                        let count = written.len().to_string();
                        let args = [("file", &*file_name(file)), ("count", &count)];
                        controls::hint(ui, &tr.tr_args("show-written", &args));
                    } else {
                        let (w, h) = (shot.how.width, shot.how.height);
                        let args = [
                            ("size", &*format!("{w} × {h}")),
                            ("count", &shot.frames().to_string()),
                        ];
                        controls::hint(ui, &tr.tr_args("show-about", &args));
                    }
                });
            },
        );
        if how != before {
            self.settings.show = how;
            show.written.clear();
            show.failed = None;
        }
        show.shot.how = how;
        if go {
            self.asset.ask = Some(Ask::ShowAs);
        }
        if stop {
            show.stop.store(true, Ordering::Relaxed);
        }
        if folder && let Some(at) = show.written.first().and_then(|f| f.parent()) {
            peltit_system::open_path(at);
        }
        // What is being written is stopped by its button only.
        if writes || !no && answer == DialogAnswer::Open {
            self.showing = Some(show);
        }
    }

    /// The name that is proposed for the file, and its kind.
    pub(crate) fn show_name(&self) -> (String, &'static str) {
        let Some(show) = &self.showing else {
            return (String::new(), "png");
        };
        let name = &show.name;
        let end = show.sound(self.settings.show).extension();
        let name = match self.settings.show.what {
            ShowWhat::Turn => format!("{name}_turn.{end}"),
            ShowWhat::Picture => format!("{name}_show.{end}"),
            ShowWhat::Sides => format!("{name}.{end}"),
        };
        (name, end)
    }

    pub(crate) fn show_save(&mut self, mut file: PathBuf) {
        let own = self.asset.read_files();
        let Some(show) = &mut self.showing else {
            return;
        };
        let shot = show.sound(self.settings.show);
        let end = shot.extension();
        if !file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(end))
        {
            file.as_mut_os_string().push(format!(".{end}"));
        }
        if let Some(own) = own_file(shot.files(&file).iter(), &own) {
            let args = [("file", &*file_name(own))];
            let text = self.tr.tr_args("bake-write-own", &args);
            self.say(Level::Error, text);
            return;
        }
        // The system has asked about one file, not about those beside it.
        let stem = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut number = 1;
        while shot.files(&file) != [file.clone()] && shot.files(&file).iter().any(|f| f.exists()) {
            number += 1;
            file.set_file_name(format!("{stem}_{number}.{end}"));
        }
        show.stop.store(false, Ordering::Relaxed);
        show.failed = None;
        show.written.clear();
        if show.work.send(Work::Record(shot, file)).is_ok() {
            show.share = Some(0.0);
        }
    }

    /// Nothing is made ready or written just now.
    #[cfg(test)]
    pub(crate) fn show_settled(&self) -> bool {
        self.showing
            .as_ref()
            .is_some_and(|s| !s.dressing && s.share.is_none() && s.picture.is_some())
    }

    #[cfg(test)]
    pub(crate) fn show_written(&self) -> &[PathBuf] {
        self.showing.as_ref().map_or(&[], |s| &s.written)
    }
}
