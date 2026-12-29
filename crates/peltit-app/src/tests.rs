// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::unwrap_used)]

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use std::sync::Arc;

use peltit_project::Slot;

use super::*;

mod assistant;
mod describing;
mod export;
mod linking;
mod materials;
mod networks;
mod painting;
mod showing;

/// The whole window without a real one. Nothing is read from or written to
/// the settings of the computer the tests run on.
fn window(size: [f32; 2], settings: Settings) -> Harness<'static, PeltItApp> {
    let app = PeltItApp::new(None, settings, None);
    let mut harness = Harness::builder()
        .with_size(size)
        // A panel that glides to the target of a tour takes some frames.
        .with_max_steps(20)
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
        w.state_mut().start_tour(tour::Course::Window);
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
    w.state_mut().start_tour(tour::Course::Window);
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
    w.state_mut().start_tour(tour::Course::Window);
    w.run();
    assert_eq!(w.state().tour.as_ref().unwrap().step, 1);
}

#[test]
fn f1_opens_the_article_of_the_page() {
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    w.key_press(egui::Key::F1);
    w.run();
    assert_eq!(w.state().page, Page::Help);
    assert_eq!(w.state().help_article, "models");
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

/// A file of the test models, copied under another name.
fn model_file(dir: &std::path::Path, from: &str, name: &str) -> std::path::PathBuf {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../peltit-mesh/tests/data");
    let to = dir.join(name);
    std::fs::copy(data.join(from), &to).unwrap();
    to
}

/// Lets the threads finish. A spinner turns meanwhile, so `run` cannot wait.
fn wait(w: &mut Harness<'_, PeltItApp>) {
    let start = std::time::Instant::now();
    w.step();
    while !w.state().asset.jobs.is_empty()
        || w.state().asset.uv.progress().is_some()
        || w.state().asset.bake.progress().is_some()
        || w.state().asset.bake.writing
        || w.state().runs.busy()
    {
        assert!(start.elapsed().as_secs() < 60, "a job does not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
        w.step();
    }
    w.run();
}

fn open(w: &mut Harness<'_, PeltItApp>, files: Vec<std::path::PathBuf>) {
    let ctx = w.ctx.clone();
    w.state_mut().open_models(&ctx, files, None);
    wait(w);
}

#[test]
fn a_pair_finds_its_places_and_can_be_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    let high = model_file(dir.path(), "model.stl", "crate_high.stl");
    let low = model_file(dir.path(), "model.glb", "crate_low.glb");
    open(&mut w, vec![high, low]);
    let asset = &w.state().asset;
    assert!(asset.model(Slot::High).is_some() && asset.model(Slot::Low).is_some());
    assert!(asset.model(Slot::Cage).is_none());

    w.state_mut().asset.show(Slot::High);
    w.run();
    let before = w.state().asset.model(Slot::High).unwrap().number;
    w.get_by_label("Repair").click();
    wait(&mut w);
    assert!(w.state().asset.proposal.is_some());
    // Nothing is changed before the yes.
    assert_eq!(w.state().asset.model(Slot::High).unwrap().number, before);
    w.get_by_label("Discard").click();
    w.run();
    assert!(w.state().asset.proposal.is_none());
    w.get_by_label("Repair").click();
    wait(&mut w);
    w.get_by_label("Apply").click();
    w.run();
    let after = w.state().asset.model(Slot::High).unwrap();
    assert_ne!(after.number, before);
}

#[test]
fn a_bad_file_is_named_and_leaves_no_job() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.glb");
    std::fs::write(&bad, b"glTF nothing").unwrap();
    let mut w = window([1280.0, 800.0], settings("en", "light"));
    open(&mut w, vec![bad, dir.path().join("gone.obj")]);
    assert_eq!(w.state().toasts.len(), 2);
    assert!(w.state().asset.visible().is_none());
    w.get_by_label("No model yet");
}

#[test]
fn a_unit_changes_the_size_of_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window([1440.0, 1000.0], settings("en", "light"));
    open(&mut w, vec![model_file(dir.path(), "model.obj", "a.obj")]);
    let size = |w: &Harness<'_, PeltItApp>| w.state().asset.visible().unwrap().surface.sphere().1;
    let metres = size(&w);
    w.get_by_label("cm").click();
    w.step();
    wait(&mut w);
    assert!((size(&w) * 100.0 / metres - 1.0).abs() < 1e-3);
}

/// The import tour is passed by its real actions, in both languages and at
/// the smallest window, and gives back what the user had.
#[test]
fn the_import_tour_leaves_the_project_alone() {
    for (language, names) in [
        ("en", ["Plain", "Facing", "Repair", "Apply"]),
        ("ru", ["Обычный", "Стороны граней", "Починить", "Применить"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut w = window([960.0, 600.0], settings(language, "light"));
        open(
            &mut w,
            vec![model_file(dir.path(), "model.obj", "mine.obj")],
        );
        let mine = w.state().asset.history.now().clone();
        w.state_mut().start_tour(tour::Course::Import);
        w.run();
        for step in 0..6 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(
                w.ctx.content_rect().contains_rect(rect),
                "{target:?} {rect}"
            );
            match step {
                0 => {
                    w.get_by_label(names[0]).click();
                    w.run();
                    w.get_by_label(names[1]).click();
                }
                1 => {
                    let name = if language == "en" {
                        "Faces turned"
                    } else {
                        "Вывернутые"
                    };
                    w.get_by_label_contains(name).click();
                }
                2 => {
                    w.get_by_label(names[2]).click();
                    w.step();
                    wait(&mut w);
                }
                3 => w.get_by_label(names[3]).click(),
                5 => {
                    let finish = if language == "en" {
                        "Finish"
                    } else {
                        "Завершить"
                    };
                    w.get_by_label(finish).click();
                }
                _ => {
                    let name = if language == "en" {
                        "Undo ("
                    } else {
                        "Отменить ("
                    };
                    w.get_by_label_contains(name).click();
                }
            }
            w.run();
        }
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["import"].passed);
        assert_eq!(w.state().asset.history.now(), &mine);
        assert!(w.state().asset.visible().is_some());
    }
}

/// The tour of the UV by its real actions.
#[test]
fn the_uv_tour_leaves_the_project_alone() {
    for (language, names) in [
        (
            "en",
            [
                "Unwrap",
                "Seams: show and edit",
                "Stretch map",
                "Turn by 90°",
            ],
        ),
        (
            "ru",
            [
                "Развернуть",
                "Швы: показать и править",
                "Карта растяжений",
                "Повернуть на 90°",
            ],
        ),
    ] {
        let mut w = window([960.0, 600.0], settings(language, "light"));
        w.state_mut().start_tour(tour::Course::Uv);
        w.run();
        for step in 0..5 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(
                w.ctx.content_rect().contains_rect(rect),
                "{target:?} {rect}"
            );
            if step == 3 {
                let at = island_at(&w, 0);
                click(&mut w, at);
            } else {
                // The same button may be in two panels; the tour lights one.
                click(&mut w, rect.center());
                let name = names[if step == 4 { 3 } else { step }];
                assert!(
                    step == 0 || w.query_all_by_label(name).count() > 0,
                    "{name}"
                );
            }
            wait(&mut w);
        }
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["uv"].passed);
        assert!(w.state().asset.history.now().is_empty());
    }
}

fn click(w: &mut Harness<'_, PeltItApp>, at: egui::Pos2) {
    w.hover_at(at);
    w.step();
    for pressed in [true, false] {
        w.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        w.step();
    }
}

/// Where the middle of a triangle of island `i` is on the screen.
fn island_at(w: &Harness<'_, PeltItApp>, i: usize) -> egui::Pos2 {
    let asset = &w.state().asset;
    let island = &asset.uv.done.as_ref().unwrap().layout.islands[i];
    let [a, b, c] = island.corner_uv(island.corners.len() / 2);
    let map = tour::last_place(&w.ctx, tour::Target::UvMap).unwrap();
    asset.uv.view.to_screen(map, (a + b + c) / 3.0)
}

/// From the button to the file: unwrapped, moved with the mouse, undone,
/// saved, and written with the UV that is seen.
#[test]
fn a_model_is_unwrapped_edited_and_exported() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    open(
        &mut w,
        vec![model_file(dir.path(), "model.glb", "crate_low.glb")],
    );
    let raw = w.state().asset.visible().unwrap().scene.clone();
    let start = w.get_all_by_label("Unwrap").next().unwrap();
    start.click();
    w.step();
    wait(&mut w);
    let done = w.state().asset.unwrapped().unwrap().clone();
    assert!(done.layout.over.iter().all(|o| !o) && done.layout.used > 0.2);
    let shown = w.state().asset.visible().unwrap();
    assert!(Arc::ptr_eq(&shown.scene, &done.model.scene));

    // Dragged with the mouse, an island goes along with the pointer.
    let from = island_at(&w, 0);
    let before = done.layout.islands[0].uv[0];
    let to = from + egui::vec2(24.0, 12.0);
    w.hover_at(from);
    w.step();
    w.drag_at(from);
    w.step();
    w.hover_at(from + egui::vec2(12.0, 6.0));
    w.step();
    w.hover_at(to);
    w.step();
    assert!(w.state().asset.uv.view.preview.is_some());
    w.drop_at(to);
    w.step();
    wait(&mut w);
    assert!(w.state().asset.uv.view.preview.is_none());
    let moved = w.state().asset.unwrapped().unwrap().clone();
    let by = moved.layout.islands[0].uv[0] - before;
    let zoom = (island_at(&w, 0) - from).x / by.x;
    assert!(
        (by.x * zoom - 24.0).abs() < 1.5 && by.x > 0.0 && by.y > 0.0,
        "{by}"
    );

    // Undo brings the old place back, redo the new one.
    w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    w.step();
    wait(&mut w);
    let undone = w.state().asset.unwrapped().unwrap().clone();
    assert_eq!(undone.layout.islands[0].uv, done.layout.islands[0].uv);
    w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    w.step();
    wait(&mut w);

    // The file has the same triangles and the UV of the map.
    let ctx = w.ctx.clone();
    let file = dir.path().join("out.glb");
    w.state_mut().write_mesh(&ctx, Some(file.clone()));
    until(&mut w, |a| !a.toasts.is_empty());
    let read = peltit_mesh::load(&file, None, &|| false).unwrap();
    let now = &w.state().asset.unwrapped().unwrap().model.scene;
    for ((a, b), old) in read.parts.iter().zip(&now.parts).zip(&raw.parts) {
        assert_eq!(a.uvs, b.uvs);
        assert_ne!(b.uvs, old.uvs);
        assert_eq!(a.triangles.len(), old.triangles.len());
    }
    // The model of the project itself is never written over.
    let own = dir.path().join("crate_low.glb");
    let bytes = std::fs::read(&own).unwrap();
    w.state_mut().write_mesh(&ctx, Some(own.clone()));
    w.run();
    assert!(w.state().toasts.iter().any(|t| t.is_error()));
    assert_eq!(std::fs::read(&own).unwrap(), bytes);

    // Saved and opened again, the layout is the same.
    let project = dir.path().join("p.peltit");
    w.state_mut().save_as(Some(project.clone()));
    until(&mut w, |a| a.asset.history.is_saved());
    let islands = w.state().asset.unwrapped().unwrap().layout.islands.clone();
    w.state_mut().open_files(&ctx, vec![project]);
    let old = w.state().asset.model(Slot::Low).unwrap().number;
    until(&mut w, |a| {
        let new = a.asset.model(Slot::Low).is_some_and(|m| m.number != old);
        new && a.asset.unwrapped().is_some()
    });
    let again = &w.state().asset.unwrapped().unwrap().layout.islands;
    assert_eq!(again.len(), islands.len());
    assert!(again.iter().zip(islands.iter()).all(|(a, b)| a.uv == b.uv));
}

/// A click on an edge of the model makes a seam, another takes it away.
#[test]
fn seams_are_cut_on_the_model() {
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    w.state_mut().asset = sample::unwrapped(None, 2);
    w.run();
    let seams = |w: &Harness<'_, PeltItApp>| -> usize {
        w.state().asset.uv.edges.iter().map(Vec::len).sum()
    };
    let before = seams(&w);
    // Somewhere under the tools of the 3D view is the ball.
    let tools = tour::last_place(&w.ctx, tour::Target::Seams).unwrap();
    let mut at = tools.center();
    while w.state().asset.uv.hover.is_none() {
        at += egui::vec2(-1.0, 12.0);
        assert!(at.y < 880.0, "the ball is not found");
        w.hover_at(at);
        w.step();
    }
    at.y += 30.0;
    w.hover_at(at);
    w.step();
    let (_, part, edge) = w.state().asset.uv.hover.unwrap();
    let was = w.state().asset.uv.edges[part].contains(&edge);
    click(&mut w, at);
    wait(&mut w);
    let asset = &w.state().asset;
    assert!(matches!(
        asset.history.now().uv().unwrap().cut,
        peltit_uv::Cut::Seams { .. }
    ));
    assert_eq!(asset.uv.edges[part].contains(&edge), !was);
    assert_eq!(seams(&w).abs_diff(before), 1);
    // Long after, so it is not a double click.
    for _ in 0..60 {
        w.step();
    }
    click(&mut w, at);
    wait(&mut w);
    assert_eq!(seams(&w), before);
}

/// Several files share one map; the seams of one model are not used for
/// another.
#[test]
fn an_atlas_holds_the_models_of_several_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let first = model_file(dir.path(), "model.glb", "a_low.glb");
    let second = model_file(dir.path(), "model.obj", "b.obj");
    open(&mut w, vec![first]);
    let alone = w.state().asset.visible().unwrap().scene.triangles();
    w.state_mut().asset.start_uv(peltit_uv::Cut::default());
    w.step();
    wait(&mut w);
    w.state_mut()
        .asset
        .move_islands(&[0], unwrap::Delta::shift(glam::Vec2::X));
    w.step();
    wait(&mut w);
    let ctx = w.ctx.clone();
    w.state_mut().asset.share(&ctx, vec![second]);
    w.step();
    wait(&mut w);
    let done = w.state().asset.unwrapped().unwrap();
    assert_eq!(done.model.scene.triangles(), 2 * alone);
    assert!(done.layout.lost && done.layout.over.iter().all(|o| !o));
    w.get_by_label("b.obj");
    // The next change starts from what is seen.
    w.state_mut().asset.change_uv(|s| s.padding = 8);
    w.step();
    wait(&mut w);
    assert!(!w.state().asset.unwrapped().unwrap().layout.lost);
    w.get_by_label("Remove b.obj").click();
    w.step();
    wait(&mut w);
    assert_eq!(w.state().asset.visible().unwrap().scene.triangles(), alone);
}

/// Settings that a test does not wait long for.
fn small_maps(w: &mut Harness<'_, PeltItApp>) {
    let how = peltit_bake::Settings {
        size: 256,
        samples: 1,
        padding: 4,
        rays: 16,
        cpu: true,
        ..Default::default()
    };
    w.state_mut()
        .asset
        .history
        .change(|p| p.set_bake(Some(how)));
    assert!(w.state().asset.history.now().bake().is_some());
}

/// Two actions make the maps: the files, and one button.
#[test]
fn a_dropped_pair_is_baked_by_one_button() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let mut files = vec![
        model_file(dir.path(), "model.stl", "crate_high.stl"),
        model_file(dir.path(), "model.stl", "crate_low.stl"),
    ];
    let project = dir.path().join("crate.peltit");
    open(&mut w, files.clone());
    assert!(w.state().asset.model(Slot::Low).is_some());
    small_maps(&mut w);
    w.run();
    w.get_all_by_label("Bake").next().unwrap().click();
    w.step();
    assert!(w.state().asset.bake.progress().is_some());
    wait(&mut w);
    let asset = &w.state().asset;
    // STL has no UV, so it was unwrapped first.
    assert!(asset.unwrapped().is_some());
    let done = asset.fitting().unwrap().clone();
    let total = done.baked(0).unwrap().report.total();
    assert!(!done.draft && total.good() > 0.99, "{total:?}");
    assert_eq!(asset.view.shading, peltit_render::Shading::Skin);
    assert!(!asset.bake_is_stale());

    // The maps are written; the second time the window asks.
    let out = dir.path().join("maps");
    std::fs::create_dir(&out).unwrap();
    let ctx = w.ctx.clone();
    w.state_mut().write_maps(&ctx, out.clone(), false);
    wait(&mut w);
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["crate_AO.png", "crate_Curvature.png", "crate_Normal.png"]
    );
    let image = peltit_texture::Image::read(&out.join("crate_Normal.png")).unwrap();
    assert_eq!((image.width, image.channels), (256, 3));
    w.state_mut().write_maps(&ctx, out.clone(), false);
    w.run();
    assert!(!w.state().asset.bake.writing);
    std::fs::write(out.join("crate_AO.png"), "old").unwrap();
    w.get_by_label("Cancel").click();
    w.run();
    assert_eq!(std::fs::read(out.join("crate_AO.png")).unwrap(), b"old");
    w.state_mut().write_maps(&ctx, out.clone(), false);
    w.run();
    w.get_by_label("Replace").click();
    w.step();
    wait(&mut w);
    assert!(std::fs::read(out.join("crate_AO.png")).unwrap().len() > 100);

    // A change makes the maps old, undo makes them right again.
    w.state_mut().asset.change_bake(|s| s.rays = 32);
    assert!(w.state().asset.bake_is_stale());
    w.state_mut().asset.undo(&ctx);
    assert!(!w.state().asset.bake_is_stale());

    // The project keeps how the maps are made.
    w.state_mut().save_as(Some(project.clone()));
    until(&mut w, |a| a.asset.history.is_saved());
    let how = w.state().asset.history.now().bake().cloned();
    files.push(project);
    let old = w.state().asset.model(Slot::Low).unwrap().number;
    w.state_mut().open_files(&ctx, files.split_off(2));
    until(&mut w, |a| {
        a.asset.model(Slot::Low).is_some_and(|m| m.number != old)
    });
    wait(&mut w);
    assert_eq!(w.state().asset.history.now().bake().cloned(), how);
    assert!(w.state().asset.bake.done.is_none());
}

#[test]
fn a_stopped_bake_leaves_the_old_maps() {
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    w.state_mut().asset = sample::baked(None, 1);
    w.run();
    let stamp = w.state().asset.fitting().unwrap().stamp;
    w.state_mut().asset.change_bake(|s| s.size = 4096);
    w.state_mut().asset.start_bake(false);
    w.step();
    w.step();
    w.get_by_label("Stop").click();
    w.step();
    assert!(w.state().asset.bake.progress().is_none());
    // Its answer comes later and changes nothing.
    std::thread::sleep(std::time::Duration::from_millis(300));
    w.run();
    let bake = &w.state().asset.bake;
    assert_eq!(bake.done.as_ref().unwrap().stamp, stamp);
    assert!(bake.trouble.is_none());
}

/// A Low-Poly out of the High-Poly, with levels that use its maps.
#[test]
fn a_low_poly_and_its_levels_come_from_the_high_poly() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let high = dir.path().join("ball_high.glb");
    let model = sample::baked(None, 0);
    peltit_mesh::write::save(&high, &model.model(Slot::High).unwrap().scene).unwrap();
    open(&mut w, vec![high]);
    let whole = w.state().asset.model(Slot::High).unwrap().scene.triangles();
    w.get_by_label("Make from the High-Poly").click();
    w.step();
    wait(&mut w);
    let count = |w: &Harness<'_, PeltItApp>| {
        let low = w.state().asset.model(Slot::Low).unwrap();
        low.scene.triangles()
    };
    let first = count(&w);
    assert!(first * 10 < whole && first > 100, "{first} of {whole}");
    let ctx = w.ctx.clone();
    w.state_mut().asset.make_low(&ctx, 1000);
    w.step();
    wait(&mut w);
    assert!(count(&w).abs_diff(1000) < 60, "{}", count(&w));

    small_maps(&mut w);
    let levels = peltit_project::Levels {
        shares: vec![0.5, 0.2],
        bake: true,
    };
    let asset = &mut w.state_mut().asset;
    asset.history.change(|p| p.set_levels(Some(levels)));
    asset.start_bake(false);
    w.step();
    wait(&mut w);
    let done = w.state().asset.fitting().unwrap().clone();
    let sizes: Vec<usize> = done.levels.iter().map(|l| l.scene.triangles()).collect();
    assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2], "{sizes:?}");
    assert!(done.levels.iter().all(|l| l.baked.is_some()));
    let out = bake::files(&done, dir.path(), "ball");
    // Three maps and a mesh for each level.
    assert_eq!(out.len(), 3 * 4);
    bake::write(&done, &out).unwrap();
    assert!(dir.path().join("ball_LOD2.glb").is_file());
    assert!(dir.path().join("ball_LOD2_Normal.png").is_file());
}

/// One High-Poly, two files; one of them is no model.
#[test]
fn a_batch_goes_on_after_a_bad_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    // The settings belong to the Low-Poly of the project.
    let pair = ["crate_high.glb", "crate_low.glb"];
    let pair = pair.map(|name| model_file(dir.path(), "model.glb", name));
    open(&mut w, pair.to_vec());
    small_maps(&mut w);
    let bad = dir.path().join("bad.obj");
    std::fs::write(&bad, "f 1 2 3").unwrap();
    let files = vec![
        bad,
        model_file(dir.path(), "model.glb", "one_low.glb"),
        model_file(dir.path(), "model.stl", "two_low.stl"),
    ];
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let ctx = w.ctx.clone();
    let app = w.state_mut();
    app.page = Page::Batch;
    app.batch_picked(&ctx, files, asset::Ask::BatchFiles);
    app.batch_picked(&ctx, vec![out.clone()], asset::Ask::BatchFolder);
    until(&mut w, |a| a.batch.items.len() == 3);
    w.get_by_label("Run").click();
    w.step();
    wait(&mut w);
    let states: Vec<_> = w.state().batch.items.iter().map(|i| &i.state).collect();
    assert!(
        matches!(
            states[..],
            [
                batch::State::Failed(_),
                batch::State::Done(_),
                batch::State::Done(_)
            ]
        ),
        "{states:?}"
    );
    let image = peltit_texture::Image::read(&out.join("one_Normal.png")).unwrap();
    assert_eq!(image.width, 256);
    assert!(out.join("one_Normal.png").is_file() && out.join("two_Normal.png").is_file());
}

/// The tour of baking by its real actions.
#[test]
fn the_baking_tour_leaves_the_project_alone() {
    for language in ["en", "ru"] {
        let mut w = window([960.0, 600.0], settings(language, "light"));
        w.state_mut().start_tour(tour::Course::Bake);
        let how = w.state().asset.history.now().bake().cloned().unwrap();
        // Not every computer that runs the tests has a graphics card.
        w.state_mut().asset.history.change(|p| {
            p.set_bake(Some(peltit_bake::Settings {
                size: 512,
                cpu: true,
                ..how
            }));
        });
        w.run();
        let missed = |w: &Harness<'_, PeltItApp>| {
            let done = w.state().asset.fitting().unwrap();
            done.baked(0).unwrap().report.total().missed
        };
        let mut left = Vec::new();
        for step in 0..7 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(
                w.ctx.content_rect().contains_rect(rect),
                "{target:?} {rect}"
            );
            if step == 4 {
                paint_horn(&mut w, rect);
            } else {
                click(&mut w, rect.center());
            }
            wait(&mut w);
            if [0, 2, 4].contains(&step) {
                left.push(missed(&w));
            }
        }
        assert!(left[0] > left[1] && left[1] > left[2], "{left:?}");
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["bake"].passed);
        assert!(w.state().asset.history.now().is_empty());
    }
}

/// Holds the brush on the horn of the ball of the tour.
fn paint_horn(w: &mut Harness<'_, PeltItApp>, view: egui::Rect) {
    let horn = glam::Vec3::new(0.35, 0.35, 0.87).normalize() * 0.5 + glam::Vec3::Y * 0.5;
    let camera = w.state().asset.view.camera;
    let (x, y) = (f64::from(view.width()), f64::from(view.height()));
    let at = camera.project(horn.as_dvec3(), x, y).unwrap();
    let at = view.center() + egui::vec2(at.x as f32, at.y as f32);
    w.hover_at(at);
    w.step();
    w.drag_at(at);
    for _ in 0..60 {
        w.step();
    }
    assert!(w.state().asset.bake.progress().is_none());
    w.drop_at(at);
    w.step();
}

/// How long the window thinks about a frame with 100,000 triangles on the
/// map: `cargo test --release -p peltit-app -- --ignored --nocapture uv_frames`.
#[test]
#[ignore = "measures; needs a release build"]
fn uv_frames() {
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    w.state_mut().asset = sample::large(158);
    w.run();
    let start = std::time::Instant::now();
    w.state_mut().asset.start_uv(peltit_uv::Cut::default());
    until(&mut w, |a| a.asset.unwrapped().is_some());
    let asset = &w.state().asset;
    println!(
        "{} triangles, all of the work {:?}",
        asset.visible().unwrap().scene.triangles(),
        start.elapsed()
    );
    let map = tour::last_place(&w.ctx, tour::Target::UvMap).unwrap();
    let from = island_at(&w, 0);
    for what in ["hover", "heat", "drag"] {
        w.state_mut().asset.uv.view.heat = what == "heat";
        if what == "drag" {
            w.hover_at(from);
            w.step();
            w.drag_at(from);
            w.step();
        }
        let mut times = Vec::new();
        for i in 0..120 {
            let t = i as f32 / 120.0;
            let at = map.center() + egui::vec2(150.0 * (t * 9.0).cos(), 150.0 * (t * 9.0).sin());
            w.hover_at(at);
            let start = std::time::Instant::now();
            w.step();
            let shapes = w.output().shapes.clone();
            let _ = w.ctx.tessellate(shapes, 1.0);
            times.push(start.elapsed().as_secs_f32() * 1000.0);
        }
        times.sort_by(f32::total_cmp);
        println!(
            "{what}: median {:.1} ms, 99% {:.1} ms",
            times[60], times[118]
        );
    }
}

#[test]
fn a_cancelled_unwrap_is_told_and_can_be_tried_again() {
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    w.state_mut().asset = sample::unwrapped(None, 0);
    w.state_mut().asset.start_uv(peltit_uv::Cut::default());
    let ctx = w.ctx.clone();
    w.state_mut().asset.tend_uv(&ctx);
    w.state_mut().asset.cancel_uv();
    w.run();
    let retry = w.get_all_by_label("Try again").next().unwrap();
    retry.click();
    w.step();
    wait(&mut w);
    assert!(w.state().asset.unwrapped().is_some());
}

/// A window whose files go to `dir`.
fn window_in(dir: &std::path::Path) -> Harness<'static, PeltItApp> {
    let mut app = PeltItApp::new(None, settings("en", "light"), None);
    app.paths = Some(Paths::portable_in(dir));
    app.settings
        .tours
        .insert("window".into(), Default::default());
    app.settings.updates.check = false;
    let mut harness = Harness::builder()
        .with_size([1440.0, 900.0])
        .build_ui_state(|ui, app: &mut PeltItApp| app.draw(ui), app);
    let ctx = harness.ctx.clone();
    harness.state_mut().begin(&ctx);
    harness.run();
    harness
}

fn until(w: &mut Harness<'_, PeltItApp>, done: impl Fn(&PeltItApp) -> bool) {
    let start = std::time::Instant::now();
    while !done(w.state()) {
        // Only against waiting for ever: the servers of the CI are slow.
        assert!(start.elapsed().as_secs() < 120, "it never happened");
        std::thread::sleep(std::time::Duration::from_millis(5));
        w.step();
    }
}

#[test]
fn a_project_is_saved_undone_and_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let files = vec![
        model_file(dir.path(), "model.fbx", "a_high.fbx"),
        model_file(dir.path(), "model.obj", "a_low.obj"),
    ];
    open(&mut w, files);
    w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    w.run();
    let filled = |a: &PeltItApp| {
        Slot::ALL
            .iter()
            .filter(|s| a.asset.model(**s).is_some())
            .count()
    };
    assert_eq!(filled(w.state()), 1);
    w.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Z,
    );
    w.run();
    // Undone models come back without reading the files again.
    assert_eq!((filled(w.state()), w.state().asset.jobs.len()), (2, 0));

    let file = dir.path().join("sword");
    w.state_mut().save_as(Some(file));
    until(&mut w, |a| a.asset.history.is_saved());
    let file = dir.path().join("sword.peltit");
    assert!(file.is_file());
    assert_eq!(w.state().settings.recent, [file.display().to_string()]);

    // Leaving with changes asks; without them it does not.
    let ctx = w.ctx.clone();
    w.state_mut().asset.remove(&ctx, Slot::High);
    w.state_mut()
        .leave_for(&ctx, project::Next::Open(file.clone()));
    w.run();
    w.get_by_label("Save the changes?");
    w.get_by_label("Do not save").click();
    w.step();
    until(&mut w, |a| filled(a) == 2);
    wait(&mut w);
    assert!(w.state().asset.history.is_saved());
    assert_eq!(w.state().asset.file, Some(file));
}

#[test]
fn a_crash_leaves_a_copy_that_can_be_restored() {
    let dir = tempfile::tempdir().unwrap();
    let copies = Paths::portable_in(dir.path()).autosave_dir();
    let model = model_file(dir.path(), "model.obj", "a_low.obj");
    let mut w = window_in(dir.path());
    open(&mut w, vec![model.clone()]);
    let copy = w.state().keeper.copy.as_ref().unwrap().file.clone();
    until(&mut w, |_| copy.is_file());
    // The program still runs: another window must leave its copy alone.
    let other = window_in(dir.path());
    assert!(other.state().keeper.found.is_none());
    drop(other);
    assert!(copy.is_file());
    // An orderly end takes the copy away, a crash does not.
    let left = std::fs::read(&copy).unwrap();
    drop(w);
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
    std::fs::write(copies.join("1-1.peltit"), left).unwrap();
    std::fs::write(copies.join("1-1.lock"), "").unwrap();

    let mut w = window_in(dir.path());
    w.get_by_label("Restore the project?");
    w.get_by_label("Restore").click();
    w.step();
    wait(&mut w);
    let source = w.state().asset.history.now().source(Slot::Low).unwrap();
    assert_eq!(source.path, model);
    assert!(!w.state().asset.history.is_saved());
    until(&mut w, |_| !copies.join("1-1.peltit").exists());
    let copy = w.state().keeper.copy.as_ref().unwrap().file.clone();
    assert!(copy.is_file());
}

#[test]
fn a_lost_model_is_named_and_can_be_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let model = model_file(dir.path(), "model.obj", "a_low.obj");
    open(&mut w, vec![model.clone()]);
    w.state_mut().save_as(Some(dir.path().join("p.peltit")));
    until(&mut w, |a| a.asset.history.is_saved());
    std::fs::rename(&model, dir.path().join("moved.obj")).unwrap();
    let ctx = w.ctx.clone();
    w.state_mut()
        .open_files(&ctx, vec![dir.path().join("p.peltit")]);
    until(&mut w, |a| a.asset.troubles[Slot::Low as usize].is_some());
    // It is asked for once, not in every frame.
    w.run();
    assert_eq!(w.state().toasts.iter().filter(|t| t.is_error()).count(), 1);
    let ctx = w.ctx.clone();
    let moved = dir.path().join("moved.obj");
    w.state_mut()
        .open_models(&ctx, vec![moved], Some(Slot::Low));
    wait(&mut w);
    assert!(w.state().asset.troubles.iter().all(Option::is_none));
    assert!(w.state().asset.visible().is_some());
}

/// `cargo test -p peltit-app -- --ignored view_pictures`, then see
/// `target/pictures`.
#[test]
#[ignore = "draws pictures for a person to look at"]
fn view_pictures() {
    use peltit_render::Shading;
    draw_views(&[
        ("view-dark", "ru", "dark", Shading::Plain),
        ("view-light", "en", "light", Shading::Checker),
        ("view-repair", "ru", "light", Shading::Facing),
        ("view-normals", "en", "dark", Shading::Normals),
        ("view-tour", "ru", "dark", Shading::Plain),
        ("view-marked", "ru", "light", Shading::Plain),
        ("view-unsaved", "en", "light", Shading::Plain),
        ("view-small", "ru", "dark", Shading::Plain),
        ("view-flat", "ru", "light", Shading::Normals),
    ]);
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn uv_view_pictures() {
    use peltit_render::Shading;
    draw_views(&[
        ("uv-light", "ru", "light", Shading::Checker),
        ("uv-dark", "en", "dark", Shading::Plain),
        ("uv-heat", "ru", "dark", Shading::Plain),
        ("uv-udim", "en", "light", Shading::Checker),
        ("uv-tour", "ru", "light", Shading::Plain),
        ("uv-empty", "ru", "dark", Shading::Plain),
    ]);
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn bake_pictures() {
    use peltit_render::Shading;
    draw_views(&[
        ("bake-done", "ru", "dark", Shading::Skin),
        ("bake-light", "en", "light", Shading::Skin),
        ("bake-small", "ru", "light", Shading::Skin),
        ("bake-heat", "ru", "light", Shading::Skin),
        ("bake-brush", "ru", "dark", Shading::Skin),
    ]);
}

/// The other half: each picture bakes, and tests run side by side.
#[test]
#[ignore = "draws pictures for a person to look at"]
fn bake_pictures_more() {
    use peltit_render::Shading;
    draw_views(&[
        ("bake-ao", "en", "dark", Shading::Skin),
        ("bake-levels", "ru", "dark", Shading::Skin),
        ("bake-tour", "ru", "light", Shading::Plain),
    ]);
}

fn draw_views(shots: &[(&str, &str, &str, peltit_render::Shading)]) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for &(name, language, theme, shading) in shots {
        let settings = settings(language, theme);
        let mut w = Harness::builder()
            .with_size(if matches!(name, "view-small" | "bake-small") {
                [960.0, 600.0]
            } else if name == "bake-light" {
                [1440.0, 3000.0]
            } else {
                [1440.0, 900.0]
            })
            .with_max_steps(20)
            .wgpu()
            .build_eframe(|cc| {
                let mut app = PeltItApp::new(None, settings, None);
                app.asset.view.render = cc.wgpu_render_state.clone();
                app
            });
        let files = if matches!(name, "view-repair" | "view-flat") {
            vec![model_file(dir.path(), "model.stl", "crate_high.stl")]
        } else {
            vec![
                model_file(dir.path(), "model.fbx", "crate_high.fbx"),
                model_file(dir.path(), "model.glb", "crate_low.glb"),
            ]
        };
        open(&mut w, files);
        w.state_mut().asset.view.shading = shading;
        w.state_mut().asset.view.wires = name != "view-normals";
        if name == "view-repair" {
            let ctx = w.ctx.clone();
            let app = w.state_mut();
            app.asset.repair(&ctx, peltit_mesh::Repair::default());
            wait(&mut w);
        } else if matches!(name, "view-tour" | "view-small") {
            let app = w.state_mut();
            let step = if name == "view-tour" { 1 } else { 2 };
            app.settings.tours.entry("import".into()).or_default().step = step;
            app.start_tour(tour::Course::Import);
        } else if name == "view-marked" {
            let render = w.state().asset.view.render.clone();
            let app = w.state_mut();
            app.asset = sample::asset(render, 0);
            app.asset.view.marked = Some(peltit_mesh::Fault::Turned);
            app.asset.view.wires = true;
        } else if name == "uv-tour" {
            let app = w.state_mut();
            app.settings.tours.entry("uv".into()).or_default().step = 3;
            app.start_tour(tour::Course::Uv);
        } else if name.starts_with("uv-") && name != "uv-empty" {
            let app = w.state_mut();
            app.layouts.choose(layout::Preset::Uv.id());
            if name != "uv-heat" {
                let render = app.asset.view.render.clone();
                app.asset = sample::unwrapped(render, 1);
                app.asset.view.shading = shading;
            }
            app.asset.show(Slot::Low);
            app.asset.start_uv(peltit_uv::Cut::default());
            app.asset.uv.cutting = name != "uv-udim";
            app.asset.uv.view.heat = name == "uv-heat";
            if name == "uv-udim" {
                app.asset.change_uv(|s| {
                    s.tiles = 3;
                    s.density = Some(4500.0);
                });
            }
            w.step();
            wait(&mut w);
            if name == "uv-dark" {
                let asset = &mut w.state_mut().asset;
                let key = asset.unwrapped().unwrap().layout.islands[1].key();
                asset.uv.view.picked.insert(key);
                asset.uv.view.picked.insert((0, 0));
                asset.move_islands(&[0], unwrap::Delta::shift(glam::Vec2::new(0.1, 0.1)));
                w.step();
                wait(&mut w);
            }
        } else if name.starts_with("bake-") {
            let app = w.state_mut();
            app.layouts.choose(layout::Preset::Baking.id());
            let render = app.asset.view.render.clone();
            let step = match name {
                "bake-heat" => 2,
                "bake-brush" => 4,
                _ => 6,
            };
            app.asset = sample::baked(render, step);
            app.asset.bake.shown = match name {
                "bake-heat" | "bake-brush" => bake::Shown::Heat,
                "bake-ao" => bake::Shown::Map(peltit_bake::Key::Map(peltit_bake::Map::Ao)),
                _ => bake::Shown::Map(peltit_bake::Key::Map(peltit_bake::Map::Normal)),
            };
            if name == "bake-tour" {
                app.settings.tours.entry("bake".into()).or_default().step = 2;
                app.start_tour(tour::Course::Bake);
            }
            if name == "bake-levels" {
                let levels = peltit_project::Levels::default();
                app.asset.history.change(|p| p.set_levels(Some(levels)));
                app.asset.start_bake(false);
                w.step();
                wait(&mut w);
                w.state_mut().asset.bake.level = 3;
                w.state_mut().asset.view.wires = true;
            }
            until(&mut w, |a| a.asset.bake.picture.is_some());
            if name == "bake-light" {
                for title in [
                    "Rays",
                    "AO, curvature and more",
                    "Objects and materials",
                    "Ready textures",
                ] {
                    w.get_all_by_label(title).next().unwrap().click();
                    w.run();
                }
            }
        } else if name == "uv-empty" {
            let app = w.state_mut();
            app.layouts.choose(layout::Preset::Uv.id());
            app.asset.show(Slot::Low);
        } else if name == "view-unsaved" {
            w.state_mut().keeper.question = Some(project::Next::New);
        }
        w.run();
        w.render()
            .unwrap()
            .save(out.join(format!("{name}.png")))
            .unwrap();
    }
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
                app.start_tour(tour::Course::Window);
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

/// The cards of the parameters fit the panel in the smallest window.
#[test]
fn the_parameters_fit_a_small_window() {
    for language in ["en", "ru"] {
        let mut w = window([960.0, 600.0], settings(language, "light"));
        w.state_mut().layouts.choose(layout::Preset::Baking.id());
        w.state_mut().asset = sample::baked(None, 1);
        w.run();
        let right = w.ctx.content_rect().right();
        let wide: Vec<_> = w
            .query_all(egui_kittest::kittest::By::new().predicate(|n| n.raw_bounds().is_some()))
            .filter(|n| n.rect().left() > 780.0 && n.rect().right() > right + 0.5)
            .map(|n| format!("{n:?}"))
            .collect();
        assert!(wide.is_empty(), "{wide:#?}");
    }
}

/// A pair of files, open on the page of the pipeline.
fn with_steps(dir: &std::path::Path) -> Harness<'static, PeltItApp> {
    let mut w = window_in(dir);
    let pair = ["crate_high.glb", "crate_low.glb"];
    let pair = pair.map(|name| model_file(dir, "model.glb", name));
    open(&mut w, pair.to_vec());
    small_maps(&mut w);
    w.get_by_label("Pipeline").click();
    w.run();
    w
}

fn ops(w: &Harness<'_, PeltItApp>) -> Vec<peltit_project::Op> {
    let graph = w.state().asset.history.now();
    graph.nodes().iter().map(|n| n.op.clone()).collect()
}

#[test]
fn steps_are_added_joined_and_run() {
    use peltit_project::Op;
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_steps(dir.path());
    let before = ops(&w).len();
    // A step from the list at the left, one undo back and forth.
    w.get_by_label("Write the maps").click();
    w.run();
    assert_eq!(ops(&w).len(), before + 1);
    w.get_by_label_contains("Undo (").click();
    w.run();
    assert_eq!(ops(&w).len(), before);
    w.get_by_label_contains("Redo (").click();
    w.run();
    // Joined from port to port with the mouse.
    let graph = w.state().asset.history.now();
    let find = |wanted: fn(&Op) -> bool| graph.nodes().iter().find(|n| wanted(&n.op)).unwrap().id;
    let bake = find(|op| matches!(op, Op::Bake { .. }));
    let maps = find(|op| matches!(op, Op::Maps { .. }));
    w.get_by_label("Show all nodes (F)").click();
    w.run();
    let port = |w: &Harness<'_, PeltItApp>, id, right| w.state().pipeline.port(id, right).unwrap();
    let (from, to) = (port(&w, bake, true), port(&w, maps, false));
    w.drag_at(from);
    w.run();
    w.hover_at(to);
    w.run();
    w.drop_at(to);
    w.run();
    let joined = w
        .state()
        .asset
        .history
        .now()
        .node(maps)
        .unwrap()
        .inputs
        .clone();
    assert_eq!(joined, [bake.into()]);
    // The folder, as the dialog of the system would give it.
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let ctx = w.ctx.clone();
    w.state_mut()
        .step_picked(&ctx, vec![out.clone()], asset::Ask::StepFolder(maps));
    w.run();
    w.get_by_label("Run").click();
    w.step();
    wait(&mut w);
    let board = w.state().runs.canvas.as_ref().unwrap();
    assert_eq!(board.outcome, Some(peltit_work::run::Outcome::Done));
    assert!(!board.files().is_empty() && board.files().iter().all(|f| f.is_file()));
    // One of them was changed by somebody: it is not replaced unasked.
    let file = board.files()[0].clone();
    std::fs::write(&file, "mine").unwrap();
    w.get_by_label("Run").click();
    w.step();
    wait(&mut w);
    let board = w.state().runs.canvas.as_ref().unwrap();
    assert_eq!(board.outcome, Some(peltit_work::run::Outcome::Failed));
    // What was baked before is not baked again.
    let kept = board.lines[0].states.get(&bake);
    assert!(
        matches!(kept, Some(peltit_work::run::State::Done { kept: true, .. })),
        "{kept:?}"
    );
}

#[test]
fn a_recipe_is_kept_and_used() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_steps(dir.path());
    let paths = peltit_settings::Paths::portable_in(dir.path());
    w.state_mut().paths = Some(paths);
    w.get_by_label("Save as a recipe").click();
    w.run();
    w.get_by_label("Name").focus();
    w.run();
    w.get_by_label("Name").type_text("Crates");
    w.run();
    w.get_by_label("Save").click();
    // The file is written aside; its message may come at any step.
    w.run_steps(4);
    w.get_by_label("Recipes").click();
    until(&mut w, |a| a.recipes.entries.len() == 6);
    w.run_steps(3);
    let before = ops(&w);
    w.get_by_label("Use on the asset: Unity URP").click();
    w.run();
    assert_ne!(ops(&w), before);
    let now = w.state().asset.history.now();
    assert!(now.source(Slot::Low).is_some() && now.source(Slot::High).is_some());
    assert!(w.state().page == Page::Pipeline);
    w.get_by_label_contains("Undo (").click();
    w.run();
    assert_eq!(ops(&w), before);
}

#[test]
fn a_watched_folder_does_what_is_saved_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_steps(dir.path());
    let (models, out) = (dir.path().join("models"), dir.path().join("out"));
    std::fs::create_dir(&models).unwrap();
    std::fs::create_dir(&out).unwrap();
    let ctx = w.ctx.clone();
    let app = w.state_mut();
    app.page = Page::Batch;
    app.batch_picked(&ctx, vec![out.clone()], asset::Ask::BatchFolder);
    app.batch_picked(&ctx, vec![models.clone()], asset::Ask::BatchWatch);
    w.run();
    assert!(w.state().batch.is_watching());
    model_file(&models, "model.glb", "barrel_low.glb");
    let file = out.join("barrel_Normal.png");
    until(&mut w, |a| {
        let first = a.batch.items.first();
        first.is_some_and(|i| matches!(i.state, batch::State::Done(_)))
    });
    assert!(file.is_file());
}

#[test]
fn the_pipeline_tour_runs_and_leaves_nothing() {
    for language in ["en", "ru"] {
        let mut w = window([1440.0, 900.0], settings(language, "dark"));
        w.state_mut().start_tour(tour::Course::Pipeline);
        w.run_steps(40);
        let folder = w.state().files.as_ref().unwrap().path().to_owned();
        let step = |w: &Harness<'_, PeltItApp>| w.state().tour.as_ref().map(|t| t.step);
        assert_eq!(step(&w), Some(0));
        let tr = Localizer::new(language_of(&settings(language, "dark")));
        let press = |w: &mut Harness<'_, PeltItApp>, key: &str| {
            w.get_by_label(&tr.tr(key)).click();
            w.run_steps(40);
        };
        press(&mut w, "page-pipeline");
        assert_eq!(step(&w), Some(1));
        let node = w.state().asset.history.now().nodes()[0].id;
        let at = w.state().pipeline.middle(node).unwrap();
        w.drag_at(at);
        w.drop_at(at);
        w.run_steps(40);
        assert_eq!(step(&w), Some(2));
        press(&mut w, "flow-add");
        // The search has the focus: a name and Enter.
        w.event(egui::Event::Text(tr.tr("step-retry")));
        w.run_steps(3);
        w.key_press(egui::Key::Enter);
        w.run_steps(40);
        assert_eq!(step(&w), Some(3));
        w.get_by_label(&tr.tr("run-start")).click();
        until(&mut w, |a| a.tour.as_ref().is_some_and(|t| t.step == 4));
        w.run_steps(40);
        press(&mut w, "page-recipes");
        assert_eq!(step(&w), None);
        assert!(w.state().settings.tours["pipeline"].passed);
        assert!(!folder.exists() && w.state().runs.canvas.is_none());
        assert!(w.state().asset.history.now().is_empty());
    }
}

/// Two hundred nodes must not slow the canvas down.
#[test]
#[ignore = "a measurement"]
fn a_large_pipeline_is_drawn_fast() {
    let mut w = window([1920.0, 1080.0], settings("en", "dark"));
    let app = w.state_mut();
    app.asset.history.change(|p| {
        let mut last: Option<u32> = None;
        for i in 0..200 {
            let at = [(i % 20) as f32 * 260.0, (i / 20) as f32 * 160.0];
            let what = peltit_mesh::Repair::default();
            let id = p.add(peltit_project::Op::Repair { what }, at).unwrap();
            if let Some(last) = last.replace(id) {
                p.join(last.into(), id);
            }
        }
    });
    app.page = Page::Pipeline;
    w.run();
    let start = std::time::Instant::now();
    for i in 0..200 {
        w.hover_at(egui::pos2(500.0 + i as f32, 400.0));
        w.step();
    }
    let each = start.elapsed().as_secs_f64() * 1000.0 / 200.0;
    println!("200 nodes: {each:.2} ms per frame");
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn pipeline_pictures() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let shots = [
        ("pipe", "ru", "dark", [1440.0, 900.0]),
        ("pipe", "en", "light", [1440.0, 900.0]),
        ("pipe-empty", "ru", "light", [1440.0, 900.0]),
        ("pipe-small", "ru", "dark", [960.0, 600.0]),
        ("pipe-tour", "ru", "light", [1440.0, 900.0]),
        ("batch", "ru", "dark", [1440.0, 900.0]),
        ("batch-empty", "en", "light", [1440.0, 900.0]),
        ("recipes", "ru", "light", [1440.0, 900.0]),
        ("recipe-keep", "ru", "dark", [1440.0, 900.0]),
    ];
    for (name, language, theme, size) in shots {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(language, theme);
        let mut w = Harness::builder()
            .with_size(size)
            .with_max_steps(30)
            .wgpu()
            .build_eframe(|cc| {
                let mut app = PeltItApp::new(None, settings, None);
                app.asset.view.render = cc.wgpu_render_state.clone();
                app
            });
        let ctx = w.ctx.clone();
        w.step();
        if name == "pipe-tour" {
            let app = w.state_mut();
            app.settings
                .tours
                .entry("pipeline".into())
                .or_default()
                .step = 2;
            app.start_tour(tour::Course::Pipeline);
        } else if name.starts_with("pipe") && name != "pipe-empty" {
            let app = w.state_mut();
            let folder = dir.path().to_owned();
            app.asset = sample::baked(app.asset.view.render.clone(), 0);
            for (name, scene) in [
                ("ball.glb", sample::large(24)),
                ("ball_high.glb", sample::large(48)),
            ] {
                let scene = &scene.model(Slot::Low).unwrap().scene;
                peltit_mesh::write::save(&folder.join(name), scene).unwrap();
            }
            app.asset.history.change(|p| {
                for slot in [Slot::Low, Slot::High] {
                    let mut source = p.source(slot).unwrap();
                    source.path = folder.join(&source.path);
                    p.set_source(slot, Some(source));
                }
                *p = peltit_work::recipes::known()[0].1.project.clone().filled(p);
                let mut bake = p.bake().unwrap().clone();
                bake.size = 512;
                p.set_bake(Some(bake));
                let mut how = p.export().unwrap().clone();
                how.folder = Some(folder.join("Game"));
                p.set_export(Some(how));
            });
            app.page = Page::Pipeline;
            w.step();
            let app = w.state_mut();
            let bake = app.asset.history.now().nodes().iter();
            let mut bake = bake.filter(|n| matches!(n.op, peltit_project::Op::Bake { .. }));
            let bake = bake.next().unwrap().id;
            app.pipeline.chosen.insert(bake);
            let tr = Localizer::new(language_of(&app.settings));
            w.get_by_label(&tr.tr("run-start")).click();
            w.step();
            wait(&mut w);
            until(&mut w, |a| a.runs.pictures.is_some());
        } else if name.starts_with("batch") {
            let app = w.state_mut();
            app.asset = sample::baked(app.asset.view.render.clone(), 0);
            app.page = Page::Batch;
            if name == "batch" {
                let pairs = [
                    ("sword", true),
                    ("shield", true),
                    ("helmet", false),
                    ("boots", false),
                ];
                let task = |(name, pair): (&str, bool)| {
                    let file = |end: &str| format!("D:/Game/Models/{name}_{end}.fbx").into();
                    let mut models = std::collections::BTreeMap::from([(Slot::Low, file("low"))]);
                    if pair {
                        models.insert(Slot::High, file("high"));
                    }
                    peltit_work::run::Task {
                        name: name.into(),
                        models,
                        from: None,
                    }
                };
                app.batch.add(pairs.map(task).to_vec());
                app.batch.folder = Some("D:/Game/Textures".into());
                app.batch.watched = Some("D:/Game/Models".into());
                app.batch.items[0].state =
                    batch::State::Done(vec!["D:/a.png".into(), "D:/b.png".into()]);
                let fault = peltit_work::run::Fault::Exists("shield_Normal.png".into());
                app.batch.items[1].state = batch::State::Failed(fault);
            }
        } else {
            let app = w.state_mut();
            app.page = if name == "pipe-empty" {
                Page::Pipeline
            } else {
                Page::Recipes
            };
            if name == "recipe-keep" {
                app.asset = sample::baked(app.asset.view.render.clone(), 0);
                app.recipes.keep(app.asset.history.now());
            }
        }
        w.run_steps(40);
        let _ = &ctx;
        let image = w.render().unwrap();
        image
            .save(out.join(format!("{name}-{language}-{theme}.png")))
            .unwrap();
    }
}
