// SPDX-License-Identifier: Apache-2.0

use glam::{Vec2, Vec3, vec3};

use super::*;

const GLB: &[u8] = include_bytes!("../tests/data/model.glb");
const FBX: &[u8] = include_bytes!("../tests/data/model.fbx");
const OBJ: &[u8] = include_bytes!("../tests/data/model.obj");
const STL: &[u8] = include_bytes!("../tests/data/model.stl");

const ALL: [(&[u8], Format); 4] = [
    (GLB, Format::Gltf),
    (FBX, Format::Fbx),
    (OBJ, Format::Obj),
    (STL, Format::Stl),
];

fn read(bytes: &[u8], format: Format) -> Result<Scene, Error> {
    parse(bytes, format, "model", None, None, &|| false)
}

fn volume(part: &Part) -> f32 {
    (0..part.triangles.len())
        .map(|t| {
            let [a, b, c] = part.corners(t).unwrap();
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.abs_diff_eq(b, 1e-3)
}

#[test]
fn every_format_gives_the_same_model() {
    for (bytes, format) in ALL {
        let scene = read(bytes, format).unwrap();
        let parts: Vec<&Part> = scene.parts.iter().collect();
        if format == Format::Stl {
            // STL has no objects.
            assert_eq!(parts.len(), 1);
            let (lo, hi) = parts[0].bounds().unwrap();
            assert!(near(lo, vec3(-0.5, 0.0, -0.5)), "{lo}");
            assert!(near(hi, vec3(4.0, 2.0, 0.5)), "{hi}");
            continue;
        }
        let find = |name: &str| {
            *parts
                .iter()
                .find(|p| p.name.starts_with(name))
                .unwrap_or_else(|| panic!("{format:?}: no {name}"))
        };
        let (body, cube) = (find("Body"), find("Box"));
        let (lo, hi) = body.bounds().unwrap();
        assert!(near(lo, vec3(-0.5, 0.0, -0.5)), "{format:?} {lo}");
        assert!(near(hi, vec3(0.5, 2.0, 0.5)), "{format:?} {hi}");
        let (lo, hi) = cube.bounds().unwrap();
        assert!(near(lo, vec3(2.0, 0.0, -0.5)), "{format:?} {lo}");
        assert!(near(hi, vec3(4.0, 1.0, 0.5)), "{format:?} {hi}");
        // Mirrored by its scale, and still facing outwards.
        assert!((volume(cube) - 2.0).abs() < 1e-3, "{format:?}");
        assert_eq!((cube.points.len(), cube.triangles.len()), (8, 12));
        assert_eq!((body.points.len(), body.triangles.len()), (24, 44));
        for part in [body, cube] {
            assert_eq!(check(part), [], "{format:?} {}", part.name);
            for (t, normals) in part.normals.iter().enumerate() {
                let [a, b, c] = part.corners(t).unwrap();
                let face = (b - a).cross(c - a).normalize();
                assert!(normals.iter().all(|n| n.dot(face) > 0.9), "{format:?}");
            }
        }
        // V grows down: the same corner has the same UV in every format.
        let reference = read(GLB, Format::Gltf).unwrap();
        let reference = reference.parts.iter().find(|p| p.name == "Box").unwrap();
        for (t, uvs) in cube.uvs.iter().enumerate() {
            for (k, uv) in uvs.iter().enumerate() {
                let at = cube.corners(t).unwrap()[k];
                assert!(
                    reference.uvs.iter().enumerate().any(|(s, other)| {
                        let corners = reference.corners(s).unwrap();
                        (0..3).any(|j| near(corners[j], at) && other[j].abs_diff_eq(*uv, 1e-3))
                    }),
                    "{format:?} {uv}"
                );
            }
        }
        let used: std::collections::BTreeSet<&str> = body
            .materials
            .iter()
            .map(|&m| scene.materials[m as usize].as_str())
            .collect();
        assert!(used.contains("Skin") && used.contains("Cloth"), "{used:?}");
    }
}

#[test]
fn bones_and_shape_keys_are_kept() {
    for (bytes, format) in [(GLB, Format::Gltf), (FBX, Format::Fbx)] {
        let scene = read(bytes, format).unwrap();
        let body = scene.parts.iter().find(|p| p.name == "Body").unwrap();
        let joint = |name| {
            scene
                .joints
                .iter()
                .position(|j| j.name == name)
                .unwrap_or_else(|| panic!("{format:?}: no {name}"))
        };
        let (root, tip) = (joint("Root"), joint("Tip"));
        assert_eq!(scene.joints[tip].parent, Some(root as u16));
        assert!(near(
            scene.joints[tip].world.transform_point3(Vec3::ZERO),
            vec3(0.0, 1.0, 0.0)
        ));
        assert_eq!(body.skin.len(), body.points.len());
        for (p, bones) in body.points.iter().zip(&body.skin) {
            let (bone, weight) = bones
                .iter()
                .copied()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            assert_eq!(usize::from(bone), if p.y > 1.0 { tip } else { root });
            assert!((weight - 1.0).abs() < 1e-4);
            // In the pose of the file the bone leaves the point in place.
            let joint = &scene.joints[usize::from(bone)];
            let posed = (joint.world * joint.inverse_bind).transform_point3(*p);
            assert!(near(posed, *p), "{format:?} {posed} {p}");
        }
        let names: Vec<&str> = body.morphs.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Tall"], "{format:?}");
        for (p, by) in body.points.iter().zip(&body.morphs[0].offsets) {
            let up = if p.y > 1.0 { 0.5 } else { 0.0 };
            assert!(near(*by, vec3(0.0, up, 0.0)), "{format:?} {by}");
        }
    }
}

fn cube() -> Part {
    let scene = read(GLB, Format::Gltf).unwrap();
    scene.parts.into_iter().find(|p| p.name == "Box").unwrap()
}

fn faults(part: &Part) -> Vec<Fault> {
    check(part).into_iter().map(|f| f.fault).collect()
}

#[test]
fn faults_are_found_and_repaired() {
    let good = cube();
    // A turned triangle.
    let mut part = good.clone();
    part.triangles[3].swap(0, 1);
    assert_eq!(
        check(&part),
        [Finding {
            fault: Fault::Turned,
            triangles: vec![3]
        }]
    );
    let (mended, done) = repair(&part, Repair::default());
    assert_eq!((faults(&mended), done.turned), (vec![], 1));

    // All of them turned.
    let mut part = good.clone();
    for t in &mut part.triangles {
        t.swap(0, 1);
    }
    assert_eq!(faults(&part), [Fault::Inside]);
    let (mended, done) = repair(&part, Repair::default());
    assert_eq!((faults(&mended), done.turned), (vec![], 12));
    assert!(volume(&mended) > 1.9);

    // Every triangle on its own, moved by less than can be seen.
    let mut part = good.clone();
    part.points = good
        .triangles
        .iter()
        .flatten()
        .map(|&i| good.points[i as usize])
        .collect();
    for (i, p) in part.points.iter_mut().enumerate() {
        p.x += (i % 3) as f32 * 1e-6;
    }
    part.triangles = (0..12).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    assert_eq!(faults(&part), [Fault::Unjoined]);
    let (mended, done) = repair(&part, Repair::default());
    assert_eq!((mended.points.len(), done.joined), (8, 28));
    assert_eq!(faults(&mended), []);

    // An empty triangle, a copy, a broken number and a lost normal.
    let mut part = good.clone();
    let first = part.triangles[0];
    part.points.push(Vec3::new(f32::NAN, 0.0, 0.0));
    let broken = part.points.len() as u32 - 1;
    for t in [
        [first[0], first[0], first[1]],
        first,
        [first[0], first[1], broken],
    ] {
        part.triangles.push(t);
        part.polygons.push(99);
        part.normals.push([Vec3::Y; 3]);
        part.uvs.push([Vec2::ZERO; 3]);
        part.materials.extend(part.materials.first().copied());
    }
    part.normals[5] = [Vec3::ZERO; 3];
    let found = faults(&part);
    for fault in [
        Fault::NotFinite,
        Fault::Empty,
        Fault::Double,
        Fault::ManyOnEdge,
        Fault::NoNormals,
    ] {
        assert!(found.contains(&fault), "{fault:?} not in {found:?}");
    }
    let (mended, done) = repair(&part, Repair::default());
    assert_eq!((done.removed, done.normals), (3, 1));
    assert_eq!(faults(&mended), []);
    assert_eq!(mended.triangles.len(), mended.uvs.len());
    assert!(mended.normals[5][0].dot(good.normals[5][0]) > 0.99);
}

#[test]
fn a_repair_of_a_good_part_changes_nothing() {
    let good = cube();
    let (same, done) = repair(&good, Repair::default());
    assert_eq!((same, done), (good, Repaired::default()));
}

#[test]
fn missing_normals_are_hard_on_a_box_and_smooth_on_a_cylinder() {
    let scene = read(GLB, Format::Gltf).unwrap();
    for part in scene.parts {
        let mut bare = part.clone();
        bare.normals.clear();
        let (mended, _) = repair(&bare, Repair::default());
        for (t, n) in mended.normals.iter().enumerate() {
            let [a, b, c] = mended.corners(t).unwrap();
            let face = (b - a).cross(c - a).normalize();
            let side = part.name == "Body" && face.y.abs() < 0.5;
            // The sides of the cylinder meet at 30 degrees.
            let expected = if side { 0.9659 } else { 1.0 };
            assert!(n.iter().all(|n| (n.dot(face) - expected).abs() < 1e-3));
        }
    }
}

#[test]
fn a_gltf_reaches_only_the_files_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let inner = dir.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let data: Vec<u8> = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .as_flattened()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    std::fs::write(dir.path().join("a b.bin"), &data).unwrap();
    std::fs::write(inner.join("a b.bin"), &data).unwrap();
    let text = |uri: &str| {
        format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"uri":"{uri}","byteLength":36}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
            "nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}]}}"#
        )
    };
    let read = |uri: &str| {
        let file = inner.join("модель.gltf");
        std::fs::write(&file, text(uri)).unwrap();
        load(&file, None, &|| false)
    };
    let scene = read("a%20b.bin").unwrap();
    assert_eq!(scene.parts[0].triangles.len(), 1);
    assert_eq!(scene.parts[0].name, "модель");
    let outside = dir
        .path()
        .join("a b.bin")
        .display()
        .to_string()
        .replace('\\', "/");
    for uri in [
        "../a%20b.bin",
        "%2e%2e/a%20b.bin",
        "..\\\\a b.bin",
        &outside,
        "https://x.test/a",
    ] {
        assert!(matches!(read(uri), Err(Error::Damaged(_))), "{uri}");
    }
}

#[test]
fn the_frame_of_a_file_can_be_told() {
    let frame = Some(Frame {
        unit: 0.01,
        z_up: true,
    });
    let read = |bytes, format| parse(bytes, format, "", None, frame, &|| false).unwrap();
    let scene = read(OBJ, Format::Obj);
    let body = scene
        .parts
        .iter()
        .find(|p| p.name.starts_with("Body"))
        .unwrap();
    let (lo, hi) = body.bounds().unwrap();
    assert!(near(lo, vec3(-0.005, -0.005, -0.02)) && near(hi, vec3(0.005, 0.005, 0.0)));
    assert_eq!(check(body), []);
    // A file that names its own frame keeps it.
    assert_eq!(
        read(GLB, Format::Gltf),
        super::parse(GLB, Format::Gltf, "", None, None, &|| false).unwrap()
    );
}

#[test]
fn a_cancel_stops_the_reading() {
    for (bytes, format) in ALL {
        assert_eq!(
            parse(bytes, format, "", None, None, &|| true),
            Err(Error::Cancelled)
        );
    }
}

/// Damaged files give an error or a model, never a crash. A quick pass; the
/// long one is run by hand with PELTIT_FUZZ=<rounds>.
#[test]
fn damaged_files_do_not_crash_the_readers() {
    let rounds: u64 = std::env::var("PELTIT_FUZZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500);
    use rayon::prelude::*;
    ALL.par_iter().for_each(|&(good, format)| {
        (0..rounds).into_par_iter().for_each(|round| {
            let mut seed = round.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut random = |below: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 8) as usize % below.max(1)
            };
            let mut bytes = good.to_vec();
            for _ in 0..=random(8) {
                let at = random(bytes.len());
                match random(4) {
                    0 => bytes[at] = random(256) as u8,
                    1 => bytes[at] ^= 1 << random(8),
                    2 => bytes.truncate(at.max(1)),
                    _ => {
                        let end = (at + random(16)).min(bytes.len());
                        let from = random(bytes.len() - (end - at));
                        bytes.copy_within(from..from + (end - at), at);
                    }
                }
            }
            if let Ok(scene) = read(&bytes, format) {
                for part in &scene.parts {
                    check(part);
                    let (mended, _) = repair(part, Repair::default());
                    check(&mended);
                }
            }
        });
    });
}

#[test]
fn a_written_model_reads_back_the_same() {
    let scene = read(GLB, Format::Gltf).unwrap();
    let bytes = write::glb(&scene).unwrap();
    let again = read(&bytes, Format::Gltf).unwrap();
    assert_eq!(again.materials, scene.materials);
    assert_eq!(again.parts.len(), scene.parts.len());
    for (a, b) in again.parts.iter().zip(&scene.parts) {
        // Reading numbers the points anew, so corners are compared.
        assert_eq!((&a.name, &a.uvs), (&b.name, &b.uvs));
        assert_eq!((&a.materials, &a.colors), (&b.materials, &b.colors));
        assert_eq!(a.points.len(), b.points.len());
        assert_eq!(a.triangles.len(), b.triangles.len());
        assert_eq!(a.morphs.len(), b.morphs.len());
        for (x, y) in a
            .triangles
            .iter()
            .flatten()
            .zip(b.triangles.iter().flatten())
        {
            let (x, y) = (*x as usize, *y as usize);
            assert_eq!(a.points[x], b.points[y]);
            assert_eq!(a.skin.get(x), b.skin.get(y));
            for (m, n) in a.morphs.iter().zip(&b.morphs) {
                assert_eq!((&m.name, m.offsets.get(x)), (&n.name, n.offsets.get(y)));
            }
        }
        let same = |(a, b): (&[Vec3; 3], &[Vec3; 3])| (0..3).all(|k| near(a[k], b[k]));
        assert!(a.normals.iter().zip(&b.normals).all(same));
    }
    for (a, b) in again.joints.iter().zip(&scene.joints) {
        assert_eq!((&a.name, a.parent), (&b.name, b.parent));
        assert!(a.world.abs_diff_eq(b.world, 1e-5));
        assert!(a.inverse_bind.abs_diff_eq(b.inverse_bind, 1e-5));
    }
    assert_eq!(write::losses(&scene, Format::Gltf), []);
    assert!(write::losses(&scene, Format::Obj).contains(&write::Loss::Bones));

    let text = write::obj(&scene);
    let again = read(text.as_bytes(), Format::Obj).unwrap();
    for b in &scene.parts {
        let a = again.parts.iter().find(|p| p.name == b.name).unwrap();
        assert_eq!(a.triangles.len(), b.triangles.len());
        for t in 0..a.triangles.len() {
            let (p, q) = (a.corners(t).unwrap(), b.corners(t).unwrap());
            for k in 0..3 {
                assert!(near(p[k], q[k]) && near(a.normals[t][k], b.normals[t][k]));
                assert!(a.uvs[t][k].abs_diff_eq(b.uvs[t][k], 1e-5));
            }
        }
    }
}

#[test]
fn models_put_together_keep_what_is_theirs() {
    let one = read(GLB, Format::Gltf).unwrap();
    let mut both = one.clone();
    both.append(one.clone());
    let (n, first) = (one.parts.len(), one.joints.len() as u16);
    assert_eq!(
        (both.parts.len(), both.joints.len()),
        (2 * n, 2 * one.joints.len())
    );
    let name = |s: &Scene, m: u32| s.materials[m as usize].clone();
    for (a, b) in one.parts.iter().zip(&both.parts[n..]) {
        for (x, y) in a.materials.iter().zip(&b.materials) {
            assert_eq!(name(&one, *x), name(&both, *y));
        }
        for (x, y) in a.skin.iter().flatten().zip(b.skin.iter().flatten()) {
            assert_eq!(x.0 + first, y.0);
        }
    }
    // A saved file is whole, and nothing is left beside it.
    let dir = tempfile::tempdir().unwrap();
    for name in ["два.glb", "два.obj"] {
        write::save(&dir.path().join(name), &both).unwrap();
        let read = load(&dir.path().join(name), None, &|| false).unwrap();
        assert_eq!(read.triangles(), both.triangles());
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    assert_eq!(
        write::save(&dir.path().join("a.stl"), &both),
        Err(Error::Format)
    );
}

#[test]
fn axes_units_and_links_of_a_written_model() {
    let scene = read(GLB, Format::Gltf).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let frame = Frame {
        unit: 0.01,
        z_up: true,
    };
    let extra = write::Extra {
        frame: Some(frame),
        library: Some("a.mtl".to_owned()),
        ..Default::default()
    };
    let file = dir.path().join("a.obj");
    write::save_with(&file, &scene, &extra).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\nmtllib a.mtl\n"));
    // In its own frame it is the model that went out.
    let again = load(&file, Some(frame), &|| false).unwrap();
    let plain = read(write::obj(&scene).as_bytes(), Format::Obj).unwrap();
    for (a, b) in again.parts.iter().zip(&plain.parts) {
        for t in 0..a.triangles.len() {
            let (p, q) = (a.corners(t).unwrap(), b.corners(t).unwrap());
            for k in 0..3 {
                assert!(p[k].abs_diff_eq(q[k], 1e-4));
                assert!(near(a.normals[t][k], b.normals[t][k]));
            }
        }
    }

    let file = dir.path().join("a.glb");
    let orm = Some("../maps/ящик orm.png".to_owned());
    let extra = write::Extra {
        look: Some(write::Look {
            metal_rough: orm.clone(),
            ao: orm,
            normal: Some("n.png".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    write::save_with(&file, &scene, &extra).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let json = gltf::Glb::from_slice(&bytes).unwrap().json;
    let told: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(told["images"].as_array().unwrap().len(), 2);
    assert_eq!(
        told["images"][0]["uri"],
        "../maps/%D1%8F%D1%89%D0%B8%D0%BA%20orm.png"
    );
    let first = &told["materials"][0];
    assert_eq!(first["occlusionTexture"]["index"], 0);
    assert_eq!(first["normalTexture"]["index"], 1);
    assert_eq!(first["name"], scene.materials[0].as_str());
    gltf::Gltf::from_slice(&bytes).unwrap();
}
