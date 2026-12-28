"""The avatar's face for the game's character switch: 512x512 with a see-through background, drawn on the processor alone.

Finds the head by the points that follow the head bone; the person's zoom,
turn and height go on top.
"""
import os
import struct
import zlib

import numpy as np

SIZE = 512


def unit(v):
    v = np.array(v, float)
    return v / np.linalg.norm(v)


def png(path, a):
    h, w, c = a.shape
    raw = np.concatenate([np.zeros((h, 1), np.uint8), a.reshape(h, -1)], 1).tobytes()
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, {3: 2, 4: 6}[c], 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def raster(x, y, z, T, S):
    """Which triangle is in front at each picture point, and where on it."""
    zb, ti = np.full((S, S), -1e9, np.float32), np.full((S, S), -1, np.int32)
    b1, b2 = np.zeros((S, S), np.float32), np.zeros((S, S), np.float32)
    X, Y, Z = x[T], y[T], z[T]
    d = (X[:, 1] - X[:, 0]) * (Y[:, 2] - Y[:, 0]) - (X[:, 2] - X[:, 0]) * (Y[:, 1] - Y[:, 0])
    x0, x1 = np.maximum(np.floor(X.min(1)), 0).astype(int), np.minimum(np.ceil(X.max(1)), S - 1).astype(int)
    y0, y1 = np.maximum(np.floor(Y.min(1)), 0).astype(int), np.minimum(np.ceil(Y.max(1)), S - 1).astype(int)
    for i in np.where((x0 <= x1) & (y0 <= y1) & (np.abs(d) > 1e-9))[0]:
        px, py, q = X[i], Y[i], 1 / d[i]
        gx, gy = np.arange(x0[i], x1[i] + 1) + 0.5, (np.arange(y0[i], y1[i] + 1) + 0.5)[:, None]
        w1 = ((gx - px[0]) * (py[2] - py[0]) - (px[2] - px[0]) * (gy - py[0])) * q
        w2 = ((px[1] - px[0]) * (gy - py[0]) - (gx - px[0]) * (py[1] - py[0])) * q
        zz = Z[i, 0] * (1 - w1 - w2) + Z[i, 1] * w1 + Z[i, 2] * w2
        s = (slice(y0[i], y1[i] + 1), slice(x0[i], x1[i] + 1))
        m = (w1 >= -1e-4) & (w2 >= -1e-4) & (w1 + w2 <= 1.0001) & (zz > zb[s])
        if m.any():
            zb[s][m], ti[s][m], b1[s][m], b2[s][m] = zz[m], i, w1[m], w2[m]
    return zb, ti, b1, b2


def sample(I, uv):
    h, w = I.shape[:2]
    u, v = (uv[:, 0] % 1) * w - 0.5, (uv[:, 1] % 1) * h - 0.5
    a, b = np.floor(u).astype(int), np.floor(v).astype(int)
    fu, fv = (u - a)[:, None], (v - b)[:, None]
    g = lambda i, j: I[(b + j) % h, (a + i) % w].astype(np.float32)
    return (g(0, 0) * (1 - fu) + g(1, 0) * fu) * (1 - fv) + (g(0, 1) * (1 - fu) + g(1, 1) * fu) * fv


def frame(a, yup, eye_mid):
    """Middle and half height of the picture: the head with its ears or hair, the snout, and some neck."""
    head = a.share("Head") > 0.6
    if head.sum() < 30:
        head = a.P[:, 2] > a.P[:, 2].max() - 0.35
    P = yup[head]
    lo, hi = np.percentile(P[:, 1], (3, 99.5))
    if eye_mid is not None:
        e = float(eye_mid[2])
        lo, hi = max(lo, e - 0.24), min(hi, e + 0.36)  # very long hair or ears may leave the picture
    wide = np.percentile(np.abs(P[:, 0]), 97)
    half = float(np.clip(max((hi - lo) * 0.74, wide * 1.15), 0.16, 0.42))
    return (hi + lo) / 2 - 0.05 * half, half


def make(a, out, opts, eye_mid, log, over=3):
    yup = np.stack([a.P[:, 0], a.P[:, 2], -a.P[:, 1]], 1)
    nup = np.stack([a.N[:, 0], a.N[:, 2], -a.N[:, 1]], 1)
    cy, half = frame(a, yup, eye_mid)
    half /= float(opts.get("portrait_zoom", 1.0))
    cy += float(opts.get("portrait_height", 0)) / 100
    yaw, S = np.radians(float(opts.get("portrait_turn", 20))), SIZE * over

    def tex(e):
        p = os.path.join(out, f"model{e}.tex")
        if not os.path.exists(p):
            return None
        t = np.memmap(p, np.uint8, "r")
        w, h = np.frombuffer(t[:8].tobytes(), np.uint32)
        return t[8:].reshape(h, w, 4)

    C, Nm, E = tex(""), tex("_n"), tex("_e")
    R = np.array([[np.cos(yaw), 0, np.sin(yaw)], [0, 1, 0], [-np.sin(yaw), 0, np.cos(yaw)]])
    p = np.radians(-3)
    Rx = np.array([[1, 0, 0], [0, np.cos(p), -np.sin(p)], [0, np.sin(p), np.cos(p)]])
    front = yup[a.share("Head") > 0.6]
    mid = np.median(front, 0) if len(front) else np.zeros(3)
    V, Nv, D = (yup - [mid[0], cy, mid[2] * 0.5]) @ R.T @ Rx.T, nup @ R.T @ Rx.T, 2.6  # camera on +Z, D metres away
    T = a.T
    T = T[(yup[T][:, :, 1].max(1) > cy - half * 1.6) & (np.abs(V[T][:, :, 0]).min(1) < half * 1.8)]
    w = D / (D - V[:, 2])
    sc = S / 2 / half
    zb, ti, b1, b2 = raster(V[:, 0] * w * sc + S / 2, S / 2 - V[:, 1] * w * sc, V[:, 2], T, S)
    M = ti >= 0
    if not M.any():
        log("portrait: nothing to see, left out")
        return False
    t = T[ti[M]]
    B = np.stack([1 - b1[M] - b2[M], b1[M], b2[M]], 1)
    ip = lambda A: (A[t] * B[:, :, None]).sum(1)
    norm = lambda x: x / (np.linalg.norm(x, axis=1, keepdims=True) + 1e-9)
    pos, nv, uv = ip(V), norm(ip(Nv)), ip(a.UV)
    view = norm(np.array([0, 0, D]) - pos)
    nv[(nv * view).sum(1) < 0] *= -1
    col = (sample(C, uv)[:, :3] / 255) ** 2.2
    n3 = nv
    if Nm is not None:  # bumps: which way the picture runs across each triangle
        e1, e2 = V[T[:, 1]] - V[T[:, 0]], V[T[:, 2]] - V[T[:, 0]]
        d1, d2 = a.UV[T[:, 1]] - a.UV[T[:, 0]], a.UV[T[:, 2]] - a.UV[T[:, 0]]
        r = d1[:, 0] * d2[:, 1] - d2[:, 0] * d1[:, 1]
        r = np.where(np.abs(r) < 1e-14, 1e-14, r)[:, None]
        tg, bt = ((e1 * d2[:, 1:] - e2 * d1[:, 1:]) / r)[ti[M]], ((e2 * d1[:, :1] - e1 * d2[:, :1]) / r)[ti[M]]
        n = sample(Nm, uv)[:, :3] / 127.5 - 1
        tg, bt = (norm(q - nv * (q * nv).sum(1, keepdims=True)) for q in (tg, bt))
        n3 = norm(tg * n[:, :1] - bt * n[:, 1:2] + nv * np.maximum(np.sqrt(np.maximum(1 - (n[:, :2] ** 2).sum(1), 0.02)), 0.1)[:, None])

    def shadow(L, res=1400, soft=9, bias=0.006, K=20):
        z = unit(L)
        xx = unit(np.cross([0, 1, 0], z))
        yy, k = np.cross(z, xx), res / 2 / (half * 1.9)
        q = lambda A: ((A @ xx) * k + res / 2, (A @ yy) * k + res / 2, A @ z)
        zz = raster(*q(V), T, res)[0]
        x, y, c = q(pos)
        r, o = np.random.default_rng(1), np.zeros(len(pos), np.float32)
        for _ in range(K):
            an, ra = r.uniform(0, 2 * np.pi, len(pos)), np.sqrt(r.uniform(0, 1, len(pos))) * soft
            o += zz[np.clip((y + np.sin(an) * ra).astype(int), 0, res - 1), np.clip((x + np.cos(an) * ra).astype(int), 0, res - 1)] < c + bias
        return o / K

    # hollows: how much of the surroundings stands in front
    r, (yy, xx), o, rad = np.random.default_rng(2), np.where(M), np.zeros(len(pos), np.float32), 0.05
    for _ in range(28):
        an, ra = r.uniform(0, 2 * np.pi, len(pos)), r.uniform(0.08, 1, len(pos)) * rad
        dz = zb[np.clip((yy - np.sin(an) * ra * sc).astype(int), 0, S - 1), np.clip((xx + np.cos(an) * ra * sc).astype(int), 0, S - 1)] - pos[:, 2]
        el = dz + (nv[:, 0] * np.cos(an) + nv[:, 1] * np.sin(an)) * ra / np.maximum(nv[:, 2], 0.25)
        o += np.clip(el / ra, 0, 1) * (dz < rad * 1.6)
    ao = 1 - np.clip(o / 28 * 1.15, 0, 0.85)
    lights = [([0.55, 0.55, 0.75], np.array([1.0, 0.95, 0.87]) * 2.55, True), ([-0.9, 0.15, 0.35], np.array([0.62, 0.70, 0.95]) * 0.75, False),
              ([-0.75, 0.45, -0.55], np.array([1.0, 0.55, 0.75]) * 2.2, True), ([0.8, 0.5, -0.6], np.array([0.8, 0.9, 1.0]) * 1.1, True)]
    lit, shine, up, rough = np.zeros_like(col), np.zeros_like(col), n3[:, 1:2] * 0.5 + 0.5, 0.6
    amb = (np.array([0.34, 0.36, 0.42]) * up + np.array([0.20, 0.18, 0.16]) * (1 - up)) * ao[:, None]
    for L, c, sh in lights:
        L = unit(L)
        nl, s, H = np.clip((n3 @ L + 0.12) / 1.12, 0, 1), shadow(L) if sh else ao, norm(L + view)
        p, F = 2 / rough ** 4 - 2, 0.04 + 0.96 * (1 - np.clip((view * H).sum(1), 0, 1)) ** 5
        lit += (nl * s)[:, None] * c
        shine += ((p + 2) / 8 * np.clip((n3 * H).sum(1), 0, 1) ** p * F * nl * s)[:, None] * c
    im, glow = np.zeros((S, S, 3), np.float32), np.zeros((S, S, 3), np.float32)
    im[M] = col * (lit * 0.62 + amb) + shine * 0.35
    if E is not None:
        glow[M] = (sample(E, uv)[:, :3] / 255) ** 2.2 * 1.5
    im += glow

    def blur(q, s):
        k = np.exp(-np.arange(-int(s * 2.5), int(s * 2.5) + 1) ** 2 / (2 * s * s))
        for ax in (0, 1):
            q = np.apply_along_axis(np.convolve, ax, q, k / k.sum(), "same")
        return q

    x = np.maximum(im, 0) * 1.12
    tone = np.clip(x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14), 0, 1)
    A, less = M.astype(np.float32), lambda q: q.reshape(SIZE, over, SIZE, over, -1).mean((1, 3))
    al = less(A)[:, :, 0]
    c, gl = less(tone * A[:, :, None]) / np.maximum(al, 1e-4)[:, :, None], less(glow)
    halo = (blur(gl, 7) * 0.55 + blur(gl, 2.5) * 0.35) * (al > 0)[:, :, None]  # the shine around glowing markings stays on the character
    c = np.clip(1 - (1 - np.clip(c, 0, 1)) * (1 - np.clip(halo, 0, 1) * 0.8), 0, 1) ** (1 / 2.2)
    have = al > 0.02  # colour a few points beyond the edge, or it gets a dark line
    cc = np.where(have[:, :, None], c, 0)
    for _ in range(3):
        n_, k_ = np.zeros_like(cc), np.zeros((SIZE, SIZE, 1))
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                q = np.roll(have, (dy, dx), (0, 1))[:, :, None]
                n_ += np.roll(cc, (dy, dx), (0, 1)) * q
                k_ += q
        new = ~have & (k_[:, :, 0] > 0)
        cc[new] = (n_ / np.maximum(k_, 1))[new]
        have = have | new
    px = (np.dstack([cc, al]) * 255 + 0.5).astype(np.uint8)
    with open(os.path.join(out, "model_portrait.tex"), "wb") as f:
        f.write(struct.pack("<II", SIZE, SIZE) + px.tobytes())
    png(os.path.join(out, "portrait.png"), px)
    log(f"portrait: {len(T)} triangles, {half * 200:.0f} cm of the avatar in the picture")
    return True


if __name__ == "__main__":  # only the picture again: portrait.py <build folder> <options as json>
    import json
    import sys
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from rig import Avatar
    where, options = sys.argv[1], json.loads(sys.argv[2])
    with open(os.path.join(where, "report.json"), encoding="utf8") as fh:
        eye = json.load(fh).get("eye_mid")
    sys.exit(0 if make(Avatar(os.path.join(where, "model.glb")), where, options, eye, print) else 1)
