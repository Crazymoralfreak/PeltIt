// SPDX-License-Identifier: Apache-2.0

//! Meshes of PeltIt: reading files, finding faults and repairing them.
//!
//! Everything is brought to metres, Y up, right-handed. Points hold places;
//! normals and UV belong to the corners of triangles, so a seam does not cut
//! the surface.

mod check;
mod gltf_file;
pub mod gltf_materials;
mod repair;
mod simplify;
mod stl;
mod ufbx_file;
pub mod write;

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec2, Vec3};

pub use check::{Fault, Finding, check};
pub use repair::{Repair, Repaired, repair};
pub use simplify::{Keep, simplify};

/// Everything read from one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub parts: Vec<Part>,
    pub materials: Vec<String>,
    /// Bones; empty for a model without a skeleton.
    pub joints: Vec<Joint>,
    /// What the file has and PeltIt left out.
    pub notes: Vec<Note>,
}

/// One object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub name: String,
    pub points: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// The polygon of the file each triangle was cut from.
    pub polygons: Vec<u32>,
    /// One per triangle, or empty.
    pub normals: Vec<[Vec3; 3]>,
    /// One per triangle, or empty. V grows down, as in glTF.
    pub uvs: Vec<[Vec2; 3]>,
    /// Linear RGBA, one per triangle, or empty.
    pub colors: Vec<[[f32; 4]; 3]>,
    /// Index into `Scene::materials`, one per triangle, or empty.
    pub materials: Vec<u32>,
    /// One per point, or empty: up to four bones and their weights.
    pub skin: Vec<[(u16, f32); 4]>,
    pub morphs: Vec<Morph>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<u16>,
    pub world: Mat4,
    /// From the model to the bone, in the pose of the skin.
    pub inverse_bind: Mat4,
}

/// A shape key: how far each point moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Morph {
    pub name: String,
    pub offsets: Vec<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// Points or lines without a surface.
    NotTriangles,
    Animations,
    /// More than four bones on a point: the weakest were dropped.
    ManyBones,
    /// Skins of FBX parts with different bone settings, or too many bones.
    SkinDropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Gltf,
    Fbx,
    Obj,
    Stl,
}

pub const EXTENSIONS: [&str; 5] = ["fbx", "obj", "gltf", "glb", "stl"];

impl Format {
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "gltf" | "glb" => Self::Gltf,
            "fbx" => Self::Fbx,
            "obj" => Self::Obj,
            "stl" => Self::Stl,
            _ => return None,
        })
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("this kind of file is not supported")]
    Format,
    #[error("{file}: {reason}", file = .file.display())]
    Io { file: PathBuf, reason: String },
    #[error("the file is larger than {0} MB")]
    TooLarge(u64),
    #[error("the file is damaged: {0}")]
    Damaged(String),
    #[error("the file needs the extension {0}, which is not supported")]
    Extension(String),
    #[error("there are no triangles in the file")]
    Empty,
    #[error("cancelled")]
    Cancelled,
}

fn damaged(reason: impl Into<String>) -> Error {
    Error::Damaged(reason.into())
}

/// Files above this are refused before they are read.
const MAX_FILE: u64 = 4 << 30;
/// Points or triangles of one part.
const MAX_COUNT: usize = 200_000_000;

fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    let io = |e: std::io::Error| Error::Io {
        file: path.to_owned(),
        reason: e.to_string(),
    };
    if std::fs::metadata(path).map_err(io)?.len() > MAX_FILE {
        return Err(Error::TooLarge(MAX_FILE >> 20));
    }
    std::fs::read(path).map_err(io)
}

/// Reads a model. `cancelled` is asked now and then.
/// `frame` counts only for formats that do not name theirs; without it the
/// usual one is taken.
pub fn load(
    path: &Path,
    frame: Option<Frame>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Scene, Error> {
    let format = Format::of(path).ok_or(Error::Format)?;
    let bytes = read_file(path)?;
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&bytes, format, &name, path.parent(), frame, cancelled)
}

/// Reads a model from memory. Without a `folder` the buffers of a glTF must
/// lie inside the file.
pub fn parse(
    bytes: &[u8],
    format: Format,
    name: &str,
    folder: Option<&Path>,
    frame: Option<Frame>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Scene, Error> {
    let mut scene = match format {
        Format::Gltf => gltf_file::parse(bytes, folder, cancelled)?,
        Format::Fbx | Format::Obj => ufbx_file::parse(bytes, format, cancelled)?,
        Format::Stl => stl::parse(bytes)?,
    };
    if cancelled() {
        return Err(Error::Cancelled);
    }
    scene.parts.retain(|p| !p.triangles.is_empty());
    if scene.parts.is_empty() {
        return Err(Error::Empty);
    }
    for part in &mut scene.parts {
        if part.name.trim().is_empty() {
            name.clone_into(&mut part.name);
        }
    }
    if let Some(usual) = format.guess() {
        let frame = frame
            .filter(|f| f.unit.is_finite() && f.unit > 0.0)
            .unwrap_or(usual);
        scene.reframe(frame);
    }
    scene.notes.dedup();
    Ok(scene)
}

/// What a file does not say about itself.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    /// Metres in one unit of the file.
    pub unit: f32,
    pub z_up: bool,
}

impl Frame {
    /// A direction of the file in the axes of the program.
    fn turn(self, v: Vec3) -> Vec3 {
        if self.z_up {
            Vec3::new(v.x, v.z, -v.y)
        } else {
            v
        }
    }

    /// Turns a direction that was read in this frame as `other` has it.
    pub fn turned(self, other: Frame, v: Vec3) -> Vec3 {
        let own = if self.z_up {
            Vec3::new(v.x, -v.z, v.y)
        } else {
            v
        };
        other.turn(own)
    }
}

impl Format {
    /// The usual frame of files that do not name theirs; None for those that
    /// do.
    pub fn guess(self) -> Option<Frame> {
        match self {
            Format::Obj => Some(Frame {
                unit: 1.0,
                z_up: false,
            }),
            // As 3D printing has it.
            Format::Stl => Some(Frame {
                unit: 0.001,
                z_up: true,
            }),
            Format::Gltf | Format::Fbx => None,
        }
    }
}

impl Scene {
    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.triangles.len()).sum()
    }

    /// Adds all of `other`, for several models on one map.
    pub fn append(&mut self, mut other: Scene) {
        let (materials, joints) = (self.materials.len() as u32, self.joints.len() as u16);
        // Beyond this a bone could not be named; then the skin goes.
        let fits = self.joints.len() + other.joints.len() <= usize::from(u16::MAX);
        for part in &mut other.parts {
            part.materials.iter_mut().for_each(|m| *m += materials);
            if fits {
                part.skin.iter_mut().flatten().for_each(|b| b.0 += joints);
            } else {
                part.skin.clear();
            }
        }
        if fits {
            for joint in &mut other.joints {
                joint.parent = joint.parent.map(|p| p + joints);
            }
            self.joints.append(&mut other.joints);
        } else {
            self.notes.push(Note::SkinDropped);
        }
        self.parts.append(&mut other.parts);
        self.materials.append(&mut other.materials);
        self.notes.append(&mut other.notes);
        self.notes.dedup();
    }

    /// Brings a scene of OBJ or STL to metres and Y up.
    fn reframe(&mut self, frame: Frame) {
        let turn = |v: Vec3| frame.turn(v);
        for part in &mut self.parts {
            for p in &mut part.points {
                *p = turn(*p) * frame.unit;
            }
            for n in part.normals.iter_mut().flatten() {
                *n = turn(*n);
            }
        }
    }
}

impl Part {
    pub fn corners(&self, triangle: usize) -> Option<[Vec3; 3]> {
        let [a, b, c] = *self.triangles.get(triangle)?;
        Some([
            *self.points.get(a as usize)?,
            *self.points.get(b as usize)?,
            *self.points.get(c as usize)?,
        ])
    }

    /// The corners of a box around the part; None when it has no points.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.points
            .iter()
            .filter(|p| p.is_finite())
            .fold(None, |b, &p| {
                let (lo, hi) = b.unwrap_or((p, p));
                Some((lo.min(p), hi.max(p)))
            })
    }

    /// Keeps the triangles `keep` agrees to, with all that belongs to them.
    fn retain_triangles(&mut self, keep: &[bool]) {
        fn cut<T>(list: &mut Vec<T>, keep: &[bool]) {
            let mut i = 0;
            list.retain(|_| {
                i += 1;
                keep.get(i - 1).copied().unwrap_or(true)
            });
        }
        cut(&mut self.triangles, keep);
        cut(&mut self.polygons, keep);
        cut(&mut self.normals, keep);
        cut(&mut self.uvs, keep);
        cut(&mut self.colors, keep);
        cut(&mut self.materials, keep);
    }

    /// Joins points: `target` gives each point the one it becomes. Points
    /// that no triangle uses afterwards go away.
    fn merge_points(&mut self, target: &[u32]) {
        for v in self.triangles.iter_mut().flatten() {
            if let Some(&t) = target.get(*v as usize) {
                *v = t;
            }
        }
        self.drop_loose_points();
    }

    fn drop_loose_points(&mut self) {
        let mut used = vec![false; self.points.len()];
        for &v in self.triangles.iter().flatten() {
            if let Some(u) = used.get_mut(v as usize) {
                *u = true;
            }
        }
        let mut next = 0;
        let place: Vec<u32> = used
            .iter()
            .map(|&u| {
                next += u32::from(u);
                next.wrapping_sub(1)
            })
            .collect();
        for v in self.triangles.iter_mut().flatten() {
            if let Some(&p) = place.get(*v as usize) {
                *v = p;
            }
        }
        let filter = |i: &mut usize| {
            *i += 1;
            used.get(*i - 1).copied().unwrap_or(false)
        };
        let mut i = 0;
        self.points.retain(|_| filter(&mut i));
        let mut i = 0;
        self.skin.retain(|_| filter(&mut i));
        for morph in &mut self.morphs {
            let mut i = 0;
            morph.offsets.retain(|_| filter(&mut i));
        }
    }

    /// Joins points that are the same in every way. Files split a point at
    /// seams of UV and normals; the surface itself is whole.
    fn join_equal_points(&mut self) {
        use std::collections::HashMap;
        use std::collections::hash_map::Entry;
        let bits = |v: Vec3| (v + Vec3::ZERO).to_array().map(f32::to_bits);
        let mut first: HashMap<[u32; 3], u32> = HashMap::with_capacity(self.points.len());
        let mut target: Vec<u32> = (0..self.points.len() as u32).collect();
        let mut joined = false;
        for (i, &p) in self.points.iter().enumerate() {
            match first.entry(bits(p)) {
                Entry::Vacant(e) => {
                    e.insert(i as u32);
                }
                Entry::Occupied(e) => {
                    let j = *e.get() as usize;
                    let same = self.skin.get(i) == self.skin.get(j)
                        && self
                            .morphs
                            .iter()
                            .all(|m| m.offsets.get(i) == m.offsets.get(j));
                    if same && let Some(t) = target.get_mut(i) {
                        *t = j as u32;
                        joined = true;
                    }
                }
            }
        }
        if joined {
            self.merge_points(&target);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
