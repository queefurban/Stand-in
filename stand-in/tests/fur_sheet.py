"""Pictures of a finished model with its fur, on the processor only, to look at by eye:
blender -b --factory-startup -t 12 --python fur_sheet.py -- <folder of a conversion> <out.png> [mark] [close]
mark: skin grey, hairs orange, so wrong places show. close: details of head, chest, hand, tail instead of the whole body."""
import json, math, os, struct, sys
import bpy
import numpy as np
from mathutils import Vector
av = sys.argv[sys.argv.index("--") + 1:]
src, out, mark, close = os.path.abspath(av[0]), os.path.abspath(av[1]), "mark" in av, "close" in av
for o in list(bpy.data.objects):
    bpy.data.objects.remove(o, do_unlink=True)
bpy.ops.import_scene.gltf(filepath=os.path.join(src, "model.glb"), disable_bone_shape=True)
ob = next(o for o in bpy.data.objects if o.type == "MESH" and len(o.data.vertices) > 100)
for o in list(bpy.data.objects):
    if o.type == "MESH" and o is not ob:
        bpy.data.objects.remove(o, do_unlink=True)
me = ob.data
fb = os.path.join(src, "model_fur.bin")
first = struct.unpack("<4s4I", open(fb, "rb").read())[3] if os.path.exists(fb) else len(me.vertices)
sc = bpy.context.scene
sc.render.engine = "CYCLES"; sc.cycles.device = "CPU"; sc.cycles.samples = 24; sc.cycles.use_denoising = False
sc.cycles.max_bounces = 2; sc.view_settings.view_transform = "Standard"
w = bpy.data.worlds.new("w"); sc.world = w; w.use_nodes = True
w.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.6, 0.7, 1); w.node_tree.nodes["Background"].inputs[1].default_value = 0.7
s = bpy.data.lights.new("s", "SUN"); s.energy = 2.8; so = bpy.data.objects.new("s", s); so.rotation_euler = (0.9, 0.2, -0.5); sc.collection.objects.link(so)
if mark:
    mats = []
    for n, c in (("skin", (0.45, 0.45, 0.47, 1)), ("hair", (0.9, 0.3, 0.03, 1))):
        m = bpy.data.materials.new(n); m.use_nodes = True
        b = next(x for x in m.node_tree.nodes if x.type == "BSDF_PRINCIPLED"); b.inputs["Base Color"].default_value = c; b.inputs["Roughness"].default_value = 0.9
        mats.append(m)
    me.materials.clear(); [me.materials.append(m) for m in mats]
    v = np.empty(len(me.loops), np.int32); me.loops.foreach_get("vertex_index", v)
    me.polygons.foreach_set("material_index", (v.reshape(-1, 3).min(1) >= first).astype(np.int32))
else:
    m = me.materials[0]; nt = m.node_tree
    b = next(x for x in nt.nodes if x.type == "BSDF_PRINCIPLED"); b.inputs["Roughness"].default_value = 0.85; b.inputs["Specular IOR Level"].default_value = 0.2
    g = os.path.join(src, "sheet_e.png")
    if os.path.exists(g) and os.path.exists(os.path.join(src, "model_e.tex")):
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = bpy.data.images.load(g)
        nt.links.new(t.outputs["Color"], b.inputs["Emission Color"]); b.inputs["Emission Strength"].default_value = 2.0
co = np.empty(len(me.vertices) * 3, np.float32); me.vertices.foreach_get("co", co); co = co.reshape(-1, 3) @ np.array(ob.matrix_world.to_3x3()).T + np.array(ob.matrix_world.translation)
arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
at = {b.name: arm.matrix_world @ b.head_local for b in arm.data.bones}
lo, hi = co.min(0), co.max(0)
cam = bpy.data.cameras.new("c"); cam.type = "ORTHO"; oc = bpy.data.objects.new("c", cam); sc.collection.objects.link(oc); sc.camera = oc
def shot(name, target, size, yaw, up=0.08, px=(620, 900)):
    sc.render.resolution_x, sc.render.resolution_y = px
    cam.ortho_scale = size; d = Vector((math.sin(yaw), -math.cos(yaw), up)).normalized()
    oc.location = Vector(target) + d * 6; oc.rotation_euler = (Vector(target) - oc.location).to_track_quat("-Z", "Y").to_euler()
    sc.render.filepath = name; bpy.ops.render.render(write_still=True)
H = at["Head"]; mid = Vector((0, 0, (lo[2] + hi[2]) / 2)); tall = float(hi[2] - lo[2]) * 1.04
if close:
    hd = at["L_Hand"]; th = at["L_Thigh"]
    V = [(H + Vector((0, -0.05, 0.08)), 0.42, 0.55, 0.1), (H + Vector((0, 0, -0.18)), 0.55, 0.0, 0.05), (hd + Vector((0, 0, -0.05)), 0.36, 0.9, 0.2), (th + Vector((0, 0.05, 0.05)), 0.7, 2.6, 0.1)]
else:
    V = [(mid, tall, 0.0, 0.05), (mid, tall, math.pi, 0.05), (mid, tall, 1.3, 0.05), (H + Vector((0, -0.03, 0.06)), 0.6, 0.6, 0.05)]
tmp = []
for i, x in enumerate(V):
    p = f"{os.path.splitext(out)[0]}_{i}.png"; shot(p, *x); tmp.append(p)
ims = []
for p in tmp:
    im = bpy.data.images.load(p); a = np.empty(len(im.pixels), np.float32); im.pixels.foreach_get(a); ims.append(a.reshape(im.size[1], im.size[0], 4)); os.remove(p)
a = np.concatenate(ims, 1); r = bpy.data.images.new("r", a.shape[1], a.shape[0]); r.pixels.foreach_set(a.ravel()); r.filepath_raw = out; r.file_format = "PNG"; r.save()
