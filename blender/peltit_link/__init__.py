# SPDX-License-Identifier: Apache-2.0
"""PeltIt Link: sends models and materials to PeltIt and keeps them up to
date while they are edited. Everything stays on this computer."""

import hashlib
import time

import bpy
from bpy.app.handlers import persistent

from . import client, glb, maps
from .words import WORDS

PLACES = (("high", "High-Poly"), ("low", "Low-Poly"), ("cage", "Cage"), ("decals", "Decals"))
# After the last change, before a model goes out by itself.
QUIET = 0.3
TICK = 0.1


class Sent:
    """The objects behind one place of PeltIt."""

    def __init__(self, uids):
        self.uids = uids
        self.changed = None
        # A click must arrive, whatever PeltIt has now.
        self.asked = True
        self.mark = None
        self.cost = 0.0


link = None
sent = {}
# The text that the panel shows, and whether it is a trouble.
told = ("", False)


def say(text, bad=False):
    global told
    told = (text, bad)
    for window in bpy.context.window_manager.windows:
        for area in window.screen.areas:
            if area.type == "VIEW_3D":
                area.tag_redraw()


def objects_of(one):
    layer = bpy.context.view_layer
    return [obj for obj in layer.objects if obj.session_uid in one.uids]


REASONS = {
    "busy": "PeltIt is busy, try again",
    "not_linked": "Another project is open in PeltIt: send the model again",
    "damaged": "PeltIt could not read it",
    "disk": "PeltIt could not write the file",
    "lost": "The link was lost",
}


def hear():
    """What PeltIt has answered."""
    while not link.answers.empty():
        tag, answer = link.answers.get()
        one = sent.get(tag)
        if answer == "taken":
            if one:
                one.asked = False
            say("Sent")
            continue
        say(REASONS.get(answer, "PeltIt could not take it"), True)
        if one is None:
            continue
        one.mark = None
        if answer == "not_linked":
            del sent[tag]
        elif answer in {"busy", "lost"}:
            one.changed = time.monotonic() + 1.0


def push(place, one):
    """Sends one place. The same model does not go twice."""
    objects = objects_of(one)
    if not objects:
        del sent[place]
        return
    if any(glb.is_rigged(obj) for obj in objects) and bpy.context.mode != "OBJECT":
        # The exporter of Blender would end the editing.
        return
    start = time.monotonic()
    one.changed = None
    try:
        data = glb.build(bpy.context, objects)
    except glb.Nothing:
        say("Nothing to send: no faces", True)
        return
    except (MemoryError, RuntimeError):
        say("The model is too large or could not be exported", True)
        return
    mark = hashlib.blake2b(data).digest()
    one.cost = time.monotonic() - start
    # The export itself may have looked like a change.
    if mark == one.mark and not one.asked:
        return
    header = {
        "type": "model",
        "slot": place,
        "name": objects[0].name,
        "live": not one.asked,
        "bytes": len(data),
    }
    if link.send(place, header, [data]):
        one.mark = mark
        say("Sending…")
    else:
        one.changed = start


def tick():
    if link is None:
        return None
    hear()
    # A slow model waits longer, so Blender does not stutter all the time.
    if link.state == client.READY:
        now = time.monotonic()
        live = bpy.context.window_manager.peltit_live
        for place, one in list(sent.items()):
            due = one.changed is not None and now - one.changed >= max(QUIET, one.cost * 2)
            if due and (live or one.asked):
                push(place, one)
                break
    if tick.state != link.state:
        tick.state = link.state
        say(*told)
    return TICK


tick.state = None


@persistent
def on_change(_scene, depsgraph):
    if not sent:
        return
    for update in depsgraph.updates:
        if not (update.is_updated_geometry or update.is_updated_transform):
            continue
        if isinstance(update.id, bpy.types.Object):
            uid = update.id.original.session_uid
            for one in sent.values():
                if uid in one.uids:
                    one.changed = time.monotonic()


@persistent
def on_load(*_):
    # The objects belong to a file that was closed.
    sent.clear()
    say("")


def connect(on):
    global link
    if on and link is None:
        link = client.Client(f"Blender {bpy.app.version_string}")
        bpy.app.timers.register(tick, persistent=True)
    elif not on and link is not None:
        link.stop()
        link = None
        if bpy.app.timers.is_registered(tick):
            bpy.app.timers.unregister(tick)
        say("")


class PELTIT_OT_connect(bpy.types.Operator):
    bl_idname = "peltit.connect"
    bl_label = "Connect to PeltIt"
    bl_description = "Looks for PeltIt on this computer and comes back when the link is lost"

    def execute(self, _context):
        connect(link is None)
        return {"FINISHED"}


class PELTIT_OT_send(bpy.types.Operator):
    bl_idname = "peltit.send"
    bl_label = "Send to PeltIt"
    bl_description = "Sends the selected objects with their modifiers"

    place: bpy.props.EnumProperty(items=[(key, name, "") for key, name in PLACES])

    @classmethod
    def poll(cls, context):
        ready = link is not None and link.state == client.READY
        return ready and any(obj.type in glb.KINDS for obj in context.selected_objects)

    def execute(self, context):
        chosen = [obj for obj in context.selected_objects if obj.type in glb.KINDS]
        if context.mode != "OBJECT" and any(glb.is_rigged(obj) for obj in chosen):
            self.report({"WARNING"}, "Leave the edit mode: the model has bones or shape keys")
            return {"CANCELLED"}
        one = Sent({obj.session_uid for obj in chosen})
        sent[self.place] = one
        push(self.place, one)
        return {"FINISHED"}


class PELTIT_OT_forget(bpy.types.Operator):
    bl_idname = "peltit.forget"
    bl_label = "Stop updating"
    bl_description = "PeltIt keeps the model but gets no more changes of it"

    place: bpy.props.EnumProperty(items=[(key, name, "") for key, name in PLACES])

    def execute(self, _context):
        sent.pop(self.place, None)
        return {"FINISHED"}


class PELTIT_OT_material(bpy.types.Operator):
    bl_idname = "peltit.material"
    bl_label = "Send the material"
    bl_description = "Bakes the active material into maps and adds it to the library of PeltIt"

    @classmethod
    def poll(cls, context):
        ready = link is not None and link.state == client.READY
        return ready and context.mode == "OBJECT" and getattr(
            context.object, "active_material", None
        )

    def execute(self, context):
        material = context.object.active_material
        side = int(context.window_manager.peltit_size)
        try:
            made = maps.bake(material, side)
        except maps.Unknown:
            say("The material needs a Principled BSDF at its output", True)
            return {"CANCELLED"}
        except RuntimeError as fault:
            self.report({"ERROR"}, str(fault))
            return {"CANCELLED"}
        header = {
            "type": "material",
            "name": material.name,
            "maps": [{"channel": name, "bytes": len(data)} for name, data in made],
        }
        if link.send("material", header, [data for _, data in made]):
            say("Sending…")
        else:
            say(REASONS["lost"], True)
        return {"FINISHED"}


class PELTIT_PT_link(bpy.types.Panel):
    bl_idname = "PELTIT_PT_link"
    bl_label = "PeltIt"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "PeltIt"

    def draw(self, context):
        layout = self.layout
        state = link.state if link else client.OFF
        text, icon = {
            client.OFF: ("Off", "UNLINKED"),
            client.LOOKING: ("Looking for PeltIt…", "VIEWZOOM"),
            client.OLD: ("PeltIt and the add-on have different versions", "ERROR"),
            client.READY: ("Connected", "LINKED"),
            client.SENDING: ("Connected", "LINKED"),
        }[state]
        layout.label(text=text, icon=icon)
        if state == client.LOOKING:
            layout.label(text="Turn on the link with Blender in PeltIt")
        word = "Connect" if link is None else "Disconnect"
        layout.operator("peltit.connect", text=word, depress=link is not None)
        if link is None:
            return
        layout.separator()
        layout.label(text="Send the selected objects as")
        column = layout.column(align=True)
        for place, name in PLACES:
            row = column.row(align=True)
            row.operator("peltit.send", text=name).place = place
            if place in sent:
                row.operator("peltit.forget", text="", icon="X").place = place
        layout.prop(context.window_manager, "peltit_live")
        layout.separator()
        layout.prop(context.window_manager, "peltit_size")
        layout.operator("peltit.material", icon="MATERIAL")
        if told[0]:
            row = layout.row()
            row.alert = told[1]
            row.label(text=told[0], icon="ERROR" if told[1] else "INFO")


CLASSES = (
    PELTIT_OT_connect,
    PELTIT_OT_send,
    PELTIT_OT_forget,
    PELTIT_OT_material,
    PELTIT_PT_link,
)


def register():
    bpy.app.translations.register(__package__, WORDS)
    for one in CLASSES:
        bpy.utils.register_class(one)
    manager = bpy.types.WindowManager
    manager.peltit_live = bpy.props.BoolProperty(
        name="Update while editing",
        description="Sends the model again each time you pause after a change",
        default=True,
    )
    manager.peltit_size = bpy.props.EnumProperty(
        name="Map size",
        items=[(str(n), str(n), "") for n in (512, 1024, 2048, 4096)],
        default="1024",
    )
    bpy.app.handlers.depsgraph_update_post.append(on_change)
    bpy.app.handlers.load_post.append(on_load)


def unregister():
    connect(False)
    sent.clear()
    bpy.app.handlers.depsgraph_update_post.remove(on_change)
    bpy.app.handlers.load_post.remove(on_load)
    del bpy.types.WindowManager.peltit_live
    del bpy.types.WindowManager.peltit_size
    for one in reversed(CLASSES):
        bpy.utils.unregister_class(one)
    bpy.app.translations.unregister(__package__)
