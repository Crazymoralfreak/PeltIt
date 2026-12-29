// SPDX-License-Identifier: Apache-2.0

//! What the nodes of a material do.

use std::path::PathBuf;

use peltit_texture::photo::Slope;
use serde::{Deserialize, Serialize};

/// What flows through a joint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Grey,
    Color,
    /// Normals with green up; turned at the output if DirectX is wanted.
    Normal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Noise {
    #[default]
    Perlin,
    Simplex,
    /// The distance to the nearest point.
    Worley,
    /// Cells, each with a grey of its own.
    Voronoi,
    /// The borders between cells.
    Cracks,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    #[default]
    Checker,
    Stripes,
    /// From dark to bright and back, so it repeats.
    Gradient,
    Bricks,
    Wood,
    /// Brushed metal.
    Metal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Mix,
    Multiply,
    Screen,
    Overlay,
    Add,
    Subtract,
    Darken,
    Lighten,
}

impl Mode {
    pub const ALL: [Mode; 8] = [
        Mode::Mix,
        Mode::Multiply,
        Mode::Screen,
        Mode::Overlay,
        Mode::Add,
        Mode::Subtract,
        Mode::Darken,
        Mode::Lighten,
    ];

    /// `b` over `a`, from 0 to 1.
    pub fn of(self, a: f32, b: f32) -> f32 {
        let v = match self {
            Mode::Mix => b,
            Mode::Multiply => a * b,
            Mode::Screen => 1.0 - (1.0 - a) * (1.0 - b),
            Mode::Overlay if a < 0.5 => 2.0 * a * b,
            Mode::Overlay => 1.0 - 2.0 * (1.0 - a) * (1.0 - b),
            Mode::Add => a + b,
            Mode::Subtract => a - b,
            Mode::Darken => a.min(b),
            Mode::Lighten => a.max(b),
        };
        v.clamp(0.0, 1.0)
    }
}

/// A map that was baked for the asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Baked {
    #[default]
    Ao,
    Curvature,
    Thickness,
    Cavity,
    Normal,
}

/// Masks from the shape of the model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wear {
    /// Worn off where edges stick out.
    #[default]
    Edges,
    /// Dirt that gathers in hollows.
    Dirt,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    BaseColor,
    Metallic,
    Roughness,
    Normal,
    Ao,
    Height,
    Emissive,
}

impl Channel {
    pub const ALL: [Channel; 7] = [
        Channel::BaseColor,
        Channel::Metallic,
        Channel::Roughness,
        Channel::Normal,
        Channel::Ao,
        Channel::Height,
        Channel::Emissive,
    ];

    pub fn kind(self) -> Kind {
        match self {
            Channel::BaseColor | Channel::Emissive => Kind::Color,
            Channel::Normal => Kind::Normal,
            _ => Kind::Grey,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Value {
        value: f32,
    },
    /// As the screen shows it, from 0 to 1.
    Color {
        color: [f32; 3],
    },
    Noise {
        noise: Noise,
        /// Cells along the texture.
        scale: u32,
        /// How many times finer noise is added.
        octaves: u32,
        /// How strong each finer one is.
        rough: f32,
        seed: u32,
    },
    Pattern {
        pattern: Pattern,
        scale: u32,
        /// The width of joints, or how strong the grain is.
        detail: f32,
        seed: u32,
    },
    /// An image file.
    Image {
        path: PathBuf,
        kind: ImageKind,
    },
    Baked {
        map: Baked,
    },
    /// Stretches `from` and `to` to 0 and 1; `middle` above 1 is darker.
    Levels {
        from: f32,
        to: f32,
        middle: f32,
        invert: bool,
    },
    /// Colours for grey, by their places from 0 to 1.
    Ramp {
        stops: Vec<(f32, [f32; 3])>,
    },
    /// The second input over the first; the third, if there, is the mask.
    Blend {
        mode: Mode,
        amount: f32,
    },
    /// Repeats a whole number of times, so no seam comes.
    Tile {
        times: [u32; 2],
        offset: [f32; 2],
    },
    Blur {
        /// In thousandths of the side.
        radius: f32,
    },
    /// Moves the first input about by the second.
    Warp {
        amount: f32,
    },
    Normal {
        slope: Slope,
        strength: f32,
    },
    /// The relief of the second input on the first.
    Combine {
        strength: f32,
    },
    /// Takes Curvature, then AO, then a noise that breaks the edge.
    Wear {
        wear: Wear,
        /// How much is covered.
        amount: f32,
        /// How sharp the border is.
        contrast: f32,
        /// How much the noise says.
        uneven: f32,
    },
    /// A channel of the material.
    Output {
        channel: Channel,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    #[default]
    Color,
    Grey,
    NormalGl,
    NormalDx,
    /// One channel of a packed image.
    Red,
    Green,
    Blue,
    Alpha,
}

impl ImageKind {
    fn kind(self) -> Kind {
        match self {
            ImageKind::Color => Kind::Color,
            ImageKind::Grey
            | ImageKind::Red
            | ImageKind::Green
            | ImageKind::Blue
            | ImageKind::Alpha => Kind::Grey,
            ImageKind::NormalGl | ImageKind::NormalDx => Kind::Normal,
        }
    }
}

/// An input of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Socket {
    /// None takes grey and colour.
    pub kind: Option<Kind>,
    pub needed: bool,
}

const ANY: Socket = Socket {
    kind: None,
    needed: true,
};
const GREY: Socket = Socket {
    kind: Some(Kind::Grey),
    needed: true,
};
const MASK: Socket = Socket {
    kind: Some(Kind::Grey),
    needed: false,
};
const NORMAL: Socket = Socket {
    kind: Some(Kind::Normal),
    needed: true,
};
const COLOR: Socket = Socket {
    kind: Some(Kind::Color),
    needed: true,
};

impl Op {
    /// Whether it makes an image of its own that repeats.
    pub fn repeats(&self) -> bool {
        matches!(
            self,
            Op::Noise { .. } | Op::Pattern { .. } | Op::Image { .. }
        )
    }

    pub fn sockets(&self) -> &'static [Socket] {
        match self {
            Op::Value { .. }
            | Op::Color { .. }
            | Op::Noise { .. }
            | Op::Pattern { .. }
            | Op::Image { .. }
            | Op::Baked { .. } => &[],
            Op::Levels { .. } | Op::Tile { .. } | Op::Blur { .. } => &[ANY],
            Op::Ramp { .. } | Op::Normal { .. } => &[GREY],
            Op::Blend { .. } => &[ANY, ANY, MASK],
            Op::Warp { .. } => &[ANY, GREY],
            Op::Combine { .. } => &[NORMAL, NORMAL],
            Op::Wear { .. } => &[GREY, MASK, MASK],
            Op::Output { channel } => match channel.kind() {
                Kind::Grey => &[GREY],
                Kind::Color => &[COLOR],
                Kind::Normal => &[NORMAL],
            },
        }
    }

    /// What it gives, for what it is given.
    pub fn gives(&self, inputs: &[Option<Kind>]) -> Kind {
        let any_color = inputs.iter().take(2).any(|k| *k == Some(Kind::Color));
        match self {
            Op::Value { .. } | Op::Noise { .. } | Op::Pattern { .. } | Op::Wear { .. } => {
                Kind::Grey
            }
            Op::Color { .. } | Op::Ramp { .. } => Kind::Color,
            Op::Image { kind, .. } => kind.kind(),
            Op::Baked { map } => match map {
                Baked::Normal => Kind::Normal,
                _ => Kind::Grey,
            },
            Op::Blend { .. } if any_color => Kind::Color,
            Op::Levels { .. }
            | Op::Tile { .. }
            | Op::Blur { .. }
            | Op::Warp { .. }
            | Op::Blend { .. } => inputs.first().copied().flatten().unwrap_or(Kind::Grey),
            Op::Normal { .. } | Op::Combine { .. } => Kind::Normal,
            Op::Output { channel } => channel.kind(),
        }
    }

    /// Whether the numbers are ones the window can set.
    pub fn is_sound(&self) -> bool {
        let share = |x: f32| (0.0..=1.0).contains(&x);
        let cells = |n: u32| (1..=512).contains(&n);
        match self {
            Op::Value { value } => share(*value),
            Op::Color { color } => color.iter().all(|c| share(*c)),
            Op::Noise {
                scale,
                octaves,
                rough,
                ..
            } => cells(*scale) && (1..=10).contains(octaves) && share(*rough),
            Op::Pattern { scale, detail, .. } => cells(*scale) && share(*detail),
            Op::Levels {
                from, to, middle, ..
            } => share(*from) && share(*to) && (0.1..=10.0).contains(middle),
            Op::Ramp { stops } => {
                (1..=16).contains(&stops.len())
                    && stops
                        .iter()
                        .all(|(at, c)| share(*at) && c.iter().all(|c| share(*c)))
            }
            Op::Blend { amount, .. } | Op::Warp { amount } => share(*amount),
            Op::Tile { times, offset } => {
                times.iter().all(|t| cells(*t)) && offset.iter().all(|o| share(*o))
            }
            Op::Blur { radius } => (0.0..=200.0).contains(radius),
            Op::Normal { strength, .. } => (0.0..=20.0).contains(strength),
            Op::Combine { strength } => (0.0..=4.0).contains(strength),
            Op::Wear {
                amount,
                contrast,
                uneven,
                ..
            } => share(*amount) && share(*contrast) && share(*uneven),
            Op::Image { .. } | Op::Baked { .. } | Op::Output { .. } => true,
        }
    }
}
