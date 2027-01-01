"""Turns a VRM into a model that fits Jason or Lucia. Runs inside Blender, started by the app:

    blender -b --factory-startup --python-exit-code 1 --python convert.py -- job.json

The steps and limits come from two avatars that were fitted by hand; every per-avatar table is worked out from the file
here. The job's folder receives
model.glb, model.tex (colour), model_n (normals), model_s (surface) and model_e (glow, when there is any), the same
as packed .dds files, the small files for the mod (small.py), model_portrait.tex and report.json. Lines starting with
@@ are for the app.

Blender space here is the game's: X = the character's left, -Y = forward, Z = up, metres.
"""
import itertools
import json
import math
import os
import shutil
import sys
import time
import traceback

import bpy
import bmesh
import numpy as np
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import atlas  # noqa: E402
import cloth  # noqa: E402
import fur as fur_tool  # noqa: E402
import fur_choice  # noqa: E402
import limbs  # noqa: E402
from normal_groups import mark_authored_creases  # noqa: E402
import portrait  # noqa: E402
import pose  # noqa: E402
import rig  # noqa: E402
import shapes  # noqa: E402
import sheets  # noqa: E402
import small  # noqa: E402
import springs  # noqa: E402
from vrm_prep import Vrm, VrmError, bone_name, kind_of, tokens  # noqa: E402

T0 = time.time()
LOG, WARN = [], []
LEG_JOINTS = rig.LEG_JOINTS
FINGERS = {"ThumbMetacarpal": "00", "ThumbProximal": "01", "ThumbDistal": "02", "IndexProximal": "11", "IndexIntermediate": "12", "IndexDistal": "13",
           "MiddleProximal": "21", "MiddleIntermediate": "22", "MiddleDistal": "23", "RingProximal": "31", "RingIntermediate": "32", "RingDistal": "33",
           "LittleProximal": "41", "LittleIntermediate": "42", "LittleDistal": "43"}
ARM = (("Shoulder", "Clavicle"), ("UpperArm", "UpperArm"), ("LowerArm", "Forearm"), ("Hand", "Hand"))
# Triangles and vertices for the two outfit parts the mod fills. "light" is what the outfit's own buffers hold (measured in
# game, see the project notes); with the mod's full detail each part has 4 MB and may hold 65,535 of each. _b: points over all
# blocks, see rig.blocks(). It has the same limit, and an avatar of many loose pieces reaches it first.
OWN = {"lucia": dict(legs_t=3439, body_t=10138, legs_v=4103, body_v=10440), "jason": dict(legs_t=3439, body_t=10009, legs_v=4107, body_v=9914)}
FULL = dict(legs_t=65000, body_t=65000, legs_v=55000, body_v=55000, legs_b=63000, body_b=63000)
AIMS = {"light": dict(legs_t=3300, body_t=9700, legs_v=3650, body_v=9500),
        "balanced": dict(legs_t=8000, body_t=26000, legs_v=14000, body_v=36000),
        "full": dict(legs_t=52000, body_t=60000, legs_v=50000, body_v=50000)}
for x in AIMS.values():
    x.update(legs_b=60000, body_b=60000)
AIM = dict(AIMS["full"])  # set by convert()


def log(*a):
    s = " ".join(str(x) for x in a)
    LOG.append(s)
    print(f"[{time.time() - T0:6.1f}s] {s}", flush=True)


def step(pct, text):
    print(f"@@STEP {pct} {text}", flush=True)
    log("==", text)


def warn(code, text):
    if not any(w["code"] == code for w in WARN):
        WARN.append(dict(code=code, text=text))
        log("NOTE:", text)


def select(objs, active):
    bpy.ops.object.select_all(action="DESELECT")
    for o in objs:
        o.select_set(True)
    bpy.context.view_layer.objects.active = active


def edit(arm):
    select([arm], arm)
    bpy.ops.object.mode_set(mode="EDIT")
    return arm.data.edit_bones


def done_editing():
    bpy.ops.object.mode_set(mode="OBJECT")


def armature_mod(m):
    return next((x for x in m.modifiers if x.type == "ARMATURE"), None)


def bake_pose(meshes, arms):
    """What the pose shows becomes the rest pose."""
    for m in meshes:
        mod = armature_mod(m)
        a = mod.object
        select([m], m)
        bpy.ops.object.modifier_apply(modifier=mod.name)
        m.modifiers.new("Armature", "ARMATURE").object = a
    for a in arms:
        select([a], a)
        bpy.ops.object.mode_set(mode="POSE")
        bpy.ops.pose.select_all(action="SELECT")
        bpy.ops.pose.armature_apply(selected=False)
        bpy.ops.object.mode_set(mode="OBJECT")


def apply_transforms(objs, active):
    select(objs, active)
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)


def coords(me):
    co = np.empty(len(me.vertices) * 3, np.float32)
    me.vertices.foreach_get("co", co)
    return co.reshape(-1, 3)


def triangles(me):
    n = len(me.polygons)
    tri = np.empty(n * 3, np.int32)
    me.polygons.foreach_get("vertices", tri)
    mat = np.empty(n, np.int32)
    me.polygons.foreach_get("material_index", mat)
    return tri.reshape(-1, 3), mat


def weight_table(obj):
    """(vertices x groups) weights and the group names."""
    names = [g.name for g in obj.vertex_groups]
    W = np.zeros((len(obj.data.vertices), max(1, len(names))), np.float32)
    for v in obj.data.vertices:
        for g in v.groups:
            W[v.index, g.group] = g.weight
    return W, names


# ---------------------------------------------------------------- 1. import
def import_model(v, job):
    step(4, "Reading the model")
    tmp = os.path.join(job["out"], "work.glb")
    v.write_copy(tmp, set(job.get("hidden", [])), for_blender=True, cut=job.get("cut"))
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    try:
        bpy.ops.import_scene.gltf(filepath=tmp, disable_bone_shape=True)
    except TypeError:  # older Blender without that option
        bpy.ops.import_scene.gltf(filepath=tmp)
    os.remove(tmp)
    arms = [o for o in bpy.data.objects if o.type == "ARMATURE"]
    meshes = [o for o in bpy.data.objects if o.type == "MESH" and o.data.name.startswith("m") and o.data.materials]
    # Preserve imported authored hard shading boundaries before shape/armature baking
    # or a geometric weld can mix incompatible corner normals.
    for m in meshes:
        n=mark_authored_creases(m.data)
        if n:log(f"{m.name}: {n} authored shading crease edges")
    hips = bone_name(v.human["hips"])
    main = next((a for a in arms if hips in a.data.bones), None)
    if main is None:
        raise VrmError("The model's hips bone isn't part of its skeleton, so the avatar can't be posed.")
    host = {}
    for a in arms:
        x = a
        while x.parent is not None:
            if x.parent == main and x.parent_type == "BONE" and x.parent_bone:
                host[a.name] = x.parent_bone
                break
            x = x.parent
    # Things that aren't skinned (glasses, a badge) move with the bone they hang on.
    for m in list(meshes):
        if armature_mod(m) is None:
            x, bone = m, None
            while x is not None and bone is None:
                if x.parent_type == "BONE" and x.parent_bone:
                    bone, owner = x.parent_bone, x.parent
                x = x.parent
            if bone is None:
                warn("loose", "A part that isn't attached to the body was left out.")
                meshes.remove(m)
                bpy.data.objects.remove(m, do_unlink=True)
                continue
            m.vertex_groups.clear()
            m.vertex_groups.new(name=bone).add(list(range(len(m.data.vertices))), 1.0, "REPLACE")
            m["rigid"] = owner.name
    world = {o: o.matrix_world.copy() for o in arms + meshes}
    for o in arms + meshes:
        o.parent = None
    for o, w in world.items():
        o.matrix_world = w
    for o in [o for o in bpy.data.objects if o not in arms and o not in meshes]:
        bpy.data.objects.remove(o, do_unlink=True)
    log(f"imported {len(arms)} skeletons, {len(meshes)} meshes")

    springs.shape_offsets([m for m in meshes if armature_mod(m)], v.blink, "blink_d", log, "blink")
    if v.jaw() is None:
        springs.shape_offsets([m for m in meshes if armature_mod(m)], v.aa, "aa_d", log, "mouth shape")
    skinned = [m for m in meshes if armature_mod(m)]
    face = springs.face_shapes(skinned, v, log) if job["options"].get("face", True) else []
    breath = v.breathing()
    if breath and springs.shape_offsets(skinned, breath, "breath_d", log, "authored breathing"):
        face.append(("Breath", "breath_d", ""))
    defaults = v.default_shapes()
    for m in meshes:
        ks = m.data.shape_keys
        if ks:
            base = np.empty(len(m.data.vertices) * 3, np.float32)
            ks.reference_key.data.foreach_get("co", base)
            out, one, n = base.copy(), np.empty_like(base), 0
            for t, w in defaults.get(int(m.data.name[1:4]), {}).items():
                k = ks.key_blocks.get(f"k{t:04d}")
                if k:
                    k.data.foreach_get("co", one)
                    out += w * (one - base)
                    n += 1
            m.shape_key_clear()
            if n:
                m.data.vertices.foreach_set("co", out)
                m.data.update()
                log(f"{m.data.name}: {n} body shapes the avatar is saved with are baked in")
    for m in meshes:
        if m.get("rigid"):  # baked in world space already, so its armature must not move it again
            m.data.transform(m.matrix_world)
            m.matrix_world = Matrix.Identity(4)
    skinned = [m for m in meshes if not m.get("rigid")]
    bake_pose(skinned, arms)
    for m in meshes:
        if m.get("rigid"):
            m.modifiers.new("Armature", "ARMATURE").object = bpy.data.objects[m["rigid"]]
    apply_transforms(arms + meshes, main)
    return main, arms, meshes, host, face


def used_groups(m):
    W, names = weight_table(m)
    return {n for i, n in enumerate(names) if (W[:, i] > 1e-5).any()}


def plain_tokens(name, drop=()):
    """Bone names as clothes and bodies write them, made comparable: 'Hoodie Left arm' -> ('arm', 'left')."""
    side = {"l": "left", "r": "right"}
    skip = {"bone", "bones", "jnt", "def", "bip", "j", "c", "mixamorig", "armature", "valvebiped"} | set(drop)
    return tuple(sorted(side.get(t, t) for t in tokens(name) if t not in skip))


def twins(v, foreign, body, core, size, swings):
    """{bone of some clothes: the body bone it stands for}. Clothes bring a copy of the body's skeleton that rarely sits on it to
    the millimetre, so three things count: the same name close by, a place in the chain (whatever carries both shoulders is a
    chest), and the same spot. foreign and body = {bone: (head, parent, length)}; core = the bones that carry the body; swings = bones
    that must stay on their own."""
    real = lambda n: v.names[int(n[1:5])] if n[1:5].isdigit() else n
    near = lambda a, b: (foreign[a][0] - body[b][0]).length
    roles = {}
    for b in sorted(core & set(body)):  # the bone's own name first: what a file calls the neck may be a bone named UpperChest
        roles.setdefault(plain_tokens(real(b)), b)
    for role, i in v.human.items():
        if bone_name(i) in core and bone_name(i) in body:
            roles.setdefault(plain_tokens(role), bone_name(i))
    roles.pop((), None)
    count = {}
    for n in foreign:
        for t in set(tokens(real(n))):
            count[t] = count.get(t, 0) + 1
    own = {t for t, k in count.items() if len(foreign) >= 4 and k >= 0.6 * len(foreign) and not any(t in r for r in roles)}  # the clothes' own name in front
    out = {}
    for n in foreign:
        b = roles.get(plain_tokens(real(n), own))
        if b and n not in swings and near(n, b) < 0.12 * size:
            out[n] = b
    human = core & set(body)

    def above(b):
        b = body[b][1]
        while b is not None:
            if b in human:
                yield b
            b = body[b][1] if b in body else None

    for n, (head, _p, length) in foreign.items():
        if n not in out:
            b = min(body, key=lambda q: near(n, q))
            if near(n, b) < 0.004 * size and 0.25 < length / max(body[b][2], 1e-6) < 4.0:
                out[n] = b
    kids = {}
    for n, (_h, p, _l) in foreign.items():
        kids.setdefault(p, []).append(n)

    def under(n):
        for k in kids.get(n, []):
            yield k
            yield from under(k)

    order = sorted(foreign, key=lambda n: sum(1 for _ in under(n)))  # the ends first, so each answer helps the bone it hangs on
    for n in order:
        below = [out[k] for k in under(n) if k in out and out[k] in human]
        if n in out or n in swings or not below:
            continue
        chains = [list(above(b)) for b in below]
        both = [b for b in chains[0] if all(b in c for c in chains)]
        both = [b for b in both if near(n, b) < 0.12 * size]
        if both:
            out[n] = min(both, key=lambda b: near(n, b))
    for n in reversed(order):  # neck and head: nothing below them says what they are
        p = foreign[n][1]
        if n in out or n in swings or p not in out or kind_of([real(n)], None) is not None:
            continue
        up = [b for b in human if out[p] in above(b) and near(n, b) < 0.025 * size]
        if up:
            out[n] = min(up, key=lambda b: near(n, b))
    return out


def hand_over(meshes, to):
    """The weights of each bone in `to` go to the bone it stands for."""
    for m in meshes:
        for vg in [g for g in m.vertex_groups if to.get(g.name, g.name) != g.name]:
            name = to[vg.name]
            tg = m.vertex_groups.get(name) or m.vertex_groups.new(name=name)
            k = vg.index
            for vt in m.data.vertices:
                for g in vt.groups:
                    if g.group == k and g.weight > 0:
                        tg.add([vt.index], g.weight, "ADD")
                        break
            m.vertex_groups.remove(vg)


def table(bones):
    return {b.name: (b.head_local.copy(), b.parent.name if b.parent else None, b.length) for b in bones}


def merge_skeletons(v, main, arms, meshes, host, leg_bones):
    """Clothes, horns and wings often bring a skeleton of their own. Bones that stand for a body bone hand it
    their weights; the rest hang on the body where they are."""
    human = {bone_name(i) for i in v.human.values()}
    swings = {bone_name(j["node"]) for c in v.springs for j in c["joints"]}
    legs = {bone_name(v.human[s + k]) for s in ("left", "right") for k in ("UpperLeg", "LowerLeg", "Foot", "Toes") if s + k in v.human}
    core = (human - (set() if legs & set(leg_bones) else legs)) | set(leg_bones)  # some avatars walk on other bones than the file says
    owner = lambda m: armature_mod(m).object
    used = (set().union(*(used_groups(m) for m in meshes if owner(m) == main), human)) & set(main.data.bones.keys())
    size = max(0.3, main.data.bones[bone_name(v.human["head"])].head_local.z)
    inside = clothes_inside(v, main, human, core, size, swings)
    if inside:
        hand_over([m for m in meshes if owner(m) == main], inside)
        eb = edit(main)
        for n, t in inside.items():
            for k in list(eb[n].children):
                if k.name not in inside:
                    k.use_connect = False
                    k.parent = eb[t]
        for n in inside:
            eb.remove(eb[n])
        done_editing()
        used -= set(inside)
        log(f"clothes inside the body's skeleton: {len(inside)} bones merged into the body's")
    for wa in [a for a in arms if a != main]:
        mine = [m for m in meshes if owner(m) == wa]
        if not mine:
            bpy.data.objects.remove(wa, do_unlink=True)
            continue
        body = {n: x for n, x in table(main.data.bones).items() if n in used}
        for n in body:  # the parent that counts is the next one that is used too
            p = main.data.bones[n].parent
            while p is not None and p.name not in body:
                p = p.parent
            body[n] = (body[n][0], p.name if p else None, body[n][2])
        equiv = twins(v, table(wa.data.bones), body, core, size, swings)
        if not equiv and wa.name in host:
            equiv = {b.name: host[wa.name] for b in wa.data.bones}  # a rigid prop such as horns
        hand_over(mine, equiv)
        parents = {b.name: (b.parent.name if b.parent else None) for b in wa.data.bones}
        name = wa.name
        select([wa, main], main)
        bpy.ops.object.join()
        eb = edit(main)
        body = [n for n in human | set(leg_bones) if n in eb]
        for n, p in parents.items():
            if n in equiv or n not in eb:
                continue
            p = equiv.get(p, p)
            if p is None or p not in eb:
                p = min(body, key=lambda q: (eb[q].head - eb[n].head).length)
            eb[n].parent = eb[p]
        for n in equiv:
            if n in eb:
                eb.remove(eb[n])
        done_editing()
        for m in mine:
            armature_mod(m).object = main
        log(f"{name}: {len(equiv)} bones merged into the body's, {len(parents) - len(equiv)} hung on it")


def clothes_inside(v, main, human, core, size, swings):
    """The same for clothes whose copy of the skeleton was put into the body's own, under the hips or beside them. Only for a
    branch that is clearly a copy: its bones stand for something in the middle of the body, something left and something right."""
    bones, out = main.data.bones, {}
    whole = table(bones)
    face = {bone_name(i) for k, i in v.human.items() if k == "jaw" or k.endswith("Eye")}
    core = (core & set(whole)) - face
    body = {}
    for n in core:
        p = bones[n].parent
        while p is not None and p.name not in core:
            p = p.parent
        body[n] = (whole[n][0], p.name if p else None, whole[n][2])
    keep = human | core
    big = {bone_name(i) for k, i in v.human.items() if not any(f in k for f in ("Thumb", "Index", "Middle", "Ring", "Little"))} | core
    for b in bones:
        if b.name in keep or (b.parent is not None and b.parent.name not in keep) or any(c.name in keep for c in b.children_recursive):
            continue
        branch = {n: whole[n] for n in [b.name] + [c.name for c in b.children_recursive]}
        if len(branch) < 3:
            continue
        eq = twins(v, branch, body, core, size, swings)
        xs = [whole[t][0].x for t in set(eq.values()) & big]
        if min(xs, default=0) < -0.015 * size and max(xs, default=0) > 0.015 * size and any(abs(x) < 0.01 * size for x in xs):
            out.update(eq)
    return out


def tidy_bones(v, arm, meshes, H, legs):
    """Adds the few body bones a VRM may leave out, then drops bones that move nothing."""
    keep = set().union(*(used_groups(m) for m in meshes)) | set(H.values()) | {b for s in legs.values() for b in s}
    keep |= {bone_name(j["node"]) for c in v.springs for j in c["joints"]}
    eb = edit(arm)
    if "neck" not in H:
        h, p = eb[H["head"]], eb[H["head"]].parent
        b = eb.new("x_neck")
        b.head = h.head + (p.head - h.head) * 0.35 if p else h.head - Vector((0, 0, 0.08))
        b.tail, b.parent, h.parent = h.head.copy(), p, b
        H["neck"] = "x_neck"
        log("no neck bone: added one below the head")
    for side in ("left", "right"):
        if side + "Shoulder" not in H:
            u = eb[H[side + "UpperArm"]]
            b = eb.new("x_shoulder_" + side)
            b.head = Vector((u.head.x * 0.25, u.head.y, u.head.z))
            b.tail, b.parent, u.parent = u.head.copy(), u.parent, b
            H[side + "Shoulder"] = "x_shoulder_" + side
            log(f"no {side} shoulder bone: added one")
    keep |= set(H.values())
    full = set()
    for b in eb:
        if b.name in keep:
            x = b
            while x is not None:
                full.add(x.name)
                x = x.parent
    n0 = len(eb)
    for b in [b for b in eb if b.name not in full]:
        eb.remove(b)
    for b in eb:
        b.use_connect = False
    done_editing()
    for m in meshes:
        for g in [g for g in m.vertex_groups if g.name not in arm.data.bones]:
            m.vertex_groups.remove(g)
    log(f"bones: kept {len(arm.data.bones)} of {n0}")


# ---------------------------------------------------------------- 2. size and pose
def fit(v, arm, meshes, H, legs, L, job):
    step(16, "Fitting the body")
    head = lambda n: arm.data.bones[n].head_local.copy()
    pairs = [(H[k], g) for k, g in (("hips", "SKEL_Pelvis"), ("spine", "SKEL_Spine2"), ("chest", "SKEL_Spine4"), ("neck", "SKEL_Neck0"), ("head", "SKEL_Head")) if k in H]
    for s in "LR":
        pairs += [(legs[s][0], f"SKEL_{s}_Thigh"), (legs[s][1], f"SKEL_{s}_Calf")]
    A, B = np.array([list(head(a)) for a, _ in pairs]), np.array([list(L[b]) for _, b in pairs])
    ma, mb = A.mean(0), B.mean(0)
    scale = float(((A - ma) * (B - mb)).sum() / ((A - ma) ** 2).sum())
    if not 0.01 < scale < 100:
        raise VrmError("The avatar's bones don't stand upright in a T-pose, so it can't be sized. Export it again in a T-pose.")
    M = Matrix.Translation(Vector((mb - scale * ma).tolist())) @ Matrix.Scale(scale, 4)
    for o in [arm] + meshes:
        o.matrix_world = M @ o.matrix_world
    apply_transforms([arm] + meshes, arm)
    err = np.linalg.norm(scale * A + (mb - scale * ma) - B, axis=1)
    log(f"scale {scale:.4f}, torso and legs then {err.mean() * 100:.1f} cm from the game's on average, {err.max() * 100:.1f} at most")
    if err.mean() > 0.06:
        warn("proportions", f"This avatar's build is far from the game character's ({err.mean() * 100:.0f} cm off on average), so expect some odd bends at the knees, hips or waist.")

    mapped = {H["hips"]: ("SKEL_Pelvis", "Hips"), H["neck"]: ("SKEL_Neck0", "Neck0"), H["head"]: ("SKEL_Head", "Head")}
    for s, side in (("L", "left"), ("R", "right")):
        for k, g in ARM:
            mapped[H[side + k]] = (f"SKEL_{s}_{g}", f"{s}_{g}")
        for k, num in FINGERS.items():
            if side + k in H:
                mapped[H[side + k]] = (f"SKEL_{s}_Finger{num}", f"SKEL_{s}_Finger{num}")
        for b, g in zip(legs[s], ("Thigh", "Calf", "Foot")):
            mapped[b] = (f"SKEL_{s}_{g}", f"{s}_{g}")
    keys = [H[k] for k in ("spine", "chest", "upperChest") if k in H]
    options = itertools.combinations(("Spine2", "Spine3", "Spine5"), len(keys))
    best = min(options, key=lambda o: sum((L["SKEL_" + g] - head(n)).length for g, n in zip(o, keys)))
    for g, n in zip(best, keys):
        mapped[n] = ("SKEL_" + g, g)

    # The game's standing pose for shoulders, arms, hands, fingers and legs. Torso, neck and head keep theirs.
    bones, to = arm.pose.bones, {k: g for k, (g, _) in mapped.items()}

    def rotate(bone, kids):
        ks = [k for k in kids if k in bones and k in to]
        if not bone or bone not in bones or bone not in to or not ks:
            return
        pb = bones[bone]
        h = pb.head.copy()
        src = np.array([list((bones[k].head - h).normalized()) for k in ks])
        dst = np.array([list((L[to[k]] - L[to[bone]]).normalized()) for k in ks])
        if len(ks) == 1:
            R = Vector(src[0]).rotation_difference(Vector(dst[0])).to_matrix().to_4x4()
        else:
            u, _, vt = np.linalg.svd(dst.T @ src)
            R = Matrix((u @ np.diag([1, 1, np.sign(np.linalg.det(u @ vt))]) @ vt).tolist()).to_4x4()
        pb.matrix = Matrix.Translation(h) @ R @ Matrix.Translation(-h) @ pb.matrix
        bpy.context.view_layer.update()

    for s, side in (("L", "left"), ("R", "right")):
        g = lambda k: H.get(side + k)
        rotate(g("Shoulder"), [g("UpperArm")])
        rotate(g("UpperArm"), [g("LowerArm")])
        rotate(g("LowerArm"), [g("Hand")])
        rotate(g("Hand"), [x for x in (g("ThumbMetacarpal"), g("IndexProximal"), g("MiddleProximal"), g("RingProximal"), g("LittleProximal")) if x])
        for f in ("Thumb", "Index", "Middle", "Ring", "Little"):
            ch = [g(f + k) for k in (("Metacarpal", "Proximal", "Distal") if f == "Thumb" else ("Proximal", "Intermediate", "Distal"))]
            for a, b in zip(ch, ch[1:]):
                if a and b:
                    rotate(a, [b])
        rotate(legs[s][0], [legs[s][1]])
        rotate(legs[s][1], [legs[s][2]])
    opts = job["options"]
    roots = lambda kind: [bone_name(c["joints"][0]["node"]) for c in v.springs if c["kind"] == kind]
    pose.thumbs(arm, H, mapped, L, opts, log)
    wing_bones = pose.wrist_wings(arm, H, mapped, opts, log)
    pose.back_wings(arm, [n for n in roots(4) if n not in wing_bones], mapped, opts, log)
    pose.tilt(arm, roots(0), float(opts.get("tail_angle", 0)), "tail", log)
    pose.tilt(arm, roots(1), float(opts.get("ear_angle", 0)), "ears", log)
    bake_pose(meshes, [arm])

    pose.fit_shoulders(arm, meshes, H, L, opts, log, warn)
    if opts.get("arms", True):
        most = limbs.stretch(arm, meshes, [(f"{side} arm", tuple(H[side + k] for k in ("UpperArm", "LowerArm", "Hand")), tuple(f"SKEL_{s}_{k}" for k in ("UpperArm", "Forearm", "Hand")))
                                           for s, side in (("L", "left"), ("R", "right"))], L, log)
        if most > 0.12:
            warn("arms", f"The arms were changed by up to {most * 100:.0f} cm to match the game character. Turn off \"Match arm length\" if they look wrong.")
    most, _ = limbs.legs(arm, meshes, legs, L, opts.get("legs", "auto"), log)
    if most > 0.12:
        warn("legs", f"The legs were changed by up to {most * 100:.0f} cm, so the knees bend where the game bends them and the feet stand on the ground.")
    if opts.get("hand_fit", True):
        pose.fit_hands(arm, meshes, mapped, H, L, opts, log, warn)
    rest5 = springs.capture(arm)
    line = {s: tuple(np.array(head(H[side + k])) for k in ("UpperArm", "LowerArm", "Hand")) for s, side in (("L", "left"), ("R", "right"))}

    eb = edit(arm)
    moves = {}
    for n, (g, e) in mapped.items():
        d = L[g] - eb[n].head
        moves[e] = d.length
        eb[n].head += d
        eb[n].tail += d
    done_editing()
    worst = max((x, n) for n, x in moves.items() if "Finger" not in n)
    log("joints moved onto the game's (cm): " + ", ".join(f"{n} {x * 100:.1f}" for n, x in sorted(moves.items(), key=lambda q: -q[1])[:10]))
    if worst[0] > 0.12:
        warn("joint", f"The {worst[1].replace('_', ' ')} joint sits {worst[0] * 100:.0f} cm from where this avatar bends, so that area may pinch or slide.")
    return scale, mapped, rest5, wing_bones, line, dict(scale=scale, worst_joint=worst[1], worst_joint_cm=worst[0] * 100)


def fold(arm, meshes, body, wing_bones):
    """Every bone that isn't one of the game's body joints hands its weights to the body bone it hangs on."""
    to = {}
    for b in arm.data.bones:
        x = b
        while x is not None and x.name not in body:
            x = x.parent
        to[b.name] = x.name if x else "Hips"
    for m in meshes:
        W, names = weight_table(m)
        winged = bool(wing_bones) and (W[:, [i for i, n in enumerate(names) if n in wing_bones]].sum(1) > 0.01).mean() > 0.3
        out = {}
        for i, n in enumerate(names):
            t = to.get(n)
            if t is not None and (W[:, i] > 0).any():
                if winged and t in LEG_JOINTS and "Spine2" in body:
                    t = "Spine2"  # a wing's root follows the back, never the hips or legs
                out[t] = out.get(t, 0) + W[:, i]
        m.vertex_groups.clear()
        tot = sum(out.values()) if out else np.zeros(len(W))
        if (tot <= 1e-6).any():
            out["Hips"] = out.get("Hips", np.zeros(len(W), np.float32)) + (tot <= 1e-6)
        for t, w in sorted(out.items()):
            g = m.vertex_groups.new(name=t)
            for i in np.nonzero(w > 1e-4)[0]:
                g.add([int(i)], float(w[i]), "REPLACE")
    eb = edit(arm)
    for b in [b for b in eb if b.name in body and b.parent]:
        p = b.parent
        while p is not None and p.name not in body:
            p = p.parent
        b.parent = p
    for b in [b for b in eb if b.name not in body]:
        eb.remove(b)
    done_editing()


# ---------------------------------------------------------------- 3. one mesh, cleaned and reduced
def open_twins(me, gap=0.0024):
    """Many avatars show a wing, a skirt or hair from both sides by laying a second copy right on the first, facing the
    other way. Lying in the same place they would fight in shadows and reflections, and closing seams would
    even drop one of them. This moves such copies `gap` apart, leaves their rim closed, and marks them ("twin")."""
    co, (T, _) = coords(me).astype(float), triangles(me)
    if len(T) < 8 or len(T) != len(me.polygons):
        return 0
    key = rig.weld(co)
    n = np.cross(co[T[:, 1]] - co[T[:, 0]], co[T[:, 2]] - co[T[:, 0]])
    area = np.linalg.norm(n, axis=1)
    u = n / np.maximum(area, 1e-15)[:, None]
    own = np.zeros_like(co)
    for k in range(3):
        np.add.at(own, T[:, k], n)
    # which way "outwards" is, the same for all points of one place that look the same way
    out, faces = np.zeros_like(co), [[] for _ in range(key.max() + 1)]
    for i, t in enumerate(key[T].tolist()):
        for x in set(t):
            faces[x].append(i)
    tree = BVHTree.FromPolygons(co.tolist(), T.tolist())
    thick = np.full(len(co), 9.0)
    for v in np.unique(T):
        f = np.array(faces[key[v]])
        f = f[n[f] @ own[v] > 0]
        d = n[f].sum(0) if len(f) else own[v]
        l = np.linalg.norm(d)
        if l < 1e-14:
            continue
        out[v] = d / l
        for c, _n, i, _d in tree.find_nearest_range(Vector(co[v]), gap):
            if area[i] > 1e-12 and u[i] @ out[v] < -0.6:
                s = float(out[v] @ (co[v] - np.array(c)))
                if s > -1.5e-4:
                    thick[v] = min(thick[v], max(s, 0.0))
    # only where a good part of a piece is that thin: the tip of a claw or a whisker is no sheet
    comp = rig.components(key.max() + 1, key[T])[key]
    use = np.unique(T)
    size = np.bincount(comp[use], minlength=len(co))
    thin = np.bincount(comp[use], weights=thick[use] < 2e-4, minlength=len(co))
    sheet = (thin > 0.25 * np.maximum(size, 1))[comp] & (thick < 6e-4)
    if not sheet.any():
        return 0
    push = np.where(sheet, (gap - thick) / 2 * (1 - rig.st((thick - 2e-4) / 4e-4)), 0.0)
    # the rim: an edge where just a front and a back face meet
    edge = {}
    K = key[T]
    for i, t in enumerate(K.tolist()):
        for x, y in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0])):
            if x != y:
                edge.setdefault((min(x, y), max(x, y)), []).append(i)
    rim = np.zeros(key.max() + 1, bool)
    for (x, y), f in edge.items():
        if len(f) == 2 and u[f[0]] @ u[f[1]] < -0.5:
            rim[x] = rim[y] = True
    push[rim[key]] = 0
    # a corner that is all rim would stay double: its tip opens a little
    first = {}
    for i, t in enumerate(np.sort(K, 1).tolist()):
        j = first.setdefault(tuple(t), i)
        if j != i and u[i] @ u[j] < -0.5 and not push[T[i]].any() and not push[T[j]].any():
            tip = min(t, key=lambda x: len(faces[x]))
            for q in (i, j):
                for v in T[q]:
                    if key[v] == tip:
                        push[key == tip] = np.where(own[key == tip] @ out[v] > 0, gap / 3, push[key == tip])
    co += out * push[:, None]
    me.vertices.foreach_set("co", co.astype(np.float32).ravel())
    me.update()
    twin = (sheet | rim[key])[T].all(1) & (sheet[T].any(1))
    me.attributes.new("twin", "INT", "FACE").data.foreach_set("value", twin.astype(np.int32))
    return int(twin.sum())


def join(arm, meshes):
    for m in meshes:
        m.modifiers.clear()
        n = open_twins(m.data)
        if n:
            log(f"{m.name}: {n} triangles of a doubled sheet, its two sides moved 2.4 mm apart")
    tree = sheets.scene([m.data for m in meshes])
    for m in meshes:
        n, cm2 = sheets.back(m.data, tree)
        if n:
            log(f"{m.name}: a back for {n} triangles of a single sheet ({cm2:.0f} cm2), the game only draws the side they face")
        # Revisit geometry after fitting/opening doubled sheets. Both members of a
        # crease are sharp, so welding closes position seams without averaging their
        # two custom normal groups into each other.
        mark_authored_creases(m.data)
        bm = bmesh.new()
        bm.from_mesh(m.data)
        bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)  # seams: otherwise edge collapse opens gaps there
        bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 3])
        bm.to_mesh(m.data)
        bm.free()
        while len(m.data.uv_layers) < 2:  # same layers on every mesh, or joining loses some
            m.data.uv_layers.new(name=f"UVMap_{len(m.data.uv_layers)}", do_init=True)
        for i, u in enumerate(m.data.uv_layers):
            u.name = f"uv{i}"
    obj = meshes[0]
    select(meshes, obj)
    if len(meshes) > 1:
        bpy.ops.object.join()
    obj.name = obj.data.name = "Avatar"
    return obj


def part_ids(obj):
    return [s.material.name[1:] for s in obj.material_slots]  # material "p3.1" is part "3.1"


def delete_faces(obj, gone):
    if not gone.any():
        return
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bm.faces.ensure_lookup_table()
    bmesh.ops.delete(bm, geom=[bm.faces[int(i)] for i in np.nonzero(gone)[0]], context="FACES")
    bmesh.ops.delete(bm, geom=[x for x in bm.verts if not x.link_faces], context="VERTS")
    bm.to_mesh(obj.data)
    bm.free()


def cut_transparent(obj, pics, mats):
    """The game draws these materials solid. So see-through areas (lash and hair cards, lace) are cut out of the
    mesh along the picture's outline: split coarse triangles a little, then cut every edge where the picture
    turns clear and drop what lies outside."""
    ids = part_ids(obj)
    clear = {i: mats[p] for i, p in enumerate(ids) if mats[p]["alpha"] != "OPAQUE" and mats[p]["base"]}
    n0 = len(obj.data.polygons)
    if not clear:
        return
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    tidy = lambda: (bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 3]),
                    bmesh.ops.delete(bm, geom=[x for x in bm.verts if not x.link_faces], context="VERTS"))

    def solidity():
        """{face: share that is solid} for the faces of see-through materials."""
        out = {}
        for i, m in clear.items():
            uvl = bm.loops.layers.uv[min(m["base"]["uv"], len(bm.loops.layers.uv) - 1)]
            fs = [f for f in bm.faces if f.material_index == i]
            if fs:
                out.update(zip(fs, pics.coverage(m, np.array([[l[uvl].uv[:] for l in f.loops] for f in fs], np.float32))))
        return out

    for _ in range(2):
        cov = solidity()
        part = [f for f, c in cov.items() if 0.02 <= c < 0.98]
        dead = [f for f, c in cov.items() if c < 0.02]
        edges = {e for f in part for e in f.edges}
        bmesh.ops.delete(bm, geom=dead, context="FACES")
        if part and len(part) * 4 < 10000:
            bmesh.ops.subdivide_edges(bm, edges=[e for e in edges if e.is_valid], cuts=1, use_grid_fill=True)
        tidy()
    for i, m in clear.items():
        uvl = bm.loops.layers.uv[min(m["base"]["uv"], len(bm.loops.layers.uv) - 1)]
        cov = {f: c for f, c in solidity().items() if f.material_index == i and 0.0 < c < 1.0}
        cuts = []
        steps = np.linspace(0, 1, 17)
        for e in {e for f in cov for e in f.edges}:
            l = next(l for l in e.link_loops if l.face.material_index == i) if any(l.face.material_index == i for l in e.link_loops) else None
            if l is None:
                continue
            a, b = np.array(l[uvl].uv[:]), np.array(l.link_loop_next[uvl].uv[:])
            on = pics.solid(m, a + (b - a) * steps[:, None])
            if on[0] != on[-1]:
                cuts.append((e, l.vert, float(steps[int(np.argmax(on != on[0]))]) - 1 / 32))
        fresh = {bmesh.utils.edge_split(e, v, min(max(t, 0.03), 0.97))[1] for e, v, t in cuts}
        for f in list({f for v in fresh for f in v.link_faces}):
            vs = [v for v in f.verts if v in fresh]
            if len(vs) == 2:
                bmesh.utils.face_split(f, vs[0], vs[1])
        tidy()
    dead = [f for f, c in solidity().items() if c < 0.5]
    bmesh.ops.delete(bm, geom=dead, context="FACES")
    tidy()
    bm.to_mesh(obj.data)
    bm.free()
    log(f"see-through parts: cut along their outline ({n0} -> {len(obj.data.polygons)} triangles)")


class Skin:
    """The surface before simplifying, to read texture positions back from."""

    def __init__(self, obj):
        me = obj.data
        self.co, (self.tri, self.mat) = coords(me), triangles(me)
        self.uv = []
        for u in me.uv_layers:
            a = np.empty(len(me.loops) * 2, np.float32)
            u.data.foreach_get("uv", a)
            self.uv.append(a.reshape(-1, 3, 2).copy())
        self.part, self.isle = {}, {}
        self.label = np.zeros(len(self.tri), np.int64)
        for p in np.unique(self.mat):
            f = np.nonzero(self.mat == p)[0]
            self.label[f] = atlas.islands(self.tri[f], self.uv[0][f]) + (int(p) << 32)
        order = np.argsort(self.label, kind="stable")
        lab, start = np.unique(self.label[order], return_index=True)
        self.members = {int(l): order[s:e] for l, s, e in zip(lab, start, list(start[1:]) + [len(order)])}

    def tree(self, store, key, faces):
        if key not in store:
            store[key] = (BVHTree.FromPolygons(self.co[self.tri[faces]].reshape(-1, 3).tolist(), np.arange(len(faces) * 3).reshape(-1, 3).tolist()), faces)
        return store[key]

    def bary_many(self, f, p):
        t = self.co[self.tri[f]].astype(np.float64)
        u, v, w = t[:, 1] - t[:, 0], t[:, 2] - t[:, 0], p - t[:, 0]
        dot = lambda x, y: (x * y).sum(1)
        d00, d01, d11, d20, d21 = dot(u, u), dot(u, v), dot(v, v), dot(w, u), dot(w, v)
        den = d00 * d11 - d01 * d01
        flat = np.abs(den) < 1e-20
        den = np.where(flat, 1, den)
        y, z = np.where(flat, 0, (d11 * d20 - d01 * d21) / den), np.where(flat, 0, (d00 * d21 - d01 * d20) / den)
        q = np.clip(np.stack([1 - y - z, y, z], 1), 0, 1)
        return q / q.sum(1, keepdims=True)

    def bary(self, f, p):
        a, b, c = self.co[self.tri[f]].astype(np.float64)
        u, v, w = b - a, c - a, np.asarray(p, float) - a
        d00, d01, d11, d20, d21 = u @ u, u @ v, v @ v, w @ u, w @ v
        den = d00 * d11 - d01 * d01
        if abs(den) < 1e-20:
            return np.array([1.0, 0, 0])
        y, z = (d11 * d20 - d01 * d21) / den, (d00 * d21 - d01 * d20) / den
        q = np.clip([1 - y - z, y, z], 0, 1)
        return q / q.sum()


def restore_uv(obj, skin, pics, mats):
    """Simplifying drags textures along. Every corner is offered the texture position the original has there, on the
    piece of the texture its triangle mostly lies on. It is taken where the triangles around it then look more like
    the original: the colours at 15 spots of each are compared, and a little the positions, for the normal map.
    Corners that shared a vertex keep sharing it. Triangles that are still as they were are left alone. Returns the old
    positions."""
    me = obj.data
    co, (tri, mat) = coords(me), triangles(me)
    old = []
    for u in me.uv_layers:
        a = np.empty(len(me.loops) * 2, np.float32)
        u.data.foreach_get("uv", a)
        old.append(a.reshape(-1, 2))
    whole, all_tri = old, tri

    def look(co, tri, mat, uv):  # a number per triangle that says where it is and what it shows
        c = np.concatenate([np.round(co[tri].astype(np.float64) * 1e5), np.round(uv.astype(np.float64) * 65536)], 2).astype(np.int64)
        h = (c * np.array([73856093, 19349663, 83492791, 2654435761, 1640531527])).sum(2)
        return (h * h + 31 * h).sum(1) + mat * 7919

    changed = ~np.isin(look(co, tri, mat, old[0].reshape(-1, 3, 2)), look(skin.co, skin.tri, skin.mat, skin.uv[0]))
    sub = np.nonzero(changed)[0]
    if not len(sub):
        return whole
    _, spot_id = np.unique(np.column_stack([tri.ravel(), np.round(old[0] * 65536).astype(np.int64)]), axis=0, return_inverse=True)
    spot_id = spot_id.reshape(-1, 3)
    held = np.zeros(spot_id.max() + 1, bool)
    held[spot_id[~changed]] = True  # a corner shared with an unchanged triangle is right as it is
    held = held[spot_id[sub]].ravel()
    tri, mat, old = tri[sub], mat[sub], [o.reshape(-1, 3, 2)[sub].reshape(-1, 2) for o in old]
    g5 = np.array([(i + 1 / 3, j + 1 / 3) for i in range(5) for j in range(5 - i)]) / 5
    W = np.stack([1 - g5.sum(1), g5[:, 0], g5[:, 1]], 1)
    n, k = len(tri), len(W)
    spots = np.einsum("kc,tcx->tkx", W, co[tri])
    face, spot = np.zeros((n, k), np.int64), spots.copy()
    for m in np.unique(mat):
        t, faces = skin.tree(skin.part, int(m), np.nonzero(skin.mat == m)[0])
        for i in np.nonzero(mat == m)[0]:
            for c in range(k):
                q, _n, f, _d = t.find_nearest(Vector(spots[i, c]))
                face[i, c], spot[i, c] = faces[f], q
    w = skin.bary_many(face.ravel(), spot.reshape(-1, 3))
    layer = {int(m): min(mats[m]["base"]["uv"], len(old) - 1) if mats[m]["base"] else 0 for m in np.unique(mat)}
    want = np.einsum("nc,ncx->nx", w, skin.uv[0][face.ravel()]).reshape(n, k, 2)
    truth = np.zeros((n, k, 3), np.float32)
    for m in np.unique(mat):
        at = np.nonzero(mat == m)[0]
        truth[at] = pics.look(mats[m], np.einsum("nc,ncx->nx", w, skin.uv[layer[m]][face.ravel()]).reshape(n, k, 2)[at])
    lab = skin.label[face]
    isle = np.array([v[np.argmax(c)] for v, c in (np.unique(r, return_counts=True) for r in lab)])
    same = lab == isle[:, None]
    # one group = the corners at one vertex, on one piece of the texture, that had the same position before
    key = np.column_stack([tri.ravel(), np.repeat(isle, 3), np.round(old[0] * 65536).astype(np.int64)])
    _, grp = np.unique(key, axis=0, return_inverse=True)
    grp = grp.reshape(-1)
    order = np.argsort(grp, kind="stable")
    groups = np.split(order, np.nonzero(np.diff(grp[order]))[0] + 1)
    pick, fixed = [], np.array([held[c].any() for c in groups])
    for corners, still in zip(groups, fixed):
        if still:
            pick.append(None)
            continue
        t3 = corners // 3
        t, faces = skin.tree(skin.isle, int(isle[t3[0]]), skin.members[int(isle[t3[0]])])
        p = Vector(co[tri[t3[0], corners[0] % 3]])
        q0, _n, k0, d = t.find_nearest(p)
        ok = same[t3]
        aim, best = want[t3][ok].mean(0), None
        # a seam has several right answers at one spot: take the one on this side
        for q, f in [(q, f) for q, _n, f, _d in t.find_nearest_range(p, d + 2e-5)] or [(q0, k0)]:
            f = faces[f]
            v = skin.bary(f, q)
            e = np.linalg.norm(v @ skin.uv[0][f] - aim)
            if best is None or e < best[0]:
                best = (e, f, v)
        pick.append(best[1:])
    was = [o.astype(np.float64) for o in old]
    cand = [o.copy() for o in was]
    for p, corners in zip(pick, groups):
        if p is None:
            continue
        f, v = p
        for l in range(len(old)):
            cand[l][corners] = v @ skin.uv[l][f]
    cur = [c.copy() for c in cand]

    def parts(uv, t):
        """(colour error, slip) of triangles t, all of one material."""
        m = int(mat[t[0]])
        x = np.einsum("kc,tcx->tkx", W, uv[0].reshape(-1, 3, 2)[t])
        y = x if layer[m] == 0 else np.einsum("kc,tcx->tkx", W, uv[layer[m]].reshape(-1, 3, 2)[t])
        return np.abs(pics.look(mats[m], y) - truth[t]).mean((1, 2)), (np.linalg.norm(x - want[t], axis=2) * same[t]).mean(1)

    def cost(t):
        c, e = parts(cur, t)
        return float((c + 0.03 * np.minimum(e / 0.02, 1)).sum())

    use, ask = ~fixed, ~fixed
    around = grp.reshape(-1, 3)
    for _ in range(4):
        todo, ask = np.nonzero(ask & ~fixed)[0], np.zeros(len(groups), bool)
        for g in todo:
            corners = groups[g]
            t3 = np.unique(corners // 3)
            now = cost(t3)
            other = was if use[g] else cand
            for l in range(len(old)):
                cur[l][corners] = other[l][corners]
            if cost(t3) < now - 1e-9:
                use[g] = not use[g]
                ask[around[t3].ravel()] = True
            else:
                back = cand if use[g] else was
                for l in range(len(old)):
                    cur[l][corners] = back[l][corners]
        if not ask.any():
            break
    c0 = c1 = e0 = e1 = 0.0
    for m in np.unique(mat):
        at = np.nonzero(mat == m)[0]
        (x, y), (z, v) = parts(was, at), parts(cur, at)
        c0, c1, e0, e1 = c0 + x.sum(), c1 + z.sum(), e0 + y.sum(), e1 + v.sum()
    for l, u in enumerate(me.uv_layers):
        a = whole[l].reshape(-1, 3, 2).copy()
        a[sub] = cur[l].reshape(-1, 3, 2)
        u.data.foreach_set("uv", a.astype(np.float32).ravel())
    log(f"textures put back in place: {n} of {len(all_tri)} triangles changed, {int(use.sum())} of {len(groups)} corners, colours off by {c0 / n * 100:.2f}% -> {c1 / n * 100:.2f}%, "
        f"slip {e0 / n * 2048:.1f} -> {e1 / n * 2048:.1f} pixels of 2048")
    return whole


def components(n, tri):
    p = np.arange(n)
    while True:  # label spreading: quick because it halves distances every round
        q = p.copy()
        m = np.minimum(np.minimum(q[tri[:, 0]], q[tri[:, 1]]), q[tri[:, 2]])
        for k in range(3):
            np.minimum.at(q, tri[:, k], m)
        q = q[q]
        if (q == p).all():
            return p
        p = q


def find_covered(obj, mats, take_out):
    """Marks skin that lies right under clothes ("under"), so it can be tucked in after the reduction. With
    take_out, removes what can never be seen: covered straight outwards within 3 cm and in every other
    direction within 15 cm, two rows of triangles in from the edge of the cover."""
    me = obj.data
    co, (tri, mat) = coords(me), triangles(me)
    ids = part_ids(obj)
    solid = np.array([mats[p]["alpha"] == "OPAQUE" for p in ids])[mat]
    comp = components(len(co), tri)[tri[:, 0]]
    if len(np.unique(comp)) < 2:
        return 0
    a, b, c = co[tri[:, 0]], co[tri[:, 1]], co[tri[:, 2]]
    nrm = np.cross(b - a, c - a)
    ln = np.linalg.norm(nrm, axis=1, keepdims=True)
    nrm = np.where(ln > 1e-12, nrm / np.maximum(ln, 1e-12), 0)
    mid = (a + b + c) / 3
    tree = BVHTree.FromPolygons(co.tolist(), tri.tolist())

    def under(i, d, far):
        o, left = Vector(mid[i]) + d * 4e-4, far
        for _ in range(4):
            _p, _n, k, t = tree.ray_cast(o, d, left)
            if k is None:
                return False
            if comp[k] != comp[i] and solid[k] and float(nrm[k] @ np.array(d)) > 0.05:
                return True
            left -= t + 1e-4
            if left <= 0:
                return False
            o = o + d * (t + 1e-4)
        return False

    ring = [(math.sin(t) * math.cos(p), math.sin(t) * math.sin(p), math.cos(t)) for t, n in ((0.6, 4), (1.15, 6)) for p in (2 * math.pi * k / n for k in range(n))]
    hid, near = np.zeros(len(tri), bool), np.zeros(len(tri), bool)
    for i in range(len(tri)):
        n = Vector(nrm[i])
        if n.length < 0.5 or not under(i, n, 0.03):
            continue
        near[i] = True
        if not take_out:
            continue
        q = Vector((0, 0, 1)).rotation_difference(n)
        hid[i] = all(under(i, q @ Vector(r), 0.15) for r in ring)
    bare = np.zeros(len(co), np.float32)
    bare[tri[~near].ravel()] = 1
    me.attributes.new("under", "FLOAT", "POINT").data.foreach_set("value", 1 - bare)
    for _ in range(2):
        open_v = np.zeros(len(co), bool)
        open_v[tri[~hid].ravel()] = True
        hid &= ~open_v[tri].any(1)
    delete_faces(obj, hid)
    log(f"covered skin: {int(hid.sum())} hidden triangles removed")
    return int(hid.sum())


def tuck_in(obj):
    """Simplified skin and simplified cloth no longer follow each other exactly; 4 mm keeps skin from poking through."""
    a = obj.data.attributes.get("under")
    if a is None:
        return
    n = len(obj.data.vertices)
    u, nor = np.empty(n, np.float32), np.empty(n * 3, np.float32)
    a.data.foreach_get("value", u)
    obj.data.vertices.foreach_get("normal", nor)
    co = coords(obj.data) - nor.reshape(-1, 3) * (0.004 * np.where(u > 0.6, 1, 0))[:, None]
    obj.data.vertices.foreach_set("co", co.ravel())
    obj.data.update()
    log(f"covered skin: {int((u > 0.6).sum())} vertices tucked in under clothes")


def count_export(obj):
    """Triangles and vertices per outfit part, close to how rig.parts() will split them: a triangle with a share of spine,
    arms or head goes with the body."""
    me = obj.data
    W, names = weight_table(obj)
    body = W[:, [i for i, n in enumerate(names) if n not in LEG_JOINTS]].sum(1) / np.maximum(W.sum(1), 1e-6) > rig.SPINE_SHARE
    tri, _ = triangles(me)
    leg = ~body[tri].any(1)
    nl = len(me.loops)
    uv, nor = np.empty(nl * 2, np.float32), np.empty(nl * 3, np.float32)
    me.uv_layers[0].data.foreach_get("uv", uv)
    me.corner_normals.foreach_get("vector", nor)
    key = np.concatenate([tri.ravel()[:, None].astype(np.float64), np.round(uv.reshape(-1, 2) * 4096), np.round(nor.reshape(-1, 3) * 1000)], 1)
    _, idx = np.unique(key, axis=0, return_inverse=True)
    idx = idx.reshape(-1, 3)
    P = np.empty((len(idx) and idx.max() + 1, 3))  # where each exported point is
    co = np.empty(len(me.vertices) * 3, np.float32)
    me.vertices.foreach_get("co", co)
    P[idx.ravel()] = co.reshape(-1, 3)[tri.ravel()]
    return dict(legs_t=int(leg.sum()), body_t=int((~leg).sum()), legs_v=len(np.unique(idx[leg])), body_v=len(np.unique(idx[~leg])),
                legs_b=rig.blocks(P, idx[leg])[1], body_b=rig.blocks(P, idx[~leg])[1])


def collapse(obj, mask, target):
    """Edge collapse among the masked vertices until the mesh has `target` faces. Weights, UVs and the swing
    attributes ride along."""
    n = len(obj.data.polygons)
    if target >= n or not mask.any():
        return
    g = obj.vertex_groups.new(name="_mask")
    g.add(np.nonzero(mask)[0].tolist(), 1.0, "REPLACE")
    d = obj.modifiers.new("_reduce", "DECIMATE")
    d.decimate_type, d.ratio, d.vertex_group, d.use_collapse_triangulate = "COLLAPSE", max(0.0, target / n), "_mask", True
    select([obj], obj)
    bpy.ops.object.modifier_apply(modifier=d.name)
    obj.vertex_groups.remove(obj.vertex_groups["_mask"])


def zones_of(v, obj, data, eye_mid, eye_gap):
    """A number per face: which outfit part it lands on and what it is (face, hands, tail, or its own part)."""
    me = obj.data
    W, names = weight_table(obj)
    dom = W.argmax(1)
    tri, mat = triangles(me)
    co = coords(me)
    body = W[:, [i for i, n in enumerate(names) if n not in LEG_JOINTS]].sum(1) / np.maximum(W.sum(1), 1e-6) > rig.SPINE_SHARE
    is_leg = ~body[tri].any(1)
    cls = 10 + mat
    hand = np.array([n in ("L_Hand", "R_Hand") for n in names])[dom]
    cls[hand[tri].all(1)] = 2
    hd = np.array([n == "Head" for n in names])[dom]
    if eye_mid is not None:
        r = min(max(1.7 * eye_gap, 0.07), 0.16)
        cls[(hd & (np.linalg.norm(co - eye_mid, axis=1) < r))[tri].all(1)] = 1
    tail = np.zeros(len(co), np.float32)
    tmp = np.empty(len(co), np.float32)
    for j, jt in enumerate(data["joints"]):
        a = me.attributes.get(f"spr_{j:03d}")
        if jt["kind"] == 0 and a is not None:
            a.data.foreach_get("value", tmp)
            tail += tmp
    cls[(tail >= 0.5)[tri].all(1)] = 3
    if me.attributes.get("twin"):  # the two sides of a doubled sheet would come through each other if each was simplified its own way
        t = np.empty(len(tri), np.int32)
        me.attributes["twin"].data.foreach_get("value", t)
        cls[(t > 0) & (cls != 1)] = 4
    return np.where(is_leg, 0, 1000) + cls


def set_zones(obj, z):
    a = obj.data.attributes.get("zone") or obj.data.attributes.new("zone", "INT", "FACE")
    a.data.foreach_set("value", z.astype(np.int32))


def get_zones(obj):
    z = np.empty(len(obj.data.polygons), np.int32)
    obj.data.attributes["zone"].data.foreach_get("value", z)
    return z


def vertex_mask(obj, faces):
    """Vertices owned by the chosen faces. A vertex between two zones belongs to the lower-numbered one."""
    tri, _ = triangles(obj.data)
    z = get_zones(obj)
    own = np.full(len(obj.data.vertices), 1 << 30)
    for k in range(3):
        np.minimum.at(own, tri[:, k], z)
    return np.isin(own, faces)


def reduce(v, obj, data, ids, job, eye_mid, eye_gap):
    """First a free run, to see where the shape itself wants its triangles. Then each zone gets its share,
    with the face, hands and tail favoured and the person's own settings applied."""
    set_zones(obj, zones_of(v, obj, data, eye_mid, eye_gap))
    z = get_zones(obj)
    before = count_export(obj)
    zs, F = np.unique(z, return_counts=True)
    F = dict(zip(zs.tolist(), F.tolist()))
    limit = {0: AIM["legs_t"], 1000: AIM["body_t"]}
    vroom = {0: AIM["legs_v"], 1000: AIM["body_v"]}
    detail = job.get("detail", {})
    original = obj.data.copy()
    for attempt in range(4):
        if attempt:
            old = obj.data
            obj.data = original.copy()
            bpy.data.meshes.remove(old)
        probe = obj.copy()
        probe.data = obj.data.copy()
        bpy.context.scene.collection.objects.link(probe)
        for reg in (0, 1000):
            mine = [q for q in F if q // 1000 * 1000 == reg]
            tot = sum(F[q] for q in mine)
            if tot > limit[reg]:
                collapse(probe, vertex_mask(probe, mine), len(probe.data.polygons) - (tot - limit[reg]))
        q, n = np.unique(get_zones(probe), return_counts=True)
        natural = dict(zip(q.tolist(), n.tolist()))
        pm = probe.data
        bpy.data.objects.remove(probe, do_unlink=True)
        bpy.data.meshes.remove(pm)
        goal = {}
        for reg in (0, 1000):
            mine = [q for q in F if q // 1000 * 1000 == reg]
            if sum(F[q] for q in mine) <= limit[reg]:
                goal.update({q: F[q] for q in mine})
                continue
            want = {}
            for q in mine:
                c = q % 1000
                w = max(natural.get(q, 0), 8)
                w *= {1: 1.6, 2: 1.15}.get(c, 1.0) * (float(detail.get(ids[c - 10], 1.0)) if c >= 10 else 1.0)
                if c == 3:
                    w = max(w, 500)  # enough rings along a tail for it to bend
                if c == 4 and F[q] < 0.25 * limit[reg]:
                    w = F[q] * 50  # stays whole as long as it isn't most of the avatar
                want[q] = max(w, min(F[q], 60))
            # share out: nobody gets more than they have, the rest is spread over the others
            free, room, k = dict(want), limit[reg], {}
            while free:
                f = room / sum(free.values())
                full = [q for q in free if free[q] * f >= F[q]]
                if not full:
                    k.update({q: free[q] * f for q in free})
                    break
                for q in full:
                    k[q] = F[q]
                    room -= F[q]
                    free.pop(q)
            goal.update({q: int(x) for q, x in k.items()})
        for q in sorted(F, key=lambda q: F[q]):
            if goal[q] < F[q]:
                now = int((get_zones(obj) == q).sum())
                if now > goal[q]:
                    collapse(obj, vertex_mask(obj, [q]), len(obj.data.polygons) - (now - goal[q]))
        c = count_export(obj)
        over = {0: max(c["legs_t"] / (AIM["legs_t"] + 40), c["legs_v"] / vroom[0], c["legs_b"] / AIM["legs_b"]),
                1000: max(c["body_t"] / (AIM["body_t"] + 40), c["body_v"] / vroom[1000], c["body_b"] / AIM["body_b"])}
        log(f"reduce, try {attempt + 1}: {c}")
        if max(over.values()) <= 1.0:
            break
        for r, x in over.items():
            if x > 1:
                limit[r] = int(min(limit[r], c["body_t" if r else "legs_t"]) / x * 0.985)
    else:
        raise VrmError("The avatar couldn't be made small enough for the game's outfit parts. Hide some parts and try again.")
    bpy.data.meshes.remove(original)
    return before, c


# ---------------------------------------------------------------- 4. run
def convert(job):
    out, target, opts = job["out"], job["target"], job["options"]
    os.makedirs(out, exist_ok=True)
    level = opts.get("detail_level", "full")
    AIM.clear()
    AIM.update(AIMS.get(level, AIMS["full"]))
    room = OWN[target] if level == "light" else FULL
    sk = json.load(open(job["skeleton"], encoding="utf8"))
    L = {k: Vector(p) for k, p in sk["bones"].items()}
    # A queued job owns a frozen mapping; a sidecar saved after queueing cannot change these bytes.
    v = Vrm(job["vrm"], rig_profile=job.get("rig_mapping"))
    v.shape_choice = shapes.choice(job.get("shapes"))
    if v.shape_choice:
        log(f"body sliders: {len(v.shape_choice)} set by hand")
    if v._rig_profile:
        log(f"rig mapping: {len(v._rig_profile['bones'])} explicit humanoid bones, {len(v._rig_profile['poses'])} expression roles; source hash verified")
    log(f"{os.path.basename(job['vrm'])}: VRM {v.version}, for {target}, detail: {level}")
    if job.get("swing_from"):
        n = v.borrow_springs(Vrm(job["swing_from"]))
        if n:
            log(f"swing settings: {n} chains taken from {os.path.basename(job['swing_from'])}")
        else:
            warn("borrow", "The second VRM's bones don't match this avatar's, so its swing settings weren't used.")
    if opts.get("auto_swing", True):
        n = v.add_auto_springs()
        if n:
            log(f"swing settings: {n} chains made up for parts that had none")
    v.set_chains(job.get("chains", {}))
    if level == "full" and opts.get("cloth", True) and v.hand_wings():  # their skin gets finer later on, which needs room
        AIM["body_t"] -= 6500
        AIM["body_b"] -= 7000
    fur = fur_choice.validated(job["fur"]) if job.get("fur") else None
    fur = fur if fur and fur["amount"] > 0 else None
    if fur:
        if level == "light":  # hairs need the room only full detail has
            room = FULL
            warn("fur_light", "Fur needs the mod's full detail, so this avatar isn't kept to the outfit's own size.")
        if not fur["coat"]:
            fur_tool.plan(AIM, fur["amount"])
    main, arms, meshes, host, face = import_model(v, job)
    H = {k: bone_name(i) for k, i in v.human.items() if bone_name(i) in main.data.bones}
    lost = [k for k in ("hips", "spine", "head") + tuple(s + b for s in ("left", "right") for b in ("UpperArm", "LowerArm", "Hand")) if k not in H]
    if lost:
        raise VrmError("These bones are missing from the skeleton: " + ", ".join(lost))
    legs = {s: [bone_name(i) for i in v.legs(side)[0]] for s, side in (("L", "left"), ("R", "right"))}
    log(f"legs: {v.legs('left')[1]} {[v.names[i] for i in v.legs('left')[0]]}")
    rest1 = {k: b for x in [*(x for x in arms if x is not main), main] for k, b in springs.capture(x).items()}
    step(11, "Joining the skeletons")
    merge_skeletons(v, main, arms, meshes, host, legs["L"] + legs["R"])
    arm = main
    tidy_bones(v, arm, meshes, H, legs)
    eyes = [np.array(rest1[bone_name(i)][:3, 3]) for i in v.eyes()]
    scale, mapped, rest5, wing_bones, line, fitrep = fit(v, arm, meshes, H, legs, L, job)

    rename = {b.name: mapped[b.name][1] if b.name in mapped else b.name for b in arm.data.bones}
    for b in list(arm.data.bones):
        b.name = "~" + b.name
    for m in meshes:
        for g in m.vertex_groups:
            if not g.name.startswith("~"):
                g.name = "~" + g.name
    for b in list(arm.data.bones):
        b.name = rename[b.name[1:]]
    for m in meshes:
        for g in m.vertex_groups:
            if g.name.startswith("~"):
                g.name = rename.get(g.name[1:], g.name[1:])
    wing_bones = {rename[n] for n in wing_bones}
    body = {e for _, e in mapped.values() if not e.startswith("SKEL_")}
    at = {e: np.array(L[g]) for g, e in mapped.values() if e in body}  # the game's place of each body joint

    step(26, "Finding tail, ears, hair, fingers and jaw")
    hand = springs.fingers(arm, meshes, rename, rest5, log) if opts.get("fingers", True) else []
    data = springs.prepare(v, arm, meshes, rename, body, rest1, rest5, scale, opts, log, warn, springs.MAX_JOINTS - len(hand))
    eye_mid = eye_gap = None
    if len(eyes) == 2:
        e = [springs.carry(rest1[bone_name(i)], rest5[bone_name(i)], scale, p) for i, p in zip(v.eyes(), eyes)]
        eye_mid, eye_gap = (e[0] + e[1]) / 2, float(np.linalg.norm(e[0] - e[1]))
    fold(arm, meshes, body, wing_bones)

    step(36, "Cleaning the mesh")
    obj = join(arm, meshes)
    ids = part_ids(obj)
    by_id = {p["id"]: p for p in v.parts}
    pics = atlas.Pictures(v, os.path.join(out, "tmp"), job.get("textures", {}), log, job.get("glows"))
    mats = {i: pics.material(by_id[i]["material"]) for i in ids}
    tri_in = {}
    for i, n in zip(*np.unique(triangles(obj.data)[1], return_counts=True)):
        tri_in[ids[i]] = int(n)
    cut_transparent(obj, pics, mats)
    c0 = count_export(obj)
    log(f"before simplifying: {c0}")
    fits = all(c0[k] <= AIM[k] for k in AIM)
    own_detail = any(abs(float(x) - 1) > 0.01 for x in job.get("detail", {}).values())
    hidden, co0, tri0 = 0, coords(obj.data), triangles(obj.data)[0]
    if fits:
        after, dev = c0, np.zeros(1)
        log("everything fits, so nothing is simplified" + ("; the detail settings of single parts have no effect" if own_detail else ""))
    else:
        if opts.get("hide_covered", True):
            step(42, "Removing skin hidden under clothes")
            hidden = find_covered(obj, mats, c0["legs_t"] > AIM["legs_t"] or c0["body_t"] > AIM["body_t"])
        skin = Skin(obj)
        co0, tri0 = skin.co, skin.tri
        step(48, "Simplifying to fit the game")
        n0 = len(obj.data.polygons)
        _, after = reduce(v, obj, data, ids, job, eye_mid, eye_gap)
        if len(obj.data.polygons) < n0:
            step(58, "Putting the textures back in place")
            before_uv = restore_uv(obj, skin, pics, {i: mats[p] for i, p in enumerate(ids)})
            now = count_export(obj)
            log(f"with the textures in place: {now}")
            if now["legs_v"] > AIM["legs_v"] or now["body_v"] > AIM["body_v"]:
                for u, a in zip(obj.data.uv_layers, before_uv):
                    u.data.foreach_set("uv", a.ravel())
                log("that needs more vertices than fit, so the textures stay as simplified")
        co1, tri1 = coords(obj.data), triangles(obj.data)[0]
        tree = BVHTree.FromPolygons(co1.tolist(), tri1.tolist())
        pick = np.random.default_rng(1).choice(np.unique(tri0), min(6000, len(np.unique(tri0))), replace=False)
        dev = np.array([tree.find_nearest(Vector(co0[i]))[3] or 0 for i in pick]) * 1000
        log(f"shape kept: {dev.mean():.2f} mm off on average, 99% within {np.percentile(dev, 99):.1f} mm")
        if dev.mean() > 0.3:
            tuck_in(obj)
        if dev.mean() > 1.8 or np.percentile(dev, 99) > 9:
            warn("heavy", "This avatar has far more detail than fits at this setting. Pick more detail, or hide parts you don't need, and the rest will look sharper.")
    tri_out = {ids[i]: int(n) for i, n in zip(*np.unique(triangles(obj.data)[1], return_counts=True))}

    if fur:
        ti, ma = triangles(obj.data)
        fur_from = fur_tool.prepare(ti, ma, ids, len(obj.data.vertices))
    step(64, "Painting the textures")
    W, names = weight_table(obj)
    on_head = W[:, names.index("Head")] > 0 if "Head" in names else np.zeros(len(W), bool)
    pic = atlas.build(v, obj, ids, mats, pics, out, opts, job.get("shine", {}), target, eye_mid, on_head, log, warn)

    step(76, "Writing the model")
    while len(obj.data.uv_layers) > 1:
        obj.data.uv_layers.remove(obj.data.uv_layers[-1])
    obj.data.attributes.new("_VID", "FLOAT", "POINT").data.foreach_set("value", np.arange(len(obj.data.vertices), dtype=np.float32))
    obj.modifiers.new("Armature", "ARMATURE").object = arm
    obj.parent = arm
    obj.matrix_parent_inverse = Matrix.Identity(4)
    arm.name = arm.data.name = "Rig"
    select([arm, obj], arm)
    glb = os.path.join(out, "model.glb")
    bpy.ops.export_scene.gltf(filepath=glb, export_format="GLB", use_selection=True, export_yup=True, export_skins=True, export_morph=False, export_attributes=True,
                              export_animations=False, export_influence_nb=4, export_materials="EXPORT", export_image_format="AUTO")
    a = rig.Avatar(glb, log)
    springs.attach(a, obj, data, hand, face, scale, log)

    step(80, "Fitting wings, elbows, knees and waist")
    solid = small.shapes(a)  # before the wing's skin gets finer: its new points would make the body look thicker
    if opts.get("cloth", True):
        legs_only = ~(a.D[:, [i for i, n in enumerate(a.names) if n not in LEG_JOINTS]].sum(1) > rig.SPINE_SHARE)[a.T].any(1)
        if level != "light":
            cloth.build(a, line, room["body_v"] - len(np.unique(a.T[~legs_only])) - 1500, room["body_t"] - int((~legs_only).sum()) - 150, log, room.get("body_b", 1 << 30) - 1500)
    if opts.get("arms", True):
        rig.forearms(a, at)
    if a.cloth:
        cloth.cut(a, at, log)
    if opts.get("joints", True):
        for n in ("Forearm", "Calf"):
            rig.hinge(a, at, n)
        rig.soften(a)
    if opts.get("twist", True):
        rig.rolls(a, at)
    rig.widen(a, rig.parts(a))
    a.save(glb, at)
    counts = check(a, glb, at, body, room)
    small.breathing(a, at, log)
    step(84, "Writing movement, face and fingers")
    for e in ("_springs", "_hands", "_faces", "_weight", "_cloth", "_fur"):
        if os.path.exists(os.path.join(out, f"model{e}.bin")):
            os.remove(os.path.join(out, f"model{e}.bin"))
    to = lambda e: os.path.join(out, "model" + e)
    if not data["joints"]:  # the mod only plays fingers and faces when there is a swing file, so it gets one with nothing on it
        data["joints"].append(dict(bone=None, kind=2, parent=-1, anchor="Head", head=at["Head"], tail=at["Head"] + [0, 0, 0.05], stiff=1.0, drag=1.0, gpow=0.0,
                                   gdir=np.zeros(3), hit=0.0, limit=0.02, pairs=[]))
        data["anchors"], a.S = ["Head"], np.zeros((len(a.P), 1))
    small.one_mover(a, log)
    fur_report = None
    if fur:
        fur_report = add_fur(v, a, at, fur, fur_from, by_id, mats, eye_mid, out, glb, log, float(opts.get("face_strength", 1.0)))
        if fur_report:
            counts = check(a, glb, at, body, room)
            step(84, "Writing movement, face and fingers")
    motion = small.springs(a, data, to("_springs.bin"), log)
    done = dict(fingers=len(hand) if hand and small.hands(a, to("_hands.bin"), log) else 0,
                face=small.faces(a, to("_faces.bin"), log, float(opts.get("face_strength", 1.0))) if a.faces else 0,
                weight=small.weight(data["joints"], solid, motion["bytes"], to("_weight.bin"), log, float(opts.get("tail_weight", 1.0)), float(opts.get("wing_weight", 1.0))))
    if a.cloth:
        arms3 = [c for s in "LR" for c in ((s + "_UpperArm", line[s][0], line[s][1], 0.042), (s + "_Forearm", line[s][1], line[s][2], 0.036))]
        done["cloth"] = small.cloth(a, solid, arms3, to("_cloth.bin"), log)
    bad = small.verify(out, "model", a)
    if bad:
        raise VrmError("A movement file failed its own check, so nothing was kept: " + "; ".join(bad))
    step(87, "Taking the picture for the character switch")
    portrait.make(a, out, opts, eye_mid, log)
    if opts.get("packed", True):
        step(91, "Packing the textures")
        pic["packed"] = atlas.pack(out, log)
    shutil.rmtree(os.path.join(out, "tmp"), ignore_errors=True)
    step(100, "Done")
    return dict(ok=True, target=target, level=level, seconds=round(time.time() - T0, 1), tris_before=sum(tri_in.values()), tris_after=len(a.T),
                legs=dict(tris=counts["legs_t"], room=room["legs_t"]), body=dict(tris=counts["body_t"], room=room["body_t"]), verts=counts, hidden_removed=hidden,
                parts=[dict(id=i, name=by_id[i]["name"], material=by_id[i]["material_name"], before=tri_in.get(i, 0), after=tri_out.get(i, 0)) for i in ids],
                shape_mm=dict(mean=round(float(dev.mean()), 2), p99=round(float(np.percentile(dev, 99)), 1)), fit=fitrep,
                swing=data["found"], eye_mid=None if eye_mid is None else [float(x) for x in eye_mid], motion=motion, features=done, textures=pic, warnings=WARN, **({"fur":fur_report} if fur_report else {}))


def add_fur(v, a, at, fur, fur_from, by_id, mats, eye_mid, out, glb, log, strength=1.0):
    """The hairs, and the model written again with them."""
    step(82, "Growing the fur")
    parts = [by_id[i] for i in fur_from["ids"]]
    kinds = {i: k for i, (_, k) in fur_choice.guess(v.parts, fur_choice.spread(v), fur_choice.on_tail(v)).items()}
    chosen = fur_choice.chosen(fur, v.parts, fur_choice.spread(v), fur_choice.on_tail(v))
    chosen = {p["id"]: chosen[p["id"]] for p in parts if p["id"] in chosen}
    to = os.path.join(out, "model_fur.bin")
    if os.path.exists(to):
        os.remove(to)
    if os.environ.get("STANDIN_FUR_DUMP"):  # tests: the skin before the hairs
        import pickle
        pickle.dump(dict(a={k: x for k, x in a.__dict__.items() if k != "log"}, at=at, src=fur_from, fur=fur, chosen=chosen, kinds=kinds, eye_mid=eye_mid), open(os.path.join(out, "before_fur.pickle"), "wb"))
    if fur["coat"]:
        import coat_grow
        try:
            n = coat_grow.grow(dict(a=a, at=at, src=fur_from, fur=fur, chosen=chosen, kinds=kinds, eye_mid=eye_mid, manes=fur_choice.manes(v.parts)), os.path.join(out, "model.tex"), os.path.join(out, "coat_hairs.npz"),
                               int(coat_grow.MOST * fur["amount"] / 100), strength, log)
        except fur_choice.FurError as e:
            raise VrmError(str(e)) from e
        return dict(coat=n)
    try:
        rep = fur_tool.grow(a, at, fur_from, fur, chosen, fur_from["ids"], kinds, eye_mid, os.path.join(out, "model.tex"), log, warn)
    except fur_choice.FurError as e:
        raise VrmError(str(e)) from e
    if rep:
        a.save(glb, at)
        fur_tool.write(to, a, rep)
        if os.environ.get("STANDIN_FUR_DUMP"):
            np.savez(os.path.join(out, "fur_roots.npz"), corners=a.roots[0], shares=a.roots[1])
    return rep


def check(a, glb, at, body, room):
    """Reads the finished file back and holds it against the mod's limits."""
    b, bad = rig.Avatar(glb), []
    b.J, b.W, _ = rig.top4(b.D)
    want = set(body) | ({f"{s}_ForearmRoll{x}" for s in "LR" for x in "AB"} if "L_ForearmRollA" in a.names else set())
    if set(b.names) != want:
        bad.append(f"joints differ: {sorted(set(b.names) ^ want)}")
    M = b.view(b.js["skins"][0]["inverseBindMatrices"]).reshape(-1, 4, 4).astype(float)
    worst = 0.0
    for n, m in zip(b.names, M):
        w = np.linalg.inv(m.T)
        if n in at:
            worst = max(worst, float(np.linalg.norm(np.array([w[0, 3], -w[2, 3], w[1, 3]]) - at[n])))
    if worst > 0.002:
        bad.append(f"a joint is {worst * 1000:.1f} mm off the game's")
    if not np.abs(b.W.sum(1) - 1).max() <= 0.01:  # this way round it also catches shares that aren't numbers
        bad.append("weights don't add up to 1")
    if not (np.isfinite(b.P).all() and np.isfinite(b.N).all() and np.isfinite(b.UV).all()):
        bad.append("a vertex has no position")
    if len(b.P) != len(a.P) or not np.abs(b.P - a.P).max() <= 1e-5:
        bad.append("the points came out in another order")
    leg = rig.rule(b)
    lj = np.array([n in LEG_JOINTS for n in b.names])
    low = np.array([n[2:] in ("Calf", "Foot") for n in b.names])
    has = lambda t, k: (np.where(k[b.J], b.W, 0).sum(1)[b.T[t]].max(1) > 0.012).sum() if t.any() else 0
    if has(leg, ~lj):
        bad.append(f"{has(leg, ~lj)} triangles of the legs follow a bone the legs don't have")
    if has(~leg, low):
        bad.append(f"{has(~leg, low)} triangles of the body follow a bone the body doesn't have")
    c = dict(legs_t=int(leg.sum()), body_t=int((~leg).sum()), legs_v=len(np.unique(b.T[leg])), body_v=len(np.unique(b.T[~leg])),
             legs_b=rig.blocks(b.P, b.T[leg])[1], body_b=rig.blocks(b.P, b.T[~leg])[1])
    over = [f"{k} {c[k]} of {room[k]}" for k in c if c[k] > room.get(k, c[k])]
    if over:
        bad.append("too much detail: " + ", ".join(over))
    bad += rig.refused(glb)
    log(f"check: {len(b.names)} joints within {worst * 1000:.2f} mm, {c}")
    if bad:
        raise VrmError("The finished model failed its own check, so it was not kept: " + "; ".join(sorted(set(bad))))
    return c


if __name__ == "__main__":
    job = json.load(open(sys.argv[sys.argv.index("--") + 1], encoding="utf8"))
    rep = None
    try:
        rep = convert(job)
    except VrmError as e:
        rep = dict(ok=False, error=str(e), warnings=WARN)
    except Exception as e:  # noqa: BLE001  the app shows this; the log has the details
        log(traceback.format_exc())
        rep = dict(ok=False, error="Something in this avatar tripped up the converter: " + (str(e).strip().splitlines() or ["unknown"])[-1], unexpected=True, warnings=WARN)
    os.makedirs(job["out"], exist_ok=True)
    with open(os.path.join(job["out"], "log.txt"), "w", encoding="utf8") as f:
        f.write("\n".join(LOG) + "\n")
    with open(os.path.join(job["out"], "report.json"), "w", encoding="utf8") as f:
        json.dump(rep, f, indent=1, default=float)
    print("@@DONE" if rep["ok"] else "@@FAIL " + rep["error"], flush=True)
