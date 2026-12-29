// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write as _;

use peltit_bake::Map;
use peltit_project::{Area, When, Wire};

use super::*;

/// A ball of `n` by `2 n` fields with bumps of `height`.
fn ball(path: &Path, n: u32, radius: f32, height: f32) {
    let mut text = String::new();
    let around = 2 * n;
    for y in 0..=n {
        for x in 0..around {
            let (a, b) = (
                y as f32 / n as f32 * std::f32::consts::PI,
                x as f32 / around as f32 * std::f32::consts::TAU,
            );
            let r = radius + height * (a * 8.0).sin() * (b * 8.0).sin();
            let (x, y, z) = (r * a.sin() * b.cos(), r * a.cos(), r * a.sin() * b.sin());
            writeln!(text, "v {x} {y} {z}").unwrap();
        }
    }
    for y in 0..n {
        for x in 0..around {
            let at = |x: u32, y: u32| y * around + x % around + 1;
            let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1));
            if y > 0 {
                writeln!(text, "f {a} {b} {c}").unwrap();
            }
            if y + 1 < n {
                writeln!(text, "f {a} {c} {d}").unwrap();
            }
        }
    }
    std::fs::write(path, text).unwrap();
}

fn quick() -> Bake {
    Bake {
        maps: vec![Map::Normal, Map::Ao],
        size: 64,
        samples: 1,
        rays: 4,
        padding: 2,
        ..Bake::default()
    }
}

fn model(path: PathBuf) -> Source {
    Source {
        path,
        more: Vec::new(),
        frame: None,
        repair: None,
        reduce: None,
    }
}

/// Low and High of `folder`, unwrapped, baked and written to `out` in it.
fn chain(folder: &Path) -> Project {
    ball(&folder.join("ball_high.obj"), 24, 1.0, 0.02);
    ball(&folder.join("ball_low.obj"), 8, 1.0, 0.0);
    let mut p = Project::default();
    p.set_source(Slot::Low, Some(model(folder.join("ball_low.obj"))));
    p.set_source(Slot::High, Some(model(folder.join("ball_high.obj"))));
    p.set_uv(Some(peltit_uv::Settings {
        size: 64,
        padding: 2,
        ..Default::default()
    }));
    p.set_bake(Some(quick()));
    p.set_export(Some(Export {
        folder: Some(folder.join("out")),
        ..Export::default()
    }));
    p
}

type Told = Mutex<Vec<(usize, u32, State)>>;

fn go(
    runner: &mut Runner,
    p: &Project,
    given: &[Task],
    how: &Options,
) -> (Outcome, Vec<(usize, u32, State)>) {
    let told: Told = Mutex::default();
    let how = Options {
        cpu: true,
        ..how.clone()
    };
    let outcome = runner.run(p, given, &how, &|| true, &|event| {
        if let Event::Node(task, id, state) = event
            && !matches!(state, State::Works(_))
        {
            told.lock().unwrap().push((task, id, state));
        }
    });
    (outcome, told.into_inner().unwrap())
}

fn find(p: &Project, wanted: fn(&Op) -> bool) -> u32 {
    p.nodes().iter().find(|n| wanted(&n.op)).unwrap().id
}

fn kept(told: &[(usize, u32, State)]) -> Vec<u32> {
    let kept = told.iter().filter_map(|(_, id, s)| match s {
        State::Done { kept: true, .. } => Some(*id),
        _ => None,
    });
    kept.collect()
}

#[test]
fn only_what_changed_is_done_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    let mut runner = Runner::default();
    let (outcome, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Done, "{told:?}");
    assert!(kept(&told).is_empty() && told.len() == 5);
    assert!(dir.path().join("out/Meshes/SM_ball.glb").is_file());
    assert!(dir.path().join("out/Textures/T_ball_N.png").is_file());
    let bake = find(&p, |o| matches!(o, Op::Bake { .. }));
    assert_eq!(runner.look(bake).unwrap().maps.len(), 2);
    let (outcome, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!((outcome, kept(&told).len()), (Outcome::Done, 4));
    // Other settings of a node touch it and what comes after it.
    p.set_bake(Some(Bake {
        flip_y: true,
        ..quick()
    }));
    let (_, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!(kept(&told).len(), 3);
    let again = Options {
        again: Some(find(&p, |o| matches!(o, Op::Unwrap { .. }))),
        ..Options::default()
    };
    let (_, told) = go(&mut runner, &p, &[], &again);
    assert_eq!(kept(&told).len(), 2);
    let until = Options {
        until: again.again,
        ..Options::default()
    };
    assert_eq!(go(&mut runner, &p, &[], &until).1.len(), 2);
    // A file that has changed is read again.
    ball(&dir.path().join("ball_low.obj"), 10, 1.0, 0.0);
    let (_, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!(kept(&told).len(), 1);
}

#[test]
fn a_check_leads_one_way_and_the_ways_meet_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    let check = |what, limit| Op::Check {
        when: When {
            what,
            below: false,
            limit,
        },
    };
    // Without a UV it is unwrapped, else taken as it is.
    let low = find(&p, |o| {
        matches!(
            o,
            Op::Model {
                slot: Slot::Low,
                ..
            }
        )
    });
    let unwrap = find(&p, |o| matches!(o, Op::Unwrap { .. }));
    let bake = find(&p, |o| matches!(o, Op::Bake { .. }));
    let ask = p.add(check(Measure::NoUv, 0.0), [0.0; 2]).unwrap();
    let join = p.add(Op::Join, [0.0; 2]).unwrap();
    let no = Wire {
        node: ask,
        no: true,
    };
    assert!(p.join(low.into(), ask) && p.join(ask.into(), unwrap));
    assert!(p.join(unwrap.into(), join) && p.join(no, join) && p.join(join.into(), bake));
    let mut runner = Runner::default();
    let (outcome, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Done, "{told:?}");
    assert!(told.iter().any(|t| matches!(
        t.2,
        State::Done {
            fact: Some(Fact::Answer(_, true)),
            ..
        }
    )));
    // The written model has a UV.
    let mesh = dir.path().join("out/Meshes/SM_ball.glb");
    let own = dir.path().join("with_uv.glb");
    std::fs::rename(mesh, &own).unwrap();
    let how = Options {
        folder: Some(dir.path().join("second")),
        ..Options::default()
    };
    let (outcome, told) = go(&mut runner, &p, &[Task::new(own)], &how);
    assert_eq!(outcome, Outcome::Done, "{told:?}");
    assert!(told.contains(&(0, unwrap, State::Skipped)));
    assert!(dir.path().join("second/Meshes/SM_with_uv.glb").is_file());
}

#[test]
fn maps_with_holes_are_made_again_with_a_wider_reach() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    p.set_bake(Some(Bake {
        reach: Some(Reach {
            front: 0.001,
            back: 0.001,
        }),
        ..quick()
    }));
    let bake = find(&p, |o| matches!(o, Op::Bake { .. }));
    let retry = Op::Retry {
        when: When {
            what: Measure::Missed,
            below: false,
            limit: 1.0,
        },
        times: 6,
        wider: 3.0,
    };
    let retry = p.add(retry, [0.0; 2]).unwrap();
    assert!(p.join(bake.into(), retry));
    let (_, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    let good = |id| {
        told.iter().find_map(|t| match t.2 {
            State::Done {
                fact: Some(Fact::Good(good, tries)),
                ..
            } if t.1 == id => Some((good, tries)),
            _ => None,
        })
    };
    let ((before, _), (after, tries)) = (good(bake).unwrap(), good(retry).unwrap());
    assert!(before < 90.0 && after >= 99.0 && tries > 2 && tries < 7);
}

#[test]
fn a_folder_goes_through_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("in");
    std::fs::create_dir_all(folder.join("deeper")).unwrap();
    for name in ["a_low", "a_high", "b", "deeper/c"] {
        let n = if name.ends_with("high") { 16 } else { 6 };
        ball(&folder.join(format!("{name}.obj")), n, 1.0, 0.0);
    }
    std::fs::write(folder.join("broken.obj"), "v 1 2\nf 1 2 3").unwrap();
    let mut p = chain(dir.path());
    let low = find(&p, |o| {
        matches!(
            o,
            Op::Model {
                slot: Slot::Low,
                ..
            }
        )
    });
    let high = find(&p, |o| {
        matches!(
            o,
            Op::Model {
                slot: Slot::High,
                ..
            }
        )
    });
    let unwrap = find(&p, |o| matches!(o, Op::Unwrap { .. }));
    let op = Op::Files {
        folder: folder.clone(),
        deep: true,
    };
    let files = p.add(op, [0.0; 2]).unwrap();
    assert!(p.join(files.into(), unwrap));
    p.take(&[low, high].into());
    assert_eq!(assets(&folder, false).len(), 3);
    let mut runner = Runner::default();
    let ends: Mutex<Vec<(usize, Result<usize, String>)>> = Mutex::default();
    let options = Options {
        cpu: true,
        ..Options::default()
    };
    let outcome = runner.run(&p, &[], &options, &|| true, &|event| {
        if let Event::Task(at, result) = event {
            ends.lock()
                .unwrap()
                .push((at, result.map(|f| f.len()).map_err(|e| e.to_string())));
        }
    });
    // The broken one does not hold up the others.
    assert_eq!(outcome, Outcome::Failed);
    let ends = ends.into_inner().unwrap();
    let well: Vec<bool> = ends.iter().map(|e| e.1.is_ok()).collect();
    assert_eq!(well, [true, true, false, true], "{ends:?}");
    for name in ["a", "b", "c"] {
        let file = format!("out/Meshes/SM_{name}.glb");
        assert!(dir.path().join(file).is_file(), "{name}");
    }
}

#[test]
fn files_of_others_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = chain(dir.path());
    let mesh = dir.path().join("out/Meshes/SM_ball.glb");
    std::fs::create_dir_all(mesh.parent().unwrap()).unwrap();
    std::fs::write(&mesh, "mine").unwrap();
    let mut runner = Runner::default();
    let (outcome, told) = go(&mut runner, &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Failed);
    let fault = State::Failed(Fault::Exists("SM_ball.glb".to_owned()));
    assert_eq!(told.last().unwrap().2, fault);
    assert_eq!(std::fs::read(&mesh).unwrap(), b"mine");
    let sure = Options {
        replace: true,
        ..Options::default()
    };
    assert_eq!(go(&mut runner, &p, &[], &sure).0, Outcome::Done);
    // Its own files are no longer in the way.
    assert_eq!(
        go(&mut runner, &p, &[], &Options::default()).0,
        Outcome::Done
    );
}

#[test]
fn a_stop_halts_and_the_rest_goes_on_later() {
    let dir = tempfile::tempdir().unwrap();
    let p = chain(dir.path());
    let bake = find(&p, |o| matches!(o, Op::Bake { .. }));
    let mut how = Options {
        stops: [bake].into(),
        ..Options::default()
    };
    let mut runner = Runner::default();
    let (outcome, told) = go(&mut runner, &p, &[], &how);
    assert_eq!(outcome, Outcome::Halted);
    assert_eq!(told.last().unwrap(), &(0, bake, State::Halted));
    how.passed.insert((0, bake));
    let (outcome, told) = go(&mut runner, &p, &[], &how);
    assert_eq!((outcome, kept(&told).len()), (Outcome::Done, 3));
    let cancelled = runner.run(&p, &[], &how, &|| false, &|_| {});
    assert_eq!(cancelled, Outcome::Cancelled);
}

#[test]
fn what_is_missing_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    p.set_uv(None);
    let (_, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert!(told.iter().any(|t| t.2 == State::Failed(Fault::NoUv)));
    let recipe = peltit_project::Recipe::new("r", &p, &[]);
    let (_, told) = go(
        &mut Runner::default(),
        &recipe.project,
        &[],
        &Options::default(),
    );
    let fault = State::Failed(Fault::NoModel(Slot::Low));
    assert!(told.iter().any(|t| t.2 == fault));
    let graph = peltit_material::builtin(peltit_material::Builtin::ALL[0]);
    let mut p = chain(dir.path());
    p.set_materials(vec![Worn::new("a".to_owned(), graph, Area::All)]);
    p.set_export(Some(Export::default()));
    let (_, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert_eq!(told.last().unwrap().2, State::Failed(Fault::NoFolder));
    let loose = p.add(Op::Join, [0.0; 2]).unwrap();
    let only = Options {
        until: Some(loose),
        ..Options::default()
    };
    let (_, told) = go(&mut Runner::default(), &p, &[], &only);
    assert_eq!(told, [(0, loose, State::Failed(Fault::Open))]);
}

#[test]
fn nothing_calls_another_computer_unasked() {
    let dir = tempfile::tempdir().unwrap();
    let far = PathBuf::from("//198.51.100.1/share");
    let mut p = chain(dir.path());
    p.set_export(Some(Export {
        folder: Some(far.clone()),
        ..Export::default()
    }));
    let (_, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert!(matches!(
        told.last().unwrap().2,
        State::Failed(Fault::Network(_))
    ));
    let mut p = Project::default();
    let op = Op::Files {
        folder: far,
        deep: true,
    };
    p.add(op, [0.0; 2]).unwrap();
    let (outcome, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Failed);
    assert!(matches!(told[0].2, State::Failed(Fault::Network(_))));
}

#[test]
fn what_was_written_is_not_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_owned();
    ball(&folder.join("a.obj"), 6, 1.0, 0.0);
    std::fs::create_dir_all(folder.join("out/Meshes")).unwrap();
    ball(&folder.join("out/Meshes/SM_a.obj"), 6, 1.0, 0.0);
    let mut p = Project::default();
    let op = Op::Files {
        folder: folder.clone(),
        deep: true,
    };
    p.add(op, [0.0; 2]).unwrap();
    let options = Options {
        folder: Some(folder.join("out")),
        ..Options::default()
    };
    assert_eq!(Runner::tasks(&p, &[], &options).len(), 1);
    assert_eq!(Runner::tasks(&p, &[], &Options::default()).len(), 2);
}

#[test]
fn the_recipes_of_the_program_work() {
    let dir = tempfile::tempdir().unwrap();
    chain(dir.path());
    for (key, recipe) in crate::recipes::known() {
        let mut p = recipe.project;
        // The same steps, only small.
        for node in p.nodes().to_vec() {
            let op = match node.op {
                Op::Bake { how } => Op::Bake {
                    how: Box::new(Bake {
                        maps: how.maps,
                        ..quick()
                    }),
                },
                Op::Unwrap { how } => Op::Unwrap {
                    how: peltit_uv::Settings {
                        size: 64,
                        padding: 2,
                        ..how
                    },
                },
                Op::Reduce { .. } => Op::Reduce { triangles: 200 },
                _ => continue,
            };
            p.set_op(node.id, op);
        }
        let options = Options {
            folder: Some(dir.path().join(key)),
            ..Options::default()
        };
        let given = tasks_of(
            &[
                dir.path().join("ball_low.obj"),
                dir.path().join("ball_high.obj"),
            ],
            false,
        );
        assert_eq!(given.len(), 1);
        let (outcome, told) = go(&mut Runner::default(), &p, &given, &options);
        assert_eq!(outcome, Outcome::Done, "{key}: {told:?}");
        assert!(dir.path().join(key).is_dir());
    }
}

#[test]
fn a_node_that_lies_aside_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    let loose = p.add(Op::Join, [0.0; 2]).unwrap();
    let (outcome, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Done);
    assert!(told.contains(&(0, loose, State::Skipped)));
    // Where something is to be written the missing joint is told.
    let maps = p.add(Op::Maps { folder: None }, [0.0; 2]).unwrap();
    let (outcome, told) = go(&mut Runner::default(), &p, &[], &Options::default());
    assert_eq!(outcome, Outcome::Failed);
    assert!(told.contains(&(0, maps, State::Failed(Fault::Open))));
}

/// What the brush has left is written, on the first UV and on another one.
#[test]
fn what_is_painted_is_exported_on_any_uv() {
    use peltit_paint::{Brush, Ink, Mark, Marks, Point, What};
    let dir = tempfile::tempdir().unwrap();
    let mut p = chain(dir.path());
    let ink = Ink {
        color: Some([1.0, 0.0, 0.0]),
        ..Ink::default()
    };
    // Around the top of the ball, over all seams that are there.
    let ring = (0..=80).map(|i| {
        let (z, x) = (i as f32 / 80.0 * std::f32::consts::TAU).sin_cos();
        let normal = glam::Vec3::new(x * 0.6, 0.8, z * 0.6);
        Point::new(normal, normal)
    });
    let mark = Mark {
        what: What::Stroke {
            brush: Brush {
                radius: 0.2,
                ..Brush::default()
            },
            paths: vec![ring.collect()],
            up: glam::Vec3::Y,
            curve: None,
        },
        erase: false,
        ink,
        seed: 0,
    };
    let mut layer = Worn::painted("a".to_owned(), None);
    layer.look.marks = Marks::default().with(mark);
    p.set_materials(vec![layer]);
    let mut shares = Vec::new();
    for cut in [
        peltit_uv::Cut::Auto {
            few: false,
            sharp: true,
        },
        peltit_uv::Cut::Auto {
            few: true,
            sharp: false,
        },
    ] {
        let mut uv = p.uv().unwrap().clone();
        uv.cut = cut;
        p.set_uv(Some(uv));
        let out = dir.path().join(format!("out{}", shares.len()));
        p.set_export(Some(Export {
            folder: Some(out.clone()),
            ..Export::default()
        }));
        let (outcome, told) = go(&mut Runner::default(), &p, &[], &Options::default());
        assert_eq!(outcome, Outcome::Done, "{told:?}");
        let textures = out.join("Textures");
        let file = std::fs::read_dir(&textures).unwrap().find_map(|f| {
            let path = f.unwrap().path();
            let name = path.file_name()?.to_string_lossy().into_owned();
            name.contains("_D.").then_some(path)
        });
        let image = peltit_texture::Image::read(&file.unwrap()).unwrap();
        let n = usize::from(image.channels);
        let red = |p: &&[u16]| p[0] > 60000 && p[1] < 6000;
        let count = image.data.chunks(n).filter(red).count();
        shares.push(count as f32 / (image.width * image.height) as f32);
    }
    assert!(shares.iter().all(|s| (0.02..0.6).contains(s)), "{shares:?}");
}
