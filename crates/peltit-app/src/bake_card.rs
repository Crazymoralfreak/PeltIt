// SPDX-License-Identifier: Apache-2.0

//! The settings of the maps in the panel of parameters, and how the last
//! bake went.

use eframe::egui::{self, Ui};
use peltit_bake::{Error, From, Kind as Holds, Map, Match, Reach, Settings, Transfer};
use peltit_i18n::Localizer;
use peltit_project::{Levels, Slot};
use peltit_render::Shading;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind, fold};

use crate::ai_page::missing_text;
use crate::asset::{Ask, Asset, file_name, slot_key};
use crate::bake::{Shown, Trouble, match_key};
use crate::brush::Brush;
use crate::parameters::{choice, grouped, row};
use crate::tour::{self, Target};
use crate::uv_card::{chooser, number};

/// More of the pixels than this without a hit is worth a word.
const FEW: f32 = 0.0005;

pub fn map_name(map: Map, tr: &Localizer) -> String {
    match map {
        Map::Normal => tr.tr("map-normal"),
        Map::WorldNormal => tr.tr("map-world-normal"),
        Map::Ao => tr.tr("map-ao"),
        Map::Curvature => tr.tr("map-curvature"),
        Map::Cavity => tr.tr("map-cavity"),
        Map::Thickness => tr.tr("map-thickness"),
        Map::Id => tr.tr("map-id"),
        Map::Position => tr.tr("map-position"),
        Map::Color => tr.tr("map-color"),
    }
}

pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(old) = asset.history.now().bake().cloned() else {
        controls::hint(ui, &tr.tr("bake-hint"));
        if asset.model(Slot::High).is_none() {
            controls::hint(ui, &tr.tr("bake-no-high"));
        }
        let start = Button::new(tr.tr("bake-start"))
            .icon(Icon::BAKE)
            .kind(Kind::Primary);
        let busy = asset.bake.progress().is_some();
        if ui.add_enabled(!busy && asset.can_bake(), start).clicked() {
            asset.start_bake(false);
        }
        return;
    };
    results(ui, asset, tr);
    ui.separator();
    let mut new = old.clone();
    maps(ui, asset, tr, &mut new);
    quality(ui, tr, &mut new);
    fold(ui, &tr.tr("bake-rays-title"), |ui| {
        rays(ui, asset, tr, &mut new)
    });
    fold(ui, &tr.tr("bake-soft-title"), |ui| {
        soft(ui, asset, tr, &mut new);
    });
    fold(ui, &tr.tr("bake-skip-title"), |ui| {
        skip(ui, asset, tr, &mut new)
    });
    fold(ui, &tr.tr("bake-transfer-title"), |ui| {
        transfers(ui, asset, tr, &mut new);
    });
    if asset.model(Slot::Decals).is_some() {
        fold(ui, &tr.tr("bake-decals-title"), |ui| {
            decals(ui, asset, tr, &mut new);
        });
    }
    if new != old {
        asset.history.change(|p| p.set_bake(Some(new)));
    }
    ui.separator();
    row(ui, |ui| {
        let ready = asset.bake.done.as_ref().is_some_and(|d| !d.draft) && !asset.bake.writing;
        let save = Button::new(tr.tr("bake-write")).icon(Icon::EXPORT);
        let save = ui.add_enabled(ready, save);
        let save = save.on_disabled_hover_text(tr.tr("bake-write-draft"));
        if save.clicked() {
            asset.ask = Some(Ask::Maps);
        }
        let batch = Button::new(tr.tr("batch-open")).icon(Icon::BATCH);
        if ui
            .add(batch)
            .on_hover_text(tr.tr("batch-open-hint"))
            .clicked()
        {
            asset.to_batch = true;
        }
    });
}

fn trouble_text(asset: &Asset, tr: &Localizer) -> Option<String> {
    Some(match asset.bake.trouble.as_ref()? {
        Trouble::Unwrap => tr.tr("bake-error-unwrap"),
        Trouble::Model(slot) => {
            let slot = tr.tr(slot_key(*slot));
            tr.tr_args("bake-error-model", &[("slot", &slot)])
        }
        Trouble::Bake(e) => error_text(e, tr),
    })
}

pub fn error_text(e: &Error, tr: &Localizer) -> String {
    match e {
        Error::NoUv => tr.tr("bake-error-no-uv"),
        Error::NoSurface => tr.tr("bake-error-no-surface"),
        Error::Cage => tr.tr("bake-error-cage"),
        Error::Cancelled => tr.tr("bake-error-cancelled"),
        Error::Image(e) => tr.tr_args("bake-error-image", &[("reason", &e.to_string())]),
        Error::NoCleaner => missing_text(peltit_ai::catalog::OIDN, tr),
        Error::Gpu(e) => tr.tr_args("bake-error-other", &[("reason", e)]),
    }
}

/// A line about what went wrong.
fn warning(ui: &mut Ui, text: &str) {
    let p = controls::palette(ui);
    let text = egui::RichText::new(text).size(13.0).color(p.warning);
    ui.add(egui::Label::new(text).wrap());
}

/// What is not the same in the bake that is compared with.
fn compared(ui: &mut Ui, asset: &Asset, now: &peltit_bake::Baked, tr: &Localizer) {
    let old = asset
        .bake
        .compared()
        .and_then(|k| k.baked(asset.bake.level));
    let Some(old) = old else {
        return;
    };
    controls::hint(ui, &tr.tr("bake-compared"));
    let share = |b: &peltit_bake::Baked| format!("{:.2}%", b.report.total().good() * 100.0);
    let mut lines = vec![
        (tr.tr("bake-compared-hits"), share(old), share(now)),
        (
            tr.tr("bake-compared-time"),
            format!("{:.1}", old.report.seconds),
            format!("{:.1}", now.report.seconds),
        ),
    ];
    lines.extend(differences(&old.settings, &now.settings, tr));
    for (name, before, after) in lines {
        ui.label(format!("{name}: {before} → {after}"));
    }
}

/// The settings that differ, with what they were and are.
fn differences(a: &Settings, b: &Settings, tr: &Localizer) -> Vec<(String, String, String)> {
    let yes = |on: bool| {
        if on {
            tr.tr("bake-yes")
        } else {
            tr.tr("bake-no")
        }
    };
    let number = |n: u32| n.to_string();
    let part = |x: f32| format!("{x:.2}");
    let reach =
        |r: Option<f32>| r.map_or_else(|| tr.tr("bake-auto"), |r| format!("{:.1}", r * 100.0));
    let maps = |s: &Settings| {
        let names: Vec<String> = s.maps.iter().map(|m| map_name(*m, tr)).collect();
        names.join(", ")
    };
    let green = |s: &Settings| if s.flip_y { "DirectX" } else { "OpenGL" }.to_owned();
    let rays = |s: &Settings| match s.reach {
        Some(r) => format!("{:.2} / {:.2}", r.front * 100.0, r.back * 100.0),
        None => tr.tr("bake-auto"),
    };
    let show = |s: &Settings| {
        [
            (tr.tr("bake-maps"), maps(s)),
            (tr.tr("textures-size"), number(s.size)),
            (tr.tr("bake-samples"), number(s.samples)),
            (tr.tr("bake-padding"), number(s.padding)),
            (tr.tr("bake-compared-reach"), rays(s)),
            (tr.tr("bake-match"), tr.tr(match_key(s.matching))),
            (tr.tr("bake-cull"), yes(s.cull)),
            (tr.tr("bake-green"), green(s)),
            (tr.tr("bake-rays"), number(s.rays)),
            (tr.tr("bake-adaptive"), yes(s.adaptive)),
            (tr.tr("bake-ao-reach"), reach(s.ao_reach)),
            (tr.tr("bake-ao-alone"), yes(s.ao_alone)),
            (tr.tr("bake-curvature-reach"), reach(s.curvature_reach)),
            (tr.tr("bake-curvature-strength"), part(s.curvature_strength)),
            (tr.tr("bake-cavity-reach"), reach(s.cavity_reach)),
            (tr.tr("bake-cavity-strength"), part(s.cavity_strength)),
            (tr.tr("bake-thickness-reach"), reach(s.thickness_reach)),
            (tr.tr("bake-id-object"), yes(s.id_by_object)),
            (tr.tr("bake-cpu"), yes(s.cpu)),
        ]
    };
    let pairs = show(a).into_iter().zip(show(b));
    let mut out: Vec<_> = pairs
        .filter(|(old, new)| old.1 != new.1)
        .map(|((name, old), (_, new))| (name, old, new))
        .collect();
    // These are lists or drawn by hand: only that they differ can be said.
    let others = [
        (tr.tr("bake-brush"), a.paint != b.paint),
        (
            tr.tr("bake-skip-title"),
            a.skip_materials != b.skip_materials || a.skip_objects != b.skip_objects,
        ),
        (tr.tr("bake-transfer-title"), a.transfers != b.transfers),
        (tr.tr("bake-decals-title"), a.decal != b.decal),
    ];
    let changed = others.into_iter().filter(|o| o.1);
    out.extend(changed.map(|(name, _)| (name, "…".to_owned(), "…".to_owned())));
    out
}

/// How the last bake went and what to do about it.
fn results(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let p = controls::palette(ui);
    if asset.bake.progress().is_some() {
        let text = if asset.bake.drafting() {
            tr.tr("bake-working-draft")
        } else {
            tr.tr("bake-working")
        };
        ui.horizontal(|ui| {
            ui.spinner();
            controls::hint(ui, &text);
        });
    }
    if let Some(text) = trouble_text(asset, tr) {
        let text = egui::RichText::new(text).size(13.0).color(p.danger);
        ui.add(egui::Label::new(text).wrap());
    }
    let Some(done) = asset.bake.done.clone() else {
        if asset.bake.progress().is_none() && asset.bake.trouble.is_none() {
            controls::hint(ui, &tr.tr("bake-ready"));
        }
        return;
    };
    let Some(baked) = done.baked(asset.bake.level) else {
        return;
    };
    let report = &baked.report;
    let total = report.total();
    let good = total.good();
    let share = |x: f32| {
        let x = x * 100.0;
        // Never "0%" for something, nor "100%" for less than all.
        format!("{:.*}", if (0.1..99.9).contains(&x) { 1 } else { 2 }, x)
    };
    row(ui, |ui| {
        let missed = total.missed as f32 / total.pixels.max(1) as f32;
        let tone = if missed > FEW { p.warning } else { p.success };
        let whole = if total.missed == 0 {
            "100".to_owned()
        } else {
            share(good.min(0.9999))
        };
        controls::badge(ui, &tr.tr_args("bake-good", &[("share", &whole)]), tone);
        if done.draft {
            controls::badge(ui, &tr.tr("maps-draft"), p.text_muted);
        }
    });
    let seconds = format!("{:.1}", report.seconds);
    let by = report.card.clone().unwrap_or_else(|| tr.tr("bake-by-cpu"));
    controls::hint(
        ui,
        &tr.tr_args("bake-time", &[("seconds", &seconds), ("by", &by)]),
    );
    compared(ui, asset, baked, tr);
    if asset.bake_is_stale() {
        warning(ui, &tr.tr("bake-stale"));
    }
    if let Some(reason) = &report.fallback {
        warning(ui, &tr.tr_args("bake-fallback", &[("reason", reason)]));
    }
    if let Some(reason) = &report.noisy {
        warning(ui, &tr.tr_args("bake-noisy", &[("reason", reason)]));
    }
    if baked.input.high.is_none() {
        controls::hint(ui, &tr.tr("bake-from-low"));
    }
    let over = asset.uv.done.as_ref();
    let over = over.map_or(0, |d| d.layout.over.iter().filter(|o| **o).count());
    if over > 0 {
        let count = over.to_string();
        warning(ui, &tr.tr_args("bake-over", &[("count", &count)]));
    }
    let alone: Vec<&str> = report
        .parts
        .iter()
        .filter(|t| t.alone)
        .map(|t| t.name.as_str())
        .collect();
    if !alone.is_empty() {
        let names = short_list(&alone);
        warning(ui, &tr.tr_args("bake-alone", &[("names", &names)]));
        if ui.add(Button::new(tr.tr("bake-match-any"))).clicked() {
            asset.change_bake(|s| s.matching = Match::All);
            asset.start_bake(true);
        }
    }
    let missed = total.missed as f32 / total.pixels.max(1) as f32;
    if missed > FEW {
        let mut worst: Vec<_> = report.parts.iter().filter(|t| t.missed > 0).collect();
        worst.sort_by(|a, b| a.good().total_cmp(&b.good()));
        let names: Vec<&str> = worst.iter().map(|t| t.name.as_str()).collect();
        let args = [("share", share(missed)), ("names", short_list(&names))];
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        warning(ui, &tr.tr_args("bake-missed", &args));
    } else if total.far as f32 > total.pixels as f32 * 0.01 {
        warning(ui, &tr.tr("bake-far"));
    } else {
        return;
    }
    let fits = asset.fitting().is_some() && asset.bake.level == 0;
    row(ui, |ui| {
        if ui
            .add(Button::new(tr.tr("bake-show")).icon(Icon::HEAT))
            .clicked()
        {
            asset.bake.shown = Shown::Heat;
            asset.view.shading = Shading::Skin;
        }
        // A cage of the user tells the distance.
        if asset.model(Slot::Cage).is_none() {
            let more = ui.add(Button::new(tr.tr("bake-farther")).icon(Icon::CAGE));
            tour::mark(&more, Target::Reach);
            if more.on_hover_text(tr.tr("bake-farther-hint")).clicked() {
                asset.extend_reach();
            }
        }
        let brush = Button::new(tr.tr("bake-brush")).icon(Icon::BRUSH);
        if ui.add_enabled(fits, brush).clicked() {
            asset.show(Slot::Low);
            asset.bake.shown = Shown::Heat;
            asset.view.shading = Shading::Skin;
            asset.uv.cutting = false;
            asset.bake.brush.get_or_insert_with(Brush::default);
        }
    });
}

/// The first few of many names.
fn short_list(names: &[&str]) -> String {
    let mut out = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
    if names.len() > 3 {
        out.push_str(", …");
    }
    out
}

pub fn maps(ui: &mut Ui, asset: &Asset, tr: &Localizer, new: &mut Settings) {
    controls::hint(ui, &tr.tr("bake-maps"));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for map in Map::ALL {
            let mut on = new.maps.contains(&map);
            if !controls::toggle(ui, &mut on, &map_name(map, tr)).changed() {
                continue;
            }
            new.maps.retain(|m| *m != map);
            if on {
                new.maps.push(map);
                let place = |m: &Map| Map::ALL.iter().position(|a| a == m);
                new.maps.sort_by_key(place);
            }
        }
    });
    let colours = |slot| {
        let scene = asset.model(slot).map(|m| &m.scene);
        scene.is_some_and(|s| s.parts.iter().any(|p| !p.colors.is_empty()))
    };
    if new.maps.contains(&Map::Color) && !colours(Slot::High) && !colours(Slot::Low) {
        controls::hint(ui, &tr.tr("bake-no-colours"));
    }
}

pub fn quality(ui: &mut Ui, tr: &Localizer, new: &mut Settings) {
    row(ui, |ui| {
        let sizes = [512, 1024, 2048, 4096, 8192, 16384];
        if let Some(size) = chooser(ui, &tr.tr("uv-size"), new.size, &sizes) {
            new.padding = (new.padding * size / new.size).clamp(1, 256);
            new.size = size;
        }
    });
    row(ui, |ui| {
        controls::hint(ui, &tr.tr("bake-samples"));
        for n in [1u32, 2, 4] {
            if choice(ui, &format!("{n}×{n}"), new.samples == n) {
                new.samples = n;
            }
        }
    });
    row(ui, |ui| {
        controls::hint(ui, &tr.tr("bake-green"));
        for (text, flip) in [
            (tr.tr("bake-green-gl"), false),
            (tr.tr("bake-green-dx"), true),
        ] {
            if choice(ui, &text, new.flip_y == flip) {
                new.flip_y = flip;
            }
        }
    });
    row(ui, |ui| {
        let all = [0, 2, 4, 8, 16, 32, 64, 128];
        if let Some(padding) = chooser(ui, &tr.tr("bake-padding"), new.padding, &all) {
            new.padding = padding;
        }
    });
}

/// A distance in centimetres, or found by the program.
fn distance(ui: &mut Ui, name: &str, [auto, unit]: [&str; 2], value: &mut Option<f32>) {
    let mut own = value.is_some();
    row(ui, |ui| {
        if controls::toggle(ui, &mut own, name).changed() {
            *value = own.then_some(0.05);
        }
        match value {
            Some(v) => {
                let now = f64::from(*v) * 100.0;
                if let Some(cm) = number(ui, unit, now, 0.0001..=1e6, 3) {
                    *v = (cm / 100.0) as f32;
                }
            }
            None => {
                controls::hint(ui, auto);
            }
        }
    });
}

pub fn rays(ui: &mut Ui, asset: &Asset, tr: &Localizer, new: &mut Settings) {
    if asset.model(Slot::Cage).is_some() {
        controls::hint(ui, &tr.tr("bake-with-cage"));
    }
    let last = asset.bake.done.as_ref().and_then(|d| d.baked(0));
    let last = last.map(|b| b.report.reach);
    let mut own = new.reach.is_some();
    if controls::toggle(ui, &mut own, &tr.tr("bake-own-reach")).changed() {
        let size = asset.low().map_or(1.0, |m| m.surface.sphere().1 as f32);
        let usual = Reach {
            front: size * 0.02,
            back: size * 0.02,
        };
        new.reach = own.then(|| last.unwrap_or(usual));
    }
    if let Some(reach) = &mut new.reach {
        for (name, v) in [
            (tr.tr("bake-front"), &mut reach.front),
            (tr.tr("bake-back"), &mut reach.back),
        ] {
            row(ui, |ui| {
                let now = f64::from(*v) * 100.0;
                if let Some(cm) = number(ui, &name, now, 0.0001..=1e6, 3) {
                    *v = (cm / 100.0) as f32;
                }
            });
        }
    }
    controls::hint(ui, &tr.tr("bake-match"));
    row(ui, |ui| {
        for how in [Match::All, Match::Name, Match::Material] {
            if choice(ui, &tr.tr(match_key(how)), new.matching == how) {
                new.matching = how;
            }
        }
    });
    if new.matching == Match::Name {
        controls::hint(ui, &tr.tr("bake-match-name-hint"));
    }
    controls::toggle(ui, &mut new.cull, &tr.tr("bake-cull"));
    controls::toggle(ui, &mut new.cpu, &tr.tr("bake-cpu"));
}

/// Clean maps from fewer rays, or the way to get what makes them.
pub fn clean(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, new: &mut Settings) {
    let there = asset.bake.can_clean;
    // It can always be turned off.
    ui.add_enabled_ui(there || new.denoise, |ui| {
        controls::toggle(ui, &mut new.denoise, &tr.tr("bake-denoise"));
    });
    if there {
        controls::hint(ui, &tr.tr("bake-denoise-hint"));
    } else {
        controls::hint(ui, &missing_text(peltit_ai::catalog::OIDN, tr));
        let open = Button::new(tr.tr("ai-open")).icon(Icon::MODEL);
        if ui.add(open).clicked() {
            asset.to_ai = true;
        }
    }
}

fn soft(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, new: &mut Settings) {
    clean(ui, asset, tr, new);
    row(ui, |ui| {
        let all = [16, 32, 64, 128, 256, 512, 1024];
        if let Some(rays) = chooser(ui, &tr.tr("bake-rays"), new.rays, &all) {
            new.rays = rays;
        }
    });
    controls::toggle(ui, &mut new.adaptive, &tr.tr("bake-adaptive"));
    controls::toggle(ui, &mut new.ao_alone, &tr.tr("bake-ao-alone"));
    controls::toggle(ui, &mut new.id_by_object, &tr.tr("bake-id-object"));
    let (auto, unit) = (tr.tr("bake-auto"), tr.tr("unit-cm"));
    for (name, value) in [
        (tr.tr("bake-ao-reach"), &mut new.ao_reach),
        (tr.tr("bake-curvature-reach"), &mut new.curvature_reach),
        (tr.tr("bake-cavity-reach"), &mut new.cavity_reach),
        (tr.tr("bake-thickness-reach"), &mut new.thickness_reach),
    ] {
        distance(ui, &name, [&auto, &unit], value);
    }
    for (name, value) in [
        (
            tr.tr("bake-curvature-strength"),
            &mut new.curvature_strength,
        ),
        (tr.tr("bake-cavity-strength"), &mut new.cavity_strength),
    ] {
        row(ui, |ui| {
            if let Some(v) = number(ui, &name, f64::from(*value), 0.05..=20.0, 2) {
                *value = v as f32;
            }
        });
    }
    controls::hint(ui, &tr.tr("bake-vertex"));
    let now = new
        .vertex
        .map_or_else(|| tr.tr("bake-vertex-none"), |m| map_name(m, tr));
    let button = ui.add(Button::new(now).icon(Icon::DOWN));
    egui::Popup::menu(&button).show(|ui| {
        ui.set_width(200.0);
        let none = tr.tr("bake-vertex-none");
        if controls::menu_item(ui, &none, new.vertex.is_none()).clicked() {
            new.vertex = None;
        }
        for map in Map::ALL {
            if controls::menu_item(ui, &map_name(map, tr), new.vertex == Some(map)).clicked() {
                new.vertex = Some(map);
            }
        }
    });
}

/// Materials and objects that take no part.
fn skip(ui: &mut Ui, asset: &Asset, tr: &Localizer, new: &mut Settings) {
    // A scan of thousands of objects is not a list to read.
    const MOST: usize = 60;
    controls::hint(ui, &tr.tr("bake-skip-hint"));
    let scenes = [Slot::High, Slot::Low].map(|s| asset.model(s).map(|m| &m.scene));
    let names = |of: fn(&peltit_mesh::Scene) -> Vec<&String>| {
        let mut all: Vec<&String> = scenes.iter().flatten().flat_map(|s| of(s)).collect();
        all.sort();
        all.dedup();
        all.truncate(MOST);
        all
    };
    let materials = names(|s| s.materials.iter().collect());
    let objects = names(|s| s.parts.iter().map(|p| &p.name).collect());
    for (title, all, skipped) in [
        (tr.tr("bake-materials"), materials, &mut new.skip_materials),
        (tr.tr("bake-objects"), objects, &mut new.skip_objects),
    ] {
        if all.is_empty() {
            continue;
        }
        controls::hint(ui, &title);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for name in all {
                let mut on = !skipped.contains(name);
                if controls::toggle(ui, &mut on, name).changed() {
                    skipped.retain(|s| s != name);
                    if !on {
                        skipped.push(name.clone());
                    }
                }
            }
        });
    }
}

fn transfers(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, new: &mut Settings) {
    controls::hint(ui, &tr.tr("bake-transfer-hint"));
    let mut gone = None;
    for (i, t) in new.transfers.iter_mut().enumerate() {
        ui.push_id(i, |ui| transfer(ui, tr, t, &mut || gone = Some(i)));
    }
    if let Some(i) = gone {
        new.transfers.remove(i);
    }
    row(ui, |ui| {
        for (text, from, ready) in [
            (tr.tr("bake-transfer-old"), From::Old, asset.has_file_uv()),
            (
                tr.tr("bake-transfer-high"),
                From::High,
                asset.model(Slot::High).is_some(),
            ),
        ] {
            let add = Button::new(text).icon(Icon::PLUS);
            if ui.add_enabled(ready, add).clicked() {
                asset.ask = Some(Ask::Transfers(from));
            }
        }
    });
}

fn transfer(ui: &mut Ui, tr: &Localizer, t: &mut Transfer, remove: &mut dyn FnMut()) {
    ui.horizontal(|ui| {
        let name = file_name(&t.path);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let text = tr.tr_args("model-remove", &[("slot", &name)]);
            if controls::icon_button(ui, Icon::TRASH, &text, false).clicked() {
                remove();
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = egui::Label::new(egui::RichText::new(&name).size(13.0)).truncate();
                ui.add(label).on_hover_text(t.path.display().to_string());
            });
        });
    });
    row(ui, |ui| {
        for (text, kind) in [
            (tr.tr("holds-color"), Holds::Color),
            (tr.tr("holds-data"), Holds::Data),
            (tr.tr("holds-normal"), Holds::Normal),
        ] {
            if choice(ui, &text, t.kind == kind) {
                t.kind = kind;
            }
        }
    });
    if t.kind == Holds::Normal {
        controls::toggle(ui, &mut t.flip_y, &tr.tr("holds-directx"));
    }
}

fn decals(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, new: &mut Settings) {
    controls::hint(ui, &tr.tr("bake-decals-hint"));
    for (title, path, ask) in [
        (tr.tr("holds-color"), &mut new.decal.color, Ask::DecalColor),
        (
            tr.tr("holds-normal"),
            &mut new.decal.normal,
            Ask::DecalNormal,
        ),
    ] {
        ui.horizontal(|ui| {
            let name = path.as_ref().map(|p| file_name(p));
            let text = name.map_or_else(|| title.clone(), |n| format!("{title}: {n}"));
            let icon = if path.is_some() {
                Icon::FOLDER
            } else {
                Icon::PLUS
            };
            let width = ui.available_width() - 40.0;
            ui.scope(|ui| {
                ui.set_max_width(width);
                if ui.add(Button::new(text).icon(icon)).clicked() {
                    asset.ask = Some(ask);
                }
            });
            if path.is_some() {
                let remove = tr.tr_args("model-remove", &[("slot", &title)]);
                if controls::icon_button(ui, Icon::TRASH, &remove, false).clicked() {
                    *path = None;
                }
            }
        });
    }
}

/// The levels of detail.
pub fn levels(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let old = asset.history.now().levels().cloned();
    let mut new = old.clone();
    let mut on = old.is_some();
    if controls::toggle(ui, &mut on, &tr.tr("levels-on")).changed() {
        new = on.then(Levels::default);
    }
    if let Some(levels) = &mut new {
        controls::hint(ui, &tr.tr("levels-hint"));
        let whole = asset.low().map_or(0, |m| m.scene.triangles());
        let made = asset.fitting().filter(|d| d.levels.len() > 1).cloned();
        let count = levels.shares.len();
        let mut gone = false;
        for (i, share) in levels.shares.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let name = format!("LOD{}", i + 1);
                let now = f64::from(*share) * 100.0;
                if let Some(v) = number(ui, &name, now, 0.1..=100.0, 1) {
                    *share = (v / 100.0) as f32;
                }
                let made = made.as_ref().and_then(|d| d.models.get(i + 1));
                let about = (whole as f32 * *share) as usize;
                let real = made.map_or(about, |l| l.scene.triangles());
                let args = [("count", &*grouped(real))];
                controls::hint(ui, &tr.tr_args("levels-percent", &args));
                if i > 0 && i + 1 == count {
                    let text = tr.tr_args("model-remove", &[("slot", &name)]);
                    gone |= controls::icon_button(ui, Icon::TRASH, &text, false).clicked();
                }
            });
        }
        if gone {
            levels.shares.pop();
        }
        if count < Levels::MOST {
            let add = Button::new(tr.tr("levels-add"))
                .icon(Icon::PLUS)
                .kind(Kind::Ghost);
            if ui.add(add).clicked() {
                let last = levels.shares.last().copied().unwrap_or(1.0);
                levels.shares.push((last / 2.0).max(0.001));
            }
        }
        controls::toggle(ui, &mut levels.bake, &tr.tr("levels-bake"));
        if made.is_none() {
            controls::hint(ui, &tr.tr("levels-next"));
        }
    }
    if new != old {
        asset.history.change(|p| p.set_levels(new));
    }
}
