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
    library.export(&entry, &file).unwrap();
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
