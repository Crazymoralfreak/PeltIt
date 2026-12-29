// SPDX-License-Identifier: Apache-2.0

//! Painting on the model with the pointer.

use eframe::egui::{Key, Modifiers, PointerButton, Pos2, Vec2, vec2};
use peltit_material::{Builtin, builtin};
use peltit_paint::{Kit, What};
use peltit_project::Area;

use super::*;
use crate::paint::Tool;

type Win = Harness<'static, PeltItApp>;

fn ready(a: &PeltItApp) -> bool {
    !a.asset.dress.working() && a.asset.dress.painter.is_some() && a.asset.dress.draft.is_none()
}

fn painting_in(dir: &std::path::Path) -> Win {
    let mut w = window_in(dir);
    open(&mut w, vec![model_file(dir, "model.glb", "crate_low.glb")]);
    w.get_by_label("Paint on the model").click();
    w.run_steps(3);
    until(&mut w, ready);
    w.run_steps(3);
    w
}

fn middle(w: &Win) -> Pos2 {
    tour::last_place(&w.ctx, tour::Target::View)
        .unwrap()
        .center()
}

/// The side of the larger box of the model.
fn on_model(w: &Win) -> Pos2 {
    let view = tour::last_place(&w.ctx, tour::Target::View).unwrap();
    view.min + view.size() * vec2(0.64, 0.6)
}

fn button(w: &mut Win, at: Pos2, pressed: bool, modifiers: Modifiers) {
    w.event_modifiers(
        egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        },
        modifiers,
    );
    w.step();
}

fn drag(w: &mut Win, from: Pos2, by: Vec2, modifiers: Modifiers) {
    w.hover_at(from);
    w.step();
    button(w, from, true, modifiers);
    for i in 1..=8 {
        w.hover_at(from + by * (i as f32 / 8.0));
        w.step();
    }
    button(w, from + by, false, modifiers);
    // Where the brush shows nothing.
    w.hover_at(Pos2::new(5.0, 5.0));
    settled(w);
}

fn settled(w: &mut Win) {
    w.run_steps(3);
    until(w, ready);
    until(w, |a| a.asset.dress.behind() == 0);
    // The last blocks may have been under way to the window.
    w.run_steps(3);
    until(w, |a| a.asset.dress.behind() == 0);
    w.run_steps(3);
}

fn marks(w: &Win) -> usize {
    let asset = &w.state().asset;
    asset.worn()[asset.dress.picked].look.marks.len()
}

fn skin(w: &Win) -> Vec<u8> {
    let skin = w.state().asset.dress.skin().unwrap();
    (0..200 * 200)
        .flat_map(|i| {
            skin.at(0, (i % 200) as f32 / 200.0, (i / 200) as f32 / 200.0)
                .unwrap()
        })
        .collect()
}

#[test]
fn a_stroke_is_painted_undone_and_erased() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = painting_in(dir.path());
    let clean = skin(&w);
    let at = on_model(&w) - vec2(40.0, 0.0);
    drag(&mut w, at, vec2(80.0, 10.0), Modifiers::NONE);
    assert_eq!(marks(&w), 1);
    let painted = skin(&w);
    assert!(painted != clean, "the brush left nothing");

    w.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settled(&mut w);
    assert_eq!(marks(&w), 0);
    let left = skin(&w).iter().zip(&clean).filter(|(a, b)| a != b).count();
    assert_eq!(left, 0, "undo left something");
    w.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    settled(&mut w);
    assert!(skin(&w) == painted, "redo gave something else");

    // The other way to take it off: with Ctrl.
    drag(&mut w, at, vec2(80.0, 10.0), Modifiers::COMMAND);
    assert_eq!(marks(&w), 2);
    assert!(skin(&w) != painted);

    // What the thread has drawn is what is counted without it.
    let live = skin(&w);
    w.get_by_label("Paint on the model").click();
    w.run_steps(3);
    until(&mut w, |a| {
        !a.asset.dress.working() && a.asset.dress.painter.is_none()
    });
    assert!(!w.state().asset.paint.on);
    assert!(skin(&w) == live, "the whole count differs from the brush");
}

#[test]
fn every_tool_leaves_its_mark() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = painting_in(dir.path());
    let at = on_model(&w);
    let mut count = 0;
    for tool in [
        Tool::Brush,
        Tool::Fill,
        Tool::Stamp,
        Tool::Spray,
        Tool::Drip,
        Tool::Eraser,
    ] {
        let before = skin(&w);
        w.key_press(tool.key());
        w.run_steps(2);
        assert_eq!(w.state().asset.paint.tool, tool);
        drag(&mut w, at, vec2(30.0, 20.0), Modifiers::NONE);
        count += 1;
        assert_eq!(marks(&w), count, "{tool:?}");
        // Drops of the colour of the fill are not seen on it.
        if !matches!(tool, Tool::Stamp | Tool::Spray | Tool::Drip) {
            assert!(skin(&w) != before, "{tool:?} left nothing");
        }
    }
    // Symmetry makes a second way.
    w.state_mut().asset.paint.symmetry[0] = true;
    w.key_press(Key::B);
    w.run_steps(2);
    drag(&mut w, at, vec2(20.0, 0.0), Modifiers::NONE);
    let asset = &w.state().asset;
    let last = asset.worn()[asset.dress.picked]
        .look
        .marks
        .0
        .last()
        .unwrap()
        .clone();
    assert!(matches!(&last.what, What::Stroke { paths, .. } if paths.len() == 2));
}

#[test]
fn a_curve_is_changed_after_it_was_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = painting_in(dir.path());
    let at = on_model(&w);
    w.key_press(Key::C);
    w.run_steps(2);
    for by in [vec2(-50.0, 0.0), Vec2::ZERO, vec2(50.0, 20.0)] {
        drag(&mut w, at + by, Vec2::ZERO, Modifiers::NONE);
    }
    assert_eq!(marks(&w), 1, "one curve is one stroke");
    let (_, curve) = w.state().asset.curve().unwrap();
    assert_eq!(curve.knots.len(), 3);
    let before = skin(&w);
    drag(&mut w, at, vec2(0.0, -40.0), Modifiers::NONE);
    let (_, moved) = w.state().asset.curve().unwrap();
    assert_eq!((marks(&w), moved.knots.len()), (1, 3));
    assert!(moved.knots[1].at != curve.knots[1].at && skin(&w) != before);
    w.key_press(Key::Delete);
    settled(&mut w);
    assert_eq!(w.state().asset.curve().unwrap().1.knots.len(), 2);
    w.state_mut().asset.fix_curve();
    settled(&mut w);
    assert!(w.state().asset.curve().is_none());
    assert_eq!(marks(&w), 1);
}

#[test]
fn a_material_is_painted_and_changed_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = painting_in(dir.path());
    let asset = &mut w.state_mut().asset;
    asset.brush_material("Gold".into(), builtin(Builtin::Gold));
    settled(&mut w);
    assert!(w.state().asset.paints_material());
    assert_eq!(
        w.state().asset.worn().len(),
        1,
        "the empty layer is taken again"
    );
    let at = on_model(&w);
    drag(&mut w, at, vec2(60.0, 0.0), Modifiers::NONE);
    let gold = skin(&w);
    let layers = |w: &Win| w.state().asset.worn().len();
    // The strokes stay with another material.
    let asset = &mut w.state_mut().asset;
    asset.swap_material("Rust".into(), builtin(Builtin::Rust));
    settled(&mut w);
    assert_eq!((layers(&w), marks(&w)), (1, 1));
    assert!(skin(&w) != gold);
    // A new one gets a layer of its own, since this one is painted.
    let asset = &mut w.state_mut().asset;
    asset.brush_material("Gold".into(), builtin(Builtin::Gold));
    settled(&mut w);
    assert_eq!((layers(&w), marks(&w)), (2, 0));
    w.key_press(Key::R);
    settled(&mut w);
    let turn = w.state().asset.worn()[1].look.lay.turn;
    assert!((turn - 15f32.to_radians()).abs() < 1e-5);
}

/// A material that covers all gets a mask when it is painted away.
#[test]
fn a_whole_material_is_masked_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    open(
        &mut w,
        vec![model_file(dir.path(), "model.glb", "crate_low.glb")],
    );
    let rust = builtin(Builtin::Rust);
    w.state_mut().asset.put_on("Rust".into(), rust, Area::All);
    w.run_steps(3);
    until(&mut w, |a| {
        a.asset.dress.skin().is_some() && !a.asset.dress.working()
    });
    w.state_mut().asset.start_painting();
    settled(&mut w);
    let before = skin(&w);
    w.key_press(Key::M);
    w.run_steps(2);
    let at = on_model(&w);
    drag(&mut w, at, vec2(60.0, 0.0), Modifiers::NONE);
    let layer = &w.state().asset.worn()[0];
    assert!(layer.look.mask.unwrap().full);
    assert_eq!(layer.look.marks.len(), 1);
    assert!(skin(&w) != before);
}

#[test]
fn a_brush_is_made_kept_and_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = painting_in(dir.path());
    w.get_by_label("Editor").click_accesskit();
    w.run_steps(5);
    w.get_by_label("Brush editor");
    w.get_by_label("Save as new").click();
    w.run_steps(5);
    w.state_mut().asset.paint.brush.scatter = 1.5;
    w.run_steps(5);
    w.get_by_label("Done").click();
    w.run_steps(5);
    let file = dir.path().join("own.peltbrush");
    w.state_mut().brushes_save(&file);
    let kit = Kit::read(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(kit.brushes.len(), 1);
    assert_eq!(kit.brushes[0].brush.scatter, 1.5);
    // A picture becomes a brush, a damaged file is told of.
    let image = dir.path().join("dot.png");
    let mut dot = peltit_texture::Image::new(8, 8, 1);
    dot.data.fill(65535);
    dot.write_png(&image, false).unwrap();
    let bad = dir.path().join("bad.peltbrush");
    std::fs::write(&bad, "{").unwrap();
    w.state_mut().brushes_picked(vec![file, image, bad]);
    w.run_steps(3);
    w.get_by_label_contains("bad.peltbrush");
    let path = w.state().paths.as_ref().unwrap().brushes_file();
    until(&mut w, |_| {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        serde_json::from_str::<Vec<Kit>>(&text)
            .is_ok_and(|k| k.len() == 2 && k[1].brushes.len() == 2)
    });
}

#[test]
fn the_painting_tour_leaves_the_project_alone() {
    for language in ["en", "ru"] {
        let mut w = window([1200.0, 760.0], settings(language, "light"));
        w.state_mut().start_tour(tour::Course::Paint);
        w.run_steps(4);
        for step in 0..4 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(w.ctx.content_rect().intersects(rect), "{target:?} {rect}");
            match step {
                0 => {
                    until(&mut w, |a| a.asset.dress.skin().is_some());
                    w.run_steps(40);
                    let rect = tour::last_place(&w.ctx, target).unwrap();
                    click(&mut w, rect.center());
                }
                1 => {
                    settled(&mut w);
                    let at = middle(&w);
                    drag(&mut w, at, vec2(40.0, 0.0), Modifiers::NONE);
                }
                3 => {
                    let label = if language == "en" {
                        "Finish"
                    } else {
                        "Завершить"
                    };
                    w.get_by_label(label).click();
                }
                _ => {
                    let asset = &mut w.state_mut().asset;
                    let last = asset.worn().len() - 1;
                    asset.change_worn(|l| l[last].look.strength = 0.5);
                }
            }
            w.run_steps(4);
        }
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["paint"].passed);
        assert!(w.state().asset.history.now().is_empty());
    }
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn painting_pictures() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let all = [
        ("paint-ink-dark", "ru", "dark"),
        ("paint-material-light", "en", "light"),
        ("paint-curve-dark", "en", "dark"),
        ("paint-spray-light", "ru", "light"),
        ("paint-editor-dark", "ru", "dark"),
        ("paint-editor-light", "en", "light"),
    ];
    std::thread::scope(|s| {
        for (name, language, theme) in all {
            let out = &out;
            s.spawn(move || picture(out, name, language, theme));
        }
    });
}

fn picture(out: &std::path::Path, name: &str, language: &str, theme: &str) {
    {
        let settings = settings(language, theme);
        let mut w = Harness::builder()
            .with_size([1600.0, 1000.0])
            .with_max_steps(20)
            .wgpu()
            .build_eframe(|cc| {
                let mut app = PeltItApp::new(None, settings, None);
                app.asset.view.render = cc.wgpu_render_state.clone();
                app
            });
        let app = w.state_mut();
        app.asset = sample::baked(app.asset.view.render.clone(), 6);
        app.layouts.choose(layout::Preset::Painting.id());
        let painted = builtin(Builtin::Painted);
        app.asset.put_on("Paint".into(), painted, Area::All);
        app.asset.start_painting();
        settled(&mut w);
        let at = middle(&w);
        let gold = |w: &mut Win| {
            let asset = &mut w.state_mut().asset;
            asset.brush_material("Gold".into(), builtin(Builtin::Gold));
            settled(w);
        };
        match name {
            "paint-material-light" => {
                gold(&mut w);
                drag(
                    &mut w,
                    at - vec2(120.0, 60.0),
                    vec2(240.0, 60.0),
                    Modifiers::NONE,
                );
                drag(
                    &mut w,
                    at + vec2(-100.0, 60.0),
                    vec2(200.0, -20.0),
                    Modifiers::NONE,
                );
            }
            "paint-curve-dark" => {
                w.key_press(Key::C);
                w.run_steps(2);
                for by in [vec2(-120.0, 40.0), vec2(0.0, -70.0), vec2(120.0, 40.0)] {
                    drag(&mut w, at + by, Vec2::ZERO, Modifiers::NONE);
                }
            }
            _ => {
                w.state_mut().asset.paint_with(false);
                settled(&mut w);
                drag(
                    &mut w,
                    at - vec2(120.0, 40.0),
                    vec2(240.0, 30.0),
                    Modifiers::NONE,
                );
                if name == "paint-spray-light" {
                    w.key_press(Key::A);
                    w.run_steps(2);
                    drag(
                        &mut w,
                        at + vec2(-60.0, 60.0),
                        vec2(120.0, 0.0),
                        Modifiers::NONE,
                    );
                }
                if name.contains("editor") {
                    let label = if language == "ru" {
                        "Редактор"
                    } else {
                        "Editor"
                    };
                    w.get_by_label(label).click();
                    w.run_steps(5);
                }
            }
        }
        w.hover_at(at + vec2(40.0, 90.0));
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            w.step();
        }
        w.render()
            .unwrap()
            .save(out.join(format!("{name}.png")))
            .unwrap();
    }
}

/// How the window keeps up with a hand at 60 frames a second and 4K:
/// `cargo test --release -p peltit-app -- --ignored --nocapture brush_frames`.
#[test]
#[ignore = "measures; needs a release build"]
fn brush_frames() {
    let frame = std::time::Duration::from_micros(16_667);
    use eframe::egui_wgpu;
    // The usual one of the tests draws on the processor.
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.power_preference = eframe::wgpu::PowerPreference::HighPerformance;
    let mut w = Harness::builder()
        .with_size([1600.0, 1000.0])
        .with_max_steps(20)
        .wgpu_setup(egui_wgpu::WgpuSetup::CreateNew(setup))
        .build_eframe(|cc| {
            let mut app = PeltItApp::new(None, settings("en", "light"), None);
            app.asset = sample::painted(cc.wgpu_render_state.clone(), 1);
            app.layouts.choose(layout::Preset::Painting.id());
            app
        });
    let render = w.state().asset.view.render.as_ref().unwrap();
    println!("{}", render.adapter.get_info().name);
    w.run_steps(3);
    w.state_mut().asset.history.change(|p| {
        p.set_textures(peltit_project::Textures {
            size: Some(4096),
            ..p.textures()
        });
    });
    w.state_mut().asset.new_layer(false);
    w.run_steps(3);
    settled(&mut w);
    for (what, size) in [("colour", 0.06), ("gold", 0.06), ("gold, huge", 0.3)] {
        let asset = &mut w.state_mut().asset;
        assert_eq!(asset.dress.skin().unwrap().size(), 4096);
        if what == "gold" {
            asset.brush_material("Gold".into(), builtin(Builtin::Gold));
        }
        asset.paint.brush.radius = size;
        let start = std::time::Instant::now();
        settled(&mut w);
        println!("ready in {:?}", start.elapsed());
        let at = middle(&w);
        w.hover_at(at);
        w.step();
        button(&mut w, at, true, Modifiers::NONE);
        // The maps themselves are on their way until now.
        let render = w.state().asset.view.render.as_ref().unwrap();
        let _ = (render.device).poll(eframe::wgpu::PollType::wait_indefinitely());
        let (mut times, mut late) = (Vec::new(), Vec::new());
        for i in 0..400 {
            let t = i as f32 * 0.05;
            let start = std::time::Instant::now();
            w.hover_at(at + vec2(t.cos() - 1.0, (t * 0.7).sin()) * 110.0);
            w.step();
            // The video card is waited for, which a window need not do.
            let render = w.state().asset.view.render.as_ref().unwrap();
            let _ = render
                .device
                .poll(eframe::wgpu::PollType::wait_indefinitely());
            times.push(start.elapsed().as_secs_f32() * 1000.0);
            std::thread::sleep(frame.saturating_sub(start.elapsed()));
            late.push(w.state().asset.dress.behind());
        }
        let start = std::time::Instant::now();
        button(&mut w, at, false, Modifiers::NONE);
        settled(&mut w);
        println!("ready again in {:?}", start.elapsed());
        times.sort_by(f32::total_cmp);
        late.sort_unstable();
        println!(
            "{what}: window {:.1} ms, 99% {:.1} ms, longest {:.1} ms; behind by {} frames, 99% {}, most {}",
            times[200], times[396], times[399], late[200], late[396], late[399]
        );
    }
}
