// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::unwrap_used)]

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use super::*;

/// The whole window without a real one. Nothing is read from or written to
/// the settings of the computer the tests run on.
fn window(size: [f32; 2], settings: Settings) -> Harness<'static, PeltItApp> {
    let app = PeltItApp::new(None, settings, None);
    let mut harness = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, app: &mut PeltItApp| app.draw(ui), app);
    harness.run();
    harness
}

fn settings(language: &str, theme: &str) -> Settings {
    Settings {
        language: language.into(),
        theme: theme.into(),
        ..Settings::default()
    }
}

#[test]
fn navigation_opens_every_page() {
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.get_by_label("No model yet");
    for (label, page) in [
        ("Settings", Page::Settings),
        ("About", Page::About),
        ("Asset", Page::Asset),
    ] {
        w.get_by_role_and_label(egui::accesskit::Role::Tab, label)
            .click();
        w.run();
        assert_eq!(w.state().page, page);
    }
}

#[test]
fn language_theme_and_scale_change_at_once() {
    let mut w = window([1280.0, 1000.0], settings("en", "light"));
    w.state_mut().page = Page::Settings;
    w.run();
    w.get_by_label("Русский").click();
    w.run();
    w.get_by_label("Размер и отрисовка");
    w.get_by_label("Тёмная").click();
    w.run();
    assert_eq!(w.state().settings.theme, "dark");
    assert!(controls_palette(&w).dark);
    w.get_by_label("125%").click();
    w.run();
    assert!((w.ctx.zoom_factor() - 1.25).abs() < 0.001);
}

fn controls_palette(w: &Harness<'_, PeltItApp>) -> Palette {
    w.state().palette(&w.ctx)
}

/// The keyboard alone is enough to get to another page.
#[test]
fn the_keyboard_opens_a_page() {
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.get_by_role_and_label(egui::accesskit::Role::Tab, "About")
        .focus();
    w.run();
    w.key_press(egui::Key::Enter);
    w.run();
    assert_eq!(w.state().page, Page::About);
}

#[cfg(debug_assertions)]
#[test]
fn escape_closes_a_dialog() {
    let mut w = window([1280.0, 900.0], settings("en", "dark"));
    w.state_mut().page = Page::Gallery;
    w.state_mut().gallery.dialog = true;
    w.run();
    w.get_by_label("Delete this layer?");
    w.key_press(egui::Key::Escape);
    w.run();
    assert!(!w.state().gallery.dialog);
}

/// A window left alone draws nothing.
#[test]
fn a_quiet_window_asks_for_no_frames() {
    let mut w = window([1280.0, 800.0], settings("ru", "dark"));
    // `run` panics if the window never comes to rest.
    w.run();
    assert!(!w.ctx.has_requested_repaint());
}

#[test]
fn changed_settings_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    let saver = saver::Saver::new(file.clone());
    for scale in [75, 100, 150] {
        saver.save(Settings {
            ui_scale: scale,
            ..Settings::default()
        });
    }
    drop(saver);
    assert_eq!(peltit_settings::load(&file).0.ui_scale, 150);
}

/// Pictures of the pages, to look at: needs a graphics adapter.
/// `cargo test -p peltit-app -- --ignored pictures`, then see
/// `target/pictures`.
#[test]
#[ignore = "draws pictures for a person to look at"]
fn pictures() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&dir).unwrap();
    let shots = [
        ("asset-dark", Page::Asset, "ru", "dark"),
        ("settings-dark", Page::Settings, "ru", "dark"),
        ("settings-light", Page::Settings, "en", "light"),
        ("about-light", Page::About, "ru", "light"),
        #[cfg(debug_assertions)]
        ("gallery-dark", Page::Gallery, "ru", "dark"),
        #[cfg(debug_assertions)]
        ("gallery-light", Page::Gallery, "en", "light"),
    ];
    for (name, page, language, theme) in shots {
        let mut w = window([1440.0, 900.0], settings(language, theme));
        w.state_mut().page = page;
        #[cfg(debug_assertions)]
        {
            w.state_mut().gallery.dialog = name == "gallery-dark";
        }
        w.run();
        w.render()
            .unwrap()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    }
}
