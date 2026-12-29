// SPDX-License-Identifier: Apache-2.0

//! The panel with the model: turning, moving, picking and what is shown.

use std::sync::Arc;

use eframe::egui::{self, Rect, Sense, Ui, vec2};
use eframe::egui_wgpu::{RenderState, wgpu};
use glam::{DVec2, Vec3};
use peltit_i18n::Localizer;
use peltit_mesh::Fault;
use peltit_project::Slot;
use peltit_render::{
    Camera, Line, Look, Shading, Skin, StandardView, Surface, View, Viewport, pick,
};
use peltit_ui_kit::controls::{self, Button};
use peltit_ui_kit::{Icon, Palette};

use crate::asset::Asset;
use crate::bake::Shown;
use crate::unwrap::{Place, Unwrapped, Uv};
use crate::{brush, maps_view, paint, paint_panel};

struct Gpu {
    viewport: Viewport,
    /// The number of the model on the card.
    model: Option<u64>,
    marked: Option<(u64, Fault)>,
    /// The seams and the edge under the pointer on the card.
    lines: Option<Drawn>,
    /// The number of the map on the card.
    skin: Option<u64>,
    texture: Option<egui::TextureId>,
    /// The model does not fit into one buffer of the card.
    too_large: bool,
}

pub struct Picked {
    pub part: String,
    pub polygon: u32,
}

#[derive(Default)]
pub struct View3d {
    pub render: Option<RenderState>,
    gpu: Option<Gpu>,
    pub camera: Camera,
    pub shading: Shading,
    pub wires: bool,
    /// The light of the material, and how far it is turned.
    pub place: peltit_render::Place,
    pub turn: f32,
    /// Left of it the model is bare clay: from 0 to 1 of the width.
    pub split: Option<f32>,
    /// Show the whole model in the next frame, when the size is known.
    pub fit: bool,
    pub marked: Option<Fault>,
    pub picked: Option<Picked>,
}

fn shading_key(shading: Shading) -> &'static str {
    match shading {
        Shading::Plain => "view-plain",
        Shading::Normals => "view-normals",
        Shading::Checker => "view-checker",
        Shading::Facing => "view-facing",
        Shading::Skin => "view-skin",
        Shading::Material => "view-material",
    }
}

pub fn view_key(view: StandardView) -> &'static str {
    match view {
        StandardView::Front => "view-front",
        StandardView::Back => "view-back",
        StandardView::Left => "view-left",
        StandardView::Right => "view-right",
        StandardView::Top => "view-top",
        StandardView::Bottom => "view-bottom",
        StandardView::Isometric => "view-isometric",
    }
}

impl View3d {
    /// Brings the whole of `surface` into a view of the size of `rect`.
    fn frame(&mut self, surface: &Surface, rect: Rect) {
        let (middle, radius) = surface.sphere();
        // The angle of the camera is that of the height.
        let narrow = f64::from(rect.width() / rect.height().max(1.0)).clamp(0.1, 1.0);
        self.camera.frame(middle, radius * 1.05 / narrow);
    }

    fn navigate(&mut self, ui: &Ui, response: &egui::Response, rect: Rect) {
        let height = f64::from(rect.height());
        let two = |v: egui::Vec2| DVec2::new(f64::from(v.x), f64::from(v.y));
        let modifiers = ui.input(|i| i.modifiers);
        let by = two(response.drag_delta());
        use egui::PointerButton::{Middle, Primary, Secondary};
        let turning = response.dragged_by(Secondary) && !modifiers.shift
            || response.dragged_by(Primary) && modifiers.alt;
        let moving =
            response.dragged_by(Middle) || response.dragged_by(Secondary) && modifiers.shift;
        if moving {
            self.camera.pan(by, height);
        } else if turning {
            self.camera.orbit(by);
        }
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = f64::from(pinch) * (f64::from(scroll) * 0.0025).exp();
            if factor != 1.0 {
                self.camera.zoom(factor, two(at - rect.center()), height);
            }
        }
    }

    fn paint(&mut self, ui: &Ui, rect: Rect, asset: &AssetView<'_>, p: &Palette) {
        let Some(render) = self.render.clone() else {
            ui.painter().rect_filled(rect, 0.0, p.surface_sunken);
            return;
        };
        let (device, queue) = (&render.device, &render.queue);
        let gpu = self.gpu.get_or_insert_with(|| Gpu {
            viewport: Viewport::new(device),
            model: None,
            marked: None,
            lines: None,
            skin: None,
            texture: None,
            too_large: false,
        });
        let number = asset.model.map(|m| m.number);
        if gpu.model != number {
            let surface = asset.model.map(|m| &*m.surface);
            gpu.too_large = surface.is_some_and(|s| !Viewport::fits(device, s));
            let surface = surface.filter(|_| !gpu.too_large);
            gpu.viewport.set_surface(device, surface);
            gpu.model = number;
            gpu.marked = None;
            gpu.lines = None;
        }
        // The old map stays until the new one is ready.
        if let Some(skin) = asset.skin {
            if gpu.skin != Some(skin.number()) {
                gpu.viewport.set_skin(device, queue, Some(skin));
                gpu.skin = Some(skin.number());
            } else if !asset.fresh.is_empty() {
                let layers = peltit_render::LAYERS as u32;
                let fresh = asset.fresh.iter();
                let places =
                    fresh.flat_map(|(t, r)| (0..layers).map(move |l| (t * layers + l, *r)));
                let places: Vec<_> = places.collect();
                gpu.viewport.patch_skin(queue, skin, &places);
            }
        } else if asset.skin.is_none() && gpu.skin.take().is_some() {
            gpu.viewport.set_skin(device, queue, None);
        }
        let marked = number.zip(self.marked);
        if gpu.marked != marked {
            let list: Vec<u32> = match (asset.model, self.marked) {
                (Some(model), Some(fault)) if !gpu.too_large => model
                    .findings
                    .iter()
                    .enumerate()
                    .flat_map(|(part, list)| list.iter().map(move |f| (part, f)))
                    .filter(|(_, f)| f.fault == fault)
                    .flat_map(|(part, f)| model.surface.some(part, &f.triangles))
                    .collect(),
                _ => Vec::new(),
            };
            gpu.viewport.set_marks(device, &list);
            gpu.marked = marked;
        }
        let lines = number.zip(asset.cutting).map(|(n, uv)| {
            let hover = uv.hover.map(|(_, part, edge)| (part, edge));
            (n, uv.stamp, hover)
        });
        if gpu.lines != lines {
            let list = match (asset.model, asset.cutting) {
                (Some(model), Some(uv)) if !gpu.too_large => seam_lines(&model.scene, uv),
                _ => Vec::new(),
            };
            gpu.viewport.set_lines(device, &list);
            gpu.lines = lines;
        }
        let scale = ui.ctx().pixels_per_point();
        let view = View {
            camera: self.camera,
            look: Look {
                palette: p.viewport,
                marked: p.danger,
                seam: p.danger,
                pointed: p.warning,
                shading: self.shading,
                wires: self.wires,
                grid: true,
                place: self.place,
                turn: self.turn,
                split: self.split,
                clear: false,
            },
            size: [rect.width(), rect.height()].map(|s| (s * scale).round().max(1.0) as u32),
            pixels_per_point: scale,
        };
        let fresh = gpu.viewport.draw(device, queue, &view);
        if let Some(picture) = gpu.viewport.picture() {
            let filter = wgpu::FilterMode::Nearest;
            let mut renderer = render.renderer.write();
            match gpu.texture {
                None => {
                    gpu.texture = Some(renderer.register_native_texture(device, picture, filter));
                }
                Some(id) if fresh => {
                    renderer.update_egui_texture_from_wgpu_texture(device, picture, filter, id);
                }
                Some(_) => {}
            }
        }
        if let Some(id) = gpu.texture {
            let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, rect, whole, peltit_ui_kit::UNTINTED);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, tr: &Localizer, asset: &AssetView<'_>) {
        let shading = ui.add(Button::new(tr.tr(shading_key(self.shading))).icon(Icon::SPHERE));
        crate::tour::mark(&shading, crate::tour::Target::Shading);
        egui::Popup::menu(&shading).show(|ui| {
            ui.set_width(200.0);
            for s in Shading::ALL {
                if s == Shading::Skin && !asset.baked || s == Shading::Material && !asset.worn {
                    continue;
                }
                if controls::menu_item(ui, &tr.tr(shading_key(s)), self.shading == s).clicked() {
                    self.shading = s;
                }
            }
        });
        let views = ui.add(Button::new(tr.tr("view-from")).icon(Icon::EYE));
        egui::Popup::menu(&views).show(|ui| {
            ui.set_width(200.0);
            for view in StandardView::ALL {
                if controls::menu_item(ui, &tr.tr(view_key(view)), false).clicked() {
                    self.camera.set_view(view);
                }
            }
            ui.separator();
            let flat = matches!(
                self.camera.projection,
                peltit_render::camera::Projection::Orthographic
            );
            if controls::menu_item(ui, &tr.tr("view-orthographic"), flat).clicked() {
                self.camera.toggle_projection();
            }
        });
        let wires = tr.tr("view-wires");
        if controls::icon_button(ui, Icon::WIRE, &wires, self.wires).clicked() {
            self.wires = !self.wires;
        }
        if controls::icon_button(ui, Icon::MOVE, &tr.tr("view-fit"), false).clicked()
            && asset.model.is_some()
        {
            self.fit = true;
        }
    }
}

pub fn place_key(place: peltit_render::Place) -> &'static str {
    use peltit_render::Place;
    match place {
        Place::Studio => "light-studio",
        Place::Sunset => "light-sunset",
        Place::Garage => "light-garage",
        Place::Grey => "light-grey",
        Place::Outdoor => "light-outdoor",
    }
}

impl View3d {
    /// The light of the material, and the line between before and after.
    fn light(&mut self, ui: &mut Ui, tr: &Localizer) {
        let button = Button::new(tr.tr(place_key(self.place))).icon(Icon::LIGHT);
        let button = ui.add(button).on_hover_text(tr.tr("light-title"));
        crate::tour::mark(&button, crate::tour::Target::Light);
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(220.0);
                for place in peltit_render::Place::ALL {
                    let on = place == self.place;
                    if controls::menu_item(ui, &tr.tr(place_key(place)), on).clicked() {
                        self.place = place;
                    }
                }
                ui.separator();
                let label = controls::hint(ui, &tr.tr("light-turn")).id;
                let mut turn = self.turn.to_degrees();
                let slider = egui::Slider::new(&mut turn, 0.0..=360.0).suffix("°");
                let slider = slider.max_decimals(0);
                if ui.add(slider).labelled_by(label).changed() {
                    self.turn = turn.to_radians();
                }
            });
        let on = self.split.is_some();
        let compare = controls::icon_button(ui, Icon::COMPARE, &tr.tr("view-split"), on);
        if compare.clicked() {
            self.split = if on { None } else { Some(0.5) };
        }
    }

    /// The handle on the line between before and after.
    fn split_line(&mut self, ui: &mut Ui, rect: Rect, tr: &Localizer) {
        if let Some(split) = &mut self.split
            && self.shading == Shading::Material
        {
            split_handle(ui, rect, split, &tr.tr("view-split"));
        }
    }
}

/// A line across `rect` that is moved by its handle or the arrow keys.
pub fn split_handle(ui: &mut Ui, rect: Rect, split: &mut f32, name: &str) {
    let p = controls::palette(ui);
    let x = rect.left() + rect.width() * *split;
    let id = ui.scope_id().with("split");
    let grip = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(28.0, 28.0));
    let response = ui.interact(grip, id, Sense::click_and_drag());
    let percent = f64::from(*split * 100.0);
    response.widget_info(|| egui::WidgetInfo::slider(true, percent, name));
    let mut moved = response.drag_delta().x / rect.width().max(1.0);
    if response.has_focus() {
        let step = |i: &mut egui::InputState, k| i.consume_key(egui::Modifiers::NONE, k);
        ui.input_mut(|i| {
            moved += f32::from(step(i, egui::Key::ArrowRight)) * 0.05;
            moved -= f32::from(step(i, egui::Key::ArrowLeft)) * 0.05;
        });
    }
    if moved != 0.0 {
        *split = (*split + moved).clamp(0.02, 0.98);
        ui.ctx().request_repaint();
    }
    let line = egui::Stroke::new(2.0, p.accent);
    let painter = ui.painter_at(rect);
    painter.vline(x, rect.y_range(), line);
    painter.circle(grip.center(), 13.0, p.surface_raised, line);
    Icon::COMPARE.paint(&painter, grip.shrink(6.0), p.text);
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
}

/// The model, the stamp of its seams, and the edge under the pointer.
type Drawn = (u64, u64, Option<(usize, peltit_uv::Edge)>);

struct AssetView<'a> {
    model: Option<&'a crate::asset::Model>,
    /// While the seams are shown and edited.
    cutting: Option<&'a Uv>,
    skin: Option<&'a Arc<Skin>>,
    /// What the brush has changed of it.
    fresh: &'a [(u32, [u32; 4])],
    /// There are maps to put on it.
    baked: bool,
    /// There are materials on it.
    worn: bool,
}

impl<'a> AssetView<'a> {
    fn new(asset: &'a Asset, cutting: bool) -> Self {
        let baked = asset.shown == Slot::Low && asset.fitting().is_some();
        Self {
            model: asset.visible(),
            cutting: cutting.then_some(&asset.uv),
            skin: if asset.view.shading == Shading::Material {
                asset.dress.skin().filter(|_| asset.shown == Slot::Low)
            } else {
                let picture = asset.bake.picture.as_ref().filter(|_| baked);
                picture.map(|p| &p.skin)
            },
            fresh: if asset.view.shading == Shading::Material {
                &asset.dress.fresh
            } else {
                &[]
            },
            baked,
            worn: asset.shown == Slot::Low && !asset.worn().is_empty(),
        }
    }
}

/// The seams and the edge under the pointer as lines on the model.
fn seam_lines(scene: &peltit_mesh::Scene, uv: &Uv) -> Vec<Line> {
    let line = |part: usize, edge: peltit_uv::Edge, pointed| {
        let points = &scene.parts.get(part)?.points;
        let [from, to] = edge.map(|i| points.get(i as usize).map(Vec3::to_array));
        Some(Line {
            from: from?,
            to: to?,
            pointed,
        })
    };
    let seams = uv.edges.iter().enumerate();
    let mut out: Vec<Line> = seams
        .flat_map(|(part, list)| list.iter().filter_map(move |e| line(part, *e, 0.0)))
        .collect();
    out.extend(uv.hover.and_then(|(_, part, edge)| line(part, edge, 1.0)));
    out
}

/// Seams under the pointer: a click changes one edge, with Shift the way
/// from the last one, a double click the whole line.
fn cut_seams(
    ui: &Ui,
    response: &egui::Response,
    asset: &mut Asset,
    at: Option<(usize, u32, Vec3)>,
) {
    let Some(done) = asset.uv.done.clone() else {
        return;
    };
    let found = at.and_then(|(number, triangle, at)| {
        let part = done.model.scene.parts.get(number)?;
        Some((number, done.nets.get(number)?.nearest(part, triangle, at)?))
    });
    asset.uv.point_at(Place::Model, found);
    let Some((number, edge)) = found.filter(|_| response.clicked()) else {
        return;
    };
    let Unwrapped { model, nets, .. } = &*done;
    let (Some(part), Some(net)) = (model.scene.parts.get(number), nets.get(number)) else {
        return;
    };
    let seam = |e: &peltit_uv::Edge| asset.uv.edges.get(number).is_some_and(|l| l.contains(e));
    let last = asset.uv.last_cut.filter(|l| l.0 == number);
    let (edges, on) = match last {
        // The first click of the two has changed the edge already.
        Some((_, first, on)) if response.double_clicked() && first == edge => {
            (peltit_uv::loop_of(part, net, edge), on)
        }
        Some((_, from, on)) if ui.input(|i| i.modifiers.shift) => (net.way(part, from, edge), on),
        _ => (vec![edge], !seam(&edge)),
    };
    asset.uv.last_cut = Some((number, edge, on));
    asset.cut(number, &edges, on);
}

/// What a button for the maps asked for.
enum MapTool {
    Heat,
    Brush,
    Level(usize),
}

/// The buttons that are there once there are maps.
fn map_tools(ui: &mut Ui, asset: &Asset, shading: Shading, tr: &Localizer) -> Option<MapTool> {
    let mut out = None;
    let heat = shading == Shading::Skin && asset.bake.shown == Shown::Heat;
    let button = controls::icon_button(ui, Icon::HEAT, &tr.tr("view-heat"), heat);
    crate::tour::mark(&button, crate::tour::Target::Heat);
    if button.clicked() {
        out = Some(MapTool::Heat);
    }
    if asset.bake.level == 0 {
        let on = asset.bake.brush.is_some();
        let button = controls::icon_button(ui, Icon::CAGE, &tr.tr("view-brush"), on);
        crate::tour::mark(&button, crate::tour::Target::Brush);
        if button.clicked() {
            out = Some(MapTool::Brush);
        }
    }
    let count = asset.fitting().map_or(1, |d| d.levels.len());
    if count > 1 {
        let name = |i: usize| format!("LOD{i}");
        let button = ui.add(Button::new(name(asset.bake.level)).icon(Icon::LOD));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(120.0);
            for i in 0..count {
                if controls::menu_item(ui, &name(i), i == asset.bake.level).clicked() {
                    out = Some(MapTool::Level(i));
                }
            }
        });
    }
    out
}

/// The whole panel; only drawn while there is a model.
pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    // Taken out for the frame, so the models can be read beside it.
    let mut view = std::mem::take(&mut asset.view);
    let layered = asset.shown == Slot::Low
        && asset.uv.done.is_some()
        && asset.bake.level == 0
        && asset.proposal.is_none();
    // `view` was taken, and what is seen depends on its shading.
    asset.view.shading = view.shading;
    let model = AssetView::new(asset, false);
    let p = controls::palette(ui);
    let rect = ui.available_rect_before_wrap();
    let response = ui.interact(rect, ui.scope_id().with("view"), Sense::click_and_drag());
    crate::tour::mark(&response, crate::tour::Target::View);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr.tr("panel-view")));
    view.navigate(ui, &response, rect);
    let asked = response.hovered()
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input(|i| i.key_pressed(egui::Key::F));
    if (asked || view.fit)
        && let Some(m) = model.model
    {
        view.frame(&m.surface, rect);
        view.fit = false;
    }
    let brushing = asset.bake.brush.is_some() && asset.bake.level == 0 && model.baked;
    let painting = asset.paint.on && asset.shown == Slot::Low && asset.can_paint();
    let cutting = layered && asset.uv.cutting && !brushing && !painting;
    let mut under = None;
    let pointer = if brushing && !ui.input(|i| i.modifiers.alt) {
        response.interact_pointer_pos().or(response.hover_pos())
    } else if cutting && !response.dragged() {
        response.hover_pos()
    } else {
        response
            .interact_pointer_pos()
            .filter(|_| response.clicked() && !painting)
    };
    if let (Some(at), Some(m)) = (pointer, model.model) {
        let at = at - rect.center();
        let (from, along) = view.camera.ray(
            DVec2::new(f64::from(at.x), f64::from(at.y)),
            f64::from(rect.width()),
            f64::from(rect.height()),
        );
        let hit = pick(&m.scene, from, along);
        under = hit.map(|h| {
            let at = (from + along * h.distance).as_vec3();
            (h.part, h.triangle, at)
        });
        if response.clicked() && !brushing && !painting {
            view.picked = hit.and_then(|hit| {
                let part = m.scene.parts.get(hit.part)?;
                Some(Picked {
                    part: part.name.clone(),
                    polygon: *part.polygons.get(hit.triangle as usize)?,
                })
            });
        }
    }
    crate::shelf::drop_on(ui, &response, asset, tr, |at, asset| {
        let model = asset.visible()?;
        let at = at - rect.center();
        let (from, along) = view.camera.ray(
            DVec2::new(f64::from(at.x), f64::from(at.y)),
            f64::from(rect.width()),
            f64::from(rect.height()),
        );
        pick(&model.scene, from, along).map(|h| (h.part, h.triangle))
    });
    if cutting {
        cut_seams(ui, &response, asset, under);
    }
    if brushing {
        brush::work(ui, &response, asset, under);
    }
    if painting {
        crate::tour::mark(&response, crate::tour::Target::PaintBrush);
        let sight = paint::Sight {
            camera: &view.camera,
            rect,
        };
        paint::work(ui, &response, asset, &sight);
    }
    let model = AssetView::new(asset, cutting);
    view.paint(ui, rect, &model, &p);
    if painting {
        let sight = paint::Sight {
            camera: &view.camera,
            rect,
        };
        paint::draw(ui, &response, asset, &sight, &p);
    }
    view.split_line(ui, rect, tr);
    if brushing {
        let at = response.interact_pointer_pos().or(response.hover_pos());
        let at = at.zip(under.map(|u| u.2));
        brush::paint(ui, rect, asset, &view.camera, at, &p);
    }

    let mut switch = false;
    let mut maps = None;
    let mut paint_switch = false;
    let bar = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(rect.width() - 20.0, 32.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        ui.horizontal(|ui| {
            view.toolbar(ui, tr, &model);
            if layered {
                let seams = controls::icon_button(ui, Icon::SEAM, &tr.tr("view-seams"), cutting);
                crate::tour::mark(&seams, crate::tour::Target::Seams);
                switch = seams.clicked();
            }
            if asset.shown == Slot::Low && asset.can_paint() {
                let on = asset.paint.on;
                let button = controls::icon_button(ui, Icon::BRUSH, &tr.tr("paint-start"), on);
                crate::tour::mark(&button, crate::tour::Target::PaintSwitch);
                paint_switch = button.clicked();
            }
            if view.shading == Shading::Material {
                view.light(ui, tr);
            }
            if model.baked {
                maps = map_tools(ui, asset, view.shading, tr);
            }
        });
    });
    match maps {
        Some(MapTool::Heat) => {
            let on = view.shading == Shading::Skin && asset.bake.shown == Shown::Heat;
            if on {
                view.shading = Shading::Plain;
            } else {
                asset.bake.shown = Shown::Heat;
                view.shading = Shading::Skin;
            }
        }
        Some(MapTool::Brush) if asset.bake.brush.take().is_none() => {
            asset.paint.on = false;
            asset.bake.brush = Some(brush::Brush::default());
            asset.uv.cutting = false;
            asset.bake.shown = Shown::Heat;
            view.shading = Shading::Skin;
        }
        Some(MapTool::Level(level)) => asset.bake.level = level,
        _ => {}
    }
    if brushing && asset.bake.brush.is_some() {
        let at = rect.min + vec2(10.0, 50.0);
        let bar = Rect::from_min_size(at, vec2(rect.width() - 20.0, 32.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            ui.horizontal(|ui| brush::tools(ui, asset, tr));
        });
    }
    if painting {
        let at = rect.min + vec2(10.0, 50.0);
        let bar = Rect::from_min_size(at, vec2(rect.width() - 20.0, 36.0));
        let strip = ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            egui::Frame::new()
                .fill(p.surface_raised)
                .corner_radius(peltit_ui_kit::RADIUS)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| paint_panel::strip(ui, asset, tr))
                })
                .response
                .rect
        });
        let at = egui::pos2(rect.left() + 10.0, strip.inner.bottom() + 8.0);
        let bar = Rect::from_min_size(at, vec2(52.0, (rect.bottom() - 50.0 - at.y).max(44.0)));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("tools")
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(p.surface_raised)
                        .corner_radius(peltit_ui_kit::RADIUS)
                        .inner_margin(4)
                        .show(ui, |ui| paint::tools(ui, asset, tr));
                });
        });
    }
    let too_large = view.gpu.as_ref().is_some_and(|g| g.too_large);
    let line = if too_large {
        Some(tr.tr("view-too-large"))
    } else if brushing {
        Some(tr.tr("brush-hint"))
    } else if painting {
        Some(paint::hint(asset, tr))
    } else if cutting {
        Some(tr.tr("view-seams-hint"))
    } else {
        view.picked.as_ref().map(|picked| {
            let number = picked.polygon.to_string();
            tr.tr_args(
                "view-picked",
                &[("part", &picked.part), ("number", &number)],
            )
        })
    };
    let line = line.unwrap_or_else(|| tr.tr("view-hint"));
    let foot = Rect::from_min_max(
        egui::pos2(rect.left() + 10.0, rect.bottom() - 34.0),
        rect.max - vec2(10.0, 8.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
        controls::badge(ui, &line, if too_large { p.warning } else { p.text_muted });
    });
    let heat = view.shading == Shading::Skin && asset.bake.shown == Shown::Heat;
    if heat && asset.shown == Slot::Low && asset.fitting().is_some() {
        let at = egui::pos2(rect.left() + 10.0, rect.bottom() - 132.0);
        let room = Rect::from_min_size(at, vec2(240.0, 80.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            maps_view::legend(ui, asset, tr);
        });
    }
    if view.fit {
        ui.ctx().request_repaint();
    }
    asset.view = view;
    asset.dress.fresh.clear();
    if paint_switch {
        if asset.paint.on {
            asset.stop_painting();
        } else {
            asset.start_painting();
        }
    }
    if switch {
        asset.uv.cutting = !asset.uv.cutting;
        asset.paint.on = false;
        asset.uv.hover = None;
    }
}
