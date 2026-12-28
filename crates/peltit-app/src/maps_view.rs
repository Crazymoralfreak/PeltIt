// SPDX-License-Identifier: Apache-2.0

//! The panel with the baked maps: one is large, the others stand in a row.

use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2};
use peltit_i18n::Localizer;
use peltit_ui_kit::controls::{self, Button};
use peltit_ui_kit::{Icon, Palette, RADIUS};

use crate::asset::{Ask, Asset};
use crate::bake::{Picture, Shown, miss_colour, way_colour};
use crate::tour::{self, Target};

const THUMB: f32 = 60.0;

/// The bake, the level and the map; the tile; the side in pixels.
type Loaded = ((u64, usize, Shown), usize, u32, TextureHandle);

pub struct MapsView {
    /// The point of the map in the middle of the panel.
    centre: Vec2,
    /// Points in a side of the map.
    zoom: f32,
    pub fit: bool,
    /// The place of the UDIM tile that is shown.
    tile: usize,
    texture: Option<Loaded>,
    /// The same map of the bake that is compared with.
    kept: Option<Loaded>,
    split: f32,
    thumbs: Option<(u64, Vec<TextureHandle>)>,
}

impl Default for MapsView {
    fn default() -> Self {
        Self {
            centre: Vec2::splat(0.5),
            zoom: 300.0,
            fit: true,
            tile: 0,
            texture: None,
            kept: None,
            split: 0.5,
            thumbs: None,
        }
    }
}

pub fn shown_name(shown: &Shown, tr: &Localizer) -> String {
    match shown {
        Shown::Heat => tr.tr("maps-heat"),
        Shown::Map(key) => key.name(),
    }
}

/// The whole panel; only drawn while there are maps.
pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(done) = asset.bake.done.clone() else {
        return;
    };
    let mut view = std::mem::take(&mut asset.bake.view);
    let p = controls::palette(ui);
    let room = ui.available_rect_before_wrap();
    let strip = THUMB + 34.0;
    let foot = Rect::from_min_max(egui::pos2(room.left(), room.bottom() - strip), room.max);
    let line = Rect::from_min_max(
        egui::pos2(room.left(), foot.top() - 42.0),
        egui::pos2(room.right(), foot.top()),
    );
    let map = Rect::from_min_max(room.min, egui::pos2(room.right(), line.top()));

    // The level may use the maps of the first one.
    let baked = done.baked(asset.bake.level);
    let tiles: Vec<u32> =
        baked.map_or_else(Vec::new, |b| b.tiles.iter().map(|t| t.number).collect());
    view.tile = view.tile.min(tiles.len().saturating_sub(1));
    if map.height() > 40.0 {
        view.map(ui, asset, map, tiles.get(view.tile).copied(), tr, &p);
    }
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(line.shrink2(vec2(10.0, 4.0))),
        |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save = Button::new(tr.tr("bake-write")).icon(Icon::EXPORT);
                let ready = !done.draft && !asset.bake.writing;
                let save = ui.add_enabled(ready, save);
                let save = save.on_disabled_hover_text(tr.tr("bake-write-draft"));
                if save.clicked() {
                    asset.ask = Some(Ask::Maps);
                }
                let kept = asset.bake.kept.is_some();
                let name = if kept {
                    tr.tr("maps-compare-end")
                } else {
                    tr.tr("maps-compare")
                };
                if controls::icon_button(ui, Icon::COMPARE, &name, kept).clicked() {
                    asset.bake.keep();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if tiles.len() > 1 {
                        view.tiles(ui, &tiles, tr);
                    }
                    let Some(baked) = baked else { return };
                    let size = baked.settings.size;
                    let deep = match &asset.bake.shown {
                        Shown::Map(key) => key.is_deep(),
                        Shown::Heat => false,
                    };
                    let bits = if deep { "16" } else { "8" };
                    let size = size.to_string();
                    let args = [("size", size.as_str()), ("bits", bits)];
                    if done.draft {
                        controls::badge(ui, &tr.tr("maps-draft"), p.warning);
                    } else if asset.bake_is_stale() {
                        let stale = controls::badge(ui, &tr.tr("maps-stale"), p.warning);
                        stale.on_hover_text(tr.tr("bake-stale"));
                    }
                    let text = egui::RichText::new(tr.tr_args("maps-size", &args));
                    let text = text.size(13.0).color(p.text_muted);
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        },
    );
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(foot.shrink2(vec2(10.0, 0.0))),
        |ui| view.strip(ui, asset, &done, tr, &p),
    );
    asset.bake.view = view;
}

impl MapsView {
    fn tiles(&mut self, ui: &mut Ui, tiles: &[u32], tr: &Localizer) {
        let name = |i: usize| (1001 + tiles[i]).to_string();
        let button = ui.add(Button::new(name(self.tile)).icon(Icon::DOWN));
        let button = button.on_hover_text(tr.tr("maps-tile"));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(120.0);
            for i in 0..tiles.len() {
                if controls::menu_item(ui, &name(i), i == self.tile).clicked() {
                    self.tile = i;
                }
            }
        });
    }

    fn map(
        &mut self,
        ui: &mut Ui,
        asset: &mut Asset,
        rect: Rect,
        tile: Option<u32>,
        tr: &Localizer,
        p: &Palette,
    ) {
        let id = ui.scope_id().with("baked");
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let name = shown_name(&asset.bake.shown, tr);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, &name));
        let key = ui.input(|i| i.key_pressed(egui::Key::F));
        let key = key && response.hovered() && !ui.ctx().egui_wants_keyboard_input();
        if key || response.double_clicked() || std::mem::take(&mut self.fit) {
            self.centre = Vec2::splat(0.5);
            self.zoom = 0.0;
        }
        // It follows the size of its panel until it is zoomed.
        let least = (rect.width().min(rect.height()) - 24.0).max(40.0);
        if self.zoom == 0.0 {
            // Kept as it is: nothing was zoomed.
        } else if response.dragged() {
            self.centre -= response.drag_delta() / self.zoom;
        }
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.0025).exp();
            if factor != 1.0 {
                let old = if self.zoom == 0.0 { least } else { self.zoom };
                let new = (old * factor).clamp(40.0, 200_000.0);
                // What is under the pointer stays there.
                self.centre += (at - rect.center()) * (1.0 / old - 1.0 / new);
                self.zoom = new;
            }
        }
        self.centre = self.centre.clamp(Vec2::ZERO, Vec2::splat(1.0));
        let zoom = if self.zoom == 0.0 { least } else { self.zoom };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, p.surface_sunken);
        let corner = rect.center() - self.centre * zoom;
        let square = Rect::from_min_size(corner, Vec2::splat(zoom));
        painter.rect_filled(square, 0.0, p.surface);
        let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        if let (Some(picture), Some(tile)) = (&asset.bake.picture, tile) {
            load(ui, &mut self.texture, picture, tile as usize, zoom);
        }
        if let Some((_, _, _, texture)) = &self.texture {
            painter.image(texture.id(), square, whole, peltit_ui_kit::UNTINTED);
        }
        if asset.bake.compared().is_none() {
            self.kept = None;
        } else {
            // The older bake is at the left.
            let mut left = rect;
            left.max.x = rect.left() + rect.width() * self.split;
            let painter = ui.painter_at(left);
            match (&asset.bake.kept_picture, tile) {
                (Some(picture), Some(tile)) => {
                    load(ui, &mut self.kept, picture, tile as usize, zoom);
                    if let Some((_, _, _, texture)) = &self.kept {
                        painter.rect_filled(square, 0.0, p.surface);
                        painter.image(texture.id(), square, whole, peltit_ui_kit::UNTINTED);
                    }
                }
                _ => {
                    painter.rect_filled(square, 0.0, p.surface_sunken);
                    let at = left.center();
                    let text = tr.tr("maps-compare-none");
                    let font = egui::FontId::proportional(13.0);
                    painter.text(at, egui::Align2::CENTER_CENTER, text, font, p.text_muted);
                }
            }
            let name = tr.tr("maps-compare-line");
            crate::view3d::split_handle(ui, rect, &mut self.split, &name);
        }
        painter.rect_stroke(square, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
        if let Some(share) = asset.bake.progress() {
            let bar = Rect::from_min_size(
                rect.left_bottom() - vec2(0.0, 3.0),
                vec2(rect.width() * share, 3.0),
            );
            painter.rect_filled(bar, 0.0, p.accent);
        }
    }

    fn strip(
        &mut self,
        ui: &mut Ui,
        asset: &mut Asset,
        done: &crate::bake::Finished,
        tr: &Localizer,
        p: &Palette,
    ) {
        if self.thumbs.as_ref().map(|t| t.0) != Some(done.stamp) {
            let load = |t: &crate::bake::Thumb| {
                let image = egui::ColorImage::from_rgba_unmultiplied(t.size, &t.pixels);
                let options = egui::TextureOptions::LINEAR;
                ui.ctx().load_texture("baked-small", image, options)
            };
            self.thumbs = Some((done.stamp, done.thumbs.iter().map(load).collect()));
        }
        let Some((_, textures)) = &self.thumbs else {
            return;
        };
        egui::ScrollArea::horizontal()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (thumb, texture) in done.thumbs.iter().zip(textures) {
                        let name = shown_name(&thumb.shown, tr);
                        let on = asset.bake.shown == thumb.shown;
                        let short = match thumb.shown {
                            Shown::Heat => tr.tr("maps-heat-short"),
                            Shown::Map(_) => name.clone(),
                        };
                        let button = tile(ui, [&name, &short], texture, on, p);
                        if is_normal(thumb) {
                            tour::mark(&button, Target::Maps);
                        }
                        if button.clicked() {
                            asset.bake.shown = thumb.shown.clone();
                            asset.view.shading = peltit_render::Shading::Skin;
                        }
                    }
                });
            });
    }
}

/// Brings `slot` up to date. Only as many pixels as are seen: a large map
/// is a slow upload.
fn load(ui: &Ui, slot: &mut Option<Loaded>, picture: &Picture, tile: usize, zoom: f32) {
    let wanted = (zoom * ui.ctx().pixels_per_point()).ceil() as u32;
    let most = ui.input(|i| i.max_texture_side) as u32;
    let Some((side, pixels)) = picture.skin.fitting(tile, wanted.min(most), most) else {
        return;
    };
    let here = |t: &Loaded| t.0 == picture.of && t.1 == tile && t.2 == side;
    if slot.as_ref().is_some_and(here) {
        return;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([side as usize; 2], pixels);
    let options = egui::TextureOptions {
        magnification: egui::TextureFilter::Nearest,
        ..egui::TextureOptions::LINEAR
    };
    let texture = ui.ctx().load_texture("baked", image, options);
    *slot = Some((picture.of.clone(), tile, side, texture));
}

fn is_normal(thumb: &crate::bake::Thumb) -> bool {
    use peltit_bake::{Key, Map};
    thumb.shown == Shown::Map(Key::Map(Map::Normal))
}

/// A map in the row: its picture and its name.
/// `short` is what fits under it.
fn tile(
    ui: &mut Ui,
    [name, short]: [&str; 2],
    texture: &TextureHandle,
    on: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(THUMB + 8.0, THUMB + 24.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let square = Rect::from_min_size(rect.min + vec2(4.0, 2.0), Vec2::splat(THUMB));
    let painter = ui.painter();
    painter.rect_filled(square, RADIUS, p.surface_sunken);
    let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(texture.id(), square, whole, peltit_ui_kit::UNTINTED);
    let line = match (on, response.hovered() || response.has_focus()) {
        (true, _) => Stroke::new(2.0, p.accent),
        (false, true) => Stroke::new(1.0, p.text_muted),
        (false, false) => Stroke::new(1.0, p.divider()),
    };
    painter.rect_stroke(square, 2.0, line, StrokeKind::Outside);
    let ink = if on { p.text } else { p.text_muted };
    let mut job = egui::text::LayoutJob::simple_singleline(
        short.to_owned(),
        egui::FontId::proportional(12.0),
        ink,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(THUMB + 8.0);
    let text = painter.layout_job(job);
    let cut = text.elided || short != name;
    let at = egui::pos2(
        square.center().x - text.size().x / 2.0,
        square.bottom() + 5.0,
    );
    painter.galley(at, text, ink);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if cut {
        return response.on_hover_text(name);
    }
    response
}

/// The scale of the heat map, for rays that go `reach` metres.
pub fn legend(ui: &mut Ui, asset: &Asset, tr: &Localizer) {
    let Some(baked) = asset
        .bake
        .done
        .as_ref()
        .and_then(|d| d.baked(asset.bake.level))
    else {
        return;
    };
    let p = controls::palette(ui);
    let reach = baked.report.reach;
    egui::Frame::new()
        .fill(p.surface_raised)
        .stroke(Stroke::new(1.0, p.divider()))
        .corner_radius(RADIUS)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(220.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(egui::RichText::new(tr.tr("maps-heat-title")).size(13.0));
                let (bar, _) = ui.allocate_exact_size(vec2(220.0, 8.0), Sense::hover());
                // The end of the bar is for the rays that hit nothing.
                let scale = Rect::from_min_max(bar.min, bar.right_bottom() - vec2(34.0, 0.0));
                let mut mesh = egui::Mesh::default();
                for i in 0..=16u32 {
                    let t = i as f32 / 16.0;
                    let x = egui::lerp(scale.x_range(), t);
                    mesh.colored_vertex(egui::pos2(x, bar.top()), way_colour(t));
                    mesh.colored_vertex(egui::pos2(x, bar.bottom()), way_colour(t));
                    if i > 0 {
                        let k = i * 2;
                        mesh.add_triangle(k - 2, k - 1, k);
                        mesh.add_triangle(k - 1, k, k + 1);
                    }
                }
                ui.painter().add(egui::Shape::mesh(mesh));
                let miss = Rect::from_min_max(egui::pos2(scale.right() + 4.0, bar.top()), bar.max);
                ui.painter().rect_filled(miss, 0.0, miss_colour());
                ui.horizontal(|ui| {
                    controls::hint(ui, "0");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        controls::hint(ui, &tr.tr("maps-heat-miss"));
                        ui.add_space(6.0);
                        let far = f64::from(reach.front.max(reach.back)) * 1000.0;
                        let far = format!("{far:.*}", if far < 10.0 { 2 } else { 0 });
                        controls::hint(ui, &tr.tr_args("maps-heat-far", &[("size", &far)]));
                    });
                });
            });
        });
}
