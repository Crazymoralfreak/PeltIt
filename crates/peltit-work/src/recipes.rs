// SPDX-License-Identifier: Apache-2.0

//! The recipes that come with the program.

use std::path::PathBuf;

use peltit_engines::Preset;
use peltit_project::{Export, Levels, Measure, Op, Project, Recipe, Slot, When, Wire};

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
    out
}
