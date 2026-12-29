// SPDX-License-Identifier: Apache-2.0

//! The controls of the interface, made once: every screen and dialog is put
//! together from these, so they look and answer the same everywhere.
//! Each has its normal, hovered, pressed, focused and disabled state.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Id, Rect, Response, Role, Sense, Stroke, StrokeKind,
    Ui, Vec2, Widget, WidgetInfo, vec2,
};

use crate::{CARD_RADIUS, Icon, Palette, RADIUS};

/// The font family of headings and picked items. The window binds it to a
/// semi-bold font; see [`strong`].
pub const STRONG: &str = "strong";

/// The semi-bold font, or the ordinary one where there is none.
pub fn strong(ui: &Ui, size: f32) -> FontId {
    let family = FontFamily::Name(STRONG.into());
    if ui.fonts(|f| f.families().contains(&family)) {
        FontId::new(size, family)
    } else {
        FontId::proportional(size)
    }
}

fn slot() -> Id {
    Id::unique("peltit-palette")
}

/// Makes `palette` the one the controls draw with; once per frame.
pub fn set_palette(ctx: &egui::Context, palette: Palette) {
    ctx.data_mut(|d| d.insert_temp(slot(), Arc::new(palette)));
}

/// The palette set by [`set_palette`].
pub fn palette(ui: &Ui) -> Arc<Palette> {
    ui.data(|d| d.get_temp(slot()))
        .unwrap_or_else(|| Arc::new(crate::fallback_palette()))
}

/// The ring that shows where the keyboard is.
fn focus_ring(ui: &Ui, p: &Palette, rect: Rect, radius: u8, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius.saturating_add(2)),
            Stroke::new(2.0, p.accent),
            StrokeKind::Outside,
        );
    }
}

/// From 0 to 1 while the pointer is over the control.
fn hover(ui: &Ui, response: &Response) -> f32 {
    ui.ctx()
        .animate_bool_responsive(response.id.with("hover"), response.hovered())
}

/// What a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// The one main action of a screen or dialog.
    Primary,
    /// Destroys something.
    Danger,
    /// A quiet action next to others.
    Ghost,
    /// Leads further, like a link.
    Link,
}

/// A button with a text and maybe an icon.
#[must_use]
pub struct Button {
    text: String,
    icon: Option<Icon>,
    kind: Kind,
}

impl Button {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            kind: Kind::Plain,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
}

impl Widget for Button {
    fn ui(self, ui: &mut Ui) -> Response {
        let p = palette(ui);
        let (fill, over, ink, line) = match self.kind {
            Kind::Plain => (p.control(), p.control_over(), p.text, p.divider()),
            Kind::Primary => (p.accent, p.over(p.accent), p.on_accent, p.accent),
            Kind::Danger => (p.danger, p.over(p.danger), p.ink_on(p.danger), p.danger),
            Kind::Ghost => (
                Color32::TRANSPARENT,
                p.control(),
                p.text,
                Color32::TRANSPARENT,
            ),
            Kind::Link => (
                Color32::TRANSPARENT,
                p.control(),
                p.accent,
                Color32::TRANSPARENT,
            ),
        };
        let font = match self.kind {
            Kind::Plain | Kind::Ghost => FontId::proportional(13.0),
            _ => strong(ui, 13.0),
        };
        let icon = if self.icon.is_some() { 23.0 } else { 0.0 };
        // A long text ends with an ellipsis rather than widening its panel.
        let room = (ui.max_rect().width() - icon - 24.0).max(48.0);
        let galley = short(ui, &self.text, font, ink, room);
        let cut = galley.elided;
        let size = vec2(galley.size().x + icon + 24.0, 34.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &self.text));
        if ui.is_rect_visible(rect) {
            let t = hover(ui, &response);
            let pressed = response.is_pointer_button_down_on();
            let rect = if pressed { rect.shrink(1.0) } else { rect };
            ui.painter().rect(
                rect,
                CornerRadius::same(RADIUS),
                fill.lerp_to_gamma(over, t),
                Stroke::new(1.0, line),
                StrokeKind::Inside,
            );
            let mut x = rect.left() + 12.0;
            if let Some(i) = self.icon {
                let box_ =
                    Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), Vec2::splat(16.0));
                i.paint(ui.painter(), box_, ink);
                x += icon;
            }
            let y = rect.center().y - galley.size().y / 2.0;
            ui.painter().galley(egui::pos2(x, y), galley, ink);
            focus_ring(ui, &p, rect, RADIUS, &response);
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if cut {
            return response.on_hover_text(self.text);
        }
        response
    }
}

/// A square button with an icon only. `label` is its tooltip and its name
/// for screen readers.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, on: bool) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, label));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let (fill, ink) = if on {
            (p.soft(p.accent), p.ink_on_soft(p.accent))
        } else {
            (Color32::TRANSPARENT.lerp_to_gamma(p.control(), t), p.text)
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS), fill);
        icon.paint(ui.painter(), rect.shrink(7.0), ink);
        focus_ring(ui, &p, rect, RADIUS, &response);
    }
    response.on_hover_text(label)
}

/// A line of the side navigation.
pub fn nav_item(ui: &mut Ui, icon: Icon, label: &str, on: bool) -> Response {
    line(ui, Some(icon), label, on, Role::Tab, 36.0)
}

/// A line of a menu; the picked one has a tick.
pub fn menu_item(ui: &mut Ui, label: &str, on: bool) -> Response {
    let icon = on.then_some(Icon::CHECK);
    line(ui, icon, label, on, Role::MenuItemRadio, 32.0)
}

/// A line of a menu that does something, with the keys that do the same.
pub fn menu_action(ui: &mut Ui, icon: Icon, label: &str, keys: &str) -> Response {
    let p = palette(ui);
    let response = line(ui, Some(icon), label, false, Role::MenuItem, 32.0);
    let ink = if ui.is_enabled() {
        p.text_muted
    } else {
        p.border
    };
    ui.painter().text(
        response.rect.right_center() - vec2(10.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        keys,
        FontId::proportional(12.0),
        ink,
    );
    response
}

fn line(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    on: bool,
    role: Role,
    height: f32,
) -> Response {
    let p = palette(ui);
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(role, enabled, on, label));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let (fill, ink, font) = if on {
            (p.soft(p.accent), p.ink_on_soft(p.accent), strong(ui, 14.0))
        } else {
            (
                Color32::TRANSPARENT.lerp_to_gamma(p.control(), t),
                p.text,
                FontId::proportional(14.0),
            )
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS), fill);
        let box_ = Rect::from_center_size(
            egui::pos2(rect.left() + 19.0, rect.center().y),
            Vec2::splat(18.0),
        );
        if let Some(icon) = icon {
            icon.paint(ui.painter(), box_, ink);
        }
        let galley = short(ui, label, font, ink, rect.width() - 46.0);
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter()
            .galley(egui::pos2(rect.left() + 38.0, y), galley, ink);
        focus_ring(ui, &p, rect, RADIUS, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One line of text that ends with an ellipsis where the room ends.
fn short(
    ui: &Ui,
    text: &str,
    font: FontId,
    ink: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// A line of a list with a name and a quiet detail under it, `width` wide.
pub fn entry(ui: &mut Ui, name: &str, detail: &str, on: bool, width: f32) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 46.0), Sense::click());
    let enabled = ui.is_enabled();
    let label = format!("{name}: {detail}");
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, enabled, on, &label));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let (fill, ink, quiet) = if on {
            let ink = p.ink_on_soft(p.accent);
            (p.soft(p.accent), ink, ink)
        } else {
            let fill = Color32::TRANSPARENT.lerp_to_gamma(p.control(), t);
            (fill, p.text, p.text_muted)
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS), fill);
        let room = rect.width() - 20.0;
        let name = short(ui, name, strong(ui, 13.0), ink, room);
        let detail = short(ui, detail, FontId::proportional(12.5), quiet, room);
        let top = rect.min + vec2(10.0, 5.0);
        ui.painter().galley(top, name, ink);
        ui.painter().galley(top + vec2(0.0, 18.0), detail, quiet);
        focus_ring(ui, &p, rect, RADIUS, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An on/off switch with its label; returns whether it was changed.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let p = palette(ui);
    // A long label takes more lines rather than widening its panel.
    let room = (ui.max_rect().width() - 50.0).max(60.0);
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout(label.to_owned(), font, p.text, room);
    let size = vec2(galley.size().x + 50.0, (galley.size().y + 6.0).max(32.0));
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, *on, label));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(response.id, *on);
        let track = Rect::from_min_size(
            egui::pos2(rect.left(), rect.center().y - 10.0),
            vec2(38.0, 20.0),
        );
        ui.painter().rect(
            track,
            CornerRadius::same(10),
            p.surface_sunken.lerp_to_gamma(p.accent, t),
            Stroke::new(1.0, p.border.lerp_to_gamma(p.accent, t)),
            StrokeKind::Inside,
        );
        let x = egui::lerp(track.left() + 10.0..=track.right() - 10.0, t);
        ui.painter().circle_filled(
            egui::pos2(x, track.center().y),
            6.0,
            p.border.lerp_to_gamma(p.on_accent, t),
        );
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter()
            .galley(egui::pos2(rect.left() + 50.0, y), galley, p.text);
        focus_ring(ui, &p, track, 10, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A few choices in one frame, of which one is on; gives the one clicked.
pub fn segments(ui: &mut Ui, labels: &[String], on: usize) -> Option<usize> {
    let p = palette(ui);
    let size = vec2(ui.available_width(), 34.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let edge = Stroke::new(1.0, p.border);
    let round = CornerRadius::same(RADIUS);
    ui.painter()
        .rect(rect, round, p.surface_sunken, edge, StrokeKind::Inside);
    let inner = rect.shrink(3.0);
    let wide = inner.width() / labels.len().max(1) as f32;
    let mut out = None;
    for (i, label) in labels.iter().enumerate() {
        let at = inner.min + vec2(wide * i as f32, 0.0);
        let place = Rect::from_min_size(at, vec2(wide, inner.height()));
        let id = ui.scope_id().with(("segment", i, label));
        let response = ui.interact(place, id, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, i == on, label));
        let t = hover(ui, &response);
        let (fill, ink, font) = if i == on {
            (p.soft(p.accent), p.ink_on_soft(p.accent), strong(ui, 13.0))
        } else {
            let fill = Color32::TRANSPARENT.lerp_to_gamma(p.control(), t);
            (fill, p.text, FontId::proportional(13.0))
        };
        ui.painter()
            .rect_filled(place, CornerRadius::same(RADIUS - 2), fill);
        let text = short(ui, label, font, ink, wide - 8.0);
        let cut = text.elided;
        ui.painter()
            .galley(place.center() - text.size() / 2.0, text, ink);
        focus_ring(ui, &p, place, RADIUS - 2, &response);
        if response.clicked() && i != on {
            out = Some(i);
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if cut {
            response.on_hover_text(label);
        }
    }
    out
}

/// How the number of a [`level`] is written.
#[derive(Clone, Copy)]
pub struct Unit<'a> {
    /// Shown is the value times this.
    pub times: f64,
    pub end: &'a str,
    pub decimals: usize,
    /// Small values get as much of the slider as large ones.
    pub log: bool,
}

impl Unit<'_> {
    pub const SHARE: Unit<'static> = Unit {
        times: 100.0,
        end: "%",
        decimals: 0,
        log: false,
    };
}

/// A name, its number, and a slider as wide as the panel under both.
pub fn level(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    unit: Unit<'_>,
) -> bool {
    let p = palette(ui);
    let (low, high) = (f64::from(*range.start()), f64::from(*range.end()));
    let mut shown = f64::from(*value) * unit.times;
    let ends = low * unit.times..=high * unit.times;
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            let room = (ui.available_width() - 78.0).max(40.0);
            let text = short(ui, name, FontId::proportional(13.0), p.text_muted, room);
            let (rect, label) = ui.allocate_exact_size(vec2(room, 20.0), Sense::hover());
            label.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
            let y = rect.center().y - text.size().y / 2.0;
            ui.painter()
                .galley(egui::pos2(rect.left(), y), text, p.text_muted);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let speed = if unit.log {
                    shown.abs().max(1e-6) * 0.01
                } else {
                    (high - low) * unit.times / 300.0
                };
                let number = egui::DragValue::new(&mut shown)
                    .range(ends.clone())
                    .speed(speed)
                    .max_decimals(unit.decimals)
                    .suffix(unit.end);
                changed |= ui.add(number).labelled_by(label.id).changed();
            });
        });
        ui.spacing_mut().slider_width = ui.available_width() - 2.0;
        let slider = egui::Slider::new(&mut shown, ends)
            .show_value(false)
            .logarithmic(unit.log && low > 0.0);
        let slider = ui.add(slider);
        ui.ctx()
            .accesskit_node_builder(slider.id, |n| n.set_label(name.to_owned()));
        changed |= slider.changed();
    });
    if changed {
        *value = ((shown / unit.times) as f32).clamp(*range.start(), *range.end());
    }
    changed
}

/// A short word that is on or off, with a tick when it is on.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let p = palette(ui);
    let ink = if on {
        p.ink_on_soft(p.accent)
    } else {
        p.text_muted
    };
    let font = if on {
        strong(ui, 12.5)
    } else {
        FontId::proportional(12.5)
    };
    let text = short(ui, label, font, ink, 200.0);
    let tick = if on { 17.0 } else { 0.0 };
    let size = vec2(text.size().x + tick + 20.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let fill = if on {
            p.soft(p.accent)
        } else {
            Color32::TRANSPARENT.lerp_to_gamma(p.control(), t)
        };
        let line = if on { p.accent } else { p.border };
        ui.painter().rect(
            rect,
            CornerRadius::same(14),
            fill,
            Stroke::new(1.0, line),
            StrokeKind::Inside,
        );
        if on {
            let at = egui::pos2(rect.left() + 16.0, rect.center().y);
            Icon::CHECK.paint(
                ui.painter(),
                Rect::from_center_size(at, Vec2::splat(14.0)),
                ink,
            );
        }
        let at = egui::pos2(
            rect.left() + 10.0 + tick,
            rect.center().y - text.size().y / 2.0,
        );
        ui.painter().galley(at, text, ink);
        focus_ring(ui, &p, rect, 14, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A section of a card that opens and closes; closed at first.
pub fn fold(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    use egui::collapsing_header::CollapsingState;
    let p = palette(ui);
    let id = ui.scope_id().with(title);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if response.clicked() {
        state.toggle(ui);
    }
    let (enabled, open) = (ui.is_enabled(), state.is_open());
    response.widget_info(|| WidgetInfo::selected(Role::DisclosureTriangle, enabled, open, title));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let icon = if open { Icon::DOWN } else { Icon::RIGHT };
        let at = egui::pos2(rect.left() + 8.0, rect.center().y);
        let ink = p.text_muted.lerp_to_gamma(p.text, t);
        icon.paint(
            ui.painter(),
            Rect::from_center_size(at, vec2(18.0, 18.0)),
            ink,
        );
        let text = short(ui, title, strong(ui, 13.0), p.text, rect.width() - 24.0);
        let y = rect.center().y - text.size().y / 2.0;
        ui.painter()
            .galley(egui::pos2(rect.left() + 24.0, y), text, p.text);
        focus_ring(ui, &p, rect, 6, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    state.show_body_unindented(ui, body);
}

/// A short word on a tinted pill: a state or a count.
pub fn badge(ui: &mut Ui, text: &str, tone: Color32) -> Response {
    let p = palette(ui);
    let ink = p.ink_on_soft(tone);
    let room = (ui.max_rect().width() - 18.0).max(48.0);
    let galley = short(ui, text, strong(ui, 12.0), ink, room);
    let cut = galley.elided;
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(18.0, 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), p.soft(tone));
    ui.painter().galley(rect.min + vec2(9.0, 3.0), galley, ink);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    if cut {
        return response.on_hover_text(text);
    }
    response
}

/// A titled card of a page.
pub fn card<R>(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.surface_raised)
        .stroke(Stroke::new(1.0, p.divider()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, title, 15.0);
            ui.add_space(8.0);
            body(ui)
        })
        .inner
}

/// A heading of `size`.
pub fn heading(ui: &mut Ui, text: &str, size: f32) -> Response {
    let p = palette(ui);
    let font = strong(ui, size);
    ui.label(egui::RichText::new(text).font(font).color(p.text))
}

/// Text that explains, in the quiet colour.
pub fn hint(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui);
    ui.label(egui::RichText::new(text).size(13.0).color(p.text_muted))
}

/// The ordinary width of a dialog.
pub const DIALOG: f32 = 460.0;

/// What a dialog asks to do with itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogAnswer {
    Open,
    /// Escape, the cross or a click beside the dialog.
    Dismissed,
}

/// A dialog over a dimmed window: a title, a body that scrolls when it is
/// long, and a line of buttons, the main one at the right.
pub fn dialog(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    close_label: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
    footer: impl FnOnce(&mut Ui),
) -> DialogAnswer {
    let mut dismissed = false;
    let room = ctx.content_rect();
    let modal = egui::Modal::new(Id::unique(id))
        .backdrop_color(Color32::from_black_alpha(115))
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let p = palette(ui);
            egui::Frame::new()
                .fill(p.surface_raised)
                .stroke(Stroke::new(1.0, p.divider()))
                .corner_radius(CornerRadius::same(CARD_RADIUS))
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 40,
                    spread: 0,
                    color: Color32::from_black_alpha(if p.dark { 140 } else { 56 }),
                })
                .show(ui, |ui| {
                    ui.set_width(width.min(room.width() - 48.0));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 20,
                            right: 12,
                            top: 12,
                            bottom: 6,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                heading(ui, title, 16.0);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        dismissed |=
                                            icon_button(ui, Icon::CLOSE, close_label, false)
                                                .clicked();
                                    },
                                );
                            });
                        });
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            right: 12,
                            ..egui::Margin::symmetric(20, 10)
                        })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            egui::ScrollArea::vertical()
                                .max_height((room.height() - 220.0).max(80.0))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    // The bar stands beside the content, not over it.
                                    ui.set_width(ui.available_width() - 8.0);
                                    body(ui);
                                });
                        });
                    ui.add_space(8.0);
                    let y = ui.cursor().top();
                    ui.painter()
                        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, p.divider()));
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(20, 12))
                        .show(ui, |ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                footer,
                            );
                        });
                });
        });
    if modal.should_close() || dismissed {
        DialogAnswer::Dismissed
    } else {
        DialogAnswer::Open
    }
}

/// A card that shows a theme in its own colours and picks it.
pub fn theme_card(ui: &mut Ui, theme: &Palette, name: &str, on: bool) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(132.0, 120.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, name));
    if ui.is_rect_visible(rect) {
        let t = hover(ui, &response);
        let sample = Rect::from_min_size(rect.min, vec2(132.0, 78.0));
        let r = CornerRadius::same(RADIUS);
        let painter = ui.painter();
        painter.rect_filled(sample, r, theme.surface);
        let side = Rect::from_min_max(
            sample.min,
            egui::pos2(sample.left() + 34.0, sample.bottom()),
        );
        painter.rect_filled(
            side,
            CornerRadius {
                nw: RADIUS,
                sw: RADIUS,
                ne: 0,
                se: 0,
            },
            theme.surface_raised,
        );
        let bar = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
            painter.rect_filled(
                Rect::from_min_size(sample.min + vec2(x, y), vec2(w, h)),
                CornerRadius::same(2),
                c,
            );
        };
        bar(7.0, 12.0, 20.0, 5.0, theme.accent);
        bar(7.0, 23.0, 16.0, 4.0, theme.text_muted);
        bar(7.0, 33.0, 18.0, 4.0, theme.text_muted);
        bar(44.0, 12.0, 46.0, 6.0, theme.text);
        bar(44.0, 25.0, 74.0, 4.0, theme.text_muted);
        bar(44.0, 34.0, 60.0, 4.0, theme.text_muted);
        bar(88.0, 56.0, 32.0, 12.0, theme.accent);
        let line = if on {
            Stroke::new(2.0, p.accent)
        } else {
            Stroke::new(1.0, p.divider().lerp_to_gamma(p.border, t))
        };
        painter.rect_stroke(sample, r, line, StrokeKind::Outside);
        // A long name takes two lines instead of running into the next card.
        let mut job = egui::text::LayoutJob::simple(
            name.to_owned(),
            if on {
                strong(ui, 13.0)
            } else {
                FontId::proportional(13.0)
            },
            if on { p.accent } else { p.text },
            sample.width(),
        );
        job.halign = egui::Align::Center;
        let galley = painter.layout_job(job);
        painter.galley(
            egui::pos2(rect.center().x, sample.bottom() + 6.0),
            galley,
            p.text,
        );
        focus_ring(ui, &p, sample, RADIUS, &response);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A round swatch that picks a colour.
pub fn swatch(ui: &mut Ui, colour: Color32, name: &str, on: bool) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, name));
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        ui.painter().circle_filled(c, 11.0, colour);
        if on {
            ui.painter()
                .circle_stroke(c, 15.0, Stroke::new(2.0, p.text));
        }
        focus_ring(ui, &p, rect, 18, &response);
    }
    response.on_hover_text(name)
}

/// A note in the corner of the window that goes by itself. Returns whether
/// it was closed by hand.
pub fn toast(ui: &mut Ui, icon: Icon, tone: Color32, text: &str, close_label: &str) -> bool {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.surface_raised)
        .stroke(Stroke::new(1.0, p.divider()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 120 } else { 40 }),
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                icon.paint(ui.painter(), rect, tone);
                ui.scope(|ui| {
                    ui.set_max_width(320.0);
                    ui.add(egui::Label::new(egui::RichText::new(text).size(13.0)).wrap());
                });
                icon_button(ui, Icon::CLOSE, close_label, false).clicked()
            })
            .inner
        })
        .inner
}

/// The shade a tour lays over everything but the thing it shows, `t` from
/// 0 to 1.
pub fn shade(painter: &egui::Painter, rect: Rect, t: f32) {
    let alpha = (118.0 * t.clamp(0.0, 1.0)) as u8;
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(alpha));
}

/// The ring around what a tour shows: a clear line in a soft glow.
pub fn spotlight(painter: &egui::Painter, p: &Palette, rect: Rect, t: f32) {
    for (out, alpha) in [(7.0, 0.10), (4.5, 0.18), (2.5, 0.30)] {
        painter.rect_stroke(
            rect.expand(out),
            CornerRadius::same(RADIUS + out as u8),
            Stroke::new(2.5, p.accent.gamma_multiply(alpha * t)),
            StrokeKind::Middle,
        );
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(RADIUS),
        Stroke::new(2.0, p.accent.gamma_multiply(t)),
        StrokeKind::Outside,
    );
}

/// The small arrow from the hint of a tour to what it shows. `toward` is
/// the direction it points in.
pub fn pointer(painter: &egui::Painter, p: &Palette, tip: egui::Pos2, toward: Vec2) {
    let side = toward.rot90() * 8.0;
    let base = tip - toward * 9.0;
    painter.add(egui::Shape::convex_polygon(
        vec![tip, base + side, base - side],
        p.surface_raised,
        Stroke::NONE,
    ));
}
