// SPDX-License-Identifier: Apache-2.0

//! The recipes that come with the program.

use std::path::{Path, PathBuf};

use peltit_engines::Preset;
use peltit_project::{Export, Levels, Measure, Op, Project, RECIPE, Recipe, Slot, When, Wire};

/// From a pair of models to the files of an engine. A model without a UV gets
/// one, and maps with holes are made again.
fn asset(preset: &Preset) -> Option<Project> {
    let mut p = Project::default();
    let model = |slot| Op::Model {
        slot,
        path: PathBuf::new(),
        more: Vec::new(),
        frame: None,
    };
    let low = p.add(model(Slot::Low), [0.0, 0.0])?;
    let high = p.add(model(Slot::High), [0.0, 220.0])?;
    let when = When {
        what: Measure::NoUv,
        below: false,
        limit: 0.0,
    };
    let ask = p.add(Op::Check { when }, [260.0, 0.0])?;
    let how = peltit_uv::Settings::default();
    let unwrap = p.add(Op::Unwrap { how }, [520.0, -80.0])?;
    let join = p.add(Op::Join, [780.0, 0.0])?;
    let how = Box::default();
    let bake = p.add(Op::Bake { how }, [1040.0, 0.0])?;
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
    let retry = p.add(retry, [1300.0, 0.0])?;
    let how = Box::new(Export {
        preset: preset.clone(),
        ..Export::default()
    });
    let export = p.add(Op::Export { how }, [1560.0, 0.0])?;
    let no = Wire {
        node: ask,
        no: true,
    };
    let joints = [
        (low.into(), ask),
        (ask.into(), unwrap),
        (unwrap.into(), join),
        (no, join),
        (join.into(), bake),
        (high.into(), bake),
        (bake.into(), retry),
        (retry.into(), export),
    ];
    joints.iter().all(|(a, b)| p.join(*a, *b)).then_some(p)
}

/// Only a High-Poly is needed: the rest is made from it.
fn from_high(preset: &Preset) -> Project {
    let mut p = Project::default();
    for slot in [Slot::Low, Slot::High] {
        let source = peltit_project::Source {
            path: PathBuf::new(),
            more: Vec::new(),
            frame: None,
            repair: None,
            reduce: (slot == Slot::Low).then_some(5000),
        };
        p.set_source(slot, Some(source));
    }
    p.set_uv(Some(peltit_uv::Settings::default()));
    p.set_levels(Some(Levels::default()));
    p.set_bake(Some(peltit_bake::Settings::default()));
    p.set_export(Some(Export {
        preset: preset.clone(),
        ..Export::default()
    }));
    p
}

/// Each with the key of its texts; the name in it is for the command line.
pub fn known() -> Vec<(&'static str, Recipe)> {
    let presets = Preset::known();
    let find = |name: &str| presets.iter().find(|p| p.name == name);
    let keys = [
        ("unreal", "Unreal Engine 5"),
        ("unity-urp", "Unity URP"),
        ("unity-hdrp", "Unity HDRP"),
        ("godot", "Godot 4"),
    ];
    let mut out: Vec<(&str, Recipe)> = keys
        .into_iter()
        .filter_map(|(key, name)| {
            let p = asset(find(name)?)?;
            Some((key, Recipe::new(name, &p, &[])))
        })
        .collect();
    if let Some(preset) = find("Unreal Engine 5") {
        let recipe = Recipe::new("From High-Poly", &from_high(preset), &[]);
        out.push(("from-high", recipe));
    }
    // The canvas arranges them.
    out.iter_mut().for_each(|r| r.1.project.scatter());
    out
}

/// The pipeline of a project for many other models: what belongs to its own
/// Low-Poly is left out, models without a UV get one, and there is a node
/// that writes.
pub fn for_many(project: &Project) -> Project {
    let mut p = Recipe::new("", project, &[Slot::High, Slot::Decals]).project;
    let find = |p: &Project, wanted: fn(&Op) -> bool| {
        let node = p.nodes().iter().find(|n| wanted(&n.op));
        node.map(|n| (n.id, p.main(n)))
    };
    let bake = find(&p, |op| matches!(op, Op::Bake { .. }));
    if let (None, Some((bake, Some(from)))) = (p.uv(), bake) {
        give_uv(&mut p, from, bake);
    }
    if find(&p, |op| !op.gives()).is_none() {
        let last = p.nodes().iter().rev();
        let last = last.filter(|n| p.kind(n.id) == Some(peltit_project::Kind::Maps));
        if let Some(last) = last.map(|n| n.id).next()
            && let Some(maps) = p.add(Op::Maps { folder: None }, [0.0; 2])
        {
            p.join(last.into(), maps);
        }
    }
    p
}

/// Puts a check between `from` and `to` that unwraps what has no UV.
fn give_uv(p: &mut Project, from: Wire, to: u32) -> Option<()> {
    let when = When {
        what: Measure::NoUv,
        below: false,
        limit: 0.0,
    };
    let ask = p.add(Op::Check { when }, [0.0; 2])?;
    let how = peltit_uv::Settings::default();
    let unwrap = p.add(Op::Unwrap { how }, [0.0; 2])?;
    let join = p.add(Op::Join, [0.0; 2])?;
    let no = Wire {
        node: ask,
        no: true,
    };
    let joints = [
        (from, ask),
        (ask.into(), unwrap),
        (unwrap.into(), join),
        (no, join),
        (join.into(), to),
    ];
    for (a, b) in joints {
        p.join(a, b);
    }
    Some(())
}

/// A name for a file that no other recipe has.
pub fn free(folder: &Path, name: &str) -> PathBuf {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let plain = match plain.trim() {
        "" => "recipe",
        plain => plain,
    };
    let numbered = (2..).map(|i| format!("{plain} {i}"));
    std::iter::once(plain.to_owned())
        .chain(numbered)
        .map(|n| folder.join(format!("{n}.{RECIPE}")))
        .find(|f| !f.exists())
        .unwrap_or_else(|| folder.join(format!("{plain}.{RECIPE}")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_project_becomes_a_pipeline_for_many() {
        let mut p = Project::default();
        for slot in [Slot::Low, Slot::High] {
            let source = peltit_project::Source {
                path: format!("{slot:?}.glb").into(),
                more: Vec::new(),
                frame: None,
                repair: None,
                reduce: None,
            };
            p.set_source(slot, Some(source));
        }
        p.set_bake(Some(peltit_bake::Settings::default()));
        let many = for_many(&p);
        assert!(many.source(Slot::Low).is_none() && many.source(Slot::High).is_some());
        let count = |wanted: fn(&Op) -> bool| {
            let all = many.nodes().iter();
            all.filter(|n| wanted(&n.op)).count()
        };
        assert_eq!(count(|op| matches!(op, Op::Unwrap { .. })), 1);
        assert_eq!(count(|op| matches!(op, Op::Maps { .. })), 1);
        let mut all = many.nodes().iter();
        let bake = all.find(|n| matches!(n.op, Op::Bake { .. })).unwrap();
        let from = many.main(bake).unwrap().node;
        assert_eq!(many.node(from).unwrap().op, Op::Join);
        assert_eq!(bake.inputs.len(), 2);
        // Twice would be once too often.
        assert_eq!(for_many(&many).nodes().len(), many.nodes().len());
    }
}
