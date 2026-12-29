// SPDX-License-Identifier: Apache-2.0

//! Painting on a model. What is kept is the way of the brush over the
//! surface, not pixels: it has no resolution, a new UV does not touch it,
//! and taking a stroke back is leaving it out.

mod body;
mod canvas;
mod dabs;
mod kit;
mod lay;
mod make;
mod mark;
mod shots;

pub use body::{Body, Spot, island};
pub use canvas::{BLOCK, Easel, Frame, Open, Painted, Places};
pub use dabs::{Tip, stroke_picture};
pub use kit::{EXTENSION as KIT_EXTENSION, Kit, Preset, Press};
pub use lay::{Lay, Way};
pub use make::{Curve, Knot, Pen, Spray, Symmetry, drip, spray};
pub use mark::{Brush, Ink, Mark, Marks, Point, Spread, What};
pub use shots::{Cast, Eye, Shot, Shots, Told, View};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
