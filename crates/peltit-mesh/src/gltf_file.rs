// SPDX-License-Identifier: Apache-2.0

//! glTF and GLB. The numbers are read here, not by the `gltf` crate: a
//! damaged file must give an error, and quantised meshes must work.

use std::path::{Component, Path, PathBuf};

use base64::Engine;
use glam::{Mat4, Vec2, Vec3};
use gltf::accessor::{DataType, Dimensions};
use gltf::json::validation::Validate;
use gltf::mesh::Mode;
use gltf::{Accessor, Semantic};

use crate::{Error, Joint, MAX_COUNT, Morph, Note, Part, Scene, damaged, read_file};

/// Extensions a file may require: they change materials, not the shape, or
/// are handled here.
const FINE: [&str; 2] = ["KHR_mesh_quantization", "KHR_texture_transform"];

/// The checked description, and the binary part of a GLB.
pub(crate) fn open(bytes: &[u8]) -> Result<(gltf::Document, Option<Vec<u8>>), Error> {
    let bad = |e: gltf::Error| damaged(e.to_string());
    // The crate takes 12 from this length without a look at it.
    if let Some(length) = bytes
        .strip_prefix(b"glTF")
        .and_then(|b| b.get(4..8)?.try_into().ok())
        && u32::from_le_bytes(length) < 12
    {
        return Err(damaged("the header is too short"));
    }
    let gltf::Gltf { document, blob } =
        gltf::Gltf::from_slice_without_validation(bytes).map_err(bad)?;
    let mut json = document.into_json();
    json.extensions_required.retain(|e| {
        !(FINE.contains(&e.as_str())
            || e.starts_with("KHR_materials_")
            || e.starts_with("KHR_texture_")
            || e.starts_with("EXT_texture_"))
    });
    if let Some(e) = json.extensions_required.first() {
        return Err(Error::Extension(e.clone()));
    }
    // The crate looks these up before it checks that they exist.
    let lists = json.accessors.len();
    let known = json
        .meshes
        .iter()
        .flat_map(|m| &m.primitives)
        .flat_map(|p| p.attributes.values())
        .all(|a| a.value() < lists);
    if !known {
        return Err(damaged("a mesh uses a list that does not exist"));
    }
    // The crate takes a list without data for an error, but it is allowed:
    // Blender writes one for a shape key that moves nothing.
    let mut wrong = None;
    json.validate(&json, gltf::json::Path::new, &mut |path, error| {
        let path = path();
        let zeros = matches!(error, gltf::json::validation::Error::Missing)
            && path.as_str().ends_with("].bufferView");
        if !zeros {
            wrong.get_or_insert_with(|| damaged(format!("{path}: {error}")));
        }
    });
    if let Some(wrong) = wrong {
        return Err(wrong);
    }
    Ok((gltf::Document::from_json_without_validation(json), blob))
}

pub fn parse(
    bytes: &[u8],
    folder: Option<&Path>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Scene, Error> {
    let (document, blob) = open(bytes)?;
    let buffers = buffers(&document, blob, folder)?;
    let mut scene = Scene {
        materials: document
            .materials()
            .map(|m| m.name().unwrap_or_default().to_owned())
            .collect(),
        ..Scene::default()
    };
    if document.animations().len() > 0 {
        scene.notes.push(Note::Animations);
    }
    let worlds = worlds(&document)?;
    let skins = joints(&document, &buffers, &worlds, &mut scene)?;
    for (node, world) in document.nodes().zip(&worlds) {
        let (Some(mesh), Some(world)) = (node.mesh(), world) else {
            continue;
        };
        let name = node.name().or(mesh.name()).unwrap_or_default();
        // A skin places the mesh by itself; the node does not count.
        let first_joint = node.skin().map(|s| skins[s.index()]);
        let world = if first_joint.is_some() {
            Mat4::IDENTITY
        } else {
            *world
        };
        let names = shape_names(&mesh);
        let mut part = Part {
            name: name.to_owned(),
            ..Part::default()
        };
        for primitive in mesh.primitives() {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let one =
                self::primitive(&primitive, &buffers, world, first_joint, &names, &mut scene)?;
            append(&mut part, one);
        }
        part.join_equal_points();
        scene.parts.push(part);
    }
    Ok(scene)
}

/// Names of shape keys: programs agree to keep them in the extras.
fn shape_names(mesh: &gltf::Mesh<'_>) -> Vec<String> {
    let count = mesh
        .primitives()
        .map(|p| p.morph_targets().len())
        .max()
        .unwrap_or(0);
    #[derive(serde::Deserialize)]
    struct Extras {
        #[serde(rename = "targetNames")]
        names: Vec<String>,
    }
    let mut names = mesh
        .extras()
        .as_ref()
        .and_then(|e| serde_json::from_str::<Extras>(e.get()).ok())
        .map(|e| e.names)
        .unwrap_or_default();
    names.truncate(count);
    names.extend((names.len()..count).map(|i| format!("Shape {}", i + 1)));
    names
}

/// The path of a file that a model names.
pub(crate) fn beside(uri: &str, folder: Option<&Path>) -> Result<PathBuf, Error> {
    // Some Windows programs write their own slashes; they part folders on
    // every system, so the rule below is one.
    let name = decode_uri(uri).replace('\\', "/");
    let path = Path::new(&name);
    // Only files beside the model: a path of a stranger must not reach into
    // other folders or the network.
    let inside = path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        && !name.contains(':');
    match folder {
        Some(folder) if inside => Ok(folder.join(path)),
        _ => Err(damaged(format!("the file {name} is not beside it"))),
    }
}

pub(crate) fn buffers(
    document: &gltf::Document,
    mut blob: Option<Vec<u8>>,
    folder: Option<&Path>,
) -> Result<Vec<Vec<u8>>, Error> {
    let mut out = Vec::new();
    for buffer in document.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Bin => blob.take().ok_or_else(|| damaged("no binary part"))?,
            gltf::buffer::Source::Uri(uri) => match uri.strip_prefix("data:") {
                Some(rest) => {
                    let (_, text) = rest
                        .split_once(";base64,")
                        .ok_or_else(|| damaged("a buffer is not base64"))?;
                    base64::engine::general_purpose::STANDARD
                        .decode(text)
                        .map_err(|e| damaged(e.to_string()))?
                }
                None => read_file(&beside(uri, folder)?)?,
            },
        };
        if data.len() < buffer.length() {
            return Err(damaged("a buffer is cut short"));
        }
        out.push(data);
    }
    Ok(out)
}

fn decode_uri(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where each node of the shown scene stands; None for the others.
fn worlds(document: &gltf::Document) -> Result<Vec<Option<Mat4>>, Error> {
    let mut out = vec![None; document.nodes().len()];
    let mut todo: Vec<(gltf::Node<'_>, Mat4)> = Vec::new();
    match document
        .default_scene()
        .or_else(|| document.scenes().next())
    {
        Some(scene) => todo.extend(scene.nodes().map(|n| (n, Mat4::IDENTITY))),
        None => {
            // Without a scene every node that is nobody's child is a root.
            let mut child = vec![false; out.len()];
            for c in document.nodes().flat_map(|n| n.children()) {
                child[c.index()] = true;
            }
            todo.extend(
                document
                    .nodes()
                    .filter(|n| !child[n.index()])
                    .map(|n| (n, Mat4::IDENTITY)),
            );
        }
    }
    while let Some((node, parent)) = todo.pop() {
        if out[node.index()].is_some() {
            return Err(damaged("the nodes go in a circle"));
        }
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        out[node.index()] = Some(world);
        todo.extend(node.children().map(|c| (c, world)));
    }
    Ok(out)
}

/// Adds the bones of every skin; gives the place of the first of each.
fn joints(
    document: &gltf::Document,
    buffers: &[Vec<u8>],
    worlds: &[Option<Mat4>],
    scene: &mut Scene,
) -> Result<Vec<u16>, Error> {
    let mut parents = vec![None; worlds.len()];
    for node in document.nodes() {
        for child in node.children() {
            parents[child.index()] = Some(node.index());
        }
    }
    let mut firsts = Vec::new();
    for skin in document.skins() {
        let first = scene.joints.len();
        let nodes: Vec<usize> = skin.joints().map(|j| j.index()).collect();
        if first + nodes.len() > usize::from(u16::MAX) {
            return Err(damaged("too many bones"));
        }
        firsts.push(first as u16);
        let binds = match skin.inverse_bind_matrices() {
            Some(a) => numbers::<16>(&a, buffers)?,
            None => vec![Mat4::IDENTITY.to_cols_array(); nodes.len()],
        };
        if binds.len() < nodes.len() {
            return Err(damaged("bones without a pose"));
        }
        for (joint, bind) in skin.joints().zip(binds) {
            let mut up = parents[joint.index()];
            let mut parent = None;
            // Bounded, so a circle of nodes cannot hold it.
            for _ in 0..parents.len() {
                let Some(node) = up else { break };
                parent = nodes.iter().position(|&n| n == node);
                if parent.is_some() {
                    break;
                }
                up = parents[node];
            }
            scene.joints.push(Joint {
                name: joint.name().unwrap_or_default().to_owned(),
                parent: parent.map(|p| (first + p) as u16),
                world: worlds[joint.index()].unwrap_or(Mat4::IDENTITY),
                inverse_bind: Mat4::from_cols_array(&bind),
            });
        }
    }
    Ok(firsts)
}

fn primitive(
    primitive: &gltf::Primitive<'_>,
    buffers: &[Vec<u8>],
    world: Mat4,
    first_joint: Option<u16>,
    names: &[String],
    scene: &mut Scene,
) -> Result<Part, Error> {
    let mode = primitive.mode();
    if !matches!(
        mode,
        Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
    ) {
        scene.notes.push(Note::NotTriangles);
        return Ok(Part::default());
    }
    let Some(positions) = primitive.get(&Semantic::Positions) else {
        return Ok(Part::default());
    };
    let places = numbers::<3>(&positions, buffers)?;
    let count = places.len();
    let indices: Vec<u32> = match primitive.indices() {
        Some(a) => indices(&a, buffers)?,
        None => (0..count as u32).collect(),
    };
    if indices.iter().any(|&i| i as usize >= count) {
        return Err(damaged("a triangle points to a vertex that does not exist"));
    }
    let mut triangles: Vec<[u32; 3]> = match mode {
        Mode::TriangleStrip => indices
            .windows(3)
            .enumerate()
            .map(|(i, w)| {
                if i % 2 == 0 {
                    [w[0], w[1], w[2]]
                } else {
                    [w[1], w[0], w[2]]
                }
            })
            // Strips are joined by triangles without an area.
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .collect(),
        Mode::TriangleFan => indices
            .windows(2)
            .skip(1)
            .map(|w| [indices[0], w[0], w[1]])
            .collect(),
        _ => indices.as_chunks::<3>().0.to_vec(),
    };
    if world.determinant() < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    let normal_world = world.inverse().transpose();
    // One value per vertex, or an error when some are missing.
    let full = |len: usize| {
        if len < count {
            Err(damaged("vertices without all of their data"))
        } else {
            Ok(())
        }
    };
    let mut part = Part {
        points: places
            .iter()
            .map(|&p| world.transform_point3(p.into()))
            .collect(),
        polygons: (0..triangles.len() as u32).collect(),
        ..Part::default()
    };
    if let Some(a) = primitive.get(&Semantic::Normals) {
        let list = numbers::<3>(&a, buffers)?;
        full(list.len())?;
        let normal = |i: u32| {
            normal_world
                .transform_vector3(list[i as usize].into())
                .normalize_or_zero()
        };
        part.normals = triangles.iter().map(|t| t.map(normal)).collect();
    }
    if let Some(a) = primitive.get(&Semantic::TexCoords(0)) {
        let list = numbers::<2>(&a, buffers)?;
        full(list.len())?;
        part.uvs = triangles
            .iter()
            .map(|t| t.map(|i| Vec2::from(list[i as usize])))
            .collect();
    }
    if let Some(a) = primitive.get(&Semantic::Colors(0)) {
        let list: Vec<[f32; 4]> = if a.dimensions() == Dimensions::Vec3 {
            let list = numbers::<3>(&a, buffers)?;
            list.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect()
        } else {
            numbers::<4>(&a, buffers)?
        };
        full(list.len())?;
        part.colors = triangles
            .iter()
            .map(|t| t.map(|i| list[i as usize]))
            .collect();
    }
    if let Some(m) = primitive.material().index() {
        part.materials = vec![m as u32; triangles.len()];
    }
    if let (Some(first), Some(j), Some(w)) = (
        first_joint,
        primitive.get(&Semantic::Joints(0)),
        primitive.get(&Semantic::Weights(0)),
    ) {
        if primitive.get(&Semantic::Joints(1)).is_some() {
            scene.notes.push(Note::ManyBones);
        }
        let (j, w) = (numbers::<4>(&j, buffers)?, numbers::<4>(&w, buffers)?);
        full(j.len().min(w.len()))?;
        for (j, w) in j.iter().zip(&w).take(count) {
            let sum: f32 = w.iter().sum();
            let mut bones = [(0, 0.0); 4];
            for k in 0..4 {
                if w[k] > 0.0 && sum.is_finite() {
                    let bone = usize::from(first) + j[k].max(0.0) as usize;
                    if bone >= scene.joints.len() {
                        return Err(damaged("a vertex follows a bone that does not exist"));
                    }
                    bones[k] = (bone as u16, w[k] / sum);
                }
            }
            part.skin.push(bones);
        }
    }
    for (target, name) in primitive.morph_targets().zip(names) {
        let mut offsets = vec![Vec3::ZERO; count];
        if let Some(a) = target.positions() {
            let list = numbers::<3>(&a, buffers)?;
            full(list.len())?;
            for (o, &by) in offsets.iter_mut().zip(&list) {
                *o = world.transform_vector3(by.into());
            }
        }
        part.morphs.push(Morph {
            name: name.clone(),
            offsets,
        });
    }
    part.triangles = triangles;
    Ok(part)
}

/// Adds `more` to `part`. What only one of them has is filled in.
fn append(part: &mut Part, mut more: Part) {
    if more.triangles.is_empty() {
        return;
    }
    if part.triangles.is_empty() {
        more.name = std::mem::take(&mut part.name);
        *part = more;
        return;
    }
    fn join<T: Clone>(a: &mut Vec<T>, a_len: usize, b: Vec<T>, b_len: usize, empty: T) {
        if a.is_empty() && b.is_empty() {
            return;
        }
        a.resize(a_len, empty.clone());
        a.extend(b);
        a.resize(a_len + b_len, empty);
    }
    let (points, triangles) = (part.points.len(), part.triangles.len());
    let (new_points, new_triangles) = (more.points.len(), more.triangles.len());
    // A zero normal reads as "none" to the check, which offers to mend it.
    let (n, m) = (triangles, new_triangles);
    join(&mut part.normals, n, more.normals, m, [Vec3::ZERO; 3]);
    join(&mut part.uvs, n, more.uvs, m, [Vec2::ZERO; 3]);
    join(&mut part.colors, n, more.colors, m, [[1.0; 4]; 3]);
    join(&mut part.materials, n, more.materials, m, 0);
    join(&mut part.skin, points, more.skin, new_points, [(0, 0.0); 4]);
    for (i, morph) in more.morphs.into_iter().enumerate() {
        if part.morphs.len() <= i {
            part.morphs.push(Morph {
                name: morph.name,
                offsets: vec![Vec3::ZERO; points],
            });
        }
        part.morphs[i].offsets.extend(morph.offsets);
    }
    for morph in &mut part.morphs {
        morph.offsets.resize(points + new_points, Vec3::ZERO);
    }
    let shift = points as u32;
    part.points.extend(more.points);
    part.triangles
        .extend(more.triangles.iter().map(|t| t.map(|i| i + shift)));
    let polygons = triangles as u32;
    part.polygons
        .extend(more.polygons.iter().map(|p| p + polygons));
}

fn indices(accessor: &Accessor<'_>, buffers: &[Vec<u8>]) -> Result<Vec<u32>, Error> {
    if accessor.dimensions() != Dimensions::Scalar || accessor.sparse().is_some() {
        return Err(damaged("the indices are not plain numbers"));
    }
    let mut out = Vec::new();
    raw(accessor, buffers, |bytes| {
        out.push(match accessor.data_type() {
            DataType::U8 => u32::from(bytes[0]),
            DataType::U16 => u32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
            DataType::U32 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            _ => u32::MAX,
        });
    })?;
    Ok(out)
}

/// The elements of an accessor as numbers, `N` in each.
fn numbers<const N: usize>(
    accessor: &Accessor<'_>,
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; N]>, Error> {
    if accessor.dimensions().multiplicity() != N {
        return Err(damaged("a list of numbers has a wrong shape"));
    }
    let kind = accessor.data_type();
    let whole = accessor.normalized();
    let element = |bytes: &[u8]| -> [f32; N] {
        let size = kind.size();
        std::array::from_fn(|i| number(&bytes[i * size..], kind, whole))
    };
    let mut out = Vec::new();
    if accessor.view().is_some() {
        raw(accessor, buffers, |bytes| out.push(element(bytes)))?;
    } else {
        if accessor.count() > MAX_COUNT {
            return Err(damaged("too many vertices"));
        }
        // A sparse list may be all zeros before its changes, so its length
        // is not backed by data: it must not be believed blindly.
        let backed: usize = buffers.iter().map(Vec::len).sum();
        if accessor.count() > backed.max(1024) {
            return Err(damaged("a list is longer than the file"));
        }
        out.resize(accessor.count(), [0.0; N]);
    }
    if let Some(sparse) = accessor.sparse() {
        let (places, values) = (sparse.indices(), sparse.values());
        let (width, size) = (places.index_type().size(), kind.size() * N);
        let places = slice(
            &places.view(),
            buffers,
            places.offset(),
            sparse.count(),
            width,
            width,
        )?;
        let values = slice(
            &values.view(),
            buffers,
            values.offset(),
            sparse.count(),
            size,
            size,
        )?;
        for (place, value) in places.chunks_exact(width).zip(values.chunks_exact(size)) {
            let at = place
                .iter()
                .rev()
                .fold(0usize, |n, &b| (n << 8) | usize::from(b));
            *out.get_mut(at)
                .ok_or_else(|| damaged("a change lies outside its list"))? = element(value);
        }
    }
    Ok(out)
}

fn number(b: &[u8], kind: DataType, whole: bool) -> f32 {
    let (value, max) = match kind {
        DataType::I8 => (f32::from(b[0] as i8), 127.0),
        DataType::U8 => (f32::from(b[0]), 255.0),
        DataType::I16 => (f32::from(i16::from_le_bytes([b[0], b[1]])), 32767.0),
        DataType::U16 => (f32::from(u16::from_le_bytes([b[0], b[1]])), 65535.0),
        DataType::U32 => (
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            u32::MAX as f32,
        ),
        DataType::F32 => return f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    };
    if whole {
        (value / max).max(-1.0)
    } else {
        value
    }
}

/// Calls `each` with the bytes of every element.
fn raw(
    accessor: &Accessor<'_>,
    buffers: &[Vec<u8>],
    mut each: impl FnMut(&[u8]),
) -> Result<(), Error> {
    let Some(view) = accessor.view() else {
        return Err(damaged("a list without data"));
    };
    let size = accessor.size();
    let stride = view.stride().unwrap_or(size);
    let count = accessor.count();
    if count == 0 {
        return Ok(());
    }
    if stride < size || count > MAX_COUNT {
        return Err(damaged("a list of numbers has a wrong size"));
    }
    let bytes = slice(&view, buffers, accessor.offset(), count, size, stride)?;
    for i in 0..count {
        each(&bytes[i * stride..i * stride + size]);
    }
    Ok(())
}

/// `count` elements of a view; an error when they lie outside of it.
pub(crate) fn slice<'a>(
    view: &gltf::buffer::View<'_>,
    buffers: &'a [Vec<u8>],
    offset: usize,
    count: usize,
    size: usize,
    stride: usize,
) -> Result<&'a [u8], Error> {
    let outside = || damaged("a list lies outside its buffer");
    if count == 0 {
        return Ok(&[]);
    }
    let length = (count - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(size))
        .ok_or_else(outside)?;
    let end = offset.checked_add(length).ok_or_else(outside)?;
    if end > view.length() {
        return Err(outside());
    }
    let start = view.offset().checked_add(offset).ok_or_else(outside)?;
    buffers
        .get(view.buffer().index())
        .and_then(|b| b.get(start..start.checked_add(length)?))
        .ok_or_else(outside)
}
