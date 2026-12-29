# SPDX-License-Identifier: Apache-2.0
"""Brings the assets that PeltIt wrote beside this file into Unreal Engine 5.

In the editor: Tools > Execute Python Script, and choose this file. The
plugin "Python Editor Script Plugin" must be on. Running it again updates
what is there.
"""

import glob
import json
import os

import unreal

# Where the assets go in the project.
DESTINATION = os.environ.get("PELTIT_DESTINATION", "/Game/PeltIt")

HERE = os.path.dirname(os.path.abspath(__file__))
LIBRARY = unreal.EditorAssetLibrary
EDITING = unreal.MaterialEditingLibrary


def split(path):
    """The folder in the project and the name of an asset for a file."""
    folder, file = os.path.split(path)
    name = os.path.splitext(file)[0].replace(".", "_")
    return (DESTINATION + "/" + folder).rstrip("/"), name


def bring(path, options=None, called=None):
    folder, name = split(path)
    name = called or name
    task = unreal.AssetImportTask()
    task.filename = os.path.join(HERE, *path.split("/"))
    task.destination_path = folder
    task.destination_name = name
    task.automated = True
    task.replace_existing = True
    task.save = False
    if options is not None:
        task.options = options
    unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
    return [p.split(".")[0] for p in task.imported_object_paths]


def bring_texture(told, udim):
    bring(told["file"])
    folder, name = split(told["file"])
    texture = unreal.load_asset(folder + "/" + name)
    if texture is None and udim:
        # The number of the tile is cut from the name.
        texture = unreal.load_asset(folder + "/" + name.rsplit("_", 1)[0])
    if texture is None:
        unreal.log_error("PeltIt: %s was not imported" % told["file"])
        return None
    kinds = unreal.TextureCompressionSettings
    texture.set_editor_property("srgb", told["srgb"])
    if told["normal"]:
        texture.set_editor_property("compression_settings", kinds.TC_NORMALMAP)
        # PeltIt has already turned the green channel.
        texture.set_editor_property("flip_green_channel", not data_flip)
    elif not told["srgb"] and told["holds"][0]["at"] != "rgb":
        texture.set_editor_property("compression_settings", kinds.TC_MASKS)
    LIBRARY.save_loaded_asset(texture)
    return texture


def sampler(texture, told):
    kinds = unreal.MaterialSamplerType
    virtual = texture.get_editor_property("virtual_texture_streaming")
    if told["normal"]:
        kind = "NORMAL"
    elif told["srgb"]:
        kind = "COLOR"
    elif told["holds"][0]["at"] != "rgb":
        kind = "MASKS"
    else:
        kind = "LINEAR_COLOR"
    return getattr(kinds, "SAMPLERTYPE_" + ("VIRTUAL_" if virtual else "") + kind)


def make_material(path, textures):
    folder, name = split(path + ".x")
    whole = folder + "/" + name
    if LIBRARY.does_asset_exist(whole):
        material = unreal.load_asset(whole)
        EDITING.delete_all_material_expressions(material)
    else:
        tools = unreal.AssetToolsHelpers.get_asset_tools()
        material = tools.create_asset(
            name, folder, unreal.Material, unreal.MaterialFactoryNew()
        )
    to = unreal.MaterialProperty
    places = {
        "base_color": to.MP_BASE_COLOR,
        "metallic": to.MP_METALLIC,
        "roughness": to.MP_ROUGHNESS,
        "normal": to.MP_NORMAL,
        "ao": to.MP_AMBIENT_OCCLUSION,
        "emissive": to.MP_EMISSIVE_COLOR,
    }
    row = 0
    for told, texture in textures:
        used = [h for h in told["holds"] if h["channel"] in places]
        if texture is None or not used:
            continue
        sample = EDITING.create_material_expression(
            material, unreal.MaterialExpressionTextureSample, -600, row
        )
        sample.set_editor_property("texture", texture)
        sample.set_editor_property("sampler_type", sampler(texture, told))
        for i, held in enumerate(used):
            pin = {"rgb": "RGB"}.get(held["at"], held["at"].upper())
            source = sample
            if held["invert"]:
                source = EDITING.create_material_expression(
                    material, unreal.MaterialExpressionOneMinus, -300, row + i * 60
                )
                EDITING.connect_material_expressions(sample, pin, source, "")
                pin = ""
            if not EDITING.connect_material_property(
                source, pin, places[held["channel"]]
            ):
                unreal.log_error("PeltIt: %s has no place" % held["channel"])
        row += 300
    EDITING.recompile_material(material)
    LIBRARY.save_loaded_asset(material)
    return material


def mesh_options(levels):
    """One mesh beside the others, without materials nobody asked for."""
    if not hasattr(unreal, "InterchangeGenericAssetsPipeline"):
        return None
    pipeline = unreal.InterchangeGenericAssetsPipeline()

    def put(holder, name, value):
        # The names differ between versions; without one the usual way is kept.
        try:
            holder.set_editor_property(name, value)
        except Exception as reason:
            unreal.log("PeltIt: %s is not set: %s" % (name, reason))

    put(pipeline, "asset_type_sub_folders", False)
    put(pipeline, "scene_name_sub_folder", False)
    put(pipeline.material_pipeline, "import_materials", False)
    # The relief was baked with the normals of the file, and with tangents that
    # both programs make from them in the same way.
    common = pipeline.common_meshes_properties
    put(common, "recompute_normals", False)
    put(common, "recompute_tangents", True)
    meshes = pipeline.mesh_pipeline
    if hasattr(unreal, "InterchangeCombineStaticMeshesBehavior"):
        every = unreal.InterchangeCombineStaticMeshesBehavior.ALL
        put(meshes, "combine_static_meshes_behavior", every)
    else:
        put(meshes, "combine_static_meshes", True)
    if levels > 1:
        # Nanite would take the place of the levels that were made.
        put(meshes, "build_nanite", False)
    options = unreal.InterchangePipelineStackOverride()
    options.add_pipeline(pipeline)
    return options


def clear_levels(mesh):
    """Takes away what the last run has joined, with its materials."""
    tool = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem)
    if tool is None or tool.get_lod_count(mesh) < 2:
        return
    used = 1 + max(
        tool.get_lod_material_slot(mesh, 0, i)
        for i in range(mesh.get_num_sections(0))
    )
    tool.remove_lods(mesh)
    slots = mesh.get_editor_property("static_materials")
    mesh.set_editor_property("static_materials", slots[:used])


def bring_mesh(path, levels):
    folder, name = split(path)
    if levels > 1 and name.endswith("_LOD0"):
        # The other levels go into this one.
        name = name[: -len("_LOD0")]
    whole = folder + "/" + name
    if LIBRARY.does_asset_exist(whole):
        old = unreal.load_asset(whole)
        if isinstance(old, unreal.StaticMesh):
            clear_levels(old)
    found = bring(path, mesh_options(levels), name)
    for kind in (unreal.StaticMesh, unreal.SkeletalMesh):
        for asset in [folder + "/" + name] + found:
            mesh = unreal.load_asset(asset)
            if isinstance(mesh, kind):
                return mesh
    unreal.log_error("PeltIt: %s was not imported" % path)
    return None


def dress(mesh, material):
    if isinstance(mesh, unreal.StaticMesh):
        for i in range(len(mesh.get_editor_property("static_materials"))):
            mesh.set_material(i, material)
    elif isinstance(mesh, unreal.SkeletalMesh):
        slots = mesh.get_editor_property("materials")
        for slot in slots:
            slot.set_editor_property("material_interface", material)
        mesh.set_editor_property("materials", slots)


def bring_all(data):
    textures = [(t, bring_texture(t, data["udim"])) for t in data["textures"]]
    materials = [
        make_material(path, [p for p in textures if p[0]["set"] == i])
        for i, path in enumerate(data["materials"])
    ]
    levels = len(data["meshes"])
    meshes = [bring_mesh(path, levels) for path in data["meshes"]]
    for i, mesh in enumerate(meshes):
        if mesh is not None and materials:
            dress(mesh, materials[min(i, len(materials) - 1)])
    first = meshes[0] if meshes else None
    if isinstance(first, unreal.StaticMesh):
        tool = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem)
        if tool is None and len(meshes) > 1:
            unreal.log_warning("PeltIt: LODs are joined only in the open editor")
            LIBRARY.save_loaded_asset(first)
            return
        for i, mesh in enumerate(meshes[1:], 1):
            if isinstance(mesh, unreal.StaticMesh):
                # Slots are shared only where the material is.
                tool.set_lod_from_static_mesh(first, i, mesh, 0, len(materials) < 2)
        # They are inside of the first one now.
        for mesh in meshes[1:]:
            if isinstance(mesh, unreal.StaticMesh):
                LIBRARY.delete_loaded_asset(mesh)
        meshes = [first]
        nanite = first.get_editor_property("nanite_settings")
        if nanite.enabled and not nanite.explicit_tangents:
            # The relief was baked with the tangents of the mesh.
            nanite.explicit_tangents = True
            first.set_editor_property("nanite_settings", nanite)
    for mesh in meshes:
        if mesh is not None:
            LIBRARY.save_loaded_asset(mesh)
    unreal.log("PeltIt: %s is in %s" % (data["name"], DESTINATION))


for told_file in sorted(glob.glob(os.path.join(glob.escape(HERE), "*.peltit.json"))):
    with open(told_file, encoding="utf-8") as opened:
        told_data = json.load(opened)
    data_flip = told_data["flip_y"]
    bring_all(told_data)
