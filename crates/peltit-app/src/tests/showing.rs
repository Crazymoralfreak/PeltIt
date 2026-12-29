// SPDX-License-Identifier: Apache-2.0

//! The examples, the tour of the first asset, and the pictures of an asset.

use std::path::Path;

use peltit_examples::Example;
use peltit_settings::{ShowBack, ShowFile, ShowWhat};

use super::*;

fn opened(w: &mut Harness<'_, PeltItApp>) {
    until(w, |a| {
        a.asset.example.is_none()
            && a.asset.jobs.is_empty()
            && a.asset.visible().is_some()
            && !a.asset.unfinished()
    });
}

#[test]
fn an_example_opens_from_the_empty_view() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.get_by_label("Lantern").click();
    w.step();
    assert!(w.state().asset.example.is_some());
    opened(&mut w);
    let asset = &w.state().asset;
    let project = asset.history.now();
    let names: Vec<_> = project
        .materials()
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(names, ["Copper", "Steel", "Lamp"]);
    assert!(asset.model(Slot::High).is_some() && asset.unwrapped().is_some());
    // It is nobody's work yet: nothing is asked when it is closed.
    assert!(asset.history.is_saved() && asset.file.is_none());
    for slot in [Slot::Low, Slot::High] {
        let model = asset.model(slot).unwrap();
        let bad = model.findings.iter().flatten().any(|f| f.fault.serious());
        assert!(!bad, "{slot:?}");
    }
    // The next time its files are there already.
    assert!(
        Example::Lantern
            .files(&w.state().paths.as_ref().unwrap().examples_dir())
            .iter()
            .all(|f| f.is_file())
    );
}

#[test]
fn the_first_tour_goes_all_the_way() {
    for language in ["en", "ru"] {
        let dir = tempfile::tempdir().unwrap();
        let mut w = window_in(dir.path());
        w.state_mut().settings.language = language.into();
        w.state_mut().start_tour(tour::Course::First);
        w.run_steps(4);
        for step in 0..7 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step, "{language}");
            // What is under way may move the panels.
            w.run_steps(12);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(
                w.ctx.content_rect().contains_rect(rect),
                "{target:?} {rect}"
            );
            match step {
                3 => {
                    let wood = peltit_material::builtin(peltit_material::Builtin::Wood);
                    let asset = &mut w.state_mut().asset;
                    asset.put_on("Wood".into(), wood, peltit_project::Area::All);
                }
                // No card in the tests, so nothing to show.
                6 => {
                    let name = if language == "en" {
                        "Finish"
                    } else {
                        "Завершить"
                    };
                    w.get_by_label(name).click();
                }
                _ => click(&mut w, rect.center()),
            }
            if step == 0 {
                until(&mut w, |a| a.tour.as_ref().is_some_and(|t| t.step == 1));
                w.state_mut()
                    .asset
                    .change_bake(|b| (b.size, b.cpu, b.rays) = (128, true, 8));
                assert_eq!(w.state().asset.maps_name(), "shield");
            } else {
                until(&mut w, |a| {
                    a.tour.as_ref().is_none_or(|t| t.step == step + 1)
                });
            }
        }
        assert!(w.state().stash.is_none());
        assert!(w.state().settings.tours["first"].passed);
        assert!(w.state().asset.history.now().is_empty());
    }
}

#[test]
fn each_step_of_the_first_tour_can_be_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.state_mut().start_tour(tour::Course::First);
    for step in 0..7 {
        w.run_steps(20);
        assert_eq!(w.state().tour.as_ref().unwrap().step, step);
        let target = w.state().tour.as_ref().unwrap().target().unwrap();
        assert!(
            tour::place(&w.ctx, target).is_some() || tour::last_place(&w.ctx, target).is_some()
        );
        w.get_by_label(if step == 6 { "Finish" } else { "Skip step" })
            .click();
        w.run_steps(3);
    }
    assert!(w.state().tour.is_none());
}

/// Bakes the examples, and shows and writes them in the window:
/// `cargo test -p peltit-app -- --ignored show_pictures`.
#[test]
#[ignore = "needs a graphics card and draws pictures to look at"]
fn show_pictures() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let home = tempfile::tempdir().unwrap();
    for (example, theme, language) in [
        (Example::Crate, "dark", "en"),
        (Example::Shield, "light", "ru"),
        (Example::Lantern, "dark", "ru"),
    ] {
        let mut w: Harness<'static, PeltItApp> = Harness::builder()
            .with_size([1440.0, 900.0])
            .with_max_steps(20)
            .wgpu()
            .build_eframe(|cc| {
                let mut app = PeltItApp::new(None, settings(language, theme), None);
                app.asset.view.render = cc.wgpu_render_state.clone();
                app
            });
        w.state_mut().paths = Some(Paths::portable_in(home.path()));
        w.state_mut().first_run = false;
        let shot = |w: &mut Harness<'static, PeltItApp>, name: &str| {
            w.run_steps(3);
            let name = format!("{}_{name}.png", example.id());
            w.render().unwrap().save(out.join(name)).unwrap();
        };
        w.run_steps(5);
        if example == Example::Crate {
            shot(&mut w, "empty");
        }
        w.state_mut().asset.example = Some(example);
        w.state_mut().asset.example_asked = true;
        opened(&mut w);
        let start = std::time::Instant::now();
        w.state_mut().asset.start_bake(false);
        until(&mut w, |a| {
            a.asset.fitting().is_some() && a.asset.bake.progress().is_none()
        });
        println!("{example:?}: baked in {:?}", start.elapsed());
        w.state_mut().asset.view.shading = peltit_render::Shading::Material;
        until(&mut w, |a| {
            !a.asset.dress.working() && a.asset.dress.skin().is_some()
        });
        w.run_steps(10);
        shot(&mut w, "window");
        let ctx = w.ctx.clone();
        let start = std::time::Instant::now();
        w.state_mut().open_show(&ctx);
        until(&mut w, |a| a.show_settled());
        println!("shown after {:?}", start.elapsed());
        w.run_steps(6);
        until(&mut w, |a| a.show_settled());
        shot(&mut w, "dialog");
        for (what, file, back) in [
            (ShowWhat::Turn, ShowFile::Gif, ShowBack::Shades),
            (ShowWhat::Turn, ShowFile::Mp4, ShowBack::Shades),
            (ShowWhat::Picture, ShowFile::Gif, ShowBack::Clear),
        ] {
            let show = &mut w.state_mut().settings.show;
            (show.what, show.file, show.back) = (what, file, back);
            w.run_steps(2);
            let to = home.path().join(w.state().show_name().0);
            let start = std::time::Instant::now();
            w.state_mut().show_save(to);
            until(&mut w, |a| !a.show_written().is_empty());
            let file = w.state().show_written()[0].clone();
            let size = std::fs::metadata(&file).unwrap().len() as f64 / 1e6;
            println!("{file:?}: {size:.1} MB in {:?}", start.elapsed());
            std::fs::copy(&file, out.join(file.file_name().unwrap())).unwrap();
        }
    }
}

/// `cargo test -p peltit-app -- --ignored first_tour_pictures`.
#[test]
#[ignore = "needs a graphics card and draws pictures to look at"]
fn first_tour_pictures() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut w: Harness<'static, PeltItApp> = Harness::builder()
        .with_size([1280.0, 720.0])
        .with_max_steps(20)
        .wgpu()
        .build_eframe(|cc| {
            let mut app = PeltItApp::new(None, settings("ru", "light"), None);
            app.asset.view.render = cc.wgpu_render_state.clone();
            app
        });
    w.state_mut().paths = Some(Paths::portable_in(home.path()));
    w.state_mut().first_run = true;
    let shot = |w: &mut Harness<'static, PeltItApp>, name: &str| {
        w.run_steps(40);
        w.render().unwrap().save(out.join(name)).unwrap();
    };
    shot(&mut w, "first_offer.png");
    w.state_mut().first_run = false;
    w.state_mut().page = Page::Help;
    w.run_steps(3);
    w.get_all_by_label("Все туры").next().unwrap().click();
    shot(&mut w, "first_menu.png");
    w.key_press(egui::Key::Escape);
    w.run_steps(3);
    w.state_mut().start_tour(tour::Course::First);
    for step in [0, 3, 6] {
        while w.state().tour.as_ref().unwrap().step < step {
            w.get_by_label("Пропустить").click();
            w.run_steps(3);
        }
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            w.step();
        }
        shot(&mut w, &format!("first_{step}.png"));
    }
}
