"""Makes arms or legs the game character's length, so hands reach the things they hold and feet reach the
ground. Runs in the game's pose, before the joints are placed.

Per side, with top T, middle M and end E: the upper segment stretches along its own direction from T, the
lower one moves with M and stretches along its own, and the hand or foot moves as a whole. Torso, neck and
head never change and nothing is scaled up or down.
"""
import bpy
from mathutils import Vector

SHRINK_FROM = 0.06  # m: a limb is only shortened when it is this much too long


def stretch(arm, meshes, limbs, L, log):
    """limbs: [(what, (top, middle, end) bones, (top, middle, end) game bones)]. Returns the largest change in m."""
    bones = arm.data.bones
    plans, most = [], 0.0
    for what, (a, b, c), (ga, gb, gc) in limbs:
        A, B, C = (arm.matrix_world @ bones[n].head_local for n in (a, b, c))
        l1, l2 = (B - A).length, (C - B).length
        if min(l1, l2) < 1e-3:
            continue
        e1, e2 = (L[gb] - L[ga]).length - l1, (L[gc] - L[gb]).length - l2
        e1, e2 = (e if e > 0 or e < -SHRINK_FROM else 0.0 for e in (e1, e2))
        end = {c} | {x.name for x in bones[c].children_recursive}
        low = ({b} | {x.name for x in bones[b].children_recursive}) - end
        top = ({a} | {x.name for x in bones[a].children_recursive}) - end - low
        plans.append((A, B, l1, l2, e1, e2, (B - A).normalized(), (C - B).normalized(), top, low, end))
        most = max(most, abs(e1), abs(e2))
        log(f"{what}: upper {l1 * 100:.1f} -> {(l1 + e1) * 100:.1f} cm, lower {l2 * 100:.1f} -> {(l2 + e2) * 100:.1f} cm")
    if most == 0:
        return 0.0
    part = {}
    for k, pl in enumerate(plans):
        for z in (8, 9, 10):
            for n in pl[z]:
                part[n] = (k, z)

    def shift(bone, p):
        if bone not in part:
            return None
        k, z = part[bone]
        A, B, l1, l2, e1, e2, u1, u2 = plans[k][:8]
        if z == 8:
            return u1 * (e1 * min(max((p - A).dot(u1) / l1, 0.0), 1.0))
        if z == 9:
            return u1 * e1 + u2 * (e2 * min(max((p - B).dot(u2) / l2, 0.0), 1.0))
        return u1 * e1 + u2 * e2

    move(arm, meshes, shift)
    return most


def soles(arm, meshes, foot):
    """The lowest point of a foot (world height), without stray points; None when nothing hangs on it."""
    own = {foot} | {b.name for b in arm.data.bones[foot].children_recursive}
    zs = []
    for m in meshes:
        names, mw = {g.index: g.name for g in m.vertex_groups}, m.matrix_world
        for v in m.data.vertices:
            tot = sum(g.weight for g in v.groups)
            if tot > 0 and sum(g.weight for g in v.groups if names.get(g.group) in own) > 0.5 * tot:
                zs.append((mw @ v.co).z)
    zs.sort()
    return zs[len(zs) // 200] if len(zs) >= 8 else None


def legs(arm, meshes, sides, L, how, log):
    """Knees onto the game's knees, feet over the game's with the soles on the ground. The game bends the legs at its own
    knees, so a knee that sits higher or lower than those breaks open; animal legs often have a short thigh and a long rest.
    The change grows evenly from the hip to the knee and from there to the foot; feet move as a whole.
    sides: {"L": (thigh, calf, foot) bones}; how: auto, on or off. Returns (largest change in m, how far off it was)."""
    bones, plans, off = arm.data.bones, {}, 0.0
    for s, (a, b, c) in sides.items():
        A, B, C = (arm.matrix_world @ bones[n].head_local for n in (a, b, c))
        if min((B - A).length, (C - B).length) < 1e-3:
            continue
        ground, low = L[f"PH_{s}_Foot"].z, soles(arm, meshes, c)
        G = L[f"SKEL_{s}_Foot"]
        to = Vector((G.x, G.y, C.z + (ground - low) if low is not None else G.z))
        k, f = L[f"SKEL_{s}_Calf"] - B, to - C
        off = max(off, k.length, abs(f.z), 0.5 * f.length)
        end = {c} | {x.name for x in bones[c].children_recursive}
        shin = ({b} | {x.name for x in bones[b].children_recursive}) - end
        top = ({a} | {x.name for x in bones[a].children_recursive}) - end - shin
        plans[s] = (A, B, B - A, C - B, k, f, top, shin, end)
        log(f"{'left' if s == 'L' else 'right'} leg: knee {k.length * 100:.1f} cm from the game's ({k.z * 100:+.1f} up), sole {0 if low is None else (low - ground) * 100:+.1f} cm over the ground")
    if not plans or how == "off" or (how == "auto" and off < 0.02):
        return 0.0, off
    part = {n: (s, z) for s, pl in plans.items() for z in (6, 7, 8) for n in pl[z]}
    share = lambda p, o, d: min(max((p - o).dot(d) / d.length_squared, 0.0), 1.0)

    def shift(bone, p):
        if bone not in part:
            return None
        s, z = part[bone]
        A, B, u, v, k, f = plans[s][:6]
        if z == 6:
            return k * share(p, A, u)
        return k + (f - k) * share(p, B, v) if z == 7 else f

    move(arm, meshes, shift)
    return max(max(pl[4].length, pl[5].length) for pl in plans.values()), off


def move(arm, meshes, shift):
    """Moves skin and bones by shift(bone, place), which gives a vector or None. Skin goes by its shares of the bones."""
    for m in meshes:
        mw, inv = m.matrix_world, m.matrix_world.inverted()
        names = {vg.index: vg.name for vg in m.vertex_groups}
        for v in m.data.vertices:
            p = mw @ v.co
            tot, ws, hit = Vector((0, 0, 0)), 0.0, False
            for g in v.groups:
                if g.weight > 0:
                    ws += g.weight
                    d = shift(names.get(g.group), p)
                    if d is not None:
                        tot += d * g.weight
                        hit = True
            if hit and ws > 0:
                v.co = inv @ (p + tot / ws)
    bpy.context.view_layer.objects.active = arm
    bpy.ops.object.mode_set(mode="EDIT")
    inv = arm.matrix_world.inverted()
    for e in arm.data.edit_bones:
        ends = [(k, arm.matrix_world @ getattr(e, k)) for k in ("head", "tail")]
        for k, p in ends:
            d = shift(e.name, p)
            if d is not None:
                setattr(e, k, inv @ (p + d))
    bpy.ops.object.mode_set(mode="OBJECT")
