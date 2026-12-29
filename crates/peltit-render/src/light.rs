// SPDX-License-Identifier: Apache-2.0

//! The light that a material is looked at in. Every place is made of a sky,
//! a ground and a few soft lamps, all by formula: nothing to download, and a
//! rough surface can be counted as exactly as a mirror.

/// Where the model stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Place {
    #[default]
    Studio,
    Sunset,
    Garage,
    Grey,
    Outdoor,
}

pub(crate) const LAMPS: usize = 5;

/// `lamps`: the way to each with how small it is, then its colour.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Light {
    sky: [f32; 4],
    horizon: [f32; 4],
    ground: [f32; 4],
    lamps: [[f32; 4]; LAMPS * 2],
}

type Lamp = ([f32; 3], f32, [f32; 3]);

impl Place {
    pub const ALL: [Place; 5] = [
        Place::Studio,
        Place::Sunset,
        Place::Garage,
        Place::Grey,
        Place::Outdoor,
    ];

    /// `turn`: the light goes around the model by this angle.
    pub(crate) fn light(self, turn: f32) -> Light {
        let (sky, horizon, ground, lamps): ([f32; 3], [f32; 3], [f32; 3], &[Lamp]) = match self {
            Place::Studio => (
                [0.16, 0.17, 0.19],
                [0.30, 0.31, 0.33],
                [0.10, 0.10, 0.10],
                &[
                    ([-0.7, 0.6, 0.7], 9.0, [4.2, 4.1, 3.9]),
                    ([0.9, 0.3, 0.4], 14.0, [1.9, 2.1, 2.5]),
                    ([0.1, 0.5, -1.0], 10.0, [2.6, 2.6, 2.8]),
                    ([0.0, 1.0, 0.1], 7.0, [1.2, 1.2, 1.2]),
                ],
            ),
            Place::Sunset => (
                [0.12, 0.17, 0.34],
                [0.95, 0.50, 0.26],
                [0.09, 0.07, 0.07],
                &[
                    ([-0.9, 0.14, 0.4], 350.0, [120.0, 58.0, 20.0]),
                    ([-0.9, 0.18, 0.4], 7.0, [2.4, 1.1, 0.42]),
                    ([0.8, 0.5, -0.5], 2.0, [0.16, 0.20, 0.38]),
                ],
            ),
            Place::Garage => (
                [0.05, 0.05, 0.05],
                [0.12, 0.12, 0.11],
                [0.07, 0.06, 0.05],
                &[
                    ([-0.35, 1.0, 0.25], 45.0, [15.0, 14.6, 13.0]),
                    ([0.35, 1.0, 0.25], 45.0, [15.0, 14.6, 13.0]),
                    ([0.0, 0.9, -0.7], 45.0, [10.0, 9.8, 9.0]),
                    ([1.0, 0.1, 0.6], 6.0, [0.9, 1.05, 1.3]),
                ],
            ),
            Place::Grey => ([0.55; 3], [0.5; 3], [0.4; 3], &[]),
            Place::Outdoor => (
                [0.24, 0.42, 0.85],
                [0.72, 0.80, 0.90],
                [0.18, 0.17, 0.13],
                &[
                    ([-0.5, 0.8, 0.5], 700.0, [260.0, 245.0, 220.0]),
                    ([-0.5, 0.8, 0.5], 12.0, [1.2, 1.15, 1.0]),
                ],
            ),
        };
        let four = |c: [f32; 3]| [c[0], c[1], c[2], 0.0];
        let mut out = Light {
            sky: four(sky),
            horizon: four(horizon),
            ground: four(ground),
            lamps: [[0.0; 4]; LAMPS * 2],
        };
        for ((way, small, colour), to) in lamps.iter().zip(out.lamps.as_chunks_mut::<2>().0) {
            let way = glam::Quat::from_rotation_y(turn) * glam::Vec3::from(*way).normalize();
            *to = [way.extend(*small).to_array(), four(*colour)];
        }
        out
    }
}
