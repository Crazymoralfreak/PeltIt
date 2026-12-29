# SPDX-License-Identifier: Apache-2.0
"""Plays a user of the installed add-on, for the test `a_real_blender_is_linked`
of the window. Not a part of the add-on.

    blender --background --factory-startup --python check.py -- <folder>

Says how far it is in <folder>/log.txt and waits there for files of the test.
"""

import os
import sys
import time

import bpy

FOLDER = sys.argv[sys.argv.index("--") + 1]
NAME = "bl_ext.user_default.peltit_link"


def log(text):
    with open(os.path.join(FOLDER, "log.txt"), "a", encoding="utf-8") as file:
        file.write(text + "\n")


def until(done, what):
    # Without a window Blender runs no timers.
    end = time.monotonic() + 60
    while not done():
        if time.monotonic() > end:
            log(f"FAILED {what}: {addon.link.state} {addon.told}")
            sys.exit(1)
        addon.tick()
        time.sleep(0.02)


def answered(what):
    until(lambda: addon.link.state == "READY" and addon.told[0] != "Sending…", what)
    log(f"{what}: {addon.told[0]}")


def edit(factor):
    """What a user does in the edit mode, which stays on."""
    import bmesh

    mesh = bpy.context.object.data
    work = bmesh.from_edit_mesh(mesh)
    for vert in work.verts:
        vert.co.x *= factor
    bmesh.update_edit_mesh(mesh)
    bpy.context.view_layer.update()


def update(what):
    start = time.monotonic()
    addon.told = ("", False)
    until(lambda: addon.told[0] == "Sent", what)
    log(f"{what}: {time.monotonic() - start:.2f} s")


bpy.ops.preferences.addon_enable(module=NAME)
addon = sys.modules[NAME]
bpy.ops.peltit.connect()
until(lambda: addon.link.state == "READY", "connect")
log("connected")

bpy.ops.object.select_all(action="SELECT")
bpy.ops.object.delete()
bpy.ops.mesh.primitive_uv_sphere_add(segments=256, ring_count=128, radius=1.02)
bpy.ops.peltit.send(place="high")
answered("high")
bpy.ops.mesh.primitive_uv_sphere_add(segments=24, ring_count=12)
bpy.ops.peltit.send(place="low")
answered("low")

material = bpy.data.materials.new("Red paint")
material.use_nodes = True
shader = next(n for n in material.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
shader.inputs["Base Color"].default_value = (0.8, 0.1, 0.1, 1)
bpy.context.object.data.materials.append(material)
bpy.context.window_manager.peltit_size = "512"
bpy.ops.peltit.material()
answered("material")

log("wait bake")
until(lambda: os.path.exists(os.path.join(FOLDER, "edit")), "edit")
bpy.ops.object.mode_set(mode="EDIT")
edit(1.5)
update("update")

log("wait again")
until(lambda: addon.link.state == "LOOKING", "loss")
log("lost")
# A change while nobody listens is not forgotten.
edit(0.5)
until(lambda: addon.link.state == "READY", "return")
update("return")
bpy.ops.peltit.connect()
bpy.ops.preferences.addon_disable(module=NAME)
log("done")
