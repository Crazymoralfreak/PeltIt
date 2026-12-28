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
    let paths = Paths::portable_in(dir.path());
    let saver = saver::Saver::new(&paths, || {});
    for scale in [75, 100, 150] {
        saver.settings(Settings {
            ui_scale: scale,
            ..Settings::default()
        });
    }
    drop(saver);
    assert_eq!(
        peltit_settings::load(&paths.settings_file()).0.ui_scale,
        150
    );
}

/// Every step of the tour finds what it shows, dims the rest, and passes by
/// the real action, in both languages and at the smallest window.
#[test]
fn the_tour_is_passed_by_doing_what_it_says() {
    for (language, names) in [
        (
            "en",
            [
                "Settings",
                "Dark",
                "Asset",
                "UV unwrapping",
                "Help",
                "Layout",
            ],
        ),
        (
            "ru",
            [
                "Настройки",
                "Тёмная",
                "Ассет",
                "Развёртка",
                "Справка",
                "Раскладка",
            ],
        ),
    ] {
        let mut w = window([960.0, 600.0], settings(language, "light"));
        w.state_mut().start_tour();
        w.run();
        let tab = egui::accesskit::Role::Tab;
        for step in 0..5 {
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            // The place is of the last pass; ask in the same way the
            // overlay does would need a frame, so only its presence counts.
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(rect.is_positive(), "{target:?}");
            match step {
                1 => w.get_by_label(names[1]).click(),
                3 => {
                    w.get_by_label(names[5]).click();
                    w.run();
                    w.get_by_label(names[3]).click();
                }
                s => w.get_by_role_and_label(tab, names[s]).click(),
            }
            w.run();
        }
        assert!(w.state().tour.is_none());
        assert!(w.state().settings.tours["window"].passed);
        assert_eq!(w.state().page, Page::Help);
    }
}

/// What is dimmed does not answer; a paused tour goes on from its step.
#[test]
fn a_tour_holds_the_rest_back_and_can_be_paused() {
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.state_mut().start_tour();
    w.run();
    w.get_by_role_and_label(egui::accesskit::Role::Tab, "About")
        .click();
    w.run();
    assert_eq!(w.state().page, Page::Asset);
    w.get_by_label("Skip step").click();
    w.run();
    assert_eq!(w.state().tour.as_ref().unwrap().step, 1);
    w.key_press(egui::Key::Escape);
    w.run();
    assert!(w.state().tour.is_none());
    w.state_mut().start_tour();
    w.run();
    assert_eq!(w.state().tour.as_ref().unwrap().step, 1);
}

#[test]
fn f1_opens_the_article_of_the_page() {
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.key_press(egui::Key::F1);
    w.run();
    assert_eq!(w.state().page, Page::Help);
    assert_eq!(w.state().help_article, "panels");
}

/// From the button to the archive on the disk: the user's words are in it.
#[test]
fn a_report_is_saved_as_an_archive() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::portable_in(dir.path());
    let mut app = PeltItApp::new(None, settings("en", "light"), None);
    let ctx = egui::Context::default();
    app.paths = Some(paths.clone());
    app.begin(&ctx);
    app.first_run = false;
    app.open_report();
    let report = app.report.take().unwrap();
    let file = paths.reports_dir().join("r.zip");
    app.saver
        .as_ref()
        .unwrap()
        .report(file.clone(), report.archive(&app.redactor));
    drop(app);
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("report.md").unwrap(), &mut text).unwrap();
    assert!(text.contains(env!("CARGO_PKG_VERSION")));
    let journal = std::fs::read_to_string(paths.journal_file()).unwrap();
    assert!(journal.contains("info PeltIt"), "{journal}");
}

/// Every answer of the update check has a dialog that can be closed.
#[test]
fn update_answers_are_shown() {
    use updates::State;
    let offer = peltit_update::Offer {
        version: "9.9.9".into(),
        notes: "Notes of the release.".into(),
        url: String::new(),
        signature: String::new(),
    };
    for (state, button) in [
        (State::UpToDate, "You have the latest version."),
        (State::Offer(offer), "PeltIt 9.9.9 is available"),
    ] {
        let mut w = window([1280.0, 800.0], settings("en", "light"));
        w.state_mut().updater.state = state;
        w.run();
        w.get_by_label(button);
        w.key_press(egui::Key::Escape);
        w.run();
        assert_eq!(w.state().updater.state, State::Idle);
    }
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.state_mut().updater.state = State::Offer(peltit_update::Offer {
        version: "9.9.9".into(),
        notes: String::new(),
        url: String::new(),
        signature: String::new(),
    });
    w.run();
    w.get_by_label("Skip this version").click();
    w.run();
    let skipped = w.state().settings.updates.skipped_version.clone();
    assert_eq!(skipped.as_deref(), Some("9.9.9"));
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
        ("journal-light", Page::Journal, "ru", "light"),
        ("report-dark", Page::Journal, "ru", "dark"),
        ("help-light", Page::Help, "ru", "light"),
        ("tour-dark", Page::Asset, "ru", "dark"),
        ("tour-themes-light", Page::Settings, "en", "light"),
        ("tour-layout-dark", Page::Asset, "ru", "dark"),
        ("tour-offer-light", Page::Asset, "ru", "light"),
        ("update-dark", Page::Settings, "ru", "dark"),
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
        {
            let app = w.state_mut();
            app.graphics = Some("Example graphics (Vulkan)".into());
            let ctx = egui::Context::default();
            app.begin(&ctx);
            app.note(journal::Event::FellBack);
            app.note(journal::Event::WriteFailed {
                reason: "disk full".into(),
            });
            let step = match name {
                "tour-dark" => Some(0),
                "tour-themes-light" => Some(1),
                "tour-layout-dark" => Some(3),
                _ => None,
            };
            if let Some(step) = step {
                let tours = &mut app.settings.tours;
                tours.entry("window".into()).or_default().step = step;
                app.start_tour();
            }
            app.first_run = name == "tour-offer-light";
            match name {
                "report-dark" => app.open_report(),
                "journal-light" => app.say(journal::Level::Info, app.tr.tr("report-saved")),
                "update-dark" => {
                    app.updater.state = updates::State::Offer(peltit_update::Offer {
                        version: "1.0.1".into(),
                        notes: "- Запекание быстрее.\n- Исправлены швы.".into(),
                        url: String::new(),
                        signature: String::new(),
                    });
                }
                _ => {}
            }
        }
        w.run();
        w.render()
            .unwrap()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    }
}
