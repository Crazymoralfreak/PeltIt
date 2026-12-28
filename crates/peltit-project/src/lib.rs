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

use std::collections::BTreeSet;
use std::path::PathBuf;

use peltit_mesh::{Frame, Repair};
use serde::{Deserialize, Serialize};

pub use file::{Error, Loaded, load, read, save, write};
pub use history::History;

/// The version of the file. It grows when an older PeltIt could not read
/// the file rightly.
pub const FORMAT: u32 = 1;
pub const EXTENSION: &str = "peltit";

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    High,
    Low,
    Cage,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::High, Slot::Low, Slot::Cage];
}

/// What a node does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Reads a model.
    Model {
        slot: Slot,
        path: PathBuf,
        /// For files that do not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<Frame>,
    },
    /// Repairs the model of its input.
    Repair {
        #[serde(flatten)]
        what: Repair,
    },
}

impl Op {
    /// How many nodes it takes from.
    fn inputs(&self) -> usize {
        match self {
            Op::Model { .. } => 0,
            Op::Repair { .. } => 1,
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
    pub frame: Option<Frame>,
    pub repair: Option<Repair>,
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

    /// The repair that directly follows node `id`.
    fn repair_of(&self, id: u32) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| matches!(n.op, Op::Repair { .. }) && n.inputs == [id])
    }

    /// The standard chain of a model.
    pub fn source(&self, slot: Slot) -> Option<Source> {
        let node = self.model(slot)?;
        let Op::Model { path, frame, .. } = &node.op else {
            return None;
        };
        let repair = self.repair_of(node.id).and_then(|n| match n.op {
            Op::Repair { what } => Some(what),
            Op::Model { .. } => None,
        });
        Some(Source {
            path: path.clone(),
            frame: *frame,
            repair,
        })
    }

    /// Changes the nodes of a model; a place keeps its nodes, so what takes
    /// from them later stays joined.
    pub fn set_source(&mut self, slot: Slot, source: Option<Source>) {
        let old = self.model(slot).map(|n| n.id);
        let old_repair = old.and_then(|id| self.repair_of(id)).map(|n| n.id);
        let Some(source) = source else {
            self.nodes
                .retain(|n| Some(n.id) != old && Some(n.id) != old_repair);
            return;
        };
        let op = Op::Model {
            slot,
            path: source.path,
            frame: source.frame,
        };
        let id = self.put(old, op, Vec::new());
        match source.repair {
            Some(what) => {
                self.put(old_repair, Op::Repair { what }, vec![id]);
            }
            None => self.nodes.retain(|n| Some(n.id) != old_repair),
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
            if node.inputs.len() != node.op.inputs() {
                return Err(format!("node {} has a wrong number of inputs", node.id));
            }
            // Nodes stand in the order they work in, so there are no loops.
            if let Some(id) = node.inputs.iter().find(|id| !seen.contains(*id)) {
                return Err(format!("node {} takes from {id}, not before it", node.id));
            }
            if !seen.insert(node.id) {
                return Err(format!("node {} is there twice", node.id));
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
