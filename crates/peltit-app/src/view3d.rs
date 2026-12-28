// SPDX-License-Identifier: Apache-2.0

//! The panel with the model: turning, moving, picking and what is shown.

use eframe::egui::{self, Rect, Sense, Ui, vec2};
use eframe::egui_wgpu::{RenderState, wgpu};
use glam::DVec2;
use peltit_i18n::Localizer;
use peltit_mesh::Fault;
use peltit_render::{Camera, Look, Shading, StandardView, Surface, View, Viewport, pick};
use peltit_ui_kit::controls::{self, Button};
use peltit_ui_kit::{Icon, Palette};

use crate::asset::Asset;

struct Gpu {
    viewport: Viewport,
    /// The number of the model on the card.
    model: Option<u64>,
    marked: Option<(u64, Fault)>,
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
    camera: Camera,
    pub shading: Shading,
    pub wires: bool,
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
    }
}

fn view_key(view: StandardView) -> &'static str {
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
        let scale = ui.ctx().pixels_per_point();
        let view = View {
            camera: self.camera,
            look: Look {
                palette: p.viewport,
                marked: p.danger,
                shading: self.shading,
                wires: self.wires,
                grid: true,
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

struct AssetView<'a> {
    model: Option<&'a crate::asset::Model>,
}

/// The whole panel; only drawn while there is a model.
pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    // Taken out for the frame, so the models can be read beside it.
    let mut view = std::mem::take(&mut asset.view);
    let model = AssetView {
        model: asset.visible(),
    };
    let p = controls::palette(ui);
    let rect = ui.available_rect_before_wrap();
    let response = ui.interact(rect, ui.scope_id().with("view"), Sense::click_and_drag());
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
    if response.clicked()
        && let (Some(at), Some(m)) = (response.interact_pointer_pos(), model.model)
    {
        let at = at - rect.center();
        let (from, along) = view.camera.ray(
            DVec2::new(f64::from(at.x), f64::from(at.y)),
            f64::from(rect.width()),
            f64::from(rect.height()),
        );
        view.picked = pick(&m.scene, from, along).and_then(|hit| {
            let part = m.scene.parts.get(hit.part)?;
            Some(Picked {
                part: part.name.clone(),
                polygon: *part.polygons.get(hit.triangle as usize)?,
            })
        });
    }
    view.paint(ui, rect, &model, &p);

    let bar = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(rect.width() - 20.0, 32.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        ui.horizontal(|ui| view.toolbar(ui, tr, &model));
    });
    let too_large = view.gpu.as_ref().is_some_and(|g| g.too_large);
    let line = if too_large {
        Some(tr.tr("view-too-large"))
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
    if view.fit {
        ui.ctx().request_repaint();
    }
    asset.view = view;
}
