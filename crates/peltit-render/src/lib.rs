// SPDX-License-Identifier: Apache-2.0

//! The 3D view: a camera, the meshes and the grid, drawn into a texture that
//! the window shows as a picture.

pub mod camera;
mod light;
mod surface;
mod viewport;

pub use egui_wgpu::wgpu;

pub use camera::{Camera, StandardView};
pub use light::Place;
pub use surface::{Hit, Surface, pick};
pub use viewport::{Block, Coat, LAYERS, Line, Look, Shading, Skin, View, Viewport};
