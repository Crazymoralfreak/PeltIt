# SPDX-License-Identifier: Apache-2.0
"""Models as binary glTF, in Blender's present state.

What has bones or shape keys goes through the exporter of Blender, which
knows them. The rest is written here: many times faster, also in the middle
of editing, and with the corners always in the same order. PeltIt ties seams
and strokes to that order.
"""

import json
import os
import struct
import tempfile

import bpy
import numpy as np

KINDS = {"MESH", "CURVE", "SURFACE", "FONT", "META"}
# Blender has Z up and glTF Y.
TURN = np.array(((1, 0, 0), (0, 0, 1), (0, -1, 0)), np.float64)


class Nothing(Exception):
    """No surface to send."""


def is_rigged(obj):
    keys = getattr(obj.data, "shape_keys", None)
    return obj.type == "MESH" and (keys is not None or obj.find_armature() is not None)


def _read(items, name, count, kind=np.float32):
    out = np.empty(count, kind)
    items.foreach_get(name, out)
    return out


def _corners(obj, depsgraph):
    """Places, normals, UV, colours and materials of all triangles."""
    seen = obj.evaluated_get(depsgraph)
    mesh = seen.to_mesh()
    if mesh is None:
        return None
    try:
        mesh.calc_loop_triangles()
        count = len(mesh.loop_triangles)
        if not count:
            return None
        triangles = mesh.loop_triangles
        points = _read(triangles, "vertices", count * 3, np.int32)
        loops = _read(triangles, "loops", count * 3, np.int32)
        slots = _read(triangles, "material_index", count, np.int32)
        turn = np.array(obj.matrix_world, np.float64)
        move = TURN @ turn[:3, 3]
        turn = TURN @ turn[:3, :3]
        det = np.linalg.det(turn)
        places = _read(mesh.vertices, "co", len(mesh.vertices) * 3).reshape(-1, 3)
        places = (places @ turn.T + move).astype(np.float32)
        out = {"POSITION": places[points]}
        normals = _read(mesh.corner_normals, "vector", len(mesh.loops) * 3).reshape(-1, 3)
        if abs(det) > 1e-30:
            normals = normals @ np.linalg.inv(turn)
        length = np.linalg.norm(normals, axis=1, keepdims=True)
        normals = np.where(length > 0, normals / np.maximum(length, 1e-30), (0, 1, 0))
        out["NORMAL"] = normals.astype(np.float32)[loops]
        layers = mesh.uv_layers
        layer = next((one for one in layers if one.active_render), layers.active)
        if layer:
            uv = _read(layer.uv, "vector", len(mesh.loops) * 2).reshape(-1, 2)
            uv[:, 1] = 1 - uv[:, 1]
            out["TEXCOORD_0"] = uv[loops]
        colours = mesh.color_attributes.active_color
        if colours and len(colours.data):
            data = _read(colours.data, "color", len(colours.data) * 4).reshape(-1, 4)
            out["COLOR_0"] = data[points if colours.domain == "POINT" else loops]
        if det < 0:
            order = np.arange(count * 3).reshape(-1, 3)[:, (0, 2, 1)].ravel()
            out = {name: data[order] for name, data in out.items()}
        names = [slot.material.name if slot.material else "" for slot in obj.material_slots]
        return out, slots, names
    finally:
        seen.to_mesh_clear()


def _write(objects, depsgraph):
    nodes, meshes, accessors, views, blobs, materials = [], [], [], [], [], []
    size = 0
    for obj in objects:
        found = _corners(obj, depsgraph)
        if found is None:
            continue
        corners, slots, names = found
        primitives = []
        for slot in np.unique(slots):
            of = np.repeat(slots == slot, 3)
            primitive = {"attributes": {}, "mode": 4}
            for name, data in corners.items():
                data = data if of.all() else data[of]
                accessor = {
                    "bufferView": len(views),
                    "componentType": 5126,
                    "count": len(data),
                    "type": f"VEC{data.shape[1]}",
                }
                if name == "POSITION":
                    if not np.isfinite(data).all():
                        data = np.nan_to_num(data, posinf=0, neginf=0)
                    accessor["min"] = data.min(axis=0).tolist()
                    accessor["max"] = data.max(axis=0).tolist()
                blob = data.astype("<f4", copy=False).tobytes()
                views.append({"buffer": 0, "byteOffset": size, "byteLength": len(blob)})
                primitive["attributes"][name] = len(accessors)
                accessors.append(accessor)
                blobs.append(blob)
                size += len(blob)
            name = names[slot] if 0 <= slot < len(names) else ""
            if name:
                if name not in materials:
                    materials.append(name)
                primitive["material"] = materials.index(name)
            primitives.append(primitive)
        nodes.append({"name": obj.name, "mesh": len(meshes)})
        meshes.append({"name": obj.data.name, "primitives": primitives})
    if not nodes:
        raise Nothing
    document = {
        "asset": {"version": "2.0", "generator": "PeltIt Link"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": size}],
    }
    if materials:
        document["materials"] = [{"name": name} for name in materials]
    text = json.dumps(document, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    whole = 12 + 8 + len(text) + 8 + size
    if whole >= 1 << 31:
        raise MemoryError
    head = struct.pack("<4sII", b"glTF", 2, whole) + struct.pack("<I4s", len(text), b"JSON")
    return b"".join([head, text, struct.pack("<I4s", size, b"BIN\0"), *blobs])


def _export(context, objects):
    """With bones and shape keys, by the exporter of Blender."""
    layer = context.view_layer
    chosen = [obj for obj in layer.objects if obj.select_get()]
    active = layer.objects.active
    with tempfile.TemporaryDirectory(prefix="peltit-") as folder:
        file = os.path.join(folder, "model.glb")
        try:
            for obj in chosen:
                obj.select_set(False)
            for obj in objects:
                obj.select_set(True)
                rig = obj.find_armature()
                if rig and rig.name in layer.objects:
                    rig.select_set(True)
            bpy.ops.export_scene.gltf(
                filepath=file,
                export_format="GLB",
                use_selection=True,
                export_animations=False,
                export_image_format="NONE",
                export_yup=True,
            )
        finally:
            for obj in layer.objects:
                obj.select_set(obj in chosen)
            layer.objects.active = active
        with open(file, "rb") as made:
            return made.read()


def build(context, objects):
    if any(is_rigged(obj) for obj in objects):
        return _export(context, objects)
    return _write(objects, context.evaluated_depsgraph_get())
