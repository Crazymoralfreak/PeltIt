// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use clap::Parser;
use peltit_texture::Image;
use serde_json::Value;

use super::*;
use crate::pictures::{Channel, channel};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

const CUBE: &str = "v -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n\
f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";

/// The end, and what came out on both ways.
fn call(folder: &Path, args: &str) -> (u8, String, String) {
    let words = args.split_whitespace().map(|w| {
        // `@` is the folder of the test.
        w.replace('@', &folder.display().to_string())
    });
    let cli = Cli::try_parse_from(std::iter::once("peltit".to_owned()).chain(words)).unwrap();
    let paths = Paths::portable_in(folder);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let end = run(cli.command, &paths, &mut out, &mut err);
    let text = |b| String::from_utf8(b).unwrap();
    (end, text(out), text(err))
}

fn cube() -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix("кирилл").tempdir().unwrap();
    std::fs::write(dir.path().join("box_low.obj"), CUBE).unwrap();
    std::fs::write(dir.path().join("box_high.obj"), CUBE).unwrap();
    dir
}

#[test]
fn a_bake_writes_maps_and_the_model_with_its_uv() {
    let dir = cube();
    let args = "bake --low @/box_low.obj --high @/box_high.obj -s 64 --padding 2 -m normal,ao --cpu --draft";
    // Without a UV there is nothing to bake to, and it is said what to do.
    let (end, _, err) = call(dir.path(), args);
    assert!(end == FAILED && err.contains("--unwrap"), "{err}");
    let args = format!("{args} --unwrap -o @/out --json");
    let (end, out, err) = call(dir.path(), &args);
    assert_eq!(end, DONE, "{out}{err}");
    let told: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(told["results"][0]["files"].as_array().unwrap().len(), 3);
    for file in ["box_Normal.png", "box_AO.png", "box.glb"] {
        assert!(dir.path().join("out").join(file).is_file(), "{file}");
    }
    // A second time they are in the way.
    assert_eq!(call(dir.path(), &args).0, FAILED);
    assert_eq!(call(dir.path(), &format!("{args} --replace")).0, DONE);
    let args = args.replace("@/out", "@/game") + " --preset unreal5";
    assert_eq!(call(dir.path(), &args).0, DONE);
    assert!(dir.path().join("game/Textures/T_box_N.png").is_file());
    let (end, _, err) = call(dir.path(), &args.replace("unreal5", "unity"));
    assert!(end == USAGE && err.contains("Unity HDRP"), "{err}");
}

#[test]
fn models_are_unwrapped_and_written_for_an_engine() {
    let dir = cube();
    let (end, out, err) = call(dir.path(), "unwrap @/box_low.obj -s 256 --padding 4");
    assert_eq!(end, DONE, "{err}");
    assert!(out.trim().ends_with("box_low_uv.glb"));
    let (_, out, _) = call(dir.path(), "info @/box_low_uv.glb @/box_low.obj --json");
    let told: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(told["files"][0]["uv"], true);
    assert_eq!(told["files"][1]["uv"], false);
    assert_eq!(told["files"][1]["triangles"], 12);
    let args = "export @/box_low_uv.glb --preset godot --material steel -s 64 -o @/game";
    let (end, out, err) = call(dir.path(), args);
    assert_eq!(end, DONE, "{err}");
    assert!(out.contains(".tres"), "{out}");
    let (end, _, err) = call(dir.path(), &args.replace("steel", "cheese"));
    assert!(end == USAGE && err.contains("Steel"));
}

#[test]
fn a_recipe_goes_through_a_folder() {
    let dir = cube();
    let (_, out, _) = call(dir.path(), "recipes");
    assert!(out.contains("Godot 4") && out.contains("From High-Poly"));
    let mut graph = peltit_project::Project::default();
    let source = peltit_project::Source {
        path: "x.obj".into(),
        more: Vec::new(),
        frame: None,
        repair: None,
        reduce: None,
    };
    graph.set_source(peltit_project::Slot::Low, Some(source));
    graph.set_export(Some(peltit_project::Export::default()));
    let recipe = peltit_project::Recipe::new("Mine", &graph, &[]);
    let folder = Paths::portable_in(dir.path()).recipes_dir();
    std::fs::create_dir_all(&folder).unwrap();
    recipe.save(&folder.join("mine.peltrecipe")).unwrap();
    let models = dir.path().join("models");
    std::fs::create_dir(&models).unwrap();
    std::fs::write(models.join("a.obj"), CUBE).unwrap();
    std::fs::write(models.join("broken.obj"), "v 1\nf 1 2 3").unwrap();
    let (end, out, err) = call(dir.path(), "run mine @/models -o @/out");
    assert_eq!(end, FAILED);
    assert!(
        out.contains("SM_a.glb") && err.contains("broken: "),
        "{out}{err}"
    );
    for (args, reason) in [
        ("run mine", "needs models"),
        ("run mine @/nowhere", "is not there"),
        ("run nothing @/models", "Mine"),
        ("run mine @/models -o @/models --watch", "is watched"),
        ("run mine @/models/a.obj -o @/out --watch", "needs a folder"),
    ] {
        let (end, _, err) = call(dir.path(), args);
        assert!(end == USAGE && err.contains(reason), "{args}: {err}");
    }
}

#[test]
fn a_photo_gives_maps_that_go_into_channels() {
    let dir = tempfile::tempdir().unwrap();
    let mut photo = Image::new(32, 32, 3);
    for (i, x) in photo.data.iter_mut().enumerate() {
        *x = (i * 2503 % 65536) as u16;
    }
    photo
        .write_png(&dir.path().join("wall.png"), false)
        .unwrap();
    let (end, out, err) = call(dir.path(), "texture @/wall.png --seamless -o @/maps");
    assert_eq!((end, out.lines().count()), (DONE, 6), "{err}");
    let args =
        "pack -r @/maps/wall_AO.png -g @/maps/wall_Roughness.png:r:invert -b 0.5 -o @/orm.tga";
    let (end, _, err) = call(dir.path(), args);
    assert_eq!(end, DONE, "{err}");
    let packed = Image::read(&dir.path().join("orm.tga")).unwrap();
    let rough = Image::read(&dir.path().join("maps/wall_Roughness.png")).unwrap();
    let (p, r) = (packed.pixel(5, 7), rough.pixel(5, 7));
    assert!(p[1].abs_diff(65535 - r[0]) < 300 && p[2].abs_diff(32768) < 300);
    assert_eq!(call(dir.path(), args).0, FAILED);
    assert_eq!(call(dir.path(), &args.replace(".tga", ".gif")).0, USAGE);
    assert_eq!(call(dir.path(), "info @/gone.png").0, FAILED);
}

#[test]
fn a_channel_is_read_as_it_is_typed() {
    let file = |path: &str, channel, invert| Channel::File {
        path: path.into(),
        channel,
        invert,
    };
    for (text, wanted) in [
        ("0.25", Channel::Value(0.25)),
        ("C:\\a.png", file("C:\\a.png", 0, false)),
        ("C:\\a.png:g", file("C:\\a.png", 1, false)),
        ("a.png:invert", file("a.png", 0, true)),
        ("a.png:b:invert", file("a.png", 2, true)),
    ] {
        assert_eq!(channel(text).unwrap(), wanted);
    }
    assert!(channel("2").is_err() && channel(":g").is_err());
}

#[test]
fn networks_are_listed_and_missed_with_a_hint() {
    let dir = cube();
    let (end, out, _) = call(dir.path(), "models --json");
    let told: Value = serde_json::from_str(&out).unwrap();
    let all = told["models"].as_array().unwrap();
    assert!(end == DONE && !all.is_empty());
    assert!(
        all.iter()
            .all(|m| m["installed"] == false && m["bytes"].as_u64() > Some(0))
    );
    let picture = dir.path().join("wood.png");
    Image::new(8, 8, 3).write_png(&picture, false).unwrap();
    let (end, _, err) = call(dir.path(), "upscale @/wood.png");
    assert!(end == FAILED && err.contains("peltit models"), "{err}");
    assert_eq!(call(dir.path(), "upscale @/wood.png -t 3").0, USAGE);
    assert_eq!(call(dir.path(), "models install nothing").0, USAGE);
    // It is told before the bake, not after it.
    let bake = "bake --low @/box_low.obj -m ao -s 64 --padding 2 --cpu --unwrap --denoise -o @/out";
    let (end, _, err) = call(dir.path(), bake);
    assert!(
        end == FAILED && err.contains("Denoise is not installed"),
        "{err}"
    );
}
