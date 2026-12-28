// SPDX-License-Identifier: Apache-2.0

//! The tool for a normal map that needs no model: green the other way,
//! lengths made whole, the relief of a second map laid on it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, TextureHandle, Ui};
use peltit_i18n::Localizer;
use peltit_texture::{Image, normals};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::asset::{Ask, News, file_name};
use crate::bake::own_file;
use crate::material_card::slider;
use crate::parameters::row;

const SMALL: u32 = 360;
/// How sure a guess must be to be told.
const SURE: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct How {
    pub flip: bool,
    pub whole: bool,
    pub strength: f32,
    pub repeats: f32,
}

/// A map from the disk, and a small copy of it.
struct Map {
    path: PathBuf,
    full: Arc<Image>,
    small: Arc<Image>,
    directx: Option<bool>,
}

type Slot<T> = Arc<Mutex<Option<T>>>;

fn take<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Works aside, and puts what comes out into the slot.
fn aside<T: Send + 'static>(
    ctx: &egui::Context,
    to: &Slot<T>,
    work: impl FnOnce() -> T + Send + 'static,
) {
    let (to, wake) = (Arc::clone(to), ctx.clone());
    std::thread::spawn(move || {
        let made = work();
        *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
        wake.request_repaint();
    });
}

type Read = Result<Map, (PathBuf, String)>;

#[derive(Default)]
pub struct NormalTool {
    base: Option<Map>,
    detail: Option<Map>,
    failed: Option<(PathBuf, String)>,
    how: How,
    /// A map that is read, for the detail if true.
    read: Slot<(bool, Read)>,
    /// The small picture, and what it was made of.
    drawn: Slot<(How, bool, Image)>,
    asked: Option<(How, bool)>,
    picture: Option<TextureHandle>,
    before: Option<TextureHandle>,
}

impl Default for How {
    fn default() -> Self {
        Self {
            flip: false,
            whole: true,
            strength: 1.0,
            repeats: 1.0,
        }
    }
}

fn read(path: PathBuf) -> Read {
    let full = match std::panic::catch_unwind(|| Image::read(&path)) {
        Ok(Ok(full)) => full,
        Ok(Err(e)) => return Err((path, e.to_string())),
        Err(_) => return Err((path, "internal error".to_owned())),
    };
    if full.channels < 3 {
        return Err((path, "one channel only".to_owned()));
    }
    let guess = normals::guess(&full).filter(|g| g.sure >= SURE);
    let (width, height, pixels) = full.preview(SMALL);
    let mut small = Image::new(width, height, 4);
    let pairs = small.data.iter_mut().zip(pixels);
    pairs.for_each(|(to, v)| *to = u16::from(v) * 257);
    Ok(Map {
        path,
        full: Arc::new(full),
        small: Arc::new(small),
        directx: guess.map(|g| g.directx),
    })
}

/// The map as it will be; `turn` if the detail looks the other way in green.
pub fn made(base: &Image, detail: Option<(&Image, bool)>, how: &How) -> Image {
    let mut out = match detail {
        Some((detail, true)) => {
            let detail = normals::flipped(detail);
            normals::combined(base, &detail, how.strength, how.repeats)
        }
        Some((detail, false)) => normals::combined(base, detail, how.strength, how.repeats),
        None => base.clone(),
    };
    if how.whole {
        out = normals::normalized(&out);
    }
    if how.flip {
        out = normals::flipped(&out);
    }
    out
}

fn load(ctx: &egui::Context, image: &Image) -> TextureHandle {
    let (width, height, pixels) = image.preview(SMALL);
    let size = [width as usize, height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
    ctx.load_texture("normal-tool", image, egui::TextureOptions::LINEAR)
}

impl NormalTool {
    fn turned(&self) -> bool {
        let way = |m: &Option<Map>| m.as_ref().and_then(|m| m.directx);
        matches!((way(&self.base), way(&self.detail)), (Some(a), Some(b)) if a != b)
    }

    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf, detail: bool) {
        self.failed = None;
        aside(ctx, &self.read, move || (detail, read(path)));
    }

    /// Takes what was made aside, and asks for the next picture.
    fn tend(&mut self, ctx: &egui::Context) {
        if let Some((detail, map)) = take(&self.read) {
            match map {
                Ok(map) if detail => self.detail = Some(map),
                Ok(map) => {
                    self.before = Some(load(ctx, &map.small));
                    self.base = Some(map);
                }
                Err(why) => self.failed = Some(why),
            }
            self.asked = None;
        }
        if let Some((how, detail, image)) = take(&self.drawn)
            && self.asked == Some((how, detail))
        {
            self.picture = Some(load(ctx, &image));
        }
        let wanted = (self.how, self.detail.is_some());
        let Some(base) = &self.base else { return };
        if self.asked == Some(wanted) {
            return;
        }
        self.asked = Some(wanted);
        let (base, turned) = (Arc::clone(&base.small), self.turned());
        let detail = self.detail.as_ref().map(|d| Arc::clone(&d.small));
        aside(ctx, &self.drawn, move || {
            let detail = detail.as_deref().map(|d| (d, turned));
            (wanted.0, wanted.1, made(&base, detail, &wanted.0))
        });
    }

    fn body(&mut self, ui: &mut Ui, tr: &Localizer) -> Option<Ask> {
        let mut ask = None;
        let p = controls::palette(ui);
        if let Some((path, reason)) = &self.failed {
            let file = file_name(path);
            let args = [("file", file.as_str()), ("reason", reason.as_str())];
            let text = tr.tr_args("shelf-error-io", &args);
            ui.add(egui::Label::new(egui::RichText::new(text).color(p.danger)).wrap());
        }
        let Some(base) = &self.base else {
            if self.failed.is_none() {
                ui.spinner();
            }
            return None;
        };
        ui.label(file_name(&base.path));
        controls::hint(
            ui,
            &match base.directx {
                Some(true) => tr.tr("normals-guess-dx"),
                Some(false) => tr.tr("normals-guess-gl"),
                None => tr.tr("normals-guess-none"),
            },
        );
        ui.horizontal(|ui| {
            for (texture, name) in [
                (&self.before, tr.tr("normals-before")),
                (&self.picture, tr.tr("normals-after")),
            ] {
                ui.vertical(|ui| {
                    if let Some(texture) = texture {
                        let image = egui::Image::new(texture);
                        let image = image.fit_to_exact_size(egui::Vec2::splat(250.0));
                        ui.add(image.corner_radius(peltit_ui_kit::RADIUS).alt_text(&name));
                    }
                    controls::hint(ui, &name);
                });
            }
        });
        controls::toggle(ui, &mut self.how.flip, &tr.tr("normals-flip"));
        controls::toggle(ui, &mut self.how.whole, &tr.tr("normals-whole"));
        row(ui, |ui| {
            let name = match &self.detail {
                Some(detail) => file_name(&detail.path),
                None => tr.tr("normals-detail"),
            };
            if ui.add(Button::new(name).icon(Icon::IMAGE)).clicked() {
                ask = Some(Ask::NormalDetail);
            }
            let label = tr.tr("normals-detail-remove");
            if self.detail.is_some()
                && controls::icon_button(ui, Icon::TRASH, &label, false).clicked()
            {
                self.detail = None;
            }
        });
        if self.detail.is_some() {
            if self.turned() {
                controls::hint(ui, &tr.tr("normals-detail-turned"));
            }
            row(ui, |ui| {
                let how = &mut self.how;
                slider(ui, &tr.tr("photo-strength"), &mut how.strength, 0.0..=3.0);
                slider(ui, &tr.tr("normals-repeats"), &mut how.repeats, 1.0..=32.0);
            });
        }
        ask
    }
}

impl PeltItApp {
    pub(crate) fn normal_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut tool) = self.normals.take() else {
            return;
        };
        tool.tend(ctx);
        let tr = &self.tr;
        let (mut save, mut no, mut ask) = (false, false, None);
        let ready = tool.base.is_some();
        let answer = controls::dialog(
            ctx,
            "normal-tool",
            &tr.tr("normals-edit"),
            &tr.tr("dialog-close"),
            560.0,
            |ui| ask = tool.body(ui, tr),
            |ui| {
                let button = Button::new(tr.tr("normals-save")).kind(Kind::Primary);
                save = ui.add_enabled(ready, button).clicked();
                no = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if save {
            ask = Some(Ask::NormalAs);
        }
        if ask.is_some() {
            self.asset.ask = ask;
        }
        if !no && answer == DialogAnswer::Open {
            self.normals = Some(tool);
        }
    }

    pub(crate) fn normal_name(&self) -> String {
        let base = self.normals.as_ref().and_then(|n| n.base.as_ref());
        let stem = base.and_then(|b| b.path.file_stem());
        let stem = stem.unwrap_or_default().to_string_lossy();
        format!("{stem}_new.png")
    }

    pub(crate) fn normal_picked(&mut self, ctx: &egui::Context, file: PathBuf, ask: Ask) {
        match ask {
            Ask::NormalMap => {
                let mut tool = NormalTool::default();
                tool.open(ctx, file, false);
                self.normals = Some(tool);
            }
            Ask::NormalDetail => {
                if let Some(tool) = &mut self.normals {
                    tool.open(ctx, file, true);
                }
            }
            _ => self.write_normals(ctx, file),
        }
    }

    fn write_normals(&mut self, ctx: &egui::Context, file: PathBuf) {
        let png = |f: &Path| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let file = if png(&file) {
            file
        } else {
            let mut name = file.into_os_string();
            name.push(".png");
            PathBuf::from(name)
        };
        if own_file([&file].into_iter(), &self.asset.read_files()).is_some() {
            let name = file_name(&file);
            let text = self.tr.tr_args("bake-write-own", &[("file", &name)]);
            self.say(crate::journal::Level::Error, text);
            return;
        }
        let Some(NormalTool {
            base: Some(base),
            detail,
            how,
            ..
        }) = self.normals.take_if(|n| n.base.is_some())
        else {
            return;
        };
        let ways = (base.directx, detail.as_ref().and_then(|d| d.directx));
        let turned = matches!(ways, (Some(a), Some(b)) if a != b);
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || {
                let detail = detail.as_ref().map(|d| (&*d.full, turned));
                made(&base.full, detail, &how).write_png(&file, true)
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let done = match done {
                Ok(Ok(())) => Ok(1),
                Ok(Err(e)) => Err(format!("{}: {e}", file_name(&file))),
                Err(_) => Err("internal error".to_owned()),
            };
            let folder = file.parent().unwrap_or(Path::new("")).to_owned();
            let _ = send.send(News::MapsWritten(folder, done));
            wake.request_repaint();
        });
    }
}

#[cfg(test)]
impl NormalTool {
    pub fn is_ready(&self) -> bool {
        self.picture.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn green_is_turned_and_lengths_are_whole() {
        let mut map = Image::new(8, 8, 3);
        for pixel in map.data.chunks_mut(3) {
            pixel.copy_from_slice(&[32768, 45000, 50000]);
        }
        let length = |p: &[u16]| {
            let v = |x: u16| f32::from(x) / 65535.0 * 2.0 - 1.0;
            (v(p[0]).powi(2) + v(p[1]).powi(2) + v(p[2]).powi(2)).sqrt()
        };
        let how = How {
            flip: true,
            ..How::default()
        };
        let out = made(&map, None, &how);
        assert!(out.data[1] < 32768);
        assert!((length(out.pixel(3, 3)) - 1.0).abs() < 1e-3);
        // A detail that looks the other way in green adds up all the same.
        let same = made(&map, Some((&map, false)), &How::default());
        let turned = normals::flipped(&map);
        let turned = made(&map, Some((&turned, true)), &How::default());
        assert_eq!(same.data, turned.data);
        assert!(same.data[1] > out.data[1]);
    }
}
