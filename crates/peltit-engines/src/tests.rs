// SPDX-License-Identifier: Apache-2.0

use peltit_graph::Channel;

use super::*;

fn files(preset: &Preset, sets: &[Set], levels: usize) -> Vec<Planned> {
    plan(&Request {
        preset,
        name: "Crate",
        sets,
        levels,
        slots: &["Wood".to_owned()],
    })
}

fn names(planned: &[Planned]) -> Vec<String> {
    let text = |p: &Planned| p.path.to_string_lossy().replace('\\', "/");
    planned.iter().map(text).collect()
}

fn whole(level: usize, tiles: &[u32]) -> Set {
    Set {
        level,
        tiles: tiles.to_vec(),
        channels: Channel::ALL.to_vec(),
    }
}

#[test]
fn known_presets_are_sound_and_survive_a_file() {
    let known = Preset::known();
    assert_eq!(known.len(), KNOWN.len());
    for preset in known {
        preset.check().unwrap();
        assert_eq!(Preset::from_toml(&preset.to_toml()).unwrap(), preset);
        // Green goes down only for DirectX.
        assert_eq!(preset.flip_y, preset.engine == Engine::Unreal);
        for channel in [Channel::BaseColor, Channel::Normal, Channel::Ao] {
            assert!(
                preset.place(channel).is_some(),
                "{} {channel:?}",
                preset.name
            );
        }
    }
}

#[test]
fn files_of_unreal() {
    let preset = Preset::default();
    let found = names(&files(&preset, &[whole(0, &[0])], 1));
    let wanted = [
        "Textures/T_Crate_D.png",
        "Textures/T_Crate_N.png",
        "Textures/T_Crate_ORM.png",
        "Textures/T_Crate_E.png",
        "Textures/T_Crate_H.png",
        "Meshes/SM_Crate.glb",
        "import_to_unreal.py",
        "Crate.peltit.json",
    ];
    assert_eq!(found, wanted);
}

#[test]
fn only_what_there_is_goes_out() {
    let set = Set {
        channels: vec![Channel::Normal, Channel::Ao],
        ..whole(0, &[0])
    };
    let found = names(&files(&Preset::default(), &[set], 0));
    assert_eq!(
        found[..2],
        ["Textures/T_Crate_N.png", "Textures/T_Crate_ORM.png"]
    );
    assert_eq!(found.len(), 4);
}

#[test]
fn no_two_files_share_a_name() {
    for mut preset in Preset::known() {
        // Even when the names leave no place for these.
        preset.names.mesh = "{name}".to_owned();
        preset.names.texture = "{name}{map}".to_owned();
        let sets = [whole(0, &[0, 1]), whole(1, &[0, 1])];
        let planned = files(&preset, &sets, 3);
        let mut found: Vec<_> = names(&planned).iter().map(|n| n.to_lowercase()).collect();
        let all = found.len();
        found.sort();
        found.dedup();
        assert_eq!(found.len(), all, "{}", preset.name);
        assert!(names(&planned).iter().any(|n| n.contains(".1002.")));
    }
}

#[test]
fn a_preset_cannot_leave_its_folder() {
    let try_folder = |folder: &str| {
        let mut preset = Preset::default();
        preset.folders.textures = folder.to_owned();
        preset.check()
    };
    for bad in ["..", "a/../b", "/a", "C:/a", "a\\b", "a/.b", "a "] {
        assert!(try_folder(bad).is_err(), "{bad}");
    }
    try_folder("a/b").unwrap();
    try_folder("").unwrap();
    let mut preset = Preset::default();
    preset.names.mesh = "../{name}".to_owned();
    assert!(preset.check().is_err());
    preset.names.mesh = "mesh".to_owned();
    assert!(preset.check().is_err());
    let mut preset = Preset::default();
    preset.textures[1].end = "d".to_owned();
    assert!(preset.check().is_err());
}

#[test]
fn names_are_safe() {
    assert_eq!(
        safe_name("Ящик со щитом", Engine::Unreal),
        "Yaschik_so_schitom"
    );
    assert_eq!(safe_name("a/b:c*", Engine::UnityUrp), "a_b_c");
    assert_eq!(safe_name("{map}", Engine::None), "map");
    assert_eq!(safe_name("...", Engine::Godot), "Asset");
}

#[test]
fn a_material_of_godot_sees_its_textures() {
    let godot = Preset::known()
        .into_iter()
        .find(|p| p.engine == Engine::Godot);
    let planned = files(&godot.unwrap(), &[whole(0, &[0])], 1);
    let last = planned.last().unwrap();
    assert_eq!(names(&planned).last().unwrap(), "materials/Crate.tres");
    let Content::Text(text) = &last.content else {
        unreachable!("not a text")
    };
    for line in [
        "[gd_resource type=\"StandardMaterial3D\" load_steps=6 format=3]",
        "[ext_resource type=\"Texture2D\" path=\"../textures/Crate_albedo.png\" id=\"1\"]",
        "albedo_texture = ExtResource(\"1\")",
        "roughness_texture = ExtResource(\"3\")\nroughness_texture_channel = 1",
        "metallic_texture_channel = 2",
        "normal_enabled = true",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[test]
fn scripts_are_told_where_channels_are() {
    let urp = Preset::known()
        .into_iter()
        .find(|p| p.engine == Engine::UnityUrp);
    let planned = files(&urp.unwrap(), &[whole(0, &[0])], 1);
    let Content::Text(text) = &planned.last().unwrap().content else {
        unreachable!("not a text")
    };
    let told: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(told["textures"][0]["srgb"], true);
    assert_eq!(told["textures"][1]["normal"], true);
    let packed = &told["textures"][2]["holds"];
    assert_eq!(packed[0]["channel"], "metallic");
    assert_eq!(packed[1]["at"], "a");
    assert_eq!(packed[1]["invert"], true);
    assert_eq!(told["meshes"][0], "Models/Crate.obj");
}

#[test]
fn presets_of_the_user_are_read_or_explained() {
    let dir = tempfile::tempdir().unwrap();
    let mine = Preset {
        name: "Mine".to_owned(),
        ..Preset::default()
    };
    std::fs::write(dir.path().join("a.toml"), mine.to_toml()).unwrap();
    std::fs::write(dir.path().join("b.toml"), "name = 1").unwrap();
    std::fs::write(dir.path().join("c.txt"), "no").unwrap();
    let found = own(dir.path());
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].1.as_ref().unwrap(), &mine);
    assert!(found[1].1.is_err());
    assert!(own(&dir.path().join("none")).is_empty());
}

#[test]
fn a_mesh_names_its_textures() {
    let of = |engine| Preset::known().into_iter().find(|p| p.engine == engine);
    let extra = |planned: Vec<Planned>| {
        let mut all = planned.into_iter().filter_map(|p| match p.content {
            Content::Mesh { extra, .. } => Some(extra),
            _ => None,
        });
        all.next().unwrap()
    };
    let godot = of(Engine::Godot).unwrap();
    let look = extra(files(&godot, &[whole(0, &[0])], 1)).look.unwrap();
    assert_eq!(look.metal_rough.unwrap(), "../textures/Crate_orm.png");
    assert_eq!(look.ao.unwrap(), "../textures/Crate_orm.png");
    // glTF has one picture for a material.
    assert_eq!(extra(files(&godot, &[whole(0, &[0, 1])], 1)).look, None);
    let mut urp = of(Engine::UnityUrp).unwrap();
    urp.scale = 100.0;
    let planned = files(&urp, &[whole(0, &[0])], 1);
    let mtl = planned
        .iter()
        .find(|p| p.path.ends_with("Crate.mtl"))
        .unwrap();
    let Content::Text(text) = &mtl.content else {
        unreachable!("not a text")
    };
    assert!(text.contains("newmtl Wood\nKd 1 1 1\nmap_Kd ../Textures/Crate_BaseMap.png"));
    let extra = extra(planned);
    assert_eq!(extra.library.unwrap(), "Crate.mtl");
    assert!((extra.frame.unwrap().unit - 0.01).abs() < 1e-9);
}
