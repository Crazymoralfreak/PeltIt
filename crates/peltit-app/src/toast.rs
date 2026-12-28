// SPDX-License-Identifier: Apache-2.0

//! Short notes in the corner of the window.

use std::time::Duration;

use eframe::egui;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls;

use crate::PeltItApp;
use crate::journal::Level;

/// How long a note stays, in seconds.
const STAYS: f64 = 7.0;

pub struct Toast {
    level: Level,
    text: String,
    /// When it goes; set when first shown.
    until: Option<f64>,
}

#[cfg(test)]
impl Toast {
    pub fn is_error(&self) -> bool {
        self.level == Level::Error
    }
}

impl PeltItApp {
    pub(crate) fn say(&mut self, level: Level, text: String) {
        self.toasts.push(Toast {
            level,
            text,
            until: None,
        });
    }

    pub(crate) fn show_toasts(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until.is_none_or(|u| now < u));
        let close = self.tr.tr("dialog-close");
        let mut closed = None;
        egui::Area::new(egui::Id::unique("toasts"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let p = controls::palette(ui);
                for (i, toast) in self.toasts.iter_mut().enumerate() {
                    let until = *toast.until.get_or_insert(now + STAYS);
                    ctx.request_repaint_after(Duration::from_secs_f64((until - now).max(0.0)));
                    let (icon, tone) = match toast.level {
                        Level::Info => (Icon::CHECK, p.success),
                        Level::Warning => (Icon::WARN, p.warning),
                        Level::Error => (Icon::WARN, p.danger),
                    };
                    if controls::toast(ui, icon, tone, &toast.text, &close) {
                        closed = Some(i);
                    }
                }
            });
        if let Some(i) = closed {
            self.toasts.remove(i);
        }
    }
}
