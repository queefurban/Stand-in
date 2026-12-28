"""How the avatar stands before it is fitted: wings folded or spread, tail and ears turned, thumbs brought to the palm,
and the hands moved to where the game holds things. Runs in Blender.
"""
import math

import bpy
import numpy as np
from mathutils import Matrix, Vector

import limbs

# Wings that hang on the wrists are spread flat in a T-pose. Resting look, first to last wing finger:
# degrees out from straight down, degrees back.
WING_FAN = ((47, 15), (25, 60))
FINGER = 0.009  # m: how thick the game character's own fingers are, middle to skin


def turn(pb, R, size=1.0):
    h = pb.head.copy()
    pb.matrix = Matrix.Translation(h) @ R.to_4x4() @ Matrix.Scale(size, 4) @ Matrix.Translation(-h) @ pb.matrix
    bpy.context.view_layer.update()


def wrist_wings(arm, H, mapped, opts, log):
    """Wing fingers that grow from the wrists: long chains under a hand that aren't the hand's own fingers."""
    pose, out = arm.pose.bones, set()
    more, back, size = float(opts.get("wing_spread", 0)), float(opts.get("wing_back", 0)), float(opts.get("wing_size", 1.0))
    for side in ("left", "right"):
        chains = []
        for b in arm.data.bones[H[side + "Hand"]].children_recursive:
            if b.name in mapped or (b.parent.name != H[side + "Hand"] and b.parent.name not in mapped):
                continue
            ch = [b]
            while ch[-1].children:
                ch.append(max(ch[-1].children, key=lambda c: c.length + sum(k.length for k in c.children_recursive)))
            if (ch[-1].tail_local - ch[0].head_local).length > 0.35:
                chains.append([c.name for c in ch])
                out |= {b.name} | {c.name for c in b.children_recursive}
        if len(chains) < 2:
            continue
        sx = 1.0 if side == "left" else -1.0
        # front to back: the leading wing finger points most forward (or most outward) in the T-pose
        chains.sort(key=lambda c: math.atan2(pose[c[-1]].tail.y - pose[c[0]].head.y, (pose[c[-1]].tail.x - pose[c[0]].head.x) * sx))
        for i, ch in enumerate(chains):
            t = i / (len(chains) - 1)
            o, b = (math.radians(min(max(p + (q - p) * t + x, 0), 88)) for p, q, x in zip(*WING_FAN, (more, back)))
            dst = Vector((sx * math.sin(o) * math.cos(b), math.sin(b), -math.cos(o) * math.cos(b))).normalized()
            for k, n in enumerate(ch):
                pb = pose[n]
                h = pb.head.copy()
                src = ((pose[ch[k + 1]].head if k + 1 < len(ch) else pb.tail) - h).normalized()
                turn(pb, src.rotation_difference(dst).to_matrix(), size if k == 0 else 1.0)
    if out:
        log(f"wings on the arms: {len(out)} bones, folded down and back" + (f", {size * 100:.0f} % of their size" if size != 1 else ""))
    return out


def back_wings(arm, roots, mapped, opts, log):
    """Wings that grow from the back: the person's own spread, height and size. roots: first bones of the wing chains."""
    more, up, size = float(opts.get("wing_spread", 0)), float(opts.get("wing_back", 0)), float(opts.get("wing_size", 1.0))
    pose, tops = arm.pose.bones, []
    for n in roots:
        b = arm.data.bones.get(n)
        if b is None:
            continue
        while b.parent is not None and b.parent.name not in mapped and abs(b.parent.head_local.x) > 0.01:
            b = b.parent
        if b.name not in tops:
            tops.append(b.name)
    tops = [n for n in tops if not any(p.name in tops for p in arm.data.bones[n].parent_recursive)]
    if not tops or (more == 0 and up == 0 and size == 1.0):
        return
    for n in tops:
        s = 1.0 if arm.data.bones[n].head_local.x + arm.data.bones[n].tail_local.x >= 0 else -1.0
        turn(pose[n], Matrix.Rotation(-s * math.radians(up), 3, "Y") @ Matrix.Rotation(-s * math.radians(more), 3, "Z"), size)
    log(f"wings on the back: {len(tops)} turned by {more:.0f} degrees out and {up:.0f} up, {size * 100:.0f} % of their size")


def tilt(arm, roots, degrees, what, log):
    """Turns chains around the line across the body. A tail goes up with a positive angle, ears forward."""
    names = [n for n in roots if n in arm.pose.bones]
    names = [n for n in names if not any(p.name in names for p in arm.data.bones[n].parent_recursive)]
    if names and degrees:
        for n in names:
            turn(arm.pose.bones[n], Matrix.Rotation(math.radians(degrees), 3, "X"))
        log(f"{what}: {len(names)} turned by {degrees:.0f} degrees")


def thumbs(arm, H, mapped, L, opts, log):
    """A thumb that starts further from the palm than the game's stands beside a held phone instead of on it. It is turned
    at its first joint so that its end comes where the game's is, by 25 degrees at most, plus the person's own setting."""
    pose, ours = arm.pose.bones, {g: b for b, (g, _) in mapped.items()}
    extra = float(opts.get("thumb", 0))
    for s in "LR":
        ch = [ours.get(f"SKEL_{s}_Finger0{i}") for i in range(3)]
        ch = [c for c in ch if c]
        rest = [(g, b) for g, b in ours.items() if g.startswith(f"SKEL_{s}_Finger") and "_Finger0" not in g]
        if len(ch) < 2 or len(rest) < 3:
            continue
        shift = sum(((L[g] - pose[b].head) for g, b in rest), Vector()) / len(rest)  # where the hand goes as a whole
        root, tip = pose[ch[0]].head.copy(), pose[ch[-1]].head.copy()
        game = next(f"SKEL_{s}_Finger0{i}" for i in (2, 1) if ours.get(f"SKEL_{s}_Finger0{i}") == ch[-1])
        a, b = (tip - root), (L[game] - shift - root)
        if min(a.length, b.length) < 0.01:
            continue
        q = a.rotation_difference(b)
        g = math.degrees(q.angle)
        if g > 6 and opts.get("hand_fit", True):
            turn(pose[ch[0]], Matrix.Rotation(math.radians(min(g, 25)), 3, q.axis))
        if extra:
            palm = -back_of(s)
            d = (pose[ch[-1]].head - pose[ch[0]].head).normalized()
            ax = d.cross(palm)
            if ax.length > 0.1:
                for c in ch:
                    turn(pose[c], Matrix.Rotation(math.radians(extra / len(ch)), 3, ax.normalized()))
        log(f"{s} thumb: {min(g, 25) if g > 6 else 0:.0f} degrees towards the game's" + (f", {extra:.0f} more by hand" if extra else ""))


def back_of(s):
    """The way out of the back of the game character's hand at rest."""
    return Vector((0.97 if s == "L" else -0.97, 0.25, 0.03)).normalized()


def thickness(arm, meshes, names):
    """How far the skin of these finger bones is from their middle, in m (the middle case)."""
    got, bones = [], arm.data.bones
    for m in meshes:
        idx = {g.index: g.name for g in m.vertex_groups if g.name in names}
        if not idx:
            continue
        for v in m.data.vertices:
            for g in v.groups:
                n = idx.get(g.group)
                if n and g.weight > 0.6:
                    a, b = (arm.matrix_world @ q for q in (bones[n].head_local, bones[n].tail_local))
                    kids = [c for c in bones[n].children if c.name in names]
                    b = arm.matrix_world @ kids[0].head_local if kids else b
                    p, d = m.matrix_world @ v.co, (b - a)
                    if d.length > 1e-4:
                        t = (p - a).dot(d) / d.length_squared
                        if 0.1 < t < 0.9:
                            got.append((p - a - d * t).length)
    return float(np.median(got)) if len(got) > 20 else FINGER


def fit_hands(arm, meshes, mapped, H, L, opts, log, warn, most=0.09):
    """The game places phones, guns and wheels by its own character's palm. Each hand moves as one piece so that its
    finger joints lie on the game's on average, and out by as much as its fingers are thicker. The forearm takes it up as
    one straight piece from the elbow on."""
    bones, ours, plans = arm.data.bones, {g: b for b, (g, _) in mapped.items()}, []
    for s, side in (("L", "left"), ("R", "right")):
        f = {g: b for g, b in ours.items() if g.startswith(f"SKEL_{s}_Finger")}
        thick = thickness(arm, meshes, {b for g, b in f.items() if "_Finger0" not in g}) if f else FINGER
        palm = opts.get("palm", "auto")
        palm = min(max((thick - FINGER) * 1.6, 0), 0.025) if palm == "auto" else float(palm) / 100
        if len(f) < 4:  # mittens and simple hands: by the wrist
            f = {f"SKEL_{s}_Hand": H[side + "Hand"]}
        d = sum((L[g] - arm.matrix_world @ bones[b].head_local for g, b in f.items()), Vector()) / len(f) + back_of(s) * palm
        if d.length > most:
            warn("hands", f"The hands are {d.length * 100:.0f} cm from where the game holds things, more than can be moved. Phones and guns may sit beside them.")
            d *= most / d.length
        E, W = (arm.matrix_world @ bones[H[side + n]].head_local for n in ("LowerArm", "Hand"))
        hand = {H[side + "Hand"]} | {c.name for c in bones[H[side + "Hand"]].children_recursive}
        fore = ({H[side + "LowerArm"]} | {c.name for c in bones[H[side + "LowerArm"]].children_recursive}) - hand
        plans.append((d, E, (W - E).normalized(), (W - E).length, fore, hand))
        log(f"{side} hand: moved {d.length * 100:.1f} cm to where the game holds things; fingers {thick * 100:.1f} cm thick, so {palm * 100:.1f} cm of that is room for them")
    if not plans:
        return

    def shift(bone, p):
        for d, E, u, ln, fore, hand in plans:
            if bone in hand:
                return d
            if bone in fore:
                return d * min(max((p - E).dot(u) / ln, 0.0), 1.0)
        return None

    limbs.move(arm, meshes, shift)


def fit_shoulders(arm, meshes, H, L, opts, log, warn, free=0.06):
    """The arms turn around the game character's shoulders. On an avatar with much narrower or lower ones they would come
    off when it raises them, so each arm moves towards the game's place as one piece; skin on the shoulder bone goes along
    in between. By itself only what is more than `free` off is closed; the person can close more."""
    bones, plans = arm.data.bones, []
    for s, side in (("L", "left"), ("R", "right")):
        A = arm.matrix_world @ bones[H[side + "UpperArm"]].head_local
        d = L[f"SKEL_{s}_UpperArm"] - A
        k = opts.get("shoulders", "auto")
        k = max(0.0, 1 - free / max(d.length, 1e-6)) if k == "auto" else float(k) / 100
        if k <= 0.02:
            continue
        top = {H[side + "UpperArm"]} | {c.name for c in bones[H[side + "UpperArm"]].children_recursive}
        c = H.get(side + "Shoulder")
        mid = ({c} | {b.name for b in bones[c].children_recursive}) - top if c else set()
        C = arm.matrix_world @ bones[c].head_local if c else A
        plans.append((d * k, C, (A - C).normalized(), max((A - C).length, 1e-3), top, mid))
        log(f"{side} shoulder: {d.length * 100:.1f} cm from the game's, moved by {d.length * k * 100:.1f}")
    if not plans:
        return
    if max(p[0].length for p in plans) > 0.045:
        warn("shoulders", f"The shoulders were moved by {max(p[0].length for p in plans) * 100:.0f} cm, because this avatar's are much narrower than the game character's. Without it the arms would come off when they are raised. You can change this under Body.")

    def shift(bone, p):
        for d, C, u, ln, top, mid in plans:
            if bone in top:
                return d
            if bone in mid:
                return d * min(max((p - C).dot(u) / ln, 0.0), 1.0)
        return None

    limbs.move(arm, meshes, shift)
