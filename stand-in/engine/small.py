"""The small files next to a model that the mod plays at run time, written from an Avatar (rig.py):

    _springs.bin  swinging joints, body shapes they avoid, jaw, eyes, blink
    _hands.bin    finger joints
    _faces.bin    how the face moves for each of the mod's face movements
    _weight.bin   gravity, floor and body contact for tails and wings
    _cloth.bin    the skin between arm and back (cloth.py builds it)

verify() holds every file against the limits the mod's readers check, so a file it would refuse never leaves here.
"""
import struct

import numpy as np

from rig import top4, unit
from expression_poses import MOUTH

ANCHOR_SHARE_MIN = 0.01  # a swing only makes sense on points the game moves with the chain's own body joint
CHANNELS = 64
TAIL = dict(g=0.45, lim=62, drag=0.70, touch=0.04, floor=0.05)
WING = dict(g=(1.3, 1.0, 0.9), lim=(115, 42, 34), drag=0.30, touch=0.035, floor=0.03)  # on the wrists
BACK = dict(g=(0.35, 0.3, 0.3), lim=(45, 38, 34), drag=0.45, touch=0.03, floor=0.03)   # on the back
# Which way is down, seen from the resting hands and hips, while the character stands with hanging arms (measured in play).
DOWN = {"L_Hand": (0.36, -0.50, -0.79), "R_Hand": (-0.36, -0.36, -0.86), "Hips": (0.015, 0.06, -1.0)}


def quant(w, ids, floor=0.002):
    """Up to four (number, share of 255) of one row, biggest first."""
    top = [k for k in np.argsort(-w, kind="stable")[:4] if w[k] > floor]
    q = [int(round(float(min(w[k], 1)) * 255)) for k in top]
    while sum(q) > 255:
        q[int(np.argmax(q))] -= 1
    return [(ids[k], x) for k, x in zip(top, q) if x > 0]


def rows(a, S, ids):
    """The records (point, place, 4 joints, 4 shares) of every point that has any."""
    b, n = bytearray(), 0
    for i in np.nonzero(S.sum(1) >= 0.5 / 255)[0]:
        k = quant(S[i], ids)
        if k:
            b += struct.pack("<I3f4B4B", i, *a.P[i], *([x for x, _ in k] + [255] * (4 - len(k))), *([x for _, x in k] + [0] * (4 - len(k))))
            n += 1
    return b, n


def springs(a, data, out, log):
    joints, colliders, anchors = data["joints"], data["colliders"], data["anchors"]
    pairs = []
    for j in joints:
        j["pair0"] = len(pairs)
        pairs += j["pairs"]
    rec, n = rows(a, a.S, list(range(len(joints))))
    b = bytearray(struct.pack("<4s7I", b"MSPR", 1, len(a.P), len(joints), len(colliders), len(anchors), n, len(pairs)))
    for x in anchors:
        b += x.encode("ascii").ljust(32, b"\0")
    for j in joints:
        b += struct.pack("<hBB3f3f3f3ffHHf", j["parent"], anchors.index(j["anchor"]), j.get("play", j["kind"]), *j["head"], *j["tail"], j["stiff"], j["drag"], j["gpow"],
                         *j["gdir"], j["hit"], j["pair0"], len(j["pairs"]), j["limit"])
    for c in colliders:
        b += struct.pack("<BBH3f3ff", anchors.index(c["anchor"]), c["shape"], 0, *c["a"], *c["b"], c["r"])
    for ci, reach in pairs:
        b += struct.pack("<HHf", ci, 0, reach)
    b += rec
    blink = 0
    if a.blink is not None:
        at = np.nonzero(np.abs(a.blink).max(1) > 2e-5)[0]
        blink = len(at)
        if blink:
            b += b"BLNK" + struct.pack("<I", blink)
            for i in at:
                b += struct.pack("<I3f", i, *a.blink[i])
    open(out, "wb").write(b)
    log(f"swing file: {len(b)} bytes, {n} of {len(a.P)} points move, {blink} blink")
    return dict(moving=n, blink=blink, bytes=len(b))


def one_mover(a, log):
    """A point is moved by the fingers or by something that swings, never by both: the mod works the two out one after the
    other and keeps only the last. The bigger share stays, the rest follows the arm like the skin around it."""
    s, f = a.S.sum(1), a.F.sum(1)
    both = (s >= 0.5 / 255) & (f >= 0.5 / 255)
    a.S[both & (f >= s)] = 0
    a.F[both & (f < s)] = 0
    if both.any():
        log(f"{int(both.sum())} points had both fur and a finger to follow, each keeps one")


def hands(a, out, log):
    rec, n = rows(a, a.F, list(range(len(a.fingers))))
    b = bytearray(struct.pack("<4s4I", b"MHND", 1, len(a.P), len(a.fingers), n))
    for j in a.fingers:
        b += struct.pack("<hBB32s3f", j["parent"], j["side"], 0, j["name"].encode("ascii"), *j["head"])
    open(out, "wb").write(b + rec)
    log(f"finger file: {len(a.fingers)} joints, {n} points")
    return n


def fitted_breathing(a, at, log):
    """Derive an inhale from the central torso of the fitted mesh."""
    pelvis = at.get("Hips")
    neck = at.get("Neck0", at.get("Head"))
    if pelvis is None or neck is None:
        log("breathing: missing torso landmarks")
        return
    height = neck[2] - pelvis[2]
    if not np.isfinite(height) or height < 0.05:
        log("breathing: invalid torso height")
        return
    trunk = a.share("Spine2", "Spine3", "Spine5")
    z = (a.P[:, 2] - pelvis[2]) / height
    torso = ~a.wing & (a.S.sum(1) < 0.05)
    sample = a.P[torso & (trunk > 0.35) & (z > 0.48) & (z < 0.83) &
                 (np.abs(a.P[:, 0] - pelvis[0]) < height * 0.48)]
    if len(sample) < 8:
        log("breathing: too few stable torso vertices")
        return
    lo, hi = np.percentile(sample[:, :2], [5, 95], axis=0)
    radius = (hi - lo) * 0.5
    if (radius < 0.012).any():
        log("breathing: too little depth or width for a torso expansion")
        return
    radial = (a.P[:, :2] - (lo + hi) * 0.5) / radius

    def smooth(t):
        t = np.clip(t, 0, 1)
        return t * t * (3 - 2 * t)

    ribcage = smooth((z - 0.26) / 0.29) * smooth((0.94 - z) / 0.20)
    ribcage *= smooth((1.42 - np.max(np.abs(radial), axis=1)) / 0.32)
    weight = torso * smooth((trunk - 0.25) / 0.45) * ribcage
    delta = np.zeros_like(a.P)
    amplitude = np.clip(radius * [0.18, 0.28], 0, 0.033)
    delta[:, :2] = np.clip(radial, -1, 1) * amplitude * weight[:, None]
    if np.linalg.norm(delta, axis=1).max() >= 0.0004:
        return delta


def combine_breathing(authored, torso):
    """Give a weak or localized authored inhale some rib-cage movement."""
    if authored is None:
        return torso
    if torso is None:
        return authored
    size = np.linalg.norm(torso, axis=1)
    core = size > max(0.001, size.max() * 0.38)
    if not core.any():
        return authored
    aligned = np.sum(authored[core] * torso[core], axis=1) / size[core] ** 2
    assistance = 1 - np.clip(np.median(aligned), 0, 1)
    return authored + torso * assistance


def breathing(a, at, log):
    """Prefer authored motion and keep an inhale visible across the fitted torso."""
    authored = None
    for name, delta in a.faces:
        if name == "Breath":
            size = np.linalg.norm(delta, axis=1)
            if np.isfinite(size).all() and size.max() >= 0.0004 and (size > 0.00015).sum() <= 60000:
                authored = delta
    a.faces = [(name, delta) for name, delta in a.faces if name != "Breath"]
    torso = fitted_breathing(a, at, log)
    delta = combine_breathing(authored, torso)
    if delta is None:
        return
    a.faces.append(("Breath", delta))
    if authored is None:
        log("breathing: fitted torso expansion")
    else:
        log("breathing: authored morph")


def faces(a, out, log, gain=1.0):
    """Leaves out movements that look the same as an earlier one, or that hardly move anything."""
    keep = []
    for name, d in a.faces:
        d = d if name.startswith("Blink") or name == "Breath" else d * gain
        size = np.linalg.norm(d, axis=1)
        d = np.where((size > 0.00015)[:, None], d, 0)
        # An authored OH can be identical to the fallback Funnel. New runtimes blend
        # full poses as alternatives, so that is a valid alias, not a duplicate.
        if not np.isfinite(size).all() or size.max() < 0.0004 or any(
                name != "Breath" and other != "Breath" and
                (name in MOUTH) == (other in MOUTH) and np.abs(x - d).max() < 2e-4 for other, x in keep):
            continue
        far = size.max()
        keep.append((name, d * min(1.0, 0.115 / far)))
    if not keep:
        return 0
    keep = keep[:CHANNELS]
    mv = np.array([np.abs(d).sum(1) > 0 for _, d in keep])
    if (mv.sum() > 400000 or mv.any(0).sum() > 60000) and any(name == "Breath" for name, _ in keep):
        log("face file: breathing exceeds the movement budget; keeping the other movements")
        keep = [pair for pair in keep if pair[0] != "Breath"]
        if not keep:
            return 0
        mv = np.array([np.abs(d).sum(1) > 0 for _, d in keep])
    if any(name in MOUTH for name,_ in keep):
        # An incomplete or very large new set must never suppress the working baseline expression file.
        if not all(any(name == k for name,_ in keep) for k in MOUTH) or mv.sum() > 400000 or mv.any(0).sum() > 60000:
            log("face file: incomplete or over-budget optional vowel shapes; keeping the original mouth and face motion")
            keep = [pair for pair in keep if pair[0] not in MOUTH]
            if not keep: return 0
            mv = np.array([np.abs(d).sum(1) > 0 for _, d in keep])
    pts, rec, n = bytearray(), bytearray(), 0
    for i in np.nonzero(mv.any(0))[0]:
        ch = np.nonzero(mv[:, i])[0]
        pts += struct.pack("<I3f2I", i, *a.P[i], n, len(ch))
        n += len(ch)
        for c in ch:
            rec += struct.pack("<I3f", c, *keep[c][1][i])
    v = len(pts) // 24
    if v > 60000 or n > 400000:
        log(f"face file: {v} points and {n} moves are more than the mod takes; left out")
        return 0
    with open(out, "wb") as f:
        f.write(struct.pack("<4s5I", b"MFAC", 1, len(a.P), len(keep), v, n) + b"".join(c.encode().ljust(12, b"\0") for c, _ in keep) + pts + rec)
    log(f"face file: {len(keep)} movements on {v} points: {', '.join(c for c, _ in keep)}")
    return len(keep)


# ---------------------------------------------------------------- weight
def shapes(a, log=None):
    """The body as a few capsules (bone, a, b, radius), from the model's own skin; the soles as thin ones, they carry the floor."""
    r, still = [], (a.S.sum(1) < 0.05) & ~a.wing
    part = lambda *n: a.P[(a.share(*n) > 0.6) & still]
    for s in "LR":
        for n in ("Thigh", "Calf"):
            q = part(f"{s}_{n}")
            if len(q) < 30:
                continue
            z = q[:, 2]
            lo, hi = np.percentile(z, [12, 88])
            A, B = q[z > hi].mean(0), q[z < lo].mean(0)
            ax = B - A
            t = np.clip((q - A) @ ax / max(ax @ ax, 1e-9), 0, 1)[:, None]
            r.append((f"{s}_{n}", A, B, float(np.clip(np.median(np.linalg.norm(q - (A + ax * t), axis=1)), 0.02, 0.2))))
        q = part(f"{s}_Foot")
        if len(q) < 12:
            continue
        lo = q[:, 2].min()
        q = q[q[:, 2] < lo + 0.06]
        f, h = q[q[:, 1] <= np.percentile(q[:, 1], 12)].mean(0), q[q[:, 1] >= np.percentile(q[:, 1], 88)].mean(0)
        f[2] = h[2] = lo + 0.03
        r.append((f"{s}_Foot", h, f, 0.03))
    for n in (("Hips",), ("Spine2", "Spine3"), ("Spine5",)):
        n = [x for x in n if x in a.names]
        q = part(*n) if n else []
        if len(q) < 30:
            continue
        q = q[(np.abs(q[:, 0]) < 0.2) & (q[:, 1] < 0.2) & (q[:, 2] > -0.2)]
        if len(q) < 30:
            continue
        z0, z1 = np.percentile(q[:, 2], [15, 85])
        y0, y1 = np.percentile(q[:, 1], [8, 92])
        w, d = np.percentile(np.abs(q[:, 0]), 92), (y1 - y0) / 2
        rad = float(np.clip(min(w, d), 0.06, 0.15))
        k, c = max(w - rad, 0.0), (y0 + y1) / 2
        r.append((n[-1], np.array([-k, c, (z0 + z1) / 2]), np.array([k, c, (z0 + z1) / 2]), rad))
    return r


def weight(joints, body, size, out, log, tail=1.0, wings=1.0):
    """tail, wings: how heavy, 1 = as on the two hand-made avatars, 0 = weightless as before."""
    names, pairs, rec = [], [], []

    def ix(n):
        if n not in names:
            names.append(n)
        return names.index(n)

    cols = [(ix(n), p, q, r) for n, p, q, r in body]
    depth = lambda i: 0 if joints[i]["parent"] < 0 else 1 + depth(joints[i]["parent"])
    for i, j in enumerate(joints):
        k = {0: tail, 4: wings}.get(j["kind"], 0)
        if k <= 0:
            continue
        w, wrist, d = j["kind"] == 4, j["anchor"].endswith("_Hand"), depth(i)
        K, e = (WING if wrist else BACK) if w else TAIL, min(d, 2)
        g = (K["g"][e] if w else K["g"]) * j["stiff"] * k
        pull = unit(np.subtract(j["tail"], j["head"])) * j["stiff"] - g * unit(DOWN.get(j["anchor"], (0, 0.03, -1.0)))
        if np.linalg.norm(pull) < 1.5e-3:
            continue
        lim = np.radians(K["lim"][e] if w else K["lim"])
        lim = max(lim, j["limit"]) if j["limit"] > 0.0175 else lim
        lim = min(lim, j.get("most", lim))
        p0 = len(pairs)
        for c, (n, p, q, r) in enumerate(body):
            if "Foot" in n:
                continue
            reach = r + K["touch"]
            if not (w and wrist):  # it grows out of the body: a shape the resting part already touches keeps the distance it has there
                x = np.linspace(0, 1, 9)[:, None]
                bone = j["head"] + (np.subtract(j["tail"], j["head"])) * x
                t = np.clip(((bone - p) @ (q - p)) / max((q - p) @ (q - p), 1e-12), 0, 1)[:, None]
                far = np.linalg.norm(bone - (p + (q - p) * t), axis=1)[2:].min()
                if n.startswith(("Hips", "Spine")) and d == 0:
                    continue
                reach = min(reach, far - 0.002)
                if reach < 0.02:
                    continue
            pairs.append((c, reach))
        rec.append((i, p0, len(pairs) - p0, pull, min(g, 99.0), K["drag"], min(lim, 3.05), 0.0 if d == 0 and not (w and wrist) else K["floor"]))
    if not rec:
        return 0
    b = b"MWGT" + struct.pack("<7I", 1, size, len(joints), len(names), len(cols), len(pairs), len(rec)) + b"".join(x.encode().ljust(32, b"\0") for x in names)
    for n, p, q, r in cols:
        b += struct.pack("<B3x7f", n, *p, *q, r)
    for c, r in pairs:
        b += struct.pack("<HHf", c, 0, r)
    for i, p0, pn, pull, g, dr, lm, fl in rec:
        b += struct.pack("<HHHH3f5f", i, 0, p0, pn, *pull, g, dr, lm, fl, 0.0)
    open(out, "wb").write(b)
    log(f"weight file: {len(rec)} heavy joints, {len(cols)} body shapes: " + ", ".join(f"{n} {r * 100:.0f} cm" for n, _, _, r in body))
    return len(rec)


# ---------------------------------------------------------------- the net of a wing's skin
def cloth(a, body, arms, out, log):
    """a.cloth from cloth.py -> the file. body: shapes(); arms: the four capsules of the arms (they come last)."""
    c, skin, coll = a.cloth, [], []
    ix = lambda v, n: v.index(n) if n in v else (v.append(n), len(v) - 1)[1]
    fill = lambda v, e: [int(x) for x in v] + [e] * (4 - len(v))

    def full(w, n=4):
        """The biggest shares, as 255ths that add up to 255."""
        o = [i for i in np.argsort(-w)[:n] if w[i] > 0.004]
        q = np.round(w[o] / w[o].sum() * 255).astype(int) if o else np.zeros(0, int)
        if o:
            q[0] += 255 - q.sum()
        return o, q

    K, near = len(c["pos"]), [[] for _ in c["pos"]]
    for t in c["tri"]:
        for i in t:
            near[i] += [j for j in t if j != i]
    N, L, R, H, Q = [], [], [], [], []
    for i in range(K):
        o, q = full(c["BW"][i])
        j, r = full(c["FW"][i])
        r = np.round(r * min(c["FW"][i].sum(), 1.0)).astype(int)
        p = c["pos"][i]
        far = max(set(near[i]), key=lambda b: np.linalg.norm(c["pos"][b] - p)) if near[i] else i
        N.append(struct.pack("<3f4B4B4B4BHBB", *p, *fill([ix(skin, a.names[z]) for z in o], 255), *fill(q, 0), *fill(j, 255), *fill(r, 0), far, int(c["pin"][i]), int(c["near"][i])))
    L = [struct.pack("<HH3f", *x) for x in c["links"]]
    R = [struct.pack("<3H", *t) for t in c["tri"]]
    H = [struct.pack("<4H5f", *[int(z) for z in h[:4]], *[float(z) for z in h[4:]]) for h in c["hinges"]]
    J, W, _ = top4(a.D)
    for v, q, w, s in c["pts"]:
        if s <= 0.004:
            continue
        x = np.round(np.asarray(w) * 255).astype(int)
        x[x.argmax()] += 255 - x.sum()
        b = np.round(W[v] * 255).astype(int)
        b[0] += 255 - b.sum()
        k = [z for z in range(4) if b[z] > 0]
        Q.append(struct.pack("<I3f4B4B4B4Bf", v, *a.P[v], *fill(q, 255), *fill(x, 0), *fill([ix(skin, a.names[J[v][z]]) for z in k], 255), *fill([b[z] for z in k], 0), float(s)))
    caps = [x for x in body if "Foot" not in x[0]] + arms
    C = [struct.pack("<B3x7f", ix(coll, n), *p, *q, float(np.clip(r, 0.006, 0.49))) for n, p, q, r in caps]
    names = lambda v: b"".join(n.encode().ljust(32, b"\0") for n in v)
    b = (b"MCLO" + struct.pack("<10I", 1, len(a.P), len(skin), len(coll), K, len(L), len(R), len(C), len(Q), len(H)) + names(skin) + names(coll)
         + b"".join(N) + b"".join(L) + b"".join(R) + b"\0" * (-6 * len(R) % 4) + b"".join(C) + b"".join(Q) + b"".join(H))
    open(out, "wb").write(b)
    log(f"cloth file: {K} nodes ({int(np.sum(c['pin']))} held), {len(Q)} points")
    return len(Q)


# ---------------------------------------------------------------- would the mod take them?
def verify(folder, stem, a):
    """What the mod's readers refuse, for each file that is there. Returns a list of problems (empty = fine)."""
    import os
    bad, n, P = [], len(a.P), a.P.astype("<f4")
    path = lambda e: os.path.join(folder, stem + e)
    read = lambda e: open(path(e), "rb").read() if os.path.exists(path(e)) else None

    def need(ok, what):
        if not ok:
            bad.append(what)

    def recs(f, o, count, joints, what):
        if not count:
            return
        d = np.frombuffer(f, np.dtype([("v", "<u4"), ("p", "<f4", 3), ("j", "u1", 4), ("w", "u1", 4)]), count, o)
        need((d["v"] < n).all() and np.abs(P[np.minimum(d["v"], n - 1)] - d["p"]).max() < 1e-5, what + ": points don't match the model")
        need(((d["j"] == 255) | (d["j"] < joints)).all() and (np.where(d["j"] != 255, d["w"].astype(int), 0).sum(1) <= 255).all(), what + ": shares are off")
        need(len(np.unique(d["v"])) == count, what + ": a point comes twice")

    nj = names = cols = 0
    f = read("_springs.bin")
    if f:
        _, nv, nj, cols, names, nr, nq = struct.unpack_from("<7I", f, 4)
        o = 32 + 32 * names + 64 * nj + 32 * cols + 8 * nq
        need(nv == n and 1 <= nj <= 254 and 1 <= names <= 255 and cols <= 255 and nq <= 65535, "swing file: too much in it")
        for i in range(nj):
            r = struct.unpack_from("<hBB3f3f3f3ffHHf", f, 32 + 32 * names + 64 * i)
            need(-1 <= r[0] < i and r[1] < names and r[2] <= 6 and np.isfinite(r[3:]).all() and r[16] + r[17] <= nq, f"swing file: joint {i}")
        recs(f, o, nr, nj, "swing file")
        need(len(f) >= o + 24 * nr, "swing file: length")
    size = len(f) if f else 0
    f = read("_hands.bin")
    nf = 0
    if f:
        _, nv, nf, nr = struct.unpack_from("<4I", f, 4)
        need(nv == n and nf <= 64 and nr <= n and nj + nf <= 254 and names + nf + 2 <= 255 and len(f) == 20 + 48 * nf + 24 * nr, "finger file: too much in it")
        need(all(-1 <= struct.unpack_from("<h", f, 20 + 48 * i)[0] < i for i in range(nf)), "finger file: order")
        recs(f, 20 + 48 * nf, nr, nf, "finger file")
    f = read("_faces.bin")
    if f:
        _, nv, c, v, r = struct.unpack_from("<5I", f, 4)
        need(nv == n and c <= CHANNELS and v <= 60000 and r <= 400000 and len(f) == 24 + 12 * c + 24 * v + 16 * r, "face file: too much in it")
        d = np.frombuffer(f, np.dtype([("c", "<u4"), ("d", "<f4", 3)]), r, 24 + 12 * c + 24 * v)
        need((d["c"] < c).all() and np.abs(d["d"]).max() <= 0.12, "face file: a move is too big")
    f = read("_weight.bin")
    if f:
        _, fl, j, na, nc, nq, nr = struct.unpack_from("<7I", f, 4)
        need(fl == size and j == nj and na <= 64 and nc <= 64 and nq <= 8192 and nr <= 254 and names + nf + 2 + na <= 255 and cols + nc <= 255 and len(f) == 32 + 32 * na + 32 * nc + 8 * nq + 40 * nr, "weight file: too much in it")
        o = 32 + 32 * na
        r = np.frombuffer(f, "<f4", 8 * nc, o).reshape(-1, 8)[:, 7]
        need(((r >= 0) & (r < 1)).all(), "weight file: a body shape")
        r = np.frombuffer(f, "<f4", 2 * nq, o + 32 * nc).reshape(-1, 2)[:, 1]
        need(((r >= 0) & (r < 1)).all(), "weight file: a distance")
        for i in range(nr):
            q = struct.unpack_from("<HHHH3f5f", f, o + 32 * nc + 8 * nq + 40 * i)
            need(q[0] < nj and q[2] + q[3] <= nq and np.linalg.norm(q[4:7]) >= 1e-3 and 0 <= q[7] < 100 and 0 <= q[8] <= 1 and 0.02 <= q[9] < 3.1 and 0 <= q[10] < 0.5, f"weight file: joint {q[0]}")
    f = read("_cloth.bin")
    if f:
        _, nv, ns, nc, nn, nl, nt, nk, nq, nh = struct.unpack_from("<10I", f, 4)
        o = 44 + 32 * (ns + nc)
        need(nv == n and ns <= 40 and nc <= 40 and 0 < nn <= 254 and nl <= 4000 and nt <= 2000 and nh <= 4000 and nk <= 40 and nq <= n, "cloth file: too much in it")
        need(len(f) == o + 32 * nn + 16 * nl + 6 * nt + (-6 * nt % 4) + 32 * nk + 36 * nq + 28 * nh, "cloth file: length")
        if bad:
            return sorted(set(bad))

        def mix(at, most, must):
            """Four numbers and their shares, as 255ths."""
            q = np.frombuffer(f, "u1", 8, at)
            used = q[:4] != 255
            return (q[:4][used] < most).all() and q[4:][used].astype(int).sum() <= 255 and (not must or q[4:][used].astype(int).sum() > 250)

        close = lambda *x: all(abs(v) < 3 for v in x)
        for i in range(nn):
            q = struct.unpack_from("<3f16xH", f, o + 32 * i)
            need(close(*q[:3]) and q[3] < nn and mix(o + 32 * i + 12, ns, True) and mix(o + 32 * i + 20, nj, False), "cloth file: a node")
        need((np.frombuffer(f, "<u2", 3 * nt, o + 32 * nn + 16 * nl) < nn).all(), "cloth file: a corner")
        for i in range(nk):
            q = struct.unpack_from("<B3x7f", f, o + 32 * nn + 16 * nl + 6 * nt + (-6 * nt % 4) + 32 * i)
            need(q[0] < nc and close(*q[1:7]) and 0.005 <= q[7] < 0.5, "cloth file: a body shape")
        for i in range(nl):
            q = struct.unpack_from("<HH3f", f, o + 32 * nn + 16 * i)
            need(q[0] < nn and q[1] < nn and q[0] != q[1] and 1e-3 < q[2] < 1 and 0 <= q[3] <= 1 and 0 <= q[4] <= 1, "cloth file: a link")
        o += 32 * nn + 16 * nl + 6 * nt + (-6 * nt % 4) + 32 * nk
        for i in range(nq):
            v = struct.unpack_from("<I3f", f, o + 36 * i)
            need(v[0] < n and np.abs(P[v[0]] - v[1:]).max() < 1e-5, "cloth file: points don't match the model")
            need(mix(o + 36 * i + 16, nn, True) and mix(o + 36 * i + 24, ns, True) and 0 <= struct.unpack_from("<f", f, o + 36 * i + 32)[0] <= 1, "cloth file: a point's shares")
        for i in range(nh):
            q = struct.unpack_from("<4H5f", f, o + 36 * nq + 28 * i)
            need(max(q[:4]) < nn and np.abs(q[4:8]).max() <= 1 and q[8] >= 0, "cloth file: a fold")
    return sorted(set(bad))
