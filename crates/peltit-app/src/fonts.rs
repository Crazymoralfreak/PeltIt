// SPDX-License-Identifier: Apache-2.0

//! The text font: that of the system where its file is known, with a
//! semi-bold one for headings. A font of the program stands behind it.

use std::io::Read as _;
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

/// The fonts that come with the program: for text, empty on Windows, and
/// with letters of one width.
fn own() -> [Arc<FontData>; 2] {
    let unpack = |packed: &[u8]| {
        let mut bytes = Vec::new();
        // It was packed by the build: there is nothing in it to fail.
        let _ = flate2::read::DeflateDecoder::new(packed).read_to_end(&mut bytes);
        Arc::new(FontData::from_owned(bytes))
    };
    static OWN: OnceLock<[Arc<FontData>; 2]> = OnceLock::new();
    OWN.get_or_init(|| {
        [
            unpack(include_bytes!(concat!(env!("OUT_DIR"), "/text"))),
            unpack(include_bytes!(concat!(env!("OUT_DIR"), "/mono"))),
        ]
    })
    .clone()
}

/// Binds the fonts of the interface.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    let [text_data, mono_data] = own();
    // Arrows and signs the text font lacks are in the monospace one.
    let mut text = Vec::new();
    if !(*text_data.font).as_ref().is_empty() {
        fonts.font_data.insert("text".into(), text_data);
        text.push("text".to_owned());
    }
    fonts.font_data.insert("mono".into(), mono_data);
    text.push("mono".to_owned());
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["mono".to_owned()]);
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
    fonts.families.insert(FontFamily::Proportional, text);
    fonts
        .families
        .insert(FontFamily::Name(STRONG.into()), strong);
    ctx.set_fonts(fonts);
}
