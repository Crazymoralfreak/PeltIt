// SPDX-License-Identifier: Apache-2.0

//! Baking: a ray from each pixel of the Low-Poly to the High-Poly says what
//! the pixel of a map is. The card sends the rays, or the processor if there
//! is no card or it fails; the rest is the same for both.

mod gpu;
mod ground;
mod settings;
mod surface;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glam::{Vec2, Vec3, Vec4};
use peltit_mesh::Scene;
use peltit_texture::{Image, to_linear, to_srgb, unit};
use rayon::prelude::*;

use gpu::Gpu;
use ground::{Gather, Ground, Hit, Kernel, NONE, Probe, Ray, oct};
pub use settings::{
    Decal, From, Kind, Map, Match, Paint, Reach, Settings, Transfer, spread_factor,
};
pub use surface::tangents;
use surface::{Spot, Surface, face_normal, mix, normals};

/// Gets the share that is done; `false` cancels.
pub type Progress<'a> = &'a (dyn Fn(f32) -> bool + Sync);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("cancelled")]
    Cancelled,
    #[error("the Low-Poly has no UV")]
    NoUv,
    #[error("there is nothing to bake from")]
    NoSurface,
    #[error("the cage has other triangles than the Low-Poly")]
    Cage,
    #[error(transparent)]
    Image(#[from] peltit_texture::Error),
    #[error("the graphics card failed: {0}")]
    Gpu(String),
    #[error("Intel Open Image Denoise is not installed")]
    NoCleaner,
}

/// Takes the noise out of maps.
pub trait Cleaner: Send + Sync {
    fn is_ready(&self) -> bool;
    fn clean(
        &self,
        image: &Image,
        cpu: bool,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Image, String>;
}

/// The models of a bake.
#[derive(Clone, Default)]
pub struct Input {
    /// With the UV of the map.
    pub low: Arc<Scene>,
    /// The same model with the UV of its file, for [`From::Old`].
    pub old: Option<Arc<Scene>>,
    /// None: the Low-Poly itself.
    pub high: Option<Arc<Scene>>,
    /// The triangles of the Low-Poly with moved points.
    pub cage: Option<Arc<Scene>>,
    /// Meshes that lie over the High-Poly.
    pub decals: Option<Arc<Scene>>,
    /// The tiles of UDIM that are baked.
    pub tiles: u32,
}

impl Input {
    /// Whether both are the very same models.
    pub fn same(&self, other: &Self) -> bool {
        let same = |a: &Option<Arc<Scene>>, b: &Option<Arc<Scene>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        Arc::ptr_eq(&self.low, &other.low)
            && same(&self.old, &other.old)
            && same(&self.high, &other.high)
            && same(&self.cage, &other.cage)
            && same(&self.decals, &other.decals)
            && self.tiles == other.tiles
    }
}

/// A finished image: a map or a transferred texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Map(Map),
    Transfer(Transfer),
}

impl Key {
    pub fn name(&self) -> String {
        match self {
            Key::Map(m) => m.name().to_owned(),
            Key::Transfer(t) => t.name(),
        }
    }

    /// Whether 8 bits would show steps.
    pub fn is_deep(&self) -> bool {
        match self {
            Key::Map(m) => m.is_deep(),
            Key::Transfer(t) => t.kind == Kind::Normal,
        }
    }
}

#[derive(Clone)]
pub struct Tile {
    /// From 0; UDIM calls it 1001 and on.
    pub number: u32,
    pub maps: Vec<(Key, Arc<Image>)>,
    /// How far each pixel's ray went: [`EMPTY`], [`MISS`], or from 2 for
    /// near to 255 for the end of the reach.
    pub heat: Arc<Vec<u8>>,
}

impl Tile {
    pub fn map(&self, key: &Key) -> Option<&Arc<Image>> {
        self.maps.iter().find(|m| m.0 == *key).map(|m| &m.1)
    }
}

pub const EMPTY: u8 = 0;
pub const MISS: u8 = 1;
/// Heat from which a ray almost ended before the surface.
pub const FAR: u8 = 230;

/// How it went for one object of the Low-Poly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub name: String,
    pub pixels: u64,
    pub missed: u64,
    /// Close to the end of the reach.
    pub far: u64,
    /// No object of the High-Poly has its name or material.
    pub alone: bool,
}

impl Tally {
    /// The share of pixels whose rays hit.
    pub fn good(&self) -> f32 {
        if self.pixels == 0 {
            return 1.0;
        }
        1.0 - self.missed as f32 / self.pixels as f32
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub parts: Vec<Tally>,
    pub reach: Reach,
    pub seconds: f32,
    /// The card; None for the processor.
    pub card: Option<String>,
    /// Why the card was not used though it was wanted.
    pub fallback: Option<String>,
    /// Maps taken from the last bake.
    pub reused: usize,
    /// Why the noise is still there though it was to be taken out.
    pub noisy: Option<String>,
}

impl Report {
    pub fn total(&self) -> Tally {
        let sum = |f: fn(&Tally) -> u64| self.parts.iter().map(f).sum();
        Tally {
            name: String::new(),
            pixels: sum(|p| p.pixels),
            missed: sum(|p| p.missed),
            far: sum(|p| p.far),
            alone: self.parts.iter().any(|p| p.alone),
        }
    }
}

/// A finished bake.
#[derive(Clone)]
pub struct Baked {
    pub settings: Settings,
    pub input: Input,
    pub tiles: Vec<Tile>,
    pub report: Report,
}

impl Baked {
    /// The Low-Poly with a map in its vertex colours.
    pub fn painted(&self, map: Map) -> Scene {
        let mut out = (*self.input.low).clone();
        let key = Key::Map(map);
        for part in &mut out.parts {
            let color = |uv: Vec2| {
                let corner = Vec2::new(uv.x.floor(), uv.y.floor());
                let number = corner.x as i64 - corner.y as i64 * 10;
                let tile = self.tiles.iter().find(|t| i64::from(t.number) == number);
                let image = tile.and_then(|t| t.map(&key));
                let c = image.map_or(Vec4::ONE, |i| i.sample(uv));
                // Vertex colours are linear.
                let c = match map {
                    Map::Color | Map::Id => c.to_array().map(to_linear),
                    _ => c.to_array(),
                };
                [c[0], c[1], c[2], 1.0]
            };
            part.colors = part
                .uvs
                .par_iter()
                .map(|uv| {
                    let middle = (uv[0] + uv[1] + uv[2]) / 3.0;
                    // Not on the very edge of the island.
                    uv.map(|uv| color(uv.lerp(middle, 0.05)))
                })
                .collect();
        }
        out
    }
}

/// `blade` of `Blade_low.001` and `blade_high_screws`.
fn stem(name: &str) -> String {
    const ENDS: [&str; 8] = ["low", "high", "lowpoly", "highpoly", "lp", "hp", "lo", "hi"];
    let name = name.to_lowercase();
    let words: Vec<(usize, &str)> = name
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| (w.as_ptr() as usize - name.as_ptr() as usize, w))
        .collect();
    let trim = |s: &str| s.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
    if let Some((at, word)) = words.iter().rev().find(|w| ENDS.contains(&w.1)) {
        let before = trim(&name[..*at]);
        if before.is_empty() {
            return trim(&name[at + word.len()..]);
        }
        return before;
    }
    // Blender numbers its copies.
    match name.rsplit_once('.') {
        Some((stem, end)) if end.len() == 3 && end.bytes().all(|b| b.is_ascii_digit()) => {
            stem.to_owned()
        }
        _ => name,
    }
}

/// Numbers for names, from 1.
#[derive(Default)]
struct Groups(HashMap<String, u32>);

impl Groups {
    fn of(&mut self, name: String) -> u32 {
        let next = self.0.len() as u32 + 1;
        *self.0.entry(name).or_insert(next)
    }
}

/// The group of each triangle of a scene.
struct Grouping {
    parts: Vec<Option<u32>>,
    materials: Vec<Option<u32>>,
    by_material: bool,
    skipped: Vec<bool>,
    /// By part: the index of the material of each triangle.
    scene: Arc<Scene>,
}

impl Grouping {
    fn new(scene: &Arc<Scene>, settings: &Settings, groups: &mut Groups) -> Self {
        let by_material = settings.matching == Match::Material;
        let parts = scene.parts.iter().map(|p| {
            let skip = settings.skip_objects.contains(&p.name);
            (!skip).then(|| {
                groups.of(if by_material {
                    String::new()
                } else {
                    stem(&p.name)
                })
            })
        });
        let parts = parts.collect();
        let materials = scene
            .materials
            .iter()
            .map(|m| Some(groups.of(format!("\n{m}"))));
        let materials = materials.collect();
        let skipped = scene.materials.iter();
        let skipped = skipped
            .map(|m| settings.skip_materials.contains(m))
            .collect();
        Self {
            parts,
            materials,
            by_material,
            skipped,
            scene: scene.clone(),
        }
    }

    fn of(&self, part: u32, triangle: u32) -> Option<u32> {
        let own = self.parts.get(part as usize).copied().flatten()?;
        let scene = self.scene.parts.get(part as usize)?;
        let material = scene.materials.get(triangle as usize).map(|m| *m as usize);
        if material.is_some_and(|m| self.skipped.get(m) == Some(&true)) {
            return None;
        }
        if self.by_material {
            let named = material.and_then(|m| self.materials.get(m).copied().flatten());
            return Some(named.unwrap_or(own));
        }
        Some(own)
    }
}

/// The High-Poly as rays see it, kept between bakes.
struct Kept {
    scene: Arc<Scene>,
    matching: Match,
    skip: (Vec<String>, Vec<String>),
    names: Vec<String>,
    ground: Arc<Ground>,
}

/// Keeps what is slow to make: the tree of the High-Poly and the card.
#[derive(Default)]
pub struct Baker {
    kept: Option<Kept>,
    card: Option<Result<Gpu, String>>,
    /// Takes the noise out of soft maps, if the settings want it.
    cleaner: Option<Arc<dyn Cleaner>>,
}

enum Tracer<'a> {
    Cpu,
    Gpu(&'a mut Gpu),
}

impl Tracer<'_> {
    fn trace(&mut self, ground: &Ground, rays: &[Ray], cull: bool) -> Result<Vec<Hit>, Error> {
        match self {
            Tracer::Cpu => Ok(rays
                .par_iter()
                .with_min_len(256)
                .map(|r| ground.trace(r.origin, r.direction, r.limit, r.group, cull))
                .collect()),
            Tracer::Gpu(gpu) => gpu.trace(ground, rays, cull),
        }
    }

    fn gather(&mut self, ground: &Ground, p: &[Probe], g: &Gather) -> Result<Vec<f32>, Error> {
        match self {
            Tracer::Cpu => Ok(p
                .par_iter()
                .with_min_len(64)
                .map(|p| ground.gather(p, g))
                .collect()),
            Tracer::Gpu(gpu) => gpu.gather(ground, p, g),
        }
    }
}

/// The distances that were not given.
#[derive(Clone, Copy)]
struct Distances {
    reach: Reach,
    ao: f32,
    curvature: f32,
    cavity: f32,
    thickness: f32,
    lift: f32,
}

/// What has an image and tangents of its own.
struct Painted {
    transfer: Transfer,
    image: Image,
}

struct Decals {
    scene: Arc<Scene>,
    ground: Ground,
    color: Option<Image>,
    normal: Option<Image>,
    tangents: Vec<Vec<Vec4>>,
}

/// All that the pixels need.
struct Scenery<'a> {
    settings: &'a Settings,
    maps: Vec<Map>,
    high: Arc<Scene>,
    ground: Arc<Ground>,
    surface: Surface,
    old: Option<Arc<Scene>>,
    old_tangents: Vec<Vec<Vec4>>,
    high_tangents: Vec<Vec<Vec4>>,
    transfers: Vec<Painted>,
    decals: Option<Decals>,
    distances: Distances,
    bounds: (Vec3, Vec3),
}

/// A row of finished pixels.
struct Row {
    /// By map, then by transfer.
    images: Vec<Vec<u16>>,
    heat: Vec<u8>,
    probes: Vec<Probe>,
    /// Where the probes are.
    at: Vec<u32>,
    /// The part of the first spot of each pixel.
    parts: Vec<u32>,
}

/// From tangent space; None if the corner has none.
struct Frame {
    t: Vec3,
    b: Vec3,
    n: Vec3,
}

impl Frame {
    fn new(n: Vec3, t: Vec4) -> Self {
        let sign = if t.w < 0.0 { -1.0 } else { 1.0 };
        let t = t.truncate();
        Self {
            t,
            b: sign * n.cross(t),
            n,
        }
    }

    fn of(part: &peltit_mesh::Part, tangents: &[Vec4], t: usize, u: f32, v: f32) -> Self {
        let n = mix(normals(part, t), u, v);
        let one = |i| tangents.get(t * 3 + i).copied().unwrap_or(Vec4::X);
        let mut tangent = mix([one(0), one(1), one(2)], u, v);
        tangent.w = one(0).w;
        Self::new(n, tangent)
    }

    fn out(&self, m: Vec3) -> Vec3 {
        (self.t * m.x + self.b * m.y + self.n * m.z).normalize_or(self.n)
    }

    /// The inverse of [`Frame::out`].
    fn inward(&self, world: Vec3) -> Vec3 {
        let (x, y) = (self.b.cross(self.n), self.n.cross(self.t));
        let z = self.t.cross(self.b);
        let k = if self.t.dot(x) < 0.0 { -1.0 } else { 1.0 };
        (k * Vec3::new(world.dot(x), world.dot(y), world.dot(z))).normalize_or(Vec3::Z)
    }
}

/// Colours that are told apart easily.
fn id_color(i: u32) -> Vec3 {
    let hue = (i as f32 * 0.618_034).fract() * 6.0;
    let channel = |shift: f32| {
        let k = (hue + shift) % 6.0;
        (k.min(4.0 - k)).clamp(0.0, 1.0)
    };
    let c = Vec3::new(channel(5.0), channel(3.0), channel(1.0));
    let (light, dark) = [(1.0, 0.05), (0.7, 0.1), (0.95, 0.4)][(i / 5 % 3) as usize];
    dark + (1.0 - c) * (light - dark)
}

impl Scenery<'_> {
    /// What the rays of one row of pixels found.
    fn shade(&self, spots: &[Spot], hits: &[Hit], over: Option<&[Hit]>, row: u32) -> Row {
        let s = self.settings;
        let n = (s.samples * s.samples) as usize;
        let width = s.size as usize;
        let mut out = Row {
            images: Vec::new(),
            heat: vec![EMPTY; width],
            probes: Vec::new(),
            at: Vec::new(),
            parts: vec![NONE; width],
        };
        for m in &self.maps {
            let empty: &[u16] = match m {
                Map::Normal => &[32768, 32768, 65535],
                Map::WorldNormal => &[32768; 3],
                Map::Ao | Map::Thickness => &[65535],
                Map::Curvature => &[32768],
                Map::Cavity => &[65535],
                _ => &[0; 3],
            };
            out.images.push(empty.repeat(width));
        }
        for t in &self.transfers {
            let flat = t.transfer.kind == Kind::Normal;
            let c = if flat {
                3
            } else {
                usize::from(t.image.channels)
            };
            out.images.push(vec![0; width * c]);
        }
        let soft = self.maps.iter().any(|m| kernel(*m).is_some());
        let mut painted = vec![Vec4::ZERO; self.transfers.len()];
        for x in 0..width {
            let range = x * n..(x + 1) * n;
            let (mut count, mut struck, mut far) = (0.0f32, 0u32, 0.0f32);
            let (mut normal, mut world) = (Vec3::ZERO, Vec3::ZERO);
            let (mut place, mut color) = (Vec3::ZERO, Vec3::ZERO);
            let mut id = None;
            let mut probe: Option<Probe> = None;
            painted.fill(Vec4::ZERO);
            for i in range {
                let spot = spots[i];
                if spot.face == NONE {
                    continue;
                }
                let face = &self.surface.faces[spot.face as usize];
                if count == 0.0 {
                    out.parts[x] = face.part;
                }
                count += 1.0;
                let hit = hits[i];
                let (u, v) = (spot.u, spot.v);
                let c = &face.corners;
                let low = mix(c.map(|c| c.normal), u, v);
                let mut tangent = mix(c.map(|c| c.tangent), u, v);
                tangent.w = c[0].tangent.w;
                let frame = Frame::new(low, tangent);
                let mut got = low.normalize_or(face.normal);
                let mut point = mix(c.map(|c| c.point), u, v);
                let mut flat = face.normal;
                let mut paint = Vec3::ONE;
                let mut group = face.group;
                let owner = (hit.tri != NONE).then(|| self.ground.owners[hit.tri as usize]);
                if let Some((p, t)) = owner {
                    let part = &self.high.parts[p as usize];
                    let corners = part.corners(t as usize).unwrap_or_default();
                    flat = face_normal(corners);
                    got = mix(normals(part, t as usize), hit.u, hit.v).normalize_or(flat);
                    point = mix(corners, hit.u, hit.v);
                    group = self.ground.tris[hit.tri as usize].group;
                    if let Some(c) = part.colors.get(t as usize) {
                        paint = mix(c.map(Vec4::from), hit.u, hit.v).truncate();
                    }
                    struck += 1;
                    let (_, front) = self.surface.ray(spot, self.distances.reach, false);
                    // From the surface to either end.
                    let at = hit.t / hit_limit(&self.surface, spot, self.distances.reach);
                    let off = if at < front {
                        1.0 - at / front.max(1e-9)
                    } else {
                        (at - front) / (1.0 - front).max(1e-9)
                    };
                    far = far.max(off.clamp(0.0, 1.0));
                    id.get_or_insert_with(|| self.id(p, t));
                }
                if probe.is_none() || (owner.is_some() && struck == 1) {
                    probe = Some(Probe {
                        point,
                        normal: oct(got),
                        face: oct(flat),
                        seed: row.wrapping_mul(s.size).wrapping_add(x as u32),
                        group,
                    });
                }
                let over = over.map(|o| o[i]).filter(|o| o.tri != NONE && o.t <= hit.t);
                if let (Some(o), Some(d)) = (over, &self.decals) {
                    d.lay(o, &mut got, &mut paint);
                }
                normal += frame.inward(got);
                world += got;
                place += point;
                color += paint;
                for (t, sum) in self.transfers.iter().zip(&mut painted) {
                    *sum += self.transferred(t, spot, owner, hit, &frame);
                }
            }
            if count == 0.0 {
                continue;
            }
            out.heat[x] = if struck == 0 {
                MISS
            } else {
                2 + (far * 253.0) as u8
            };
            let mean = |v: Vec3| v / count;
            let packed = |v: Vec3| v.normalize_or(Vec3::Z) * 0.5 + 0.5;
            for (m, image) in self.maps.iter().zip(&mut out.images) {
                let value = match m {
                    Map::Normal => {
                        let flip = if s.flip_y { -1.0 } else { 1.0 };
                        packed(normal * Vec3::new(1.0, flip, 1.0))
                    }
                    Map::WorldNormal => packed(world),
                    Map::Position => {
                        let size = (self.bounds.1 - self.bounds.0).max(Vec3::splat(1e-9));
                        (mean(place) - self.bounds.0) / size
                    }
                    Map::Id => id.unwrap_or(Vec3::ZERO),
                    Map::Color => Vec3::from(mean(color).to_array().map(to_srgb)),
                    _ => continue,
                };
                let to = &mut image[x * 3..x * 3 + 3];
                to.copy_from_slice(&value.to_array().map(unit));
            }
            let images = out.images.iter_mut().skip(self.maps.len());
            for ((t, sum), image) in self.transfers.iter().zip(&painted).zip(images) {
                let v = *sum / count;
                let v = match t.transfer.kind {
                    Kind::Normal => {
                        let flip = if s.flip_y { -1.0 } else { 1.0 };
                        packed(v.truncate() * Vec3::new(1.0, flip, 1.0)).extend(1.0)
                    }
                    Kind::Color => {
                        let c = v.truncate().to_array().map(to_srgb);
                        Vec3::from(c).extend(v.w)
                    }
                    Kind::Data => v,
                };
                let c = image.len() / width;
                let v = v.to_array().map(unit);
                image[x * c..(x + 1) * c].copy_from_slice(&v[..c]);
            }
            if soft && let Some(probe) = probe {
                out.at.push(x as u32);
                out.probes.push(probe);
            }
        }
        out
    }

    fn id(&self, part: u32, triangle: u32) -> Vec3 {
        let material = self.high.parts[part as usize]
            .materials
            .get(triangle as usize);
        match material {
            Some(m) if !self.settings.id_by_object => id_color(*m),
            _ => id_color(part),
        }
    }

    fn transferred(
        &self,
        t: &Painted,
        spot: Spot,
        owner: Option<(u32, u32)>,
        hit: Hit,
        frame: &Frame,
    ) -> Vec4 {
        let face = &self.surface.faces[spot.face as usize];
        let (scene, tangents, part, triangle, u, v) = match (t.transfer.from, owner) {
            (From::Old, _) => {
                let scene = self.old.as_ref();
                (
                    scene,
                    &self.old_tangents,
                    face.part,
                    face.index,
                    spot.u,
                    spot.v,
                )
            }
            (From::High, Some((p, i))) => {
                (Some(&self.high), &self.high_tangents, p, i, hit.u, hit.v)
            }
            _ => (None, &self.high_tangents, 0, 0, 0.0, 0.0),
        };
        let normal = t.transfer.kind == Kind::Normal;
        let nothing = if normal { Vec4::Z } else { Vec4::ZERO };
        let Some(part_of) = scene.and_then(|s| s.parts.get(part as usize)) else {
            return nothing;
        };
        let Some(uv) = part_of.uvs.get(triangle as usize) else {
            return nothing;
        };
        let c = t.image.sample(mix(*uv, u, v));
        match t.transfer.kind {
            Kind::Data => c,
            Kind::Color => Vec3::from(c.truncate().to_array().map(to_linear)).extend(c.w),
            Kind::Normal => {
                let list = tangents.get(part as usize).map_or(&[][..], |t| t);
                let from = Frame::of(part_of, list, triangle as usize, u, v);
                let world = from.out(unpacked(c, t.transfer.flip_y));
                frame.inward(world).extend(0.0)
            }
        }
    }
}

fn unpacked(c: Vec4, flip_y: bool) -> Vec3 {
    let n = c.truncate() * 2.0 - 1.0;
    Vec3::new(n.x, if flip_y { -n.y } else { n.y }, n.z)
}

fn hit_limit(surface: &Surface, spot: Spot, reach: Reach) -> f32 {
    surface.ray(spot, reach, false).0.limit
}

impl Decals {
    /// Puts the decal over what lies below.
    fn lay(&self, hit: Hit, normal: &mut Vec3, color: &mut Vec3) {
        let (p, t) = self.ground.owners[hit.tri as usize];
        let (part, t) = (&self.scene.parts[p as usize], t as usize);
        let uv = part.uvs.get(t).map(|uv| mix(*uv, hit.u, hit.v));
        let image = self.color.as_ref().zip(uv).map(|(i, uv)| i.sample(uv));
        let own = part
            .colors
            .get(t)
            .map(|c| mix(c.map(Vec4::from), hit.u, hit.v));
        let c = match (image, own) {
            (Some(c), _) => Some(Vec3::from(c.truncate().to_array().map(to_linear)).extend(c.w)),
            (None, own) => own,
        };
        let alpha = c.map_or(1.0, |c| c.w);
        if let Some(c) = c {
            *color = color.lerp(c.truncate(), alpha);
        }
        let list = self.tangents.get(p as usize).map_or(&[][..], |t| t);
        let frame = Frame::of(part, list, t, hit.u, hit.v);
        let world = match (&self.normal, uv) {
            (Some(i), Some(uv)) => frame.out(unpacked(i.sample(uv), false)),
            // A flat decal with colours only leaves the relief alone.
            _ if self.color.is_some() => return,
            _ => frame.n.normalize_or(*normal),
        };
        *normal = normal.lerp(world, alpha).normalize_or(world);
    }
}

fn kernel(map: Map) -> Option<Kernel> {
    match map {
        Map::Ao => Some(Kernel::Occlusion),
        Map::Curvature | Map::Cavity => Some(Kernel::Relief),
        Map::Thickness => Some(Kernel::Thickness),
        _ => None,
    }
}

impl Baker {
    pub fn new(cleaner: Arc<dyn Cleaner>) -> Self {
        Self {
            cleaner: Some(cleaner),
            ..Self::default()
        }
    }

    /// Bakes. `last`: maps it has already are not made again if the models
    /// and the settings behind them are the same.
    pub fn bake(
        &mut self,
        input: &Input,
        settings: &Settings,
        last: Option<&Baked>,
        progress: Progress,
    ) -> Result<Baked, Error> {
        let start = Instant::now();
        let step = |x: f32| progress(x).then_some(()).ok_or(Error::Cancelled);
        step(0.0)?;
        if let Some(cage) = &input.cage {
            let shape =
                |s: &Scene| -> Vec<_> { s.parts.iter().map(|p| p.triangles.len()).collect() };
            if shape(cage) != shape(&input.low) {
                return Err(Error::Cage);
            }
        }
        let same = last.filter(|l| l.input.same(input) && l.settings.same_rays(settings));
        let has_decals = input.decals.is_some();
        let reusable = |m: Map| {
            let fresh = has_decals && matches!(m, Map::Normal | Map::WorldNormal | Map::Color);
            !fresh
                && same.is_some_and(|l| {
                    l.settings.same_map(settings, m)
                        && (l.report.noisy.is_none() || kernel(m).is_none())
                        && l.tiles.iter().all(|t| t.map(&Key::Map(m)).is_some())
                })
        };
        let mut wanted: Vec<Map> = settings.maps.clone();
        wanted.extend(settings.vertex);
        let mut seen = HashSet::new();
        wanted.retain(|m| seen.insert(*m));
        let maps: Vec<Map> = wanted.iter().copied().filter(|m| !reusable(*m)).collect();
        let cleaner = self.cleaner.clone().filter(|_| settings.denoise);
        let soft = maps.iter().any(|m| kernel(*m).is_some());
        // Better now than after a long bake.
        if settings.denoise && soft && !cleaner.as_ref().is_some_and(|c| c.is_ready()) {
            return Err(Error::NoCleaner);
        }
        let reused = wanted.len() - maps.len();

        let mut groups = Groups::default();
        let low = Grouping::new(&input.low, settings, &mut groups);
        let high = input.high.clone().unwrap_or_else(|| input.low.clone());
        let mut surface = Surface::new(
            &input.low,
            input.cage.as_deref(),
            &settings.paint,
            &|p, t| low.of(p, t),
        );
        if surface.faces.is_empty() {
            return Err(Error::NoUv);
        }
        step(0.02)?;
        let ground = self.ground(&high, settings, &mut groups)?;
        // The names were numbered anew, the ground keeps the old numbers.
        let numbers: HashMap<&str, u32> = self
            .kept
            .iter()
            .flat_map(|k| k.names.iter().enumerate())
            .map(|(i, n)| (n.as_str(), i as u32 + 1))
            .collect();
        let mut renamed: HashMap<u32, u32> = HashMap::new();
        for (name, number) in &groups.0 {
            renamed.insert(
                *number,
                numbers.get(name.as_str()).copied().unwrap_or(NONE - 1),
            );
        }
        for f in &mut surface.faces {
            f.group = renamed.get(&f.group).copied().unwrap_or(NONE - 1);
        }
        step(0.2)?;

        let distances = distances(input, settings, &surface, &ground);
        let mut transfers = Vec::new();
        for t in &settings.transfers {
            transfers.push(Painted {
                transfer: t.clone(),
                image: Image::read(&t.path)?,
            });
        }
        let bumps = |from: From| {
            let mut list = settings.transfers.iter();
            list.any(|t| t.from == from && t.kind == Kind::Normal)
        };
        let all = |s: &Scene| -> Vec<Vec<Vec4>> { s.parts.par_iter().map(tangents).collect() };
        let old_tangents = match &input.old {
            Some(old) if bumps(From::Old) => all(old),
            _ => Vec::new(),
        };
        let high_tangents = if bumps(From::High) {
            all(&high)
        } else {
            Vec::new()
        };
        let decals = match &input.decals {
            Some(scene) => Ground::new(scene, &|_, _| Some(1))
                .map(|ground| {
                    let read = |p: &Option<PathBuf>| p.as_deref().map(Image::read).transpose();
                    Ok::<_, Error>(Decals {
                        color: read(&settings.decal.color)?,
                        normal: read(&settings.decal.normal)?,
                        tangents: all(scene),
                        scene: scene.clone(),
                        ground,
                    })
                })
                .transpose()?,
            None => None,
        };
        let bounds = bounds(&input.low);
        let scenery = Scenery {
            settings,
            maps,
            high,
            ground,
            surface,
            old: input.old.clone(),
            old_tangents,
            high_tangents,
            transfers,
            decals,
            distances,
            bounds,
        };
        step(0.25)?;

        let mut report = Report {
            reach: distances.reach,
            reused,
            ..Report::default()
        };
        let mut done = None;
        if !settings.cpu {
            let card = self
                .card
                .get_or_insert_with(|| Gpu::new().map_err(|e| e.to_string()));
            match card {
                Ok(gpu) => match scenery.tiles(input.tiles, &mut Tracer::Gpu(gpu), progress) {
                    Ok(tiles) => {
                        report.card = Some(gpu.name.clone());
                        done = Some(tiles);
                    }
                    Err(Error::Gpu(e)) => {
                        // A lost card may be back the next time.
                        self.card = None;
                        report.fallback = Some(e);
                    }
                    Err(e) => return Err(e),
                },
                Err(e) => report.fallback = Some(e.clone()),
            }
        }
        let (mut tiles, counts) = match done {
            Some(done) => done,
            None => scenery.tiles(input.tiles, &mut Tracer::Cpu, progress)?,
        };

        if let Some(cleaner) = cleaner {
            let go_on = || progress(1.0);
            let all = tiles.iter_mut().flat_map(|t| &mut t.maps);
            let soft = |k: &Key| matches!(k, Key::Map(m) if kernel(*m).is_some());
            for (_, image) in all.filter(|m| soft(&m.0)) {
                match cleaner.clean(image, settings.cpu, &go_on) {
                    Ok(clean) => *image = Arc::new(clean),
                    // The maps are good without it too.
                    Err(e) => report.noisy = Some(e),
                }
                step(1.0)?;
            }
        }

        // In the wanted order, with those that did not change.
        for tile in &mut tiles {
            let old = same.and_then(|l| l.tiles.iter().find(|t| t.number == tile.number));
            let mut maps = Vec::with_capacity(tile.maps.len() + reused);
            for m in &wanted {
                let key = Key::Map(*m);
                let map = tile.map(&key).or_else(|| old.and_then(|t| t.map(&key)));
                maps.extend(map.cloned().map(|i| (key, i)));
            }
            maps.extend(
                tile.maps
                    .drain(..)
                    .filter(|m| matches!(m.0, Key::Transfer(_))),
            );
            tile.maps = maps;
        }
        let groups: HashSet<u32> = scenery.ground.tris.par_iter().map(|t| t.group).collect();
        let mut alone: HashSet<u32> = HashSet::new();
        if settings.matching != Match::All {
            let faces = scenery.surface.faces.iter();
            alone.extend(faces.filter(|f| !groups.contains(&f.group)).map(|f| f.part));
        }
        report.parts = input
            .low
            .parts
            .iter()
            .zip(counts)
            .enumerate()
            .map(|(i, (part, [pixels, missed, far]))| Tally {
                name: part.name.clone(),
                pixels,
                missed,
                far,
                alone: alone.contains(&(i as u32)),
            })
            .collect();
        report.seconds = start.elapsed().as_secs_f32();
        Ok(Baked {
            settings: settings.clone(),
            input: input.clone(),
            tiles,
            report,
        })
    }

    /// Frees the memory of the models.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn ground(
        &mut self,
        high: &Arc<Scene>,
        settings: &Settings,
        groups: &mut Groups,
    ) -> Result<Arc<Ground>, Error> {
        let skip = (
            settings.skip_objects.clone(),
            settings.skip_materials.clone(),
        );
        // By name and all alike are the same groups.
        let by_material = |m: Match| m == Match::Material;
        if let Some(k) = &self.kept
            && Arc::ptr_eq(&k.scene, high)
            && by_material(k.matching) == by_material(settings.matching)
            && k.skip == skip
        {
            return Ok(k.ground.clone());
        }
        self.kept = None;
        let grouping = Grouping::new(high, settings, groups);
        let ground = Ground::new(high, &|p, t| grouping.of(p, t)).ok_or(Error::NoSurface)?;
        let ground = Arc::new(ground);
        let mut names: Vec<(u32, String)> = groups.0.iter().map(|(n, i)| (*i, n.clone())).collect();
        names.sort_unstable();
        self.kept = Some(Kept {
            scene: high.clone(),
            matching: settings.matching,
            skip,
            names: names.into_iter().map(|n| n.1).collect(),
            ground: ground.clone(),
        });
        Ok(ground)
    }
}

fn bounds(scene: &Scene) -> (Vec3, Vec3) {
    let all = scene.parts.iter().filter_map(|p| p.bounds());
    all.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        .unwrap_or_default()
}

fn distances(input: &Input, settings: &Settings, surface: &Surface, ground: &Ground) -> Distances {
    let (low, high) = bounds(&input.low);
    let size = (high - low).length().max(1e-6);
    let reach = settings.reach.unwrap_or_else(|| {
        if input.high.is_none() {
            return Reach {
                front: size * 1e-3,
                back: size * 1e-3,
            };
        }
        // How far the surfaces are apart, at some of the faces.
        let every = (surface.faces.len() / 4096).max(1);
        let (mut front, mut back): (Vec<f32>, Vec<f32>) = surface
            .faces
            .par_iter()
            .step_by(every)
            .flat_map_iter(|f| {
                let group = if settings.matching == Match::All {
                    0
                } else {
                    f.group
                };
                [(0.33, 0.33), (0.1, 0.1), (0.8, 0.1), (0.1, 0.8)].map(|(u, v)| {
                    let p = mix(f.corners.map(|c| c.point), u, v);
                    let n = mix(f.corners.map(|c| c.out), u, v).normalize_or(f.normal);
                    let far = size * 0.1;
                    // The outer side of the surface is seen from outside.
                    let out = ground.trace(p + n * far, -n, far * 2.0, group, settings.cull);
                    (out.tri != NONE).then_some(far - out.t)
                })
            })
            .flatten()
            .partition_map(|x| {
                if x > 0.0 {
                    rayon::iter::Either::Left(x)
                } else {
                    rayon::iter::Either::Right(-x)
                }
            });
        // All but a few outliers, with room to spare.
        let most = |list: &mut Vec<f32>| {
            list.sort_unstable_by(f32::total_cmp);
            let at = (list.len() * 98 / 100).min(list.len().saturating_sub(1));
            (list.get(at).copied().unwrap_or(0.0) * 1.5).max(size * 2e-3)
        };
        Reach {
            front: most(&mut front),
            back: most(&mut back),
        }
    });
    Distances {
        reach,
        ao: settings.ao_reach.unwrap_or(size * 0.25),
        curvature: settings.curvature_reach.unwrap_or(size * 0.01),
        cavity: settings.cavity_reach.unwrap_or(size * 0.004),
        thickness: settings.thickness_reach.unwrap_or(size * 0.25),
        lift: size * 5e-5,
    }
}

/// Pixels, missed and far ones, by part.
type Counts = Vec<[u64; 3]>;

impl Scenery<'_> {
    fn tiles(
        &self,
        most: u32,
        tracer: &mut Tracer,
        progress: Progress,
    ) -> Result<(Vec<Tile>, Counts), Error> {
        let numbers = self.surface.tiles(most);
        if numbers.is_empty() {
            return Err(Error::NoUv);
        }
        let parts = self.surface.faces.iter().map(|f| f.part + 1).max();
        let mut counts = vec![[0u64; 3]; parts.unwrap_or(0) as usize];
        let mut tiles = Vec::new();
        let count = numbers.len() as f32;
        for (i, number) in numbers.into_iter().enumerate() {
            let within = |x: f32| progress(0.25 + 0.75 * (i as f32 + x) / count);
            tiles.push(self.tile(number, tracer, &mut counts, &within)?);
        }
        Ok((tiles, counts))
    }

    fn tile(
        &self,
        number: u32,
        tracer: &mut Tracer,
        counts: &mut Counts,
        progress: Progress,
    ) -> Result<Tile, Error> {
        let s = self.settings;
        let (size, n) = (s.size, s.samples);
        let width = size as usize;
        let mut keys: Vec<Key> = self.maps.iter().map(|m| Key::Map(*m)).collect();
        let mut images: Vec<Image> = self
            .maps
            .iter()
            .map(|m| Image::new(size, size, m.channels()))
            .collect();
        for t in &self.transfers {
            keys.push(Key::Transfer(t.transfer.clone()));
            let flat = t.transfer.kind == Kind::Normal;
            images.push(Image::new(
                size,
                size,
                if flat { 3 } else { t.image.channels },
            ));
        }
        let mut heat = vec![EMPTY; width * width];
        // About a million rays in a band.
        let rows = ((1 << 20) / (size * n * n)).clamp(1, size);
        let bands = self.surface.bands(number, size, rows);
        let per_row = (size * n * n) as usize;
        for (b, faces) in bands.iter().enumerate() {
            if !progress(b as f32 / bands.len() as f32 * 0.97) {
                return Err(Error::Cancelled);
            }
            let first = b as u32 * rows;
            let last = (first + rows).min(size);
            let spots: Vec<Spot> = (first..last)
                .into_par_iter()
                .flat_map_iter(|y| self.surface.row(number, size, n, y, faces))
                .collect();
            // Only for spots that are there: much of a map may be empty.
            let used: Vec<u32> = (0..spots.len() as u32)
                .into_par_iter()
                .filter(|i| spots[*i as usize].face != NONE)
                .collect();
            let matched = s.matching != Match::All;
            let rays: Vec<Ray> = used
                .par_iter()
                .map(|i| {
                    self.surface
                        .ray(spots[*i as usize], self.distances.reach, matched)
                        .0
                })
                .collect();
            let spread = |found: Vec<Hit>| {
                let none = Hit {
                    tri: NONE,
                    ..Hit::default()
                };
                let mut all = vec![none; spots.len()];
                for (i, hit) in used.iter().zip(found) {
                    all[*i as usize] = hit;
                }
                all
            };
            let hits = spread(tracer.trace(&self.ground, &rays, s.cull)?);
            let over = match &self.decals {
                Some(d) => {
                    let mut all = rays.clone();
                    all.iter_mut().for_each(|r| r.group = 0);
                    Some(spread(Tracer::Cpu.trace(&d.ground, &all, false)?))
                }
                None => None,
            };
            let done: Vec<Row> = (first..last)
                .into_par_iter()
                .map(|y| {
                    let at = (y - first) as usize * per_row;
                    let range = at..at + per_row;
                    let over = over.as_ref().map(|o| &o[range.clone()]);
                    self.shade(&spots[range.clone()], &hits[range], over, y)
                })
                .collect();

            let mut probes = Vec::new();
            let mut places = Vec::new();
            for (y, row) in (first..last).zip(&done) {
                for (image, data) in images.iter_mut().zip(&row.images) {
                    let at = y as usize * data.len();
                    image.data[at..at + data.len()].copy_from_slice(data);
                }
                let at = y as usize * width;
                heat[at..at + width].copy_from_slice(&row.heat);
                probes.extend_from_slice(&row.probes);
                places.extend(row.at.iter().map(|x| at + *x as usize));
                for (h, p) in row.heat.iter().zip(&row.parts) {
                    if let Some(c) = counts.get_mut(*p as usize) {
                        c[0] += 1;
                        c[1] += u64::from(*h == MISS);
                        c[2] += u64::from(*h >= FAR);
                    }
                }
            }
            for (m, image) in self.maps.iter().zip(&mut images) {
                let Some(kernel) = kernel(*m) else { continue };
                let alone = *m == Map::Ao && s.ao_alone;
                if !alone {
                    probes.par_iter_mut().for_each(|p| p.group = 0);
                } else {
                    let groups = done.iter().flat_map(|r| &r.probes).map(|p| p.group);
                    for (p, g) in probes.iter_mut().zip(groups) {
                        p.group = g;
                    }
                }
                let d = &self.distances;
                let gather = Gather {
                    kernel,
                    reach: match m {
                        Map::Ao => d.ao,
                        Map::Thickness => d.thickness,
                        Map::Cavity => d.cavity,
                        _ => d.curvature,
                    },
                    lift: d.lift,
                    least: s.rays.min(16),
                    most: s.rays,
                    enough: if s.adaptive { 1e-4 } else { 0.0 },
                };
                let values = tracer.gather(&self.ground, &probes, &gather)?;
                for (at, v) in places.iter().zip(values) {
                    image.data[*at] = unit(match m {
                        // Edges are light, grooves dark, flat is grey.
                        Map::Curvature => 0.5 - 0.5 * v * s.curvature_strength,
                        Map::Cavity => 1.0 - v.max(0.0) * s.cavity_strength,
                        _ => v,
                    });
                }
            }
        }
        // Where no ray hit, the maps say nothing: black there would be a
        // stain on every material.
        for (m, image) in self.maps.iter().zip(&mut images) {
            let calm = match m {
                Map::Ao | Map::Cavity | Map::Thickness => u16::MAX,
                Map::Curvature => unit(0.5),
                _ => continue,
            };
            let pixels = image.data.par_iter_mut().zip(&heat);
            pixels.for_each(|(v, h)| {
                if *h == MISS {
                    *v = calm;
                }
            });
        }
        grow(&mut images, &heat, width, s.padding);
        Ok(Tile {
            number,
            maps: keys
                .into_iter()
                .zip(images.into_iter().map(Arc::new))
                .collect(),
            heat: Arc::new(heat),
        })
    }
}

/// Grows the islands over their edges, or smaller copies of the map would
/// mix them with what is between.
fn grow(images: &mut [Image], heat: &[u8], width: usize, padding: u32) {
    if padding == 0 || width == 0 {
        return;
    }
    let mut full: Vec<bool> = heat.par_iter().map(|h| *h != EMPTY).collect();
    let height = heat.len() / width;
    let around = |i: usize| {
        let (x, y) = ((i % width) as isize, (i / width) as isize);
        const NEAR: [(isize, isize); 8] = [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ];
        NEAR.into_iter().filter_map(move |(dx, dy)| {
            let (x, y) = (x + dx, y + dy);
            let inside = x >= 0 && y >= 0 && x < width as isize && y < height as isize;
            inside.then(|| y as usize * width + x as usize)
        })
    };
    // Each empty pixel at the edge, and the full one it is made from.
    let mut moves: Vec<(u32, u32)> = (0..heat.len())
        .into_par_iter()
        .filter(|i| !full[*i])
        .filter_map(|i| around(i).find(|j| full[*j]).map(|j| (i as u32, j as u32)))
        .collect();
    let mut from = 0;
    for pass in 0..padding {
        let to = moves.len();
        for m in &moves[from..to] {
            full[m.0 as usize] = true;
        }
        if pass + 1 == padding || from == to {
            break;
        }
        for k in from..to {
            let i = moves[k].0;
            for j in around(i as usize) {
                if !full[j] {
                    full[j] = true;
                    moves.push((j as u32, i));
                }
            }
        }
        from = to;
    }
    images.par_iter_mut().for_each(|image| {
        let n = usize::from(image.channels);
        for (to, from) in &moves {
            let from = *from as usize * n;
            image.data.copy_within(from..from + n, *to as usize * n);
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
