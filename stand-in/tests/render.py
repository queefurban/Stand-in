"""CPU pictures of finished models, to compare by eye:
blender -b --factory-startup -t 4 --python render.py -- <model.glb> <out.png> [wire]"""
import bpy, sys, math, os
from mathutils import Vector
glb, out = sys.argv[sys.argv.index("--") + 1:][:2]
wire = "wire" in sys.argv
for o in list(bpy.data.objects): bpy.data.objects.remove(o, do_unlink=True)
bpy.ops.import_scene.gltf(filepath=glb, disable_bone_shape=True)
ms = [o for o in bpy.data.objects if o.type == "MESH"]
sc = bpy.context.scene
sc.render.engine = "CYCLES"; sc.cycles.device = "CPU"; sc.cycles.samples = 12; sc.cycles.use_denoising = True
sc.cycles.max_bounces = 2; sc.view_settings.view_transform = "Standard"; sc.render.resolution_x, sc.render.resolution_y = 520, 760
w = bpy.data.worlds.new("w"); sc.world = w; w.use_nodes = True; w.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.6, 0.7, 1); w.node_tree.nodes["Background"].inputs[1].default_value = 0.8
s = bpy.data.lights.new("s", "SUN"); s.energy = 2.6; so = bpy.data.objects.new("s", s); so.rotation_euler = (0.9, 0.2, -0.5); sc.collection.objects.link(so)
if wire:
    m = bpy.data.materials.new("c"); m.use_nodes = True; nt = m.node_tree; b = next(n for n in nt.nodes if n.type == "BSDF_PRINCIPLED"); b.inputs["Roughness"].default_value = 0.8
    wf = nt.nodes.new("ShaderNodeWireframe"); wf.use_pixel_size = True; wf.inputs[0].default_value = 0.8
    mx = nt.nodes.new("ShaderNodeMix"); mx.data_type = "RGBA"; mx.inputs[6].default_value = (0.6, 0.6, 0.6, 1); mx.inputs[7].default_value = (0.02, 0.02, 0.05, 1)
    nt.links.new(wf.outputs[0], mx.inputs[0]); nt.links.new(mx.outputs[2], b.inputs["Base Color"])
    for o in ms:
        for x in o.material_slots: x.material = m
cam = bpy.data.cameras.new("c"); cam.type = "ORTHO"; co = bpy.data.objects.new("c", cam); sc.collection.objects.link(co); sc.camera = co
def shot(name, target, size, yaw):
    cam.ortho_scale = size; d = Vector((math.sin(yaw), -math.cos(yaw), 0.08)).normalized()
    co.location = Vector(target) + d * 6; co.rotation_euler = (Vector(target) - co.location).to_track_quat("-Z", "Y").to_euler()
    sc.render.filepath = name; bpy.ops.render.render(write_still=True)
base = os.path.splitext(out)[0]; tmp = []
for i, (t, z, y) in enumerate((((0, 0, -0.1), 2.3, 0.0), ((0, 0, -0.1), 2.3, math.pi), ((0, -0.05, 0.68), 0.62, 0.5), ((0.0, 0, 0.1), 1.1, -0.6))):
    p = f"{base}_{i}.png"; shot(p, t, z, y); tmp.append(p)
import numpy as np
ims = []
for p in tmp:
    im = bpy.data.images.load(p); a = np.empty(len(im.pixels), np.float32); im.pixels.foreach_get(a); ims.append(a.reshape(im.size[1], im.size[0], 4)); os.remove(p)
a = np.concatenate(ims, 1); r = bpy.data.images.new("r", a.shape[1], a.shape[0]); r.pixels.foreach_set(a.ravel()); r.filepath_raw = out; r.file_format = "PNG"; r.save()
