# SPDX-License-Identifier: Apache-2.0
# The models of the tests: blender --background --factory-startup --python make.py -- OUT_DIR
# One model in four formats: a body with a bone and a shape key, and a
# mirrored box beside it.
import sys

import bpy

out = sys.argv[sys.argv.index("--") + 1]
bpy.ops.object.select_all(action="SELECT")
bpy.ops.object.delete()
bpy.ops.mesh.primitive_cylinder_add(vertices=12, radius=0.5, depth=2, location=(0, 0, 1))
body = bpy.context.object
body.name = "Body"
bpy.ops.object.transform_apply(location=True)
for name in ("Skin", "Cloth"):
    body.data.materials.append(bpy.data.materials.new(name))
for face in body.data.polygons:
    face.material_index = int(face.center.z > 1.5)
body.shape_key_add(name="Basis")
key = body.shape_key_add(name="Tall")
key.value = 0
for i, v in enumerate(body.data.vertices):
    if v.co.z > 1:
        key.data[i].co.z += 0.5
bpy.ops.object.armature_add(location=(0, 0, 0))
rig = bpy.context.object
rig.name = "Rig"
bpy.ops.object.mode_set(mode="EDIT")
bones = rig.data.edit_bones
bones[0].name = "Root"
tip = bones.new("Tip")
tip.head, tip.tail, tip.parent = (0, 0, 1), (0, 0, 2), bones[0]
bpy.ops.object.mode_set(mode="OBJECT")
body.parent = rig
body.modifiers.new("Rig", "ARMATURE").object = rig
for name, top in (("Root", False), ("Tip", True)):
    group = body.vertex_groups.new(name=name)
    group.add([v.index for v in body.data.vertices if (v.co.z > 1) == top], 1.0, "REPLACE")
bpy.ops.mesh.primitive_cube_add(size=1, location=(3, 0, 0.5))
box = bpy.context.object
box.name = "Box"
box.scale.x = -2
bpy.ops.export_scene.gltf(filepath=out + "/model.glb", export_animations=False)
bpy.ops.export_scene.fbx(filepath=out + "/model.fbx", bake_anim=False, add_leaf_bones=False)
bpy.ops.wm.obj_export(filepath=out + "/model.obj", export_materials=True)
bpy.ops.wm.stl_export(filepath=out + "/model.stl", global_scale=1000)
