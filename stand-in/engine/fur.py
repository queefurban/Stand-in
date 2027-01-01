"""Detailed fur: small tufts of hair in the avatar's own mesh.

A tuft is a short row of flat hairs whose roots lie on the skin. It gets everything its place on the skin has: the shares of the
bones, tail and ear springs, fingers, blink, face movements, breathing, the wing's net, and the place in the texture. So the mod
moves it with the skin like any other point, and it has the skin's colour and glow without a picture of its own.

plan()    makes room for the hairs before the mesh is simplified
prepare() notes which triangle came from which part, before the textures are painted
grow()    puts the hairs on the finished Avatar (rig.py), before the movement files are written
write()   model_fur.bin: which points are hair, so the mod can leave them out far away. An older mod ignores it.
"""
import os
import struct

import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree
from mathutils.kdtree import KDTree

import fur_choice
import rig
from fur_choice import FurError  # noqa: F401  (convert.py catches it)
from rig import unit, weld

STRANDS = 4                      # hairs in a tuft
TUFT_V, TUFT_T = 2 * STRANDS + 1, STRANDS
WIDTH = 0.0026                   # of one hair at its root, in metres
BURY = 0.0006                    # how deep a root sits in the skin
DEEP = 0.0016                    # and how much deeper where the skin bends sharply
LOOSE = 0.0002                   # how far a root may come out in any of the poses it is tried in
FOLD = 0.0008                    # how much more in the very deepest bends, where the fold hides it; or the back of the knees would be bald
KNEE = 0.0040                    # and more again behind the knee
LIFT = 9.0                      # degrees between hair and skin
FAR = 0.12                       # share of the tufts that is also drawn far away
FULL_COVER = 1.5                 # layers of hair over the skin at the end of the slider
# What the mod takes: 4 MB for a part's points at 76 bytes each. It works in triangles and expects every part to have the
# avatar's average of points per triangle (native_mesh.rs, `budgets`), and it packs points into blocks (rig.blocks).
PART_POINTS = 55134 * 0.92
BLOCK_POINTS = 62500  # of 65,535; convert.FULL allows 63,000
# tufts at the end of the slider: what fits next to a skin simplified as far as plan() goes
MOST = {"legs": int((PART_POINTS - 300 - 7500) / TUFT_V), "body": int((PART_POINTS - 300 - 13500) / TUFT_V)}
# metres, for a character of game size
LENGTH = dict(Head=0.012, Neck0=0.020, Neck1=0.020, Neck=0.020, Clavicle=0.020, UpperArm=0.015, Forearm=0.014, Hand=0.006, Hips=0.018, Thigh=0.017, Calf=0.014, Foot=0.006, Spine=0.021)
SWING_LENGTH = {0: 0.030, 1: 0.009, 2: 0.015, 3: 0.004, 4: 0.006, 5: 0.007, 6: 0.0}  # tail, ears, hair and cloth, whiskers, wings, jaw, eyes
GROUP = {"Head": "face", "Hand": "limbs", "UpperArm": "limbs", "Forearm": "limbs", "Thigh": "limbs", "Calf": "limbs", "Foot": "limbs"}  # else body


def st(x):
    x = np.clip(x, 0, 1)
    return x * x * (3 - 2 * x)


def plain_joint(n):
    n = n[2:] if n[:2] in ("L_", "R_") else n
    return "Spine" if n.startswith("Spine") else "Forearm" if n.startswith("ForearmRoll") else n


def plan(aim, amount, share_body=None):
    """The more fur, the less the skin below it keeps of the room. Changes `aim` (convert.AIM)."""
    f = np.clip(amount / 100, 0, 1) ** 0.7
    for k, least in (("body_v", 13500), ("legs_v", 7500), ("body_t", 20000), ("legs_t", 11000), ("body_b", 23000), ("legs_b", 13000)):
        if aim[k] > least:
            aim[k] = int(aim[k] + (least - aim[k]) * f)


def prepare(tri, mat, ids, vertices):
    """tri, mat: Blender's triangles and their part, before the textures."""
    t = np.sort(tri, 1).astype(np.int64)
    key = (t[:, 0] * vertices + t[:, 1]) * vertices + t[:, 2]
    o = np.argsort(key, kind="stable")
    first = np.full(vertices, -1)
    first[tri.ravel()] = np.repeat(mat, 3)
    return dict(key=key[o], part=mat[o], ids=list(ids), n=vertices, by_point=first)


def part_of(a, src):
    """The part of each triangle of the finished avatar. New points (a wing's finer skin) take their neighbours' part."""
    v = a.vid[a.T]
    s = np.sort(v, 1).astype(np.int64)
    key = (s[:, 0] * src["n"] + s[:, 1]) * src["n"] + s[:, 2]
    i = np.minimum(np.searchsorted(src["key"], key), len(src["key"]) - 1)
    ok = (src["key"][i] == key) & (v >= 0).all(1)
    p = np.where(ok, src["part"][i], -1)
    for k in range(3):
        q = np.where(v[:, k] >= 0, src["by_point"][np.maximum(v[:, k], 0)], -1)
        p = np.where(p < 0, q, p)
    return p


class Skin:
    """The avatar as the hairs see it."""

    def __init__(self, a, at, tex):
        self.a, self.at = a, at
        self.key = weld(a.P)
        t = a.P[a.T]
        c = np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0])
        self.area = np.linalg.norm(c, axis=1) / 2
        self.fn, self.mid = unit(c), t.mean(1)
        self.tree = BVHTree.FromPolygons(a.P.tolist(), a.T.tolist(), epsilon=0.0)
        n = self.key.max() + 1
        E = np.sort(np.concatenate([self.key[a.T[:, [0, 1]]], self.key[a.T[:, [1, 2]]], self.key[a.T[:, [2, 0]]]]), 1)
        E = np.unique(E[E[:, 0] != E[:, 1]], axis=0)
        self.E, self.n = E, n
        self.deg = np.maximum(np.bincount(E.ravel(), minlength=n), 1)
        self.first = np.zeros(n, int)
        self.first[self.key] = np.arange(len(self.key))
        lab = np.arange(n)
        while True:
            m = np.minimum(lab[E[:, 0]], lab[E[:, 1]])
            q = lab.copy()
            np.minimum.at(q, E[:, 0], m), np.minimum.at(q, E[:, 1], m)
            q = q[q]
            if (q == lab).all():
                break
            lab = q
        self.piece = lab[self.key]
        raw = np.fromfile(tex, np.uint8) if tex else None
        if raw is not None:
            w, h = struct.unpack("<II", raw[:8].tobytes())
            self.img = raw[8:].reshape(h, w, 4)
        else:
            self.img = None

    def color(self, uv):
        """0..1, as the texture shows it."""
        h, w = self.img.shape[:2]
        x = np.clip((uv[:, 0] * w).astype(int), 0, w - 1)
        y = np.clip((uv[:, 1] * h).astype(int), 0, h - 1)   # the finished model counts from the top of the picture, not from the bottom like Blender
        return self.img[y, x, :3].astype(np.float32) / 255

    def smooth(self, x, turns, fixed=None):
        """Averages a value over the skin's neighbours (welded, so seams don't matter)."""
        q = np.zeros((self.n,) + x.shape[1:])
        c = np.bincount(self.key, minlength=self.n)
        np.add.at(q, self.key, x)
        q /= c.reshape((-1,) + (1,) * (x.ndim - 1))
        d = self.deg.reshape((-1,) + (1,) * (x.ndim - 1))
        for _ in range(turns):
            s = np.zeros_like(q)
            np.add.at(s, self.E[:, 0], q[self.E[:, 1]])
            np.add.at(s, self.E[:, 1], q[self.E[:, 0]])
            q = np.where(np.bincount(self.E.ravel(), minlength=self.n).reshape(d.shape) > 0, 0.4 * q + 0.6 * s / d, q)
        return q[self.key]

    def ray(self, o, d, far):
        h = self.tree.ray_cast(Vector(o), Vector(d), far)
        return (h[3], h[2]) if h[0] is not None else (np.inf, -1)


class Moves:
    """The avatar in many bent poses. A root moves by the blended shares of its triangle's corners, the skin around it by the
    moved corners themselves: in a sharp bend the two are not quite the same. This says how far a root would come out."""

    def __init__(self, a, at, count=160):
        rng = np.random.default_rng(11)
        self.a = a
        P = a.P
        self.J, self.W, _ = rig.top4(a.D)
        names = a.names
        up = {"Neck0": "Spine", "Head": "Neck0"}
        for s in "LR":
            up.update({s + "_Clavicle": "Spine", s + "_UpperArm": s + "_Clavicle", s + "_Forearm": s + "_UpperArm", s + "_Hand": s + "_Forearm", s + "_ForearmRollA": s + "_Forearm",
                       s + "_ForearmRollB": s + "_ForearmRollA", s + "_Thigh": "Hips", s + "_Calf": s + "_Thigh", s + "_Foot": s + "_Calf"})
        spine = sorted((n for n in names if n.startswith("Spine")), key=lambda n: at[n][2] if n in at else 0)
        for i, n in enumerate(spine):
            up[n] = spine[i - 1] if i else "Hips"
        up = {k: (spine[-1] if v == "Spine" and spine else v) for k, v in up.items()}
        depth = lambda n: 0 if up.get(n) not in names else 1 + depth(up[n])
        order = sorted(range(len(names)), key=lambda i: depth(names[i]))
        place = lambda n: at[n] if n in at else at[n[:9]] + (at[n[0] + "_Hand"] - at[n[:9]]) * dict(rig.ROLL_AT)[n[-1]]
        self.R, self.t = np.zeros((count, len(names), 3, 3)), np.zeros((count, len(names), 3))
        self.Rs, self.ts = self.chains(rng, a.joints, count, {0: 40, 1: 30, 2: 40, 3: 20, 4: 40, 5: 18, 6: 0})
        self.Rf, self.tf = self.chains(rng, a.fingers, count, {None: 60})
        for q in range(count):
            for i in order:
                p = names.index(up[names[i]]) if up.get(names[i]) in names else -1
                R, t = (self.R[q, p], self.t[q, p]) if p >= 0 else (np.eye(3), np.zeros(3))
                n, h = names[i], np.asarray(place(names[i]), float)
                kind = plain_joint(n) if "Roll" not in n else "Roll"
                far = rng.uniform(0.6, 1) if q % 3 == 0 else 0.7 * rng.uniform(0, 1) ** 1.5  # each joint as far as it goes in play, and a little more
                if kind == "Forearm":  # elbows and knees bend one way
                    L = self.about(unit(np.array([-0.68, 0, -0.73 if n[0] == "L" else 0.73])), -10 + 140 * far) @ self.turn(rng, 8)
                elif kind == "Calf":
                    L = self.about(np.array([1.0, 0, 0]), -5 + 145 * far) @ self.turn(rng, 8)
                elif kind == "Thigh":
                    L = self.about(np.array([1.0, 0, 0]), 20 - 130 * far) @ self.turn(rng, 25)
                elif kind == "Roll":
                    L = self.about(unit(at[n[0] + "_Hand"] - at[n[0] + "_Forearm"]), 50 * rng.uniform(-1, 1)) @ self.turn(rng, 8)
                elif spine and n == spine[0]:
                    L = self.about(np.array([1.0, 0, 0]), -5 + 60 * far) @ self.turn(rng, 12)
                else:
                    L = self.turn(rng, dict(UpperArm=95, Hand=95, Clavicle=35, Foot=45, Neck0=35, Head=50).get(kind, 18))
                self.R[q, i], self.t[q, i] = R @ L, R @ (h - L @ h) + t
        self.skin = [self.put(q, P, a.D, a.S, a.F).astype(np.float32) for q in range(count)]

    @classmethod
    def turn(cls, rng, most):
        return cls.about(unit(rng.normal(size=3)), rng.uniform(0, most))

    @staticmethod
    def about(x, degrees):
        t = np.radians(degrees)
        K = np.array([[0, -x[2], x[1]], [x[2], 0, -x[0]], [-x[1], x[0], 0]])
        return np.eye(3) + np.sin(t) * K + (1 - np.cos(t)) * K @ K

    def chains(self, rng, joints, count, most):
        R, t = np.zeros((count, len(joints), 3, 3)), np.zeros((count, len(joints), 3))
        for q in range(count):
            for i, j in enumerate(joints):
                p = j["parent"]
                A, b = (R[q, p], t[q, p]) if 0 <= p < i else (np.eye(3), np.zeros(3))
                L, h = self.turn(rng, most.get(j.get("kind"), 40) * (1 if q % 3 == 0 else 0.7)), np.asarray(j["head"] if j["head"] is not None else [0, 0, 0], float)
                R[q, i], t[q, i] = A @ L, A @ (h - L @ h) + b
        return R, t

    def put(self, q, P, D, S, F):
        x = P
        for w, R, t in ((S, self.Rs[q], self.ts[q]), (F, self.Rf[q], self.tf[q])):
            k = np.nonzero(w.sum(1) > 0.001)[0] if w.shape[1] else np.zeros(0, int)
            if len(k):
                M, v = np.tensordot(w[k], R, 1), w[k] @ t
                x = x.copy()
                x[k] = P[k] * (1 - w[k].sum(1, keepdims=True)) + np.einsum("nab,nb->na", M, P[k]) + v
        return np.einsum("nab,nb->na", np.tensordot(D, self.R[q], 1), x) + D @ self.t[q]

    def out(self, c, b, P=None):
        """Most a root at corners c (n x 3), shares b, comes out of the skin in any pose, in metres (FOLD less in every third one, the deepest). P: where it is, if not on the skin."""
        a = self.a
        P = (a.P[c] * b[..., None]).sum(1) if P is None else P
        k, w, _ = rig.top4(mix(a.D, c, b))
        D = np.zeros((len(c), a.D.shape[1]))
        np.add.at(D, (np.arange(len(c))[:, None], k), w)
        S, F = four(mix(a.S, c, b)), four(mix(a.F, c, b))
        far, fold = np.zeros(len(c)), np.full(len(c), FOLD)
        t = a.P[c]
        behind = unit(np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0]))[:, 1] > 0.2
        for s in "LR":  # the back of a knee is shut away when it bends that far
            if s + "_Thigh" in a.names and s + "_Calf" in a.names:
                knee = np.minimum(1, 5 * D[:, a.names.index(s + "_Thigh")] * D[:, a.names.index(s + "_Calf")])
                fold = np.where(behind, np.maximum(fold, FOLD + KNEE * knee), fold)
        for q, X in enumerate(self.skin):
            t = X[c].astype(float)
            n = unit(np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0]))
            far = np.maximum(far, ((self.put(q, P, D, S, F) - (t * b[..., None]).sum(1)) * n).sum(1) - (fold if q % 3 == 0 else fold - FOLD))
        return far


def halves(T, mid):
    """Triangles with some edges cut: mid[i, k] is the new point on the edge from corner k to k + 1, or -1.
    (triangles, which one each came from)"""
    new, src = [], []
    for i in range(len(T)):
        t, h = T[i].tolist(), mid[i].tolist()
        k = [j for j in range(3) if h[j] >= 0]
        if not k:
            got = [t]
        elif len(k) == 3:
            got = [[t[0], h[0], h[2]], [h[0], t[1], h[1]], [h[2], h[1], t[2]], h]
        elif len(k) == 1:
            j = k[0]
            got = [[t[j], h[j], t[(j + 2) % 3]], [h[j], t[(j + 1) % 3], t[(j + 2) % 3]]]
        else:
            j = next(j for j in range(3) if h[j] < 0)  # the whole edge runs from j to j + 1; the corner at j + 2 comes off
            x, y, z = t[j], t[(j + 1) % 3], t[(j + 2) % 3]
            yz, zx = h[(j + 1) % 3], h[(j + 2) % 3]
            got = [[yz, z, zx], [x, y, yz], [x, yz, zx]]
        new += got
        src += [i] * len(got)
    return np.array(new), np.array(src)


def refine(a, at, part, furry, most=5000):
    """Coarse skin that bends or twists a lot gets more points. Between the corners of a triangle the skin runs straight, while
    a root follows its joints: on a twisting forearm with 5 cm triangles they come apart by half a centimetre. Halving the edges
    makes it a quarter. The shape at rest stays exactly the same. Returns the part of each triangle and the points added."""
    n0 = len(a.P)
    for _ in range(5):
        m, T, n = Moves(a, at, 64), a.T, len(a.P)
        on = np.nonzero(furry)[0]
        e = np.zeros(len(T))
        e[on] = m.out(T[on], np.full((len(on), 3), 1 / 3))
        key = weld(a.P)
        ends = np.stack([T, np.roll(T, -1, 1)], 2)
        ek = np.sort(key[ends], 2).astype(np.int64)
        code = ek[..., 0] * (key.max() + 1) + ek[..., 1]
        long = np.linalg.norm(a.P[ends[..., 0]] - a.P[ends[..., 1]], axis=2)
        still = np.zeros(key.max() + 1, bool)  # the wing and its net keep their points
        still[key[a.wing]] = True
        if a.cloth:
            still[key[[int(v) for v, *_ in a.cloth["pts"]]]] = True
        can = (long > 0.006) & (long > 0.55 * long.max(1, keepdims=True)) & ~(still[ek[..., 0]] & still[ek[..., 1]])
        worst = on[np.argsort(-e[on] * np.sqrt(np.maximum(long[on].max(1), 0)))]
        worst = worst[e[worst] > 0.0007][:max(0, most - (n - n0)) // 2]  # about two new points for a triangle and its neighbours
        if not len(worst):
            break
        chosen, whole = np.unique(code[worst][can[worst]]), ek[..., 0] != ek[..., 1]
        for _ in range(12):
            cut_ = np.isin(code, chosen) & whole
            pair = np.sort(ends[cut_], 1)
            pair, inv = np.unique(pair, axis=0, return_inverse=True)
            mid = np.full(cut_.shape, -1)
            mid[cut_] = n + inv.reshape(-1)
            half = lambda x: (x[pair[:, 0]] + x[pair[:, 1]]) / 2
            new, src = halves(T, mid)
            ours = (new >= n).any(1)
            if not ours.any():
                break
            _, fine, R = side(a, np.concatenate([a.D, half(a.D)]), new)
            new[ours] = R[ours]
            wrong = np.unique(src[ours & ~fine])  # half of it would belong to the outfit's other part, which lacks its joints
            if not len(wrong):
                break
            chosen = np.setdiff1d(chosen, code[wrong])
        if not ours.any() or len(wrong):
            break
        S, F = four(half(a.S)), four(half(a.F))
        both = (S.sum(1) >= 0.5 / 255) & (F.sum(1) >= 0.5 / 255)  # as small.one_mover
        more = F.sum(1) >= S.sum(1)
        S[both & more], F[both & ~more] = 0, 0
        a.grow(half(a.P), unit(half(a.N)), half(a.UV), half(a.D), S, F, None if a.blink is None else half(a.blink), [half(d) for _, d in a.faces], wing=False)
        a.T = new
        part, furry = part[src], furry[src]
        a.J, a.W, _ = rig.top4(a.D)
    return part, len(a.P) - n0


def settle(sk, root_t, root_b):
    """Sinks roots as deep as they could come out, and moves those that would need more than DEEP towards the nearest corner,
    where the skin's own point moves exactly like the root. Returns (shares, depth)."""
    c, b = sk.a.T[root_t.reshape(-1)], root_b.reshape(-1, 3).copy()
    depth = sk.moves.out(c, b) * 1.6
    near = np.eye(3)[b.argmax(1)]
    start = b.copy()
    for part in (0.35, 0.6, 0.8, 0.92, 1.0):
        k = np.nonzero(depth > 1.6 * (DEEP + LOOSE))[0]
        if not len(k):
            break
        b[k] = start[k] * (1 - part) + near[k] * part
        depth[k] = sk.moves.out(c[k], b[k]) * 1.6
    if sk.a.cloth:  # a point hangs on four nodes of the wing's net; where the corners have more between them, only a corner is exact
        on = {int(v): (i, w, s) for v, i, w, s in sk.a.cloth["pts"]}
        near_net = np.zeros(len(sk.a.P), bool)
        near_net[list(on)] = True
        for k in np.nonzero(near_net[c].any(1))[0]:
            best, _, lost = net_share(on, c[k].tolist(), b[k].tolist())
            if lost > 0.01:
                b[k] = near[k]
                depth[k] = sk.moves.out(c[[k]], b[[k]])[0] * 1.6
    return b.reshape(root_b.shape), (BURY + np.minimum(depth, DEEP)).reshape(root_t.shape)


def palm(a, at, s):
    """Which way a palm faces: thumb and forearm say it."""
    d = unit(at[s + "_Hand"] - at[s + "_Forearm"])
    tip = next((np.asarray(j["head"], float) for j in a.fingers if "LR"[j["side"]] == s and "00" in j["name"][-3:] or "LR"[j["side"]] == s and "Thumb" in j["name"]), None)
    t = tip - at[s + "_Hand"] if tip is not None else np.array([0, -1.0, 0])
    t = t - d * (t @ d)
    if np.linalg.norm(t) < 1e-3:
        t = np.array([0, -1.0, 0])
    return unit(np.cross(d, unit(t))) * (1 if s == "L" else -1)


def flow(sk):
    """Which way the fur lies at each point: along limbs, tail and ears to their ends, back from the nose, down the trunk."""
    a, at = sk.a, sk.at
    P, dirs = a.P, {}
    for s in "LR":
        ch = [s + "_" + x for x in ("Clavicle", "UpperArm", "Forearm", "Hand")]
        for i, n in enumerate(ch):
            if i < 3:
                dirs[n] = at[ch[i + 1]] - at[n]
            else:
                dirs[n] = at[n] - at[ch[i - 1]]
        dirs[s + "_Thigh"], dirs[s + "_Calf"], dirs[s + "_Foot"] = at[s + "_Calf"] - at[s + "_Thigh"], at[s + "_Foot"] - at[s + "_Calf"], np.array([0, -1.0, -0.35])
    f = np.zeros_like(P)
    for i, n in enumerate(a.names):
        base = n[:9] if n.endswith(("RollA", "RollB")) else n
        d = dirs.get(base)
        f += a.D[:, [i]] * (unit(d) if d is not None else np.array([0, 0.1, -1.0]))
    # the head: away from the tip of the nose, and down at the back
    h = a.share("Head")
    f += h[:, None] * (np.array([0, 0.1, -1.0]) * -1)
    nose = sk.nose
    away = unit(P - nose + [0, 0, 1e-6])
    back = st((P[:, 1] - at["Head"][1]) / 0.10)[:, None]
    f += h[:, None] * unit(away * (1 - 0.6 * back) + np.array([0, 0.15, -1.0]) * back * 0.8)
    if a.S.shape[1]:
        jd = np.stack([unit(np.subtract(j["tail"], j["head"])) if j["kind"] not in (5, 6) else np.zeros(3) for j in a.joints])
        use = np.array([j["kind"] not in (5, 6) for j in a.joints])
        s = np.clip((a.S * use).sum(1), 0, 1)[:, None]
        f = f * (1 - s) + (a.S * use) @ jd
    for _ in range(3):
        f = sk.smooth(f, 4)
        f -= a.N * (f * a.N).sum(1, keepdims=True)
        f = unit(f)
    return f


def left_by_blink(a, sk, at, most=0.006):
    """Which of the triangles `at` have no skin within `most` metres of their place while the eyes are shut?"""
    from mathutils.bvhtree import BVHTree
    P, mid = a.P + a.blink, sk.mid[at]
    lo, hi = mid.min(0) - 0.03, mid.max(0) + 0.03
    T = a.T[((P[a.T] > lo) & (P[a.T] < hi)).all(2).any(1)]
    if not len(T):
        return np.ones(len(at), bool)
    tree = BVHTree.FromPolygons(P.tolist(), T.tolist(), all_triangles=True)
    return np.array([tree.find_nearest(p, most)[0] is None for p in mid.tolist()])


def cavities(sk, on, at=None):
    """0 inside mouth, nostrils, ears' depths, folds and under clothes, 1 in the open: how much of what lies above is free.
    on: which triangles, looked at from their middle. With `at` (a place for each of the triangle numbers `on`): one answer for each place."""
    a = sk.a
    each = list(zip(range(len(at)), on, at)) if at is not None else [(i, i, sk.mid[i]) for i in np.nonzero(on)[0]]
    out = np.ones(len(at) if at is not None else len(a.T))
    # a mane, hair or ear that swings away shows the skin under it: on skin that stays it only counts when it lies right on top
    swing = [i for i, j in enumerate(a.joints) if j["kind"] not in (5, 6)] if a.S.shape[1] else []   # not the jaw and the eyes: the inside of the mouth stays bare
    loose = a.S[:, swing].sum(1)[a.T].mean(1) if swing else np.zeros(len(a.T))
    lies = loose < 0.2

    def look(i, o, d, far, close=0.0):
        """The nearest thing in the way; one that swings off skin that stays counts only up to `close`."""
        gone = 0.0
        for _ in range(12):
            x, j = sk.ray(o + d * gone, d, far - gone)
            if j < 0:
                return np.inf
            if not (lies[i] and loose[j] > 0.5 and gone + x > close):
                return gone + x
            gone += x + 0.0002
            if gone >= far:
                return np.inf
        return np.inf
    # five looks: straight out and four tilted ones
    for k, i, mid in each:
        n = sk.fn[i]
        s = unit(np.cross(n, [0.3, 0.5, 0.8]))
        t = np.cross(n, s)
        o = mid + n * 0.0006
        near = look(i, o, n, 0.05, 0.003)
        if near < 0.012:
            out[k] = 0
            continue
        hit = sum(look(i, o, unit(n * 0.6 + d), 0.03) < 0.03 for d in (s, -s, t, -t)) + (near < 0.05)
        out[k] = 1 - hit / 5
    return out


SHUT = 0.21   # no more of it free than this: covered
SPOTS = np.array([(1, 1, 1), (4, 1, 1), (1, 4, 1), (1, 1, 4), (3, 3, 0.4), (0.4, 3, 3), (3, 0.4, 3)]) / np.array([3, 6, 6, 6, 6.4, 6.4, 6.4])[:, None]


def rims(sk, on, least=2e-5):
    """Triangles that are only partly covered, by a strap, a cuff or a mane lying on them: how much of each is free, NaN for all others.
    Judged as a whole, such a one left a bald strip beside the strap, as wide as the triangle is big. Small ones can't."""
    i = np.flatnonzero(on & (sk.area > least)); part = np.full(len(on), np.nan)
    if len(i):
        p = np.einsum("kc,tcd->tkd", SPOTS, sk.a.P[sk.a.T[i]])
        free = (cavities(sk, np.repeat(i, len(SPOTS)), p.reshape(-1, 3)) > SHUT).reshape(len(i), -1).mean(1)
        some = (free > 0) & (free < 1); part[i[some]] = free[some]
    return part


def bare(sk, part, furry, ids, kinds, eye_mid, log, picked, rim=None):
    """Per triangle 0..1: where a furry part has no fur after all. picked: parts the person chose by hand.
    rim: a list that takes what rims() says; these triangles stay in, and the caller judges hair by hair."""
    a, at = sk.a, sk.at
    n = len(a.T)
    m = np.ones(n)
    why = {}

    def off(sel, name, to=0.0):
        sel = sel & (m > to) & furry
        if sel.any():
            why[name] = why.get(name, 0.0) + float(sk.area[sel].sum())
            m[sel] = to
    dom = np.argmax(a.D, 1)
    share = lambda *x: a.share(*x)[a.T].mean(1)
    head = share("Head")
    # loose little pieces inside a furry part: teeth, claws, studs
    _, piece = np.unique(sk.piece, return_inverse=True)
    k = piece.max() + 1
    lo, hi = np.full((k, 3), 9.0), np.full((k, 3), -9.0)
    np.minimum.at(lo, piece, a.P), np.maximum.at(hi, piece, a.P)
    size = (hi - lo).max(1)
    pa = np.bincount(piece[a.T[:, 0]], sk.area, k)
    tuft = np.array([kinds.get(i) == "tufts" for i in ids] + [False])[part]
    off((size[piece[a.T[:, 0]]] < 0.045) & ~tuft, "small loose pieces")
    # horns on the head that hang together with nothing: long, pointed, stiff
    if pa.max() > 0:
        body = np.argmax(pa)
        stiff = np.bincount(piece, a.S.sum(1), k) / np.maximum(np.bincount(piece), 1) < 0.2
        on_head = np.bincount(piece, a.share("Head"), k) / np.maximum(np.bincount(piece), 1) > 0.9
        off((stiff & on_head & (size < 0.6) & (pa < 0.03 * pa.sum()) & (np.arange(k) != body))[piece[a.T[:, 0]]] & ~tuft, "stiff loose pieces on the head")
    # the inside of the mouth, folds and what clothes cover
    open_ = cavities(sk, (m > 0) & furry)
    shut = open_ <= SHUT
    if rim is not None:
        rim.append(rims(sk, (m > 0) & furry))
        shut &= ~(rim[0] > 0)
    off(shut, "inside the mouth, in folds and under clothes")
    # eyes: a rim around them, and the lids where they move
    eye = np.array([kinds.get(i) == "eyes" for i in ids] + [False])[part]
    turns = [i for i, j in enumerate(a.joints) if j["kind"] == 6]
    if turns:  # eyes that share the body's material: what turns with the eye bones
        ball = (a.S[:, turns].max(1) > 0.3)[a.T].all(1)
        eye |= ball
        off(ball, "the eyes")
    pts = np.unique(a.T[eye]) if eye.any() else np.zeros(0, int)
    if eye_mid is not None and len(pts):
        pts = pts[np.linalg.norm(a.P[pts] - eye_mid, axis=1) < 0.16]
    if len(pts):
        from mathutils.kdtree import KDTree
        kd = KDTree(len(pts))
        for i, p in enumerate(a.P[pts]):
            kd.insert(p, i)
        kd.balance()
        close = np.nonzero((head > 0.3) & (m > 0) & furry)[0]
        d = np.full(n, 1.0)
        d[close] = [kd.find(sk.mid[i])[2] for i in close]
        off(d < 0.0025, "the rims of the eyes")
        near = (d < 0.030) & (m > 0)   # short at the rim, full length 3 cm away: nothing hangs over the eye
        m[near] *= 0.3 + 0.7 * st((d[near] - 0.0025) / 0.0275)
        sk.eye_far, sk.eye_near = d, lambda p: kd.find(p)[2]
    else:
        sk.eye_far = np.full(n, 1.0)
    if a.blink is not None:
        # The hairs stay where they are in a blink. Most lids only slide along under them: that keeps its fur. Bare is what
        # has no skin under it any more once the eye is shut.
        moves = np.linalg.norm(a.blink, axis=1)[a.T].max(1)
        lids = (moves > 0.004) & ((sk.eye_far < 0.030) | (not len(pts)) | (moves > 0.012)) & (m > 0) & furry
        cand = np.nonzero(lids)[0]
        if len(cand):
            lids[cand] = left_by_blink(a, sk, cand)
        log("fur: a blink moves %.0f cm2 by over 4 mm, %.0f by over 12 mm, %.0f of it at the eyes" % tuple(sk.area[x & furry].sum() * 1e4 for x in (moves > 0.004, moves > 0.012, lids)))
        off(lids, "the eyelids")
    # nose: the tip of the snout, and what has its colour around it
    col = sk.color(a.UV[a.T].mean(1))
    tone = lambda c: np.stack([c.sum(-1) / 3 * 0.8, c[..., 0] - c[..., 1], c[..., 1] - c[..., 2]], -1)
    T = tone(col)
    dn = np.linalg.norm(sk.mid - sk.nose, axis=1)
    off((dn < 0.012) & (head > 0.5), "the nose")
    ring, tip = (dn > 0.045) & (dn < 0.10) & (head > 0.5) & furry & (m > 0), (dn < 0.012) & (head > 0.5)
    if ring.any() and tip.any():
        cn, cr = np.median(T[tip], 0), np.median(T[ring], 0)
        if np.linalg.norm(cn - cr) > 0.10:
            like = np.nonzero((dn < 0.045) & (head > 0.5) & (np.linalg.norm(T - cn, axis=1) < 0.6 * np.linalg.norm(T - cr, axis=1)))[0]
            if len(like):   # a nose is the same on both sides; a marking on one half of the face is not a nose
                from mathutils.kdtree import KDTree
                mid = 0.0 if abs(sk.nose[0]) < 0.03 else float(sk.nose[0])   # the tip it found can sit a little to one side
                kd2 = KDTree(len(like))
                for i, t in enumerate(like):
                    kd2.insert(sk.mid[t], i)
                kd2.balance()
                both = np.zeros(n, bool)
                both[[t for t in like if kd2.find((2 * mid - sk.mid[t][0], sk.mid[t][1], sk.mid[t][2]))[2] < 0.008]] = True
                if sk.area[both].sum() < 0.75 * sk.area[like].sum():   # colour can't tell: a clean round tip, not ragged patches
                    both = (np.linalg.norm(sk.mid - np.array([mid, sk.nose[1], sk.nose[2]]), axis=1) < 0.018) & (head > 0.5)
                off(both, "the nose")
    # palms, pads and soles; claws at the ends of fingers and toes go by their colour
    for s in "LR":
        q = palm(a, at, s)
        hand = share(s + "_Hand")
        off((hand > 0.5) & ((sk.fn @ q) > 0.45), "palms and pads")
        fine = (hand > 0.5) & furry
        foot = share(s + "_Foot")
        off((foot > 0.4) & (sk.fn[:, 2] < -0.45), "soles and pads")
        for sel, up, name in (((hand > 0.5), sk.fn @ -q, "palms and pads"), ((foot > 0.5), sk.fn[:, 2], "soles and pads")):
            ref = sel & furry & (up > 0.5)
            if ref.sum() > 10:
                c = np.median(T[ref], 0)
                away = np.linalg.norm(T - c, axis=1)
                # the colour of the pads themselves, and only from underneath: markings on the sides keep their fur
                under = sel & furry & (up < -0.6)
                pad = np.median(T[under], 0) if under.sum() > 10 else None
                if pad is not None and np.linalg.norm(pad - c) > 0.12:
                    off(sel & (up < -0.1) & (away > 0.12) & (np.linalg.norm(T - pad, axis=1) < 0.7 * away), name)
                # nails: small spots of another colour right at the ends
                end = sk.mid @ unit(at[s + "_Hand"] - at[s + "_Forearm"]) if sel is not None and name.startswith("palms") else -sk.mid[:, 1]
                if fine.any():
                    e = end[sel & furry]
                    tips = sel & furry & (end > np.percentile(e, 97))
                    if tips.any():
                        off(sel & (away > 0.16) & (end > np.percentile(e, 80)) & (np.linalg.norm(T - np.median(T[tips], 0), axis=1) < 0.7 * away), "claws")
    # thin skin of wings, unless picked by hand
    wing = a.wing[a.T].all(1)
    kinds4 = [i for i, j in enumerate(a.joints) if j["kind"] == 4]
    if kinds4:
        wing |= a.S[:, kinds4].sum(1)[a.T].min(1) > 0.5
    thin = np.zeros(n, bool)
    for i in np.nonzero(wing & furry & (m > 0))[0]:
        thin[i] = sk.ray(sk.mid[i] - sk.fn[i] * 0.0003, -sk.fn[i], 0.02)[0] < 0.012
    if kinds4:  # wings with bones of their own stay bare as a whole: tufts on their struts alone look like a mistake
        thin |= wing & (a.S[:, kinds4].sum(1)[a.T].min(1) > 0.5)
    off(thin & ~np.isin(part, [i for i, x in enumerate(ids) if x in picked]), "wings")
    kinds3 = [i for i, j in enumerate(a.joints) if j["kind"] == 3]
    if kinds3:
        # a whisker is a piece of its own or thin; the skin around its root moves along a bit and keeps its fur
        sh = a.S[:, kinds3].sum(1); hair = (sh[a.T].max(1) > 0.3) & furry & (m > 0)
        alone = (np.bincount(piece, sh > 0.3, k) / np.maximum(np.bincount(piece, minlength=k), 1) > 0.5)[piece[a.T[:, 0]]]
        for i in np.flatnonzero(hair & ~alone):
            hair[i] = sk.ray(sk.mid[i] - sk.fn[i] * 0.0003, -sk.fn[i], 0.02)[0] < 0.005
        off(hair, "whiskers")
    tot = float(sk.area[furry].sum())
    log("fur: left bare: " + (", ".join(f"{k} {v * 1e4:.0f} cm2" for k, v in sorted(why.items(), key=lambda x: -x[1])) or "nothing") + f" of {tot * 1e4:.0f} cm2")
    return m, {k: round(v * 1e4) for k, v in why.items()}


def lengths(sk, opt):
    """Metres per point, and the person's setting per part of the body (0 = none there)."""
    a = sk.a
    L, G = np.zeros(len(a.P)), np.zeros(len(a.P))
    for i, n in enumerate(a.names):
        p = plain_joint(n)
        g = opt[GROUP.get(p, "body")]
        L += a.D[:, i] * LENGTH.get(p, 0.018)
        G += a.D[:, i] * g
    head = a.share("Head")
    d = np.linalg.norm(a.P - sk.nose, axis=1)
    L = L * (1 - head) + head * (0.0035 + 0.0125 * st((d - 0.02) / 0.20))  # snout short, cheeks and back of the head longer
    if a.S.shape[1]:
        kind = np.array([j["kind"] for j in a.joints])
        s = np.clip(a.S.sum(1), 0, 1)
        on = np.where(s > 0, a.S @ np.array([SWING_LENGTH[k] for k in kind]) / np.maximum(a.S.sum(1), 1e-9), 0)
        L = L * (1 - s) + on * s
        t = np.clip(a.S[:, kind == 0].sum(1), 0, 1)
        G = G * (1 - t) + opt["tail"] * t
    return sk.smooth(L, 3), G


def scatter(rng, sk, w, count):
    """`count` places on the skin, thick as `w` (per triangle) says, and evenly apart: of four times as many random ones those
    are kept that have no neighbour too close, and only then, where there is still room, the others."""
    total = w.sum()
    n = 4 * count
    tri = np.searchsorted(np.cumsum(w), rng.random(n) * total * (1 - 1e-12))
    u, v = np.sqrt(rng.random(n)), rng.random(n)
    bar = np.stack([1 - u, u * (1 - v), u * v], 1)
    p = (sk.a.P[sk.a.T[tri]] * bar[..., None]).sum(1)
    apart = np.sqrt(total / count * sk.area[tri] / np.maximum(w[tri], 1e-12))  # the side of the square one place has for itself
    kd = KDTree(n)
    for i, x in enumerate(p.tolist()):
        kd.insert(x, i)
    kd.balance()
    left, take = np.ones(n, bool), []
    for close in (0.86, 0.7, 0.5, 0.0):
        for i in np.nonzero(left)[0].tolist():
            if len(take) >= count:
                break
            if left[i]:
                take.append(i)
                left[i] = False
                if close:
                    for _, k, _ in kd.find_range(p[i].tolist(), float(apart[i] * close)):
                        if left[k] and sk.fn[tri[k]] @ sk.fn[tri[i]] > 0:
                            left[k] = False
        if len(take) >= count:
            break
        left = np.ones(n, bool)
        left[take] = False
        near = np.array(take)
        next_ = {0.86: 0.7, 0.7: 0.5, 0.5: 0.0}.get(close, 0.0)
        if next_:
            for i in near.tolist():
                for _, k, _ in kd.find_range(p[i].tolist(), float(apart[i] * next_)):
                    if sk.fn[tri[k]] @ sk.fn[tri[i]] > 0:
                        left[k] = False
    take = np.array(take)
    return tri[take], bar[take]


def shares(p, t):
    """Corner shares of points p on triangles t (n x 3 x 3)."""
    e0, e1, e2 = t[:, 1] - t[:, 0], t[:, 2] - t[:, 0], p - t[:, 0]
    d00, d01, d11, d20, d21 = (e0 * e0).sum(1), (e0 * e1).sum(1), (e1 * e1).sum(1), (e2 * e0).sum(1), (e2 * e1).sum(1)
    q = np.maximum(d00 * d11 - d01 * d01, 1e-20)
    v, w = (d11 * d20 - d01 * d21) / q, (d00 * d21 - d01 * d20) / q
    b = np.clip(np.stack([1 - v - w, v, w], 1), 0, 1)
    return b / b.sum(1, keepdims=True)


class Tufts:
    """Places, roots and shares of a set of tufts."""


def shape(rng, sk, f, L, tri, bar, opt, wide):
    """The tufts at these places: roots on the skin, tips in the air. Drops those that would stick into something."""
    a = sk.a
    T, P, N = a.T, a.P, a.N
    c = (P[T[tri]] * bar[..., None]).sum(1)
    n = unit((N[T[tri]] * bar[..., None]).sum(1))
    bad = (n * sk.fn[tri]).sum(1) < 0.3
    n[bad] = sk.fn[tri][bad]
    d = (f[T[tri]] * bar[..., None]).sum(1)
    d = unit(d - n * (d * n).sum(1, keepdims=True))
    s = np.cross(n, d)
    yaw = np.radians(11) * opt["messy"] * rng.normal(size=len(tri))
    d, s = d * np.cos(yaw)[:, None] + s * np.sin(yaw)[:, None], s * np.cos(yaw)[:, None] - d * np.sin(yaw)[:, None]
    ln = (L[T[tri]] * bar).sum(1) * rng.uniform(0.8, 1.2, len(tri))
    w = np.minimum(WIDTH * opt["width"] * wide, 0.42 * ln)  # short fur is finer
    K = STRANDS
    m = len(tri)
    root_t, root_b = np.zeros((m, K + 1), int), np.zeros((m, K + 1, 3))
    root_p, ok = np.zeros((m, K + 1, 3)), np.ones(m, bool)
    slant = rng.uniform(-0.5, 0.5, m) * opt["messy"]
    side = (np.arange(K + 1) - K / 2)
    want = c[:, None] + s[:, None] * (side[None, :, None] * w[:, None, None]) + d[:, None] * ((side[None, :] * slant[:, None] + rng.uniform(-0.9, 0.9, (m, K + 1)) * opt["messy"]) * w[:, None])[..., None]
    for i in range(m):
        for k in range(K + 1):
            h = sk.furry_tree.find_nearest(Vector(want[i, k]), 0.004 + 1.2 * float(w[i]))
            if h[0] is None:
                ok[i] = False
                break
            t = sk.furry_id[h[2]]
            if sk.fn[t] @ n[i] < 0.35:
                ok[i] = False
                break
            root_t[i, k], root_p[i, k] = t, h[0]
    q = ok.nonzero()[0]
    root_b[q] = shares(root_p[q].reshape(-1, 3), P[T[root_t[q].ravel()]]).reshape(-1, K + 1, 3)
    root_b[q], deep = settle(sk, root_t[q], root_b[q])
    root_p[q] = (P[T[root_t[q]]] * root_b[q][..., None]).sum(2)
    under = np.zeros((m, K + 1))
    under[q] = deep
    # tips
    lift = np.radians(LIFT * opt["lift"]) * rng.uniform(0.7, 1.3, (m, K))
    close = np.arctan2(np.linspace(1, -1, K)[None] * 0.75 * w[:, None], ln[:, None])  # and their tips lean together, as fur does
    turn = np.radians(8) * opt["messy"] * rng.normal(size=(m, K)) + close
    lock = 1 - 0.28 * np.abs(np.linspace(-1, 1, K))  # the middle hairs of a tuft are the longest
    length = ln[:, None] * lock * rng.uniform(1 - 0.30 * min(opt["messy"], 1.5), 1.08, (m, K))
    h = d[:, None] * np.cos(turn)[..., None] + s[:, None] * np.sin(turn)[..., None]
    h = h * np.cos(lift)[..., None] + n[:, None] * np.sin(lift)[..., None]
    base = (root_p[:, :-1] + root_p[:, 1:]) / 2
    for i in q:
        # nothing may be in the way: another limb, clothes, the skin itself in a hollow
        o = c[i] + n[i] * 0.0012
        r = unit(h[i].mean(0))
        free = sk.ray(o, r, float(ln[i]) * 1.05)[0]
        if free < ln[i] * 1.05:
            if free < max(0.4 * ln[i], 0.003):
                ok[i] = False
            length[i] *= 0.85 * free / ln[i]
    tip = base + h * length[..., None]
    # last look: a root that still comes out in some pose, or a tuft squeezed together at one corner isn't worth it
    i = np.nonzero(ok)[0]
    if len(i):
        gone = sk.moves.out(T[root_t[i]].reshape(-1, 3), root_b[i].reshape(-1, 3), (root_p[i] - n[i][:, None] * under[i][..., None]).reshape(-1, 3)).reshape(-1, K + 1).max(1) > LOOSE
        spread = np.linalg.norm(np.diff(root_p[i], axis=1), axis=2)
        gone |= (spread.sum(1) < 0.45 * K * w[i]) | (spread.max(1) > 3.0 * w[i])  # or pulled apart into one broad flap
        ok[i[gone]] = False
    x = Tufts()
    x.tri, x.bar, x.root_t, x.root_b = (y[ok] for y in (tri, bar, root_t, root_b))
    n, d, s = n[ok], d[ok], s[ok]
    x.root, x.tip = root_p[ok] - n[:, None] * under[ok][..., None], tip[ok]
    # Light: the root is lit like the skin it comes out of; the tips lean, each hair its own way, or fur of one colour would show no hairs
    lean = rng.normal(size=(len(n), K)) * 0.20
    x.root_n = unit((N[T[x.root_t]] * x.root_b[..., None]).sum(2))
    x.tip_n = unit(n[:, None] + s[:, None] * lean[..., None] + d[:, None] * (0.08 + 0.12 * rng.random((len(n), K)))[..., None])
    x.place = c[ok]
    x.keep = lambda k, z=x: cut(z, k)
    return x


def cut(x, k):
    for name in ("tri", "bar", "root_t", "root_b", "root", "tip", "root_n", "tip_n", "place"):
        setattr(x, name, getattr(x, name)[k])
    return x


def mix(x, tri, bar):
    """What a value per point is at places on the skin."""
    s = bar.reshape(bar.shape + (1,) * (x.ndim - 1))
    return (x[tri] * s).sum(1)


def four(w):
    """The movement files keep four joints a point; what the others had goes to those four."""
    if w.shape[1] <= 4:
        return w
    k = np.argsort(-w, 1, kind="stable")[:, :4]  # as small.quant
    cut_ = np.zeros_like(w)
    np.put_along_axis(cut_, k, np.take_along_axis(w, k, 1), 1)
    return cut_ * (w.sum(1) / np.maximum(cut_.sum(1), 1e-9))[:, None]


def points(sk, x):
    """The tufts as points: everything Avatar.grow() wants, with the shares of the skin under each root."""
    a, K, m = sk.a, STRANDS, len(x.tri)
    c_t, c_b = a.T[x.tri], x.bar
    r_t, r_b = a.T[x.root_t].reshape(-1, 3), x.root_b.reshape(-1, 3)

    def both(v):  # a tip moves with the root it stands on
        r = mix(v, r_t, r_b).reshape((m, K + 1) + v.shape[1:])
        return np.concatenate([r, r[:, :-1]], 1).reshape((m * TUFT_V,) + v.shape[1:])
    # texture: each root its own place if it lies on the same piece of the sheet, else the middle of the tuft
    uc = mix(a.UV, c_t, c_b)
    ur = mix(a.UV, r_t, r_b).reshape(m, K + 1, 2)
    e = a.P[c_t]
    scale = np.linalg.norm(a.UV[c_t][:, 1] - a.UV[c_t][:, 0], axis=1) / np.maximum(np.linalg.norm(e[:, 1] - e[:, 0], axis=1), 1e-6)
    d3 = np.linalg.norm(x.root - x.place[:, None], axis=2)
    far = np.linalg.norm(ur - uc[:, None], axis=2) > 3.0 * scale[:, None] * d3 + 2 / 4096
    ur = np.where(far.any(1)[:, None, None], uc[:, None], ur)
    ut = (ur[:, :-1] + ur[:, 1:]) / 2
    P = np.concatenate([x.root, x.tip], 1).reshape(-1, 3)
    N = np.concatenate([x.root_n, x.tip_n], 1).reshape(-1, 3)
    D = both(a.D)
    _, w = np.arange(len(D)), rig.top4(D)
    D = np.zeros_like(D)
    np.add.at(D, (np.arange(len(D))[:, None], w[0]), w[1])
    S, F = both(a.S), both(a.F)
    S, F = four(S), four(F)
    s, g = S.sum(1), F.sum(1)
    S[(s < g)], F[(s >= g)] = 0, 0  # a point follows springs or fingers, see small.one_mover
    # a whole tuft follows the same of the two, or it would tear
    gs = g.reshape(m, -1).mean(1) > s.reshape(m, -1).mean(1)
    mixed = ((s.reshape(m, -1) > 0.002) & (g.reshape(m, -1) > 0.002)).any(1)
    S[np.repeat(gs & mixed, TUFT_V)] = 0
    F[np.repeat(~gs & mixed, TUFT_V)] = 0
    K1 = K + 1
    one = np.array([(k, k + 1, K1 + k) for k in range(K)])
    T = (np.arange(m)[:, None, None] * TUFT_V + one[None]).reshape(-1, 3)
    src = np.concatenate([r_t.reshape(m, K1, 3), r_t.reshape(m, K1, 3)[:, :-1]], 1).reshape(-1, 3)
    at_ = np.concatenate([r_b.reshape(m, K1, 3), r_b.reshape(m, K1, 3)[:, :-1]], 1).reshape(-1, 3)
    out = dict(ct=src, cb=at_, P=P, N=N, UV=np.concatenate([ur, ut], 1).reshape(-1, 2), D=D, S=S, F=F, blink=None if a.blink is None else both(a.blink), faces=[both(d) for _, d in a.faces], T=T)
    # outward, like the skin
    q = P[T]
    n = np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0])
    out["T"] = np.where(((n * N[T[:, 2]]).sum(1) < 0)[:, None], T[:, [1, 0, 2]], T)
    return out


def side(a, D, T):
    """Which part the mod would draw these triangles with (rig.rule), and whether that part has all their bones.
    Turns a triangle so that it starts with the point that puts it on the wanted one. (legs?, fine, triangles)"""
    leg = np.array([n in rig.LEG_JOINTS for n in a.names])
    spine = np.array([n.lower().startswith("spine") for n in a.names])
    low = np.array([n[2:] in ("Calf", "Foot") for n in a.names])
    hips = a.col("Hips")
    dom = np.argmax(D, 1)
    off_leg, on_low = D[:, ~leg].sum(1), D[:, low].sum(1)
    back = D[:, spine].max(1)
    need_body, need_leg = off_leg[T].max(1) > 0.012, on_low[T].max(1) > 0.012
    up, hip = ~leg[dom], dom == hips
    first = np.where(up, 0, np.where(hip, 1, 2))[T].argmin(1)
    R = np.where(need_body[:, None], np.take_along_axis(T, (np.arange(3)[None] + first[:, None]) % 3, 1), T)
    is_leg = leg[dom[R[:, 0]]] & ~((dom[R[:, 0]] == hips) & (back[R].max(1) > 0.0205))
    fine = np.where(is_leg, ~need_body, ~need_leg)
    return is_leg, fine, R


def per_part(a, leg):
    out = {}
    for name, t in (("legs", leg), ("body", ~leg)):
        q = a.T[t]
        out[name] = dict(t=len(q), v=len(np.unique(q)), b=rig.blocks(a.P, q)[1])
    return out


def grow(a, at, src, fur, parts, ids, kinds, eye_mid, tex, log, warn, step=lambda *x: None):
    """Puts the hairs on. Returns the report."""
    rng = np.random.default_rng(20)
    a.J, a.W, _ = rig.top4(a.D)
    a.S, a.F = four(a.S), four(a.F)  # what the files will hold: the roots must go by that
    opt = {k: fur[k] for k in fur_choice.RANGES}
    amount = fur["amount"] / 100
    part = part_of(a, src)
    part, more = refine(a, at, part, np.array([parts.get(i, 0.0) for i in ids] + [0.0])[part] > 0)
    if more:
        log(f"fur: {more} points more on skin that bends a lot")
    sk = Skin(a, at, tex)
    head = a.share("Head") > 0.8
    hp = a.P[head & (np.abs(a.P[:, 0] - at["Head"][0]) < 0.03)]
    sk.nose = hp[np.argmin(hp[:, 1] + 0.3 * np.abs(hp[:, 2] - (eye_mid[2] - 0.03 if eye_mid is not None else at["Head"][2])))] if len(hp) else at["Head"] + [0, -0.12, 0.05]
    dens = np.array([parts.get(i, 0.0) for i in ids] + [0.0])[part]
    dens[(sk.area < 1e-10) | (part < 0)] = 0
    furry = dens > 0
    if not furry.any():
        warn("fur_none", "No part was found that looks like fur, so no hairs were added. Under Fur, pick the parts that should get some.")
        return None
    picked = set(ids) if fur["mode"] == "pick" else {i for i in fur["parts"] if fur["parts"][i] > 0}
    mask, why = bare(sk, part, furry, ids, kinds, eye_mid, log, picked if fur["mode"] == "pick" else set())
    f = flow(sk)
    L, G = lengths(sk, opt)
    L = np.maximum(L * opt["length"] * np.clip(G, 0.25, 2.0), 0.002)
    dens = dens * mask * np.where(G[a.T].mean(1) < 0.05, 0, 1)
    ok = dens > 0
    if not ok.any():
        warn("fur_none", "There was no open fur on the chosen parts, so no hairs were added.")
        return None
    sk.furry_id = np.nonzero(ok)[0]
    sk.furry_tree = BVHTree.FromPolygons(a.P.tolist(), a.T[sk.furry_id].tolist())

    sk.moves = Moves(a, at)

    # how many: enough to cover the skin the chosen number of times, at most what fits
    leg = rig.rule(a)
    base = per_part(a, leg)
    len_t = L[a.T].mean(1)
    one = STRANDS * np.minimum(WIDTH * opt["width"], 0.42 * len_t) * len_t / 2  # skin one tuft covers
    tufts = np.array([kinds.get(i) == "tufts" for i in ids] + [False])[part]  # modelled fluff looks furry already
    want_t = np.where(tufts, 0.5, 1.0) * dens * sk.area / one * FULL_COVER
    room = {}
    for name, t in (("legs", leg), ("body", ~leg)):
        b = base[name]
        room[name] = max(0, int(min((PART_POINTS - 300 - b["v"]) / TUFT_V, (62200 - b["b"]) / (TUFT_V * 1.09), (60000 - b["t"]) / TUFT_T)))
    want = {name: float(want_t[t].sum()) for name, t in (("legs", leg), ("body", ~leg))}
    count = {k: min(want[k], MOST[k]) * amount for k in want}
    full = {k: count[k] > room[k] * 1.01 for k in want}
    # where tufts often don't work out (an elbow, a wrist), more are tried, or it stays thinner there than next to it
    limb = a.D.argmax(1)
    if a.S.shape[1]:
        limb = np.where(a.S.sum(1) > 0.5, len(a.names) + a.S.argmax(1), limb)
    limb = (2 * limb + (np.sort(a.D, 1)[:, -2] > 0.2))[a.T[:, 0]]  # a joint's own skin and the bend next to it
    tri, bar = scatter(rng, sk, want_t, 3000)
    kept = shape(rng, sk, f, L * 1.5, tri, bar, opt, 2.0).tri
    tried, came = (np.bincount(limb[x], minlength=limb.max() + 1) for x in (tri, kept))
    luck = np.clip((came + 4) / (tried + 5), 0.25, 1)[limb]
    got, made = [], {}
    for name, t in (("legs", leg), ("body", ~leg)):
        n = int(min(count[name], room[name]))
        wide = np.clip((want[name] / max(n, 1)) ** 0.5, 1.0, 2.2)  # fewer than wished: each a little bigger, so the skin is still covered
        need, tries = n, 0
        while need > 40 and tries < 3:
            tri, bar = scatter(rng, sk, np.where(t, want_t / luck, 0), int(need * 1.4) + 1)
            x = shape(rng, sk, f, L * wide ** 0.6, tri, bar, opt, wide)
            q = points(sk, x)
            is_leg, fine, R = side(a, q["D"], q["T"])
            q["T"] = R
            is_leg = is_leg.reshape(-1, TUFT_T)  # at the hips a tuft may belong to the other part than its skin: fine, if all of it does
            right = fine.reshape(-1, TUFT_T).all(1) & (is_leg == is_leg[:, :1]).all(1)
            if (rig_eyes(a, q)).any():
                right &= ~rig_eyes(a, q).reshape(-1, TUFT_T).any(1)
            got.append(take(q, right, need))
            need -= len(got[-1]["P"]) // TUFT_V
            tries += 1
        made[name] = sum(len(g["P"]) for g in got) // TUFT_V - sum(made.values())
    if not sum(made.values()):
        warn("fur_none", "There was no room or no open fur on the chosen parts, so no hairs were added.")
        return None
    q = join(got)
    q = limit_faces(a, q, log)
    tot = len(q["P"]) // TUFT_V
    order = rng.permutation(tot)  # the first few are also drawn far away
    q = take(q, order, tot)
    n0, t0 = len(a.P), len(a.T)
    extend_cloth(a, q, n0)
    a.grow(q["P"], q["N"], q["UV"], q["D"], q["S"], q["F"], q["blink"], q["faces"], wing=False)
    a.T = np.concatenate([a.T, q["T"] + n0])
    a.roots = (q["ct"], q["cb"])  # which corners of the skin each hair point belongs to, for the test
    a.J, a.W, _ = rig.top4(a.D)
    # exactly what the mod will count
    while True:
        leg = rig.rule(a)
        now, V, Tn = per_part(a, leg), len(a.P), len(a.T)
        over = max(max(now[k]["t"] * V / Tn / PART_POINTS, now[k]["v"] / 54500, now[k]["b"] / BLOCK_POINTS, now[k]["t"] / 64500) for k in now)
        if over <= 1:
            break
        worst = max(now, key=lambda k: max(now[k]["t"] * V / Tn / PART_POINTS, now[k]["v"] / 54500, now[k]["b"] / BLOCK_POINTS))
        hair_leg = leg[t0:].reshape(-1, TUFT_T)[:, 0]
        mine = np.nonzero(hair_leg == (worst == "legs"))[0]
        drop = mine[-max(1, int(len(mine) * min(1.15 * (over - 1) + 0.005, 0.5))):]
        if not len(mine):
            raise FurError("There is no room left for fur on this avatar. Hide some parts, or pick a lower detail.")
        keep = np.ones(len(hair_leg), bool)
        keep[drop] = False
        shrink(a, n0, t0, keep)
        full[worst] = True
    leg = rig.rule(a)
    hair_leg = leg[t0:].reshape(-1, TUFT_T)[:, 0]
    n = len(hair_leg)
    far = int(n * FAR)
    rep = dict(tufts=n, hairs=n * STRANDS, points=n * TUFT_V, triangles=n * TUFT_T, body=int((~hair_leg).sum()) * STRANDS, legs=int(hair_leg.sum()) * STRANDS,
               wished=int(sum(count.values())) * STRANDS, cover=int(sum(want.values())) * STRANDS, limit=bool(any(full.values())), first=n0, far=n0 + far * TUFT_V, area_cm2=round(float(sk.area[ok].sum() * 1e4)),
               bare=why, parts=sorted(i for i in parts), base={k: base[k]["t"] for k in base}, now={k: now[k] for k in now},
               per_part={ids[i]: round(float(sk.area[(part == i) & ok].sum() * 1e4)) for i in range(len(ids)) if ((part == i) & ok).any()})
    log(f"fur: {rep['hairs']} hairs ({rep['body']} on the body part, {rep['legs']} on the legs part) on {rep['area_cm2']} cm2, wished {rep['wished']}; points {now['body']['v']} + {now['legs']['v']}, in blocks {now['body']['b']} + {now['legs']['b']}")
    if rep["limit"]:
        log("fur: the limit of the game's outfit parts is reached")
    return rep


def rig_eyes(a, q):
    """Hairs the mod would take for eyes (rig.eyes)."""
    k = q["T"][:, 0]
    uv = q["UV"][k]
    return (np.argmax(q["D"], 1)[k] == a.col("Head")) & (uv[:, 0] > 0.77) & (uv[:, 0] < 0.99) & (uv[:, 1] > 0.49) & (uv[:, 1] < 0.76)


def take(q, which, most):
    """Some of the tufts: a mask, or their numbers in a new order."""
    i = np.nonzero(which)[0] if which.dtype == bool else which
    if len(i) > most:
        i = i[np.sort(np.random.default_rng(3).permutation(len(i))[:most])]
    p = (i[:, None] * TUFT_V + np.arange(TUFT_V)).ravel()
    t = (i[:, None] * TUFT_T + np.arange(TUFT_T)).ravel()
    out = {k: (None if q[k] is None else q[k][p]) for k in ("P", "N", "UV", "D", "S", "F", "blink", "ct", "cb")}
    out["faces"] = [d[p] for d in q["faces"]]
    out["T"] = q["T"][t] % TUFT_V + np.repeat(np.arange(len(i)), TUFT_T)[:, None] * TUFT_V
    return out


def join(got):
    n, out = 0, {}
    for k in ("P", "N", "UV", "D", "S", "F", "ct", "cb"):
        out[k] = np.concatenate([g[k] for g in got])
    out["blink"] = None if got[0]["blink"] is None else np.concatenate([g["blink"] for g in got])
    out["faces"] = [np.concatenate([g["faces"][i] for g in got]) for i in range(len(got[0]["faces"]))]
    T = []
    for g in got:
        T.append(g["T"] + n)
        n += len(g["P"])
    out["T"] = np.concatenate(T)
    return out


def limit_faces(a, q, log):
    """The mod takes 60,000 moving points and 400,000 moves in the face file. The hairs with the most moves make room."""
    if not a.faces:
        return q
    moves = lambda ds: np.stack([np.linalg.norm(d, axis=1) > 0.00015 for d in ds]).sum(0)
    skin, hair = moves([d for _, d in a.faces]), moves(q["faces"])
    per = hair.reshape(-1, TUFT_V).sum(1)
    left_r, left_p = 385000 - skin.sum(), 58500 - (skin > 0).sum()
    moving = (hair > 0).reshape(-1, TUFT_V).any(1)
    drop = np.zeros(len(per), bool)
    rng = np.random.default_rng(5)
    while per[~drop].sum() > max(left_r, 0) or (moving & ~drop).sum() * TUFT_V > max(left_p, 0):
        i = np.nonzero(moving & ~drop)[0]
        if not len(i):
            break
        drop[rng.choice(i, max(1, len(i) // 12), replace=False)] = True
    if drop.any():
        log(f"fur: {int(drop.sum())} tufts on the face less, the face file has room for no more moves")
        q = take(q, ~drop, len(per))
    return q


def net_share(on, corners, share):
    """The four nodes of the wing's net a place on the skin hangs on, how much it hangs, and what share of the nodes was left out."""
    sums, tot = {}, 0.0
    for v, b in zip(corners, share):
        if v in on and b > 0:
            i, w, s = on[v]
            tot += b * s
            for x, y in zip(i, w):
                sums[int(x)] = sums.get(int(x), 0.0) + b * s * float(y)
    best = sorted(sums.items(), key=lambda x: -x[1])[:4]
    t = sum(y for _, y in best)
    return [(x, y / t) for x, y in best if t > 0], tot, 1 - t / max(sum(sums.values()), 1e-9) if sums else 0.0


def extend_cloth(a, q, n0):
    """Hairs on a wing's net hang on its nodes like the skin under their root."""
    if not a.cloth:
        return
    on = {int(v): (i, w, s) for v, i, w, s in a.cloth["pts"]}
    near = np.zeros(n0, bool)
    near[list(on)] = True
    for k in np.nonzero(near[q["ct"]].any(1))[0]:
        best, tot, _ = net_share(on, q["ct"][k].tolist(), q["cb"][k].tolist())
        if tot > 0.004 and best:
            a.cloth["pts"].append((n0 + int(k), [x for x, _ in best], [y for _, y in best], tot))


def shrink(a, n0, t0, keep):
    """Takes tufts out again."""
    p = np.concatenate([np.ones(n0, bool), np.repeat(keep, TUFT_V)])
    t = np.concatenate([np.ones(t0, bool), np.repeat(keep, TUFT_T)])
    new = np.cumsum(p) - 1
    a.T = new[a.T[t]]
    for k in ("P", "N", "UV", "D", "S", "F", "vid", "wing", "J", "W"):
        setattr(a, k, getattr(a, k)[p])
    if a.blink is not None:
        a.blink = a.blink[p]
    a.faces = [(n, d[p]) for n, d in a.faces]
    a.roots = tuple(x[p[n0:]] for x in a.roots)
    if a.cloth:
        a.cloth["pts"] = [(int(new[v]), i, w, s) for v, i, w, s in a.cloth["pts"] if p[v]]


def write(path, a, rep):
    """MFUR, 1, points, the first hair's point, the first point that is only drawn close up."""
    with open(path, "wb") as f:
        f.write(struct.pack("<4s4I", b"MFUR", 1, len(a.P), rep["first"], rep["far"]))
