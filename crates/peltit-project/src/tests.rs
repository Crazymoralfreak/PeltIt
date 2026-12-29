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
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":1,"op":"model","slot":"low","path":"a"}]}"#,
        r#"{"format":4,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"repair","join":true,"clean":true,"turn":true,"normals":true,"inputs":[{"no":1}]}]}"#,
        r#"{"format":4,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"check","what":"missed","limit":2.0,"inputs":[1]}]}"#,
        r#"{"format":4,"nodes":[{"id":1,"op":"model","slot":"high","path":"a"},{"id":2,"op":"unwrap","inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"unwrap","size":0,"inputs":[1]}]}"#,
        r#"{"format":1,"nodes":[{"id":1,"op":"model","slot":"low","path":"a"},{"id":2,"op":"bake","size":7,"inputs":[1]}]}"#,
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
    assert!(matches!(before.op, Op::Bake { .. }) && node.inputs == [Wire::from(before.id)]);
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

/// Low and High, unwrapped and baked, asked twice, written.
fn branched_in(folder: &Path) -> (Project, [u32; 3]) {
    let mut p = example(folder);
    let bake = p.made()[2].unwrap();
    let when = When {
        what: Measure::Missed,
        below: false,
        limit: 2.0,
    };
    let retry = Op::Retry {
        when,
        times: 3,
        wider: 2.0,
    };
    let retry = p.add(retry, [1.0; 2]).unwrap();
    let check = p.add(Op::Check { when }, [2.0; 2]).unwrap();
    assert!(p.join(bake.into(), retry) && p.join(retry.into(), check));
    let export = Op::Export {
        how: Box::default(),
    };
    let export = p.add(export, [3.0; 2]).unwrap();
    let no = Wire {
        node: check,
        no: true,
    };
    assert!(p.join(no, export));
    assert!(p.check().is_ok());
    (p, [retry, check, export])
}

fn branched() -> (Project, [u32; 3]) {
    branched_in(Path::new("a"))
}

#[test]
fn the_pages_see_through_questions() {
    let (mut p, [retry, check, export]) = branched();
    assert!(p.export().is_some() && p.bake().is_some());
    let graph = peltit_material::builtin(peltit_material::Builtin::ALL[0]);
    p.set_materials(vec![Worn::new("a".to_owned(), graph, Area::All)]);
    assert!(p.check().is_ok());
    // It came between the answer and the files.
    let material = p.made()[3].unwrap();
    let no = Wire {
        node: check,
        no: true,
    };
    assert_eq!(p.node(material).unwrap().inputs, [no]);
    assert_eq!(p.node(export).unwrap().inputs, [Wire::from(material)]);
    assert_eq!(p.kind(check), Some(Kind::Maps));
    p.set_materials(Vec::new());
    assert_eq!(p.node(export).unwrap().inputs, [no]);
    // Without maps there is nothing to ask.
    p.set_bake(None);
    assert!(p.check().is_ok());
    assert!(p.node(retry).is_none() && p.node(check).is_none() && p.export().is_some());
    let (mut p, _) = branched();
    p.set_source(Slot::Low, None);
    assert!(p.check().is_ok());
    assert_eq!(p.nodes().len(), 2);
}

#[test]
fn only_sensible_joints_are_made() {
    let (mut p, [retry, check, export]) = branched();
    let bake = p.made()[2].unwrap();
    let uv = p.made()[0].unwrap();
    for (from, to) in [(check, bake), (export, check), (uv, retry), (check, check)] {
        assert!(!p.join(from.into(), to), "{from} to {to}");
    }
    let high = p.nodes().iter().find(|n| p.slot_of(n.id) == Slot::High);
    assert!(!p.joins(high.unwrap().id.into(), uv));
    // A second High-Poly takes the place of the first.
    let model = Op::Model {
        slot: Slot::High,
        path: "b.obj".into(),
        more: Vec::new(),
        frame: None,
    };
    let other = p.add(model, [0.0; 2]).unwrap();
    let count = p.node(bake).unwrap().inputs.len();
    assert!(p.join(other.into(), bake));
    let node = p.node(bake).unwrap();
    assert_eq!(node.inputs.len(), count);
    assert_eq!(p.model_of(node, Slot::High), Some(other.into()));
    p.take(&[bake].into());
    assert!(p.check().is_ok() && p.node(retry).unwrap().inputs.is_empty());
    assert_eq!(p.kind(retry), Some(Kind::Maps));
}

#[test]
fn a_free_graph_is_saved_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, _) = branched_in(dir.path());
    let files = Op::Files {
        folder: dir.path().join("in"),
        deep: true,
    };
    let files = p.add(files, [-5.0, 7.5]).unwrap();
    let join = p.add(Op::Join, [0.0; 2]).unwrap();
    assert!(p.join(files.into(), join));
    let file = dir.path().join("p.peltit");
    save(&file, &p, None).unwrap();
    assert_eq!(load(&file).unwrap().project, p);
}

#[test]
fn a_recipe_forgets_the_asset() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, _) = branched();
    p.set_export(Some(Export {
        name: Some("Crate".to_owned()),
        ..Export::default()
    }));
    let recipe = Recipe::new(" Game ", &p, &[Slot::High]);
    assert!(recipe.asks(Slot::Low) && !recipe.asks(Slot::High));
    let uv = recipe.project.uv().unwrap();
    assert_eq!(uv.cut, peltit_uv::Cut::default());
    assert_eq!(recipe.project.export().unwrap().name, None);
    let file = dir.path().join(format!("a.{RECIPE}"));
    recipe.save(&file).unwrap();
    std::fs::write(dir.path().join(format!("b.{RECIPE}")), "{}").unwrap();
    std::fs::write(dir.path().join("c.txt"), "").unwrap();
    let list = Recipe::list(dir.path());
    assert_eq!(list.len(), 2);
    let read = list[0].1.as_ref().unwrap();
    assert_eq!(read.name, "Game");
    assert!(read.asks(Slot::Low));
    assert!(list[1].1.is_err());
}

#[test]
fn a_recipe_takes_the_models_that_are_open() {
    let (mut p, _) = branched();
    p.notes.push(Note {
        text: "Проверка".to_owned(),
        at: [0.0; 2],
        size: Note::LEAST,
    });
    let recipe = Recipe::new("r", &p, &[]).project;
    assert!(recipe.source(Slot::Low).is_none() && recipe.notes == p.notes);
    let filled = recipe.clone().filled(&p);
    for slot in [Slot::Low, Slot::High] {
        let (new, old) = (filled.source(slot).unwrap(), p.source(slot).unwrap());
        assert_eq!((new.path, new.frame), (old.path, old.frame));
    }
    // From a High-Poly alone, if the Low-Poly is made simpler anyway.
    let mut high = Project::default();
    high.set_source(Slot::High, p.source(Slot::High));
    assert!(recipe.clone().filled(&high).source(Slot::Low).is_none());
    let mut simple = recipe;
    let low = simple
        .nodes()
        .iter()
        .find(|n| {
            matches!(
                n.op,
                Op::Model {
                    slot: Slot::Low,
                    ..
                }
            )
        })
        .unwrap()
        .id;
    let reduce = simple.add(Op::Reduce { triangles: 9 }, [0.0; 2]).unwrap();
    let uv = simple.made()[0].unwrap();
    assert!(simple.join(low.into(), reduce) && simple.join(reduce.into(), uv));
    assert!(simple.filled(&high).source(Slot::Low).is_some());
}

#[test]
fn a_part_is_copied_with_its_joints() {
    let (mut p, [retry, check, export]) = branched();
    let part = p.copy(&[retry, check, export].into());
    let count = p.nodes().len();
    let new = p.paste(&part, [10.0, 0.0]);
    assert_eq!((new.len(), p.nodes().len()), (3, count + 3));
    assert!(p.check().is_ok());
    let twin = p.node(new[&check]).unwrap();
    assert_eq!(
        (twin.inputs[0].node, twin.at),
        (new[&retry], Some([12.0, 2.0]))
    );
    assert!(p.node(new[&retry]).unwrap().inputs.is_empty());
    assert!(p.node(new[&export]).unwrap().inputs[0].no);
}

#[test]
fn what_is_painted_moves_with_the_axes_and_the_unit() {
    use glam::Vec3;
    use peltit_paint::{Brush, Curve, Ink, Knot, Mark, Marks, Point, What};
    let mut project = Project::default();
    let source = |unit, z_up| Source {
        path: "a_low.obj".into(),
        frame: Some(Frame { unit, z_up }),
        more: Vec::new(),
        repair: None,
        reduce: None,
    };
    project.set_source(Slot::Low, Some(source(1.0, false)));
    let at = Vec3::new(1.0, 2.0, 3.0);
    let knot = Knot {
        at,
        normal: Vec3::Y,
        handle: Vec3::X,
        size: 1.0,
    };
    let mark = Mark {
        what: What::Stroke {
            brush: Brush::default(),
            paths: vec![vec![Point::new(at, Vec3::Y)]],
            up: Vec3::Y,
            curve: Some(Curve {
                knots: vec![knot],
                closed: false,
            }),
        },
        erase: false,
        ink: Ink::default(),
        seed: 0,
    };
    let mut layer = Worn::painted("a".into(), None);
    layer.look.marks = Marks::default().with(mark);
    let radius = Brush::default().radius;
    project.set_materials(vec![layer.clone()]);
    project.set_source(Slot::Low, Some(source(0.01, true)));
    let marks = project.materials()[0].look.marks.clone();
    let What::Stroke {
        brush,
        paths,
        curve,
        ..
    } = &marks.0[0].what
    else {
        unreachable!()
    };
    let to = Vec3::new(0.01, 0.03, -0.02);
    assert!(paths[0][0].at().distance(to) < 1e-6);
    assert!(paths[0][0].normal().distance(Vec3::NEG_Z) < 1e-3);
    assert!(curve.as_ref().unwrap().knots[0].at.distance(to) < 1e-6);
    assert!((brush.radius - radius * 0.01).abs() < 1e-7);
    // There and back is where it was; another file moves nothing.
    project.set_source(Slot::Low, Some(source(1.0, false)));
    let back = &project.materials()[0].look.marks;
    let What::Stroke { paths, .. } = &back.0[0].what else {
        unreachable!()
    };
    assert!(paths[0][0].at().distance(at) < 1e-5);
    let kept = back.clone();
    let mut other = source(0.01, true);
    other.path = "b_low.obj".into();
    project.set_source(Slot::Low, Some(other));
    assert!(project.materials()[0].look.marks == kept);
}
