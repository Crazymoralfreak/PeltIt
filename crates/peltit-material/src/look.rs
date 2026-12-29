// SPDX-License-Identifier: Apache-2.0

//! How a layer lies over those below it.

use peltit_graph::{Channel, Mode, Wear};
use peltit_paint::{Lay, Marks};
use serde::{Deserialize, Serialize};

/// A mask that follows the shape of the model.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Smart {
    pub wear: Wear,
    pub amount: f32,
    pub contrast: f32,
    pub uneven: f32,
}

impl Default for Smart {
    fn default() -> Self {
        Self {
            wear: Wear::Edges,
            amount: 0.5,
            contrast: 0.7,
            uneven: 0.4,
        }
    }
}

/// Where a layer shows. What is painted lies over the rest of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    /// The layer shows where nothing is painted.
    pub full: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smart: Option<Smart>,
    pub invert: bool,
    /// In thousandths of the side of the map.
    pub blur: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// The layer holds painted colours rather than a material.
    pub ink: bool,
    /// None: it covers all of its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<Mask>,
    /// The strokes of the mask, or those of colour.
    #[serde(skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    pub strength: f32,
    /// For the colours; the other channels are mixed.
    pub mode: Mode,
    /// The channels it leaves alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<Channel>,
    pub lay: Lay,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            ink: false,
            mask: None,
            marks: Marks::default(),
            strength: 1.0,
            mode: Mode::Mix,
            off: Vec::new(),
            lay: Lay::default(),
        }
    }
}

impl Look {
    /// A layer that shows only where it is painted.
    pub fn painted(ink: bool) -> Self {
        Self {
            ink,
            mask: (!ink).then(Mask::default),
            ..Self::default()
        }
    }

    /// Whether there are strokes that belong to one model.
    pub fn is_painted(&self) -> bool {
        self.ink || !self.marks.is_empty()
    }

    pub fn is_sound(&self) -> bool {
        let share = |x: f32| (0.0..=1.0).contains(&x);
        let mask = self.mask.is_none_or(|m| {
            (0.0..=30.0).contains(&m.blur)
                && m.smart
                    .is_none_or(|s| share(s.amount) && share(s.contrast) && share(s.uneven))
        });
        mask && share(self.strength)
            && self.off.len() <= Channel::ALL.len()
            && self.lay.is_sound()
            && self.marks.is_sound()
    }

    /// Nothing of what lies below is seen.
    pub(crate) fn hides(&self) -> bool {
        !self.ink
            && self.mask.is_none()
            && self.strength == 1.0
            && self.mode == Mode::Mix
            && self.off.is_empty()
    }
}
