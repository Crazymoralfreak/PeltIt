// SPDX-License-Identifier: Apache-2.0

//! The dialog of the export: the engine, the name and the folder, what is
//! wrong with the asset, and what goes out.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use eframe::egui::{self, Ui};
use peltit_engines::{MeshFile, Preset};
use peltit_i18n::Localizer;
use peltit_project::Export as How;
use peltit_texture::File;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::asset::{Ask, Asset, file_name};
use crate::export::{Finding, Fix, Grade, output_text};
use crate::journal::Level;
use crate::parameters::{choice, row};
use crate::tour::{self, Target};
use crate::uv_card::number;

const WIDTH: f32 = 640.0;
/// Whether files can be dragged out of the window; Linux needs GTK for it.
const DRAGS: bool = cfg!(any(windows, target_os = "macos"));

/// What a click in the dialog asks for.
enum Act {
    Mend(Fix),
    MendAll(Vec<Fix>),
    Write,
    Stop,
    Close,
    Folder,
    Show,
    /// The files go to another program under the pointer.
    DragOut,
    KeepPreset,
    PresetFolder,
}

fn file_kind_name(kind: File) -> &'static str {
    match kind {
        File::Png => "PNG",
        File::Tga => "TGA",
        File::Tiff => "TIFF",
        File::Exr => "EXR",
        File::Dds => "DDS",
    }
}

fn line(ui: &mut Ui, finding: &Finding, ready: bool, tr: &Localizer) -> bool {
    let p = controls::palette(ui);
    let (icon, tone) = match finding.grade {
        Grade::Bad => (Icon::WARN, p.danger),
        Grade::Warning => (Icon::WARN, p.warning),
        Grade::Note => (Icon::INFO, p.text_muted),
        Grade::Good => (Icon::CHECK, p.success),
    };
    let mut clicked = false;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
        icon.paint(ui.painter(), rect, tone);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if finding.fix.is_some() {
                let fix = ui.add_enabled(ready, Button::new(tr.tr("export-fix")));
                // Several buttons have the same word on them.
                let name = format!("{}: {}", tr.tr("export-fix"), finding.title);
                ui.ctx()
                    .accesskit_node_builder(fix.id, |n| n.set_label(name));
                clicked = fix.clicked();
            }
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(egui::Label::new(&finding.title).wrap());
                controls::hint(ui, &finding.detail);
            });
        });
    });
    clicked
}

fn field(ui: &mut Ui, label: &str, value: &mut String, width: f32) {
    ui.scope(|ui| {
        let name = controls::hint(ui, label).id;
        let edit = egui::TextEdit::singleline(value).desired_width(width);
        ui.add(edit).labelled_by(name);
    });
}

/// Which engine, the name and the folder.
fn target(ui: &mut Ui, how: &mut How, asset: &Asset, tr: &Localizer, act: &mut Option<Act>) {
    row(ui, |ui| {
        controls::hint(ui, &tr.tr("export-preset"));
        let button = Button::new(&how.preset.name).icon(Icon::DOWN);
        let button = ui.add(button);
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(260.0);
            let own = asset.export.own.iter().filter_map(|o| o.1.as_ref().ok());
            for preset in Preset::known().iter().chain(own) {
                let on = preset.name == how.preset.name;
                if controls::menu_item(ui, &preset.name, on).clicked() {
                    how.preset = preset.clone();
                }
            }
            ui.separator();
            let keep = tr.tr("export-keep-preset");
            if controls::menu_action(ui, Icon::PLUS, &keep, "").clicked() {
                *act = Some(Act::KeepPreset);
            }
            let folder = tr.tr("export-presets-folder");
            if controls::menu_action(ui, Icon::FOLDER, &folder, "").clicked() {
                *act = Some(Act::PresetFolder);
            }
        });
        let mut name = how.name.clone().unwrap_or_else(|| asset.maps_name());
        let before = name.clone();
        field(ui, &tr.tr("export-name"), &mut name, 180.0);
        if name != before {
            how.name = (!name.trim().is_empty()).then_some(name);
        }
    });
    for (file, preset) in &asset.export.own {
        if let Err(reason) = preset {
            let args = [("file", file_name(file)), ("reason", reason.clone())];
            let args = args.each_ref().map(|(k, v)| (*k, v.as_str()));
            let text = tr.tr_args("export-preset-bad", &args);
            let tone = controls::palette(ui).danger;
            ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(tone)).wrap());
        }
    }
    row(ui, |ui| {
        let pick = Button::new(tr.tr("export-folder")).icon(Icon::FOLDER);
        if ui.add(pick).clicked() {
            *act = Some(Act::Folder);
        }
        let folder = how.folder.as_ref().map(|f| f.display().to_string());
        let text = folder.unwrap_or_else(|| tr.tr("export-no-folder"));
        let text = egui::RichText::new(text).size(13.0);
        ui.add(egui::Label::new(text).truncate());
    });
}

/// The parts of a preset that are changed most; the rest is in its file.
fn details(ui: &mut Ui, preset: &mut Preset, files: &[PathBuf], tr: &Localizer) {
    controls::hint(ui, &tr.tr("export-file-kind"));
    row(ui, |ui| {
        for kind in File::ALL {
            let on = preset.file == kind;
            if choice(ui, file_kind_name(kind), on) && !on {
                preset.file = kind;
            }
        }
    });
    let hint = match preset.file {
        File::Exr => Some(tr.tr("export-exr-hint")),
        File::Dds => Some(tr.tr("export-dds-hint")),
        _ => None,
    };
    if let Some(hint) = hint {
        controls::hint(ui, &hint);
    }
    if preset.file.may_be_deep() {
        controls::toggle(ui, &mut preset.deep, &tr.tr("export-deep"));
    }
    controls::toggle(ui, &mut preset.flip_y, &tr.tr("textures-directx"));
    controls::hint(ui, &tr.tr("export-mesh-kind"));
    row(ui, |ui| {
        for (kind, name) in [(MeshFile::Glb, "GLB"), (MeshFile::Obj, "OBJ")] {
            let on = preset.mesh == kind;
            if choice(ui, name, on) && !on {
                preset.mesh = kind;
            }
        }
    });
    if preset.mesh == MeshFile::Obj {
        controls::toggle(ui, &mut preset.z_up, &tr.tr("export-z-up"));
        row(ui, |ui| {
            let now = f64::from(preset.scale);
            if let Some(n) = number(ui, &tr.tr("export-scale"), now, 0.001..=1000.0, 3) {
                preset.scale = n as f32;
            }
        });
    } else {
        controls::hint(ui, &tr.tr("export-glb-hint"));
        controls::toggle(ui, &mut preset.linked, &tr.tr("export-linked"));
    }
    controls::hint(ui, &tr.tr("export-names-hint"));
    let texts = [
        (
            tr.tr("export-of-textures"),
            &mut preset.names.texture,
            &mut preset.folders.textures,
        ),
        (
            tr.tr("export-of-meshes"),
            &mut preset.names.mesh,
            &mut preset.folders.meshes,
        ),
        (
            tr.tr("export-of-materials"),
            &mut preset.names.material,
            &mut preset.folders.materials,
        ),
    ];
    for (title, name, folder) in texts {
        ui.push_id(&title, |ui| {
            row(ui, |ui| {
                field(ui, &title, name, 200.0);
                field(ui, &tr.tr("export-in-folder"), folder, 140.0);
            });
        });
    }
    ui.separator();
    let count = files.len().to_string();
    controls::hint(ui, &tr.tr_args("export-files", &[("count", &count)]));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for file in files {
            let text = file.display().to_string().replace('\\', "/");
            let ends = |o: &&peltit_engines::Output| {
                let stem = file.file_stem().unwrap_or_default().to_string_lossy();
                stem.split('.')
                    .next()
                    .is_some_and(|s| s.ends_with(&format!("_{}", o.end)))
            };
            let label = ui.monospace(text);
            if let Some(output) = preset.textures.iter().find(ends) {
                label.on_hover_text(output_text(output, tr));
            }
        }
    });
}

/// Why the preset cannot be used as it is typed.
fn wrong(how: &How) -> bool {
    how.preset.check().is_err()
}

impl PeltItApp {
    pub(crate) fn export_button(&mut self, ui: &mut Ui) {
        let ready = self.asset.model(peltit_project::Slot::Low).is_some();
        let button = Button::new(self.tr.tr("export-open")).icon(Icon::EXPORT);
        let button = ui.add_enabled(ready, button);
        tour::mark(&button, Target::Export);
        if button.clicked() {
            self.open_export();
        }
    }

    pub(crate) fn export_dialog(&mut self, ctx: &egui::Context) {
        // Another question lies over it.
        if !self.asset.export.open || self.asset.bake.overwrite.is_some() {
            return;
        }
        let tr = &self.tr;
        let (findings, files) = self.asset.look_over(tr);
        let stored = self.asset.export_how();
        let mut how = match self.asset.export.edit.take() {
            Some((of, now)) if of == stored => now,
            // The project has changed under it.
            _ => stored.clone(),
        };
        let mut follow = self.asset.export.follow;
        let asset = &self.asset;
        let busy = asset.unfinished();
        let writing = asset.export.job.is_some();
        let fixes: Vec<Fix> = findings.iter().filter_map(|f| f.fix.clone()).collect();
        // A repair waits for a yes, so it is no part of a round of fixes.
        let at_once: Vec<Fix> = fixes
            .iter()
            .filter(|f| **f != Fix::Repair)
            .cloned()
            .collect();
        let bad = findings
            .iter()
            .filter(|f| f.grade <= Grade::Warning)
            .count();
        let mut act = None;
        let mut acts = None;
        let sound = !wrong(&how);
        let answer = controls::dialog(
            ctx,
            "export",
            &tr.tr("export-title"),
            &tr.tr("dialog-close"),
            WIDTH,
            |ui| {
                target(ui, &mut how, asset, tr, &mut act);
                if wrong(&how) {
                    let tone = controls::palette(ui).danger;
                    let text = egui::RichText::new(tr.tr("export-wrong")).color(tone);
                    ui.add(egui::Label::new(text).wrap());
                }
                let text = match bad {
                    0 => tr.tr("export-fine"),
                    n => tr.tr_args("export-problems", &[("count", &n.to_string())]),
                };
                ui.add_space(4.0);
                controls::hint(ui, &text);
                let list = ui.scope(|ui| {
                    for finding in findings.iter() {
                        ui.separator();
                        if line(ui, finding, !busy && !writing, tr) {
                            act = finding.fix.clone().map(Act::Mend);
                        }
                    }
                    ui.separator();
                });
                tour::mark(&list.response, Target::Findings);
                controls::fold(ui, &tr.tr("export-details"), |ui| {
                    details(ui, &mut how.preset, &files, tr);
                });
                let toggle = controls::toggle(ui, &mut follow, &tr.tr("export-follow"));
                toggle.on_hover_text(tr.tr("export-follow-hint"));
                if let Some(last) = &asset.export.last {
                    ui.add_space(4.0);
                    row(ui, |ui| {
                        let show = Button::new(tr.tr("export-show")).icon(Icon::FOLDER);
                        if ui.add(show).clicked() {
                            act = Some(Act::Show);
                        }
                        if DRAGS && !last.for_dragging().is_empty() {
                            let grip = Button::new(tr.tr("export-drag")).icon(Icon::MOVE);
                            let grip = ui.add(grip).interact(egui::Sense::drag());
                            let grip = grip.on_hover_text(tr.tr("export-drag-hint"));
                            if grip.drag_started() {
                                act = Some(Act::DragOut);
                            }
                        }
                        let count = last.files.len().to_string();
                        let args = [("count", count.as_str())];
                        controls::hint(ui, &tr.tr_args("export-there", &args));
                    });
                }
            },
            |ui| {
                if writing {
                    if ui
                        .add(Button::new(tr.tr("bake-stop")).icon(Icon::STOP))
                        .clicked()
                    {
                        acts = Some(Act::Stop);
                    }
                    ui.spinner();
                    controls::hint(ui, &tr.tr("export-writing"));
                    return;
                }
                if busy {
                    let share = asset.bake.progress().or(asset.uv.progress());
                    ui.spinner();
                    let share = format!("{:.0}", share.unwrap_or(0.0) * 100.0);
                    controls::hint(ui, &tr.tr_args("export-busy", &[("count", &share)]));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if ui.add(Button::new(tr.tr("dialog-close"))).clicked() {
                            acts = Some(Act::Close);
                        }
                    });
                    return;
                }
                let ready = !files.is_empty() && sound;
                let mend = !at_once.is_empty() && bad > 0;
                let write = |ui: &mut Ui, text: String, kind| {
                    let write = Button::new(text).icon(Icon::EXPORT).kind(kind);
                    let write = ui.add_enabled(ready, write);
                    tour::mark(&write, Target::WriteAsset);
                    write.clicked()
                };
                if mend {
                    let all = Button::new(tr.tr("export-fix-all")).kind(Kind::Primary);
                    if ui.add(all).clicked() {
                        acts = Some(Act::MendAll(at_once.clone()));
                    }
                } else if write(ui, tr.tr("export-write"), Kind::Primary) {
                    acts = Some(Act::Write);
                }
                if ui.add(Button::new(tr.tr("dialog-close"))).clicked() {
                    acts = Some(Act::Close);
                }
                if mend {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if write(ui, tr.tr("export-as-is"), Kind::Ghost) {
                            acts = Some(Act::Write);
                        }
                    });
                }
            },
        );
        self.asset.export.follow = follow;
        // A step of the project once the typing is over, not at every letter.
        let typing = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        let act = act.or(acts);
        if how != stored && (!typing || act.is_some()) && !wrong(&how) {
            let new = how.clone();
            self.asset.history.change(|p| p.set_export(Some(new)));
            ctx.request_repaint();
        } else if how != stored {
            self.asset.export.edit = Some((stored, how));
        }
        if answer == DialogAnswer::Dismissed {
            self.asset.export.open = false;
        }
        if let Some(act) = act {
            self.export_act(ctx, act);
        }
    }

    fn export_act(&mut self, ctx: &egui::Context, act: Act) {
        let asset = &mut self.asset;
        match act {
            Act::Mend(fix) => asset.mend(ctx, &fix),
            Act::MendAll(fixes) => asset.mend_all(ctx, &fixes),
            Act::Write => self.write_asset(ctx, false),
            Act::Stop => {
                if let Some(job) = &asset.export.job {
                    job.store(true, Ordering::Relaxed);
                }
            }
            Act::Close => asset.export.open = false,
            Act::Folder => asset.ask = Some(Ask::AssetFolder),
            Act::Show => {
                if let Some(last) = &asset.export.last {
                    peltit_system::open_path(&last.folder);
                }
            }
            Act::DragOut => {
                let files = asset.export.last.as_ref().map(|l| l.for_dragging());
                self.drag_out = files.unwrap_or_default();
            }
            Act::KeepPreset => self.keep_preset(),
            Act::PresetFolder => {
                if let Some(folder) = self.paths.as_ref().map(|p| p.engines_dir()) {
                    let _ = std::fs::create_dir_all(&folder);
                    peltit_system::open_path(&folder);
                }
            }
        }
    }

    /// Writes the preset of now beside those of the user.
    pub(crate) fn keep_preset(&mut self) {
        let Some(folder) = self.paths.as_ref().map(|p| p.engines_dir()) else {
            return;
        };
        let mut how = self.asset.export_how();
        let file = own_name(&mut how.preset, &folder);
        let done = std::fs::create_dir_all(&folder).map_err(|e| e.to_string());
        let text = how.preset.to_toml();
        let done = done.and_then(|()| {
            peltit_texture::write_bytes(&file, text.as_bytes()).map_err(|e| e.to_string())
        });
        match done {
            Ok(()) => {
                let args = [("name", how.preset.name.as_str())];
                let text = self.tr.tr_args("export-preset-kept", &args);
                self.asset.history.change(|p| p.set_export(Some(how)));
                self.read_presets();
                self.say(Level::Info, text);
            }
            Err(reason) => {
                let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                self.say(Level::Error, text);
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl PeltItApp {
    /// Hands the files over to the system, which leads the pointer from now
    /// on and comes back once they are dropped.
    pub(crate) fn drag_files_out(&mut self, frame: &eframe::Frame) {
        let files = std::mem::take(&mut self.drag_out);
        if files.is_empty() {
            return;
        }
        let icon = include_bytes!("../../peltit/icons/32x32.png").to_vec();
        let done = drag::start_drag(
            frame,
            drag::DragItem::Files(files),
            drag::Image::Raw(icon),
            |_, _| {},
            drag::Options::default(),
        );
        self.dragged_out = true;
        if let Err(e) = done {
            let text = self
                .tr
                .tr_args("export-drag-failed", &[("reason", &e.to_string())]);
            self.say(Level::Error, text);
        }
    }
}

/// Gives the preset a name that no other has, and says its file.
fn own_name(preset: &mut Preset, folder: &Path) -> PathBuf {
    let known: Vec<String> = Preset::known().into_iter().map(|p| p.name).collect();
    let base = preset.name.clone();
    let mut n = 2;
    loop {
        let stem = peltit_engines::safe_name(&preset.name, peltit_engines::Engine::Unreal);
        let file = folder.join(format!("{stem}.toml"));
        if !known.contains(&preset.name) && !file.exists() {
            return file;
        }
        preset.name = format!("{base} {n}");
        n += 1;
    }
}
