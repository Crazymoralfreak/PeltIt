// SPDX-License-Identifier: Apache-2.0

//! A material is a graph of small steps: noises, patterns, images, baked
//! maps, what mixes them, and the channels at its end. All textures are
//! square and repeat.

mod eval;
pub mod noise;
mod op;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use eval::{Engine, Failure, Maps, Wrap};
pub use op::{Baked, Channel, ImageKind, Kind, Mode, Noise, Op, Pattern, Socket, Wear};

/// More nodes than anyone lays by hand; a file may say anything.
pub const MOST_NODES: usize = 2000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    #[serde(flatten)]
    pub op: Op,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Option<u32>>,
    /// Where it lies on the canvas.
    #[serde(default)]
    pub at: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("there is no such node or input")]
    Missing,
    #[error("the kinds do not fit")]
    Kind,
    #[error("the nodes would go round in a circle")]
    Circle,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Graph {
    pub nodes: Vec<Node>,
}

impl Graph {
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// The node that ends in a channel.
    pub fn output(&self, wanted: Channel) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| matches!(n.op, Op::Output { channel } if channel == wanted))
    }

    pub fn add(&mut self, op: Op, inputs: &[Option<u32>], at: [f32; 2]) -> u32 {
        let used: BTreeSet<u32> = self.nodes.iter().map(|n| n.id).collect();
        let id = (1..=u32::MAX).find(|i| !used.contains(i)).unwrap_or(0);
        let mut inputs = inputs.to_vec();
        inputs.resize(op.sockets().len(), None);
        self.nodes.push(Node { id, op, inputs, at });
        id
    }

    pub fn remove(&mut self, id: u32) {
        self.nodes.retain(|n| n.id != id);
        for input in self.nodes.iter_mut().flat_map(|n| &mut n.inputs) {
            if *input == Some(id) {
                *input = None;
            }
        }
    }

    /// Joins the end of `from` with an input of `to`; None takes the joint
    /// away. The graph stays as it was if that makes no sense.
    pub fn join(&mut self, from: Option<u32>, to: u32, input: usize) -> Result<(), Refusal> {
        let before = self.nodes.clone();
        let known = from.is_none_or(|f| self.node(f).is_some());
        let slot = self.node_mut(to).and_then(|n| n.inputs.get_mut(input));
        let Some(slot) = slot.filter(|_| known) else {
            return Err(Refusal::Missing);
        };
        *slot = from;
        let sound = self.kinds().map(|_| ());
        if sound.is_err() {
            self.nodes = before;
        }
        sound
    }

    /// Whether what goes into a channel comes from a baked map.
    pub fn takes(&self, channel: Channel, wanted: Baked) -> bool {
        let mut left: Vec<u32> = self.output(channel).map(|n| n.id).into_iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = left.pop() {
            let Some(node) = self.node(id).filter(|_| seen.insert(id)) else {
                continue;
            };
            if matches!(node.op, Op::Baked { map } if map == wanted) {
                return true;
            }
            left.extend(node.inputs.iter().flatten());
        }
        false
    }

    /// The nodes so that each stands behind those it takes from.
    pub fn order(&self) -> Result<Vec<u32>, Refusal> {
        let by_id: BTreeMap<u32, &Node> = self.nodes.iter().map(|n| (n.id, n)).collect();
        let mut waits: BTreeMap<u32, usize> = BTreeMap::new();
        let mut users: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for node in &self.nodes {
            for input in node.inputs.iter().flatten() {
                if !by_id.contains_key(input) {
                    return Err(Refusal::Missing);
                }
                users.entry(*input).or_default().push(node.id);
            }
            waits.insert(node.id, node.inputs.iter().flatten().count());
        }
        let mut ready: Vec<u32> = waits.iter().filter(|w| *w.1 == 0).map(|w| *w.0).collect();
        let mut out = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.pop() {
            out.push(id);
            for user in users.get(&id).into_iter().flatten() {
                if let Some(left) = waits.get_mut(user) {
                    *left -= 1;
                    if *left == 0 {
                        ready.push(*user);
                    }
                }
            }
        }
        if out.len() == by_id.len() {
            Ok(out)
        } else {
            Err(Refusal::Circle)
        }
    }

    /// What each node gives; an error if a joint does not fit.
    pub fn kinds(&self) -> Result<BTreeMap<u32, Kind>, Refusal> {
        let mut kinds = BTreeMap::new();
        for id in self.order()? {
            let node = self.node(id).ok_or(Refusal::Missing)?;
            let given: Vec<Option<Kind>> = node
                .inputs
                .iter()
                .map(|i| i.and_then(|i| kinds.get(&i).copied()))
                .collect();
            for (socket, given) in node.op.sockets().iter().zip(&given) {
                let fits = match (socket.kind, *given) {
                    (_, None) => true,
                    // Grey is a colour too, and a colour has its brightness.
                    (Some(Kind::Normal), Some(k)) => k == Kind::Normal,
                    (_, Some(k)) => k != Kind::Normal,
                };
                if !fits {
                    return Err(Refusal::Kind);
                }
            }
            kinds.insert(id, node.op.gives(&given));
        }
        Ok(kinds)
    }

    /// Whether a graph from a file makes sense.
    pub fn check(&self) -> Result<(), String> {
        if self.nodes.len() > MOST_NODES {
            return Err("the material has too many nodes".to_owned());
        }
        let mut seen = BTreeSet::new();
        let mut ends = BTreeSet::new();
        for node in &self.nodes {
            let id = node.id;
            if !seen.insert(id) {
                return Err(format!("node {id} of the material is there twice"));
            }
            if node.inputs.len() != node.op.sockets().len() {
                return Err(format!("node {id} has a wrong number of inputs"));
            }
            if !node.op.is_sound() || !node.at.iter().all(|v| v.is_finite()) {
                return Err(format!("node {id} of the material has senseless numbers"));
            }
            if let Op::Output { channel } = node.op
                && !ends.insert(channel)
            {
                return Err(format!("the material has {channel:?} twice"));
            }
        }
        self.kinds().map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
