"""Makes a test VRM out of a Unity avatar's FBX, without Unity: for trying many avatars on the converter.

    blender -b --factory-startup --python-exit-code 1 --python fbx_to_vrm.py -- <avatar.fbx> <out.vrm>

Which bone is which comes from the .fbx.meta next to the file, where Unity keeps the Humanoid setup. Every material gets a
made-up picture of 2048 pixels, so the look is wrong on purpose: this tests shapes, bones, limits and the texture layout.
Only reads the project. Not a replacement for UniVRM: spring bones and real pictures are missing.
"""
import colorsys
import json
import os
import re
import struct
import sys

import bpy
import numpy as np

src, out = sys.argv[sys.argv.index("--") + 1:][:2]
FINGER = {"Thumb": ("Metacarpal", "Proximal", "Distal")}


def vrm_name(h):
    """Unity's name for a human bone -> the VRM 1.0 name."""
    m = re.match(r"(Left|Right) (Thumb|Index|Middle|Ring|Little) (Proximal|Intermediate|Distal)$", h)
    if m:
        k = ("Proximal", "Intermediate", "Distal").index(m[3])
        return m[1].lower() + m[2] + FINGER.get(m[2], ("Proximal", "Intermediate", "Distal"))[k]
    return h[0].lower() + h[1:].replace(" ", "")


def human(meta):
    t = open(meta, encoding="utf8", errors="replace").read()
    t = t[t.index("humanDescription:"):]
    t = t[:t.index("skeleton:")]
    return {vrm_name(h.strip()): b.strip().strip("'\"") for b, h in re.findall(r"- boneName: (.*)\n\s*humanName: (.*)\n", t)}


def picture(name, k):
    n = 2048
    y, x = np.mgrid[0:n, 0:n]
    r, g, b = colorsys.hsv_to_rgb((k * 0.381) % 1, 0.55, 0.8)
    a = np.ones((n, n, 4), np.float32)
    a[..., :3] = np.array([r, g, b]) * np.where((x // 128 + y // 128) % 2, 1.0, 0.8)[..., None]
    im = bpy.data.images.new(name, n, n, alpha=False)
    im.pixels.foreach_set(a.ravel())
    im.pack()
    return im


bpy.ops.wm.read_factory_settings(use_empty=True)
try:
    bpy.ops.wm.fbx_import(filepath=src)
except (AttributeError, RuntimeError) as e:
    print("new importer:", e)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.preferences.addon_enable(module="io_scene_fbx")
    bpy.ops.import_scene.fbx(filepath=src)
bones = human(src + ".meta")
rigs = [o for o in bpy.data.objects if o.type == "ARMATURE"]
rig = max(rigs, key=lambda o: sum(b in o.data.bones for b in bones.values()))
gone = sorted(k for k, b in bones.items() if b not in rig.data.bones)
if gone:
    print("bones in the setup but not in the file:", gone)
keep = [o for o in bpy.data.objects if o.type == "MESH" and any(m.type == "ARMATURE" and m.object == rig for m in o.modifiers)]
for o in list(bpy.data.objects):
    if o not in keep and o != rig:
        bpy.data.objects.remove(o, do_unlink=True)
for o in [rig] + keep:
    o.hide_viewport = o.hide_render = False
    o.hide_set(False)
    o.animation_data_clear()
    if o.type == "MESH":
        o.data = o.data.copy()
        if o.data.shape_keys:
            for s in o.data.shape_keys.key_blocks:
                s.value = 0.0
        if o.parent != rig:
            w = o.matrix_world.copy()
            o.parent = rig
            o.matrix_world = w
for p in rig.pose.bones:
    p.matrix_basis.identity()
bpy.ops.object.select_all(action="DESELECT")
for o in [rig] + keep:
    o.select_set(True)
bpy.context.view_layer.objects.active = rig
bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
for k, m in enumerate(bpy.data.materials):
    m.use_nodes = True
    t = m.node_tree
    t.nodes.clear()
    b, o, i = t.nodes.new("ShaderNodeBsdfPrincipled"), t.nodes.new("ShaderNodeOutputMaterial"), t.nodes.new("ShaderNodeTexImage")
    i.image = picture(f"made_up_{k}", k)
    t.links.new(b.outputs[0], o.inputs[0])
    t.links.new(i.outputs[0], b.inputs["Base Color"])
tmp = out + ".glb"
bpy.ops.export_scene.gltf(filepath=tmp, export_format="GLB", use_selection=True, export_yup=True, export_skins=True, export_def_bones=False, export_morph=True,
                          export_morph_normal=False, export_animations=False, export_rest_position_armature=True, export_all_influences=False)
raw = open(tmp, "rb").read()
n = struct.unpack_from("<I", raw, 12)[0]
js, rest = json.loads(raw[20:20 + n]), raw[20 + n:]
at = {}
for i in [i for k in js.get("skins", []) for i in k["joints"]] + list(range(len(js["nodes"]))):  # a bone before a mesh of the same name
    at.setdefault(js["nodes"][i].get("name"), i)
for b in bones.values():  # Unity calls the second thing named Head "Head 1"
    if b not in at and re.sub(r" \d+$", "", b) in at:
        at[b] = at[re.sub(r" \d+$", "", b)]
js["extensionsUsed"] = sorted(set(js.get("extensionsUsed", [])) | {"VRMC_vrm"})
js.setdefault("extensions", {})["VRMC_vrm"] = dict(
    specVersion="1.0", meta=dict(name=os.path.splitext(os.path.basename(src))[0], version="test", authors=["test"], licenseUrl="https://vrm.dev/licenses/1.0/",
                                 modification="allowModification"),
    humanoid=dict(humanBones={k: dict(node=at[b]) for k, b in bones.items() if b in at}))
b = json.dumps(js, separators=(",", ":")).encode()
b += b" " * (-len(b) % 4)
with open(out, "wb") as f:
    f.write(struct.pack("<4sII", b"glTF", 2, 20 + len(b) + len(rest)) + struct.pack("<I4s", len(b), b"JSON") + b + rest)
os.remove(tmp)
print(f"@@made {os.path.basename(out)}: {len(keep)} meshes, {len(bpy.data.materials)} materials, {len(rig.data.bones)} bones, {len(bones) - len(gone)} assigned")
