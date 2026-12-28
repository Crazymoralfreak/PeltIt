// SPDX-License-Identifier: Apache-2.0

//! The settings of the layout in the panel of parameters.

use eframe::egui::{self, Ui};
use peltit_i18n::Localizer;
use peltit_mesh::Format;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_uv::{Cut, Flatten, MAX_TILES, Settings};

use crate::asset::{Ask, Asset};
use crate::parameters::{choice, grouped, row};
use crate::uv_view;

/// A number that makes a step once it is entered, not at every move.
pub fn number(
    ui: &mut Ui,
    name: &str,
    now: f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
) -> Option<f64> {
    let id = ui.scope_id().with(("number", name));
    let mut value = ui.data(|d| d.get_temp(id)).unwrap_or(now);
    let speed = if decimals == 0 {
        0.1
    } else {
        now.max(0.1) * 0.01
    };
    let drag = egui::DragValue::new(&mut value)
        .range(range)
        .speed(speed)
        .max_decimals(decimals);
    let label = controls::hint(ui, name).id;
    let r = ui.add(drag).labelled_by(label);
    let busy = r.dragged() || r.has_focus();
    ui.data_mut(|d| {
        if busy {
            d.insert_temp(id, value);
        } else {
            d.remove::<f64>(id);
        }
    });
    (!busy && value != now && (r.changed() || r.drag_stopped() || r.lost_focus())).then_some(value)
}

/// A button that shows what is chosen and opens the others.
pub fn chooser(ui: &mut Ui, name: &str, now: u32, all: &[u32]) -> Option<u32> {
    let mut out = None;
    controls::hint(ui, name);
    let button = ui.add(Button::new(now.to_string()).icon(Icon::DOWN));
    egui::Popup::menu(&button).show(|ui| {
        ui.set_width(120.0);
        for &n in all {
            if controls::menu_item(ui, &n.to_string(), n == now).clicked() {
                out = Some(n);
            }
        }
    });
    out.filter(|n| *n != now)
}

pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(settings) = asset.history.now().uv().cloned() else {
        controls::hint(ui, &tr.tr("uv-start-hint"));
        ui.horizontal_wrapped(|ui| uv_view::start(ui, asset, tr, false));
        return;
    };
    if let Some(share) = asset.uv.progress() {
        uv_view::work(ui, asset, tr, share);
    } else {
        uv_view::trouble(ui, asset, tr);
    }
    results(ui, asset, tr);
    ui.separator();
    let mut new = settings.clone();
    cuts(ui, asset.has_file_uv(), tr, &mut new);
    // A little less than what fills the map: that surely fits.
    let density = asset.uv.done.as_ref().map(|d| d.layout.density * 0.95);
    map(ui, density, tr, &mut new);
    if new != settings {
        asset.change_uv(|s| {
            // Only what these controls hold: seams and edits stay with `s`.
            let cut = if new.cut == settings.cut {
                s.cut.clone()
            } else {
                new.cut.clone()
            };
            *s = Settings {
                cut,
                edits: std::mem::take(&mut s.edits),
                shape: s.shape,
                ..new.clone()
            };
        });
    }
    ui.separator();
    let ready = asset.unwrapped().is_some();
    row(ui, |ui| {
        let export = Button::new(tr.tr("mesh-export")).icon(Icon::EXPORT);
        if ui.add_enabled(ready, export).clicked() {
            asset.ask = Some(Ask::Export);
        }
        let remove = Button::new(tr.tr("uv-remove"))
            .icon(Icon::TRASH)
            .kind(Kind::Ghost);
        if ui.add(remove).clicked() {
            asset.history.change(|p| p.set_uv(None));
        }
    });
    let lost = asset
        .unwrapped()
        .is_some_and(|d| !peltit_mesh::write::losses(&d.model.scene, Format::Obj).is_empty());
    if lost {
        controls::hint(ui, &tr.tr("mesh-export-losses"));
    }
}

/// What the layout is like, and what about it needs a look.
fn results(ui: &mut Ui, asset: &Asset, tr: &Localizer) {
    let Some(done) = &asset.uv.done else { return };
    let layout = &done.layout;
    let p = controls::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        controls::hint(
            ui,
            &tr.tr_args("uv-islands", &[("count", &grouped(layout.islands.len()))]),
        );
        controls::hint(
            ui,
            &tr.tr_args(
                "uv-used",
                &[("count", &format!("{:.0}", layout.used * 100.0))],
            ),
        );
        controls::hint(
            ui,
            &tr.tr_args(
                "uv-density",
                &[("count", &format!("{:.1}", layout.density / 100.0))],
            ),
        );
    });
    let mut warnings = Vec::new();
    let over = layout.over.iter().filter(|o| **o).count();
    if over > 0 {
        warnings.push(tr.tr_args("uv-over", &[("count", &over.to_string())]));
    }
    if layout.lost {
        warnings.push(tr.tr("uv-lost"));
    }
    if layout.cramped() {
        warnings.push(tr.tr("uv-cramped"));
    }
    if layout.cuts() > 0 {
        warnings.push(tr.tr_args("uv-cuts", &[("count", &layout.cuts().to_string())]));
    }
    if layout.bent() > 0 {
        warnings.push(tr.tr_args("uv-bent", &[("count", &layout.bent().to_string())]));
    }
    for text in warnings {
        ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(p.warning)).wrap());
    }
}

/// `file_uv`: the model may bring a UV of its own.
pub fn cuts(ui: &mut Ui, file_uv: bool, tr: &Localizer, new: &mut Settings) {
    controls::hint(ui, &tr.tr("uv-cut-by"));
    let sharp = match new.cut {
        Cut::Auto { sharp, .. } => sharp,
        _ => true,
    };
    row(ui, |ui| {
        for (text, few) in [(tr.tr("uv-few"), true), (tr.tr("uv-fast"), false)] {
            let on = matches!(new.cut, Cut::Auto { few: now, .. } if now == few);
            if choice(ui, &text, on) && !on {
                new.cut = Cut::Auto { few, sharp };
            }
        }
        let by_hand = matches!(new.cut, Cut::Seams { .. });
        if by_hand {
            // Comes by itself with the first seam that is changed.
            let _ = choice(ui, &tr.tr("uv-by-hand"), true);
        }
        let kept = matches!(new.cut, Cut::Keep { .. });
        if file_uv && choice(ui, &tr.tr("uv-of-file"), kept) && !kept {
            new.cut = Cut::Keep { pack: false };
        }
    });
    match &mut new.cut {
        Cut::Auto { sharp, .. } => {
            controls::toggle(ui, sharp, &tr.tr("uv-sharp"));
        }
        Cut::Keep { pack } => {
            controls::toggle(ui, pack, &tr.tr("uv-keep-pack"));
            return;
        }
        Cut::Seams { .. } => {}
    }
    controls::hint(ui, &tr.tr("uv-flatten"));
    row(ui, |ui| {
        for (name, how) in [("ABF++", Flatten::Abf), ("LSCM", Flatten::Lscm)] {
            let hint = match how {
                Flatten::Abf => tr.tr("uv-abf-hint"),
                Flatten::Lscm => tr.tr("uv-lscm-hint"),
            };
            let on = new.flatten == how;
            let kind = if on { Kind::Primary } else { Kind::Plain };
            let button = ui.add(Button::new(name).kind(kind));
            if button.on_hover_text(hint).clicked() {
                new.flatten = how;
            }
        }
    });
}

/// `density`: the first proposal for one of its own.
pub fn map(ui: &mut Ui, density: Option<f32>, tr: &Localizer, new: &mut Settings) {
    row(ui, |ui| {
        let sizes = [512, 1024, 2048, 4096, 8192, 16384];
        if let Some(size) = chooser(ui, &tr.tr("uv-size"), new.size, &sizes) {
            // The same share of the map stays free.
            new.padding = (new.padding * size / new.size).max(1);
            new.size = size;
        }
    });
    if matches!(new.cut, Cut::Keep { pack: false }) {
        return;
    }
    row(ui, |ui| {
        let most = [2, 4, 8, 16, 32, 64, 128];
        let sound = |p: &&u32| **p <= new.size / 8;
        let all: Vec<u32> = most.iter().filter(sound).copied().collect();
        if let Some(padding) = chooser(ui, &tr.tr("uv-padding"), new.padding, &all) {
            new.padding = padding;
        }
    });
    controls::toggle(ui, &mut new.rotate, &tr.tr("uv-rotate"));
    row(ui, |ui| {
        let (now, most) = (f64::from(new.tiles), f64::from(MAX_TILES));
        if let Some(tiles) = number(ui, &tr.tr("uv-tiles"), now, 1.0..=most, 0) {
            new.tiles = tiles.round() as u32;
        }
    });
    let mut own = new.density.is_some();
    if controls::toggle(ui, &mut own, &tr.tr("uv-own-density")).changed() {
        new.density = own.then_some(density.unwrap_or(1000.0).max(1.0).floor());
    }
    if let Some(density) = &mut new.density {
        row(ui, |ui| {
            let now = f64::from(*density) / 100.0;
            if let Some(d) = number(ui, &tr.tr("uv-density-set"), now, 0.01..=100_000.0, 2) {
                *density = (d * 100.0) as f32;
            }
        });
    }
}
