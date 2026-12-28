// SPDX-License-Identifier: Apache-2.0

//! Writes models. Triangles go out just as they are: a normal map holds
//! only on the triangles it was baked for.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};

use crate::{Error, Format, Frame, Part, Scene};

/// What a format cannot hold of a scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    Bones,
    Shapes,
    Colors,
}

/// Formats that keep UV.
pub const WRITTEN: [&str; 2] = ["glb", "obj"];

pub fn losses(scene: &Scene, format: Format) -> Vec<Loss> {
    let any = |of: fn(&Part) -> bool| scene.parts.iter().any(of);
    let mut out = Vec::new();
    if format == Format::Obj {
        if any(|p| !p.skin.is_empty()) {
            out.push(Loss::Bones);
        }
        if any(|p| !p.morphs.is_empty()) {
            out.push(Loss::Shapes);
        }
        if any(|p| !p.colors.is_empty()) {
            out.push(Loss::Colors);
        }
    }
    out
}

/// The textures of a glTF material, as paths seen from the model. The normals
/// have green up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub base_color: Option<String>,
    /// Roughness in green, metal in blue.
    pub metal_rough: Option<String>,
    /// In red.
    pub ao: Option<String>,
    pub normal: Option<String>,
    pub emissive: Option<String>,
}

/// What a file says besides the scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// Every material of a GLB gets these.
    pub look: Option<Look>,
    /// The axes and units of an OBJ; metres and Y up unless told.
    pub frame: Option<Frame>,
    /// The file of materials an OBJ names.
    pub library: Option<String>,
}

/// Writes `scene` whole or leaves the file as it was. The extension tells
/// the format.
pub fn save(path: &Path, scene: &Scene) -> Result<(), Error> {
    save_with(path, scene, &Extra::default())
}

pub fn save_with(path: &Path, scene: &Scene, extra: &Extra) -> Result<(), Error> {
    let bytes = match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("glb") => glb_with(scene, extra.look.as_ref())?,
        Some(e) if e.eq_ignore_ascii_case("obj") => obj_with(scene, extra).into_bytes(),
        _ => return Err(Error::Format),
    };
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let done = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    done.map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        Error::Io {
            file: path.to_owned(),
            reason: e.to_string(),
        }
    })
}

/// One line, or it would end the statement.
pub fn plain(name: &str) -> String {
    name.replace(|c: char| c.is_control() || c.is_whitespace(), "_")
}

pub fn obj(scene: &Scene) -> String {
    obj_with(scene, &Extra::default())
}

fn obj_with(scene: &Scene, extra: &Extra) -> String {
    /// Gives each value a number of its own.
    fn number(list: &mut HashMap<[u32; 3], usize>, value: Vec3, write: impl FnOnce(Vec3)) -> usize {
        let next = list.len() + 1;
        // Zero and minus zero are one.
        *list
            .entry((value + Vec3::ZERO).to_array().map(f32::to_bits))
            .or_insert_with(|| {
                write(value);
                next
            })
    }
    let frame = extra.frame.filter(|f| f.unit.is_finite() && f.unit > 0.0);
    let (unit, z_up) = frame.map_or((1.0, false), |f| (f.unit, f.z_up));
    let turn = |v: Vec3| {
        if z_up { Vec3::new(v.x, -v.z, v.y) } else { v }
    };
    let mut out = String::from("# PeltIt\n");
    if let Some(library) = &extra.library {
        let _ = writeln!(out, "mtllib {library}");
    }
    let mut first = 1;
    let (mut uvs, mut normals) = (HashMap::new(), HashMap::new());
    for part in &scene.parts {
        let _ = writeln!(out, "o {}", plain(&part.name));
        for p in &part.points {
            let p = turn(*p) / unit;
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        let mut material = None;
        let mut faces = String::new();
        for (t, corners) in part.triangles.iter().enumerate() {
            if let Some(&m) = part.materials.get(t)
                && material != Some(m)
            {
                material = Some(m);
                let name = scene.materials.get(m as usize).map_or("", String::as_str);
                let _ = writeln!(faces, "usemtl {}", plain(name));
            }
            faces.push('f');
            for (k, i) in corners.iter().enumerate() {
                let uv = part.uvs.get(t).map(|uv| {
                    let uv = Vec3::new(uv[k].x, 1.0 - uv[k].y, 0.0);
                    number(&mut uvs, uv, |v| {
                        let _ = writeln!(out, "vt {} {}", v.x, v.y);
                    })
                });
                let normal = part.normals.get(t).map(|n| {
                    number(&mut normals, turn(n[k]), |v| {
                        let _ = writeln!(out, "vn {} {} {}", v.x, v.y, v.z);
                    })
                });
                let _ = write!(faces, " {}", first + *i as usize);
                let _ = match (uv, normal) {
                    (None, None) => Ok(()),
                    (Some(u), None) => write!(faces, "/{u}"),
                    (None, Some(n)) => write!(faces, "//{n}"),
                    (Some(u), Some(n)) => write!(faces, "/{u}/{n}"),
                };
            }
            faces.push('\n');
        }
        out.push_str(&faces);
        first += part.points.len();
    }
    out
}

/// The lists of a glTF being written.
#[derive(Default)]
struct Lists {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Lists {
    /// Adds a list; `kind` as glTF names it, `component` its number type.
    fn add(&mut self, bytes: &[u8], kind: &str, component: u32, count: usize) -> usize {
        self.views.push(json!({
            "buffer": 0, "byteOffset": self.bytes.len(), "byteLength": bytes.len()
        }));
        self.bytes.extend_from_slice(bytes);
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
        self.accessors.push(json!({
            "bufferView": self.views.len() - 1, "componentType": component,
            "count": count, "type": kind
        }));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, list: &[[f32; N]]) -> usize {
        let bytes: Vec<u8> = list
            .iter()
            .flatten()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let kind = match N {
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => "MAT4",
        };
        self.add(&bytes, kind, 5126, list.len())
    }

    /// Positions must tell their bounds.
    fn places(&mut self, list: &[[f32; 3]]) -> usize {
        let at = self.floats(list);
        let (low, high) = list.iter().fold((Vec3::MAX, Vec3::MIN), |(l, h), &p| {
            (l.min(p.into()), h.max(p.into()))
        });
        if let Some(a) = self.accessors.get_mut(at) {
            a["min"] = json!(low.to_array());
            a["max"] = json!(high.to_array());
        }
        at
    }
}

pub fn glb(scene: &Scene) -> Result<Vec<u8>, Error> {
    glb_with(scene, None)
}

/// A path as a link: only what every reader takes as it is.
fn link(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl Look {
    /// Adds the images to `root`; gives what each material says of them.
    fn describe(&self, root: &mut Value) -> Value {
        let mut files: Vec<&String> = Vec::new();
        for file in [
            &self.base_color,
            &self.metal_rough,
            &self.ao,
            &self.normal,
            &self.emissive,
        ]
        .into_iter()
        .flatten()
        {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        let at = |file: &Option<String>| {
            let place = files.iter().position(|f| Some(*f) == file.as_ref());
            place.map(|i| json!({ "index": i }))
        };
        let mut out = json!({ "pbrMetallicRoughness": {} });
        let base = &mut out["pbrMetallicRoughness"];
        if let Some(t) = at(&self.base_color) {
            base["baseColorTexture"] = t;
        }
        match at(&self.metal_rough) {
            Some(t) => base["metallicRoughnessTexture"] = t,
            // Metal unless said.
            None => base["metallicFactor"] = json!(0.0),
        }
        if let Some(t) = at(&self.ao) {
            out["occlusionTexture"] = t;
        }
        if let Some(t) = at(&self.normal) {
            out["normalTexture"] = t;
        }
        if let Some(t) = at(&self.emissive) {
            out["emissiveTexture"] = t;
            out["emissiveFactor"] = json!([1.0, 1.0, 1.0]);
        }
        if !files.is_empty() {
            let images: Vec<Value> = files.iter().map(|f| json!({ "uri": link(f) })).collect();
            let textures: Vec<Value> = (0..files.len()).map(|i| json!({ "source": i })).collect();
            root["images"] = json!(images);
            root["textures"] = json!(textures);
        }
        out
    }
}

fn glb_with(scene: &Scene, look: Option<&Look>) -> Result<Vec<u8>, Error> {
    let mut lists = Lists::default();
    let mut nodes: Vec<Value> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    for joint in &scene.joints {
        let parent = joint.parent.and_then(|p| scene.joints.get(usize::from(p)));
        let above = parent.map_or(Mat4::IDENTITY, |p| p.world.inverse());
        let local = above * joint.world;
        let local = if local.is_finite() {
            local
        } else {
            joint.world
        };
        nodes.push(json!({ "name": joint.name, "matrix": local.to_cols_array() }));
    }
    for i in 0..scene.joints.len() {
        let children: Vec<usize> = (0..scene.joints.len())
            .filter(|&c| scene.joints[c].parent == u16::try_from(i).ok())
            .collect();
        if !children.is_empty() {
            nodes[i]["children"] = json!(children);
        }
        if scene.joints[i].parent.is_none() {
            roots.push(i);
        }
    }
    let mut meshes = Vec::new();
    for part in &scene.parts {
        let mut mesh = json!({ "name": part.name, "primitives": primitives(part, &mut lists) });
        if !part.morphs.is_empty() {
            let names: Vec<&str> = part.morphs.iter().map(|m| m.name.as_str()).collect();
            mesh["extras"] = json!({ "targetNames": names });
            mesh["weights"] = json!(vec![0.0; names.len()]);
        }
        meshes.push(mesh);
        let mut node = json!({ "name": part.name, "mesh": meshes.len() - 1 });
        if !part.skin.is_empty() && !scene.joints.is_empty() {
            node["skin"] = json!(0);
        }
        roots.push(nodes.len());
        nodes.push(node);
    }
    let mut root = json!({
        "asset": { "version": "2.0", "generator": "PeltIt" },
        "scene": 0,
        "scenes": [{ "nodes": roots }],
        "nodes": nodes,
        "meshes": meshes,
    });
    if !scene.materials.is_empty() {
        let dressed = look.map_or_else(|| json!({}), |l| l.describe(&mut root));
        let named = |name: &String| {
            let mut one = dressed.clone();
            one["name"] = json!(name);
            one
        };
        let list: Vec<Value> = scene.materials.iter().map(named).collect();
        root["materials"] = json!(list);
    }
    if !scene.joints.is_empty() {
        let binds: Vec<[f32; 16]> = scene
            .joints
            .iter()
            .map(|j| j.inverse_bind.to_cols_array())
            .collect();
        let binds = lists.floats(&binds);
        let joints: Vec<usize> = (0..scene.joints.len()).collect();
        root["skins"] = json!([{ "joints": joints, "inverseBindMatrices": binds }]);
    }
    root["buffers"] = json!([{ "byteLength": lists.bytes.len() }]);
    root["bufferViews"] = json!(lists.views);
    root["accessors"] = json!(lists.accessors);
    let mut text = root.to_string().into_bytes();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    // The lengths in the file have 32 bits.
    let whole = 12 + 8 + text.len() + 8 + lists.bytes.len();
    let whole = u32::try_from(whole).map_err(|_| Error::TooLarge(4096))?;
    let mut out = Vec::with_capacity(whole as usize);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&whole.to_le_bytes());
    for (kind, bytes) in [(b"JSON", &text), (b"BIN\0", &lists.bytes)] {
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

/// One primitive for each material.
fn primitives(part: &Part, lists: &mut Lists) -> Vec<Value> {
    let mut groups: Vec<(Option<u32>, Vec<usize>)> = Vec::new();
    let mut place: HashMap<Option<u32>, usize> = HashMap::new();
    for t in 0..part.triangles.len() {
        let material = part.materials.get(t).copied();
        let at = *place.entry(material).or_insert_with(|| {
            groups.push((material, Vec::new()));
            groups.len() - 1
        });
        groups[at].1.push(t);
    }
    let mut out = Vec::new();
    for (material, triangles) in groups {
        // A vertex is a corner with all it carries.
        let mut names: HashMap<(u32, [u32; 9]), u32> = HashMap::new();
        let mut corners: Vec<(usize, usize)> = Vec::new();
        let mut indices: Vec<u8> = Vec::with_capacity(triangles.len() * 12);
        for &t in &triangles {
            for k in 0..3 {
                let mut key = [0u32; 9];
                if let Some(n) = part.normals.get(t) {
                    key[..3].copy_from_slice(&n[k].to_array().map(f32::to_bits));
                }
                if let Some(uv) = part.uvs.get(t) {
                    key[3..5].copy_from_slice(&uv[k].to_array().map(f32::to_bits));
                }
                if let Some(c) = part.colors.get(t) {
                    key[5..].copy_from_slice(&c[k].map(f32::to_bits));
                }
                let next = corners.len() as u32;
                let name = *names.entry((part.triangles[t][k], key)).or_insert_with(|| {
                    corners.push((t, k));
                    next
                });
                indices.extend_from_slice(&name.to_le_bytes());
            }
        }
        let point = |&(t, k): &(usize, usize)| part.triangles[t][k] as usize;
        let places: Vec<[f32; 3]> = corners
            .iter()
            .map(|c| part.points[point(c)].to_array())
            .collect();
        let mut attributes = json!({ "POSITION": lists.places(&places) });
        if !part.normals.is_empty() {
            let of = |&(t, k): &(usize, usize)| {
                // The format wants them of length one.
                let face = || {
                    let [a, b, c] = part.corners(t).unwrap_or_default();
                    (b - a).cross(c - a).try_normalize().unwrap_or(Vec3::Y)
                };
                let n = part.normals[t][k].try_normalize();
                n.unwrap_or_else(face).to_array()
            };
            let list: Vec<[f32; 3]> = corners.iter().map(of).collect();
            attributes["NORMAL"] = json!(lists.floats(&list));
        }
        if !part.uvs.is_empty() {
            let of = |&(t, k): &(usize, usize)| {
                let uv = part.uvs[t][k];
                if uv.is_finite() { uv } else { Vec2::ZERO }.to_array()
            };
            let list: Vec<[f32; 2]> = corners.iter().map(of).collect();
            attributes["TEXCOORD_0"] = json!(lists.floats(&list));
        }
        if !part.colors.is_empty() {
            let list: Vec<[f32; 4]> = corners.iter().map(|&(t, k)| part.colors[t][k]).collect();
            attributes["COLOR_0"] = json!(lists.floats(&list));
        }
        if !part.skin.is_empty() {
            let bones: Vec<[(u16, f32); 4]> = corners.iter().map(|c| part.skin[point(c)]).collect();
            // A bone without weight must be the first one.
            let joints: Vec<u8> = bones
                .iter()
                .flatten()
                .flat_map(|&(j, w)| if w > 0.0 { j } else { 0 }.to_le_bytes())
                .collect();
            attributes["JOINTS_0"] = json!(lists.add(&joints, "VEC4", 5123, bones.len()));
            let weights: Vec<[f32; 4]> = bones.iter().map(|b| b.map(|b| b.1)).collect();
            attributes["WEIGHTS_0"] = json!(lists.floats(&weights));
        }
        let mut one = json!({
            "attributes": attributes,
            "indices": lists.add(&indices, "SCALAR", 5125, indices.len() / 4),
        });
        if let Some(m) = material {
            one["material"] = json!(m);
        }
        if !part.morphs.is_empty() {
            let targets: Vec<Value> = part
                .morphs
                .iter()
                .map(|m| {
                    let of = |c| m.offsets.get(point(c)).copied().unwrap_or_default();
                    let list: Vec<[f32; 3]> = corners.iter().map(|c| of(c).to_array()).collect();
                    json!({ "POSITION": lists.places(&list) })
                })
                .collect();
            one["targets"] = json!(targets);
        }
        out.push(one);
    }
    out
}
