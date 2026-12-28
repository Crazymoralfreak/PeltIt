// SPDX-License-Identifier: Apache-2.0

//! A project is a graph: nodes that read, change and make things, joined by
//! what flows between them. The pages of the window change the nodes of the
//! standard chain, the canvas shows the same graph.
//!
//! The file `.peltit` is a ZIP archive with `project.json`; painted layers
//! will lie beside it. Models stay where they are, the project has only
//! their paths: relative for what lies next to the project, so a folder can
//! be moved or handed over as a whole.

mod file;
mod history;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use peltit_bake::Settings as Bake;
use peltit_engines::Preset;
use peltit_graph::{Channel, Graph};
use peltit_material::{Adjust, Scheme};
use peltit_mesh::{Frame, Repair};
use peltit_uv::Settings;
use serde::{Deserialize, Serialize};

pub use file::{Error, Loaded, load, read, save, write};
pub use history::History;

/// The version of the file. It grows when an older PeltIt could not read
/// the file rightly.
pub const FORMAT: u32 = 3;
pub const EXTENSION: &str = "peltit";

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    High,
    Low,
    Cage,
    /// Lies over the High-Poly.
    Decals,
}

impl Slot {
    pub const ALL: [Slot; 4] = [Slot::High, Slot::Low, Slot::Cage, Slot::Decals];
}

/// What a node does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Reads a model.
    Model {
        slot: Slot,
        path: PathBuf,
        /// More files whose models share the map of this one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        more: Vec<PathBuf>,
        /// For files that do not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<Frame>,
    },
    /// Repairs the model of its input.
    Repair {
        #[serde(flatten)]
        what: Repair,
    },
    /// Gives the model of its input a new UV.
    Unwrap {
        #[serde(flatten)]
        how: Settings,
    },
    /// Takes triangles away, so the model of its input becomes a Low-Poly.
    Reduce { triangles: u32 },
    /// Makes levels of detail from the model of its input.
    Levels {
        #[serde(flatten)]
        what: Levels,
    },
    /// Makes maps. It takes from the Low-Poly first, then from what there is
    /// of the High-Poly, the cage and the decals, in this order.
    Bake {
        #[serde(flatten)]
        how: Box<Bake>,
    },
    /// Puts materials on the Low-Poly; the baked maps come from its input.
    Material {
        layers: Vec<Worn>,
        #[serde(default)]
        textures: Textures,
    },
    /// Writes the asset for an engine.
    Export {
        #[serde(flatten)]
        how: Box<Export>,
    },
}

/// Where the asset goes, and how. The preset is here as a whole: the one it
/// was taken from may change or be missing on another computer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub preset: Preset,
    /// None: the name of the Low-Poly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

impl Export {
    fn is_sound(&self) -> bool {
        let short = |n: &String| n.chars().count() <= 200;
        self.preset.check().is_ok() && self.name.as_ref().is_none_or(short)
    }
}

/// Which part of the model a material covers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Area {
    #[default]
    All,
    /// What has this material in the file of the model.
    Material { name: String },
    /// The island of this triangle of a part. It holds as long as the
    /// triangles are those of `shape`.
    Island {
        part: u32,
        triangle: u32,
        shape: u64,
    },
}

/// A material on the model. Later ones cover those before them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Worn {
    pub name: String,
    pub graph: Graph,
    #[serde(default)]
    pub on: Area,
    /// How often its images and noises repeat across the map.
    #[serde(default = "once")]
    pub times: [u32; 2],
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub adjust: BTreeMap<Channel, Adjust>,
    #[serde(default)]
    pub hidden: bool,
}

/// How the textures of the materials are written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Textures {
    /// None: as large as the baked maps.
    pub size: Option<u32>,
    /// Green of the normals down, as DirectX and Unreal want it.
    pub flip_y: bool,
    /// Images that hold several channels.
    pub packed: Vec<Scheme>,
}

impl Textures {
    fn is_sound(&self) -> bool {
        self.size.is_none_or(|s| (16..=16384).contains(&s))
            && self.packed.len() <= 32
            && self.packed.iter().all(Scheme::is_sound)
    }
}

fn once() -> [u32; 2] {
    [1, 1]
}

impl Worn {
    /// As many as fit into the bits of a pixel's mask.
    pub const MOST: usize = 32;

    pub fn new(name: String, graph: Graph, on: Area) -> Self {
        Self {
            name,
            graph,
            on,
            times: once(),
            offset: [0.0; 2],
            adjust: BTreeMap::new(),
            hidden: false,
        }
    }

    fn check(&self) -> Result<(), String> {
        let adjust = self.adjust.values().all(Adjust::is_sound);
        let times = adjust && self.times.iter().all(|t| (1..=512).contains(t));
        if !times || !self.offset.iter().all(|o| (0.0..=1.0).contains(o)) {
            return Err(format!("the material {} has senseless numbers", self.name));
        }
        self.graph.check()
    }
}

/// Levels of detail after the first one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    /// The share of the triangles each keeps, from 0 to 1.
    pub shares: Vec<f32>,
    /// Each gets maps of its own; else all use those of the first.
    pub bake: bool,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            shares: vec![0.5, 0.25, 0.12],
            bake: false,
        }
    }
}

impl Levels {
    pub const MOST: usize = 7;

    fn is_sound(&self) -> bool {
        (1..=Self::MOST).contains(&self.shares.len())
            && self.shares.iter().all(|s| (0.001..=1.0).contains(s))
    }
}

impl Op {
    /// How many nodes it takes from.
    fn inputs(&self) -> std::ops::RangeInclusive<usize> {
        match self {
            Op::Model { .. } => 0..=0,
            Op::Repair { .. }
            | Op::Unwrap { .. }
            | Op::Reduce { .. }
            | Op::Levels { .. }
            | Op::Material { .. }
            | Op::Export { .. } => 1..=1,
            Op::Bake { .. } => 1..=4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    #[serde(flatten)]
    pub op: Op,
    /// The nodes it takes from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<u32>,
}

/// All that makes one model of the asset.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub more: Vec<PathBuf>,
    pub frame: Option<Frame>,
    pub repair: Option<Repair>,
    /// The triangles that are left of the model.
    pub reduce: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    nodes: Vec<Node>,
}

impl Project {
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn model(&self, wanted: Slot) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| matches!(&n.op, Op::Model { slot, .. } if *slot == wanted))
    }

    /// The first node behind `id` that does what is `wanted`.
    fn after(&self, id: u32, wanted: fn(&Op) -> bool) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| wanted(&n.op) && n.inputs.first() == Some(&id))
    }

    fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The nodes of a model: reading, repair, reduction.
    fn chain(&self, slot: Slot) -> [Option<u32>; 3] {
        let id = self.model(slot).map(|n| n.id);
        let repair = id.and_then(|i| self.after(i, |o| matches!(o, Op::Repair { .. })));
        let repair = repair.map(|n| n.id);
        let last = repair.or(id);
        let reduce = last.and_then(|i| self.after(i, |o| matches!(o, Op::Reduce { .. })));
        [id, repair, reduce.map(|n| n.id)]
    }

    /// The last node of a model before its UV.
    fn end(&self, slot: Slot) -> Option<u32> {
        self.chain(slot).into_iter().flatten().last()
    }

    /// What is made from the Low-Poly: UV, levels, maps, materials, files.
    fn made(&self) -> [Option<u32>; 5] {
        let Some(end) = self.end(Slot::Low) else {
            return [None; 5];
        };
        let of = |id: u32, wanted| self.after(id, wanted).map(|n| n.id);
        let uv = of(end, |o| matches!(o, Op::Unwrap { .. }));
        let last = uv.unwrap_or(end);
        let levels = of(last, |o| matches!(o, Op::Levels { .. }));
        let last = levels.unwrap_or(last);
        let bake = of(last, |o| matches!(o, Op::Bake { .. }));
        let last = bake.unwrap_or(last);
        let material = of(last, |o| matches!(o, Op::Material { .. }));
        let last = material.unwrap_or(last);
        let export = of(last, |o| matches!(o, Op::Export { .. }));
        [uv, levels, bake, material, export]
    }

    /// Joins what is made from the Low-Poly anew after a change.
    fn join(&mut self, made: [Option<u32>; 5]) {
        let [uv, levels, bake, material, export] = made;
        let Some(mut last) = self.end(Slot::Low) else {
            self.nodes.retain(|n| !made.contains(&Some(n.id)));
            return;
        };
        let others = [Slot::High, Slot::Cage, Slot::Decals].map(|s| self.end(s));
        for id in [uv, levels].into_iter().flatten() {
            if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                node.inputs = vec![last];
                last = id;
            }
        }
        if let Some(node) = self.nodes.iter_mut().find(|n| Some(n.id) == bake) {
            node.inputs = std::iter::once(last)
                .chain(others.into_iter().flatten())
                .collect();
            last = node.id;
        }
        for id in [material, export].into_iter().flatten() {
            if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                node.inputs = vec![last];
                last = id;
            }
        }
        self.sort();
    }

    /// The standard chain of a model.
    pub fn source(&self, slot: Slot) -> Option<Source> {
        let [id, repair, reduce] = self.chain(slot).map(|i| i.and_then(|i| self.node(i)));
        let Op::Model {
            path, more, frame, ..
        } = &id?.op
        else {
            return None;
        };
        Some(Source {
            path: path.clone(),
            more: more.clone(),
            frame: *frame,
            repair: repair.and_then(|n| match n.op {
                Op::Repair { what } => Some(what),
                _ => None,
            }),
            reduce: reduce.and_then(|n| match n.op {
                Op::Reduce { triangles } => Some(triangles),
                _ => None,
            }),
        })
    }

    /// Changes the nodes of a model; a place keeps its nodes, so what takes
    /// from them later stays joined.
    pub fn set_source(&mut self, slot: Slot, source: Option<Source>) {
        let made = self.made();
        let [old, old_repair, old_reduce] = self.chain(slot);
        let gone = |p: &mut Self, id: Option<u32>| p.nodes.retain(|n| Some(n.id) != id);
        let Some(source) = source else {
            for id in [old, old_repair, old_reduce] {
                gone(self, id);
            }
            self.join(made);
            return;
        };
        let op = Op::Model {
            slot,
            path: source.path,
            more: source.more,
            frame: source.frame,
        };
        let mut last = self.put(old, op, Vec::new());
        match source.repair {
            Some(what) => last = self.put(old_repair, Op::Repair { what }, vec![last]),
            None => gone(self, old_repair),
        }
        match source.reduce {
            Some(triangles) => {
                self.put(old_reduce, Op::Reduce { triangles }, vec![last]);
            }
            None => gone(self, old_reduce),
        }
        self.join(made);
    }

    /// How the Low-Poly is unwrapped; None leaves it as it is.
    pub fn uv(&self) -> Option<&Settings> {
        match &self.node(self.made()[0]?)?.op {
            Op::Unwrap { how } => Some(how),
            _ => None,
        }
    }

    pub fn set_uv(&mut self, how: Option<Settings>) {
        self.set_made(0, how.map(|how| Op::Unwrap { how }));
    }

    pub fn levels(&self) -> Option<&Levels> {
        match &self.node(self.made()[1]?)?.op {
            Op::Levels { what } => Some(what),
            _ => None,
        }
    }

    pub fn set_levels(&mut self, what: Option<Levels>) {
        self.set_made(1, what.map(|what| Op::Levels { what }));
    }

    /// How the maps are baked.
    pub fn bake(&self) -> Option<&Bake> {
        match &self.node(self.made()[2]?)?.op {
            Op::Bake { how } => Some(how),
            _ => None,
        }
    }

    pub fn set_bake(&mut self, how: Option<Bake>) {
        self.set_made(2, how.map(|how| Op::Bake { how: Box::new(how) }));
    }

    /// The materials on the Low-Poly, the lowest first.
    pub fn materials(&self) -> &[Worn] {
        match self.made()[3].and_then(|id| self.node(id)).map(|n| &n.op) {
            Some(Op::Material { layers, .. }) => layers,
            _ => &[],
        }
    }

    pub fn set_materials(&mut self, layers: Vec<Worn>) {
        let textures = self.textures();
        let op = (!layers.is_empty()).then_some(Op::Material { layers, textures });
        self.set_made(3, op);
    }

    pub fn textures(&self) -> Textures {
        match self.made()[3].and_then(|id| self.node(id)).map(|n| &n.op) {
            Some(Op::Material { textures, .. }) => textures.clone(),
            _ => Textures::default(),
        }
    }

    pub fn set_textures(&mut self, how: Textures) {
        let id = self.made()[3];
        let node = self.nodes.iter_mut().find(|n| Some(n.id) == id);
        if let Some(Op::Material { textures, .. }) = node.map(|n| &mut n.op) {
            *textures = how;
        }
    }

    pub fn export(&self) -> Option<&Export> {
        match &self.node(self.made()[4]?)?.op {
            Op::Export { how } => Some(how),
            _ => None,
        }
    }

    pub fn set_export(&mut self, how: Option<Export>) {
        self.set_made(4, how.map(|how| Op::Export { how: Box::new(how) }));
    }

    fn set_made(&mut self, at: usize, op: Option<Op>) {
        let Some(end) = self.end(Slot::Low) else {
            return;
        };
        let mut made = self.made();
        match op {
            Some(op) => made[at] = Some(self.put(made[at], op, vec![end])),
            None => {
                let gone = made[at].take();
                self.nodes.retain(|n| Some(n.id) != gone);
            }
        }
        self.join(made);
    }

    /// Puts every node behind those it takes from.
    fn sort(&mut self) {
        let mut left = std::mem::take(&mut self.nodes);
        while !left.is_empty() {
            let ready = left
                .iter()
                .position(|n| !left.iter().any(|o| n.inputs.contains(&o.id)));
            // A circle cannot come from the changes made here.
            self.nodes.push(left.remove(ready.unwrap_or(0)));
        }
    }

    fn put(&mut self, id: Option<u32>, op: Op, inputs: Vec<u32>) -> u32 {
        if let Some(node) = self.nodes.iter_mut().find(|n| Some(n.id) == id) {
            (node.op, node.inputs) = (op, inputs);
            return node.id;
        }
        let used: BTreeSet<u32> = self.nodes.iter().map(|n| n.id).collect();
        let id = (1..=u32::MAX).find(|i| !used.contains(i)).unwrap_or(0);
        self.nodes.push(Node { id, op, inputs });
        id
    }

    /// Whether the graph makes sense: a file may say anything.
    fn check(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        let mut slots = BTreeSet::new();
        for node in &self.nodes {
            if !node.op.inputs().contains(&node.inputs.len()) {
                return Err(format!("node {} has a wrong number of inputs", node.id));
            }
            // Nodes stand in the order they work in, so there are no loops.
            if let Some(id) = node.inputs.iter().find(|id| !seen.contains(*id)) {
                return Err(format!("node {} takes from {id}, not before it", node.id));
            }
            if !seen.insert(node.id) {
                return Err(format!("node {} is there twice", node.id));
            }
            if let Op::Material { layers, .. } = &node.op {
                layers.iter().try_for_each(Worn::check)?;
            }
            let sound = match &node.op {
                Op::Material { layers, textures } => {
                    (1..=Worn::MOST).contains(&layers.len()) && textures.is_sound()
                }
                Op::Unwrap { how } => how.is_sound(),
                Op::Bake { how } => how.is_sound(),
                Op::Levels { what } => what.is_sound(),
                Op::Reduce { triangles } => *triangles > 0,
                Op::Export { how } => how.is_sound(),
                Op::Model { .. } | Op::Repair { .. } => true,
            };
            if !sound {
                return Err(format!("node {} has senseless numbers", node.id));
            }
            if let Op::Model { slot, frame, .. } = &node.op {
                if !slots.insert(*slot) {
                    return Err(format!("{slot:?} is there twice"));
                }
                if frame.is_some_and(|f| !(f.unit.is_finite() && f.unit > 0.0)) {
                    return Err("a unit is not a positive number".to_owned());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
