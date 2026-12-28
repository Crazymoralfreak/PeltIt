// SPDX-License-Identifier: Apache-2.0

//! A small picture of a material: a ball in the light of a studio, counted
//! without a graphics card, so a thread can make it.

use std::sync::Arc;

use glam::{Vec2, Vec3};
use peltit_graph::{Baked, Channel, Engine, Failure, Graph, Maps, noise};
use peltit_texture::{Field, Image, to_linear, to_srgb};
use rayon::prelude::*;

/// The way to each lamp, how small it is, its strength.
const LAMPS: [(Vec3, f32, f32); 3] = [
    (Vec3::new(-0.55, 0.6, 0.58), 9.0, 4.0),
    (Vec3::new(0.85, 0.25, 0.45), 14.0, 2.0),
    (Vec3::new(0.0, 1.0, 0.0), 6.0, 1.2),
];

fn around(way: Vec3, rough: f32) -> f32 {
    let soft = 0.05 + rough * 0.8;
    let t = ((way.y + soft) / (2.0 * soft)).clamp(0.0, 1.0);
    0.08 + 0.2 * t * t * (3.0 - 2.0 * t)
}

fn lamps(way: Vec3, sharp: f32) -> f32 {
    let one = |(to, small, strength): &(Vec3, f32, f32)| {
        let share = sharp / (small + sharp);
        strength * share * (small * share * (way.dot(to.normalize()) - 1.0)).exp()
    };
    LAMPS.iter().map(one).sum()
}

/// RGBA with 8 bits, clear around the ball.
pub fn ball(maps: &Maps, side: u32) -> Vec<u8> {
    let mut out = vec![0; side as usize * side as usize * 4];
    let read = |channel: Channel, uv: Vec2, or: Vec3| {
        maps.get(&channel).map_or(or, |m| m.sample(uv).truncate())
    };
    let radius = side as f32 * 0.47;
    out.par_chunks_mut((side as usize * 4).max(1))
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let middle = Vec2::splat(side as f32 / 2.0);
                let at = (Vec2::new(x as f32, y as f32) + 0.5 - middle) / radius;
                let far = at.length();
                let cover = ((1.0 - far) * radius + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let at = at / far.max(1.0);
                let z = (1.0 - at.length_squared()).max(0.0).sqrt();
                let n = Vec3::new(at.x, -at.y, z);
                // Once over the half that is seen.
                let across = (n.x.atan2(n.z) / std::f32::consts::PI + 0.5).clamp(0.0, 1.0);
                let down = n.y.clamp(-1.0, 1.0).acos() / std::f32::consts::PI;
                let uv = Vec2::new(across, down);
                let base = read(Channel::BaseColor, uv, Vec3::splat(0.5));
                let base = Vec3::from(base.to_array().map(to_linear));
                let metal = read(Channel::Metallic, uv, Vec3::ZERO).x;
                let rough = read(Channel::Roughness, uv, Vec3::splat(0.6)).x.max(0.05);
                let ao = read(Channel::Ao, uv, Vec3::ONE).x;
                let glow = read(Channel::Emissive, uv, Vec3::ZERO);
                let bump = read(Channel::Normal, uv, Vec3::new(0.5, 0.5, 1.0)) * 2.0 - 1.0;
                let along = Vec3::new(n.z, 0.0, -n.x).normalize_or(Vec3::X);
                let n = (along * bump.x + n.cross(along) * bump.y + n * bump.z).normalize_or(n);
                let facing = n.z.clamp(0.02, 1.0);
                let f0 = Vec3::splat(0.04).lerp(base, metal);
                let edge = (1.0 - facing).powi(5) * (1.0 - rough);
                let gives = f0 + (Vec3::ONE - f0) * edge;
                let back = 2.0 * n.z * n - Vec3::Z;
                let alpha = (rough * rough).max(1e-3);
                let sharp = 0.5 / (alpha * alpha * facing);
                let shine = (around(back, rough) + lamps(back, sharp)) * gives;
                let soft = (around(n, 1.0) + lamps(n, 2.133) * 1.1) * base * (1.0 - metal);
                let glow = Vec3::from(glow.to_array().map(to_linear));
                let light = (soft + shine) * ao + glow;
                // Bright parts bend towards white.
                let shown = |v: f32| {
                    let v = if v > 0.7 {
                        0.7 + 0.3 * (1.0 - (-(v - 0.7) / 0.3).exp())
                    } else {
                        v
                    };
                    (to_srgb(v) * 255.0 + 0.5) as u8
                };
                let [r, g, b] = light.to_array().map(shown);
                *to = [r, g, b, (cover * 255.0 + 0.5) as u8];
            }
        });
    out
}

/// A material as a ball of `side` pixels. What would be baked for a model is
/// made up, so that worn edges show here too.
pub fn picture(
    engine: &mut Engine,
    graph: &Graph,
    side: u32,
    go_on: &dyn Fn() -> bool,
) -> Result<Image, Failure> {
    const SIZE: u32 = 256;
    let curvature = Field::make(SIZE, SIZE, |x, y| {
        let at = Vec2::new(x as f32, y as f32) / SIZE as f32 * 5.0;
        0.5 + 0.5 * noise::perlin(at, 5, 3).max(0.0)
    });
    let mut flat = Image::new(4, 4, 3);
    let pixels = flat.data.as_chunks_mut::<3>().0;
    pixels.fill([32768, 32768, u16::MAX]);
    let mut white = Image::new(4, 4, 1);
    white.data.fill(u16::MAX);
    let white = Arc::new(white);
    let baked = [
        (Baked::Curvature, Arc::new(curvature.image())),
        (Baked::Normal, Arc::new(flat)),
        (Baked::Ao, Arc::clone(&white)),
        (Baked::Thickness, Arc::clone(&white)),
        (Baked::Cavity, white),
    ];
    engine.set_baked(baked.into_iter().map(|(k, i)| (k, (0, i))).collect());
    let maps = engine.maps(graph, SIZE, go_on)?;
    let mut out = Image::new(side, side, 4);
    let pixels = ball(&maps, side);
    let pairs = out.data.iter_mut().zip(pixels);
    pairs.for_each(|(to, v)| *to = u16::from(v) * 257);
    Ok(out)
}
