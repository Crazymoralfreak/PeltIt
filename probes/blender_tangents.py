# SPDX-License-Identifier: Apache-2.0
# Writes the corners of difficult meshes with the tangents Blender computes.
# blender --background --factory-startup --python blender_tangents.py -- OUT_DIR
import array
import sys

import bpy

out = sys.argv[sys.argv.index("--") + 1]


def write(name, obj):
    mesh = obj.data
    mesh.calc_tangents()
    data = array.array("f")
    normals = mesh.corner_normals
    uv = mesh.uv_layers.active.data
    for poly in mesh.polygons:
        assert poly.loop_total == 3
        for i in poly.loop_indices:
            loop = mesh.loops[i]
            data.extend(mesh.vertices[loop.vertex_index].co)
            data.extend(normals[i].vector)
            data.extend(uv[i].uv)
            data.extend(loop.tangent)
            data.append(loop.bitangent_sign)
    with open(f"{out}/{name}.bin", "wb") as f:
        data.tofile(f)
    print("PROBE", name, len(mesh.polygons), "triangles")


def modifier(obj, kind, **values):
    m = obj.modifiers.new(kind, kind)
    for key, value in values.items():
        setattr(m, key, value)
    bpy.ops.object.modifier_apply(modifier=m.name)


def shade(obj, smooth):
    for poly in obj.data.polygons:
        poly.use_smooth = smooth


# A head with a half of the UV mirrored onto the other.
bpy.ops.mesh.primitive_monkey_add()
o = bpy.context.object
modifier(o, "SUBSURF", levels=2)
shade(o, True)
modifier(o, "TRIANGULATE")
for d in o.data.uv_layers.active.data:
    if d.uv[0] > 0.5:
        d.uv[0] = 1.0 - d.uv[0]
write("mirrored", o)

# Hard edges: flat and smooth faces side by side.
bpy.ops.mesh.primitive_cylinder_add(vertices=64)
o = bpy.context.object
modifier(o, "BEVEL", width=0.05, segments=3)
for poly in o.data.polygons:
    poly.use_smooth = abs(poly.normal[2]) < 0.9
modifier(o, "TRIANGULATE")
write("hard", o)

# The poles of a sphere: thin triangles, and some without area in UV.
bpy.ops.mesh.primitive_uv_sphere_add(segments=128, ring_count=64)
o = bpy.context.object
shade(o, True)
modifier(o, "TRIANGULATE")
uv = o.data.uv_layers.active.data
for poly in list(o.data.polygons)[::97]:
    for i in poly.loop_indices:
        uv[i].uv = (0.5, 0.5)
write("degenerate", o)
