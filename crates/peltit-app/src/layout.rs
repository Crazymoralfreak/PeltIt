// SPDX-License-Identifier: Apache-2.0

//! The panels of the asset page: moved, resized and hidden by the user,
//! with ready layouts for each kind of work and the user's own.

use std::collections::BTreeMap;

use eframe::egui::{self, Ui, vec2};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use peltit_i18n::Localizer;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_ui_kit::{Icon, Palette};
use serde::{Deserialize, Serialize};

use crate::asset::Asset;
use crate::{PeltItApp, maps_view, paint_panel, parameters, tour, uv_view, view3d};

/// A panel of the asset page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Panel {
    View,
    Uv,
    Maps,
    Parameters,
    Materials,
    Graph,
    Paint,
}

impl Panel {
    pub const ALL: [Panel; 7] = [
        Panel::View,
        Panel::Uv,
        Panel::Maps,
        Panel::Materials,
        Panel::Graph,
        Panel::Paint,
        Panel::Parameters,
    ];

    fn title_key(self) -> &'static str {
        match self {
            Panel::View => "panel-view",
            Panel::Uv => "panel-uv",
            Panel::Maps => "panel-maps",
            Panel::Parameters => "panel-parameters",
            Panel::Materials => "panel-materials",
            Panel::Graph => "panel-graph",
            Panel::Paint => "panel-paint",
        }
    }

    /// The title and the hint of the panel while there is nothing in it.
    fn empty_keys(self) -> (&'static str, &'static str) {
        match self {
            Panel::View => ("asset-empty", "asset-empty-next"),
            Panel::Uv => ("panel-uv-empty", "panel-uv-empty-next"),
            Panel::Maps => ("panel-maps-empty", "panel-maps-empty-next"),
            Panel::Parameters => ("panel-parameters-empty", "panel-parameters-empty-next"),
            Panel::Materials => ("panel-materials", "shelf-empty"),
            Panel::Graph => ("flow-empty", "flow-empty-next"),
            Panel::Paint => ("panel-paint-empty", "panel-paint-empty-next"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Panel::View => Icon::ASSET,
            Panel::Uv => Icon::UV,
            Panel::Maps => Icon::CHANNELS,
            Panel::Parameters => Icon::GEAR,
            Panel::Materials => Icon::SPHERE,
            Panel::Graph => Icon::FLOW,
            Panel::Paint => Icon::BRUSH,
        }
    }
}

/// A layout that comes with the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Uv,
    Baking,
    Materials,
    Painting,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Uv,
        Preset::Baking,
        Preset::Materials,
        Preset::Painting,
    ];

    /// How it is written in the layout file.
    pub fn id(self) -> &'static str {
        match self {
            Preset::Uv => "@uv",
            Preset::Baking => "@baking",
            Preset::Materials => "@materials",
            Preset::Painting => "@painting",
        }
    }

    fn name_key(self) -> &'static str {
        match self {
            Preset::Uv => "layout-uv",
            Preset::Baking => "layout-baking",
            Preset::Materials => "layout-materials",
            Preset::Painting => "layout-painting",
        }
    }

    fn make(self) -> DockState<Panel> {
        let mut dock = DockState::new(vec![Panel::View]);
        let tree = dock.main_surface_mut();
        let side = match self {
            Preset::Painting => vec![Panel::Paint, Panel::Parameters],
            // It comes when the brush is taken.
            _ => vec![Panel::Parameters],
        };
        let [view, _] = tree.split_right(NodeIndex::root(), 0.78, side);
        match self {
            Preset::Uv => {
                let side = vec![Panel::Uv, Panel::Maps, Panel::Materials, Panel::Graph];
                tree.split_right(view, 0.5, side);
            }
            Preset::Baking => {
                let [_, uv] = tree.split_right(view, 0.62, vec![Panel::Uv]);
                tree.split_below(uv, 0.5, vec![Panel::Maps, Panel::Materials, Panel::Graph]);
            }
            Preset::Materials => {
                let low = vec![Panel::Materials, Panel::Maps, Panel::Uv];
                let [_, low] = tree.split_below(view, 0.55, low);
                tree.split_right(low, 0.42, vec![Panel::Graph]);
            }
            Preset::Painting => {
                let low = vec![Panel::Materials, Panel::Graph, Panel::Maps, Panel::Uv];
                tree.split_below(view, 0.7, low);
            }
        }
        dock
    }
}

/// The layout in use and the user's own ones, as kept in `layout.ron`.
#[derive(Clone, Serialize, Deserialize)]
pub struct Layouts {
    dock: DockState<Panel>,
    /// The id of a preset or the name of a layout in `own`.
    pub chosen: String,
    own: BTreeMap<String, DockState<Panel>>,
    /// The name being typed for a new layout.
    #[serde(skip)]
    name: String,
}

impl Default for Layouts {
    fn default() -> Self {
        Self {
            dock: Preset::Baking.make(),
            chosen: Preset::Baking.id().to_owned(),
            own: BTreeMap::new(),
            name: String::new(),
        }
    }
}

/// Whether `dock` can be shown: each panel at most once, the 3D view there.
fn sound(dock: &DockState<Panel>) -> bool {
    let count = |panel| dock.iter_all_tabs().filter(|(_, t)| **t == panel).count();
    count(Panel::View) == 1 && Panel::ALL.into_iter().all(|p| count(p) <= 1)
}

impl Layouts {
    /// Reads what [`Layouts::to_text`] wrote; anything else gives the
    /// standard layout.
    pub fn from_text(text: &str) -> Self {
        let mut layouts: Layouts = ron::from_str(text).unwrap_or_default();
        layouts.own.retain(|_, dock| sound(dock));
        if sound(&layouts.dock) {
            layouts
        } else {
            Self {
                own: layouts.own,
                ..Self::default()
            }
        }
    }

    pub fn to_text(&self) -> String {
        ron::to_string(self).unwrap_or_default()
    }

    pub fn shows(&self, panel: Panel) -> bool {
        self.dock.iter_all_tabs().any(|(_, t)| *t == panel)
    }

    fn set_shown(&mut self, panel: Panel, shown: bool) {
        if shown && !self.shows(panel) {
            // Beside the parameters, when they are there.
            if let Some(place) = self.dock.find_tab(&Panel::Parameters) {
                self.dock.set_focused_node_and_surface(place.node_path());
            }
            self.dock.push_to_focused_leaf(panel);
        } else if !shown && panel != Panel::View {
            self.dock.retain_tabs(|t| *t != panel);
        }
    }

    /// Brings a panel to the front, and back if it was closed.
    pub fn open(&mut self, panel: Panel) {
        self.set_shown(panel, true);
        if let Some(place) = self.dock.find_tab(&panel) {
            let _ = self.dock.set_active_tab(place);
        }
    }

    /// Takes the layout `id` as it was made or saved.
    pub fn choose(&mut self, id: &str) {
        let made = Preset::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .map(Preset::make)
            .or_else(|| self.own.get(id).cloned());
        if let Some(dock) = made {
            self.dock = dock;
            self.chosen = id.to_owned();
        }
    }

    /// Keeps the layout as it is now under `name`.
    pub fn keep(&mut self, name: &str) {
        let name = name.trim().trim_start_matches('@').to_owned();
        if !name.is_empty() {
            self.own.insert(name.clone(), self.dock.clone());
            self.chosen = name;
        }
    }

    fn forget(&mut self, name: &str) {
        self.own.remove(name);
        if self.chosen == name {
            self.choose(Preset::Baking.id());
        }
    }
}

struct Viewer<'a> {
    tr: &'a Localizer,
    asset: &'a mut Asset,
    shelf: &'a mut crate::shelf::Shelf,
    flow: &'a mut crate::flow::Flow,
    brushes: &'a mut crate::brushes::Brushes,
    describe: &'a mut crate::describe_card::Describe,
}

impl TabViewer for Viewer<'_> {
    type Tab = Panel;

    fn id(&mut self, tab: &mut Panel) -> egui::Id {
        egui::Id::unique(("panel", *tab))
    }

    fn title(&mut self, tab: &mut Panel) -> egui::WidgetText {
        self.tr.tr(tab.title_key()).into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Panel) {
        let started = !self.asset.history.now().is_empty() || !self.asset.jobs.is_empty();
        match tab {
            Panel::View if self.asset.visible().is_some() => {
                return view3d::show(ui, self.asset, self.tr);
            }
            Panel::Uv if uv_view::ready(self.asset) => {
                return uv_view::show(ui, self.asset, self.tr);
            }
            Panel::Maps if self.asset.bake.done.is_some() => {
                return maps_view::show(ui, self.asset, self.tr);
            }
            Panel::Parameters if started => return parameters::show(ui, self.asset, self.tr),
            Panel::Paint if self.asset.can_paint() => {
                let tools = (&mut *self.brushes, &mut *self.describe);
                return paint_panel::show(ui, self.asset, self.shelf, tools, self.tr);
            }
            Panel::Materials => return self.shelf.show(ui, self.asset, self.tr),
            Panel::Graph if !self.asset.worn().is_empty() => {
                return self.flow.show(ui, self.asset, self.tr);
            }
            _ => {}
        }
        let (title, next) = tab.empty_keys();
        let more = if *tab == Panel::View && !started {
            230.0
        } else {
            0.0
        };
        empty(ui, tab.icon(), &self.tr.tr(title), &self.tr.tr(next), more);
        if *tab == Panel::View && !started {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| crate::link::button(ui, self.asset, self.tr));
            ui.add_space(12.0);
            crate::examples::cards(ui, self.asset, self.tr);
        }
    }

    fn is_closeable(&self, tab: &Panel) -> bool {
        *tab != Panel::View
    }

    fn allowed_in_windows(&self, _tab: &mut Panel) -> bool {
        false
    }
}

/// A place with nothing in it yet: what will be here and what to do.
/// `more`: the height of what comes below it.
fn empty(ui: &mut Ui, icon: Icon, title: &str, next: &str, more: f32) {
    let p = controls::palette(ui);
    let room = ui.available_rect_before_wrap();
    ui.vertical_centered(|ui| {
        ui.add_space(((room.height() - 170.0 - more) / 2.0).max(12.0));
        let (circle, _) = ui.allocate_exact_size(vec2(72.0, 72.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(circle.center(), 36.0, p.soft(p.accent));
        icon.paint(ui.painter(), circle.shrink(20.0), p.ink_on_soft(p.accent));
        ui.add_space(10.0);
        ui.scope(|ui| {
            ui.set_max_width(380.0_f32.min(room.width() - 16.0));
            controls::heading(ui, title, 16.0);
            controls::hint(ui, next);
        });
    });
}

fn style(ui: &Ui, p: &Palette) -> egui_dock::Style {
    let mut s = egui_dock::Style::from_egui(ui.style());
    let round = egui::CornerRadius {
        nw: peltit_ui_kit::RADIUS,
        ne: peltit_ui_kit::RADIUS,
        sw: 0,
        se: 0,
    };
    s.main_surface_border_stroke = egui::Stroke::NONE;
    s.separator.width = 1.0;
    s.separator.extra_interact_width = 8.0;
    s.separator.color_idle = p.divider();
    s.separator.color_hovered = p.accent;
    s.separator.color_dragged = p.accent;
    s.tab_bar.bg_fill = p.surface_raised;
    s.tab_bar.height = 34.0;
    s.tab_bar.hline_color = p.divider();
    s.tab_bar.corner_radius = egui::CornerRadius::ZERO;
    s.buttons.close_tab_color = p.text_muted;
    s.buttons.close_tab_active_color = p.text;
    s.buttons.close_tab_bg_fill = p.control_over();
    s.overlay.selection_color = p.accent.gamma_multiply(0.3);
    s.tab.tab_body.bg_fill = p.surface;
    s.tab.tab_body.stroke = egui::Stroke::NONE;
    s.tab.tab_body.corner_radius = egui::CornerRadius::ZERO;
    s.tab.tab_body.inner_margin = egui::Margin::ZERO;
    s.tab.spacing = 2.0;
    for (tab, ink, ring) in [
        (&mut s.tab.active, p.text, false),
        (&mut s.tab.focused, p.text, false),
        (&mut s.tab.inactive, p.text_muted, false),
        (&mut s.tab.hovered, p.text, false),
        (&mut s.tab.active_with_kb_focus, p.text, true),
        (&mut s.tab.focused_with_kb_focus, p.text, true),
        (&mut s.tab.inactive_with_kb_focus, p.text_muted, true),
    ] {
        tab.bg_fill = p.surface;
        tab.text_color = ink;
        tab.corner_radius = round;
        tab.outline_color = if ring { p.accent } else { p.divider() };
    }
    s.tab.inactive.bg_fill = p.surface_raised;
    s.tab.hovered.bg_fill = p.control();
    s
}

/// egui_dock gives its separators no name; a screen reader needs one.
fn name_separators(ctx: &egui::Context, tr: &Localizer) {
    let draggable: Vec<egui::Id> = ctx.viewport(|v| {
        let widgets = v.this_pass.widgets.layers();
        widgets
            .flat_map(|(_, rects)| rects)
            .filter(|w| w.sense.senses_drag())
            .map(|w| w.id)
            .collect()
    });
    for id in draggable {
        ctx.accesskit_node_builder(id, |node| {
            if node.role() == egui::accesskit::Role::Splitter && node.label().is_none() {
                node.set_label(tr.tr("panel-separator"));
            }
        });
    }
}

impl PeltItApp {
    /// Draws the panels under the header of the asset page.
    pub(crate) fn panels(&mut self, ui: &mut Ui) {
        let p = controls::palette(ui);
        if std::mem::take(&mut self.asset.paint.reveal) {
            self.layouts.open(Panel::Paint);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show(ui, |ui| {
                let style = style(ui, &p);
                DockArea::new(&mut self.layouts.dock)
                    .style(style)
                    .show_leaf_close_all_buttons(false)
                    .show_leaf_collapse_buttons(false)
                    .show_inside(
                        ui,
                        &mut Viewer {
                            tr: &self.tr,
                            asset: &mut self.asset,
                            shelf: &mut self.shelf,
                            flow: &mut self.flow,
                            brushes: &mut self.brushes,
                            describe: &mut self.describe,
                        },
                    );
                name_separators(ui.ctx(), &self.tr);
            });
        // A drag ends with the button let go; no need to look every frame.
        if ui.input(|i| i.pointer.any_released() || i.key_released(egui::Key::Enter)) {
            self.save_layouts();
        }
    }

    pub(crate) fn save_layouts(&mut self) {
        let text = self.layouts.to_text();
        if text != self.layouts_saved {
            if let Some(saver) = &self.saver {
                saver.layout(text.clone());
            }
            self.layouts_saved = text;
        }
    }

    /// The button and menu of the layouts.
    pub(crate) fn layout_menu(&mut self, ui: &mut Ui) {
        let button = ui.add(Button::new(self.tr.tr("layout-title")).icon(Icon::PANEL));
        tour::mark(&button, tour::Target::Layout);
        let before = self.layouts.chosen.clone();
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.layout_lines(ui));
        if before != self.layouts.chosen {
            self.save_layouts();
        }
    }

    fn layout_lines(&mut self, ui: &mut Ui) {
        ui.set_width(260.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        let tr = &self.tr;
        let layouts = &mut self.layouts;
        let mut choose = None;
        for preset in Preset::ALL {
            let name = tr.tr(preset.name_key());
            if controls::menu_item(ui, &name, layouts.chosen == preset.id()).clicked() {
                choose = Some(preset.id().to_owned());
            }
        }
        let mut forget = None;
        for name in layouts.own.keys() {
            ui.horizontal(|ui| {
                ui.scope(|ui| {
                    ui.set_width(222.0);
                    if controls::menu_item(ui, name, layouts.chosen == *name).clicked() {
                        choose = Some(name.clone());
                    }
                });
                let label = tr.tr_args("layout-forget", &[("name", name)]);
                if controls::icon_button(ui, Icon::TRASH, &label, false).clicked() {
                    forget = Some(name.clone());
                }
            });
        }
        ui.separator();
        for panel in Panel::ALL {
            let mut shown = layouts.shows(panel);
            ui.add_enabled_ui(panel != Panel::View, |ui| {
                if controls::toggle(ui, &mut shown, &tr.tr(panel.title_key())).changed() {
                    layouts.set_shown(panel, shown);
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut layouts.name)
                    .hint_text(tr.tr("layout-name"))
                    .desired_width(150.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !layouts.name.trim().is_empty();
            let keep = ui
                .add_enabled(ready, Button::new(tr.tr("layout-keep")))
                .clicked();
            if ready && (keep || enter) {
                let name = std::mem::take(&mut layouts.name);
                layouts.keep(&name);
                ui.close();
            }
        });
        let reset = Button::new(tr.tr("layout-reset"))
            .icon(Icon::UNDO)
            .kind(Kind::Ghost);
        if ui.add(reset).clicked() {
            choose = Some(layouts.chosen.clone());
        }
        if let Some(name) = forget {
            layouts.forget(&name);
        }
        if let Some(id) = choose {
            layouts.choose(&id);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_survives_the_file() {
        let mut layouts = Layouts::default();
        layouts.choose(Preset::Painting.id());
        layouts.set_shown(Panel::Maps, false);
        layouts.keep(" Мои мечи ");
        let read = Layouts::from_text(&layouts.to_text());
        assert_eq!(read.chosen, "Мои мечи");
        assert!(!read.shows(Panel::Maps) && read.shows(Panel::Uv));
    }

    #[test]
    fn a_broken_file_gives_the_standard_layout() {
        for text in ["", "{", "[]", "(dock:())"] {
            let layouts = Layouts::from_text(text);
            let mut panels = Panel::ALL.into_iter().filter(|p| *p != Panel::Paint);
            assert!(panels.all(|p| layouts.shows(p)), "{text}");
        }
    }

    #[test]
    fn every_preset_has_every_panel_once_and_the_view_stays() {
        for preset in Preset::ALL {
            let mut layouts = Layouts::default();
            layouts.choose(preset.id());
            assert!(sound(&layouts.dock));
            for panel in Panel::ALL {
                let on_demand = panel == Panel::Paint && preset != Preset::Painting;
                assert_eq!(layouts.shows(panel), !on_demand);
            }
            // The brush brings its panel, and only once.
            layouts.open(Panel::Paint);
            layouts.open(Panel::Paint);
            let painting = layouts.dock.iter_all_tabs();
            assert_eq!(painting.filter(|(_, t)| **t == Panel::Paint).count(), 1);
            assert!(sound(&layouts.dock));
            layouts.set_shown(Panel::View, false);
            assert!(layouts.shows(Panel::View));
        }
    }

    #[test]
    fn a_hidden_panel_comes_back_with_reset() {
        let mut layouts = Layouts::default();
        layouts.set_shown(Panel::Uv, false);
        assert!(!layouts.shows(Panel::Uv));
        layouts.choose(&layouts.chosen.clone());
        assert!(layouts.shows(Panel::Uv));
    }
}
