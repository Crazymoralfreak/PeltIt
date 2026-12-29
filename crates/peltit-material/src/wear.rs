// SPDX-License-Identifier: Apache-2.0

//! A material made ready for a model: with the relief and the shadows that
//! were baked for it, and where it lies.

use std::collections::BTreeMap;

use glam::Vec2;
use peltit_graph::{Baked, Channel, Failure, Graph, Mode, Op};
use peltit_mesh::Scene;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::look::Look;

/// A change to a channel of a material, on the model only.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// From 0 to 2; 1 changes nothing.
    pub strength: f32,
    pub invert: bool,
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            strength: 1.0,
            invert: false,
        }
    }
}

impl Adjust {
    pub fn is_sound(&self) -> bool {
        (0.0..=2.0).contains(&self.strength)
    }

    /// Puts the change before the end of `channel`.
    fn apply(self, graph: &mut Graph, channel: Channel) {
        let end = graph.output(channel);
        let end = end.and_then(|n| Some((n.id, n.inputs.first().copied().flatten()?)));
        let Some((end, mut last)) = end else {
            return;
        };
        let at = [0.0; 2];
        if channel == Channel::Normal {
            if self.strength != 1.0 {
                let level = graph.add(Op::Value { value: 0.5 }, &[], at);
                let flat = Op::Normal {
                    slope: Default::default(),
                    strength: 0.0,
                };
                let flat = graph.add(flat, &[Some(level)], at);
                let strength = self.strength;
                let with = Op::Combine { strength };
                last = graph.add(with, &[Some(flat), Some(last)], at);
            }
        } else {
            let levels = |to, invert| Op::Levels {
                from: 0.0,
                to,
                middle: 1.0,
                invert,
            };
            if self.invert {
                last = graph.add(levels(1.0, true), &[Some(last)], at);
            }
            if self.strength > 1.0 {
                last = graph.add(levels(1.0 / self.strength, false), &[Some(last)], at);
            } else if self.strength < 1.0 {
                let value = graph.add(
                    Op::Value {
                        value: self.strength,
                    },
                    &[],
                    at,
                );
                let with = Op::Blend {
                    mode: Mode::Multiply,
                    amount: 1.0,
                };
                last = graph.add(with, &[Some(last), Some(value)], at);
            }
        }
        // The kinds are those that were joined there before.
        let _ = graph.join(Some(last), end, 0);
    }
}

/// A material and what it covers.
pub struct Layer<'a> {
    pub graph: &'a Graph,
    pub times: [u32; 2],
    pub offset: [f32; 2],
    pub adjust: &'a BTreeMap<Channel, Adjust>,
    /// By part and triangle; None covers all.
    pub on: Option<&'a (dyn Fn(u32, u32) -> bool + Sync)>,
    pub look: &'a Look,
}

/// What went wrong, and in which layer.
#[derive(Debug)]
pub struct Trouble {
    pub layer: usize,
    pub failure: Failure,
}

/// The graph with its own repeats, and with the baked relief and shadows
/// under its ends unless it takes care of them itself.
pub(crate) fn finished(layer: &Layer<'_>, has: &dyn Fn(Baked) -> bool) -> Graph {
    let mut graph = layer.graph.clone();
    // Laid from the sides or a camera, it has a size in metres instead.
    let own = layer.times != [1, 1] || layer.offset != [0.0; 2];
    if own && !layer.look.lay.needs_places() {
        let sources: Vec<u32> = graph
            .nodes
            .iter()
            .filter(|n| n.op.repeats())
            .map(|n| n.id)
            .collect();
        for id in sources {
            let tile = Op::Tile {
                times: layer.times,
                offset: layer.offset,
            };
            let tile = graph.add(tile, &[Some(id)], [0.0; 2]);
            for node in graph.nodes.iter_mut().filter(|n| n.id != tile) {
                for input in node.inputs.iter_mut().filter(|i| **i == Some(id)) {
                    *input = Some(tile);
                }
            }
        }
    }
    for (channel, adjust) in layer.adjust {
        adjust.apply(&mut graph, *channel);
    }
    let bakes = [
        (
            Channel::Normal,
            Baked::Normal,
            Op::Combine { strength: 1.0 },
        ),
        (
            Channel::Ao,
            Baked::Ao,
            Op::Blend {
                mode: Mode::Multiply,
                amount: 1.0,
            },
        ),
    ];
    for (channel, map, with) in bakes {
        if !has(map) || graph.takes(channel, map) {
            continue;
        }
        let baked = graph.add(Op::Baked { map }, &[], [0.0; 2]);
        let end = graph
            .output(channel)
            .map(|n| (n.id, n.inputs.first().copied().flatten()));
        match end {
            Some((end, Some(own))) => {
                let both = graph.add(with, &[Some(baked), Some(own)], [0.0; 2]);
                let _ = graph.join(Some(both), end, 0);
            }
            Some((end, None)) => {
                let _ = graph.join(Some(baked), end, 0);
            }
            None => {
                graph.add(Op::Output { channel }, &[Some(baked)], [0.0; 2]);
            }
        }
    }
    graph
}

/// What a channel is where a material says nothing of it.
pub(crate) fn usual(channel: Channel) -> &'static [f32] {
    match channel {
        Channel::BaseColor => &[0.5, 0.5, 0.5],
        Channel::Metallic => &[0.0],
        Channel::Roughness => &[0.6],
        Channel::Normal => &[0.5, 0.5, 1.0],
        Channel::Ao => &[1.0],
        Channel::Height => &[0.5],
        Channel::Emissive => &[0.0, 0.0, 0.0],
    }
}

/// By pixel, whether each layer covers it, as a bit. Beyond the islands the
/// nearest pixel counts, as far as `padding`.
pub(crate) fn cover(
    scene: &Scene,
    tile: u32,
    size: u32,
    padding: u32,
    layers: &[Layer<'_>],
) -> Vec<u32> {
    const FREE: u32 = u32::MAX;
    let side = size as usize;
    let mut out = vec![FREE; side * side];
    let corner = Vec2::new((tile % 10) as f32, -((tile / 10) as f32));
    for (p, part) in scene.parts.iter().enumerate() {
        for (t, uv) in part.uvs.iter().enumerate() {
            let [a, b, c] = uv.map(|v| (v - corner) * size as f32 - 0.5);
            let area = (b - a).perp_dot(c - a);
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            let end = Vec2::splat(size as f32 - 1.0);
            // A little over the edge, so thin triangles are not lost.
            let (low, high) = (
                (low - 0.5).ceil().max(Vec2::ZERO),
                (high + 0.5).floor().min(end),
            );
            if area == 0.0 || !area.is_finite() || low.x > high.x || low.y > high.y {
                continue;
            }
            let bits = layers.iter().enumerate().fold(0, |bits, (i, l)| {
                let on = l.on.is_none_or(|on| on(p as u32, t as u32));
                bits | (u32::from(on) << i)
            });
            let edges = [(a, b), (b, c), (c, a)].map(|(from, to)| {
                let along = to - from;
                let n = along.perp() * area.signum() / along.length().max(1e-9);
                (from, n)
            });
            for y in low.y as usize..=high.y as usize {
                for x in low.x as usize..=high.x as usize {
                    let at = Vec2::new(x as f32, y as f32);
                    let far = edges.iter().map(|(from, n)| (at - *from).dot(*n));
                    let far = far.fold(f32::INFINITY, f32::min);
                    let to = &mut out[y * side + x];
                    // The middle of the pixel decides between neighbours.
                    if far >= 0.0 || (far > -0.5 && *to == FREE) {
                        *to = bits;
                    }
                }
            }
        }
    }
    for _ in 0..padding {
        let old = out.clone();
        let changed = std::sync::atomic::AtomicBool::new(false);
        out.par_chunks_mut(side).enumerate().for_each(|(y, row)| {
            for (x, to) in row.iter_mut().enumerate().filter(|(_, v)| **v == FREE) {
                let near = [
                    x.checked_sub(1).map(|x| y * side + x),
                    (x + 1 < side).then_some(y * side + x + 1),
                    y.checked_sub(1).map(|y| y * side + x),
                    (y + 1 < side).then_some((y + 1) * side + x),
                ];
                let found = near.into_iter().flatten().map(|i| old[i]);
                if let Some(v) = found.into_iter().find(|v| *v != FREE) {
                    *to = v;
                    changed.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        if !changed.into_inner() {
            break;
        }
    }
    // The rest is seen by no one; the lowest layer fills it.
    out.par_iter_mut()
        .filter(|v| **v == FREE)
        .for_each(|v| *v = 1);
    out
}
