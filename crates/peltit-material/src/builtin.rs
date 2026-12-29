// SPDX-License-Identifier: Apache-2.0

//! Materials that come with the program, all counted from noises: they show
//! what a graph can do and need no files.

use peltit_graph::{Baked, Channel, Graph, Mode, Noise, Op, Pattern, Wear};
use peltit_texture::photo::Slope;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    Steel,
    Brushed,
    Gold,
    Copper,
    Rust,
    Painted,
    Plastic,
    Rubber,
    Wood,
    Bricks,
    Concrete,
    Leather,
    Stone,
    Lamp,
}

impl Builtin {
    pub const ALL: [Builtin; 14] = [
        Builtin::Steel,
        Builtin::Brushed,
        Builtin::Gold,
        Builtin::Copper,
        Builtin::Rust,
        Builtin::Painted,
        Builtin::Plastic,
        Builtin::Rubber,
        Builtin::Wood,
        Builtin::Bricks,
        Builtin::Concrete,
        Builtin::Leather,
        Builtin::Stone,
        Builtin::Lamp,
    ];
}

/// Lays nodes in columns, so the canvas is readable at once.
struct Maker {
    graph: Graph,
    rows: [f32; 6],
}

type Color = [f32; 3];

impl Maker {
    fn put(&mut self, column: usize, op: Op, inputs: &[u32]) -> u32 {
        let inputs: Vec<Option<u32>> = inputs.iter().copied().map(Some).collect();
        let y = self.rows[column];
        self.rows[column] += 150.0;
        self.graph.add(op, &inputs, [column as f32 * 230.0, y])
    }

    fn noise(&mut self, noise: Noise, scale: u32, octaves: u32, seed: u32) -> u32 {
        let op = Op::Noise {
            noise,
            scale,
            octaves,
            rough: 0.55,
            seed,
        };
        self.put(0, op, &[])
    }

    fn pattern(&mut self, pattern: Pattern, scale: u32, detail: f32) -> u32 {
        let op = Op::Pattern {
            pattern,
            scale,
            detail,
            seed: 1,
        };
        self.put(0, op, &[])
    }

    fn ramp(&mut self, from: u32, stops: &[(f32, Color)]) -> u32 {
        let stops = stops.to_vec();
        self.put(2, Op::Ramp { stops }, &[from])
    }

    /// Grey between two values.
    fn between(&mut self, from: u32, low: f32, high: f32) -> u32 {
        let below = self.put(1, Op::Value { value: low }, &[]);
        let above = self.put(1, Op::Value { value: high }, &[]);
        let mix = Op::Blend {
            mode: Mode::Mix,
            amount: 1.0,
        };
        self.put(2, mix, &[below, above, from])
    }

    fn end(&mut self, channel: Channel, from: u32) {
        self.put(5, Op::Output { channel }, &[from]);
    }

    fn color(&mut self, color: Color) {
        let from = self.put(4, Op::Color { color }, &[]);
        self.end(Channel::BaseColor, from);
    }

    fn value(&mut self, channel: Channel, value: f32) {
        let from = self.put(4, Op::Value { value }, &[]);
        self.end(channel, from);
    }

    fn relief(&mut self, from: u32, strength: f32) {
        let slope = Slope::default();
        let normal = self.put(4, Op::Normal { slope, strength }, &[from]);
        self.end(Channel::Normal, normal);
    }

    fn rough(&mut self, from: u32, low: f32, high: f32) {
        let rough = self.between(from, low, high);
        self.end(Channel::Roughness, rough);
    }

    fn metal(&mut self, color: Color, low: f32, high: f32) {
        self.color(color);
        self.value(Channel::Metallic, 1.0);
        let spots = self.noise(Noise::Perlin, 5, 6, 11);
        self.rough(spots, low, high);
    }
}

pub fn material(which: Builtin) -> Graph {
    let mut m = Maker {
        graph: Graph::default(),
        rows: [0.0; 6],
    };
    match which {
        Builtin::Steel => m.metal([0.77, 0.78, 0.79], 0.22, 0.42),
        Builtin::Gold => m.metal([1.0, 0.86, 0.57], 0.12, 0.3),
        Builtin::Copper => m.metal([0.98, 0.82, 0.76], 0.18, 0.4),
        Builtin::Brushed => {
            m.color([0.74, 0.75, 0.77]);
            m.value(Channel::Metallic, 1.0);
            let lines = m.pattern(Pattern::Metal, 4, 0.8);
            m.rough(lines, 0.25, 0.5);
            m.relief(lines, 0.3);
        }
        Builtin::Rust => {
            let spots = m.noise(Noise::Perlin, 6, 8, 3);
            let color = m.ramp(
                spots,
                &[
                    (0.25, [0.22, 0.11, 0.07]),
                    (0.5, [0.46, 0.22, 0.10]),
                    (0.75, [0.72, 0.40, 0.18]),
                ],
            );
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(spots, 0.75, 0.95);
            m.relief(spots, 2.0);
        }
        // Worn to the metal at the edges, with dirt in the hollows.
        Builtin::Painted => {
            let curvature = m.put(
                0,
                Op::Baked {
                    map: Baked::Curvature,
                },
                &[],
            );
            let ao = m.put(0, Op::Baked { map: Baked::Ao }, &[]);
            let noise = m.noise(Noise::Perlin, 10, 7, 5);
            let wear = |wear, amount| Op::Wear {
                wear,
                amount,
                contrast: 0.8,
                uneven: 0.7,
            };
            let edges = m.put(1, wear(Wear::Edges, 0.45), &[curvature, ao, noise]);
            let dirt = m.put(1, wear(Wear::Dirt, 0.35), &[curvature, ao, noise]);
            let mix = Op::Blend {
                mode: Mode::Mix,
                amount: 1.0,
            };
            let paint = m.put(
                1,
                Op::Color {
                    color: [0.16, 0.36, 0.55],
                },
                &[],
            );
            let steel = m.put(
                1,
                Op::Color {
                    color: [0.75, 0.75, 0.76],
                },
                &[],
            );
            let mud = m.put(
                2,
                Op::Color {
                    color: [0.20, 0.16, 0.12],
                },
                &[],
            );
            let dirty = m.put(3, mix.clone(), &[paint, mud, dirt]);
            let color = m.put(4, mix, &[dirty, steel, edges]);
            m.end(Channel::BaseColor, color);
            m.end(Channel::Metallic, edges);
            m.rough(noise, 0.35, 0.55);
        }
        Builtin::Plastic => {
            m.color([0.80, 0.20, 0.16]);
            m.value(Channel::Metallic, 0.0);
            let grain = m.noise(Noise::Simplex, 96, 2, 2);
            m.rough(grain, 0.3, 0.42);
            m.relief(grain, 0.15);
        }
        Builtin::Rubber => {
            m.color([0.09, 0.09, 0.095]);
            m.value(Channel::Metallic, 0.0);
            let grain = m.noise(Noise::Perlin, 64, 3, 2);
            m.rough(grain, 0.75, 0.95);
            m.relief(grain, 0.4);
        }
        Builtin::Wood => {
            let wood = m.pattern(Pattern::Wood, 5, 0.6);
            let color = m.ramp(
                wood,
                &[
                    (0.1, [0.33, 0.19, 0.10]),
                    (0.5, [0.56, 0.36, 0.20]),
                    (0.9, [0.72, 0.51, 0.31]),
                ],
            );
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(wood, 0.7, 0.5);
            m.relief(wood, 0.5);
        }
        Builtin::Bricks => {
            let bricks = m.pattern(Pattern::Bricks, 4, 0.3);
            let color = m.ramp(
                bricks,
                &[
                    (0.1, [0.62, 0.60, 0.57]),
                    (0.5, [0.46, 0.20, 0.14]),
                    (1.0, [0.66, 0.32, 0.22]),
                ],
            );
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(bricks, 0.95, 0.75);
            m.relief(bricks, 3.0);
        }
        Builtin::Concrete => {
            let spots = m.noise(Noise::Perlin, 4, 9, 8);
            let grey = [(0.2, [0.45, 0.45, 0.44]), (0.8, [0.64, 0.63, 0.61])];
            let color = m.ramp(spots, &grey);
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(spots, 0.8, 0.95);
            m.relief(spots, 1.0);
        }
        Builtin::Leather => {
            let cells = m.noise(Noise::Cracks, 26, 2, 4);
            let brown = [(0.0, [0.16, 0.08, 0.05]), (0.4, [0.38, 0.21, 0.13])];
            let color = m.ramp(cells, &brown);
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(cells, 0.75, 0.5);
            m.relief(cells, 1.2);
        }
        Builtin::Stone => {
            let cells = m.noise(Noise::Cracks, 6, 1, 9);
            let color = m.ramp(
                cells,
                &[
                    (0.0, [0.18, 0.17, 0.16]),
                    (0.2, [0.42, 0.41, 0.39]),
                    (1.0, [0.55, 0.54, 0.51]),
                ],
            );
            m.end(Channel::BaseColor, color);
            m.value(Channel::Metallic, 0.0);
            m.rough(cells, 0.95, 0.7);
            m.relief(cells, 3.0);
        }
        Builtin::Lamp => {
            m.color([0.9, 0.9, 0.9]);
            m.value(Channel::Metallic, 0.0);
            m.value(Channel::Roughness, 0.4);
            let glow = m.put(
                4,
                Op::Color {
                    color: [0.75, 0.92, 1.0],
                },
                &[],
            );
            m.end(Channel::Emissive, glow);
        }
    }
    m.graph
}
