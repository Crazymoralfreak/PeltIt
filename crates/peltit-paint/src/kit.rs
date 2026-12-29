// SPDX-License-Identifier: Apache-2.0

//! Sets of brushes, as they are kept in files.

use serde::{Deserialize, Serialize};

use crate::mark::Brush;

/// The end of the name of a file with a set.
pub const EXTENSION: &str = "peltbrush";

const MOST: usize = 1000;

/// What the force of the pen changes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Press {
    pub size: bool,
    pub force: bool,
    pub turn: bool,
    /// What is left for the lightest touch.
    pub low: f32,
    /// Above 1 the pen has to be pressed harder.
    pub bend: f32,
}

impl Default for Press {
    fn default() -> Self {
        Self {
            size: true,
            force: false,
            turn: false,
            low: 0.1,
            bend: 1.0,
        }
    }
}

impl Press {
    pub fn curve(&self, force: f32) -> f32 {
        self.low + (1.0 - self.low) * force.clamp(0.0, 1.0).powf(self.bend)
    }

    /// The size, the force and the turn of a print.
    pub fn of(&self, force: f32) -> (f32, f32, f32) {
        let v = self.curve(force);
        let one = |on: bool| if on { v } else { 1.0 };
        let turn = if self.turn {
            v * std::f32::consts::PI
        } else {
            0.0
        };
        (one(self.size), one(self.force), turn)
    }

    fn is_sound(&self) -> bool {
        (0.0..=1.0).contains(&self.low) && (0.1..=10.0).contains(&self.bend)
    }
}

/// A brush with a name. Its radius is that of the model it was made on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub brush: Brush,
    pub press: Press,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kit {
    pub name: String,
    #[serde(default)]
    pub brushes: Vec<Preset>,
}

impl Kit {
    /// None for what is no set, or a damaged one.
    pub fn read(text: &str) -> Option<Self> {
        let kit: Self = serde_json::from_str(text).ok()?;
        kit.is_sound().then_some(kit)
    }

    pub fn is_sound(&self) -> bool {
        let named = |name: &str| !name.trim().is_empty() && name.len() <= 200;
        named(&self.name)
            && self.brushes.len() <= MOST
            && self
                .brushes
                .iter()
                .all(|b| named(&b.name) && b.brush.is_sound() && b.press.is_sound())
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}
