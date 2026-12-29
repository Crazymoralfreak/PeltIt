// SPDX-License-Identifier: Apache-2.0

//! The tool that makes any texture larger with a neural network.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eframe::egui::{self, TextureHandle, Ui};
use peltit_ai::{Enlarge, Fault, Holds, Quality};
use peltit_i18n::Localizer;
use peltit_texture::{Image, normals};
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::ai_page::fault_text;
use crate::asset::{Ask, file_name};
use crate::bake::own_file;
use crate::journal::Level;
use crate::parameters::{choice, row};
use crate::runs::News;

const SMALL: u32 = 512;

/// A picture that was made larger.
pub struct Done {
    how: Enlarge,
    image: Arc<Image>,
    /// The same part of both, to look at.
    parts: [egui::ColorImage; 2],
}

pub enum Told {
    Read(PathBuf, Result<Arc<Image>, String>),
    Done(Result<Box<Done>, Fault>),
}

struct Job {
    cancelled: Arc<AtomicBool>,
    done: Arc<AtomicU32>,
}

pub struct EnlargeTool {
    path: PathBuf,
    image: Option<Arc<Image>>,
    how: Enlarge,
    job: Option<Job>,
    failed: Option<String>,
    done: Option<(Enlarge, Arc<Image>, [TextureHandle; 2])>,
}

impl Drop for EnlargeTool {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

/// The middle of `image`, `side` pixels wide, drawn with `times` as many.
fn part(image: &Image, side: u32, times: u32) -> egui::ColorImage {
    let (w, h) = (image.width.min(side), image.height.min(side));
    let (x0, y0) = ((image.width - w) / 2, (image.height - h) / 2);
    let mut cut = Image::new(w * times, h * times, image.channels);
    let step = usize::from(image.channels);
    let wide = (w * times) as usize;
    for (i, to) in cut.data.chunks_exact_mut(step).enumerate() {
        let (x, y) = ((i % wide) as u32 / times, (i / wide) as u32 / times);
        to.copy_from_slice(image.pixel(x0 + x, y0 + y));
    }
    let (w, h, pixels) = cut.preview(SMALL);
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels)
}

impl EnlargeTool {
    fn body(&mut self, ui: &mut Ui, tr: &Localizer, ready: [bool; 2]) {
        let p = controls::palette(ui);
        ui.label(file_name(&self.path));
        if let Some(text) = &self.failed {
            let text = egui::RichText::new(text).color(p.danger);
            ui.add(egui::Label::new(text).wrap());
        }
        let Some(image) = &self.image else {
            if self.failed.is_none() {
                ui.spinner();
            }
            return;
        };
        let size = |w: u32, h: u32| format!("{w} × {h}");
        let times = self.how.times;
        let after = size(image.width * times, image.height * times);
        controls::hint(
            ui,
            &format!("{} → {after}", size(image.width, image.height)),
        );
        if let Some((_, _, [before, after])) = &self.done {
            ui.horizontal(|ui| {
                for (texture, name) in [
                    (before, tr.tr("normals-before")),
                    (after, tr.tr("normals-after")),
                ] {
                    ui.vertical(|ui| {
                        let picture = egui::Image::new(texture);
                        let picture = picture.fit_to_exact_size(egui::Vec2::splat(200.0));
                        ui.add(picture.corner_radius(peltit_ui_kit::RADIUS).alt_text(&name));
                        controls::hint(ui, &name);
                    });
                }
            });
        }
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            row(ui, |ui| {
                controls::hint(ui, &tr.tr("enlarge-times"));
                for times in [2, 4] {
                    if choice(ui, &format!("{times}×"), self.how.times == times) {
                        self.how.times = times;
                    }
                }
            });
            row(ui, |ui| {
                controls::hint(ui, &tr.tr("enlarge-quality"));
                for ((quality, name), there) in [
                    (Quality::Fast, tr.tr("enlarge-fast")),
                    (Quality::Fine, tr.tr("enlarge-fine")),
                ]
                .into_iter()
                .zip(ready)
                {
                    ui.add_enabled_ui(there, |ui| {
                        if choice(ui, &name, self.how.quality == quality) {
                            self.how.quality = quality;
                        }
                    });
                }
            });
            let mut normal = self.how.holds == Holds::Normals;
            controls::toggle(ui, &mut normal, &tr.tr("enlarge-normals"));
            self.how.holds = if normal {
                Holds::Normals
            } else {
                Holds::Values
            };
            controls::toggle(ui, &mut self.how.wraps, &tr.tr("enlarge-wraps"));
        });
        if let Some(job) = &self.job {
            let share = job.done.load(Ordering::Relaxed) as f32 / 1000.0;
            ui.add(
                egui::ProgressBar::new(share)
                    .desired_height(8.0)
                    .fill(p.accent),
            );
        }
    }

    /// Nothing is read or made just now.
    #[cfg(test)]
    pub fn is_settled(&self) -> bool {
        self.job.is_none() && (self.image.is_some() || self.failed.is_some())
    }

    /// Whether the picture is that of the settings of now.
    pub fn is_done(&self) -> bool {
        self.done.as_ref().is_some_and(|d| d.0 == self.how)
    }
}

impl PeltItApp {
    /// Opens the tool, or says what must be downloaded for it.
    pub(crate) fn enlarge_picked(&mut self, ctx: &egui::Context, file: PathBuf) {
        let ready = [Quality::Fast, Quality::Fine].map(|q| self.networks.ready(q.item()));
        self.enlarge = Some(EnlargeTool {
            path: file.clone(),
            image: None,
            how: Enlarge {
                times: 2,
                quality: if ready[0] || !ready[1] {
                    Quality::Fast
                } else {
                    Quality::Fine
                },
                holds: Holds::Values,
                wraps: false,
                cpu: false,
            },
            job: None,
            failed: None,
            done: None,
        });
        self.runs.aside(ctx, move || {
            let image = std::panic::catch_unwind(|| Image::read(&file));
            let image = match image {
                Ok(done) => done.map(Arc::new).map_err(|e| e.to_string()),
                Err(_) => Err("internal error".to_owned()),
            };
            News::Enlarged(Told::Read(file, image))
        });
    }

    pub(crate) fn enlarge_told(&mut self, ctx: &egui::Context, told: Told) {
        let Some(tool) = &mut self.enlarge else {
            return;
        };
        match told {
            // Another file may be open by now.
            Told::Read(path, _) if path != tool.path => {}
            Told::Read(_, Ok(image)) => {
                let blue = normals::guess(&image).is_some_and(|g| g.sure > 0.3);
                if blue {
                    tool.how.holds = Holds::Normals;
                }
                tool.image = Some(image);
            }
            Told::Read(_, Err(reason)) => {
                tool.failed = Some(self.tr.tr_args("bake-error-image", &[("reason", &reason)]));
            }
            Told::Done(done) => {
                tool.job = None;
                match done {
                    Ok(done) => {
                        let look = egui::TextureOptions::LINEAR;
                        let load = |i| ctx.load_texture("enlarge", i, look);
                        tool.done = Some((done.how, done.image, done.parts.map(load)));
                    }
                    Err(Fault::Cancelled) => {}
                    Err(e) => tool.failed = Some(fault_text(&e, &self.tr)),
                }
            }
        }
    }

    fn start_enlarge(&self, ctx: &egui::Context, tool: &mut EnlargeTool) {
        let Some(image) = tool.image.clone() else {
            return;
        };
        let job = Job {
            cancelled: Arc::default(),
            done: Arc::default(),
        };
        let (cancelled, share) = (Arc::clone(&job.cancelled), Arc::clone(&job.done));
        tool.job = Some(job);
        tool.failed = None;
        let (ai, how, wake) = (Arc::clone(&self.networks.ai), tool.how, ctx.clone());
        self.runs.aside(ctx, move || {
            let progress = |x: f32| {
                if x >= 0.0 {
                    share.store((x * 1000.0) as u32, Ordering::Relaxed);
                    wake.request_repaint();
                }
                !cancelled.load(Ordering::Relaxed)
            };
            let done = ai.enlarge(&image, how, &progress).map(|large| {
                let side = 128;
                let parts = [
                    part(&image, side, how.times),
                    part(&large, side * how.times, 1),
                ];
                Box::new(Done {
                    how,
                    image: Arc::new(large),
                    parts,
                })
            });
            News::Enlarged(Told::Done(done))
        });
    }

    pub(crate) fn enlarge_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut tool) = self.enlarge.take() else {
            return;
        };
        let tr = &self.tr;
        let ready = [Quality::Fast, Quality::Fine].map(|q| self.networks.ready(q.item()));
        let can = tool.image.is_some() && ready[usize::from(tool.how.quality == Quality::Fine)];
        let (runs, done) = (tool.job.is_some(), tool.is_done());
        let (mut go, mut save, mut stop, mut no) = (false, false, false, false);
        let answer = controls::dialog(
            ctx,
            "enlarge-tool",
            &tr.tr("enlarge-title"),
            &tr.tr("dialog-close"),
            560.0,
            |ui| tool.body(ui, tr, ready),
            |ui| {
                if runs {
                    stop = ui.add(Button::new(tr.tr("bake-stop"))).clicked();
                    return;
                }
                if done {
                    let button = Button::new(tr.tr("normals-save")).kind(Kind::Primary);
                    save = ui.add(button).clicked();
                } else {
                    let button = Button::new(tr.tr("enlarge-go")).kind(Kind::Primary);
                    let button = ui.add_enabled(can, button);
                    go = button
                        .on_disabled_hover_text(tr.tr("enlarge-needs"))
                        .clicked();
                }
                let cancel = Button::new(tr.tr("dialog-cancel")).kind(Kind::Ghost);
                no = ui.add(cancel).clicked();
            },
        );
        if go {
            self.start_enlarge(ctx, &mut tool);
        }
        if save {
            self.asset.ask = Some(Ask::EnlargeAs);
        }
        if stop && let Some(job) = &tool.job {
            job.cancelled.store(true, Ordering::Relaxed);
        }
        if !no && answer == DialogAnswer::Open {
            self.enlarge = Some(tool);
        }
    }

    pub(crate) fn enlarge_name(&self) -> String {
        let tool = self.enlarge.as_ref();
        let stem = tool.and_then(|t| t.path.file_stem()).unwrap_or_default();
        let times = tool.map_or(2, |t| t.how.times);
        format!("{}_{times}x.png", stem.to_string_lossy())
    }

    pub(crate) fn enlarge_save(&mut self, ctx: &egui::Context, mut file: PathBuf) {
        if !file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            file.as_mut_os_string().push(".png");
        }
        let Some(tool) = &self.enlarge else { return };
        let mut read = self.asset.read_files();
        read.push(tool.path.clone());
        if own_file([&file].into_iter(), &read).is_some() {
            let name = file_name(&file);
            let text = self.tr.tr_args("bake-write-own", &[("file", &name)]);
            self.say(Level::Error, text);
            return;
        }
        let Some((how, image, _)) = &tool.done else {
            return;
        };
        let (image, deep) = (Arc::clone(image), how.holds == Holds::Normals);
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = image.write_png(&file, deep).map(|()| 1);
            let done = done.map_err(|e| format!("{}: {e}", file_name(&file)));
            let folder = file.parent().unwrap_or(Path::new("")).to_owned();
            let _ = send.send(crate::asset::News::MapsWritten(folder, done));
            wake.request_repaint();
        });
        self.enlarge = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_parts_show_the_same_place() {
        let mut image = Image::new(300, 200, 1);
        let place = 100 * 300 + 150;
        image.data[place] = u16::MAX;
        let small = part(&image, 128, 2);
        assert_eq!(small.resolution(), [256, 256]);
        assert_eq!(small.pixels()[128 * 256 + 128].r(), 255);
        assert_eq!(part(&Image::new(20, 10, 3), 128, 2).resolution(), [40, 20]);
    }
}
