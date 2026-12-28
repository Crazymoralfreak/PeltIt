// SPDX-License-Identifier: Apache-2.0

//! The library, materials on a model, and their canvas.

use peltit_graph::{Channel, Op};
use peltit_material::{Adjust, Builtin, Scheme, builtin};
use peltit_project::{Area, Textures};
use peltit_render::Shading;
use peltit_texture::Image;

use super::*;

fn dressed(w: &mut Harness<'_, PeltItApp>) {
    w.step();
    until(w, |a| {
        let dress = &a.asset.dress;
        !dress.working()
            && dress.draft.is_none()
            && (dress.skin().is_some() || dress.fault().is_some())
    });
    settle(w);
}

/// Waits for the canvas too, which turns a wheel while it draws.
fn settle(w: &mut Harness<'_, PeltItApp>) {
    w.run_steps(3);
    until(w, |a| !a.flow.is_busy() && !a.asset.dress.working());
    w.run_steps(3);
}

/// A model with a UV and small textures.
fn crate_in(dir: &std::path::Path) -> Harness<'static, PeltItApp> {
    let mut w = window_in(dir);
    open(&mut w, vec![model_file(dir, "model.glb", "crate_low.glb")]);
    let how = Textures {
        size: Some(64),
        flip_y: true,
        packed: vec![Scheme::known()[0].clone()],
    };
    w.state_mut()
        .asset
        .put_on("Rust".into(), builtin(Builtin::Rust), Area::All);
    w.state_mut().asset.history.change(|p| p.set_textures(how));
    dressed(&mut w);
    w
}

#[test]
fn a_material_is_put_on_changed_and_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = crate_in(dir.path());
    let asset = &w.state().asset;
    assert_eq!(asset.view.shading, Shading::Material);
    assert!(asset.dress.fault().is_none(), "{:?}", asset.dress.fault());
    assert!(asset.dress.skin().is_some());

    // The textures: what is packed does not come a second time.
    let out = dir.path().join("textures");
    std::fs::create_dir(&out).unwrap();
    let ctx = w.ctx.clone();
    w.state_mut().write_textures(&ctx, out.clone(), false);
    until(&mut w, |a| !a.asset.dress.writing);
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["crate_BaseColor.png", "crate_Normal.png", "crate_ORM.png"]
    );
    let color = Image::read(&out.join("crate_BaseColor.png")).unwrap();
    assert_eq!((color.width, color.channels), (64, 3));

    // Old files are only replaced once the user says so.
    std::fs::write(out.join("crate_ORM.png"), "old").unwrap();
    w.state_mut().write_textures(&ctx, out.clone(), false);
    w.run();
    w.get_by_label("Cancel").click();
    w.run();
    assert_eq!(std::fs::read(out.join("crate_ORM.png")).unwrap(), b"old");

    // A change of a channel is one step back.
    let adjust = Adjust {
        strength: 0.0,
        invert: false,
    };
    w.state_mut().asset.change_worn(|l| {
        l[0].adjust.insert(Channel::BaseColor, adjust);
    });
    dressed(&mut w);
    w.state_mut().write_textures(&ctx, out.clone(), true);
    until(&mut w, |a| !a.asset.dress.writing);
    let color = Image::read(&out.join("crate_BaseColor.png")).unwrap();
    assert!(color.data.iter().all(|v| *v == 0));
    w.state_mut().asset.undo(&ctx);
    assert!(w.state().asset.worn()[0].adjust.is_empty());

    // Without materials the model is plain again.
    w.state_mut().asset.change_worn(Vec::clear);
    w.run();
    assert_ne!(w.state().asset.view.shading, Shading::Material);
}

#[test]
fn a_material_that_needs_a_map_says_which() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = crate_in(dir.path());
    let graph = builtin(Builtin::Painted);
    w.state_mut().asset.put_on("Paint".into(), graph, Area::All);
    assert_eq!(w.state().asset.worn().len(), 1);
    dressed(&mut w);
    w.get_by_label_contains("“Paint” needs the");
}

#[test]
fn textures_from_a_folder_come_into_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let set = dir.path().join("Tiles");
    std::fs::create_dir(&set).unwrap();
    let mut image = Image::new(8, 8, 3);
    image.data.fill(30000);
    for name in ["tiles_color.png", "tiles_rough.png"] {
        image.write_png(&set.join(name), false).unwrap();
    }
    let mut w = window_in(dir.path());
    let ctx = w.ctx.clone();
    w.state_mut().open_files(&ctx, vec![set]);
    until(&mut w, |a| a.shelf.dialog.is_some());
    settle(&mut w);
    w.get_by_label("Texture sets");
    w.get_by_label("Roughness");
    w.get_by_label("Add").click();
    w.step();
    until(&mut w, |a| a.shelf.picked_item().is_some());
    let entry = w.state().shelf.picked_item().unwrap().entry.clone();
    let material = entry.unwrap().material;
    assert_eq!(material.name, "Tiles");
    assert!(material.graph.output(Channel::Roughness).is_some());

    // It gets a new name and is deleted after a question.
    settle(&mut w);
    w.get_by_label("Name, folder and tags").click();
    settle(&mut w);
    let dialog = &w.state().shelf.dialog;
    assert!(matches!(dialog, Some(shelf_dialogs::Dialog::Edit(_))));
    w.get_by_label("Cancel").click();
    settle(&mut w);
    w.get_by_label("Delete").click();
    settle(&mut w);
    w.get_by_label("Delete the material?");
    let delete = w.get_all_by_label("Delete").last().unwrap();
    delete.click();
    settle(&mut w);
    assert!(w.state().shelf.picked_item().is_none());
    let left = w.state().shelf.library.clone().unwrap().list();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_photo_becomes_a_material() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("wall.png");
    let mut image = Image::new(32, 32, 3);
    let noise = |i: usize| (i * 7919 % 65536) as u16;
    let data = image.data.iter_mut().enumerate();
    data.for_each(|(i, v)| *v = noise(i));
    image.write_png(&photo, false).unwrap();
    let mut w = window_in(dir.path());
    let ctx = w.ctx.clone();
    let files = vec![photo];
    w.state_mut().shelf.picked(&ctx, files, asset::Ask::Photo);
    w.run_steps(3);
    w.get_by_label("Material from a photo");
    until(&mut w, |a| {
        a.shelf.busy == 0 && {
            matches!(&a.shelf.dialog, Some(shelf_dialogs::Dialog::Photo(p)) if p.is_ready())
        }
    });
    // The dialog grows with its pictures and then finds its middle.
    w.run_steps(6);
    w.get_by_label("Add").click();
    w.step();
    until(&mut w, |a| a.shelf.picked_item().is_some());
    let item = w.state().shelf.picked_item().unwrap();
    let graph = &item.entry.as_ref().unwrap().material.graph;
    assert!(
        Channel::ALL
            .iter()
            .filter(|c| graph.output(**c).is_some())
            .count()
            >= 6
    );
}

/// Nodes are added, joined and taken away by the mouse and the keys.
#[test]
fn the_canvas_changes_the_material() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = crate_in(dir.path());
    w.state_mut().layouts.choose(layout::Preset::Materials.id());
    settle(&mut w);
    let count = |w: &Harness<'_, PeltItApp>| w.state().asset.worn()[0].graph.nodes.len();
    let before = count(&w);
    w.get_by_label("Add a node").click();
    settle(&mut w);
    w.get_by_label("Find a node").type_text("wood");
    settle(&mut w);
    w.key_press(egui::Key::Enter);
    settle(&mut w);
    assert_eq!(count(&w), before + 1);
    let graph = &w.state().asset.worn()[0].graph;
    let wood = |o: &Op| matches!(o, Op::Pattern { pattern, .. } if *pattern == peltit_graph::Pattern::Wood);
    assert!(graph.nodes.iter().any(|n| wood(&n.op)));
    w.get_by_label_contains("Delete the chosen nodes").click();
    settle(&mut w);
    assert_eq!(count(&w), before);
    dressed(&mut w);
    assert!(w.state().asset.dress.fault().is_none());
    let ctx = w.ctx.clone();
    w.state_mut().asset.undo(&ctx);
    assert_eq!(count(&w), before + 1);
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn material_pictures() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    for (name, language, theme) in [
        ("material-dark", "ru", "dark"),
        ("material-light", "en", "light"),
        ("material-graph", "en", "dark"),
        ("material-split", "ru", "light"),
        ("material-packing", "en", "light"),
        ("material-normals", "ru", "dark"),
        ("material-tour", "ru", "light"),
        ("material-substance", "en", "dark"),
        ("material-compare", "ru", "dark"),
    ] {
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
        app.layouts.choose(layout::Preset::Materials.id());
        let which = match name {
            "material-light" => Builtin::Gold,
            "material-split" => Builtin::Bricks,
            _ => Builtin::Painted,
        };
        app.asset.put_on("Paint".into(), builtin(which), Area::All);
        if name == "material-split" {
            app.asset.view.split = Some(0.5);
            app.asset.view.place = peltit_render::Place::Outdoor;
        }
        dressed(&mut w);
        let ctx = w.ctx.clone();
        let app = w.state_mut();
        match name {
            "material-graph" => app.flow.choose_first(),
            "material-packing" => {
                let how = Textures {
                    packed: Scheme::known()[..4].to_vec(),
                    ..Default::default()
                };
                app.asset.history.change(|p| p.set_textures(how));
                app.asset.look_into(&ctx);
            }
            "material-normals" => {
                let map = app
                    .asset
                    .bake
                    .done
                    .as_ref()
                    .unwrap()
                    .baked(0)
                    .unwrap()
                    .tiles[0]
                    .map(&peltit_bake::Key::Map(peltit_bake::Map::Normal))
                    .unwrap()
                    .clone();
                let file = out.join("ball_normal.png");
                map.write_png(&file, true).unwrap();
                app.normal_picked(&ctx, file, crate::asset::Ask::NormalMap);
            }
            "material-tour" => app.start_tour(tour::Course::Material),
            "material-substance" => {
                app.shelf.dialog =
                    Some(crate::shelf_dialogs::Dialog::substance("Wood.sbsar".into()));
            }
            "material-compare" => {
                app.layouts.choose(layout::Preset::Baking.id());
                app.asset.bake.keep();
                app.asset.change_bake(|s| {
                    s.reach = None;
                    s.samples = 1;
                    s.flip_y = true;
                });
                app.asset.start_bake(false);
                w.step();
                until(&mut w, |a| a.asset.bake.progress().is_none());
                w.run_steps(3);
                until(&mut w, |a| a.asset.bake.kept_picture.is_some());
            }
            _ => {}
        }
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            w.step();
        }
        let file = out.join(format!("{name}.png"));
        w.render().unwrap().save(file).unwrap();
    }
}

/// A bake that was kept is set against the next one.
#[test]
fn two_bakes_are_compared() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let files = vec![
        model_file(dir.path(), "model.fbx", "crate_high.fbx"),
        model_file(dir.path(), "model.glb", "crate_low.glb"),
    ];
    open(&mut w, files);
    small_maps(&mut w);
    let bake = |w: &mut Harness<'_, PeltItApp>| {
        w.state_mut().asset.start_bake(false);
        w.step();
        wait(w);
    };
    bake(&mut w);
    w.get_by_label_contains("Keep this bake").click();
    w.run();
    assert!(w.state().asset.bake.compared().is_none());
    w.state_mut().asset.change_bake(|s| s.rays = 32);
    bake(&mut w);
    assert!(w.state().asset.bake.compared().is_some());
    until(&mut w, |a| a.asset.bake.kept_picture.is_some());
    w.run();
    w.get_by_label("Kept at the left, new at the right");
    w.get_by_label("Rays per pixel: 16 → 32");
    w.get_by_label("Stop comparing").click();
    w.run();
    assert!(w.state().asset.bake.kept.is_none());
}

#[test]
fn the_material_tour_leaves_the_project_alone() {
    let dir = tempfile::tempdir().unwrap();
    for language in ["en", "ru"] {
        let mut w = window([1000.0, 640.0], settings(language, "light"));
        let shelf = dir.path().join(language);
        w.state_mut().shelf.open(shelf);
        w.state_mut().start_tour(tour::Course::Material);
        w.run_steps(4);
        for step in 0..5 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(w.ctx.content_rect().intersects(rect), "{target:?} {rect}");
            match step {
                0 => {
                    let graph = builtin(Builtin::Rust);
                    let asset = &mut w.state_mut().asset;
                    asset.put_on("Rust".into(), graph, Area::All);
                }
                1 => w.state_mut().asset.view.split = Some(0.5),
                2 => w.state_mut().asset.change_worn(|l| l[0].times = [2, 2]),
                3 => w.state_mut().flow.choose_first(),
                _ => {
                    // The light still moves to its place.
                    w.run_steps(40);
                    let rect = tour::last_place(&w.ctx, target).unwrap();
                    click(&mut w, rect.center());
                }
            }
            settle(&mut w);
        }
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["material"].passed);
        assert!(w.state().asset.history.now().is_empty());
        assert!(w.state().asset.ask.is_none());
    }
}

/// The packed image is looked into, and a normal map is turned.
#[test]
fn packing_is_checked_and_normals_are_edited() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = crate_in(dir.path());
    let ctx = w.ctx.clone();
    w.state_mut().asset.look_into(&ctx);
    w.step();
    until(&mut w, |a| {
        a.asset.dress.unpack.as_ref().is_some_and(|u| u.is_ready())
    });
    w.run_steps(3);
    w.get_by_label("Packing check");
    w.get_by_label("Matches the maps");
    w.get_by_label("G: Roughness");
    w.state_mut().asset.dress.unpack = None;

    let file = dir.path().join("stone_normal.png");
    let mut map = Image::new(16, 16, 3);
    for pixel in map.data.chunks_mut(3) {
        pixel.copy_from_slice(&[32768, 45000, 60000]);
    }
    map.write_png(&file, true).unwrap();
    let ask = crate::asset::Ask::NormalMap;
    w.state_mut().normal_picked(&ctx, file, ask);
    w.step();
    until(&mut w, |a| a.normals.as_ref().is_some_and(|n| n.is_ready()));
    w.run_steps(3);
    let name = "Turn the green channel: DirectX ↔ OpenGL";
    w.get_by_label(name).scroll_to_me();
    w.run_steps(30);
    w.get_by_label(name).click();
    w.run_steps(3);
    let to = dir.path().join("turned");
    let ask = crate::asset::Ask::NormalAs;
    w.state_mut().normal_picked(&ctx, to, ask);
    let made = dir.path().join("turned.png");
    until(&mut w, |_| Image::read(&made).is_ok());
    assert!(Image::read(&made).unwrap().data[1] < 32768);
    assert!(w.state().normals.is_none());
}

/// How long a material and a large canvas take; run it optimised.
#[test]
#[ignore = "measures"]
fn material_times() {
    let mut w = window([1600.0, 1000.0], settings("en", "light"));
    let app = w.state_mut();
    app.asset = sample::baked(None, 6);
    app.layouts.choose(layout::Preset::Materials.id());
    w.run_steps(3);
    until(&mut w, |a| a.asset.bake.progress().is_none());
    for which in [
        Builtin::Gold,
        Builtin::Rust,
        Builtin::Painted,
        Builtin::Bricks,
    ] {
        let graph = builtin(which);
        w.state_mut().asset.put_on("M".into(), graph, Area::All);
        w.step();
        let start = std::time::Instant::now();
        until(&mut w, |a| !a.asset.dress.working());
        let first = start.elapsed();
        // Only the last steps are counted again.
        w.state_mut().asset.change_worn(|l| {
            let adjust = Adjust {
                strength: 0.5,
                invert: false,
            };
            l[0].adjust.insert(Channel::Roughness, adjust);
        });
        w.step();
        let start = std::time::Instant::now();
        until(&mut w, |a| !a.asset.dress.working());
        println!("{which:?}: first {first:?}, changed {:?}", start.elapsed());
    }
    // Many nodes on the canvas.
    w.state_mut().asset.change_worn(|l| {
        let one = l[0].graph.clone();
        while l[0].graph.nodes.len() < 200 {
            for node in &one.nodes {
                if matches!(node.op, Op::Output { .. }) {
                    continue;
                }
                let n = l[0].graph.nodes.len() as f32;
                let at = [n % 20.0 * 170.0, (n / 20.0).floor() * 150.0];
                l[0].graph.add(node.op.clone(), &node.inputs, at);
            }
        }
    });
    settle(&mut w);
    let nodes = w.state().asset.worn()[0].graph.nodes.len();
    let mut times: Vec<f64> = (0..200)
        .map(|i| {
            w.hover_at(egui::pos2(700.0 + i as f32, 800.0));
            let start = std::time::Instant::now();
            w.step();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{nodes} nodes: middle {:.2} ms, 99% {:.2} ms",
        times[100], times[197]
    );
}
