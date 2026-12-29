// SPDX-License-Identifier: Apache-2.0

use super::*;

/// Six times the volume: above zero if the faces look outwards.
fn volume(part: &Part) -> f32 {
    let at = |i: u32| part.points[i as usize];
    let each = part
        .triangles
        .iter()
        .map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))));
    each.sum()
}

#[test]
fn every_example_is_a_sound_pair() {
    for example in Example::ALL {
        let (low, high) = example.scenes();
        let (few, many) = (low.triangles(), high.triangles());
        println!("{example:?}: {few} and {many}");
        assert!((100..3_000).contains(&few), "{example:?}: {few}");
        assert!((150_000..900_000).contains(&many), "{example:?}: {many}");
        assert_eq!(low.materials, high.materials);
        for (low, high) in low.parts.iter().zip(&high.parts) {
            let name = &low.name;
            for part in [low, high] {
                let faults = peltit_mesh::check(part);
                let faults: Vec<_> = faults.iter().filter(|f| f.fault.serious()).collect();
                assert!(
                    faults.is_empty(),
                    "{example:?} {}: {:?}",
                    part.name,
                    faults[0].fault
                );
                assert!(volume(part) > 0.0, "{example:?} {name}");
                let mut against = 0;
                for (t, n) in part.triangles.iter().zip(&part.normals) {
                    let [a, b, c] = t.map(|i| part.points[i as usize]);
                    let up = (b - a).cross(c - a).normalize_or_zero();
                    against += usize::from(n.iter().any(|n| n.dot(up) < -0.2));
                }
                println!("{} {against} of {}", part.name, part.triangles.len());
                // A few slivers at sharp edges of the detailed one.
                let few = if part.name.ends_with("_low") {
                    0
                } else {
                    part.triangles.len() / 100
                };
                assert!(against <= few, "{example:?} {}: {against}", part.name);
            }
            let (a, b) = (low.bounds().unwrap(), high.bounds().unwrap());
            let off = (a.0 - b.0).abs().max((a.1 - b.1).abs()).max_element();
            assert!(off < 0.03, "{example:?} {name}: {off}");
        }
    }
}

#[test]
fn files_are_made_once_and_the_project_finds_them() {
    let folder = tempfile::tempdir().unwrap();
    let example = Example::Lantern;
    example.make(folder.path()).unwrap();
    let [low, high] = example.files(folder.path());
    let at = |f: &Path| std::fs::metadata(f).unwrap().modified().unwrap();
    let before = (at(&low), at(&high));
    example.make(folder.path()).unwrap();
    assert_eq!(before, (at(&low), at(&high)));
    let project = example.project(folder.path(), &|m| format!("{m:?}"));
    project.check().unwrap();
    assert_eq!(project.source(Slot::Low).unwrap().path, low);
    let names = |scene: &Scene| scene.materials.clone();
    let (scene, _) = example.scenes();
    for worn in project.materials() {
        assert!(
            matches!(&worn.on, Area::Material { name } if names(&scene).contains(name)),
            "{worn:?}"
        );
    }
    assert_eq!(project.materials().len(), scene.materials.len());
}
