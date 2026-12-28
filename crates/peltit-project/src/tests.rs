// SPDX-License-Identifier: Apache-2.0

use std::io::Write as _;
use std::path::{Path, PathBuf};

use peltit_mesh::{Frame, Repair};

use crate::*;

fn source(path: &Path) -> Source {
    Source {
        path: path.to_owned(),
        more: vec![path.with_file_name("more.obj")],
        frame: Some(Frame {
            unit: 0.01,
            z_up: true,
        }),
        repair: Some(Repair::default()),
        reduce: None,
    }
}

fn settings() -> peltit_uv::Settings {
    let mut how = peltit_uv::Settings {
        cut: peltit_uv::Cut::Seams {
            edges: vec![vec![[0, 1], [1, 2]]],
        },
        density: Some(1024.5),
        shape: u64::MAX - 1,
        ..Default::default()
    };
    how.edit((0, 7)).turn = 0.5;
    how
}

fn example(folder: &Path) -> Project {
    let mut project = Project::default();
    project.set_source(
        Slot::High,
        Some(source(&folder.join("меши").join("a high.obj"))),
    );
    project.set_source(
        Slot::Low,
        Some(Source {
            frame: None,
            repair: None,
            ..source(&folder.join("low.glb"))
        }),
    );
    project.set_uv(Some(settings()));
    project.set_levels(Some(Levels::default()));
    project.set_bake(Some(Bake::default()));
    project
}

fn packed(text: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("project.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(text.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_moved_folder_still_has_its_models() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    std::fs::create_dir_all(&old).unwrap();
    let far = dir.path().join("elsewhere.obj");
    let mut project = example(&old);
    project.set_source(Slot::Cage, Some(source(&far)));
    save(&old.join("p.peltit"), &project, None).unwrap();
    assert_eq!(load(&old.join("p.peltit")).unwrap().project, project);
    std::fs::rename(&old, &new).unwrap();
    let moved = load(&new.join("p.peltit")).unwrap().project;
    assert_eq!(moved.source(Slot::Low).unwrap().path, new.join("low.glb"));
    assert_eq!(moved.source(Slot::High), example(&new).source(Slot::High));
    assert_eq!(moved.uv(), example(&new).uv());
    assert_eq!(moved.source(Slot::Cage).unwrap().path, far);
    // Nothing but the project is left behind.
    assert_eq!(std::fs::read_dir(&new).unwrap().count(), 1);
}

#[test]
fn a_copy_for_a_crash_knows_its_home() {
    let dir = tempfile::tempdir().unwrap();
    let project = example(dir.path());
    let home = PathBuf::from("somewhere/p.peltit");
    let copy = dir.path().join("copy.peltit");
    save(&copy, &project, Some(&home)).unwrap();
    let loaded = load(&copy).unwrap();
    assert_eq!((loaded.project, loaded.home), (project, Some(home)));
}

#[test]
fn a_failed_save_leaves_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    // A folder in the place of the file cannot be replaced.
    let path = dir.path().join("p.peltit");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("inside"), "x").unwrap();
    assert!(save(&path, &Project::default(), None).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn places_keep_their_nodes() {
    let mut project = example(Path::new("a"));
    let ids: Vec<u32> = project.nodes().iter().map(|n| n.id).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6]);
    let changed = Source {
        repair: None,
        ..source(Path::new("b.obj"))
    };
    project.set_source(Slot::High, Some(changed.clone()));
    assert_eq!(project.source(Slot::High), Some(changed));
    assert_eq!(project.nodes().len(), 5);
    project.set_source(Slot::High, Some(source(Path::new("c.obj"))));
    assert!(project.check().is_ok());
    // The unwrap goes on taking from the end of the Low-Poly.
    let repaired = source(Path::new("low.glb"));
    project.set_source(Slot::Low, Some(repaired.clone()));
    assert!(project.check().is_ok());
    assert_eq!(project.uv(), Some(&settings()));
    let plain = Source {
        repair: None,
        ..repaired
    };
    project.set_source(Slot::Low, Some(plain));
    assert!(project.check().is_ok());
    assert_eq!(project.uv(), Some(&settings()));
    project.set_source(Slot::High, None);
    project.set_source(Slot::Low, None);
    assert!(project.is_empty());
}

#[test]
fn maps_take_from_all_models() {
    let mut project = example(Path::new("a"));
    let inputs = |p: &Project| {
        let bake = p.nodes().iter().find(|n| matches!(n.op, Op::Bake { .. }));
        bake.map(|n| n.inputs.len())
    };
    assert_eq!(inputs(&project), Some(2));
    project.set_source(Slot::Cage, Some(source(Path::new("c.obj"))));
    project.set_source(Slot::Decals, Some(source(Path::new("d.obj"))));
    assert_eq!(inputs(&project), Some(4));
    project.set_source(Slot::High, None);
    project.set_levels(None);
    project.set_uv(None);
    assert!(project.check().is_ok());
    // Losing a model does not lose how the maps are made.
    assert_eq!(
        (inputs(&project), project.bake()),
        (Some(3), Some(&Bake::default()))
    );
    let reduced = Source {
        reduce: Some(500),
        ..source(Path::new("high.obj"))
    };
    project.set_source(Slot::Low, Some(reduced.clone()));
    project.set_uv(Some(settings()));
    assert_eq!(project.source(Slot::Low), Some(reduced));
    assert!(project.check().is_ok() && project.bake().is_some() && project.uv().is_some());
}

#[test]
fn steps_are_undone_and_done_again() {
    let mut history = History::opened(Project::default());
    assert!(!history.change(|_| {}));
    for name in ["a", "b"] {
        assert!(history.change(|p| p.set_source(Slot::Low, Some(source(Path::new(name))))));
    }
    assert!(!history.is_saved());
    let name = |h: &History| h.now().source(Slot::Low).map(|s| s.path);
    assert!(history.undo());
    assert_eq!(name(&history), Some("a".into()));
    assert!(history.undo() && !history.undo());
    assert!(history.is_saved());
    assert!(history.redo() && history.redo() && !history.redo());
    assert_eq!(name(&history), Some("b".into()));
    history.undo();
    history.change(|p| p.set_source(Slot::Low, None));
    assert!(!history.can_redo());
}

#[test]
fn senseless_graphs_are_refused() {
    let good = r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a.obj"}]}"#;
    assert!(read(&packed(good), None).is_ok());
    for bad in [
        "{}",
        r#"{"format":1}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"dance"}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"repair","join":true,"clean":true,"turn":true,"normals":true,"inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a","inputs":[2]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"model","slot":"low","path":"a"}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"unwrap","size":0,"inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"bake","size":7,"inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"bake","inputs":[]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"levels","shares":[],"inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a","frame":{"unit":-1.0,"z_up":true}}]}"#,
    ] {
        assert!(
            matches!(read(&packed(bad), None), Err(Error::Damaged(_))),
            "{bad}"
        );
    }
    let newer = r#"{"format":99,"nodes":[{"id":1,"op":"dance"}]}"#;
    assert!(matches!(read(&packed(newer), None), Err(Error::Newer)));
}

/// Damaged files give an error or a sensible project, never a panic.
/// `PELTIT_FUZZ` sets the number of rounds.
#[test]
fn damaged_files_do_no_harm() {
    let rounds: u64 = std::env::var("PELTIT_FUZZ")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3_000);
    let whole = write(&example(Path::new("a")), Some(Path::new("a")), None).unwrap();
    let text = {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&whole)).unwrap();
        std::io::read_to_string(zip.by_name("project.json").unwrap()).unwrap()
    };
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below.max(1) as u64) as usize
    };
    for round in 0..rounds {
        // By turns the archive and the text in it.
        let mut bytes = if round % 2 == 0 {
            whole.clone()
        } else {
            text.clone().into_bytes()
        };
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
        if round % 2 == 1 {
            bytes = packed(&String::from_utf8_lossy(&bytes));
        }
        if let Ok(loaded) = read(&bytes, Some(Path::new("b"))) {
            assert!(loaded.project.check().is_ok());
            let _ = Slot::ALL.map(|s| loaded.project.source(s));
        }
    }
}

#[test]
fn materials_stand_behind_the_maps_and_move_with_the_folder() {
    use peltit_graph::{Channel, Graph, ImageKind};
    let dir = tempfile::tempdir().unwrap();
    let mut project = example(dir.path());
    let mut graph = Graph::default();
    let image = peltit_graph::Op::Image {
        path: dir.path().join("rust.png"),
        kind: ImageKind::Color,
    };
    let image = graph.add(image, &[], [0.0; 2]);
    let end = peltit_graph::Op::Output {
        channel: Channel::BaseColor,
    };
    graph.add(end, &[Some(image)], [9.0; 2]);
    let on = Area::Island {
        part: 0,
        triangle: 4,
        shape: u64::MAX,
    };
    let layers = vec![
        Worn::new("a".to_owned(), graph.clone(), Area::All),
        Worn::new("b".to_owned(), graph, on),
    ];
    project.set_materials(layers.clone());
    let last = |p: &Project| (p.nodes().last().unwrap().clone(), p.nodes().len());
    let (node, count) = last(&project);
    let before = project.nodes()[count - 2].clone();
    assert!(matches!(before.op, Op::Bake { .. }) && node.inputs == [before.id]);
    // They stay when the maps go, and go with the Low-Poly.
    project.set_bake(None);
    assert_eq!(project.materials(), layers);
    project.set_bake(Some(Bake::default()));
    assert_eq!(project.materials(), layers);
    let file = dir.path().join("p.peltit");
    save(&file, &project, None).unwrap();
    assert_eq!(load(&file).unwrap().project, project);
    let bytes = write(&project, Some(dir.path()), None).unwrap();
    let far = read(&bytes, Some(Path::new("far"))).unwrap().project;
    let nodes = &far.materials()[0].graph.nodes;
    let is_far = |p: &Path| p == Path::new("far").join("rust.png");
    assert!(matches!(&nodes[0].op, peltit_graph::Op::Image { path, .. } if is_far(path)));
    project.set_source(Slot::Low, None);
    assert!(project.materials().is_empty());
}

#[test]
fn the_export_stays_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let source = |file: &str| Source {
        path: dir.path().join(file),
        more: Vec::new(),
        frame: None,
        repair: None,
        reduce: None,
    };
    let mut project = Project::default();
    // Without a Low-Poly there is nothing to write.
    project.set_export(Some(Export::default()));
    assert!(project.export().is_none());
    project.set_source(Slot::Low, Some(source("low.glb")));
    let how = Export {
        name: Some("Crate".to_owned()),
        folder: Some(dir.path().join("game")),
        ..Export::default()
    };
    project.set_export(Some(how.clone()));
    // What comes between them later does not cut it off.
    project.set_bake(Some(Bake::default()));
    let graph = peltit_material::builtin(peltit_material::Builtin::ALL[0]);
    project.set_materials(vec![Worn::new("a".to_owned(), graph, Area::All)]);
    assert_eq!(project.export(), Some(&how));
    assert!(matches!(
        project.nodes().last().unwrap().op,
        Op::Export { .. }
    ));
    let file = dir.path().join("a.peltit");
    save(&file, &project, None).unwrap();
    assert_eq!(load(&file).unwrap().project.export(), Some(&how));
    project.set_bake(None);
    project.set_materials(Vec::new());
    assert_eq!(project.export(), Some(&how));
    project.set_source(Slot::Low, None);
    assert!(project.is_empty());
    let mut bad = how;
    bad.preset.folders.meshes = "../..".to_owned();
    project.set_source(Slot::Low, Some(source("low.glb")));
    project.set_export(Some(bad));
    save(&file, &project, None).unwrap();
    assert!(load(&file).is_err());
}
