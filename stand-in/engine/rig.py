"""The finished model as plain arrays, and what is done to it after Blender has written it: forearms laid on the
game's bones, smoother elbows, knees and waist, forearms that turn with the hand, and every triangle on the outfit
part that has the bones it needs.

No Blender in here but the vertex numbers.
Places are the game's: X = the character's left, -Y = forward, Z = up, metres. The GLB has (x, z, -y).
"""
import json
import struct

import numpy as np

LEG_JOINTS = {"Hips", "L_Thigh", "R_Thigh", "L_Calf", "R_Calf", "L_Foot", "R_Foot"}
TRUNK = ("Hips", "Spine2", "Spine3", "Spine5", "L_Thigh", "R_Thigh")
CT = {5121: np.uint8, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
NC = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
ROLL = ((0, 0.15, 0.50, 0.80, 9), (0, 0, 0.5, 0.9, 0.9))  # share of the hand's turn along the forearm (0 elbow, 1 wrist)
ROLL_AT = (("A", 0.575), ("B", 0.855))
SPINE_SHARE = 0.021  # the mod sends a triangle that starts on the hips to the body part from 2 % on the spine


def st(x):
    x = np.clip(x, 0, 1)
    return x * x * (3 - 2 * x)


def unit(v):
    v = np.asarray(v, float)
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-12)


def weld(P):
    """A number per point: points at the same place share it."""
    return np.unique(np.round(P * 1e5).astype(np.int64), axis=0, return_inverse=True)[1].reshape(-1)


def components(n, T):
    p = np.arange(n)
    while True:
        q = p.copy()
        m = np.minimum(np.minimum(q[T[:, 0]], q[T[:, 1]]), q[T[:, 2]])
        for k in range(3):
            np.minimum.at(q, T[:, k], m)
        q = q[q]
        if (q == p).all():
            return p
        p = q


def edges(T):
    E = np.unique(np.sort(np.concatenate([T[:, [0, 1]], T[:, [1, 2]], T[:, [2, 0]]]), 1), axis=0)
    return E[E[:, 0] != E[:, 1]]


def top4(W, least=1e-4):
    """The four biggest shares of each row, adding up to 1: (numbers, shares, most that got lost)."""
    q = np.argsort(-W, axis=1, kind="stable")[:, :4]
    w = np.take_along_axis(W, q, 1)
    if w.shape[1] < 4:
        q, w = (np.pad(x, ((0, 0), (0, 4 - x.shape[1]))) for x in (q, w))
    lost = float((1 - w.sum(1) / np.maximum(W.sum(1), 1e-9)).max()) if len(W) else 0.0
    w = w / np.maximum(w.sum(1, keepdims=True), 1e-9)
    q[w <= least], w[w <= least] = 0, 0
    return q, w / np.maximum(w.sum(1, keepdims=True), 1e-9), lost


class Avatar:
    """P places, N normals, UV, T triangles, D shares of the body's joints (names), and what springs, fingers and faces
    need per point: S shares of the swinging joints, F of the finger joints, blink and face offsets."""

    def __init__(self, path, log=print):
        self.log = log
        raw = open(path, "rb").read()
        jl = struct.unpack_from("<I", raw, 12)[0]
        self.js, self.bin = json.loads(raw[20:20 + jl]), raw[28 + jl:]
        self.names = [self.js["nodes"][j]["name"] for j in self.js["skins"][0]["joints"]]
        P, N, UV, T, D, V, n = [], [], [], [], [], [], 0
        for m in self.js["meshes"]:
            for p in m["primitives"]:
                a = p["attributes"]
                q = self.view(a["POSITION"]).astype(float)
                P.append(np.stack([q[:, 0], -q[:, 2], q[:, 1]], 1))
                q = self.view(a["NORMAL"]).astype(float)
                N.append(np.stack([q[:, 0], -q[:, 2], q[:, 1]], 1))
                UV.append(self.view(a["TEXCOORD_0"]).astype(float))
                T.append(self.view(p["indices"]).reshape(-1, 3).astype(np.int64) + n)
                j, w = self.view(a["JOINTS_0"]).astype(int), self.view(a["WEIGHTS_0"])
                w = w.astype(float) if w.dtype == np.float32 else w / np.iinfo(w.dtype).max
                d = np.zeros((len(j), len(self.names)))
                np.add.at(d, (np.arange(len(j))[:, None], j), w)
                D.append(d / np.maximum(d.sum(1, keepdims=True), 1e-9))
                V.append(self.view(a["_VID"]).reshape(-1) if "_VID" in a else np.full(len(j), -1))
                n += len(j)
        self.P, self.N, self.UV, self.T, self.D = (np.concatenate(x) for x in (P, N, UV, T, D))
        self.vid = np.rint(np.concatenate(V)).astype(np.int64)
        self.joints, self.fingers, self.cloth = [], [], None
        self.S, self.F = np.zeros((n, 0)), np.zeros((n, 0))
        self.blink, self.faces = None, []  # faces: [(movement, offsets)]
        self.wing = np.zeros(n, bool)      # points of a wing's sheet (cloth.py)

    def view(self, i):
        a = self.js["accessors"][i]
        v = self.js["bufferViews"][a["bufferView"]]
        dt, c = np.dtype(CT[a["componentType"]]), NC[a["type"]]
        o = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        if v.get("byteStride") not in (None, dt.itemsize * c):
            raise ValueError("the exported model is interleaved")
        return np.frombuffer(self.bin, dt, a["count"] * c, o).reshape(-1, c)

    def share(self, *names):
        k = [i for i, n in enumerate(self.names) if n in names]
        return self.D[:, k].sum(1)

    def col(self, name):
        return self.names.index(name)

    def swing(self, kind=None, anchor=None):
        k = [i for i, j in enumerate(self.joints) if (kind is None or j["kind"] == kind) and (anchor is None or j["anchor"] == anchor)]
        return self.S[:, k].sum(1) if k else np.zeros(len(self.P))

    def grow(self, P, N, UV, D, S, F, blink=None, faces=None, wing=True):
        """New points at the end."""
        k = len(P)
        self.P, self.N, self.UV = np.concatenate([self.P, P]), np.concatenate([self.N, N]), np.concatenate([self.UV, UV])
        self.D, self.S, self.F = np.concatenate([self.D, D]), np.concatenate([self.S, S]), np.concatenate([self.F, F])
        self.vid, self.wing = np.concatenate([self.vid, np.full(k, -1)]), np.concatenate([self.wing, np.full(k, wing)])
        if self.blink is not None:
            self.blink = np.concatenate([self.blink, np.zeros((k, 3)) if blink is None else blink])
        self.faces = [(n, np.concatenate([d, np.zeros((k, 3)) if faces is None else faces[i]])) for i, (n, d) in enumerate(self.faces)]

    # ------------------------------------------------------------ the file
    def save(self, path, at=None):
        """Writes the model as one mesh. `at` holds the game's joint places; the forearms' extra joints go on them."""
        js = json.loads(json.dumps(self.js))
        out, views, accs = bytearray(), [], []

        def add(x, kind, target=None, ends=False):
            while len(out) % 4:
                out.append(0)
            v = dict(buffer=0, byteOffset=len(out), byteLength=x.nbytes)
            if target:
                v["target"] = target
            views.append(v)
            out.extend(x.tobytes())
            if kind is None:
                return len(views) - 1
            a = dict(bufferView=len(views) - 1, componentType={"f": 5126, "u1": 5121, "u2": 5123, "u4": 5125}[x.dtype.str[1:] if x.dtype.kind != "f" else "f"],
                     count=len(x) if kind != "SCALAR" else x.size, type=kind)
            if ends:
                a["min"], a["max"] = [float(q) for q in x.min(0)], [float(q) for q in x.max(0)]
            accs.append(a)
            return len(accs) - 1

        skin = js["skins"][0]
        ibm = self.view(skin["inverseBindMatrices"]).reshape(-1, 4, 4).astype(float)
        extra = self.names[len(ibm):]
        for name in extra:
            s, x = name[0], dict(ROLL_AT)[name[-1]]
            f = self.names.index(s + "_Forearm")
            G = np.linalg.inv(ibm[f].T)
            a, b = (np.array([q[0], q[2], -q[1]]) for q in (at[s + "_Forearm"], at[s + "_Hand"]))
            p = a + (b - a) * x
            loc = (np.linalg.inv(G) @ np.array([*p, 1.0]))[:3]
            js["nodes"].append(dict(name=name, translation=[float(q) for q in loc]))
            js["nodes"][skin["joints"][f]].setdefault("children", []).append(len(js["nodes"]) - 1)
            skin["joints"].append(len(js["nodes"]) - 1)
            G = G.copy()
            G[:3, 3] = p
            ibm = np.concatenate([ibm, np.linalg.inv(G).T[None]])
        J, W, lost = top4(self.D)
        if lost > 0.12:
            self.log(f"more than four joints on a point: up to {lost:.2f} of its share went to the others")
        yup = lambda v: np.stack([v[:, 0], v[:, 2], -v[:, 1]], 1).astype("<f4")
        att = dict(POSITION=add(yup(self.P), "VEC3", 34962, True), NORMAL=add(yup(unit(self.N)), "VEC3", 34962), TEXCOORD_0=add(self.UV.astype("<f4"), "VEC2", 34962),
                   JOINTS_0=add(J.astype("u1"), "VEC4", 34962), WEIGHTS_0=add(W.astype("<f4"), "VEC4", 34962))
        idx = add(self.T.astype("<u2" if len(self.P) < 65535 else "<u4").reshape(-1, 1), "SCALAR", 34963)
        mat = js["meshes"][0]["primitives"][0].get("material")
        js["meshes"] = [dict(name="Avatar", primitives=[dict(attributes=att, indices=idx, **({} if mat is None else dict(material=mat)))])]
        seen = False
        for q in js["nodes"]:
            if "mesh" in q:
                if seen:
                    q.pop("mesh"), q.pop("skin", None)
                else:
                    q["mesh"], seen = 0, True
        skin["inverseBindMatrices"] = add(ibm.astype("<f4").reshape(-1, 16), "MAT4")
        for im in js.get("images", []):
            v = self.js["bufferViews"][im["bufferView"]]
            im["bufferView"] = add(np.frombuffer(self.bin, np.uint8, v["byteLength"], v.get("byteOffset", 0)), None)
        while len(out) % 4:
            out.append(0)
        js["bufferViews"], js["accessors"], js["buffers"] = views, accs, [dict(byteLength=len(out))]
        head = json.dumps(js, separators=(",", ":")).encode()
        head += b" " * (-len(head) % 4)
        with open(path, "wb") as f:
            f.write(struct.pack("<4sII", b"glTF", 2, 28 + len(head) + len(out)) + struct.pack("<I4s", len(head), b"JSON") + head + struct.pack("<I4s", len(out), b"BIN\0") + out)
        self.P, self.N = self.P.astype("<f4").astype(float), unit(self.N)
        self.J, self.W = J, W


# ---------------------------------------------------------------- forearms onto the game's bones
def forearms(a, at, near=0.05, far=0.14):
    """The game turns the hand around its own wrist. A forearm that lies beside the game's bone there jumps sideways, so
    it is tilted around its elbow onto the bone. Same length and thickness; the hand stays, its first 5 cm take up the
    rest. A wing's sheet goes along where it sits at the arm. Returns the largest move in m."""
    most, swing = 0.0, a.S.sum(1)
    moved, turned = a.P.copy(), a.N.copy()
    for s in "LR":
        f, h = np.array(at[s + "_Forearm"]), np.array(at[s + "_Hand"])
        L = float(np.linalg.norm(h - f))
        u = (h - f) / L
        e1 = unit(np.cross(u, [0, -1.0, 0]))
        e2 = np.cross(u, e1)
        arm = (a.share(s + "_UpperArm", s + "_Forearm", s + "_Hand") > 0.5) & (swing < 0.05) & ~a.wing
        T, q = a.T[arm[a.T].all(1)], a.P - f
        t, X = q @ u / L, np.arange(-0.1, 1.351, 0.05)
        C = np.full((len(X), 2), np.nan)
        for i, x in enumerate(X):
            c = []
            for i0, i1 in ((0, 1), (1, 2), (2, 0)):
                ta, tc = t[T[:, i0]], t[T[:, i1]]
                k = (ta - x) * (tc - x) < 0
                w = ((x - ta[k]) / (tc[k] - ta[k]))[:, None]
                c.append(q[T[k, i0]] * (1 - w) + q[T[k, i1]] * w)
            c = np.concatenate(c)
            y = np.stack([c @ e1, c @ e2], 1)
            y = y[np.linalg.norm(y, axis=1) < 0.1]
            if len(y) >= 6:
                C[i] = (y.min(0) + y.max(0)) / 2
        ok = np.isfinite(C[:, 0])
        if ok[(X > 0) & (X < 0.95)].mean() < 0.6:
            a.log(f"{s} forearm: too little skin to see where its middle is; left as it is")
            continue
        C = np.stack([np.interp(X, X[ok], C[ok, k]) for k in (0, 1)], 1)
        D = C.copy()
        D[1:-1] = (C[:-2] + 2 * C[1:-1] + C[2:]) / 4
        c0, c1 = (np.array([np.interp(x, X, D[:, k]) for k in (0, 1)]) for x in (0, 0.9))
        z = -c0 / (0.95 * L)
        v0, v1 = unit(u + ((c1 - c0) / (0.9 * L)) @ np.stack([e1, e2])), unit(u + z @ np.stack([e1, e2]))
        w = np.cross(v0, v1)
        K = np.array([[0, -w[2], w[1]], [w[2], 0, -w[0]], [-w[1], w[0], 0]])
        R = np.eye(3) + K + K @ K / (1 + v0 @ v1)

        def field(P, wf, wh, sheet):
            q = P - f
            t, r = q @ u / L, np.linalg.norm(q - np.outer(q @ u, u), axis=1)
            c = np.stack([np.interp(t, X, D[:, k]) for k in (0, 1)], 1)
            d = np.where((t > 0)[:, None], c0 * np.clip(1 - t / 0.95, 0, 1)[:, None] - c, 0) * (1 - st((t - 0.95) / 0.25))[:, None]
            d *= np.where(sheet, (wf + wh) * (1 - st((r - near) / (far - near))), wf + wh * (1 - st((r - 0.05) / 0.05)))[:, None]
            return d[:, :1] * e1 + d[:, 1:] * e2

        wf, wh = a.share(s + "_Forearm"), a.share(s + "_Hand")
        d = field(a.P, wf, wh, a.wing | (swing > 0.05))
        moved += d
        turned += wf[:, None] * (a.N @ R.T - a.N)
        m = float(np.linalg.norm(d, axis=1).max())
        most = max(most, m)
        a.log(f"{s} forearm: tilted {np.degrees(np.arccos(np.clip(v0 @ v1, -1, 1))):.1f} degrees onto the game's bone, up to {m * 100:.1f} cm")
        if a.cloth:
            c = a.cloth
            bf, bh = c["BW"][:, a.col(s + "_Forearm")], c["BW"][:, a.col(s + "_Hand")]
            c["move"] = c.get("move", 0) + field(c["pos"], bf, bh, np.ones(len(c["pos"]), bool))
    a.P, a.N = moved, unit(turned)
    if a.cloth and "move" in a.cloth:
        c = a.cloth
        c["pos"] = c["pos"] + c.pop("move")
        c["links"] = [(i, j, float(np.linalg.norm(c["pos"][i] - c["pos"][j])), k, x) for i, j, _, k, x in c["links"]]
    return most


# ---------------------------------------------------------------- elbows and knees
def bend_cost(P, T, j, w, R):
    """How badly the skin around a joint stretches and folds when the joint turns by R: 0 = not at all."""
    X = P * (1 - w)[:, None] + w[:, None] * ((P - j) @ R.T + j)
    a, b, c, d = P[T[:, 1]] - P[T[:, 0]], P[T[:, 2]] - P[T[:, 0]], X[T[:, 1]] - X[T[:, 0]], X[T[:, 2]] - X[T[:, 0]]
    A, B, C = (a * a).sum(1), (a * b).sum(1), (b * b).sum(1)      # the triangle before
    E, F, G = (c * c).sum(1), (c * d).sum(1), (d * d).sum(1)      # and after
    det = np.maximum(A * C - B * B, 1e-18)
    tr, dt = (E * C - 2 * F * B + G * A) / det, np.maximum((E * G - F * F) / det, 1e-6)  # s1^2 + s2^2 and (s1 s2)^2
    return float((np.minimum(tr + tr / dt - 4, 60) * np.sqrt(det)).sum() / np.sqrt(det).sum())


def hinge(a, at, name):
    """Elbows or knees: shares by the place along the limb instead of the avatar's own, long in the bend and short on the
    outside, where that keeps the joints in better shape. Several settings are tried on bent joints. Both sides alike."""
    plans = [p for p in (plan_hinge(a, at, s, name) for s in "LR") if p]
    if not plans:
        return
    was, new = np.mean([p["was"] for p in plans]), np.mean([p["best"][0] for p in plans])
    what = "elbows" if name == "Forearm" else "knees"
    if new > 0.99 * was:
        a.log(f"{what}: their own shares are fine ({was:.2f}, best other {new:.2f})")
        return
    for p in plans:
        use_hinge(a, name, **p)
    b = plans[0]["best"]
    a.log(f"{what}: new shares ({was:.2f} -> {new:.2f}, middle {b[1] * 100:.1f} cm, {b[2] * 100:.0f} to {b[3] * 100:.0f} cm wide)")


def plan_hinge(a, at, s, name):
    parent, child = {"Forearm": ("UpperArm", "Hand"), "Calf": ("Thigh", "Foot")}[name]
    p, j, e = (np.array(at[f"{s}_{n}"], float) for n in (parent, name, child))
    ip, ic = a.col(f"{s}_{parent}"), a.col(f"{s}_{name}")
    u, v = unit(p - j), unit(e - j)
    ax = unit(v - u)
    out = -(u + v) if name == "Forearm" else np.array([0, -1.0, 0])  # the outside of an elbow; the knee's is in front
    out = unit(out - ax * (out @ ax))
    q = a.P - j
    t = q @ ax
    r = np.linalg.norm(q - np.outer(t, ax), axis=1)
    tot = a.D[:, ip] + a.D[:, ic]
    free = a.S.sum(1) < 0.05
    ring = (np.abs(t) < 0.02) & (r < 0.13) & (tot > 0.5) & ~a.wing & free
    if ring.sum() < 12:
        return None
    o = q @ out
    z = np.clip((o - np.percentile(o[ring], 3)) / max(np.percentile(o[ring], 98) - np.percentile(o[ring], 3), 1e-3), 0, 1)
    n = unit(np.cross(v, u))  # the joint's own axis
    if name == "Calf":
        n = np.array([1.0, 0, 0])
    if name == "Forearm":
        n = n if np.cross(n, v) @ u > 0 else -n    # turning by +angle brings the hand to the shoulder
    else:
        n = n if np.cross(n, v)[1] > 0 else -n     # and the foot backwards
    K = np.array([[0, -n[2], n[1]], [n[2], 0, -n[0]], [-n[1], n[0], 0]])
    turns = [np.eye(3) + np.sin(g) * K + (1 - np.cos(g)) * K @ K for g in np.radians((50, 90, 120))]
    zone = (r < 0.17) & (np.abs(t) < 0.2) & (tot > 0.85) & ~a.wing & free
    T = a.T[zone[a.T].all(1)]
    if len(T) < 40:
        return None
    k, idx = np.unique(T, return_inverse=True)
    T, P, share = idx.reshape(-1, 3), a.P[k], (a.D[:, ic] / np.maximum(tot, 1e-6))[k]
    cost = lambda w: float(np.mean([bend_cost(P, T, j, w, R) for R in turns]))
    curve = lambda c0, ho, hi: st((t - c0 + (hi + (ho - hi) * z)) / (2 * (hi + (ho - hi) * z)))
    was, best = cost(share), None
    for c0 in (-0.045, -0.03, -0.015, 0.0, 0.015):
        for ho, hi in ((0.06, 0.08), (0.08, 0.10), (0.09, 0.12)) + (((0.08, 0.05),) if name == "Calf" else ()):  # a knee: round in front, a tight fold behind
            c = cost(curve(c0, ho, hi)[k])
            if best is None or c < best[0]:
                best = (c, c0, ho, hi)
    return dict(was=was, best=best, f=curve(*best[1:]), ip=ip, ic=ic, r=r, tot=tot, free=free)


def use_hinge(a, name, was, best, f, ip, ic, r, tot, free):
    use = (r < 0.2) & (tot > 0.02) & ~a.wing & free
    old = a.D[:, ic].copy()
    a.D[use, ic], a.D[use, ip] = (tot * f)[use], (tot * (1 - f))[use]
    if a.cloth and name == "Forearm":  # the wing's edge goes with the skin it comes out of, and 3 cm further out as before
        g = st((a.cloth["deep"] + 0.03) / 0.03)
        k = a.wing & (g > 0) & (tot > 0.02) & (r < 0.2)
        c = old * (1 - g) + tot * f * g
        a.D[k, ic], a.D[k, ip] = c[k], (tot - c)[k]


# ---------------------------------------------------------------- hips and waist
def soften(a, near=0.035, jump=0.22, turns=40):
    """Where the shares jump from one bone to the next along a single edge of the hips, waist and thighs, the skin
    stretches a lot when the character bends. There they change over 3 to 4 cm instead. Clothes and the skin under them
    are treated as one surface, so neither comes through the other."""
    from mathutils.kdtree import KDTree
    key = weld(a.P)
    n = key.max() + 1
    first = np.full(n, -1)
    first[key[::-1]] = np.arange(len(key))[::-1]
    w, P, T = a.D[first].copy(), a.P[first], key[a.T]
    N = np.zeros((n, 3))
    np.add.at(N, key, a.N)
    N = unit(N)
    trunk = [i for i, x in enumerate(a.names) if x in TRUNK]
    ok = (w[:, trunk].sum(1) > 0.55) & (a.S.sum(1)[first] < 0.02) & ~a.wing[first]
    E = edges(T)
    L = np.linalg.norm(P[E[:, 0]] - P[E[:, 1]], axis=1)
    j = 0.5 * np.abs(w[E[:, 0]] - w[E[:, 1]]).sum(1)
    hot = (j / np.maximum(L, 0.004) / 100 > jump) & (j > 0.12) & ok[E].all(1)
    if not hot.any():
        a.log("waist and hips: no hard steps between the bones")
        return 0
    # layers on top of each other hang together too
    comp, mine, more = components(n, T), np.nonzero(ok)[0], []
    kd = KDTree(len(mine))
    for i, v in enumerate(mine):
        kd.insert(P[v], i)
    kd.balance()
    if len(np.unique(comp[mine])) > 1:
        for v in mine:
            for _c, i, d in kd.find_n(P[v], 14):
                x = mine[i]
                if d > 0.02:
                    break
                if comp[x] != comp[v] and N[x] @ N[v] > 0.2:
                    more.append((v, x))
                    break
    if more:
        m = np.array(more)
        E, L = np.concatenate([E, m]), np.concatenate([L, np.maximum(np.linalg.norm(P[m[:, 0]] - P[m[:, 1]], axis=1), 0.002)])
        hot = np.concatenate([hot, np.zeros(len(m), bool)])
    d = np.full(n, 9.0)
    d[E[hot]] = 0
    for _ in range(80):  # way along the skin to the nearest step
        o = d.copy()
        np.minimum.at(d, E[:, 0], d[E[:, 1]] + L)
        np.minimum.at(d, E[:, 1], d[E[:, 0]] + L)
        if np.array_equal(o, d):
            break
    g = st(1 - d / near) * ok
    k = g[E].max(1) > 0
    E, c = E[k], 1 / np.maximum(L[k], 0.003)
    s0 = np.zeros(n)
    np.add.at(s0, E[:, 0], c)
    np.add.at(s0, E[:, 1], c)
    act = np.nonzero((g > 0) & (s0 > 0))[0]
    use = np.unique(E)
    back = np.full(n, -1)
    back[use] = np.arange(len(use))
    A, E2 = w[use], back[E]
    for _ in range(turns):
        q = np.zeros_like(A)
        np.add.at(q, E2[:, 0], A[E2[:, 1]] * c[:, None])
        np.add.at(q, E2[:, 1], A[E2[:, 0]] * c[:, None])
        i = back[act]
        A[i] += (0.6 * g[act])[:, None] * (q[i] / s0[act][:, None] - A[i])
    w[use] = A
    k = g[key] > 0
    a.D[k] = w[key][k]
    a.log(f"waist and hips: {int(hot.sum())} hard steps between bones, softened on {int(k.sum())} points")
    return int(k.sum())


# ---------------------------------------------------------------- forearms that turn with the hand
def rolls(a, at):
    """Two more joints per forearm. The mod turns them with the game's own twisting bones, by a half and nine tenths of
    the hand's turn, so the wrist isn't wrung thin."""
    skip = a.wing | (a.S.sum(1) > 0.02)
    for s in "LR":
        f, h = np.array(at[s + "_Forearm"]), np.array(at[s + "_Hand"])
        L = np.linalg.norm(h - f)
        i = a.col(s + "_Forearm")
        use = (a.D[:, i] > 0.01) & ~skip
        r = np.interp((a.P[use] - f) @ ((h - f) / L) / L, *ROLL)
        w = a.D[use, i]
        A = np.where(r <= 0.5, r / 0.5, (0.9 - r) / 0.4)
        B = np.where(r <= 0.5, 0, (r - 0.5) / 0.4)
        new = np.zeros((len(a.D), 2))
        new[use] = np.stack([w * A, w * B], 1)
        a.D[use, i] = w * np.maximum(1 - A - B, 0)
        a.D = np.concatenate([a.D, new], 1)
        a.names += [f"{s}_ForearmRollA", f"{s}_ForearmRollB"]
        a.log(f"{s} forearm: {int(use.sum())} points turn with the hand")


# ---------------------------------------------------------------- the two outfit parts
def limit(a):
    q, w, lost = top4(a.D)
    a.D = np.zeros_like(a.D)
    np.add.at(a.D, (np.arange(len(q))[:, None], q), w)  # adding: unused places all carry joint 0 with a share of 0
    return lost


def parts(a):
    """The mod draws each triangle with one of two outfit parts: with the legs when the first point's strongest joint is
    a hip or leg joint, else with the body, and with the body too when it starts on the hips and one of its points
    follows the spine by more than 2 %. The legs part has no slot for spine or arms, the body part none for calves and
    feet. So: tiny shares go, every triangle starts with a point that puts it where its bones are, and points on both
    parts only follow joints that both have. Returns which triangles are the legs'."""
    limit(a)
    leg = np.array([n in LEG_JOINTS for n in a.names])
    low = np.array([n[2:] in ("Calf", "Foot") for n in a.names])
    spine = np.array([n.startswith("Spine") for n in a.names])
    hips, key = a.col("Hips"), weld(a.P)
    n = key.max() + 1
    home = next(a.col(x) for x in ("Spine2", "Spine3", "Spine5") if x in a.names)

    tiny = (a.D[:, ~leg].sum(1) < SPINE_SHARE) & (a.D[:, ~leg].sum(1) > 0)
    a.D[np.ix_(tiny, ~leg)] = 0
    a.D /= a.D.sum(1, keepdims=True)

    # Both steps again until nothing is left: a calf's share that goes to the thigh can make the thigh the strongest joint,
    # and then a triangle that belonged to the body starts on the legs (long coats, skirts and suits).
    fixed = 0
    for _ in range(200):
        for _ in range(500):
            dom = np.argsort(-a.D, axis=1, kind="stable")[:, 0]
            up, hip = ~leg[dom], dom == hips
            over = a.D[:, ~leg].sum(1) > 0
            back = a.D[:, spine].max(1) > 0.0205  # one joint alone must have it
            body = over[a.T].any(1)
            stuck = body & ~up[a.T].any(1) & ~(hip[a.T].any(1) & back[a.T].any(1))
            if not stuck.any():
                break
            z = np.zeros(n, bool)
            z[key[a.T[stuck]]] = True
            i = np.nonzero(z[key] & over & ~up)[0]
            arms = a.D[i][:, ~leg & ~spine].sum(1)
            take = hip[i] & (arms >= SPINE_SHARE)  # an arm's share on the hips: the spine takes it, so the triangle can start here
            a.D[i[take], home] += arms[take]
            a.D[np.ix_(i[take], ~leg & ~spine)] = 0
            k = i[~take]
            a.D[k, hips] += a.D[k][:, ~leg].sum(1)
            a.D[np.ix_(k, ~leg)] = 0
            limit(a)
            fixed += len(i)
        # calves and feet have no slot in the body part
        z = np.zeros(n, bool)
        z[key[a.T[body]]] = True
        i = np.nonzero(z[key] & (a.D[:, low].sum(1) > 0))[0]
        for s in "LR":
            k = [a.col(f"{s}_{x}") for x in ("Calf", "Foot")]
            a.D[i, a.col(s + "_Thigh")] += a.D[i][:, k].sum(1)
            a.D[np.ix_(i, k)] = 0
        limit(a)
        if not len(i):
            break
    body = (a.D[:, ~leg].sum(1) > 0)[a.T].any(1)
    J, _, _ = top4(a.D)
    dom = J[:, 0]
    up, hip = ~leg[dom], dom == hips
    first = np.where(up, 0, np.where(hip, 1, 2))[a.T].argmin(1)
    rot = np.where(body, first, 0)
    a.T = np.take_along_axis(a.T, (np.arange(3)[None] + rot[:, None]) % 3, 1)
    a.log(f"outfit parts: legs {int((~body).sum())} triangles, body {int(body.sum())}; {fixed} points moved off bones their part doesn't have, {int((rot > 0).sum())} triangles turned")
    return ~body


ROOM = 1.0  # around each part the mod keeps 1 m (up), 1.2 m (sideways) and 1.65 m (front and back) for what moves


def widen(a, legs):
    """A long tail can swing further than the space the mod keeps around an outfit part, and there it would be cut off flat.
    The space goes by the part's outermost points, so two corners of it get a triangle without any size, which is never
    drawn. legs: which triangles are the legs'."""
    home = next(a.col(x) for x in ("Spine3", "Spine5", "Spine2") if x in a.names)
    root = {}
    for i, j in enumerate(a.joints):  # which joint each chain starts with
        root[i] = root[j["parent"]] if j.get("parent", -1) in root else i
    for name, tri, bone in (("legs", a.T[legs], a.col("Hips")), ("body", a.T[~legs], home)):
        k = np.unique(tri)
        lo, hi = a.P[k].min(0), a.P[k].max(0)
        L, H = lo - ROOM, hi + ROOM
        for r in set(root.values()):
            js = [i for i in root if root[i] == r]
            on = k[a.S[k][:, js].sum(1) > 0.05]
            if a.joints[r].get("head") is None or not len(on):
                continue
            at = np.asarray(a.joints[r]["head"], float)
            turn = sum(float(a.joints[i].get("limit") or 0) for i in js)  # a chain that can hardly bend stays where it is
            far = np.linalg.norm(a.P[on] - at, axis=1).max() * (1.0 if turn > 1.5 else np.sin(turn))
            if turn <= 1.5:
                L, H = np.minimum(L, a.P[on].min(0) - far), np.maximum(H, a.P[on].max(0) + far)
            else:
                L, H = np.minimum(L, at - far), np.maximum(H, at + far)
        if (L < lo - ROOM - 0.01).any() or (H > hi + ROOM + 0.01).any():
            n, q = len(a.P), k[0]
            P = np.repeat(np.stack([np.minimum(L + ROOM, lo), np.maximum(H - ROOM, hi)]), 3, 0)
            D = np.zeros((6, a.D.shape[1]))
            D[:, bone] = 1
            a.grow(P, np.tile([0, 0, 1.0], (6, 1)), np.repeat(a.UV[[q]], 6, 0), D, np.zeros((6, a.S.shape[1])), np.zeros((6, a.F.shape[1])), wing=False)
            a.T = np.concatenate([a.T, np.arange(n, n + 6).reshape(2, 3)])
            a.log(f"{name}: room to swing widened by {np.round(np.maximum(lo - P[0], P[3] - hi) * 100).astype(int).tolist()} cm (sideways, front and back, up)")


def eyes(a):
    """Triangles the mod would take for eyes: they start on the head and their texture lies in one corner of the sheet, where
    the eyes of the first avatar were. It wants those on another outfit part and refuses the avatar when it can't."""
    k, uv = a.T[:, 0], a.UV[a.T[:, 0]]
    return (a.J[k, 0] == a.col("Head")) & (uv[:, 0] > 0.78) & (uv[:, 0] < 0.98) & (uv[:, 1] > 0.5) & (uv[:, 1] < 0.75)


def blocks(P, T):
    """How the mod packs a part for the graphics card: triangles in the order of their place in space, in blocks of at most 128
    points and 128 triangles. A point used by several blocks counts in each. Returns (blocks, points over all blocks).
    Many loose pieces or hard edges fill the blocks with points long before the triangles run out."""
    if not len(T):
        return 0, 0
    lo, hi = P[T].min((0, 1)), P[T].max((0, 1))
    n = ((P[T].mean(1) - lo) / np.maximum(hi - lo, 1e-6) * 2097151).astype(np.uint64)
    key = np.zeros(len(T), np.uint64)
    for k in range(3):
        v = n[:, k] & np.uint64(0x1FFFFF)
        for sh, m in ((32, 0x1F00000000FFFF), (16, 0x1F0000FF0000FF), (8, 0x100F00F00F00F00F), (4, 0x10C30C30C30C30C3), (2, 0x1249249249249249)):
            v = (v | v << np.uint64(sh)) & np.uint64(m)
        key |= v << np.uint64(k)
    count = points = tris = 0
    seen = set()
    for t in T[np.argsort(key, kind="stable")].tolist():
        if t[0] == t[1] or t[1] == t[2] or t[0] == t[2]:
            continue
        if tris and (tris >= 128 or len(seen.union(t)) > 128):
            count, points, tris, seen = count + 1, points + len(seen), 0, set()
        seen.update(t)
        tris += 1
    return count + 1, points + len(seen)


BLOCKS = dict(blocks=2047, points=65535)  # the number of a block has 11 bits, the place of its first point 16


def refused(path):
    """Why the mod would leave the original character on instead of this finished model. Empty = it takes it."""
    a, bad = Avatar(path), []
    a.J, a.W, _ = top4(a.D)
    leg = rule(a)
    if not leg.any() or leg.all():
        bad.append("one of the two outfit parts would be empty")
    if eyes(a).any():
        bad.append(f"{int(eyes(a).sum())} triangles of the head lie where the mod looks for eyes")
    lj, low = np.array([n in LEG_JOINTS for n in a.names]), np.array([n[2:] in ("Calf", "Foot") for n in a.names])
    for t, k in ((leg, ~lj), (~leg, low)):
        if t.any() and (k[a.J[a.T[t]]] & (a.W[a.T[t]] > 0.02)).any():
            bad.append("some triangles follow a bone their outfit part doesn't have")
    for name, t in (("legs", leg), ("body", ~leg)):
        n, p = blocks(a.P, a.T[t])
        if n > BLOCKS["blocks"] or p > BLOCKS["points"] * 0.98:  # the order changes a little with the way the game lays its axes
            bad.append(f"the {name} have too much detail in loose pieces ({p} of {BLOCKS['points']} points)")
    size = np.ptp(a.P, axis=0).max()
    if not size < 15:
        bad.append(f"it is {size:.0f} m wide")
    return bad


def rule(a):
    """The mod's own way to choose, on the finished model: True = legs. Used by the check."""
    leg = np.array([n in LEG_JOINTS for n in a.names])
    spine = np.array([n.lower().startswith("spine") for n in a.names])
    dom = a.J[:, 0]
    t = leg[dom[a.T[:, 0]]]
    w = np.where(spine[a.J], a.W, 0).max(1)  # one joint alone must have it
    return t & ~((dom[a.T[:, 0]] == a.col("Hips")) & (w[a.T].max(1) > 0.02))
