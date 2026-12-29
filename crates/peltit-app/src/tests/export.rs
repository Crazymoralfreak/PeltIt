// SPDX-License-Identifier: Apache-2.0

//! The way out: the check, the files for the engines, and their updates.

use std::path::{Path, PathBuf};

use peltit_engines::{Engine, Preset};
use peltit_graph::ImageKind;
use peltit_material::{Builtin, builtin};
use peltit_project::{Area, Export as How, Textures};
use peltit_texture::Image;

use super::*;
use crate::export::{Fix, Grade};

/// Every file below `dir`, by its path from there.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let short = path.strip_prefix(dir).unwrap();
                out.push(short.display().to_string().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

fn preset(engine: Engine) -> Preset {
    let mut known = Preset::known().into_iter();
    known.find(|p| p.engine == engine).unwrap()
}

fn dressed(dir: &Path) -> Harness<'static, PeltItApp> {
    let mut w = window_in(dir);
    open(&mut w, vec![model_file(dir, "model.glb", "crate_low.glb")]);
    small_maps(&mut w);
    let asset = &mut w.state_mut().asset;
    asset.put_on("Rust".into(), builtin(Builtin::Rust), Area::All);
    asset.history.change(|p| {
        p.set_textures(Textures {
            size: Some(64),
            ..Default::default()
        });
    });
    w.step();
    until(&mut w, |a| {
        !a.asset.unfinished() && !a.asset.dress.working()
    });
    w
}

fn export_to(w: &mut Harness<'_, PeltItApp>, engine: Engine, folder: PathBuf) {
    let how = How {
        preset: preset(engine),
        name: None,
        folder: Some(folder),
    };
    let asset = &mut w.state_mut().asset;
    asset.history.change(|p| p.set_export(Some(how)));
    write(w);
}

fn write(w: &mut Harness<'_, PeltItApp>) {
    let ctx = w.ctx.clone();
    w.state_mut().write_asset(&ctx, false);
    until(w, |a| a.asset.export.job.is_none());
    w.run_steps(3);
}

#[test]
fn each_engine_gets_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = dressed(dir.path());
    for (engine, wanted) in [
        (
            Engine::Unreal,
            vec![
                "Meshes/SM_crate.glb",
                "Textures/T_crate_D.png",
                "Textures/T_crate_N.png",
                "Textures/T_crate_ORM.png",
                "import_to_unreal.py",
            ],
        ),
        (
            Engine::UnityUrp,
            vec![
                "Editor/PeltItImporter.cs",
                "Models/crate.obj",
                "Textures/crate_BaseMap.png",
                "Textures/crate_MetallicSmoothness.png",
            ],
        ),
        (
            Engine::UnityHdrp,
            vec!["Editor/PeltItImporter.cs", "Models/crate.obj"],
        ),
        (
            Engine::Godot,
            vec!["meshes/crate.glb", "textures/crate_orm.png"],
        ),
    ] {
        let out = dir.path().join(format!("{engine:?}"));
        export_to(&mut w, engine, out.clone());
        let there = files(&out);
        for file in wanted {
            assert!(
                there.iter().any(|f| f == file),
                "{engine:?} {file}: {there:?}"
            );
        }
        let last = w.state().asset.export.last.as_ref().unwrap();
        assert_eq!((last.written, last.files.len()), (there.len(), there.len()));
        // The mesh can be read again and has a material to be dressed in.
        let mesh = last
            .files
            .iter()
            .find(|f| f.extension().is_some_and(|e| e == "glb" || e == "obj"));
        let read = peltit_mesh::load(mesh.unwrap(), None, &|| false);
        assert!(!read.unwrap().materials.is_empty());
    }
    let normal = |engine: &str, file: &str| {
        let path = dir.path().join(engine).join(file);
        Image::read(&path).unwrap()
    };
    // Unreal has the green channel the other way round.
    let (dx, gl) = (
        normal("Unreal", "Textures/T_crate_N.png"),
        normal("Godot", "textures/crate_normal.png"),
    );
    let sums = dx.data.chunks(3).zip(gl.data.chunks(3));
    assert!(sums.clone().all(|(a, b)| a[0].abs_diff(b[0]) <= 257));
    let mut sums = sums.map(|(a, b)| u32::from(a[1]) + u32::from(b[1]));
    assert!(sums.all(|s| s.abs_diff(65535) <= 514));
}

/// Only what changed is written, and nothing of others without a yes.
#[test]
fn files_follow_the_asset() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = dressed(dir.path());
    let out = dir.path().join("game");
    export_to(&mut w, Engine::Unreal, out.clone());
    write(&mut w);
    assert_eq!(w.state().asset.export.last.as_ref().unwrap().written, 0);

    // Models and textures can be dragged to another program.
    let last = w.state().asset.export.last.as_ref().unwrap();
    assert_eq!(last.for_dragging().len(), last.files.len() - 2);

    w.state_mut().asset.export.follow = true;
    let color = out.join("Textures/T_crate_D.png");
    let old = std::fs::read(&color).unwrap();
    let asset = &mut w.state_mut().asset;
    asset.change_worn(|l| l[0].graph = builtin(Builtin::ALL[0]));
    w.step();
    until(&mut w, |_| std::fs::read(&color).is_ok_and(|n| n != old));
    until(&mut w, |a| a.asset.export.job.is_none());
    let last = w.state().asset.export.last.as_ref().unwrap();
    assert!(last.written > 0 && last.written < last.files.len());

    // Someone else has painted on it.
    std::fs::write(&color, "mine").unwrap();
    let asset = &mut w.state_mut().asset;
    asset.change_worn(|l| l[0].graph = builtin(Builtin::Rust));
    w.step();
    until(&mut w, |a| a.asset.bake.overwrite.is_some());
    w.run_steps(3);
    w.get_by_label("Cancel").click();
    w.run_steps(3);
    assert!(!w.state().asset.export.follow);
    assert_eq!(std::fs::read(&color).unwrap(), b"mine");
}

#[test]
fn the_check_finds_and_mends() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let models = vec![
        model_file(dir.path(), "model.stl", "crate_high.stl"),
        model_file(dir.path(), "model.stl", "crate_low.stl"),
    ];
    open(&mut w, models);
    small_maps(&mut w);
    w.run();
    w.get_by_label("Export").click();
    w.run_steps(10);
    assert!(w.state().asset.export.open);
    w.get_by_label("The model has no UV");
    w.get_by_label("No maps are baked");
    w.get_by_label("Export as is");
    w.get_by_label("Fix all").click();
    w.step();
    until(&mut w, |a| {
        !a.asset.unfinished() && a.asset.fitting().is_some()
    });
    w.run_steps(10);
    let found = w.state().asset.findings(&How::default(), &w.state().tr);
    let bad: Vec<&str> = found
        .iter()
        // A repair is never made without a yes.
        .filter(|f| f.grade <= Grade::Warning && f.fix != Some(Fix::Repair))
        .map(|f| f.title.as_str())
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
    w.get_by_label("The maps are baked cleanly");

    // A picture whose name speaks against its kind.
    let picture = dir.path().join("iron_roughness.png");
    Image::new(4, 4, 1).write_png(&picture, false).unwrap();
    let mut graph = builtin(Builtin::Rust);
    graph.add(
        peltit_graph::Op::Image {
            path: picture,
            kind: ImageKind::Color,
        },
        &[],
        [0.0, 0.0],
    );
    let ctx = w.ctx.clone();
    let asset = &mut w.state_mut().asset;
    asset.put_on("Iron".into(), graph, Area::All);
    let found = asset.findings(
        &How::default(),
        &peltit_i18n::Localizer::new(peltit_i18n::Language::English),
    );
    let fix = found.iter().find_map(|f| match &f.fix {
        Some(fix @ Fix::Kinds(_)) => Some(fix.clone()),
        _ => None,
    });
    asset.mend(&ctx, &fix.unwrap());
    let layers = asset.history.now().materials();
    let mended = layers
        .iter()
        .flat_map(|l| &l.graph.nodes)
        .any(|n| matches!(&n.op, peltit_graph::Op::Image { kind, .. } if *kind == ImageKind::Grey));
    assert!(mended);
}

#[test]
fn a_preset_is_kept_and_a_bad_one_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = dressed(dir.path());
    let own = w.state().paths.as_ref().unwrap().engines_dir();
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("bad.toml"), "engine = 5").unwrap();
    w.state_mut().open_export();
    w.run_steps(5);
    w.state_mut().keep_preset();
    w.run_steps(5);
    let known = &w.state().asset.export.own;
    assert_eq!(known.iter().filter(|o| o.1.is_ok()).count(), 1);
    assert_eq!(known.iter().filter(|o| o.1.is_err()).count(), 1);
    assert_eq!(
        w.state().asset.export_how().preset.name,
        "Unreal Engine 5 2"
    );
}

#[test]
fn the_export_tour_writes_nothing() {
    for language in ["en", "ru"] {
        let mut w = window([1280.0, 800.0], settings(language, "light"));
        w.state_mut().start_tour(tour::Course::Export);
        w.run_steps(4);
        for step in 0..3 {
            assert_eq!(w.state().tour.as_ref().unwrap().step, step);
            // The light still moves to its place.
            w.run_steps(40);
            let target = w.state().tour.as_ref().unwrap().target().unwrap();
            let rect = tour::last_place(&w.ctx, target).unwrap();
            assert!(w.ctx.content_rect().intersects(rect), "{target:?} {rect}");
            if step == 1 {
                w.state_mut().asset.start_bake(false);
                w.step();
                until(&mut w, |a| !a.asset.unfinished());
            } else {
                click(&mut w, rect.center());
            }
            w.run_steps(5);
        }
        assert!(w.state().tour.is_none() && w.state().stash.is_none());
        assert!(w.state().settings.tours["export"].passed);
        assert!(w.state().asset.ask.is_none());
    }
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn export_pictures() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    for (name, language, theme) in [
        ("export-light", "en", "light"),
        ("export-dark", "ru", "dark"),
        ("export-details", "en", "dark"),
        ("export-good", "ru", "light"),
        ("export-tour", "en", "light"),
    ] {
        let settings = settings(language, theme);
        let mut w = Harness::builder()
            .with_size([1440.0, 900.0])
            .wgpu()
            .build_eframe(move |cc| {
                let mut app = PeltItApp::new(None, settings, None);
                app.asset.view.render = cc.wgpu_render_state.clone();
                app
            });
        let render = w.state().asset.view.render.clone();
        if name == "export-tour" {
            w.state_mut().start_tour(tour::Course::Export);
            w.run_steps(4);
            w.state_mut().asset.export.open = true;
        } else {
            let step = if name == "export-good" { 2 } else { 1 };
            w.state_mut().asset = sample::exported(render, step);
        }
        let how = How {
            folder: Some(PathBuf::from("D:/Games/Demo/Export")),
            ..Default::default()
        };
        let asset = &mut w.state_mut().asset;
        asset.history.change(|p| p.set_export(Some(how)));
        w.step();
        until(&mut w, |a| {
            !a.asset.unfinished() && !a.asset.dress.working()
        });
        w.run_steps(40);
        if name == "export-details" {
            w.get_by_label("Files and names").click();
            w.run_steps(40);
        }
        w.render()
            .unwrap()
            .save(out.join(format!("{name}.png")))
            .unwrap();
    }
}

/// Files for a check by hand inside of the engines: they go to the folder in
/// `PELTIT_OUT`.
#[test]
#[ignore = "writes files for the engines"]
fn export_for_engines() {
    let out = PathBuf::from(std::env::var("PELTIT_OUT").unwrap());
    let mut w = window([1440.0, 900.0], settings("en", "light"));
    w.state_mut().asset = sample::exported(None, 2);
    // The High-Poly beside it, to compare the relief with.
    let high = w.state().asset.model(Slot::High).unwrap().scene.clone();
    std::fs::create_dir_all(&out).unwrap();
    let extra = peltit_mesh::write::Extra::default();
    peltit_mesh::write::save_with(&out.join("high.glb"), &high, &extra).unwrap();
    let asset = &mut w.state_mut().asset;
    asset.history.change(|p| {
        p.set_levels(Some(peltit_project::Levels {
            shares: vec![0.5, 0.25],
            bake: true,
        }))
    });
    asset.start_bake(false);
    w.step();
    until(&mut w, |a| {
        !a.asset.unfinished() && !a.asset.dress.working()
    });
    for engine in Engine::ALL {
        export_to(&mut w, engine, out.join(format!("{engine:?}")));
        // The files of the last run are there.
        if w.state_mut().asset.bake.overwrite.take().is_some() {
            let ctx = w.ctx.clone();
            w.state_mut().write_asset(&ctx, true);
            until(&mut w, |a| a.asset.export.job.is_none());
        }
        assert!(w.state().asset.export.last.is_some());
    }

    // A model of two parts becomes one mesh.
    let mut pair = peltit_mesh::Scene::clone(&w.state().asset.model(Slot::Low).unwrap().scene);
    let mut second = pair.parts[0].clone();
    second.name = "second".into();
    second.points.iter_mut().for_each(|p| p.x += 2.0);
    pair.parts.push(second);
    let file = out.join("pair_low.glb");
    peltit_mesh::write::save_with(&file, &pair, &extra).unwrap();
    w.state_mut().asset = crate::asset::Asset::default();
    open(&mut w, vec![file]);
    let asset = &mut w.state_mut().asset;
    asset.put_on("Rust".into(), builtin(Builtin::Rust), Area::All);
    export_to(&mut w, Engine::Unreal, out.join("Unreal"));
    if w.state_mut().asset.bake.overwrite.take().is_some() {
        let ctx = w.ctx.clone();
        w.state_mut().write_asset(&ctx, true);
        until(&mut w, |a| a.asset.export.job.is_none());
    }
    assert!(w.state().asset.export.last.is_some());
}
