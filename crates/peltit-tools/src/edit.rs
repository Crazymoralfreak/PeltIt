// SPDX-License-Identifier: Apache-2.0

//! Changes to a pipeline, as an agent words them.

use std::collections::{BTreeMap, BTreeSet};

use peltit_project::{Measure, Op, Project, Slot, When, Wire, from_value, value_of};
use peltit_work::plan::Shelves;
use peltit_work::tell::op_name;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Refusal;

/// A node by its number, or by the name given to it when it was added.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Name {
    Number(u32),
    Word(String),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Add {
        op: String,
        #[serde(default)]
        values: Map<String, Value>,
        /// The nodes it takes from.
        #[serde(default)]
        after: Vec<Name>,
        /// A name for the other changes of this call.
        #[serde(default, rename = "as")]
        word: Option<String>,
    },
    Set {
        node: Name,
        values: Map<String, Value>,
    },
    Remove {
        node: Name,
    },
    Join {
        from: Name,
        to: Name,
        /// From the "no" of a check.
        #[serde(default)]
        no: bool,
    },
    Part {
        from: Name,
        to: Name,
        #[serde(default)]
        no: bool,
    },
}

fn question() -> When {
    When {
        what: Measure::Missed,
        below: false,
        limit: 2.0,
    }
}

/// Every kind of node with its usual values, and what it is for.
pub fn kinds() -> Vec<(Op, &'static str)> {
    vec![
        (
            Op::Model {
                slot: Slot::Low,
                path: Default::default(),
                more: Vec::new(),
                frame: None,
            },
            "Reads a model file. slot: low (the game model that gets the maps), high (the detailed one), cage, decals",
        ),
        (
            Op::Files {
                folder: Default::default(),
                deep: false,
            },
            "Gives the models of a folder one after another; name_low and name_high go together",
        ),
        (
            Op::Repair {
                what: Default::default(),
            },
            "Repairs the geometry",
        ),
        (
            Op::Reduce { triangles: 5000 },
            "Takes triangles away until this many are left; makes a Low-Poly from a High-Poly",
        ),
        (
            Op::Unwrap {
                how: Default::default(),
            },
            "Makes a new UV for the Low-Poly",
        ),
        (
            Op::Levels {
                what: Default::default(),
            },
            "Makes levels of detail (LOD)",
        ),
        (
            Op::Bake {
                how: Box::default(),
            },
            "Bakes maps from the High-Poly to the Low-Poly. Join the low, high, cage and decals models to it",
        ),
        (
            Op::Enlarge {
                times: 2,
                fine: false,
            },
            "Makes baked maps 2 or 4 times larger with a neural network",
        ),
        (
            Op::Material {
                layers: Vec::new(),
                textures: Default::default(),
            },
            "Puts materials on the model. layers may be names from list_library, the lowest first",
        ),
        (
            Op::Check { when: question() },
            "Sends the asset one way if the question holds and the other way (no: true in a join) if not. what: missed (percent of pixels whose rays hit nothing), triangles, faults, no_uv",
        ),
        (
            Op::Retry {
                when: question(),
                times: 3,
                wider: 1.5,
            },
            "Stands right behind a bake and repeats it with longer rays while the question holds",
        ),
        (Op::Join, "Goes on with the first branch that has something"),
        (
            Op::Export {
                how: Box::default(),
            },
            "Writes the model and textures for an engine. preset may be a name from list_library; folder is where the files go",
        ),
        (
            Op::Maps { folder: None },
            "Writes only the baked maps into a folder",
        ),
    ]
}

/// The usual values of a kind. What can say much is only named.
pub fn usual(op: &Op) -> Value {
    let mut value = value_of(op);
    if matches!(op, Op::Export { .. }) {
        value["preset"] = json!("Unreal Engine 5");
        value["folder"] = json!(null);
        value["name"] = json!(null);
    }
    if matches!(op, Op::Maps { .. }) {
        value["folder"] = json!(null);
    }
    value
}

fn wrong(text: impl Into<String>) -> Refusal {
    Refusal::new("arguments", text)
}

/// Whether nothing is said by `value`, so it may be left out of a file.
fn says_nothing(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// Puts `values` over those of `base`, and names become what they stand for.
fn changed(base: &Op, values: &Map<String, Value>, shelves: &Shelves) -> Result<Op, Refusal> {
    let kind = op_name(base);
    let mut whole = value_of(base);
    for (key, value) in values {
        if key == "op" {
            return Err(wrong("the kind of a node cannot change; add another one"));
        }
        let value = match (kind.as_str(), key.as_str(), value) {
            ("export", "preset", Value::String(name)) => {
                let preset = shelves.preset(name).map_err(wrong)?;
                value_of(&preset)
            }
            ("material", "layers", Value::Array(layers)) => {
                let old = whole["layers"].as_array().cloned().unwrap_or_default();
                let layers = layers.iter().map(|layer| match layer {
                    Value::String(name) => {
                        // One that is there stays as it is: with what the
                        // user has painted and set.
                        let mut there = old.iter().enumerate();
                        if let Some((_, kept)) = there.find(|(i, l)| layer_word(*i, l) == *name) {
                            return Ok(kept.clone());
                        }
                        let worn = shelves.material(name).map_err(wrong)?;
                        Ok(value_of(&worn))
                    }
                    other => Ok(other.clone()),
                });
                Value::Array(layers.collect::<Result<_, _>>()?)
            }
            _ => value.clone(),
        };
        whole[key] = value;
    }
    let op: Op = from_value(&whole).map_err(|e| wrong(format!("{kind}: {e}")))?;
    // A misspelt name would be passed over in silence.
    let after = value_of(&op);
    let known = usual(&op);
    let lost = values.iter().find(|(key, value)| {
        after.get(key.as_str()).is_none()
            && known.get(key.as_str()).is_none()
            && !says_nothing(value)
    });
    if let Some((key, _)) = lost {
        return Err(wrong(format!("a {kind} node has no setting called {key}")));
    }
    Ok(op)
}

fn fresh(kind: &str) -> Result<Op, Refusal> {
    let all = kinds();
    let names: Vec<String> = all.iter().map(|k| op_name(&k.0)).collect();
    let mut all = all.into_iter().zip(&names);
    let found = all.find(|(_, name)| *name == kind).map(|((op, _), _)| op);
    found.ok_or_else(|| {
        let names = names.join(", ");
        wrong(format!(
            "there is no node called {kind}; there are: {names}"
        ))
    })
}

/// Makes all changes or none.
pub fn apply(old: &Project, changes: &[Change], shelves: &Shelves) -> Result<Project, Refusal> {
    let mut graph = old.clone();
    let mut words: BTreeMap<String, u32> = BTreeMap::new();
    for (i, change) in changes.iter().enumerate() {
        step(&mut graph, change, shelves, &mut words).map_err(|e| Refusal {
            text: format!("change {}: {}", i + 1, e.text),
            ..e
        })?;
    }
    graph.check().map_err(wrong)?;
    settle(old, &mut graph);
    Ok(graph)
}

/// Puts new nodes behind those they take from, and leaves the others where
/// the user has put them.
fn settle(old: &Project, graph: &mut Project) {
    const STEP: [f32; 2] = [280.0, 170.0];
    if old.nodes().iter().all(|n| n.at.is_none()) {
        graph.scatter();
        return;
    }
    let fresh = graph.nodes().iter().filter(|n| old.node(n.id).is_none());
    let fresh: Vec<u32> = fresh.map(|n| n.id).collect();
    let mut left: BTreeSet<u32> = fresh.iter().copied().collect();
    for id in fresh {
        left.remove(&id);
        let at = |id: u32| graph.node(id).filter(|_| !left.contains(&id))?.at;
        let from = graph.node(id).map(|n| n.inputs.clone()).unwrap_or_default();
        let from = from.iter().filter_map(|w| at(w.node));
        let from = from.reduce(|a, b| if a[0] >= b[0] { a } else { b });
        let taken = graph.nodes().iter().filter(|n| n.id != id);
        let taken: Vec<[f32; 2]> = taken.filter_map(|n| at(n.id)).collect();
        let mut to = match from {
            Some([x, y]) => [x + STEP[0], y],
            None => [
                0.0,
                taken.iter().map(|t| t[1] + STEP[1]).fold(0.0, f32::max),
            ],
        };
        let near = |to: [f32; 2]| {
            let hits = |t: &[f32; 2]| {
                (t[0] - to[0]).abs() < STEP[0] * 0.8 && (t[1] - to[1]).abs() < STEP[1] * 0.8
            };
            taken.iter().any(hits)
        };
        while near(to) {
            to[1] += STEP[1] / 2.0;
        }
        graph.move_to(id, to);
    }
}

fn step(
    graph: &mut Project,
    change: &Change,
    shelves: &Shelves,
    words: &mut BTreeMap<String, u32>,
) -> Result<(), Refusal> {
    let find = |graph: &Project, name: &Name| -> Result<u32, Refusal> {
        let id = match name {
            Name::Number(id) => Some(*id),
            Name::Word(word) => words.get(word).copied().or_else(|| word.parse().ok()),
        };
        let id = id.filter(|id| graph.node(*id).is_some());
        id.ok_or_else(|| wrong(format!("there is no node {name:?}")))
    };
    let joined = |graph: &mut Project, from: Wire, to: u32| -> Result<(), Refusal> {
        if graph.node(to).is_some_and(|n| n.inputs.contains(&from)) || graph.join(from, to) {
            return Ok(());
        }
        let name = |id| graph.node(id).map(|n| op_name(&n.op)).unwrap_or_default();
        let (a, b) = (name(from.node), name(to));
        Err(wrong(format!(
            "node {to} ({b}) cannot take from node {} ({a})",
            from.node
        )))
    };
    match change {
        Change::Add {
            op,
            values,
            after,
            word,
        } => {
            let op = changed(&fresh(op)?, values, shelves)?;
            let after: Vec<u32> = after
                .iter()
                .map(|n| find(graph, n))
                .collect::<Result<_, _>>()?;
            let id = graph.add(op, [0.0; 2]);
            let id = id.ok_or_else(|| wrong("there are too many nodes"))?;
            for from in after {
                joined(graph, from.into(), id)?;
            }
            if let Some(word) = word {
                words.insert(word.clone(), id);
            }
        }
        Change::Set { node, values } => {
            let id = find(graph, node)?;
            let old = graph.node(id).map(|n| n.op.clone());
            let old = old.ok_or_else(|| wrong("there is no such node"))?;
            graph.edit(id, changed(&old, values, shelves)?);
        }
        Change::Remove { node } => {
            let id = find(graph, node)?;
            graph.take(&BTreeSet::from([id]));
        }
        Change::Join { from, to, no } => {
            let (node, to) = (find(graph, from)?, find(graph, to)?);
            joined(graph, Wire { node, no: *no }, to)?;
        }
        Change::Part { from, to, no } => {
            let (node, to) = (find(graph, from)?, find(graph, to)?);
            graph.part(Wire { node, no: *no }, to);
        }
    }
    Ok(())
}

/// What a layer is called to a model; one of the brush may have no name.
fn layer_word(number: usize, layer: &Value) -> String {
    match layer["name"].as_str() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => format!("painted layer {}", number + 1),
    }
}

/// The graph for a model to read. Presets and materials are only named:
/// written out they would fill its memory.
pub fn shown(graph: &Project) -> Value {
    let nodes = graph.nodes().iter().map(|node| {
        let mut value = value_of(node);
        if let Some(preset) = value.get_mut("preset") {
            *preset = preset["name"].clone();
        }
        if let Some(layers) = value.get_mut("layers").and_then(Value::as_array_mut) {
            for (i, layer) in layers.iter_mut().enumerate() {
                *layer = layer_word(i, layer).into();
            }
        }
        if let Some(fields) = value.as_object_mut() {
            fields.remove("at");
        }
        value
    });
    let notes: Vec<&str> = graph.notes.iter().map(|n| n.text.as_str()).collect();
    json!({ "nodes": nodes.collect::<Vec<_>>(), "notes": notes })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn made(changes: Value) -> Result<Project, Refusal> {
        let changes: Vec<Change> = serde_json::from_value(changes).unwrap();
        apply(&Project::default(), &changes, &Shelves::default())
    }

    #[test]
    fn a_whole_pipeline_is_built_by_words() {
        let graph = made(json!([
            { "do": "add", "op": "model", "values": { "path": "/a_low.fbx" }, "as": "low" },
            { "do": "add", "op": "model", "values": { "path": "/a_high.fbx", "slot": "high" }, "as": "high" },
            { "do": "add", "op": "unwrap", "after": ["low"], "as": "uv" },
            { "do": "add", "op": "bake", "values": { "size": 2048 }, "after": ["uv", "high"], "as": "bake" },
            { "do": "add", "op": "material", "values": { "layers": ["rust"] }, "after": ["bake"], "as": "m" },
            { "do": "add", "op": "export", "values": { "preset": "godot", "folder": "/game" }, "after": ["m"] },
        ]))
        .unwrap();
        assert_eq!(graph.nodes().len(), 6);
        assert_eq!(graph.bake().unwrap().size, 2048);
        assert!(graph.export().unwrap().preset.name.contains("Godot"));
        assert_eq!(graph.materials().len(), 1);
        let shown = shown(&graph).to_string();
        assert!(shown.contains("\"layers\":[\"Rust\"]"), "{shown}");
        assert!(shown.len() < 6000, "{}", shown.len());
    }

    #[test]
    fn painted_layers_outlive_a_change_by_words() {
        let mut graph = made(json!([
            { "do": "add", "op": "model", "values": { "path": "/a_low.fbx" }, "as": "low" },
            { "do": "add", "op": "unwrap", "after": ["low"], "as": "uv" },
            { "do": "add", "op": "material", "values": { "layers": ["rust"] }, "after": ["uv"] },
        ]))
        .unwrap();
        let mut layers = graph.materials().to_vec();
        let mut painted = peltit_project::Worn::painted(String::new(), None);
        painted.look.strength = 0.5;
        layers.push(painted.clone());
        graph.set_materials(layers);
        let text = shown(&graph).to_string();
        assert!(text.contains("[\"Rust\",\"painted layer 2\"]"), "{text}");
        let node = graph
            .nodes()
            .iter()
            .find(|n| matches!(n.op, Op::Material { .. }));
        let change = json!([{ "do": "set", "node": node.unwrap().id,
            "values": { "layers": ["painted layer 2", "gold"] } }]);
        let changes: Vec<Change> = serde_json::from_value(change).unwrap();
        let graph = apply(&graph, &changes, &Shelves::default()).unwrap();
        assert_eq!(graph.materials().len(), 2);
        assert!(graph.materials()[0] == painted);
    }

    #[test]
    fn a_change_that_makes_no_sense_says_why() {
        for (change, word) in [
            (json!({ "do": "add", "op": "boke" }), "there are: model"),
            (
                json!({ "do": "add", "op": "bake", "values": { "sise": 2 } }),
                "no setting called sise",
            ),
            (
                json!({ "do": "add", "op": "bake", "values": { "size": "big" } }),
                "bake:",
            ),
            (
                json!({ "do": "add", "op": "bake", "values": { "size": 3 } }),
                "",
            ),
            (json!({ "do": "remove", "node": 9 }), "no node"),
            (
                json!({ "do": "add", "op": "export", "values": { "preset": "Doom" } }),
                "Godot",
            ),
        ] {
            let e = made(json!([change])).unwrap_err();
            assert!(e.text.contains(word), "{}", e.text);
        }
        let e = made(json!([
            { "do": "add", "op": "model", "as": "a" },
            { "do": "add", "op": "retry", "after": ["a"] },
        ]))
        .unwrap_err();
        assert!(e.text.contains("cannot take from"), "{}", e.text);
    }

    #[test]
    fn nodes_stay_where_the_user_has_put_them() {
        let old = made(json!([{ "do": "add", "op": "model" }])).unwrap();
        let mut old = old;
        old.move_to(1, [50.0, 60.0]);
        let changes = json!([
            { "do": "add", "op": "unwrap", "after": [1] },
            { "do": "add", "op": "unwrap", "after": [1] },
        ]);
        let changes: Vec<Change> = serde_json::from_value(changes).unwrap();
        let new = apply(&old, &changes, &Shelves::default()).unwrap();
        let at = |id| new.node(id).unwrap().at.unwrap();
        assert_eq!(at(1), [50.0, 60.0]);
        assert_eq!(at(2), [330.0, 60.0]);
        assert!(at(3)[0] == 330.0 && at(3)[1] > 190.0);
    }

    /// What the guide shows as usual can be given back.
    #[test]
    fn the_usual_values_are_taken() {
        for (op, _) in kinds() {
            let mut values = usual(&op).as_object().unwrap().clone();
            values.remove("op");
            assert_eq!(
                op_name(&changed(&op, &values, &Shelves::default()).unwrap()),
                op_name(&op)
            );
        }
    }
}
