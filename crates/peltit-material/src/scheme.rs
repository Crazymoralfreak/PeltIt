// SPDX-License-Identifier: Apache-2.0

//! Several grey maps in the channels of one image, as engines want them.

use peltit_graph::{Channel, Maps};
use peltit_texture::{Error, Field, Image, pack};
use serde::{Deserialize, Serialize};

/// What a channel of a packed image holds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum Fill {
    Map {
        channel: Channel,
        /// Smoothness is roughness upside down.
        #[serde(default)]
        invert: bool,
    },
    Value {
        value: f32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scheme {
    /// The end of the name of the file.
    pub name: String,
    /// Red, green, blue, and maybe alpha.
    pub channels: Vec<Fill>,
}

const fn map(channel: Channel) -> Fill {
    Fill::Map {
        channel,
        invert: false,
    }
}

const SMOOTH: Fill = Fill::Map {
    channel: Channel::Roughness,
    invert: true,
};

/// What stands in for a channel there is no map of.
fn usual(channel: Channel) -> f32 {
    match channel {
        Channel::Ao => 1.0,
        Channel::Roughness | Channel::Height => 0.5,
        _ => 0.0,
    }
}

impl Scheme {
    /// The ones that engines use.
    pub fn known() -> [Scheme; 5] {
        let make = |name: &str, channels: &[Fill]| Scheme {
            name: name.to_owned(),
            channels: channels.to_vec(),
        };
        let (metal, rough, ao) = (
            map(Channel::Metallic),
            map(Channel::Roughness),
            map(Channel::Ao),
        );
        [
            // Unreal, Godot, glTF.
            make("ORM", &[ao, rough, metal]),
            make("MRAO", &[metal, rough, ao]),
            make("MRAE", &[metal, rough, ao, map(Channel::Emissive)]),
            // Unity HDRP: metal, AO, detail, smoothness.
            make("MaskMap", &[metal, ao, Fill::Value { value: 0.0 }, SMOOTH]),
            // Unity URP.
            make("MetallicSmoothness", &[metal, metal, metal, SMOOTH]),
        ]
    }

    pub fn is_sound(&self) -> bool {
        let name = !self.name.is_empty()
            && self.name.chars().count() <= 40
            && self
                .name
                .chars()
                .all(|c| c.is_alphanumeric() || "_-".contains(c));
        let fill = |f: &Fill| match f {
            Fill::Value { value } => (0.0..=1.0).contains(value),
            // Normals make no sense in one channel.
            Fill::Map { channel, .. } => *channel != Channel::Normal,
        };
        name && (3..=4).contains(&self.channels.len()) && self.channels.iter().all(fill)
    }

    pub fn pack(&self, maps: &Maps) -> Result<Image, Error> {
        let grey: Vec<Option<Image>> = self
            .channels
            .iter()
            .map(|f| match f {
                Fill::Map { channel, .. } => maps.get(channel).map(|m| {
                    if m.channels == 1 {
                        (**m).clone()
                    } else {
                        Field::brightness(m).image()
                    }
                }),
                Fill::Value { .. } => None,
            })
            .collect();
        let fills: Vec<pack::Fill<'_>> = self
            .channels
            .iter()
            .zip(&grey)
            .map(|(fill, image)| match (fill, image) {
                (Fill::Map { invert, .. }, Some(image)) => pack::Fill::From {
                    image,
                    channel: 0,
                    invert: *invert,
                },
                (Fill::Value { value }, _) => pack::Fill::Value(*value),
                (Fill::Map { channel, invert }, None) => {
                    let usual = usual(*channel);
                    pack::Fill::Value(if *invert { 1.0 - usual } else { usual })
                }
            })
            .collect();
        pack::pack(&fills)
    }
}
