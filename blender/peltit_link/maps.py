# SPDX-License-Identifier: Apache-2.0
"""A material of Blender as images: each input of its shader is baked on a
plane, so whatever nodes feed it come through as they look."""

import struct
import zlib

import bpy
import numpy as np


class Unknown(Exception):
    """The material has no Principled BSDF at its output."""


def _principled(tree):
    output = tree.get_output_node("CYCLES") or tree.get_output_node("ALL")
    links = output.inputs["Surface"].links if output else ()
    shader = links[0].from_node if links else None
    while shader and shader.type == "REROUTE" and shader.inputs[0].links:
        shader = shader.inputs[0].links[0].from_node
    if not shader or shader.type != "BSDF_PRINCIPLED":
        raise Unknown
    return output, shader


def _png(pixels, channels):
    """16 bits a channel; the rows of Blender go up, those of PNG down."""
    side = pixels.shape[0]
    data = (np.clip(pixels[::-1, :, :channels], 0, 1) * 65535 + 0.5).astype(">u2")
    rows = np.zeros((side, side * channels * 2 + 1), np.uint8)
    rows[:, 1:] = np.frombuffer(data.tobytes(), np.uint8).reshape(side, -1)

    def chunk(kind, body):
        crc = zlib.crc32(kind + body)
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)

    head = struct.pack(">IIBBBBB", side, side, 16, 2 if channels == 3 else 0, 0, 0, 0)
    body = zlib.compress(rows.tobytes(), 1)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", body) + chunk(b"IEND", b"")


def _to_srgb(x):
    x = np.clip(x, 0, 1)
    return np.where(x <= 0.0031308, x * 12.92, 1.055 * np.power(x, 1 / 2.4) - 0.055)


def _feed(tree, source, target):
    """`target` gets what `source` has, a link or a value."""
    if source.links:
        tree.links.new(source.links[0].from_socket, target)
        return
    value = source.default_value
    if target.type == "RGBA" and isinstance(value, float):
        value = (value, value, value, 1)
    target.default_value = value


def bake(material, side):
    """A list of (channel, PNG)."""
    if not material.node_tree:
        raise Unknown
    _principled(material.node_tree)
    copy = material.copy()
    scene = bpy.data.scenes.new("PeltIt")
    mesh = bpy.data.meshes.new("PeltIt")
    plane = bpy.data.objects.new("PeltIt", mesh)
    image = bpy.data.images.new("PeltIt", side, side, alpha=False, float_buffer=True, is_data=True)
    try:
        corners = ((0, 0), (1, 0), (1, 1), (0, 1))
        mesh.from_pydata([(x * 2 - 1, y * 2 - 1, 0) for x, y in corners], [], [(0, 1, 2, 3)])
        layer = mesh.uv_layers.new(name="UVMap")
        layer.uv.foreach_set("vector", [c for corner in corners for c in corner])
        mesh.materials.append(copy)
        scene.collection.objects.link(plane)
        scene.render.engine = "CYCLES"
        scene.cycles.samples = 4
        scene.cycles.use_denoising = False
        scene.render.bake.margin = 0
        tree = copy.node_tree
        output, shader = _principled(tree)
        target = tree.nodes.new("ShaderNodeTexImage")
        target.image = image
        tree.nodes.active = target
        glow = tree.nodes.new("ShaderNodeEmission")
        view = scene.view_layers[0]
        view.objects.active = plane
        plane.select_set(True, view_layer=view)

        def shoot(kind):
            with bpy.context.temp_override(
                scene=scene,
                view_layer=view,
                object=plane,
                active_object=plane,
                selected_objects=[plane],
                selected_editable_objects=[plane],
            ):
                bpy.ops.object.bake(type=kind, margin=0, use_clear=True)
            pixels = np.empty(side * side * 4, np.float32)
            image.pixels.foreach_get(pixels)
            return pixels.reshape(side, side, 4)

        out = []
        # The normal goes first: it needs the shader itself.
        if shader.inputs["Normal"].links:
            out.append(("normal", _png(shoot("NORMAL"), 3)))
        tree.links.new(glow.outputs[0], output.inputs["Surface"])
        for name, channel in (
            ("Base Color", "base_color"),
            ("Metallic", "metallic"),
            ("Roughness", "roughness"),
        ):
            for link in list(glow.inputs["Color"].links):
                tree.links.remove(link)
            _feed(tree, shader.inputs[name], glow.inputs["Color"])
            pixels = shoot("EMIT")
            if channel == "base_color":
                out.append((channel, _png(_to_srgb(pixels), 3)))
            else:
                out.append((channel, _png(pixels, 1)))
        strength = shader.inputs["Emission Strength"]
        colour = shader.inputs["Emission Color"]
        dark = not colour.links and not any(colour.default_value[:3])
        if not dark and (strength.links or strength.default_value > 0):
            for link in list(glow.inputs["Color"].links):
                tree.links.remove(link)
            _feed(tree, colour, glow.inputs["Color"])
            _feed(tree, strength, glow.inputs["Strength"])
            pixels = shoot("EMIT")
            if pixels[:, :, :3].max() > 0:
                out.append(("emissive", _png(_to_srgb(pixels), 3)))
        return out
    finally:
        bpy.data.images.remove(image)
        bpy.data.objects.remove(plane)
        bpy.data.meshes.remove(mesh)
        bpy.data.scenes.remove(scene)
        bpy.data.materials.remove(copy)
