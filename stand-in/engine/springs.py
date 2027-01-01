"""Swinging parts (tail, ears, hair, cloth), the talking jaw, eye movement and blinking.

The fitted model only has the game's body joints, so none of these can be bones in it. They go in small files next
to it, which the mod plays at run time (small.py writes them). This module picks the chains and finger joints, places
them on the fitted avatar and keeps every vertex's share of them as mesh attributes until the model is exported.
"""
import math

import bpy
import numpy as np

from vrm_prep import KIND_NAMES, bone_name

REST_MARGIN = 0.005      # m left free between a resting tail and a collider
ANCHOR_SHARE_MIN = 0.01  # a swing only makes sense on vertices the game moves with the chain's own body joint
STIFF_SKIP = 6.0         # chains this stiff barely move (wing membranes); they'd only cost time
MAX_JOINTS = 250         # the mod takes 254 joints, fingers included
LONG, LONG_BEND = 2.0, 170  # metres, and degrees over the whole length
HAIR_HUB, HAIR_BEND, LONG_HAIR = 5, (18, 28, 40), 0.25   # degrees, and metres from where a strand is long hair
WRIST_WING = dict(pull=(0.10, 0.08, 0.07), drag=0.28, limit=(30, 28, 28))  # soft enough to fold, first to third joint
GROUPS = {0: "tail", 1: "ears", 2: "hair", 3: "hair", 4: "wings"}  # whose softness setting a chain follows
JAW_OPEN = math.radians(14)


def gl_to_bl(p):
    return np.array([p[0], -p[2], p[1]], float)


def capture(arm):
    return {b.name: np.array(b.matrix_local) for b in arm.data.bones}


def carry(b1, b5, scale, p):
    """A point fixed to a bone in the T-pose, where it is after scaling and re-posing."""
    return b5[:3, 3] + b5[:3, :3] @ (scale * (b1[:3, :3].T @ (np.asarray(p, float) - b1[:3, 3])))


def seg_dist(p, a, b):
    ab = b - a
    t = float(np.clip(np.dot(p - a, ab) / max(float(np.dot(ab, ab)), 1e-12), 0.0, 1.0))
    return float(np.linalg.norm(p - (a + t * ab)))


def shape_offsets(meshes, binds, attr, log, what):
    """Stores how far each vertex moves with a face shape, before the shapes are dropped."""
    n = 0
    for m in meshes:
        ks = m.data.shape_keys
        mine = [(f"k{t:04d}", w) for mi, t, w in binds if m.data.name.split(".")[0] == f"m{mi:03d}"]
        mine = [(ks.key_blocks[k], w) for k, w in mine if ks and k in ks.key_blocks]
        if not mine:
            continue

        def world():
            ev = m.evaluated_get(bpy.context.evaluated_depsgraph_get())
            me = ev.to_mesh()
            co = np.empty(len(me.vertices) * 3, np.float32)
            me.vertices.foreach_get("co", co)
            ev.to_mesh_clear()
            M = np.array(m.matrix_world)
            return co.reshape(-1, 3) @ M[:3, :3].T + M[:3, 3]

        old = [k.value for k, _ in mine]
        for k, _ in mine:
            k.value = 0.0
        a = world()
        for k, w in mine:
            k.slider_max = max(1.0, w)
            k.value = w
        b = world()
        for (k, _), v in zip(mine, old):
            k.value = v
        if len(a) != len(m.data.vertices):
            continue
        at = m.data.attributes.new(attr, "FLOAT_VECTOR", "POINT")
        at.data.foreach_set("vector", (b - a).astype(np.float32).ravel())
        n += int((np.linalg.norm(b - a, axis=1) > 1e-5).sum())
    log(f"{what}: {n} vertices move" if n else f"{what}: this avatar has no shape for it")
    return n


def face_shapes(meshes, v, log):
    """Keeps every face movement as attributes fc_##. Two halves of one shape share theirs."""
    import io
    seen, out = {}, []
    quiet = io.StringIO()
    for name, binds, half in v.face:
        key = tuple(sorted((m, t, float(w)) for m, t, w in binds))
        if key not in seen:
            seen[key] = f"fc_{len(seen):02d}" if shape_offsets(meshes, binds, f"fc_{len(seen):02d}", lambda s: quiet.write(s), name) else None
        if seen[key]:
            out.append((name, seen[key], half))
    log(f"face: {len(out)} movements" + (": " + ", ".join(n for n, _, _ in out) if out else ""))
    return out


def feel(c, js, opts, by_hand):
    """How a chain's joints move: the avatar's own numbers, or the ones that suit wings on the wrists, made softer or
    stiffer by the person's settings."""
    soft = float(opts.get(GROUPS[c["kind"]] + "_soft", 1.0)) * c.get("soft", 1.0)
    out = []
    for i, j in enumerate(js):
        st, dr, gp, lim = j["stiff"], j["drag"], j["gpow"], j["limit"]
        if by_hand:
            e = min(i, 2)
            st, dr, gp, lim = WRIST_WING["pull"][e], WRIST_WING["drag"], 0.0, math.radians(WRIST_WING["limit"][e])
        out.append((st / soft, min(dr * soft ** -0.3, 1.0), gp, min(lim * soft ** 0.5, 2.8) if lim > 0 else lim))
    return out


def keep_on(joints, soft):
    """Hair must not lift off the head like a wig. A joint that several strands hang on carries the whole head of hair (or a
    whole mane): it only gives a little. On head and neck a strand bends least where it grows and most at its tip; long
    hair keeps its own swing below the first joint. joints: parents first, each with its parent's number."""
    hair = [j["kind"] in (2, 3) and j.get("tail") is not None and j.get("head") is not None for j in joints]
    size = [float(np.linalg.norm(np.asarray(j["tail"]) - j["head"])) if h else 0.0 for j, h in zip(joints, hair)]
    kids, below = [0] * len(joints), size[:]
    for n in range(len(joints) - 1, -1, -1):
        p = joints[n]["parent"]
        if hair[n] and p >= 0:
            kids[p] += 1
            below[p] = max(below[p], size[p] + below[n])
    nth, long_ = {}, {}
    for n, j in enumerate(joints):
        if not hair[n]:
            continue
        p = j["parent"]
        if kids[n] > 1:
            nth[n], most = 0, HAIR_HUB
        else:
            nth[n] = nth.get(p, 0) + 1
            long_[n] = long_[p] if nth[n] > 1 else below[n] > LONG_HAIR
            if j["anchor"] not in ("Head", "Neck0") or (long_[n] and nth[n] > 1):
                continue
            most = HAIR_BEND[min(nth[n], len(HAIR_BEND)) - 1]
        most = math.radians(most) * (soft[j["chain"]] if j["chain"] < len(soft) else 1.0) ** 0.5
        j["limit"] = min(j["limit"] or most, most)


def prepare(v, arm, meshes, rename, body, rest1, rest5, scale, opts, log, warn, most=MAX_JOINTS):
    """Picks the chains, places their joints and stores each vertex's share as mesh attributes spr_###."""
    pos = lambda i: gl_to_bl(v.pos(i))
    alive = lambda i: bone_name(i) in rest1 and bone_name(i) in rest5

    def place(i, p=None):
        a = i
        while a is not None and not alive(a):
            a = v.parent.get(a)
        if a is None:
            return None
        return carry(rest1[bone_name(a)], rest5[bone_name(a)], scale, pos(i) if p is None else p)

    toes = set().union(*(set(v.subtree(v.legs(s)[0][2])) for s in ("left", "right")))
    spine_line = {v.human["hips"], *v.ancestors(v.human["hips"])}
    chains, skipped = [], {}
    for c in sorted(v.springs, key=lambda c: -v.total[c["joints"][0]["node"]]) if opts.get("springs", True) else []:
        js = c["joints"]
        root = js[0]["node"]
        why = None
        if root in toes:
            why = "toes"
        elif (c.get("center") is not None and c["center"] not in spine_line) or c.get("lost_center"):
            why = "follows another bone"
        elif np.mean([j["stiff"] for j in js]) >= STIFF_SKIP and c["kind"] != 4 and c.get("how") != "own":
            why = "too stiff to move"
        js = [j for j in js if rename.get(bone_name(j["node"])) and rename[bone_name(j["node"])] not in body and v.total[j["node"]] > 0]
        if not why and not js:
            why = "moves nothing visible"
        if not why and sum(len(x[1]) for x in chains) + len(js) > most:
            why = "too many swinging joints"
        if why:
            skipped[why] = skipped.get(why, 0) + 1
            continue
        chains.append((c, js))
    if skipped.get("too many swinging joints"):
        warn("swing_limit", f"{skipped['too many swinging joints']} small swinging chains were left still: the game mod allows {most} swinging joints.")

    joints, by_bone = [], {}
    hands = {v.human[s + "Hand"] for s in ("left", "right")}
    for ci, (c, js) in enumerate(chains):
        on_wrist = c["kind"] == 4 and bool(hands & set(v.ancestors(js[0]["node"])))
        for j, (stiff, drag, gpow, limit) in zip(js, feel(c, js, opts, on_wrist)):
            i = j["node"]
            bone = rename[bone_name(i)]
            if bone in by_bone:
                continue
            head = place(i)
            if head is None:
                continue
            if j.get("tail_at") is not None and j["tail"] is None:
                tail = place(i, gl_to_bl(j["tail_at"]))
            elif j["tail"] is not None:
                tail = place(i, pos(j["tail"]))
            else:  # the end of a chain: a short stretch onwards from its parent (the VRM 0.x rule)
                d = pos(i) - pos(v.parent[i])
                d = d / max(np.linalg.norm(d), 1e-9) if np.linalg.norm(d) > 1e-6 else np.array([0, 0, -1.0])
                tail = place(i, pos(i) + 0.07 * d)
            if np.linalg.norm(tail - head) < 0.002:
                continue
            by_bone[bone] = len(joints)
            sc = float(np.linalg.norm(v.worlds[i][:3, 0]))
            if on_wrist:
                stiff *= float(np.linalg.norm(tail - head)) * 60  # the same pull per length on every wing finger
            joints.append(dict(bone=bone, kind=c["kind"], chain=ci, head=head, tail=tail, stiff=stiff, drag=drag, gpow=gpow,
                               gdir=gl_to_bl(j["gdir"]), hit=j["hit"] * sc * scale, limit=limit, cols=c["colliders"]))
            # the mod moves ears (kind 1) and long tails (kind 0) with the character's mood; as "hair" they only swing
            if (c["kind"] == 1 and not opts.get("ear_mood", True)) or (c["kind"] == 0 and not opts.get("tail_mood", True)):
                joints[-1]["play"] = 2

    def rigid(node, kind, tail, gdir):
        bone = rename.get(bone_name(node))
        if bone is None or bone in body or bone in by_bone:
            return False
        by_bone[bone] = len(joints)
        joints.append(dict(bone=bone, kind=kind, chain=9999, head=place(node), tail=tail, stiff=0.0, drag=1.0, gpow=0.0, gdir=gdir, hit=0.0, limit=0.0, cols=[]))
        return True

    jaw_from_shape = False
    if opts.get("jaw", True):
        if v.jaw() is not None:
            rigid(v.jaw(), 5, None, np.zeros(3))
        elif any("aa_d" in m.data.attributes for m in meshes) and "Head" in body:
            jaw_from_shape = True
    if opts.get("eyes", True):
        for e in v.eyes():
            h = place(e)
            rigid(e, 6, h + np.array([0, -0.05, 0]), np.array([1.0, 0, 0]))

    bones = arm.data.bones
    depth = lambda b: len(b.parent_recursive)
    for j in joints:
        b = bones[j["bone"]].parent
        j["parent_bone"] = j["anchor"] = None
        while b is not None:
            if b.name in by_bone:
                j["parent_bone"] = b.name
                break
            if b.name in body:
                j["anchor"] = b.name
                break
            b = b.parent
        j["depth"] = depth(bones[j["bone"]])
    joints = [j for j in joints if j["parent_bone"] or j["anchor"]]
    joints.sort(key=lambda j: (j["depth"], j["chain"]))
    if jaw_from_shape:
        joints.append(dict(bone=None, kind=5, chain=9999, head=None, tail=None, stiff=0.0, drag=1.0, gpow=0.0, gdir=np.zeros(3), hit=0.0, limit=0.0, cols=[],
                           parent_bone=None, anchor="Head", depth=999))
    index = {j["bone"]: n for n, j in enumerate(joints) if j["bone"]}
    for j in joints:
        j["parent"] = index.get(j["parent_bone"], -1)
        if j["parent"] >= 0:
            j["anchor"] = joints[j["parent"]]["anchor"]

    # The mod moves a point at most 4 m from where it rests, and skips the whole outfit part for a moment when one is
    # further away. A tail of over 2 m could fold back that far, so its joints share out a smaller bend.
    way = {}
    for n, j in enumerate(joints):  # parents come first
        if j["head"] is not None and j["tail"] is not None:
            l, up = way.get(j["parent"], (0.0, []))
            way[n] = (l + float(np.linalg.norm(np.asarray(j["tail"]) - j["head"])), up + [n])
    for l, line in way.values():
        if l > LONG:
            for n in line:
                most_bend = math.radians(LONG_BEND) * min(1.0, 2.7 / l) / len(line)
                joints[n]["limit"] = min(joints[n]["limit"] or most_bend, most_bend)
                joints[n]["most"] = joints[n]["limit"]  # the weight file has a bend of its own

    keep_on(joints, [float(opts.get("hair_soft", 1.0)) * c.get("soft", 1.0) for c, _ in chains])

    # Colliders sit on body joints and are placed like the mesh. Where the resting pose already touches one,
    # its reach shrinks, so the avatar looks the same at rest.
    colliders, cidx = [], {}
    for j in joints:
        j["pairs"] = []
        for c in j["cols"]:
            if c not in cidx:
                col = v.colliders[c] if c < len(v.colliders) else None
                cidx[c] = None
                if col and alive(col["node"]) and len(colliders) < 250:
                    g, n = rename.get(bone_name(col["node"])), bone_name(col["node"])
                    if g in body:
                        wn = v.worlds[col["node"]]
                        pa, pb = (carry(rest1[n], rest5[n], scale, gl_to_bl((wn @ np.array([*q, 1.0]))[:3])) for q in (col["a"], col["b"]))
                        cidx[c] = len(colliders)
                        colliders.append(dict(anchor=g, shape=int(col["capsule"]), a=pa, b=pb, r=col["r"] * float(np.linalg.norm(wn[:3, 0])) * scale))
            ci = cidx[c]
            if ci is not None:
                cc = colliders[ci]
                reach = min(cc["r"] + j["hit"], seg_dist(j["tail"], cc["a"], cc["b"]) - REST_MARGIN)
                if reach > 0.002:
                    j["pairs"].append((ci, reach))

    # Each vertex's share: a bone's weight goes to the nearest swinging joint at or above it.
    near = {}
    for b in bones:
        x, r = b, None
        while x is not None and r is None and x.name not in body:
            r = index.get(x.name)
            x = x.parent
        near[b.name] = r
    counts = np.zeros(max(1, len(joints)), int)
    for m in meshes:
        gj = {vg.index: near.get(vg.name) for vg in m.vertex_groups}
        n, acc = len(m.data.vertices), {}
        for vt in m.data.vertices:
            for g in vt.groups:
                j = gj.get(g.group)
                if j is not None and g.weight > 0:
                    if j not in acc:
                        acc[j] = np.zeros(n, np.float32)
                    acc[j][vt.index] += g.weight
        for j, a in acc.items():
            m.data.attributes.new(f"spr_{j:03d}", "FLOAT", "POINT").data.foreach_set("value", np.clip(a, 0, 1))
            counts[j] += int((a > 0.002).sum())

    def points(m):
        co = np.empty(len(m.data.vertices) * 3, np.float32)
        m.data.vertices.foreach_get("co", co)
        M = np.array(m.matrix_world)
        return co.reshape(-1, 3) @ M[:3, :3].T + M[:3, 3]

    def vec(m, name):
        a = np.empty(len(m.data.vertices) * 3, np.float32)
        m.data.attributes[name].data.foreach_get("vector", a)
        return a.reshape(-1, 3)

    X, drop = np.array([1.0, 0, 0]), []
    for n, j in enumerate(joints):
        if j["kind"] != 5:
            continue
        if j["bone"] is None:  # a jaw made from the "aa" mouth shape: the part that moves down turns on a hinge behind it
            P = np.concatenate([points(m) for m in meshes if "aa_d" in m.data.attributes])
            D = np.concatenate([vec(m, "aa_d") for m in meshes if "aa_d" in m.data.attributes]) * scale
            down = np.maximum(0, -D[:, 2])
            if down.max() < 0.002:
                drop.append(n)
                continue
            c = (P * down[:, None]).sum(0) / down.sum()
            j["head"] = np.array([0.0, c[1] + 0.075, c[2] + 0.03])
            for m in meshes:
                if "aa_d" not in m.data.attributes:
                    continue
                r = np.linalg.norm((points(m) - j["head"])[:, 1:], axis=1)
                w = np.clip(np.maximum(0, -vec(m, "aa_d")[:, 2] * scale) / np.maximum(JAW_OPEN * r, 1e-4), 0, 1).astype(np.float32)
                m.data.attributes.new(f"spr_{n:03d}", "FLOAT", "POINT").data.foreach_set("value", w)
                counts[n] += int((w > 0.002).sum())
        else:
            tot, ws = np.zeros(3), 0.0
            for m in meshes:
                if f"spr_{n:03d}" in m.data.attributes:
                    w = np.empty(len(m.data.vertices), np.float32)
                    m.data.attributes[f"spr_{n:03d}"].data.foreach_get("value", w)
                    tot += (points(m) * w[:, None]).sum(0)
                    ws += float(w.sum())
            if ws <= 0:
                drop.append(n)
                continue
            c = tot / ws
        d = c - j["head"]
        d = d - X * float(d @ X)
        if np.linalg.norm(d) < 0.005:
            drop.append(n)
            continue
        d /= np.linalg.norm(d)
        o = np.cross(X, d)
        j["tail"], j["gdir"] = j["head"] + d * 0.05, -o if o[2] > 0 else o
    if drop:  # only ever the jaw, which nothing hangs on by the time it is unusable
        for n in sorted(drop, reverse=True):
            j = joints[n]
            j["tail"], j["gdir"] = (np.zeros(3) if j["head"] is None else j["head"]) + np.array([0, -0.05, 0]), np.array([0, 0, -1.0])
            j["head"] = np.zeros(3) if j["head"] is None else j["head"]
            for m in meshes:
                a = m.data.attributes.get(f"spr_{n:03d}")
                if a is not None:
                    m.data.attributes.remove(a)
            counts[n] = 0
    found = {}
    for n, j in enumerate(joints):
        if counts[n]:
            found[KIND_NAMES[j["kind"]]] = found.get(KIND_NAMES[j["kind"]], 0) + 1
    log(f"swing: {len(chains)} chains, {found} joints, {len(colliders)} colliders; left out {skipped or 'nothing'}")
    anchors = []
    for x in [j["anchor"] for j in joints] + [c["anchor"] for c in colliders]:
        if x not in anchors:
            anchors.append(x)
    return dict(joints=joints, colliders=colliders, anchors=anchors, found=found)


def fingers(arm, meshes, rename, rest5, log):
    """The avatar's finger joints that match one of the game's, and each vertex's share of them as attributes fng_###."""
    back, bones = {e: b for b, e in rename.items()}, arm.data.bones
    names = sorted(b.name for b in bones if b.name.startswith("SKEL_") and "_Finger" in b.name)
    index, out = {n: i for i, n in enumerate(names)}, []
    for n in names:
        b = bones[n].parent
        while b is not None and b.name not in index and b.name not in ("L_Hand", "R_Hand"):
            b = b.parent
        out.append(dict(name=n, parent=index.get(b.name, -1) if b is not None else -1, side=0 if n[5] == "L" else 1, head=np.array(rest5[back[n]][:3, 3], float)))
    if any(j["parent"] >= i for i, j in enumerate(out)):
        log("fingers: the finger bones hang on each other in a way the mod can't follow; they stay still")
        return []
    near = {}
    for b in bones:
        x = b
        while x is not None and x.name not in index:
            x = None if x.name in ("L_Hand", "R_Hand") else x.parent
        near[b.name] = index[x.name] if x is not None else None
    n_ = 0
    for m in meshes:
        gj, n, acc = {g.index: near.get(g.name) for g in m.vertex_groups}, len(m.data.vertices), {}
        for vt in m.data.vertices:
            for g in vt.groups:
                j = gj.get(g.group)
                if j is not None and g.weight > 0:
                    acc.setdefault(j, np.zeros(n, np.float32))[vt.index] += g.weight
        for j, w in acc.items():
            m.data.attributes.new(f"fng_{j:03d}", "FLOAT", "POINT").data.foreach_set("value", np.clip(w, 0, 1))
            n_ += int((w > 0.002).sum())
    log(f"fingers: {len(out)} joints, {n_} shares")
    return out if n_ else []


def attach(a, obj, data, hand, face, scale, log):
    """Brings what the mesh vertices know (shares, blink, face movements) onto the exported points of rig.Avatar `a`."""
    me = obj.data
    nv = len(me.vertices)
    vid = a.vid
    if (vid < 0).any():  # an exporter that doesn't pass our numbers on: find the vertex by its place
        from mathutils.kdtree import KDTree
        co = np.empty(nv * 3, np.float32)
        me.vertices.foreach_get("co", co)
        kd = KDTree(nv)
        for i, c in enumerate(co.reshape(-1, 3)):
            kd.insert(c, i)
        kd.balance()
        hit = [kd.find(p) for p in a.P]
        if max(h[2] for h in hit) > 1e-4:
            raise RuntimeError("an exported vertex has no match in the mesh")
        vid = np.array([h[1] for h in hit])

    def value(name, width=1):
        x = np.empty(nv * width, np.float32)
        me.attributes[name].data.foreach_get("vector" if width == 3 else "value", x)
        return x.reshape(-1, width)[vid] if width > 1 else x[vid]

    a.joints, a.fingers = data["joints"], hand
    a.S, a.F = np.zeros((len(vid), len(a.joints)), np.float32), np.zeros((len(vid), len(hand)), np.float32)
    for x in me.attributes:
        if x.name.startswith("spr_"):
            j = int(x.name[4:])
            on = a.D[:, a.names.index(a.joints[j]["anchor"])] >= ANCHOR_SHARE_MIN if a.joints[j]["anchor"] in a.names else False
            a.S[:, j] = np.where(on, value(x.name), 0)
        elif x.name.startswith("fng_"):
            j = int(x.name[4:])
            a.F[:, j] = np.where(a.share("LR"[hand[j]["side"]] + "_Hand") > ANCHOR_SHARE_MIN, value(x.name), 0)
    if "blink_d" in me.attributes:
        a.blink = value("blink_d", 3).astype(float) * scale
    for name, attr, half in face:
        if attr in me.attributes:
            d = value(attr, 3).astype(float) * scale
            if half:  # one shape for both sides: the character's left or right half of it, blended over 2 cm in the middle
                h = np.clip(a.P[:, 0] * (1 if half == "<" else -1) / 0.02 + 0.5, 0, 1)
                d *= (h * h * (3 - 2 * h))[:, None]
            a.faces.append((name, d))
