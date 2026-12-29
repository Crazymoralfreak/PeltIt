// SPDX-License-Identifier: Apache-2.0

//! The dialogs of the library of materials: what the images of a set are,
//! a material from a photo, the name and tags, and the question before one
//! is deleted.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use eframe::egui::{self, TextureHandle, Ui};
use peltit_graph::Channel;
use peltit_i18n::Localizer;
use peltit_material::substance::{self, Wanted};
use peltit_material::{Error, Found, Material, Role, ball};
use peltit_texture::photo::{self, Settings, Slope};
use peltit_texture::{Image, normals};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind, fold};

use crate::PeltItApp;
use crate::asset::{Ask, file_name};
use crate::material_card::{channel_name, slider};
use crate::parameters::{choice, row};
use crate::shelf::{Id, Shelf, ShelfNews};
use crate::uv_card::chooser;

/// The side of the pictures in the dialog of a photo.
const SMALL: u32 = 384;
const WIDE: f32 = 640.0;

pub enum Dialog {
    Sets(Found),
    Edit(Edit),
    Delete(Id, String),
    Photo(Box<Photo>),
    Substance(Substance),
}

pub struct Substance {
    file: PathBuf,
    size: u32,
    preset: String,
    /// A line for each value.
    values: String,
    /// What the tool told, or why something failed.
    told: Option<Result<String, String>>,
    /// What stops the tool while it works.
    working: Option<Arc<AtomicBool>>,
    number: u64,
}

impl Drop for Substance {
    fn drop(&mut self) {
        // Closed: nobody waits for the maps.
        if let Some(stop) = &self.working {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

pub struct Edit {
    id: Id,
    name: String,
    folder: String,
    tags: String,
}

pub struct Photo {
    path: PathBuf,
    name: String,
    how: Settings,
    full: Option<Arc<Image>>,
    small: Option<Arc<Image>>,
    failed: Option<String>,
    /// The settings that the pictures show, and those that are counted now.
    shown: Option<Settings>,
    asked: Option<Settings>,
    pictures: Vec<(Option<Channel>, TextureHandle)>,
}

/// What a thread found out for the dialog of a photo.
pub enum Shot {
    Read(Result<(Image, Image), String>),
    Maps(Settings, Vec<(Option<Channel>, u32, Vec<u8>)>),
}

/// Tells the photo of one dialog from that of the next.
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn small(image: &Image) -> Image {
    let (width, height, pixels) = image.preview(SMALL);
    let mut out = Image::new(width, height, 4);
    let pairs = out.data.iter_mut().zip(pixels);
    pairs.for_each(|(to, v)| *to = u16::from(v) * 257);
    out
}

/// The maps of the small photo as pictures, a ball of them first.
fn pictures(photo: &Image, how: &Settings) -> Vec<(Option<Channel>, u32, Vec<u8>)> {
    let Some(maps) = photo::maps(photo, how, &|| true) else {
        return Vec::new();
    };
    // The ball wants green up, the dialog shows what is written.
    let up = if how.flip_y {
        normals::flipped(&maps.normal)
    } else {
        maps.normal.clone()
    };
    let flat = [
        (Channel::BaseColor, &maps.color),
        (Channel::Height, &maps.height),
        (Channel::Normal, &maps.normal),
        (Channel::Roughness, &maps.roughness),
        (Channel::Metallic, &maps.metallic),
        (Channel::Ao, &maps.ao),
    ];
    let mut out: Vec<_> = flat
        .into_iter()
        .map(|(channel, image)| {
            // Square, as a tile of the row.
            let side = 96u32;
            let mut pixels = Vec::with_capacity((side * side * 4) as usize);
            for y in 0..side {
                for x in 0..side {
                    let at = image.pixel(x * image.width / side, y * image.height / side);
                    let byte = |i: usize| (at[i.min(at.len() - 1)] >> 8) as u8;
                    pixels.extend([byte(0), byte(1), byte(2), 255]);
                }
            }
            (Some(channel), side, pixels)
        })
        .collect();
    let of_ball = [
        (Channel::BaseColor, maps.color),
        (Channel::Normal, up),
        (Channel::Roughness, maps.roughness),
        (Channel::Metallic, maps.metallic),
        (Channel::Ao, maps.ao),
    ];
    let of_ball = of_ball.into_iter().map(|(c, i)| (c, Arc::new(i))).collect();
    out.insert(0, (None, 200, ball(&of_ball, 200)));
    out
}

impl Dialog {
    pub fn substance(file: PathBuf) -> Self {
        Self::Substance(Substance {
            file,
            size: 2048,
            preset: String::new(),
            values: String::new(),
            told: None,
            working: None,
            number: NUMBER.fetch_add(1, Ordering::Relaxed) + 1,
        })
    }

    pub fn edit(id: Id, material: &Material) -> Self {
        Self::Edit(Edit {
            id,
            name: material.name.clone(),
            folder: material.folder.clone(),
            tags: material.tags.join(", "),
        })
    }
}

impl Shelf {
    pub fn described(&mut self, number: u64, result: Result<String, String>) {
        if let Some(Dialog::Substance(s)) = &mut self.dialog
            && s.number == number
        {
            s.working = None;
            s.told = Some(result);
        }
    }

    pub fn rendered(&mut self, number: u64, result: Result<Found, String>) {
        let Some(Dialog::Substance(s)) = &mut self.dialog else {
            return;
        };
        if s.number != number {
            return;
        }
        s.working = None;
        match result {
            Ok(found) => self.dialog = Some(Dialog::Sets(found)),
            Err(reason) => s.told = Some(Err(reason)),
        }
    }

    /// Lets the tool of Adobe tell of the file, or render it. Only ever
    /// called by a button: their terms want a person behind each run.
    fn run_substance(&self, ctx: &egui::Context, s: &mut Substance, tool: PathBuf, render: bool) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        s.working = Some(Arc::clone(&stop));
        let (file, number) = (s.file.clone(), s.number);
        let lines = s.values.lines().map(str::trim).filter(|l| !l.is_empty());
        let how = Wanted {
            size: s.size,
            preset: s.preset.clone(),
            values: lines.map(str::to_owned).collect(),
        };
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let go_on = || !stop.load(Ordering::Relaxed);
            let news = if render {
                let found = substance::render(&library, &file, Some(&tool), &how, &go_on);
                ShelfNews::Rendered(number, found)
            } else {
                let told = substance::describe(&library, &file, Some(&tool), &go_on);
                ShelfNews::Described(number, told)
            };
            let _ = send.send(news);
            wake.request_repaint();
        });
    }

    /// Opens the dialog that makes a material from a photo.
    pub fn photo(&mut self, ctx: &egui::Context, path: PathBuf) {
        let name = path.file_stem().unwrap_or_default();
        self.dialog = Some(Dialog::Photo(Box::new(Photo {
            name: name.to_string_lossy().into_owned(),
            path: path.clone(),
            how: Settings::default(),
            full: None,
            small: None,
            failed: None,
            shown: None,
            asked: None,
            pictures: Vec::new(),
        })));
        let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let read = || Image::read(&path).map_err(|e| e.to_string());
            let read = std::panic::catch_unwind(read);
            let read = read.unwrap_or_else(|_| Err("internal error".to_owned()));
            let read = read.map(|full| {
                let small = small(&full);
                (full, small)
            });
            let _ = send.send(ShelfNews::Photo(number, Box::new(Shot::Read(read))));
            wake.request_repaint();
        });
    }

    pub fn photo_news(&mut self, ctx: &egui::Context, number: u64, shot: Shot) {
        let Some(Dialog::Photo(photo)) = &mut self.dialog else {
            return;
        };
        if number != NUMBER.load(Ordering::Relaxed) {
            return;
        }
        match shot {
            Shot::Read(Ok((full, small))) => {
                photo.full = Some(Arc::new(full));
                photo.small = Some(Arc::new(small));
            }
            Shot::Read(Err(reason)) => photo.failed = Some(reason),
            Shot::Maps(how, pictures) => {
                photo.asked = None;
                photo.shown = Some(how);
                let load = |(channel, side, pixels): (Option<Channel>, u32, Vec<u8>)| {
                    let size = [side as usize; 2];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                    let options = egui::TextureOptions::LINEAR;
                    (channel, ctx.load_texture("photo-map", image, options))
                };
                photo.pictures = pictures.into_iter().map(load).collect();
            }
        }
    }

    /// Counts the pictures again once the settings have changed; one at a
    /// time, so the last settings always come.
    fn tend_photo(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Photo(photo)) = &mut self.dialog else {
            return;
        };
        let current = photo.shown.as_ref() == Some(&photo.how);
        let Some(small) = photo
            .small
            .clone()
            .filter(|_| !current && photo.asked.is_none())
        else {
            return;
        };
        let how = photo.how.clone();
        photo.asked = Some(how.clone());
        let number = NUMBER.load(Ordering::Relaxed);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let made = std::panic::catch_unwind(|| pictures(&small, &how)).unwrap_or_default();
            let _ = send.send(ShelfNews::Photo(number, Box::new(Shot::Maps(how, made))));
            wake.request_repaint();
        });
    }

    /// Makes the material of the photo in its full size.
    fn keep_photo(&mut self, ctx: &egui::Context, photo: &Photo) {
        let (Some(library), Some(full)) = (self.library.clone(), photo.full.clone()) else {
            return;
        };
        self.busy += 1;
        let (how, name) = (photo.how.clone(), photo.name.trim().to_owned());
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || library.from_photo(&full, &how, &name, &|| true);
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let made = made.unwrap_or_else(|_| Err(Error::Damaged("internal error".to_owned())));
            let made = made.map(|entry| (entry.into_iter().collect(), Vec::new()));
            let _ = send.send(ShelfNews::Added(made));
            wake.request_repaint();
        });
    }
}

fn role_name(role: Role, tr: &Localizer) -> String {
    match role {
        Role::BaseColor => channel_name(Channel::BaseColor, tr),
        Role::Metallic => channel_name(Channel::Metallic, tr),
        Role::Roughness => channel_name(Channel::Roughness, tr),
        Role::Gloss => tr.tr("role-gloss"),
        Role::NormalGl => tr.tr("role-normal-gl"),
        Role::NormalDx => tr.tr("role-normal-dx"),
        Role::Normal => tr.tr("role-normal"),
        Role::Ao => channel_name(Channel::Ao, tr),
        Role::Height => channel_name(Channel::Height, tr),
        Role::Emissive => channel_name(Channel::Emissive, tr),
        Role::Orm => "ORM".to_owned(),
        Role::Mrao => "MRAO".to_owned(),
        Role::MaskMap => tr.tr("role-mask"),
        Role::MetalSmooth => tr.tr("role-metal-smooth"),
        Role::Unused => tr.tr("role-unused"),
    }
}

fn text_line(ui: &mut Ui, name: &str, text: &mut String) {
    let label = controls::hint(ui, name).id;
    let edit = egui::TextEdit::singleline(text)
        .margin(egui::Margin::symmetric(8, 8))
        .desired_width(f32::INFINITY);
    ui.add(edit).labelled_by(label);
}

fn sets_body(ui: &mut Ui, found: &mut Found, tr: &Localizer) {
    controls::hint(ui, &tr.tr("sets-text"));
    for (i, set) in found.sets.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            text_line(ui, &tr.tr("shelf-name"), &mut set.name);
            for (k, file) in set.files.iter_mut().enumerate() {
                ui.push_id(k, |ui| {
                    ui.horizontal(|ui| {
                        let button = Button::new(role_name(file.role, tr)).icon(Icon::DOWN);
                        let button = ui.add(button);
                        egui::Popup::menu(&button).show(|ui| {
                            ui.set_width(260.0);
                            egui::ScrollArea::vertical()
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    for role in Role::ALL {
                                        let on = role == file.role;
                                        let name = role_name(role, tr);
                                        if controls::menu_item(ui, &name, on).clicked() {
                                            file.role = role;
                                        }
                                    }
                                });
                        });
                        let name = file_name(&file.path);
                        ui.add(egui::Label::new(name).truncate());
                    });
                });
            }
            ui.separator();
        });
    }
}

fn photo_body(ui: &mut Ui, photo: &mut Photo, tr: &Localizer) {
    if let Some(reason) = &photo.failed {
        let file = file_name(Path::new(&photo.path));
        let args = [("file", file.as_str()), ("reason", reason.as_str())];
        ui.label(tr.tr_args("shelf-error-io", &args));
        return;
    }
    text_line(ui, &tr.tr("shelf-name"), &mut photo.name);
    if photo.pictures.is_empty() {
        ui.spinner();
    }
    ui.horizontal_wrapped(|ui| {
        for (channel, texture) in &photo.pictures {
            let name = match channel {
                Some(channel) => channel_name(*channel, tr),
                None => tr.tr("photo-ball"),
            };
            let side = if channel.is_none() { 150.0 } else { 72.0 };
            let image = egui::Image::new((texture.id(), egui::Vec2::splat(side)));
            ui.add(image.alt_text(&name)).on_hover_text(name);
        }
    });
    let how = &mut photo.how;
    row(ui, |ui| {
        slider(ui, &tr.tr("photo-even"), &mut how.even, 0.0..=1.0);
    });
    controls::toggle(ui, &mut how.seamless, &tr.tr("photo-seamless"));
    if how.seamless {
        row(ui, |ui| {
            slider(ui, &tr.tr("photo-overlap"), &mut how.overlap, 0.05..=0.45);
        });
    }
    fold(ui, &tr.tr("photo-relief"), |ui| {
        row(ui, |ui| {
            slider(ui, &tr.tr("photo-strength"), &mut how.strength, 0.0..=5.0);
            slider(ui, &tr.tr("photo-smoothing"), &mut how.smoothing, 0.0..=8.0);
            slider(ui, &tr.tr("photo-shapes"), &mut how.shapes, 0.0..=1.0);
        });
        row(ui, |ui| {
            for slope in Slope::ALL {
                let name = match slope {
                    Slope::Sobel => "Sobel",
                    Slope::Scharr => "Scharr",
                    Slope::Prewitt => "Prewitt",
                };
                if choice(ui, name, slope == how.slope) {
                    how.slope = slope;
                }
            }
        });
        controls::toggle(ui, &mut how.invert_height, &tr.tr("photo-invert-height"));
    });
    fold(ui, &tr.tr("photo-surface"), |ui| {
        row(ui, |ui| {
            slider(
                ui,
                &tr.tr("channel-roughness"),
                &mut how.roughness,
                0.0..=1.0,
            );
            let name = tr.tr("photo-contrast");
            slider(ui, &name, &mut how.roughness_contrast, -1.0..=1.0);
        });
        row(ui, |ui| {
            slider(ui, &tr.tr("photo-metal"), &mut how.metal_from, 0.0..=1.0);
        });
        controls::toggle(ui, &mut how.metal_invert, &tr.tr("photo-metal-dark"));
        row(ui, |ui| {
            slider(ui, &tr.tr("photo-ao"), &mut how.ao_strength, 0.0..=3.0);
        });
    });
}

/// Whether the user wants to show the tool, or to see what it tells.
fn substance_body(ui: &mut Ui, s: &mut Substance, found: bool, tr: &Localizer) -> (bool, bool) {
    let (mut show, mut describe) = (false, false);
    ui.label(file_name(&s.file));
    if !found {
        controls::hint(ui, &tr.tr("substance-missing"));
        let button = Button::new(tr.tr("substance-show")).icon(Icon::FOLDER);
        return (ui.add(button).clicked(), false);
    }
    row(ui, |ui| {
        let sizes = [512, 1024, 2048, 4096, 8192];
        if let Some(size) = chooser(ui, &tr.tr("textures-size"), s.size, &sizes) {
            s.size = size;
        }
    });
    text_line(ui, &tr.tr("substance-preset"), &mut s.preset);
    let label = controls::hint(ui, &tr.tr("substance-values")).id;
    let edit = egui::TextEdit::multiline(&mut s.values)
        .desired_rows(3)
        .desired_width(f32::INFINITY);
    ui.add(edit).labelled_by(label);
    if s.working.is_some() {
        row(ui, |ui| {
            ui.spinner();
            controls::hint(ui, &tr.tr("substance-working"));
        });
    } else {
        row(ui, |ui| {
            let button = Button::new(tr.tr("substance-describe")).icon(Icon::INFO);
            describe = ui.add(button).clicked();
            let button = Button::new(tr.tr("substance-show")).icon(Icon::FOLDER);
            show = ui.add(button).clicked();
        });
    }
    match &s.told {
        Some(Ok(text)) => {
            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).selectable(true));
        }
        Some(Err(reason)) => {
            let p = controls::palette(ui);
            ui.add(egui::Label::new(egui::RichText::new(reason).color(p.danger)).wrap());
        }
        None => {}
    }
    (show, describe)
}

impl PeltItApp {
    pub(crate) fn shelf_dialogs(&mut self, ctx: &egui::Context) {
        self.shelf.tend_photo(ctx);
        let Some(mut dialog) = self.shelf.dialog.take() else {
            return;
        };
        let tr = &self.tr;
        let (title, main, width) = match &dialog {
            Dialog::Sets(_) => (tr.tr("sets-title"), tr.tr("shelf-add"), WIDE),
            Dialog::Edit(_) => (tr.tr("shelf-edit"), tr.tr("shelf-save"), controls::DIALOG),
            Dialog::Delete(..) => (
                tr.tr("shelf-delete-title"),
                tr.tr("shelf-delete"),
                controls::DIALOG,
            ),
            Dialog::Substance(_) => (tr.tr("substance-title"), tr.tr("substance-render"), WIDE),
            Dialog::Photo(_) => (tr.tr("photo-title"), tr.tr("shelf-add"), WIDE),
        };
        let tool = match &dialog {
            Dialog::Substance(_) => {
                substance::find("sbsrender", self.settings.substance.as_deref())
            }
            _ => None,
        };
        let ready = match &dialog {
            Dialog::Substance(s) => tool.is_some() && s.working.is_none(),
            Dialog::Sets(found) => found.sets.iter().any(|s| {
                let used = s.files.iter().any(|f| f.role != Role::Unused);
                used && !s.name.trim().is_empty()
            }),
            Dialog::Edit(edit) => !edit.name.trim().is_empty(),
            Dialog::Delete(..) => true,
            Dialog::Photo(photo) => photo.full.is_some() && !photo.name.trim().is_empty(),
        };
        let kind = if matches!(dialog, Dialog::Delete(..)) {
            Kind::Danger
        } else {
            Kind::Primary
        };
        let (mut show, mut describe) = (false, false);
        let (mut yes, mut no) = (false, false);
        let answer = controls::dialog(
            ctx,
            "shelf-dialog",
            &title,
            &tr.tr("dialog-close"),
            width,
            |ui| match &mut dialog {
                Dialog::Sets(found) => sets_body(ui, found, tr),
                Dialog::Edit(edit) => {
                    text_line(ui, &tr.tr("shelf-name"), &mut edit.name);
                    text_line(ui, &tr.tr("shelf-folder"), &mut edit.folder);
                    text_line(ui, &tr.tr("shelf-tags-edit"), &mut edit.tags);
                }
                Dialog::Delete(_, name) => {
                    let text = tr.tr_args("shelf-delete-text", &[("name", name)]);
                    ui.add(egui::Label::new(text).wrap());
                }
                Dialog::Photo(photo) => photo_body(ui, photo, tr),
                Dialog::Substance(s) => {
                    (show, describe) = substance_body(ui, s, tool.is_some(), tr);
                }
            },
            |ui| {
                let button = Button::new(main).kind(kind);
                yes = ui.add_enabled(ready, button).clicked();
                no = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if show {
            self.asset.ask = Some(Ask::SubstanceTool);
        }
        if let (Dialog::Substance(s), Some(tool)) = (&mut dialog, tool)
            && (yes || describe)
        {
            self.shelf.run_substance(ctx, s, tool, yes);
            yes = false;
        }
        if yes {
            self.finish(ctx, dialog);
        } else if !no && answer == DialogAnswer::Open {
            self.shelf.dialog = Some(dialog);
        }
    }

    fn finish(&mut self, ctx: &egui::Context, dialog: Dialog) {
        let done = match dialog {
            Dialog::Sets(found) => {
                let used = found.sets.iter().filter(|s| {
                    let used = s.files.iter().any(|f| f.role != Role::Unused);
                    used && !s.name.trim().is_empty()
                });
                let drafts = used.map(peltit_material::Set::draft).collect();
                self.shelf.add(ctx, drafts, Some(found));
                Ok(())
            }
            Dialog::Edit(edit) => self.shelf.change(&edit.id, |entry| {
                let material = &mut entry.material;
                material.name = edit.name.trim().to_owned();
                material.folder = edit.folder.trim().to_owned();
                let tags = edit.tags.split(',').map(str::trim);
                material.tags = tags.filter(|t| !t.is_empty()).map(str::to_owned).collect();
            }),
            Dialog::Delete(id, _) => self.shelf.delete(&id),
            // Its maps come as a dialog of their own.
            Dialog::Substance(_) => Ok(()),
            Dialog::Photo(photo) => {
                self.shelf.keep_photo(ctx, &photo);
                Ok(())
            }
        };
        if let Err(e) = done {
            self.shelf.fail(e);
        }
    }
}

#[cfg(test)]
impl Photo {
    pub fn is_ready(&self) -> bool {
        self.full.is_some() && !self.pictures.is_empty()
    }
}
