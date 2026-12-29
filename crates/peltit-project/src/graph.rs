// SPDX-License-Identifier: Apache-2.0

//! The graph of a project: the standard chain that the pages change, and
//! the free form of the canvas. Both work on the same nodes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use peltit_bake::Settings as Bake;
use peltit_mesh::{Frame, Repair};
use peltit_paint::Way;
use peltit_uv::Settings;
use serde::{Deserialize, Serialize};

use crate::{Export, Levels, Op, Slot, Textures, Worn};

/// The most nodes of a project.
pub const MOST: usize = 500;
/// The most branches that one node joins.
pub const BRANCHES: usize = 6;

/// Where a node takes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "Raw", into = "Raw")]
pub struct Wire {
    pub node: u32,
    /// From the "no" of a check.
    pub no: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Raw {
    Plain(u32),
    No { no: u32 },
}

impl From<Raw> for Wire {
    fn from(raw: Raw) -> Self {
        match raw {
            Raw::Plain(node) => Self { node, no: false },
            Raw::No { no } => Self { node: no, no: true },
        }
    }
}

impl From<Wire> for Raw {
    fn from(wire: Wire) -> Self {
        if wire.no {
            Raw::No { no: wire.node }
        } else {
            Raw::Plain(wire.node)
        }
    }
}

impl From<u32> for Wire {
    fn from(node: u32) -> Self {
        Self { node, no: false }
    }
}

/// What flows between nodes. Each holds all of those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Mesh,
    Maps,
    /// With its materials.
    Asset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    #[serde(flatten)]
    pub op: Op,
    /// The nodes it takes from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Wire>,
    /// Where it was put on the canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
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

/// A frame on the canvas with words on it; nodes in it move along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    pub at: [f32; 2],
    pub size: [f32; 2],
}

impl Note {
    /// The smallest a frame can be drawn.
    pub const LEAST: [f32; 2] = [120.0, 60.0];

    fn is_sound(&self) -> bool {
        let near = |x: &f32| x.abs() < 1e6;
        self.at.iter().chain(&self.size).all(near)
            && self.size.iter().all(|s| *s > 0.0)
            && self.text.chars().count() <= 2000
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub(crate) nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
}

impl Op {
    /// The place in the standard chain; None for what only passes on.
    fn rank(&self) -> Option<u8> {
        Some(match self {
            Op::Model { .. } | Op::Files { .. } => 0,
            Op::Repair { .. } => 1,
            Op::Reduce { .. } => 2,
            Op::Unwrap { .. } => 3,
            Op::Levels { .. } => 4,
            Op::Bake { .. } => 5,
            Op::Enlarge { .. } => 6,
            Op::Material { .. } => 7,
            Op::Export { .. } | Op::Maps { .. } => 8,
            Op::Check { .. } | Op::Retry { .. } | Op::Join => return None,
        })
    }

    /// The most nodes it takes from.
    pub fn inputs(&self) -> usize {
        match self {
            Op::Model { .. } | Op::Files { .. } => 0,
            Op::Bake { .. } => 4,
            Op::Join => BRANCHES,
            _ => 1,
        }
    }

    /// Whether something can take from it.
    pub fn gives(&self) -> bool {
        !matches!(self, Op::Export { .. } | Op::Maps { .. })
    }
}

impl Project {
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.notes.is_empty()
    }

    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    fn model(&self, wanted: Slot) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| matches!(&n.op, Op::Model { slot, .. } if *slot == wanted))
    }

    /// What the models behind a node are for.
    pub fn slot_of(&self, id: u32) -> Slot {
        let mut now = id;
        // Nodes stand behind those they take from, so this ends.
        for _ in 0..self.nodes.len() {
            let Some(node) = self.node(now) else { break };
            match (&node.op, node.inputs.first()) {
                (Op::Model { slot, .. }, _) => return *slot,
                (Op::Bake { .. }, _) | (_, None) => break,
                (_, Some(wire)) => now = wire.node,
            }
        }
        Slot::Low
    }

    /// Where the asset itself comes from: of all that maps are made from,
    /// this is the Low-Poly.
    pub fn main(&self, node: &Node) -> Option<Wire> {
        match node.op {
            Op::Bake { .. } => self.model_of(node, Slot::Low),
            _ => node.inputs.first().copied(),
        }
    }

    /// Which model a bake takes for `slot`.
    pub fn model_of(&self, node: &Node, slot: Slot) -> Option<Wire> {
        let mut all = node.inputs.iter();
        all.find(|w| self.slot_of(w.node) == slot).copied()
    }

    /// What flows out of a node.
    pub fn kind(&self, id: u32) -> Option<Kind> {
        let node = self.node(id)?;
        match node.op {
            Op::Model { .. }
            | Op::Files { .. }
            | Op::Repair { .. }
            | Op::Reduce { .. }
            | Op::Unwrap { .. }
            | Op::Levels { .. } => Some(Kind::Mesh),
            Op::Bake { .. } | Op::Retry { .. } | Op::Enlarge { .. } => Some(Kind::Maps),
            Op::Material { .. } => Some(Kind::Asset),
            // Only as much as every branch has.
            Op::Check { .. } | Op::Join => {
                let kinds = node.inputs.iter().filter_map(|w| self.kind(w.node));
                Some(kinds.min().unwrap_or(Kind::Mesh))
            }
            Op::Export { .. } | Op::Maps { .. } => None,
        }
    }

    /// Whether `op` can take what comes out of `from`.
    pub fn fits(&self, op: &Op, from: Wire) -> bool {
        let Some(source) = self.node(from.node).filter(|n| n.op.gives()) else {
            return false;
        };
        if from.no && !matches!(source.op, Op::Check { .. }) {
            return false;
        }
        let Some(kind) = self.kind(from.node) else {
            return false;
        };
        match op {
            Op::Model { .. } | Op::Files { .. } => false,
            Op::Repair { .. } | Op::Reduce { .. } => kind == Kind::Mesh,
            Op::Unwrap { .. } | Op::Levels { .. } => {
                kind == Kind::Mesh && self.slot_of(from.node) == Slot::Low
            }
            Op::Bake { .. } => kind == Kind::Mesh,
            // It makes the maps again, so it must know how.
            Op::Retry { .. } => matches!(source.op, Op::Bake { .. }),
            Op::Enlarge { .. } => kind == Kind::Maps,
            Op::Material { .. } => kind != Kind::Asset && self.slot_of(from.node) == Slot::Low,
            Op::Check { when } => when.what.needs() <= kind,
            Op::Join => true,
            Op::Maps { .. } => kind >= Kind::Maps,
            Op::Export { .. } => self.slot_of(from.node) == Slot::Low,
        }
    }

    /// The first node behind `id` that does more than pass on.
    fn origin(&self, id: u32) -> u32 {
        let mut now = id;
        for _ in 0..self.nodes.len() {
            match self.node(now) {
                Some(n) if n.op.rank().is_none() && !n.inputs.is_empty() => now = n.inputs[0].node,
                _ => break,
            }
        }
        now
    }

    /// The first node after `id` that does what is `wanted`.
    fn after(&self, id: u32, wanted: fn(&Op) -> bool) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| wanted(&n.op) && self.main(n).map(|w| self.origin(w.node)) == Some(id))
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
    pub(crate) fn made(&self) -> [Option<u32>; 5] {
        let Some(mut last) = self.end(Slot::Low) else {
            return [None; 5];
        };
        let wanted: [fn(&Op) -> bool; 5] = [
            |o| matches!(o, Op::Unwrap { .. }),
            |o| matches!(o, Op::Levels { .. }),
            |o| matches!(o, Op::Bake { .. }),
            |o| matches!(o, Op::Material { .. }),
            |o| matches!(o, Op::Export { .. }),
        ];
        wanted.map(|w| {
            let id = self.after(last, w).map(|n| n.id);
            last = id.unwrap_or(last);
            id
        })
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
        // A recipe leaves the model open.
        if path.as_os_str().is_empty() {
            return None;
        }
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
    /// from them stays joined.
    pub fn set_source(&mut self, slot: Slot, source: Option<Source>) {
        let [old, repair, reduce] = self.chain(slot);
        let Some(source) = source else {
            for id in [reduce, repair].into_iter().flatten() {
                self.bypass(id);
            }
            if let Some(id) = old {
                self.uproot(id);
            }
            return;
        };
        if slot == Slot::Low {
            self.move_strokes(&source);
        }
        let op = Op::Model {
            slot,
            path: source.path,
            more: source.more,
            frame: source.frame,
        };
        let id = match old {
            Some(id) => {
                self.set_op(id, op);
                id
            }
            None => {
                let id = self.push(op, Vec::new());
                let bake = self.made()[2];
                if slot != Slot::Low
                    && let Some(bake) = bake.and_then(|b| self.node_mut(b))
                {
                    bake.inputs.push(id.into());
                    self.sort();
                }
                id
            }
        };
        let repair = self.set_step(id, repair, source.repair.map(|what| Op::Repair { what }));
        let reduction = source.reduce.map(|triangles| Op::Reduce { triangles });
        self.set_step(repair.unwrap_or(id), reduce, reduction);
    }

    /// What is painted stays on the model when its unit or its axes change.
    fn move_strokes(&mut self, new: &Source) {
        let old = self.source(Slot::Low).filter(|s| s.path == new.path);
        let frames = old.and_then(|s| s.frame).zip(new.frame);
        let Some((from, to)) = frames.filter(|(a, b)| a != b && a.unit > 0.0) else {
            return;
        };
        let scale = to.unit / from.unit;
        let turn = |v| from.turned(to, v);
        let mut layers = self.materials().to_vec();
        for look in layers.iter_mut().map(|l| &mut l.look) {
            look.marks = look.marks.moved(&turn, scale);
            look.lay.size *= scale;
            if let Way::Camera { right, up } = &mut look.lay.way {
                (*right, *up) = (turn(*right), turn(*up));
            }
        }
        if layers != self.materials() {
            self.set_materials(layers);
        }
    }

    /// Puts, changes or takes away the step behind `last`.
    fn set_step(&mut self, last: u32, old: Option<u32>, op: Option<Op>) -> Option<u32> {
        match (old, op) {
            (Some(id), Some(op)) => {
                self.set_op(id, op);
                Some(id)
            }
            (None, Some(op)) => Some(self.insert(last, op)),
            (Some(id), None) => {
                self.bypass(id);
                None
            }
            (None, None) => None,
        }
    }

    /// Puts a step behind `last`, before all that comes later in the chain.
    fn insert(&mut self, last: u32, op: Op) -> u32 {
        let rank = op.rank().unwrap_or(0);
        let later = |p: &Self, w: Wire| {
            let mut all = p.nodes.iter();
            all.any(|n| n.inputs.contains(&w) && n.op.rank().is_some_and(|r| r > rank))
        };
        let mut from = Wire::from(last);
        // What only passes on belongs to the step it stands behind.
        for _ in 0..self.nodes.len() {
            let mut next = self.nodes.iter();
            let next = next.find(|n| n.op.rank().is_none() && n.inputs.contains(&from));
            let Some(next) = next else { break };
            let (yes, no) = (
                Wire::from(next.id),
                Wire {
                    node: next.id,
                    no: true,
                },
            );
            let is_check = matches!(next.op, Op::Check { .. });
            from = if is_check && !later(self, yes) && later(self, no) {
                no
            } else {
                yes
            };
        }
        let id = self.push(op, vec![from]);
        for node in &mut self.nodes {
            if node.id != id && node.op.rank().is_some_and(|r| r > rank) {
                let same = node.inputs.iter_mut().filter(|w| **w == from);
                same.for_each(|w| *w = id.into());
            }
        }
        self.tidy();
        id
    }

    fn push(&mut self, op: Op, inputs: Vec<Wire>) -> u32 {
        let used: BTreeSet<u32> = self.nodes.iter().map(|n| n.id).collect();
        let id = (1..=u32::MAX).find(|i| !used.contains(i)).unwrap_or(0);
        self.nodes.push(Node {
            id,
            op,
            inputs,
            at: None,
        });
        id
    }

    /// Takes a node away; what took from it takes from what it took from.
    fn bypass(&mut self, id: u32) {
        let Some(from) = self.node(id).map(|n| self.main(n)) else {
            return;
        };
        self.nodes.retain(|n| n.id != id);
        for node in &mut self.nodes {
            match from {
                Some(from) => {
                    let same = node.inputs.iter_mut().filter(|w| w.node == id);
                    same.for_each(|w| *w = from);
                }
                None => node.inputs.retain(|w| w.node != id),
            }
        }
        self.tidy();
    }

    /// Takes a model away with all that cannot be made without it.
    fn uproot(&mut self, id: u32) {
        let mut gone = vec![id];
        while let Some(id) = gone.pop() {
            for node in &self.nodes {
                let only = node.inputs.iter().all(|w| w.node == id);
                let lost = self.main(node).is_some_and(|w| w.node == id);
                if lost && (only || !matches!(node.op, Op::Join)) {
                    gone.push(node.id);
                }
            }
            self.nodes.retain(|n| n.id != id);
            for node in &mut self.nodes {
                node.inputs.retain(|w| w.node != id);
            }
        }
        self.tidy();
    }

    /// Puts all in order after a change, and takes away what only passes on
    /// and cannot do so any longer.
    fn tidy(&mut self) {
        self.sort();
        let odd =
            |n: &&Node| n.op.rank().is_none() && !n.inputs.iter().all(|w| self.fits(&n.op, *w));
        if let Some(id) = self.nodes.iter().find(odd).map(|n| n.id) {
            self.bypass(id);
        }
    }

    /// Puts every node behind those it takes from.
    fn sort(&mut self) {
        let mut left = std::mem::take(&mut self.nodes);
        while !left.is_empty() {
            let ready = left
                .iter()
                .position(|n| !left.iter().any(|o| n.inputs.iter().any(|w| w.node == o.id)));
            // A circle cannot come from the changes made here.
            self.nodes.push(left.remove(ready.unwrap_or(0)));
        }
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
        let new = self.made()[2].is_none();
        self.set_made(2, how.map(|how| Op::Bake { how: Box::new(how) }));
        if !new {
            return;
        }
        let others = [Slot::High, Slot::Cage, Slot::Decals].map(|s| self.end(s));
        let bake = self.made()[2];
        if let Some(bake) = bake.and_then(|b| self.node_mut(b)) {
            bake.inputs
                .extend(others.into_iter().flatten().map(Wire::from));
            self.sort();
        }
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
        let node = id.and_then(|id| self.node_mut(id));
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
        let made = self.made();
        let before = made[..at].iter().rev().flatten().next().copied();
        if let Some(last) = before.or_else(|| self.end(Slot::Low)) {
            self.set_step(last, made[at], op);
        }
    }

    /// Puts a node on the canvas, joined to nothing.
    pub fn add(&mut self, op: Op, at: [f32; 2]) -> Option<u32> {
        (self.nodes.len() < MOST).then(|| {
            let id = self.push(op, Vec::new());
            self.move_to(id, at);
            id
        })
    }

    pub fn set_op(&mut self, id: u32, op: Op) {
        if let Some(node) = self.node_mut(id) {
            node.op = op;
        }
    }

    pub fn move_to(&mut self, id: u32, at: [f32; 2]) {
        if let Some(node) = self.node_mut(id) {
            node.at = Some(at);
        }
    }

    /// Forgets where the nodes were put.
    pub fn scatter(&mut self) {
        self.nodes.iter_mut().for_each(|n| n.at = None);
    }

    /// Whether `id` comes before `other` or is it.
    fn leads(&self, id: u32, other: u32) -> bool {
        let mut left = vec![other];
        let mut seen = BTreeSet::new();
        while let Some(now) = left.pop() {
            if now == id {
                return true;
            }
            if seen.insert(now) {
                let node = self.node(now);
                left.extend(node.iter().flat_map(|n| &n.inputs).map(|w| w.node));
            }
        }
        false
    }

    /// Whether a joint from `from` to `to` makes sense.
    pub fn joins(&self, from: Wire, to: u32) -> bool {
        self.node(to).is_some_and(|n| {
            n.op.inputs() > 0 && self.fits(&n.op, from) && !self.leads(to, from.node)
        })
    }

    /// Joins two nodes; what was in the place gives way.
    pub fn join(&mut self, from: Wire, to: u32) -> bool {
        if !self.joins(from, to) {
            return false;
        }
        let slot = self.slot_of(from.node);
        let old = self.node(to).map(|n| match n.op {
            Op::Bake { .. } => self.model_of(n, slot),
            Op::Join => n.inputs.get(BRANCHES - 1).copied(),
            _ => n.inputs.first().copied(),
        });
        if let Some(node) = self.node_mut(to) {
            node.inputs
                .retain(|w| Some(*w) != old.flatten() && *w != from);
            node.inputs.push(from);
        }
        self.settle();
        true
    }

    /// Parts two nodes.
    pub fn part(&mut self, from: Wire, to: u32) {
        if let Some(node) = self.node_mut(to) {
            node.inputs.retain(|w| *w != from);
        }
        self.settle();
    }

    /// Takes nodes off the canvas; what took from them is left open.
    pub fn take(&mut self, ids: &BTreeSet<u32>) {
        self.nodes.retain(|n| !ids.contains(&n.id));
        for node in &mut self.nodes {
            node.inputs.retain(|w| !ids.contains(&w.node));
        }
        self.settle();
    }

    /// Takes away the joints that a change has made senseless.
    fn settle(&mut self) {
        self.sort();
        loop {
            let mut odd = None;
            for node in &self.nodes {
                let mut slots = BTreeSet::new();
                for w in &node.inputs {
                    let twice =
                        matches!(node.op, Op::Bake { .. }) && !slots.insert(self.slot_of(w.node));
                    if twice || !self.fits(&node.op, *w) {
                        odd = Some((node.id, *w));
                    }
                }
            }
            let Some((id, wire)) = odd else { break };
            if let Some(node) = self.node_mut(id) {
                node.inputs.retain(|w| *w != wire);
            }
        }
        self.sort();
    }

    /// These nodes alone, with the joints among them.
    pub fn copy(&self, ids: &BTreeSet<u32>) -> Self {
        let mut nodes = self.nodes.clone();
        nodes.retain(|n| ids.contains(&n.id));
        for node in &mut nodes {
            node.inputs.retain(|w| ids.contains(&w.node));
        }
        Self {
            nodes,
            notes: Vec::new(),
        }
    }

    /// Puts the nodes of `other` beside those here, moved by `by`. Tells
    /// their new numbers by the old ones.
    pub fn paste(&mut self, other: &Self, by: [f32; 2]) -> BTreeMap<u32, u32> {
        let mut new = BTreeMap::new();
        if self.nodes.len() + other.nodes.len() > MOST {
            return new;
        }
        for node in &other.nodes {
            let to = |w: &Wire| {
                let node = new.get(&w.node).copied();
                node.map(|node| Wire { node, no: w.no })
            };
            let inputs = node.inputs.iter().filter_map(to).collect();
            let id = self.push(node.op.clone(), inputs);
            let at = node.at.unwrap_or_default();
            self.move_to(id, [at[0] + by[0], at[1] + by[1]]);
            new.insert(node.id, id);
        }
        self.settle();
        new
    }

    /// Fills the open models of a recipe with those of `from`. A Low-Poly
    /// that is to be made simpler may come from its High-Poly.
    pub fn filled(mut self, from: &Self) -> Self {
        for slot in Slot::ALL {
            let [Some(id), _, reduce] = self.chain(slot) else {
                continue;
            };
            let high = || from.source(Slot::High).filter(|_| reduce.is_some());
            let Some(source) = from.source(slot).or_else(high) else {
                continue;
            };
            if let Some(Op::Model {
                path, more, frame, ..
            }) = self.node_mut(id).map(|n| &mut n.op)
                && path.as_os_str().is_empty()
            {
                (*path, *more, *frame) = (source.path, source.more, source.frame);
            }
        }
        self
    }

    /// Changes what a node does; joints that no longer fit are parted.
    pub fn edit(&mut self, id: u32, op: Op) {
        self.set_op(id, op);
        self.settle();
    }

    /// Whether the graph makes sense: a file may say anything.
    pub fn check(&self) -> Result<(), String> {
        if self.notes.len() > MOST || !self.notes.iter().all(Note::is_sound) {
            return Err("a frame makes no sense".to_owned());
        }
        if self.nodes.len() > MOST {
            return Err("there are too many nodes".to_owned());
        }
        let mut seen = BTreeSet::new();
        for node in &self.nodes {
            // Nodes stand in the order they work in, so there are no loops.
            if let Some(w) = node.inputs.iter().find(|w| !seen.contains(&w.node)) {
                let (id, from) = (node.id, w.node);
                return Err(format!("node {id} takes from {from}, not before it"));
            }
            if !seen.insert(node.id) {
                return Err(format!("node {} is there twice", node.id));
            }
        }
        for node in &self.nodes {
            let id = node.id;
            if node.inputs.len() > node.op.inputs() {
                return Err(format!("node {id} has a wrong number of inputs"));
            }
            let mut slots = BTreeSet::new();
            for w in &node.inputs {
                let twice = !slots.insert(self.slot_of(w.node));
                let twice = twice && matches!(node.op, Op::Bake { .. });
                if twice || !self.fits(&node.op, *w) {
                    return Err(format!("node {id} cannot take from {}", w.node));
                }
            }
            if node.at.is_some_and(|a| !a.iter().all(|x| x.abs() < 1e6)) {
                return Err(format!("node {id} is nowhere"));
            }
            node.op.check(id)?;
        }
        Ok(())
    }
}
