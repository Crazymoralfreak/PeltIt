// SPDX-License-Identifier: Apache-2.0

//! The text font: that of the system where its file is known, with a
//! semi-bold one for headings. The built-in font stands behind it.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use eframe::egui::{self, FontData, FontFamily};
use peltit_ui_kit::controls::STRONG;

#[cfg(target_os = "windows")]
const FILES: Option<(&str, &str)> = Some(("segoeui.ttf", "seguisb.ttf"));
#[cfg(not(target_os = "windows"))]
const FILES: Option<(&str, &str)> = None;

fn read(name: &str) -> Option<Arc<FontData>> {
    let root = std::env::var_os("SystemRoot")?;
    let bytes = std::fs::read(Path::new(&root).join("Fonts").join(name)).ok()?;
    let mut data = FontData::from_owned(bytes);
    // Its letters sit low in their line; next to an icon that shows.
    data.tweak.y_offset_factor = -0.12;
    Some(Arc::new(data))
}

/// The regular and semi-bold fonts, read once.
fn system() -> &'static Option<(Arc<FontData>, Arc<FontData>)> {
    static FONTS: OnceLock<Option<(Arc<FontData>, Arc<FontData>)>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let (regular, strong) = FILES?;
        Some((read(regular)?, read(strong)?))
    })
}

/// Binds the fonts of the interface.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Arrows and signs the text font lacks are in the monospace one.
    let mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .and_then(|names| names.first().cloned());
    let text = fonts.families.entry(FontFamily::Proportional).or_default();
    text.extend(mono);
    let mut strong = text.clone();
    if let Some((regular_data, strong_data)) = system() {
        text.insert(0, "system".into());
        strong.insert(0, "system-strong".into());
        fonts
            .font_data
            .insert("system".into(), Arc::clone(regular_data));
        fonts
            .font_data
            .insert("system-strong".into(), Arc::clone(strong_data));
    }
    fonts
        .families
        .insert(FontFamily::Name(STRONG.into()), strong);
    ctx.set_fonts(fonts);
}
