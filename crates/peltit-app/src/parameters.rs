// SPDX-License-Identifier: Apache-2.0

//! The parameters of the import: the models, their faults and repairs.

use eframe::egui::{self, Ui};
use peltit_i18n::Localizer;
use peltit_mesh::{Fault, Frame, Note, Repair};
use peltit_project::Slot;
use peltit_render::Shading;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};

use crate::asset::{Ask, Asset, file_name, slot_key};
use crate::{bake_card, material_card, tour, uv_card};

fn fault_key(fault: Fault) -> &'static str {
    match fault {
        Fault::NotFinite => "fault-not-finite",
        Fault::Empty => "fault-empty",
        Fault::Double => "fault-double",
        Fault::ManyOnEdge => "fault-many-on-edge",
        Fault::Turned => "fault-turned",
        Fault::Inside => "fault-inside",
        Fault::Unjoined => "fault-unjoined",
        Fault::NoNormals => "fault-no-normals",
        Fault::NoUv => "fault-no-uv",
    }
}

fn note_key(note: Note) -> &'static str {
    match note {
        Note::NotTriangles => "note-not-triangles",
        Note::Animations => "note-animations",
        Note::ManyBones => "note-many-bones",
        Note::SkinDropped => "note-skin-dropped",
    }
}

/// A number with its thousands apart.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(d);
    }
    out
}

/// A row that wraps, with what is low in the middle of what is high.
pub fn row<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let usual = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = 34.0;
    let out = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.y = usual;
        body(ui)
    });
    ui.spacing_mut().interact_size.y = usual;
    out
}

pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                controls::card(ui, &tr.tr("models-title"), |ui| models(ui, asset, tr));
                // What is looked at now comes first.
                let first = asset.view.shading == Shading::Material
                    && asset.shown == Slot::Low
                    && asset.proposal.is_none();
                if first {
                    controls::card(ui, &tr.tr("material-title"), |ui| {
                        material_card::show(ui, asset, tr);
                    });
                }
                if asset.proposal.is_some() {
                    controls::card(ui, &tr.tr("repair-title"), |ui| proposal(ui, asset, tr));
                } else if asset.visible().is_some() {
                    controls::card(ui, &tr.tr("check-title"), |ui| faults(ui, asset, tr));
                }
                if asset.visible().is_some_and(|m| m.source.frame.is_some())
                    && asset.proposal.is_none()
                {
                    controls::card(ui, &tr.tr("frame-title"), |ui| frame(ui, asset, tr));
                }
                let low = asset.shown == Slot::Low && asset.model(Slot::Low).is_some();
                if low && asset.proposal.is_none() {
                    controls::card(ui, &tr.tr("uv-title"), |ui| uv_card::show(ui, asset, tr));
                    controls::card(ui, &tr.tr("bake-title"), |ui| {
                        bake_card::show(ui, asset, tr)
                    });
                    if !first {
                        controls::card(ui, &tr.tr("material-title"), |ui| {
                            material_card::show(ui, asset, tr);
                        });
                    }
                    controls::card(ui, &tr.tr("levels-title"), |ui| {
                        bake_card::levels(ui, asset, tr);
                    });
                }
            });
        });
}

fn models(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    for slot in Slot::ALL {
        let name = tr.tr(slot_key(slot));
        let source = asset.history.now().source(slot);
        let open = tr.tr_args("model-open-as", &[("slot", &name)]);
        ui.horizontal(|ui| {
            let Some(source) = source else {
                let button = Button::new(&name).icon(Icon::PLUS).kind(Kind::Ghost);
                if ui.add(button).on_hover_text(open).clicked() {
                    asset.ask = Some(Ask::Models(Some(slot)));
                }
                return;
            };
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 72.0).max(60.0);
            let file = file_name(&source.path);
            let row = controls::entry(ui, &name, &file, asset.shown == slot, width);
            if row
                .on_hover_text(source.path.display().to_string())
                .clicked()
            {
                asset.show(slot);
            }
            if controls::icon_button(ui, Icon::FOLDER, &open, false).clicked() {
                asset.ask = Some(Ask::Models(Some(slot)));
            }
            let remove = tr.tr_args("model-remove", &[("slot", &name)]);
            if controls::icon_button(ui, Icon::TRASH, &remove, false).clicked() {
                asset.remove(&ui.ctx().clone(), slot);
            }
        });
        if slot == Slot::Low {
            made_low(ui, asset, tr);
            if asset.model(slot).is_some() {
                others(ui, asset, tr);
            }
        }
        if let Some((_, text)) = &asset.troubles[slot as usize] {
            let tone = controls::palette(ui).danger;
            ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(tone)).wrap());
        }
    }
    for job in &asset.jobs {
        ui.horizontal(|ui| {
            ui.spinner();
            let cancel = tr.tr("dialog-cancel");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if controls::icon_button(ui, Icon::CLOSE, &cancel, false).clicked() {
                    job.cancel();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let text = if job.repair {
                        tr.tr_args("job-repair", &[("file", &job.file())])
                    } else {
                        tr.tr_args("job-read", &[("file", &job.file())])
                    };
                    controls::hint(ui, &text);
                });
            });
        });
    }
    ui.horizontal(|ui| crate::link::button(ui, asset, tr));
    if let Some(model) = asset.visible() {
        let scene = &model.scene;
        let sum = |f: fn(&peltit_mesh::Part) -> usize| scene.parts.iter().map(f).sum::<usize>();
        let morphs = sum(|p| p.morphs.len());
        let size = (model.surface.high - model.surface.low) * 100.0;
        ui.separator();
        let mut lines = vec![
            tr.tr_args("model-triangles", &[("count", &grouped(scene.triangles()))]),
            tr.tr_args(
                "model-points",
                &[("count", &grouped(sum(|p| p.points.len())))],
            ),
            tr.tr_args("model-parts", &[("count", &grouped(scene.parts.len()))]),
            tr.tr_args(
                "model-size",
                &[(
                    "size",
                    &format!("{:.1} × {:.1} × {:.1}", size.x, size.y, size.z),
                )],
            ),
        ];
        if !scene.joints.is_empty() || morphs > 0 {
            lines.push(tr.tr_args(
                "model-bones",
                &[
                    ("bones", &grouped(scene.joints.len())),
                    ("shapes", &grouped(morphs)),
                ],
            ));
        }
        lines.extend(scene.notes.iter().map(|n| tr.tr(note_key(*n))));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for line in lines {
                controls::hint(ui, &line);
            }
        });
    }
}

/// The Low-Poly that is made from the High-Poly: how many triangles it has.
fn made_low(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let project = asset.history.now();
    let made = project.source(Slot::Low);
    let ctx = ui.ctx().clone();
    if let Some(low) = made {
        let Some(now) = low.reduce else { return };
        row(ui, |ui| {
            let name = tr.tr("low-triangles");
            let wanted = uv_card::number(ui, &name, f64::from(now), 4.0..=5e6, 0);
            if let Some(n) = wanted.filter(|_| asset.jobs.is_empty()) {
                asset.make_low(&ctx, n.round() as u32);
            }
        });
        return;
    }
    let Some(high) = asset.model(Slot::High) else {
        return;
    };
    // A hundredth is what artists often end up with.
    let count = (high.scene.triangles() / 100).clamp(500, 50_000);
    let count = count.min(high.scene.triangles() / 2).max(4);
    let button = Button::new(tr.tr("low-make"))
        .icon(Icon::LOD)
        .kind(Kind::Ghost);
    let button = ui.add_enabled(asset.jobs.is_empty(), button);
    if button.on_hover_text(tr.tr("low-make-hint")).clicked() {
        asset.make_low(&ctx, count as u32);
    }
}

/// The other files on the map of the Low-Poly.
fn others(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(source) = asset.history.now().source(Slot::Low) else {
        return;
    };
    for (i, file) in source.more.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (name, width) = (file_name(file), (ui.available_width() - 36.0).max(60.0));
            ui.scope(|ui| {
                ui.set_width(width);
                let label = egui::Label::new(egui::RichText::new(&name).size(13.0)).truncate();
                ui.add(label).on_hover_text(file.display().to_string());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let remove = tr.tr_args("model-remove", &[("slot", &name)]);
                if controls::icon_button(ui, Icon::TRASH, &remove, false).clicked() {
                    let mut more = source.more.clone();
                    more.remove(i);
                    asset.share(&ui.ctx().clone(), more);
                }
            });
        });
    }
    let add = Button::new(tr.tr("model-more"))
        .icon(Icon::PLUS)
        .kind(Kind::Ghost);
    if ui
        .add(add)
        .on_hover_text(tr.tr("model-more-hint"))
        .clicked()
    {
        asset.ask = Some(Ask::More);
    }
}

/// How many triangles have each fault; None when it is a whole part.
fn counts(asset: &Asset) -> Vec<(Fault, Option<usize>)> {
    let mut out: Vec<(Fault, Option<usize>)> = Vec::new();
    for f in asset
        .visible()
        .iter()
        .flat_map(|m| m.findings.iter().flatten())
    {
        let count = (!f.triangles.is_empty()).then_some(f.triangles.len());
        match out.iter_mut().find(|(fault, _)| *fault == f.fault) {
            Some((_, sum)) => {
                *sum = match (*sum, count) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                }
            }
            None => out.push((f.fault, count)),
        }
    }
    out.sort_by_key(|(fault, _)| (!fault.serious(), *fault));
    out
}

fn fault_lines(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let p = controls::palette(ui);
    for (fault, count) in counts(asset) {
        let name = tr.tr(fault_key(fault));
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
            let tone = if fault.serious() {
                p.warning
            } else {
                p.text_muted
            };
            let icon = if fault.serious() {
                Icon::WARN
            } else {
                Icon::INFO
            };
            icon.paint(ui.painter(), rect, tone);
            match count {
                Some(n) => {
                    let on = asset.view.marked == Some(fault);
                    let count = tr.tr_args("model-triangles", &[("count", &grouped(n))]);
                    let width = ui.available_width();
                    if controls::entry(ui, &name, &count, on, width)
                        .on_hover_text(format!("{name}\n{}", tr.tr("check-show")))
                        .clicked()
                    {
                        asset.view.marked = (!on).then_some(fault);
                    }
                }
                None => {
                    ui.add(egui::Label::new(name).wrap());
                }
            }
        });
    }
}

fn faults(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let model = asset.visible();
    if model.is_some_and(|m| m.findings.iter().all(Vec::is_empty)) {
        let tone = controls::palette(ui).success;
        controls::badge(ui, &tr.tr("check-good"), tone);
        return;
    }
    let repairable = model.is_some_and(crate::asset::Model::repairable);
    let lines = ui.scope(|ui| fault_lines(ui, asset, tr)).response;
    tour::mark(&lines, tour::Target::Faults);
    if repairable {
        let busy = asset.jobs.iter().any(|j| j.repair);
        let button = Button::new(tr.tr("repair-start"))
            .icon(Icon::WELD)
            .kind(Kind::Primary);
        let button = ui.add_enabled(!busy, button);
        tour::mark(&button, tour::Target::Repair);
        if button.clicked() {
            asset.repair(&ui.ctx().clone(), Repair::default());
        }
        controls::hint(ui, &tr.tr("repair-hint"));
    }
}

fn proposal(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(done) = asset.proposal.as_ref().map(|p| p.done) else {
        return;
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        for (key, n) in [
            (tr.tr("repair-joined"), done.joined),
            (tr.tr("repair-removed"), done.removed),
            (tr.tr("repair-turned"), done.turned),
            (tr.tr("repair-normals"), done.normals),
        ] {
            if n > 0 {
                controls::hint(ui, &format!("{key}: {}", grouped(n)));
            }
        }
    });
    if !counts(asset).is_empty() {
        ui.add_space(4.0);
        controls::hint(ui, &tr.tr("repair-left"));
        fault_lines(ui, asset, tr);
    }
    row(ui, |ui| {
        let apply = Button::new(tr.tr("repair-apply"))
            .icon(Icon::CHECK)
            .kind(Kind::Primary);
        let apply = ui.add(apply);
        tour::mark(&apply, tour::Target::Apply);
        if apply.clicked() {
            asset.accept(&ui.ctx().clone());
        }
        if ui.add(Button::new(tr.tr("repair-discard"))).clicked() {
            asset.proposal = None;
            asset.view.marked = None;
        }
    });
}

/// Units and axes of files that do not name them.
fn frame(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(model) = asset.visible() else { return };
    let Some(old) = model.source.frame else {
        return;
    };
    let mut new: Frame = old;
    controls::hint(ui, &tr.tr("frame-hint"));
    row(ui, |ui| {
        for (key, unit) in [
            (tr.tr("unit-m"), 1.0),
            (tr.tr("unit-cm"), 0.01),
            (tr.tr("unit-mm"), 0.001),
            (tr.tr("unit-inch"), 0.0254),
        ] {
            if choice(ui, &key, new.unit == unit) {
                new.unit = unit;
            }
        }
    });
    row(ui, |ui| {
        for (key, z_up) in [(tr.tr("axis-y"), false), (tr.tr("axis-z"), true)] {
            if choice(ui, &key, new.z_up == z_up) {
                new.z_up = z_up;
            }
        }
    });
    if new != old && asset.jobs.is_empty() {
        asset.reframe(&ui.ctx().clone(), new);
    }
}

pub fn choice(ui: &mut Ui, label: &str, on: bool) -> bool {
    let kind = if on { Kind::Primary } else { Kind::Plain };
    ui.add(Button::new(label).kind(kind)).clicked()
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands_stand_apart() {
        for (n, text) in [
            (0, "0"),
            (999, "999"),
            (5_007_792, "5\u{202f}007\u{202f}792"),
        ] {
            assert_eq!(super::grouped(n), text);
        }
    }
}
