"""Dense coat, step 1 (runs inside Blender, no picture is drawn): where every hair of a converted avatar stands.
Same measures as the coat it is modelled on: 296,000 hairs, 8.7 mm long and 1.4 mm wide in the middle case, 41 degrees off the skin."""
import os, struct, time
import numpy as np
import fur, fur_choice, rig, small
from fur import unit, st

LONG, WIDE, SINK, LIFT = (0.0045, 0.0107), 0.0014, 0.0002, np.radians(41.1)
THICK = 15.95e4  # hairs per m2 on it. An avatar with more skin than that allows gets as much bigger hairs, so they cover as well
MOST = 296000   # what the game's coat file holds


def grow(o, tex, out, want=MOST, strength=1.0, log=print):
    """o: the avatar before any hair (a, at, src, fur, chosen, kinds, eye_mid). Writes `out` (.npz) and returns the number of hairs."""
    a = o["a"]; keep = (a.J, a.W, a.S, a.F)
    try:
        return _grow(o, a, tex, out, want, strength, log)
    finally:
        a.J, a.W, a.S, a.F = keep


COMB = [(np.radians(t), np.radians(u)) for t, u in ((35, 0), (-35, 0), (70, 0), (-70, 0), (0, 25), (110, 0), (-110, 0), (70, 25), (-70, 25), (180, 0), (0, 45))]   # turned on the skin, stood up
RUFF = 0.005   # metres more at the neck


def preview(x, to):
    """The same hairs for the window's 3D view (ui/preview-fur.js, readBuilt): small, and in the finished model's own axes."""
    n, C = len(x["tri"]), np.asarray(x["C"], float).reshape(-1, 3)[:, [0, 2, 1]] * [1, 1, -1]
    lo = C.min(0); by = np.maximum(C.max(0) - lo, 1e-6) / 65535
    glow = x.get("glow")
    with open(to, "wb") as f:
        f.write(struct.pack("<4I6f", 0x50464953, 1, n, int(glow is not None), *lo, *by))
        f.write(x["tri"][np.arange(n), np.argmax(x["bar"], 1)].astype("<u4").tobytes())
        f.write(np.clip(np.rint((C - lo) / by), 0, 65535).astype("<u2").tobytes())
        f.write(np.clip(np.rint(np.asarray(x["n"])[:, [0, 2, 1]] * [127, 127, -127]), -127, 127).astype("i1").tobytes())
        f.write(np.asarray(x["rgb"], np.uint8).tobytes())
        if glow is not None:
            f.write(np.asarray(glow, np.uint8).tobytes())


def wet_map(a, sk, part, furred, ids, kinds, n=128):
    """How bright the skin's picture stays when soaked, percent, 128 x 128 places, top row first: dark under the fur, less on bare skin and clothes, eyes as they are."""
    eyes = np.array([kinds.get(i) == "eyes" for i in ids] + [False])[part] | (sk.eye_far < 0.016)
    v = np.where(eyes, 100, np.where(furred, 45, 68)).astype(np.uint8); k = 12
    b = np.array([(i, j, k - i - j) for i in range(k + 1) for j in range(k + 1 - i)]) / k
    out = np.zeros((n, n), np.uint8); some = np.flatnonzero(part >= 0)
    for g in np.array_split(some, max(1, len(some) // 20000)):
        uv = np.einsum("kc,tcd->tkd", b, a.UV[a.T[g]]); x = np.clip((uv * n).astype(int), 0, n - 1)
        np.maximum.at(out, (x[..., 1], x[..., 0]), v[g][:, None].repeat(len(b), 1))
    out[out == 0] = 68
    return out


def _grow(o, a, tex, out, want, strength, log):
    at, src, opt, kinds, ids = o["at"], o["src"], o["fur"], o["kinds"], o["src"]["ids"]
    a.J, a.W, _ = rig.top4(a.D)
    a.S, a.F = fur.four(a.S), fur.four(a.F)
    sk = fur.Skin(a, at, tex)
    head = a.share("Head") > 0.8
    hp = a.P[head & (np.abs(a.P[:, 0] - at["Head"][0]) < 0.03)]
    eye = o["eye_mid"]
    sk.nose = hp[np.argmin(hp[:, 1] + 0.3 * np.abs(hp[:, 2] - (eye[2] - 0.03 if eye is not None else at["Head"][2])))] if len(hp) else at["Head"] + [0, -0.12, 0.05]
    part = fur.part_of(a, src)
    dens = np.array([o["chosen"].get(i, 0.0) for i in ids] + [0.0])[part]
    dens[(sk.area < 1e-10) | (part < 0)] = 0
    furry = dens > 0
    if not furry.any():
        raise fur_choice.FurError("No part of this avatar is chosen for fur.")
    picked = set(ids) if opt["mode"] == "pick" else set()
    rim = []; mask, why = fur.bare(sk, part, furry, ids, kinds, eye, log, picked, rim)
    rim = np.where(mask > 0, rim[0], np.nan); partly = rim > 0; free_of = np.where(partly, rim, 1.0)
    log("partly covered by straps, cuffs and the like: %.0f cm2, %.0f of it free and furry" % (sk.area[partly].sum() * 1e4, (sk.area * rim)[partly].sum() * 1e4))
    wetmap = wet_map(a, sk, part, furry & (mask > 0), ids, kinds)
    lay = fur.flow(sk)
    L, G = fur.lengths(sk, {k: opt[k] for k in fur_choice.RANGES})
    L = np.clip(L * 0.5 * np.clip(G, 0.25, 2.0), *LONG)
    L = L + a.share("Head") * 0.0025 * np.clip(G, 0, 2) * fur.st((np.linalg.norm(a.P - sk.nose, axis=1) - 0.03) / 0.05)   # short on the snout only, or the face looks shaved
    neck = sk.smooth(a.share(*[n for n in a.names if n.startswith("Neck")]), 2)
    L = L + RUFF * opt["ruff"] * neck * np.clip(G, 0, 2)
    L = L * opt["length"]
    w = dens * (mask > 0) * sk.area * (G[a.T].mean(1) >= 0.05)
    # skin that a coat, skirt or hood hides from every side gets no hairs: nobody sees them, others need them
    # (a mane or hair is no such cover: it swings off and the skin shows)
    swing = [i for i, j in enumerate(a.joints) if j["kind"] not in (5, 6)] if a.S.shape[1] else []
    mane = np.array([i in o.get("manes", ()) for i in ids] + [False])[part] & ((a.S[:, swing].sum(1)[a.T].mean(1) if swing else np.zeros(len(part))) > 0.5)
    solid = np.flatnonzero(~furry & ~mane & (sk.area > 1e-10) & (part >= 0))
    if len(solid):
        from mathutils.bvhtree import BVHTree
        from mathutils import Vector
        cloth = BVHTree.FromPolygons(a.P.tolist(), a.T[solid].tolist()); hid = np.zeros(len(w), bool)
        ring = [(np.cos(t), np.sin(t)) for t in np.arange(6) * np.pi / 3]
        for i in np.flatnonzero(w > 0):
            n = sk.fn[i]; s = unit(np.cross(n, [0.3, 0.5, 0.8])); t = np.cross(n, s); q = Vector(sk.mid[i] + n * 0.001)
            hid[i] = all(cloth.ray_cast(q, Vector(unit(n * 0.7 + s * x + t * y)), 0.30)[0] is not None for x, y in [(0, 0)] + ring)
        log("hidden under loose clothes: %.0f of %.0f cm2" % (w[hid].sum() * 1e4, w.sum() * 1e4)); w[hid] = 0
    skin = float((w * free_of).sum())
    want = min(want, int(18e4 * skin))   # never denser than needed: it would only cost frame rate
    big = float(np.clip(np.sqrt(THICK * skin * min(1, opt.get("amount", 100) / 100) / want), 1, 1.6)); L = L * big
    log("furry skin %.3f m2, %.1f hairs per cm2, hairs %.2f times as big" % (skin, want / skin / 1e4, big))
    # the face is looked at from up close and has the shortest fur: more hairs there, most around the eyes, and those at the
    # rim shorter, so none hangs into the eye. Only where they go: the size of the hairs comes from the whole coat above.
    close = 1 - fur.st((sk.eye_far - 0.02) / 0.06)
    face = w * (1 + 0.5 * a.share("Head")[a.T].mean(1) + 0.9 * close)
    rim = 0.65 + 0.35 * fur.st((sk.eye_far - 0.0025) / 0.015)
    log("face: %.0f of %.0f cm2 within 5 cm of the eyes" % (w[sk.eye_far < 0.05].sum() * 1e4, w.sum() * 1e4))
    lift, messy = float(np.clip(LIFT * opt["lift"], 0.07, 1.4)), 0.10 * opt["messy"]
    rng = np.random.default_rng(58)
    got, used, tries = [], [np.zeros(0, np.int64)] * 9, 0
    drop = dict(blocked=0, same=0, covered=0, combed=0)
    while sum(len(g["tri"]) for g in got) < want and tries < 8:
        tries += 1
        n = int((want - sum(len(g["tri"]) for g in got)) * 1.12) + 200
        # evenly: one draw per equal slice of the skin, so no clumps and no holes
        c = np.cumsum(face)
        tri = np.minimum(np.searchsorted(c, (np.arange(n) + rng.random(n)) / n * c[-1] * (1 - 1e-12)), len(w) - 1)
        u, v = np.sqrt(rng.random(n)), rng.random(n)
        bar = np.stack([1 - u, u * (1 - v), u * v], 1)
        T = a.T[tri]
        mix = lambda x: (x[T] * bar[..., None]).sum(1)
        p, nn = mix(a.P), unit(mix(a.N))
        bad = (nn * sk.fn[tri]).sum(1) < 0.3
        nn[bad] = sk.fn[tri][bad]
        d = unit(mix(lay) + rng.normal(0, messy, (n, 3)))
        d = unit(d - nn * (d * nn).sum(1, keepdims=True))
        ln = (L[T] * bar).sum(1) * rng.uniform(0.85, 1.12, n) * rim[tri]
        dirn = d * np.cos(lift) + nn * np.sin(lift)
        for i in np.flatnonzero(sk.eye_far[tri] < 0.012):   # no tip on the eye: the hair ends where it gets within 2 mm of it
            far = [sk.eye_near(p[i] + dirn[i] * ln[i] * x) for x in (0.4, 0.7, 1.0)]
            ln[i] *= 1.0 if far[2] > 0.002 else 0.7 if far[1] > 0.002 else 0.4
        side = np.cross(nn, d)
        wd = np.minimum(WIDE * big * opt["width"], 0.16 * ln)
        root = p - nn * SINK
        free = np.array([sk.ray(q, r, f)[0] for q, r, f in zip((p + nn * 0.0004).tolist(), dirn.tolist(), (ln * 1.05).tolist())])
        under = np.zeros(n, bool); k = np.flatnonzero(partly[tri])
        if len(k): under[k] = fur.cavities(sk, tri[k], p[k]) <= fur.SHUT
        # a hair that would run into a strap, a cuff or a fold is combed past it: turned aside or stood up, as little as helps
        for i in np.flatnonzero((free < ln * 0.9) & ~under):
            best, q, need = free[i], (p[i] + nn[i] * 0.0004).tolist(), ln[i] * 1.05
            for turn, up in COMB:
                h = d[i] * np.cos(turn) + side[i] * np.sin(turn); l2 = min(lift + up, 1.45); r = h * np.cos(l2) + nn[i] * np.sin(l2)
                f = sk.ray(q, r.tolist(), need)[0]
                if f > best * 1.15 or f >= need: best = f; dirn[i] = r; side[i] = np.cross(nn[i], h); free[i] = f
                if f >= need: break
            drop["combed"] += best >= need
        ln = np.where(free < ln * 1.05, 0.85 * free, ln)
        ok = (ln > 0.0025) & ~under
        drop["blocked"] += int(((ln <= 0.0025) & ~under).sum()); drop["covered"] += int(under.sum())
        C = np.stack([root - side * wd[:, None] / 2, root + side * wd[:, None] / 2, root + dirn * ln[:, None]], 1).astype(np.float32)
        # the compiler tells points apart on a 0.1 mm grid: every point needs a cell of its own
        # also at the edges of the cells, where its rounding may fall either way
        fresh, keys = np.ones(n, bool), []
        for e in range(9):
            q = np.rint(C.astype(float) * 10000 + [0 if e == 8 else 0.002 if e >> c & 1 else -0.002 for c in range(3)]).astype(np.int64) + 40000
            key = (q[..., 0] * 100000 + q[..., 1]) * 100000 + q[..., 2]
            _, inv, cnt = np.unique(key.ravel(), return_inverse=True, return_counts=True)
            fresh &= ((cnt[inv] == 1) & ~np.isin(key.ravel(), used[e])).reshape(-1, 3).all(1); keys.append(key)
        drop["same"] += int((ok & ~fresh).sum())
        k = np.flatnonzero(ok & fresh)
        left = want - sum(len(g["tri"]) for g in got)
        if len(k) > left:
            k = np.sort(rng.choice(k, left, replace=False))
        got.append(dict(tri=T[k], bar=bar[k], root=p[k], n=nn[k], C=C[k], ln=ln[k], wd=wd[k], uv=(a.UV[T[k]] * bar[k][..., None]).sum(1)))
        used = [np.concatenate([u, y[k].ravel()]) for u, y in zip(used, keys)]
        log("round", tries, "placed", sum(len(g["tri"]) for g in got), drop)
    x = {k: np.concatenate([g[k] for g in got]) for k in got[0]}
    x["rgb"] = np.rint(sk.color(x["uv"]) * 255).astype(np.uint8)
    e = tex[:-4] + "_e.tex"   # what glows on the skin, under every hair
    if os.path.exists(e):
        b = open(e, "rb").read(); W, H = struct.unpack_from("<2I", b); im = np.frombuffer(b, np.uint8, W * H * 4, 8).reshape(H, W, 4)
        x["glow"] = im[np.clip((x["uv"][:, 1] * H).astype(int), 0, H - 1), np.clip((x["uv"][:, 0] * W).astype(int), 0, W - 1), :3]
        log("hairs on glowing skin: %d" % (x["glow"].max(1) > 24).sum())
    # breathing and face: how far the avatar mod shifts the skin under every hair, by the rules of the avatar's own file
    tmp = out + ".faces"; ch, D = [], np.zeros((0, len(a.P), 3))
    if a.faces and small.faces(a, tmp, log, strength):
        f = open(tmp, "rb").read(); os.remove(tmp); _, n, c, V, m = struct.unpack_from("<5I", f, 4); assert n == len(a.P)
        ch = [f[24 + 12 * k:36 + 12 * k].split(b"\0")[0].decode() for k in range(c)]
        pt = np.frombuffer(f, np.dtype([("id", "<u4"), ("p", "<f4", 3), ("a", "<u4"), ("m", "<u4")]), V, 24 + 12 * c); mv = np.frombuffer(f, np.dtype([("s", "<u4"), ("d", "<f4", 3)]), m, 24 + 12 * c + 24 * V)
        D = np.zeros((c, n, 3)); D[mv["s"], np.repeat(pt["id"], pt["m"])] = mv["d"]
    x["shape"] = np.stack([(d[x["tri"]] * x["bar"][..., None]).sum(1) for d in D], 1).astype(np.float32) if ch else np.zeros((len(x["tri"]), 0, 3), np.float32)
    x["channels"] = np.array(ch or [""]); log("movements of the skin itself:", ch)
    mix = lambda m: (m[x["tri"]] * x["bar"][..., None]).sum(1)
    x.update(body=mix(a.D).astype(np.float32), spring=mix(a.S).astype(np.float32), finger=mix(a.F).astype(np.float32), names=np.array(a.names), area=skin,
             joints=np.array([repr({k: (v.tolist() if hasattr(v, "tolist") else v) for k, v in j.items()}) for j in a.joints]),
             wetmap=wetmap, shade=float(opt["shade"]), sway=float(opt.get("sway", 1.0)), soft=float(opt.get("soft", 1.0)), P=a.P, T=a.T, UV=a.UV, N=a.N, w=w)
    np.savez_compressed(out, **x)
    preview(x, os.path.join(os.path.dirname(out), "model_coatpreview.bin"))
    log("DONE hairs", len(x["tri"]), "length mm", np.round(np.percentile(x["ln"] * 1000, [1, 50, 99]), 2), "width mm", np.round(np.percentile(x["wd"] * 1000, [1, 50, 99]), 2), "colours", len(np.unique(x["rgb"], axis=0)))
    return len(x["tri"])
