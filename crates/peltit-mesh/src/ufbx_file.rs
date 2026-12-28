// SPDX-License-Identifier: Apache-2.0

//! FBX and OBJ through ufbx.

use glam::{DMat4, DVec3, DVec4, Mat4, Vec2, Vec3};
use std::collections::HashMap;

use crate::{Error, Format, Joint, MAX_COUNT, Morph, Note, Part, Scene, damaged};

/// Bytes ufbx may take: a crafted file must not fill the memory.
const MEMORY: usize = 16 << 30;

fn matrix(m: &ufbx::Matrix) -> DMat4 {
    DMat4::from_cols(
        DVec4::new(m.m00, m.m10, m.m20, 0.0),
        DVec4::new(m.m01, m.m11, m.m21, 0.0),
        DVec4::new(m.m02, m.m12, m.m22, 0.0),
        DVec4::new(m.m03, m.m13, m.m23, 1.0),
    )
}

fn vec3(v: ufbx::Vec3) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}

pub fn parse(bytes: &[u8], format: Format, cancelled: &dyn Fn() -> bool) -> Result<Scene, Error> {
    let progress = |_: &ufbx::Progress| {
        if cancelled() {
            ufbx::ProgressResult::Cancel
        } else {
            ufbx::ProgressResult::Continue
        }
    };
    let limit = || ufbx::AllocatorOpts {
        memory_limit: MEMORY,
        ..Default::default()
    };
    let options = ufbx::LoadOpts {
        temp_allocator: limit(),
        result_allocator: limit(),
        ignore_embedded: true,
        load_external_files: false,
        clean_skin_weights: true,
        file_format: match format {
            Format::Obj => ufbx::FileFormat::Obj,
            _ => ufbx::FileFormat::Fbx,
        },
        progress_cb: ufbx::ProgressCb::Ref(&progress),
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        // An OBJ does not say its units, so it is taken as metres.
        target_unit_meters: if format == Format::Fbx { 1.0 } else { 0.0 },
        ..Default::default()
    };
    let file = ufbx::load_memory(bytes, options).map_err(|e| match e.type_ {
        ufbx::ErrorType::Cancelled => Error::Cancelled,
        _ => damaged(e.description.to_string()),
    })?;
    let mut scene = Scene {
        materials: file
            .materials
            .as_ref()
            .iter()
            .map(|m| m.element.name.to_string())
            .collect(),
        ..Scene::default()
    };
    let mut bones = Bones::default();
    for node in file.nodes.as_ref() {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if let Some(mesh) = &node.mesh {
            let part = part(node, mesh, &mut bones, &mut scene.notes)?;
            scene.parts.push(part);
        }
    }
    bones.link_parents(&file);
    scene.joints = bones.joints;
    if file
        .anim_stacks
        .as_ref()
        .iter()
        .any(|a| a.time_end > a.time_begin)
    {
        scene.notes.push(Note::Animations);
    }
    Ok(scene)
}

/// The bones of all parts, each once.
#[derive(Default)]
struct Bones {
    by_node: HashMap<u32, u16>,
    joints: Vec<Joint>,
}

impl Bones {
    /// The number of the bone of a cluster. None when the bone is already
    /// bound in another pose or there are too many.
    fn add(&mut self, node: &ufbx::Node, inverse_bind: Mat4) -> Option<u16> {
        if let Some(&i) = self.by_node.get(&node.element.typed_id) {
            let same = self.joints[i as usize]
                .inverse_bind
                .abs_diff_eq(inverse_bind, 1e-3);
            return same.then_some(i);
        }
        let i = u16::try_from(self.joints.len()).ok()?;
        self.joints.push(Joint {
            name: node.element.name.to_string(),
            parent: None,
            world: matrix(&node.node_to_world).as_mat4(),
            inverse_bind,
        });
        self.by_node.insert(node.element.typed_id, i);
        Some(i)
    }

    fn link_parents(&mut self, file: &ufbx::Scene) {
        for node in file.nodes.as_ref() {
            let Some(&i) = self.by_node.get(&node.element.typed_id) else {
                continue;
            };
            let mut up = node.parent.as_ref();
            while let Some(parent) = up {
                if let Some(&p) = self.by_node.get(&parent.element.typed_id) {
                    self.joints[i as usize].parent = Some(p);
                    break;
                }
                up = parent.parent.as_ref();
            }
        }
    }
}

fn part(
    node: &ufbx::Node,
    mesh: &ufbx::Mesh,
    bones: &mut Bones,
    notes: &mut Vec<Note>,
) -> Result<Part, Error> {
    if mesh.num_triangles > MAX_COUNT || mesh.num_vertices > MAX_COUNT {
        return Err(damaged("too many triangles"));
    }
    if mesh.num_line_faces + mesh.num_point_faces > 0 {
        notes.push(Note::NotTriangles);
    }
    let world = matrix(&node.geometry_to_world);
    let normal_world = world.inverse().transpose();
    // A mirrored object keeps its outside only with turned triangles.
    let mirrored = world.determinant() < 0.0;
    let mut out = Part {
        name: node.element.name.to_string(),
        points: mesh
            .vertices
            .as_ref()
            .iter()
            .map(|&v| world.transform_point3(vec3(v)).as_vec3())
            .collect(),
        ..Part::default()
    };
    let mut order = Vec::new();
    // Files name materials per mesh; the scene counts them for all.
    let materials: Vec<u32> = node
        .materials
        .as_ref()
        .iter()
        .map(|m| m.element.typed_id)
        .collect();
    for (f, &face) in mesh.faces.as_ref().iter().enumerate() {
        let count = ufbx::triangulate_face_vec(&mut order, mesh, face) as usize;
        for t in order.as_chunks::<3>().0.iter().take(count) {
            let mut t = t.map(|i| i as usize);
            if mirrored {
                t.swap(1, 2);
            }
            out.triangles
                .push(t.map(|i| mesh.vertex_indices.as_ref().get(i).copied().unwrap_or(0)));
            out.polygons.push(f as u32);
            if mesh.vertex_normal.exists {
                out.normals.push(t.map(|i| {
                    normal_world
                        .transform_vector3(vec3(mesh.vertex_normal[i]))
                        .as_vec3()
                        .normalize_or_zero()
                }));
            }
            if mesh.vertex_uv.exists {
                out.uvs.push(t.map(|i| {
                    let uv = mesh.vertex_uv[i];
                    Vec2::new(uv.x as f32, 1.0 - uv.y as f32)
                }));
            }
            if mesh.vertex_color.exists {
                out.colors.push(t.map(|i| {
                    let c = mesh.vertex_color[i];
                    [c.x as f32, c.y as f32, c.z as f32, c.w as f32]
                }));
            }
            if !materials.is_empty() {
                let slot = mesh.face_material.as_ref().get(f).copied().unwrap_or(0);
                out.materials
                    .push(materials.get(slot as usize).copied().unwrap_or(0));
            }
        }
    }
    let count = out.points.len() as u32;
    if out.triangles.iter().flatten().any(|&i| i >= count) {
        return Err(damaged("a triangle points to a vertex that does not exist"));
    }
    skin(mesh, &world, &mut out, bones, notes);
    morphs(mesh, &world, &mut out);
    Ok(out)
}

fn skin(
    mesh: &ufbx::Mesh,
    world: &DMat4,
    out: &mut Part,
    bones: &mut Bones,
    notes: &mut Vec<Note>,
) {
    let Some(skin) = mesh.skin_deformers.as_ref().first() else {
        return;
    };
    let back = world.inverse();
    let mut numbers = Vec::new();
    for cluster in skin.clusters.as_ref() {
        let number = cluster.bone_node.as_ref().and_then(|bone| {
            let bind = matrix(&cluster.geometry_to_bone) * back;
            bones.add(bone, bind.as_mat4())
        });
        numbers.push(number);
    }
    if numbers.iter().any(Option::is_none) {
        notes.push(Note::SkinDropped);
        return;
    }
    let weights = skin.weights.as_ref();
    out.skin = vec![[(0, 0.0); 4]; out.points.len()];
    for (to, v) in out.skin.iter_mut().zip(skin.vertices.as_ref()) {
        let first = v.weight_begin as usize;
        let list = weights
            .get(first..first + v.num_weights as usize)
            .unwrap_or_default();
        // ufbx sorts them from the strongest.
        if list.len() > 4 && notes.last() != Some(&Note::ManyBones) {
            notes.push(Note::ManyBones);
        }
        let sum: f64 = list.iter().take(4).map(|w| w.weight).sum();
        for (slot, w) in to.iter_mut().zip(list) {
            if let Some(Some(n)) = numbers.get(w.cluster_index as usize)
                && sum > 0.0
            {
                *slot = (*n, (w.weight / sum) as f32);
            }
        }
    }
}

fn morphs(mesh: &ufbx::Mesh, world: &DMat4, out: &mut Part) {
    for deformer in mesh.blend_deformers.as_ref() {
        for channel in deformer.channels.as_ref() {
            let Some(shape) = &channel.target_shape else {
                continue;
            };
            let mut offsets = vec![Vec3::ZERO; out.points.len()];
            for (&v, &by) in shape
                .offset_vertices
                .as_ref()
                .iter()
                .zip(shape.position_offsets.as_ref())
            {
                if let Some(o) = offsets.get_mut(v as usize) {
                    *o = world.transform_vector3(vec3(by)).as_vec3();
                }
            }
            out.morphs.push(Morph {
                name: channel.element.name.to_string(),
                offsets,
            });
        }
    }
}
