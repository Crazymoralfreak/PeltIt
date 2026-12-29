// SPDX-License-Identifier: Apache-2.0

use std::fs;
use std::io::Write as _;
use std::path::Path;

use peltit_graph::{Engine, Noise};
use peltit_texture::Image;

use super::*;

fn image(path: &Path, color: &[u16]) {
    let mut image = Image::new(8, 8, color.len() as u8);
    image
        .data
        .chunks_mut(color.len())
        .for_each(|p| p.copy_from_slice(color));
    image.write_png(path, true).unwrap();
}

/// The colour of each channel of a material, from 0 to 1.
fn seen(material: &Material) -> std::collections::BTreeMap<Channel, Vec<f32>> {
    let maps = Engine::default()
        .maps(&material.graph, 16, &|| true)
        .unwrap();
    let one = |m: &Image| {
        m.pixel(5, 5)
            .iter()
            .map(|v| f32::from(*v) / 65535.0)
            .collect()
    };
    maps.iter().map(|(c, m)| (*c, one(m))).collect()
}

fn near(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.004)
}

#[test]
fn names_tell_what_a_file_is_for() {
    let cases = [
        ("Bricks066_2K_Color", "bricks066", Role::BaseColor),
        ("Bricks066_2K_NormalGL", "bricks066", Role::NormalGl),
        ("Bricks066_2K-PNG_NormalDX", "bricks066 png", Role::NormalDx),
        ("rusty_metal_nor_gl_4k", "rusty metal", Role::NormalGl),
        ("rusty_metal_arm_4k", "rusty metal", Role::Orm),
        ("rusty_metal_rough_4k", "rusty metal", Role::Roughness),
        ("T_Rock_D", "t rock", Role::BaseColor),
        ("T_Rock_N", "t rock", Role::Normal),
        ("T_Rock_ORM", "t rock", Role::Orm),
        ("Crate_OcclusionRoughnessMetallic", "crate", Role::Orm),
        ("Wood_AmbientOcclusion", "wood", Role::Ao),
        ("Wood_BaseColor", "wood", Role::BaseColor),
        ("Panel_MetallicSmoothness", "panel", Role::MetalSmooth),
        ("Panel_MaskMap", "panel", Role::MaskMap),
        ("Стена_Roughness", "стена", Role::Roughness),
        ("holiday", "holiday", Role::Unused),
        ("d", "d", Role::Unused),
    ];
    for (stem, set, role) in cases {
        assert_eq!(guess(stem), (set.to_owned(), role), "{stem}");
    }
}

#[test]
fn a_folder_of_maps_becomes_materials() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("набор");
    fs::create_dir(&from).unwrap();
    image(&from.join("Rock_BaseColor.png"), &[60000, 30000, 10000]);
    image(&from.join("Rock_ORM.png"), &[50000, 20000, 65535]);
    image(&from.join("Rock_NormalGL.png"), &[32768, 40000, 60000]);
    image(&from.join("Rock_NormalDX.png"), &[32768, 25535, 60000]);
    image(&from.join("Wall_Color.png"), &[1000, 2000, 3000]);
    image(&from.join("Wall_Gloss.png"), &[65535]);
    let library = Library::new(dir.path().join("library"));
    let drafts = import(&library, &from).unwrap();
    assert_eq!(drafts.len(), 2);
    let entries: Vec<Entry> = drafts
        .into_iter()
        .map(|d| library.add(d).unwrap())
        .collect();
    let rock = seen(&entries[0].material);
    assert_eq!(entries[0].material.name, "Rock");
    assert!(near(&rock[&Channel::Ao], &[50000.0 / 65535.0]));
    assert!(near(&rock[&Channel::Roughness], &[20000.0 / 65535.0]));
    assert!(near(&rock[&Channel::Metallic], &[1.0]));
    // The one for OpenGL was taken.
    assert!(near(&rock[&Channel::Normal][1..2], &[40000.0 / 65535.0]));
    assert!(near(
        &seen(&entries[1].material)[&Channel::Roughness],
        &[0.0]
    ));
    // The library needs nothing of the folder.
    fs::remove_dir_all(&from).unwrap();
    assert_eq!(library.list(), entries);
    assert_eq!(seen(&library.list()[0].material), rock);
}

#[test]
fn a_material_goes_to_others_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("a_Color.png");
    image(&picture, &[9000, 8000, 7000]);
    let library = Library::new(dir.path().join("one"));
    let mut draft = import(&library, &picture).unwrap().remove(0);
    draft.material.name = "con / ../Ржавчина".to_owned();
    draft.material.tags = vec!["metal".to_owned()];
    let mut entry = library.add(draft).unwrap();
    assert_eq!(entry.folder.parent(), Some(library.root()));
    // A change with an image from elsewhere brings it along.
    let other = dir.path().join("a_Rough.png");
    image(&other, &[30000]);
    let kind = ImageKind::Grey;
    let node = Op::Image {
        path: other.clone(),
        kind,
    };
    let node = entry.material.graph.add(node, &[], [0.0; 2]);
    let end = Op::Output {
        channel: Channel::Roughness,
    };
    entry.material.graph.add(end, &[Some(node)], [0.0; 2]);
    let entry = library.save(&entry).unwrap();
    fs::remove_file(&other).unwrap();
    let file = dir.path().join("share.peltmat");
    Library::export(&entry, &file).unwrap();
    let second = Library::new(dir.path().join("two"));
    let copy = second.import(&file).unwrap();
    assert_eq!(copy.material.name, entry.material.name);
    assert_eq!(copy.material.tags, entry.material.tags);
    assert_eq!(seen(&copy.material), seen(&entry.material));
    library.remove(&entry).unwrap();
    assert!(library.list().is_empty() && library.remove(&entry).is_err());
    assert_eq!(fs::read_dir(library.root()).unwrap().count(), 0);
}

fn archive(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn archives_cannot_write_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("p.png");
    image(&picture, &[5000, 5000, 5000]);
    let bytes = fs::read(&picture).unwrap();
    let file = dir.path().join("Кирпич.zip");
    let library = Library::new(dir.path().join("deep").join("library"));
    archive(
        &file,
        &[
            ("../../out_Color.png", &bytes),
            ("..\\..\\back_Color.png", &bytes),
            ("/root_Color.png", &bytes),
            ("sub/Brick_Color.png", &bytes),
            ("sub/run.exe", b"MZ"),
        ],
    );
    let drafts = import(&library, &file).unwrap();
    assert!(
        drafts
            .iter()
            .any(|d| d.material.graph.output(Channel::BaseColor).is_some())
    );
    for draft in drafts {
        library.add(draft).unwrap();
    }
    // Only the library, the archive and the picture are there.
    let count = |p: &Path| fs::read_dir(p).unwrap().count();
    assert_eq!((count(dir.path()), count(&dir.path().join("deep"))), (3, 1));
    let hidden = |e: &fs::DirEntry| e.file_name().to_string_lossy().starts_with('.');
    assert!(
        !fs::read_dir(library.root())
            .unwrap()
            .flatten()
            .any(|e| hidden(&e))
    );

    // A material that asks for a file of the user.
    let stolen = br#"{"format":1,"name":"x","graph":{"nodes":[
        {"id":1,"op":"image","path":"../secret.png","kind":"color"}]}}"#;
    let newer = br#"{"format":9,"name":"x"}"#;
    let bad = dir.path().join("bad.peltmat");
    archive(&bad, &[("material.json", stolen)]);
    assert!(matches!(library.import(&bad), Err(Error::Damaged(_))));
    archive(&bad, &[("material.json", newer)]);
    assert!(matches!(library.import(&bad), Err(Error::Newer)));
    fs::write(&bad, b"PK nothing").unwrap();
    assert!(library.import(&bad).is_err());
    let painter = dir.path().join("a.spsm");
    assert!(matches!(import(&library, &painter), Err(Error::Painter)));
}

#[test]
fn materialx_is_read_and_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("tex")).unwrap();
    image(&dir.path().join("tex/col.png"), &[40000, 20000, 10000]);
    image(&dir.path().join("tex/nor.png"), &[32768, 32768, 65535]);
    let text = r#"<?xml version="1.0"?>
<materialx version="1.39" fileprefix="tex/">
  <nodegraph name="NG">
    <tiledimage name="col" type="color3">
      <input name="file" type="filename" value="col.png"/>
      <input name="uvtiling" type="vector2" value="3, 2"/>
    </tiledimage>
    <image name="nor" type="vector3"><input name="file" type="filename" value="nor.png"/></image>
    <normalmap name="nm" type="vector3"><input name="in" type="vector3" nodename="nor"/></normalmap>
    <fractal3d name="odd" type="float"/>
    <constant name="half" type="float"><input name="value" type="float" value="0.5"/></constant>
    <invert name="inv" type="float"><input name="in" type="float" nodename="metal"/></invert>
    <constant name="metal" type="float"><input name="value" type="float" value="0.25"/></constant>
    <output name="c" type="color3" nodename="col"/>
    <output name="n" type="vector3" nodename="nm"/>
    <output name="o" type="float" nodename="odd"/>
    <output name="m" type="float" nodename="inv"/>
  </nodegraph>
  <standard_surface name="SR" type="surfaceshader">
    <input name="base_color" type="color3" nodegraph="NG" output="c"/>
    <input name="metalness" type="float" nodegraph="NG" output="m"/>
    <input name="specular_roughness" type="float" nodegraph="NG" output="o"/>
    <input name="normal" type="vector3" nodegraph="NG" output="n"/>
    <input name="emission_color" type="color3" value="1, 1, 1"/>
  </standard_surface>
  <surfacematerial name="Bronze" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="SR"/>
  </surfacematerial>
</materialx>"#;
    let path = dir.path().join("a.mtlx");
    fs::write(&path, text).unwrap();
    let library = Library::new(dir.path().join("library"));
    let draft = import(&library, &path).unwrap().remove(0);
    assert_eq!(draft.material.name, "Bronze");
    assert_eq!(draft.lost, [Loss::Node("fractal3d".to_owned())]);
    let seen = seen(&library.add(draft).unwrap().material);
    let keys: Vec<Channel> = seen.keys().copied().collect();
    assert_eq!(
        keys,
        [Channel::BaseColor, Channel::Metallic, Channel::Normal]
    );
    assert!(near(&seen[&Channel::Metallic], &[0.75]));
    assert!(near(&seen[&Channel::BaseColor][..1], &[40000.0 / 65535.0]));

    // Circles, paths out of the folder, and what is no XML.
    let circle = text.replace(r#"nodename="metal"/>"#, r#"nodename="inv"/>"#);
    fs::write(&path, circle).unwrap();
    let draft = import(&library, &path).unwrap().remove(0);
    assert!(draft.lost.contains(&Loss::Node("invert".to_owned())));
    fs::write(
        &path,
        text.replace("value=\"col.png\"", "value=\"../../col.png\""),
    )
    .unwrap();
    let draft = import(&library, &path).unwrap().remove(0);
    assert_eq!(draft.lost[0], Loss::Image("tex/../../col.png".to_owned()));
    for text in [
        "",
        "<a",
        "<!DOCTYPE a [<!ENTITY b 'c'>]><a>&b;</a>",
        "<materialx/>",
    ] {
        fs::write(&path, text).unwrap();
        assert!(import(&library, &path).is_err(), "{text}");
    }
}

#[test]
fn materials_of_gltf_come_along() {
    let dir = tempfile::tempdir().unwrap();
    image(&dir.path().join("mr.png"), &[0, 30000, 65535]);
    let text = r#"{"asset":{"version":"2.0"},
      "images":[{"uri":"mr.png"}],"textures":[{"source":0}],
      "materials":[
        {"name":"Steel","pbrMetallicRoughness":{"baseColorFactor":[0.5,0.5,0.5,1],
          "metallicRoughnessTexture":{"index":0}}},
        {"emissiveFactor":[1,0,0],"pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":0.3}}]}"#;
    let path = dir.path().join("a.gltf");
    fs::write(&path, text).unwrap();
    let library = Library::new(dir.path().join("library"));
    let mut drafts = import(&library, &path).unwrap();
    assert_eq!(drafts.len(), 2);
    let plain = drafts.pop().unwrap();
    assert_eq!(plain.material.name, "Material 2");
    let plain = seen(&plain.material);
    assert!(near(&plain[&Channel::Roughness], &[0.3]));
    assert!(near(&plain[&Channel::Emissive], &[1.0, 0.0, 0.0]));
    let steel = seen(&library.add(drafts.remove(0)).unwrap().material);
    assert!(near(&steel[&Channel::Roughness], &[30000.0 / 65535.0]));
    assert!(near(&steel[&Channel::Metallic], &[1.0]));
    assert!(near(&steel[&Channel::BaseColor], &[0.7354; 3]));
    assert!(!steel.contains_key(&Channel::Ao));
    fs::write(&path, text.replace("mr.png", "../mr.png")).unwrap();
    assert!(import(&library, &path).is_err());
}

#[test]
fn a_ball_shows_the_material() {
    let mut graph = Graph::default();
    let red = Op::Color {
        color: [0.8, 0.1, 0.1],
    };
    let red = graph.add(red, &[], [0.0; 2]);
    let end = Op::Output {
        channel: Channel::BaseColor,
    };
    graph.add(end, &[Some(red)], [0.0; 2]);
    let noise = Op::Noise {
        noise: Noise::Perlin,
        scale: 4,
        octaves: 2,
        rough: 0.5,
        seed: 1,
    };
    let noise = graph.add(noise, &[], [0.0; 2]);
    let end = Op::Output {
        channel: Channel::Roughness,
    };
    graph.add(end, &[Some(noise)], [0.0; 2]);
    let maps = Engine::default().maps(&graph, 64, &|| true).unwrap();
    let pixels = ball(&maps, 64);
    let at = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..][..4];
    assert_eq!(at(0, 0)[3], 0);
    assert_eq!(at(32, 32)[3], 255);
    assert!(at(32, 40)[0] > at(32, 40)[2] + 60, "{:?}", at(32, 40));
}

fn coloured(color: [f32; 3]) -> Graph {
    let mut graph = Graph::default();
    let from = graph.add(Op::Color { color }, &[], [0.0; 2]);
    let end = Op::Output {
        channel: Channel::BaseColor,
    };
    graph.add(end, &[Some(from)], [0.0; 2]);
    graph
}

fn plain_wear(
    engine: &mut Engine,
    layers: &[Layer<'_>],
    scene: &peltit_mesh::Scene,
    square: Square,
    has: &dyn Fn(peltit_graph::Baked) -> bool,
) -> Result<peltit_graph::Maps, Trouble> {
    let tools = Tools {
        engine,
        studio: &mut Studio::default(),
        has,
        go_on: &|| true,
        stage: None,
    };
    wear(tools, layers, scene, square)
}

#[test]
fn each_part_wears_its_own_material_over_the_baked_maps() {
    use glam::Vec2;
    use peltit_graph::Baked;
    // Two islands: the left third and the right third of the map.
    let quad = |x: f32| {
        let at = |u: f32, v: f32| Vec2::new(x + u * 0.3, 0.1 + v * 0.8);
        let (a, b, c, d) = (at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0));
        vec![[a, b, c], [a, c, d]]
    };
    let part = peltit_mesh::Part {
        uvs: [quad(0.1), quad(0.6)].concat(),
        ..Default::default()
    };
    let scene = peltit_mesh::Scene {
        parts: vec![part],
        ..Default::default()
    };
    let (red, blue) = (coloured([1.0, 0.0, 0.0]), coloured([0.0, 0.0, 1.0]));
    let right = |_: u32, t: u32| t >= 2;
    let look = Look::default();
    let mut adjust = std::collections::BTreeMap::new();
    let layer = |graph, on| Layer {
        adjust: &adjust,
        graph,
        times: [1, 1],
        offset: [0.0; 2],
        on,
        look: &look,
    };
    let layers = [layer(&red, None), layer(&blue, Some(&right))];
    let mut engine = Engine::default();
    let mut shadow = Image::new(8, 8, 1);
    shadow.data.fill(20000);
    let baked = std::iter::once((Baked::Ao, (1, std::sync::Arc::new(shadow))));
    engine.set_baked(baked.collect());
    let has = |b| b == Baked::Ao;
    let maps = plain_wear(&mut engine, &layers, &scene, (0, 100, 4), &has).unwrap();
    let base = &maps[&Channel::BaseColor];
    assert_eq!(base.pixel(20, 50), [65535, 0, 0]);
    assert_eq!(base.pixel(75, 50), [0, 0, 65535]);
    // The edge goes on a little beyond the island, and no further.
    assert_eq!(base.pixel(58, 50), [0, 0, 65535]);
    assert_eq!(base.pixel(52, 50), [65535, 0, 0]);
    assert_eq!(maps[&Channel::Ao].pixel(75, 50), [20000]);
    assert_eq!(maps.len(), Channel::ALL.len());
    // Without one below, the rest is plain.
    let maps = plain_wear(&mut engine, &layers[1..], &scene, (0, 100, 0), &has).unwrap();
    let base = &maps[&Channel::BaseColor];
    assert_eq!(base.pixel(20, 50), [32768; 3]);
    assert_eq!(base.pixel(75, 50), [0, 0, 65535]);
    // Half as strong and upside down, which is then under the shadow.
    let changed = Adjust {
        strength: 0.5,
        invert: true,
    };
    adjust.insert(Channel::BaseColor, changed);
    let layers = [Layer {
        adjust: &adjust,
        graph: &red,
        times: [2, 1],
        offset: [0.5, 0.0],
        on: None,
        look: &look,
    }];
    let maps = plain_wear(&mut engine, &layers, &scene, (0, 16, 0), &has).unwrap();
    assert_eq!(maps[&Channel::BaseColor].pixel(3, 3), [0, 32768, 32768]);
    adjust.clear();
    let layer = |graph, on| Layer {
        adjust: &adjust,
        graph,
        times: [1, 1],
        offset: [0.0; 2],
        on,
        look: &look,
    };
    // A fault names its layer.
    let mut broken = blue.clone();
    let end = Op::Output {
        channel: Channel::Roughness,
    };
    let map = Baked::Thickness;
    let from = broken.add(Op::Baked { map }, &[], [0.0; 2]);
    broken.add(end, &[Some(from)], [0.0; 2]);
    let layers = [layer(&red, None), layer(&broken, Some(&right))];
    let trouble = plain_wear(&mut engine, &layers, &scene, (0, 16, 0), &has).unwrap_err();
    assert_eq!(trouble.layer, 1);
}

#[test]
fn every_material_of_the_program_is_sound() {
    let mut engine = Engine::default();
    let mut sheet = Image::new(5 * 160, 3 * 160, 4);
    for (i, which) in Builtin::ALL.into_iter().enumerate() {
        let graph = builtin(which);
        assert_eq!(graph.check(), Ok(()), "{which:?}");
        assert!(graph.output(Channel::BaseColor).is_some());
        let image = picture(&mut engine, &graph, 160, &|| true).unwrap();
        let (left, top) = (i % 5 * 160, i / 5 * 160);
        for y in 0..160 {
            let to = ((top + y) * 800 + left) * 4;
            let from = &image.data[y * 640..][..640];
            sheet.data[to..to + 640].copy_from_slice(from);
        }
    }
    if let Some(folder) = std::env::var_os("PELTIT_PICTURES") {
        let file = Path::new(&folder).join("materials.png");
        sheet.write_png(&file, false).unwrap();
    }
}

#[test]
fn channels_are_packed_as_engines_want_them() {
    let mut maps = peltit_graph::Maps::new();
    let mut put = |channel, value: u16| {
        let mut image = Image::new(4, 4, 1);
        image.data.fill(value);
        maps.insert(channel, std::sync::Arc::new(image));
    };
    put(Channel::Ao, 60000);
    put(Channel::Roughness, 20000);
    put(Channel::Metallic, 5000);
    let [orm, mrao, mrae, mask, smooth] = Scheme::known();
    let first = |s: &Scheme| s.pack(&maps).unwrap().pixel(1, 1).to_vec();
    assert_eq!(first(&orm), [60000, 20000, 5000]);
    assert_eq!(first(&mrao), [5000, 20000, 60000]);
    assert_eq!(first(&mrae), [5000, 20000, 60000, 0]);
    assert_eq!(first(&mask), [5000, 60000, 0, 45535]);
    assert_eq!(first(&smooth), [5000, 5000, 5000, 45535]);
    assert!(Scheme::known().iter().all(Scheme::is_sound));
    let bad = Scheme {
        name: "../x".to_owned(),
        ..orm
    };
    assert!(!bad.is_sound());
}

#[test]
fn a_set_in_an_archive_can_be_looked_over() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("p.png");
    image(&picture, &[5000, 5000, 5000]);
    let bytes = fs::read(&picture).unwrap();
    let file = dir.path().join("Плитка.zip");
    archive(&file, &[("a_Color.png", &bytes), ("a_Rough.png", &bytes)]);
    let library = Library::new(dir.path().join("library"));
    let mut found = look(&library, &[file]).unwrap().unwrap();
    assert_eq!(found.sets[0].name, "Плитка");
    let role = &mut found.sets[0].files[1].role;
    assert_eq!(std::mem::replace(role, Role::Ao), Role::Roughness);
    let entry = library.add(found.sets[0].draft()).unwrap();
    drop(found);
    let channels: Vec<Channel> = seen(&entry.material).into_keys().collect();
    assert_eq!(channels, [Channel::BaseColor, Channel::Ao]);
    assert_eq!(fs::read_dir(library.root()).unwrap().count(), 1);
}

/// Stands in for the program of Adobe: writes maps where it is started, and
/// what it was asked for.
#[cfg(any(windows, unix))]
fn fake(dir: &Path, picture: &Path, wait: bool) -> PathBuf {
    let picture = picture.display();
    #[cfg(windows)]
    let (name, text) = (
        "sbsrender.cmd",
        if wait {
            "@ping -n 60 127.0.0.1 > nul".to_owned()
        } else {
            format!(
                "@if %1==info echo PRESET Wet\r\n@if %1==info exit /b 0\r\n@copy /y \"{picture}\" g_basecolor.png > nul\r\n@copy /y \"{picture}\" g_roughness.png > nul\r\n@echo %* > ..\\..\\args.txt\r\n"
            )
        },
    );
    #[cfg(unix)]
    let (name, text) = (
        "sbsrender",
        if wait {
            "#!/bin/sh\nexec sleep 60\n".to_owned()
        } else {
            format!(
                "#!/bin/sh\nif [ \"$1\" = info ]; then echo PRESET Wet; exit 0; fi\ncp '{picture}' g_basecolor.png\ncp '{picture}' g_roughness.png\necho \"$@\" > ../../args.txt\n"
            )
        },
    );
    let file = dir.join(name);
    fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    file
}

#[test]
fn a_substance_is_rendered_by_the_tool_of_the_user() {
    use crate::substance::{Wanted, describe, find, render};
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("p.png");
    image(&picture, &[5000, 5000, 5000]);
    let tool = fake(dir.path(), &picture, false);
    let library = Library::new(dir.path().join("library"));
    let file = dir.path().join("Wet stone.sbsar");
    fs::write(&file, "x").unwrap();
    assert_eq!(find("sbsrender", Some(&tool)), Some(tool.clone()));
    let told = describe(&library, &file, Some(&tool), &|| true).unwrap();
    assert!(told.contains("PRESET Wet"), "{told}");
    let how = Wanted {
        size: 1024,
        preset: "Wet".to_owned(),
        values: vec!["dirt@0.5".to_owned()],
    };
    let found = render(&library, &file, Some(&tool), &how, &|| true).unwrap();
    assert_eq!(found.sets.len(), 1);
    assert_eq!(found.sets[0].name, "Wet stone");
    let roles: Vec<Role> = found.sets[0].files.iter().map(|f| f.role).collect();
    assert_eq!(roles, [Role::BaseColor, Role::Roughness]);
    let args = fs::read_to_string(dir.path().join("library/args.txt")).unwrap();
    for part in ["$outputsize@10,10", "dirt@0.5", "--use-preset", "Wet"] {
        assert!(args.contains(part), "{args}");
    }
    drop(found);

    // One that never ends is stopped at once.
    let slow = fake(dir.path(), &picture, true);
    let start = std::time::Instant::now();
    let go_on = || start.elapsed().as_millis() < 200;
    let stopped = render(&library, &file, Some(&slow), &how, &go_on);
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
    assert!(start.elapsed().as_secs() < 10);
}

/// Damaged files give an error or a sound material, never a panic.
/// `PELTIT_FUZZ` sets the number of rounds.
#[test]
fn damaged_files_do_no_harm() {
    let rounds: u64 = std::env::var("PELTIT_FUZZ")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(400);
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("p_Color.png");
    image(&picture, &[5000, 5000, 5000]);
    let library = Library::new(dir.path().join("library"));
    let entry = library
        .add(import(&library, &picture).unwrap().remove(0))
        .unwrap();
    let own = dir.path().join("a.peltmat");
    Library::export(&entry, &own).unwrap();
    let own = fs::read(&own).unwrap();
    let json = {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&own)).unwrap();
        std::io::read_to_string(zip.by_name("material.json").unwrap()).unwrap()
    };
    let mtlx = r#"<materialx version="1.39"><nodegraph name="N">
        <constant name="a" type="float"><input name="value" type="float" value="0.5"/></constant>
        <mix name="m" type="float"><input name="fg" type="float" nodename="a"/>
        <input name="bg" type="float" value="0.1"/><input name="mix" type="float" nodename="a"/></mix>
        <output name="o" type="float" nodename="m"/></nodegraph>
        <open_pbr_surface name="S" type="surfaceshader">
        <input name="base_metalness" type="float" nodegraph="N" output="o"/>
        <input name="base_color" type="color3" value="1, 0.5, 0"/></open_pbr_surface></materialx>"#;
    let gltf = r#"{"asset":{"version":"2.0"},"materials":[{"name":"M","pbrMetallicRoughness":
        {"baseColorFactor":[1,0.5,0,1],"metallicFactor":0.5,"baseColorTexture":{"index":0}}}],
        "textures":[{"source":0}],"images":[{"uri":"p_Color.png"}]}"#;
    let samples: [(&str, Vec<u8>); 5] = [
        ("peltmat", own.clone()),
        ("json", json.into_bytes()),
        ("mtlx", mtlx.into()),
        ("gltf", gltf.into()),
        ("zip", own),
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below.max(1) as u64) as usize
    };
    for round in 0..rounds {
        let (kind, whole) = &samples[round as usize % samples.len()];
        let mut bytes = whole.clone();
        for _ in 0..=random(4) {
            let at = random(bytes.len());
            match random(4) {
                0 => bytes[at] = random(256) as u8,
                1 => bytes[at] ^= 1 << random(8),
                2 => bytes.truncate(at.max(1)),
                _ => {
                    let end = (at + random(24)).min(bytes.len());
                    let piece = bytes[at..end].to_vec();
                    let to = random(bytes.len());
                    bytes.splice(to..to, piece);
                }
            }
        }
        // The text of a material inside of a sound archive.
        let file = if *kind == "json" {
            let file = dir.path().join("x.peltmat");
            archive(&file, &[("material.json", &bytes)]);
            file
        } else {
            let file = dir.path().join(format!("x.{kind}"));
            fs::write(&file, &bytes).unwrap();
            file
        };
        if file.extension().is_some_and(|e| e == "peltmat") {
            if let Ok(entry) = library.import(&file) {
                assert!(entry.material.graph.check().is_ok());
                library.remove(&entry).unwrap();
            }
        } else if let Ok(drafts) = import(&library, &file) {
            for draft in drafts {
                assert!(draft.material.graph.check().is_ok());
            }
        }
    }
    // Nothing is left lying about.
    assert_eq!(fs::read_dir(library.root()).unwrap().count(), 1);
}

/// A square metre whose map is all of it.
fn board() -> peltit_mesh::Scene {
    use glam::{Vec2, Vec3};
    let at = |x: f32, y: f32| (Vec3::new(x, y, 0.0), Vec2::new(x, 1.0 - y));
    let all = [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)];
    let part = peltit_mesh::Part {
        points: all.map(|a| a.0).to_vec(),
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        uvs: vec![
            [all[0].1, all[1].1, all[2].1],
            [all[0].1, all[2].1, all[3].1],
        ],
        ..Default::default()
    };
    peltit_mesh::Scene {
        parts: vec![part],
        ..Default::default()
    }
}

fn dash(from: [f32; 2], to: [f32; 2], ink: peltit_paint::Ink) -> peltit_paint::Mark {
    use glam::Vec3;
    use peltit_paint::{Brush, Mark, Point, What};
    let point = |[x, y]: [f32; 2]| Point::new(Vec3::new(x, y, 0.0), Vec3::Z);
    let brush = Brush {
        radius: 0.1,
        hard: 0.5,
        ..Brush::default()
    };
    Mark {
        what: What::Stroke {
            brush,
            paths: vec![vec![point(from), point(to)]],
            up: Vec3::Y,
            curve: None,
        },
        erase: false,
        ink,
        seed: 1,
    }
}

#[test]
fn a_painted_layer_shows_where_the_brush_was_and_the_stage_agrees() {
    use peltit_paint::{Ink, Marks};
    let (red, blue) = (coloured([1.0, 0.0, 0.0]), coloured([0.0, 0.0, 1.0]));
    let adjust = std::collections::BTreeMap::new();
    let scene = board();
    let ink = Ink {
        color: Some([0.0, 1.0, 0.0]),
        height: Some(0.9),
        ..Ink::default()
    };
    let across = dash([0.2, 0.5], [0.8, 0.5], Ink::default());
    let base = Look::default();
    let none = Graph::default();
    let top = Look {
        marks: Marks::default().with(dash([0.5, 0.2], [0.5, 0.8], ink)),
        strength: 0.8,
        mode: peltit_graph::Mode::Screen,
        ..Look::painted(true)
    };
    for blur in [0.0, 20.0] {
        let mut look = Look::painted(false);
        look.mask = Some(Mask {
            blur,
            ..Mask::default()
        });
        let run = |look: &Look, stage: Option<&mut Stage>| {
            let layer = |graph, look| Layer {
                graph,
                times: [1, 1],
                offset: [0.0; 2],
                adjust: &adjust,
                on: None,
                look,
            };
            let layers = [layer(&red, &base), layer(&blue, look), layer(&none, &top)];
            let tools = Tools {
                engine: &mut Engine::default(),
                studio: &mut Studio::default(),
                has: &|_| false,
                go_on: &|| true,
                stage: stage.map(|s| (1, s)),
            };
            wear(tools, &layers, &scene, (0, 256, 8)).unwrap()
        };
        let mut stage = Stage::default();
        let before = run(&look, Some(&mut stage));
        assert_eq!(before[&Channel::BaseColor].pixel(60, 128), [65535, 0, 0]);
        // Drawn on the stage piece by piece.
        let mut empty = across.clone();
        let peltit_paint::What::Stroke { paths, .. } = &mut empty.what else {
            unreachable!()
        };
        let points = std::mem::take(paths).remove(0);
        stage.open(&empty);
        let mut changed = stage.grow(&[points[..1].to_vec()], false);
        changed.extend(stage.grow(&[points[1..].to_vec()], false));
        changed.extend(stage.close(&std::sync::Arc::new(across.clone())));
        look.marks = look.marks.with(across.clone());
        let after = run(&look, None);
        let blue_there = after[&Channel::BaseColor].pixel(60, 128);
        assert!(
            blue_there[2] > 60000 && blue_there[0] < 6000,
            "{blue_there:?}"
        );
        // The green dash is over both, and leans the normals at its edge.
        assert!(after[&Channel::BaseColor].pixel(128, 80)[1] > 50000);
        let lean = after[&Channel::Normal].pixel(128 - 20, 80)[0];
        assert!(lean < 30000, "{lean}");
        assert!(after[&Channel::Normal].pixel(128 + 20, 80)[0] > 35000);
        let wrong = |stage: &Stage, maps: &peltit_graph::Maps| {
            let mut most = 0;
            for y in (0..256).step_by(64) {
                for x in (0..256).step_by(64) {
                    let (side, shown) = stage.pixels(&Patch { tile: 0, x, y }).unwrap();
                    for (i, p) in shown[0].chunks(4).enumerate() {
                        let (px, py) = (x + i as u32 % side, y + i as u32 / side);
                        for (a, b) in p.iter().zip(maps[&Channel::BaseColor].pixel(px, py)) {
                            most = most.max((i32::from(*a) - i32::from(*b) / 257).abs());
                        }
                    }
                }
            }
            most
        };
        assert!(wrong(&stage, &after) <= 1, "blur {blur}");
        // Every block that is not told to be new is as it was.
        for y in (0..256).step_by(64) {
            for x in (0..256).step_by(64) {
                let patch = Patch { tile: 0, x, y };
                if !changed.contains(&patch) {
                    let i = (x + 5, y + 5);
                    let maps = (&before[&Channel::BaseColor], &after[&Channel::BaseColor]);
                    assert_eq!(maps.0.pixel(i.0, i.1), maps.1.pixel(i.0, i.1));
                }
            }
        }
        assert!(!stage.go_to(&Marks::default()).is_empty());
        assert!(wrong(&stage, &before) <= 1);
        assert_eq!(stage.end().len(), 1);
    }
}

#[test]
fn a_smart_mask_and_modes_do_what_they_say() {
    use peltit_graph::{Baked, Mode};
    let (red, blue) = (coloured([1.0, 0.0, 0.0]), coloured([0.0, 0.0, 1.0]));
    let adjust = std::collections::BTreeMap::new();
    let scene = board();
    let mut engine = Engine::default();
    let mut curved = Image::new(64, 64, 1);
    for (i, v) in curved.data.iter_mut().enumerate() {
        *v = if i % 64 < 8 { 60000 } else { 32768 };
    }
    let baked = std::iter::once((Baked::Curvature, (1, std::sync::Arc::new(curved))));
    engine.set_baked(baked.collect());
    let mut run = |look: Look| {
        let base = Look::default();
        let layer = |graph, look| Layer {
            graph,
            times: [1, 1],
            offset: [0.0; 2],
            adjust: &adjust,
            on: None,
            look,
        };
        let layers = [layer(&red, &base), layer(&blue, &look)];
        let has = |b| b == Baked::Curvature;
        plain_wear(&mut engine, &layers, &scene, (0, 64, 2), &has).unwrap()
    };
    let mask = Mask {
        smart: Some(Smart {
            uneven: 0.0,
            ..Smart::default()
        }),
        ..Mask::default()
    };
    let maps = run(Look {
        mask: Some(mask),
        ..Look::default()
    });
    let base = &maps[&Channel::BaseColor];
    assert_eq!(base.pixel(3, 30), [0, 0, 65535]);
    assert_eq!(base.pixel(30, 30), [65535, 0, 0]);
    let turned = Mask {
        invert: true,
        ..mask
    };
    let maps = run(Look {
        mask: Some(turned),
        ..Look::default()
    });
    assert_eq!(maps[&Channel::BaseColor].pixel(30, 30), [0, 0, 65535]);
    let maps = run(Look {
        mode: Mode::Add,
        ..Look::default()
    });
    assert_eq!(maps[&Channel::BaseColor].pixel(30, 30), [65535, 0, 65535]);
    let maps = run(Look {
        off: vec![Channel::BaseColor],
        ..Look::default()
    });
    assert_eq!(maps[&Channel::BaseColor].pixel(30, 30), [65535, 0, 0]);
}
