"""All of an avatar's textures on one sheet of 4096 or 8192 pixels, because the mod takes one colour texture per model.

Every material gets a square, sized by how much of the avatar it covers and how sharp its picture is. The
normal map and the glow map use the same layout at half the size. .tex files are u32 width, u32 height, then
RGBA8 rows from the top, 4096 at most. pack() makes the smaller .dds files the mod prefers; only those can be 8192.
"""
import os
import struct
import subprocess

import bpy
import numpy as np

PAD = 4
SURFACE = (8, 206, 0, 255)  # matte. Red: how much of the game's skin pores shows (0 to 8), green: roughness
SHINE = {"matte": (0, 232), "normal": (8, 206), "satin": (0, 165), "shiny": (0, 120), "wet": (0, 92)}  # (red, green)
HARD = {"harness", "strap", "straps", "belt", "metal", "ring", "rings", "buckle", "leather", "cuff", "cuffs", "boot", "boots", "shoe", "shoes",
        "glasses", "collar", "chain", "armor", "armour", "zipper", "jewelry", "earring", "piercing"}
LUT = np.array([c / 12.92 if c < 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in np.arange(256) / 255], np.float32)


def to_srgb(x):
    x = np.clip(x, 0, 1)
    return np.where(x < 0.0031308, x * 12.92, 1.055 * np.power(np.maximum(x, 1e-9), 1 / 2.4) - 0.055)


def write_tex(path, rgba_bottom_first):
    a = np.ascontiguousarray(rgba_bottom_first[::-1])
    with open(path, "wb") as f:
        f.write(struct.pack("<II", a.shape[1], a.shape[0]))
        f.write(a.tobytes())


def alike(p, colors, reach):
    """How much each pixel (0 to 255) counts as one of the chosen colours, 0 to 1. ui/stage.js has the same sum."""
    w = np.zeros(p.shape[:-1], np.float32)
    f = p.astype(np.float32) / 255
    tone = lambda c: np.stack([0.3 * (c[..., 0] * 0.299 + c[..., 1] * 0.587 + c[..., 2] * 0.114), (c[..., 2] - c[..., 1]) * 0.5, (c[..., 0] - c[..., 1]) * 0.5], -1)
    a, far = tone(f), max(0.02, 0.4 * reach)
    for c in colors:
        d = np.sqrt(((a - tone(np.array([int(c[k:k + 2], 16) for k in (1, 3, 5)], np.float32) / 255)) ** 2).sum(-1))
        t = np.clip((far - d) / (far * 0.35), 0, 1)
        w = np.maximum(w, t * t * (3 - 2 * t))
    return w


class Pictures:
    """Loads pictures once. Kept as 8-bit, rows from the bottom, the way Blender counts V."""

    def __init__(self, v, tmp, extra, log, glows=None):
        self.glows = {int(k): x for k, x in (glows or {}).items()}
        self.v, self.tmp, self.extra, self.log = v, tmp, {int(k): x for k, x in extra.items()}, log
        self.cache, self.small = {}, {}
        os.makedirs(tmp, exist_ok=True)

    def material(self, i):
        """The VRM's material with the person's own files put in place."""
        m = dict(self.v.material(i))
        ex = self.extra.get(i, {}) if i is not None else {}
        mine = lambda p, like: dict(like or dict(uv=0, offset=[0, 0], scale=[1, 1], rotation=0.0, wrap=[10497, 10497]), image=p)
        if ex.get("color"):
            m["base"], m["factor"] = mine(ex["color"], m["base"]), [1, 1, 1, m["factor"][3] if len(m["factor"]) > 3 else 1]
        if ex.get("normal"):
            m["normal"], m["normal_scale"] = mine(ex["normal"], m["base"]), 1.0
        if ex.get("glow"):
            m["glow"], m["glow_factor"], m["glow_own"] = mine(ex["glow"], m["base"]), [1, 1, 1], True
        s = self.glows.get(i) if i is not None else None
        if s:  # the person's own choice for this material
            how, power = s.get("how", "file"), float(s.get("power", 1))
            if how in ("all", "color"):
                m["glow"], m["glow_factor"], m["glow_own"] = m["base"], [f * power for f in m["factor"][:3]], True
                m["glow_flat"] = how == "all" and not m["base"]
                m["glow_pick"] = (how, tuple(s.get("colors", ())), float(s.get("range", 0.35)))
            elif how == "file":  # chosen by hand: also a map that is switched off in the file, or one that covers everything
                on = m["glow_factor"] if max(m["glow_factor"]) > 0.001 or not m["glow"] else [1, 1, 1]
                m["glow_factor"], m["glow_own"] = [f * power for f in on], True
            else:
                m["glow_factor"] = [0, 0, 0]
        if max(m["glow_factor"]) <= 0.001:
            m["glow"], m["glow_flat"] = None, False
        elif m["glow"] is None:
            m["glow_flat"] = True  # a glow colour without a picture: all of it
        return m

    def glow(self, m):
        """The picture that glows: the glow picture itself, or the colour picture with only the chosen colours left."""
        how, colors, reach = m.get("glow_pick", ("file", (), 0))
        if how != "color":
            return self.get(m["glow"]["image"])
        key = ("glow", m["glow"]["image"], colors, reach)
        if key not in self.cache:
            img = self.get(m["glow"]["image"])
            out = np.zeros_like(img)
            for r in range(0, img.shape[0], 256):
                p = img[r:r + 256, :, :3]
                out[r:r + 256, :, :3] = np.rint(to_srgb(LUT[p] * alike(p, colors, reach)[..., None]) * 255)
            self.cache[key] = out
        return self.cache[key]

    def get(self, ref):
        if ref not in self.cache:
            if isinstance(ref, int):
                b, ext = self.v.image_bytes(ref)
                path = os.path.join(self.tmp, f"img{ref}.{ext}")
                with open(path, "wb") as f:
                    f.write(b)
            else:
                path = ref
            try:
                im = bpy.data.images.load(path)
                w, h = im.size
                if not w or not h:
                    raise RuntimeError
            except RuntimeError:
                self.log(f"picture {os.path.basename(path)} can't be opened; using grey")
                self.cache[ref] = np.full((4, 4, 4), 160, np.uint8)
                return self.cache[ref]
            px = np.empty(w * h * 4, np.float32)
            im.pixels.foreach_get(px)
            px = px.reshape(h, w, 4)
            if im.is_float:  # 16-bit files arrive in linear light
                px[..., :3] = to_srgb(px[..., :3])
            self.cache[ref] = np.rint(np.clip(px, 0, 1) * 255).astype(np.uint8)
            bpy.data.images.remove(im)
        return self.cache[ref]

    def coverage(self, m, uv):
        """How solid each triangle is (0..1), from the picture's transparency. uv: triangles x 3 x 2."""
        n = 6
        b = np.array([(i + 1 / 3, j + 1 / 3) for i in range(n) for j in range(n - i)]) / n
        w = np.stack([1 - b.sum(1), b[:, 0], b[:, 1]], 1)
        return self.solid(m, np.einsum("kc,tcx->tkx", w, uv)).mean(1)

    def look(self, m, uv):
        """The colours (0..1, as seen) at these texture positions, from a copy of at most 1024 pixels."""
        if not m["base"]:
            return np.zeros(uv.shape[:-1] + (3,), np.float32)
        key = ("look", m["base"]["image"])
        if key not in self.small:
            a = self.get(m["base"]["image"])[..., :3].astype(np.float32) / 255
            while max(a.shape[:2]) > 1024 and a.shape[0] % 2 == 0 and a.shape[1] % 2 == 0:
                a = (a[::2, ::2] + a[1::2, ::2] + a[::2, 1::2] + a[1::2, 1::2]) / 4
            self.small[key] = a
        a, p = self.small[key], place_uv(uv, m["base"])
        return a[wrap(np.floor(p[..., 1] * a.shape[0]).astype(int), a.shape[0], m["base"]["wrap"][1]),
                 wrap(np.floor(p[..., 0] * a.shape[1]).astype(int), a.shape[1], m["base"]["wrap"][0])]

    def solid(self, m, uv):
        """Whether the picture is solid at these texture positions."""
        ref = m["base"]["image"]
        if ref not in self.small:
            a = self.get(ref)[..., 3].astype(np.float32) / 255
            while max(a.shape) > 1024 and a.shape[0] % 2 == 0 and a.shape[1] % 2 == 0:
                a = (a[::2, ::2] + a[1::2, ::2] + a[::2, 1::2] + a[1::2, 1::2]) / 4
            self.small[ref] = a
        a = self.small[ref]
        p = place_uv(uv, m["base"])
        x = wrap(np.floor(p[..., 0] * a.shape[1]).astype(int), a.shape[1], m["base"]["wrap"][0])
        y = wrap(np.floor(p[..., 1] * a.shape[0]).astype(int), a.shape[0], m["base"]["wrap"][1])
        cut = m["cutoff"] if m["alpha"] == "MASK" else 0.35
        return (a[y, x] * (m["factor"][3] if len(m["factor"]) > 3 else 1) >= cut)


def place_uv(uv, tex):
    """The file's own offset, scale and turn of a texture (given for V from the top)."""
    if tex["offset"] == [0, 0] and tex["scale"] == [1, 1] and not tex["rotation"]:
        return uv
    u, v = uv[..., 0], 1 - uv[..., 1]
    c, s = np.cos(tex["rotation"]), np.sin(tex["rotation"])
    x, y = u * tex["scale"][0], v * tex["scale"][1]
    return np.stack([c * x + s * y + tex["offset"][0], 1 - (-s * x + c * y + tex["offset"][1])], -1)


def wrap(i, n, mode):
    if mode == 33071:
        return np.clip(i, 0, n - 1)
    if mode == 33648:
        i = i % (2 * n)
        return np.where(i < n, i, 2 * n - 1 - i)
    return i % n


def fill(col, w):
    """Spreads colour from solid pixels into clear ones, so edges don't pick up a black or white rim."""
    if (w > 0.02).all():
        return col
    levels = [(col * w[..., None], w)]
    while min(levels[-1][1].shape) > 1:
        c, a = levels[-1]
        h, k = c.shape[0] // 2 * 2, c.shape[1] // 2 * 2
        c, a = c[:h, :k], a[:h, :k]
        levels.append((c[::2, ::2] + c[1::2, ::2] + c[::2, 1::2] + c[1::2, 1::2], a[::2, ::2] + a[1::2, ::2] + a[::2, 1::2] + a[1::2, 1::2]))
    out = None
    for c, a in reversed(levels):
        own = c / np.maximum(a, 1e-6)[..., None]
        if out is None:
            out = own
            continue
        y, x = np.minimum(np.arange(c.shape[0]) // 2, out.shape[0] - 1), np.minimum(np.arange(c.shape[1]) // 2, out.shape[1] - 1)
        k = np.clip(a, 0, 1)[..., None]
        out = own * k + out[y][:, x] * (1 - k)
    return out.astype(np.float32)


def sample(img, box, size, modes, linear, alpha=False):
    """The picture's area box = (u0, v0, u1, v1) as size x size x 3, averaged down properly. Colours in linear light."""
    h, w = img.shape[:2]
    u0, v0, u1, v1 = box
    k = 1
    while k < 64 and (u1 - u0) * w / size >= 2 * k and (v1 - v0) * h / size >= 2 * k and w % (2 * k) == 0 and h % (2 * k) == 0:
        k *= 2

    def rows(a):  # in strips: a 4096 picture as floats is big
        out = []
        for r in range(0, h, max(k, 256)):
            p = a[r:r + max(k, 256)]
            f = LUT[p[..., :3]] if linear else p[..., :3].astype(np.float32) / 255
            if alpha:
                f = np.concatenate([f * (p[..., 3:4].astype(np.float32) / 255), p[..., 3:4].astype(np.float32) / 255], -1)
            out.append(f.reshape(f.shape[0] // k, k, w // k, k, f.shape[-1]).mean((1, 3)) if k > 1 else f)
        return np.concatenate(out)

    a = rows(img)
    if alpha:
        a = fill(a[..., :3] / np.maximum(a[..., 3:4], 1e-6), a[..., 3])
    h, w = a.shape[:2]

    def axis(lo, hi, n, mode):
        x = (lo + (np.arange(size) + 0.5) / size * (hi - lo)) * n - 0.5
        i = np.floor(x).astype(int)
        return wrap(i, n, mode), wrap(i + 1, n, mode), (x - i).astype(np.float32)

    r0, r1, fr = axis(v0, v1, h, modes[1])
    c0, c1, fc = axis(u0, u1, w, modes[0])
    a = a[r0] * (1 - fr)[:, None, None] + a[r1] * fr[:, None, None]
    return a[:, c0] * (1 - fc)[None, :, None] + a[:, c1] * fc[None, :, None]


def islands(tri, uv):
    """A label per triangle: triangles that join along the same UVs."""
    key = np.concatenate([tri.ravel()[:, None].astype(np.int64), np.round(uv.reshape(-1, 2) * 1e4).astype(np.int64)], 1)
    _, c = np.unique(key, axis=0, return_inverse=True)
    c = c.reshape(-1, 3)
    p = np.arange(c.max() + 1)
    while True:
        m = np.minimum(np.minimum(p[c[:, 0]], p[c[:, 1]]), p[c[:, 2]])
        q = p.copy()
        for k in range(3):
            np.minimum.at(q, c[:, k], m)
        q = q[q]
        if (q == p).all():
            return p[c[:, 0]]
        p = q


class Sheet:
    """Squares of 32 pixels and up on the sheet. Quarters: 0 top left, 1 top right, 2 bottom left, 3 bottom right.
    The upper right quarter of 3 is a place of its own, 4: the mod takes every triangle of the head whose texture lies
    there for an eye, wants it on another outfit part, and then refuses the whole avatar. Nothing of the head may go there."""

    def __init__(self, S):
        self.h = h = S // 2
        self.free = [{h: [q]} for q in ((0, 0), (h, 0), (0, h), (h, h))] + [{}]

    def take(self, size, order, head):
        h, q = self.h, self.h // 2
        if 3 in order:
            whole = self.free[3].get(h)
            if whole and size == h and head:
                order = [x for x in order if x != 3]
            elif whole and size < h and not any(k >= size and f for x in order[:order.index(3)] for k, f in self.free[x].items()):
                whole.clear()
                self.free[3][q], self.free[4][q] = [(h, h), (h, h + q), (h + q, h + q)], [(h + q, h)]
            if not head:
                order = [y for x in order for y in ((4, 3) if x == 3 else (x,))]
        for q in order:
            f = self.free[q]
            for s in sorted(k for k in f if k >= size and f[k]):
                x, y = f[s].pop(0)
                while s > size:
                    s //= 2
                    f.setdefault(s, []).extend([(x + s, y), (x, y + s), (x + s, y + s)])
                return x, y
        return None


def layout(groups, keep_quarter, S):
    """keep_quarter: put straps, metal and shoes in the bottom right and skin or fur elsewhere. The mod switches
    the game's skin grain off everywhere but there."""
    while True:
        sh, ok = Sheet(S), True
        for g in sorted(groups, key=lambda g: (-g["size"], -g["value"])):
            order = (0, 1, 2, 3) if not keep_quarter else (3, 0, 1, 2) if g["hard"] else (0, 1, 2, 3) if g["share"] < 0.03 else (0, 1, 2)
            g["at"] = sh.take(g["size"], order, g["head"])
            if g["at"] is None:
                ok = False
                break
        if ok:
            return
        big = [g for g in groups if g["size"] > 64]
        g = max(big, key=lambda g: g["size"] ** 2 / max(g["value"], 1e-6))  # the one with sharpness to spare
        g["size"] //= 2


def normal_rgb8(sampled, material_scale, strength):
    """Encode the tangent normal. BC5 uses XY; the game reconstructs positive Z.

    100% is the existing authored (and safely limited) bump, 50% is half of THAT
    XY deflection, including on strong source materials. Never change another channel.
    """
    t = sampled[..., :3].astype(np.float32, copy=True) * 2 - 1
    xy = t[..., :2]
    def limit():
        length = np.sqrt((xy ** 2).sum(-1, keepdims=True))
        xy[:] *= np.minimum(1, 0.98 / np.maximum(length, 1e-6))
    xy *= float(material_scale)
    limit()
    if strength != 1.0:
        xy *= float(strength)
        if strength > 1.0:
            limit()
    t[..., 2] = np.sqrt(np.maximum(0, 1 - (xy ** 2).sum(-1)))
    return np.rint((t + 1) / 2 * 255).astype(np.uint8)


def build(v, obj, ids, mats, pics, out, opts, shine, target, eye_mid, on_head, log, warn):
    """on_head: which points follow the head at all (see Sheet)."""
    me = obj.data
    S = 8192 if opts.get("sheet") == "8K" and opts.get("packed", True) else 4096
    AUX = S // 2
    n = len(me.polygons)
    tri, mat = np.empty(n * 3, np.int32), np.empty(n, np.int32)
    me.polygons.foreach_get("vertices", tri)
    me.polygons.foreach_get("material_index", mat)
    tri = tri.reshape(-1, 3)
    co = np.empty(len(me.vertices) * 3, np.float32)
    me.vertices.foreach_get("co", co)
    co = co.reshape(-1, 3)
    area = np.linalg.norm(np.cross(co[tri[:, 1]] - co[tri[:, 0]], co[tri[:, 2]] - co[tri[:, 0]]), axis=1) / 2
    near = np.exp(-np.linalg.norm(co[tri].mean(1) - eye_mid, axis=1) / 0.12) if eye_mid is not None else np.zeros(n)
    layers = [np.empty(n * 6, np.float32) for _ in me.uv_layers]
    for l, u in zip(layers, me.uv_layers):
        u.data.foreach_get("uv", l)

    groups = {}
    for i, pid in enumerate(ids):
        f = np.nonzero(mat == i)[0]
        if not len(f):
            continue
        m = mats[pid]
        tex = m["base"] or m["glow"] or m["normal"]
        key = (json_key(m), shine.get(str(next(p for p in v.parts if p["id"] == pid)["material"]), "normal"))
        g = groups.setdefault(key, dict(m=m, faces=[], uv=[], hard=False, head=False, value=0.0, area=0.0, names=[]))
        g["head"] |= bool(on_head[tri[f]].any())
        uv = layers[min(tex["uv"], len(layers) - 1) if tex else 0].reshape(-1, 3, 2)[f].copy()
        if tex:
            uv = place_uv(uv, tex)
            isl = islands(tri[f], uv)
            for ax in (0, 1):  # slide each island back next to the picture; repeats that remain get painted out
                if tex["wrap"][ax] == 33071:
                    uv[..., ax] = np.clip(uv[..., ax], 0, 1)
                    continue
                lo = np.full(isl.max() + 1, np.inf)
                np.minimum.at(lo, isl, uv[..., ax].min(1))
                k = np.floor(lo[isl] + 1e-3)
                if tex["wrap"][ax] == 33648:
                    k = 2 * np.floor(k / 2)
                uv[..., ax] -= k[:, None]
        g["faces"].append(f)
        g["uv"].append(uv)
        g["area"] += float(area[f].sum())
        g["value"] += float((area[f] * (1 + 6 * near[f])).sum())
        part = next(p for p in v.parts if p["id"] == pid)
        from vrm_prep import tokens
        g["hard"] |= bool(set(tokens(part["name"]) + tokens(part["material_name"])) & HARD)
        g["names"].append(part["material_name"] or part["name"])
        g.setdefault("shine", shine.get(str(part["material"]), "normal"))
    total = sum(g["area"] for g in groups.values()) or 1.0
    for g in groups.values():
        g["faces"], g["uv"] = np.concatenate(g["faces"]), np.concatenate(g["uv"])
        g["share"] = g["area"] / total
        m = g["m"]
        ref = m["base"] or m["glow"] or m["normal"]
        if not ref:
            g["box"], g["size"] = (0, 0, 1, 1), 64
            continue
        lo, hi = g["uv"].reshape(-1, 2).min(0), g["uv"].reshape(-1, 2).max(0)
        if (hi > 8.01).any():
            warn("tiling", "A texture repeats more than 8 times on one part; it was limited to 8.")
            g["uv"] = np.minimum(g["uv"], 8.0)
            hi = np.minimum(hi, 8.0)
        box = []
        for a in (0, 1):
            m0, m1 = max(0.0, float(lo[a]) - 0.01), float(hi[a]) + 0.01
            box.append((0.0, 1.0) if hi[a] <= 1.002 and m1 - m0 > 0.7 else (m0, min(m1, 1.0) if hi[a] <= 1.002 else m1))
        g["box"] = (box[0][0], box[1][0], box[0][1], box[1][1])
        h, w = pics.get(ref["image"]).shape[:2]
        px = max((g["box"][2] - g["box"][0]) * w, (g["box"][3] - g["box"][1]) * h)
        g["size"] = int(min(S // 2, max(64, 2 ** round(np.log2(max(px, 1))))))
    grain_off = target == "jason" and opts.get("smooth_skin", True)
    gl = list(groups.values())
    layout(gl, grain_off, S)

    col = np.zeros((S, S, 4), np.uint8)
    col[...] = (39, 32, 33, 255)
    nrm = np.zeros((AUX, AUX, 4), np.uint8)
    nrm[...] = (128, 128, 255, 255)
    glow = np.zeros((AUX, AUX, 4), np.uint8)
    glow[..., 3] = 255
    surf = np.empty((1024, 1024, 4), np.uint8)
    surf[...] = SURFACE
    k = AUX / S
    strength = float(opts.get("normal_strength", 1.0))
    lit_total, has_normal, uv_out, skipped = 0.0, [], np.empty((n, 3, 2), np.float32), []
    for g in gl:
        m, size, (x, y) = g["m"], g["size"], g["at"]
        inner, r0 = size - 2 * PAD, S - y - size
        rel = np.clip((g["uv"] - np.array(g["box"][:2])) / np.maximum(np.array(g["box"][2:]) - np.array(g["box"][:2]), 1e-6), 0, 1)
        uv_out[g["faces"], :, 0] = (x + PAD + rel[..., 0] * inner) / S
        uv_out[g["faces"], :, 1] = (r0 + PAD + rel[..., 1] * inner) / S
        fac = np.array(m["factor"][:3], np.float32)
        if m["base"]:
            lin = sample(pics.get(m["base"]["image"]), g["box"], inner, m["base"]["wrap"], True, m["alpha"] != "OPAQUE") * fac
        else:
            lin = np.broadcast_to(fac, (inner, inner, 3)).astype(np.float32)
        pad = lambda t, p: np.pad(t, ((p, p), (p, p), (0, 0)), mode="edge")
        small, sp = int(round(size * k)) - 2 * int(PAD * k), int(PAD * k)
        x2, r2, s2 = int(x * k), int(r0 * k), int(size * k)
        if (m["glow"] or m.get("glow_flat")) and opts.get("glow", True):
            gf = np.array(m["glow_factor"], np.float32)
            gimg = None if m.get("glow_flat") else pics.glow(m)
            e = np.broadcast_to(np.clip(gf, 0, 1), (small, small, 3)).astype(np.float32) if gimg is None else np.clip(sample(gimg, g["box"], small, m["glow"]["wrap"], True) * gf, 0, 1)
            c = np.minimum((rel.mean(1) * small).astype(int), small - 1)
            lit = float((area[g["faces"]] * (e.max(-1)[c[:, 1], c[:, 0]] > 0.03)).sum())
            # Many avatars reuse their whole colour picture as a faint "glow" for toon shading. Only markings may glow.
            if lit > 0.4 * g["area"] and g["share"] > 0.08 and not m.get("glow_own"):
                skipped.append(g["names"][0])
            else:
                lit_total += lit
                glow[r2:r2 + s2, x2:x2 + s2, :3] = np.rint(pad(e, sp) * 255)
                if "glow_pick" not in m:  # otherwise the colour is in the colour picture already
                    lin = lin + (np.clip(gf, 0, 1) if gimg is None else np.clip(sample(gimg, g["box"], inner, m["glow"]["wrap"], True) * gf, 0, 1))
        col[r0:r0 + size, x:x + size, :3] = np.rint(pad(to_srgb(lin), PAD) * 255)
        q = S // 1024
        surf[r0 // q:(r0 + size + q - 1) // q, x // q:(x + size + q - 1) // q, :2] = SHINE.get(g["shine"], SHINE["normal"])
        if m["normal"] and strength > 0:
            src = sample(pics.get(m["normal"]["image"]), g["box"], small, m["normal"]["wrap"], False)
            nrm[r2:r2 + s2, x2:x2 + s2, :3] = pad(normal_rgb8(src, m["normal_scale"], strength), sp)
            has_normal.append(g["names"][0])
        log(f"sheet: {', '.join(dict.fromkeys(g['names']))}: {size} px at ({x},{y}), {g['share'] * 100:.0f}% of the surface"
            + (f", area {tuple(round(b, 2) for b in g['box'])}" if g["box"] != (0, 0, 1, 1) else ""))
    if skipped:
        warn("glow_all", "Left out a glow that covered all of " + ", ".join(skipped) + ". If you want it, move its Brightness under Glow, or add an emission map of your own.")
    me.uv_layers[0].data.foreach_set("uv", uv_out.ravel())
    if S > 4096:  # the .tex files are only the fallback then
        write_tex(os.path.join(out, "tmp", "big.tex"), col)
        write_tex(os.path.join(out, "tmp", "big_n.tex"), nrm)
        half = lambda a: a.reshape(a.shape[0] // 2, 2, a.shape[1] // 2, 2, 4).astype(np.uint16)
        big_glow = glow
        col, nrm, glow = (((half(a).sum((1, 3)) + 2) // 4).astype(np.uint8) for a in (col, nrm, glow))
    write_tex(os.path.join(out, "model.tex"), col)
    write_tex(os.path.join(out, "model_n.tex"), nrm)
    write_tex(os.path.join(out, "model_s.tex"), surf)
    has_glow = lit_total > 1e-6
    if has_glow:
        write_tex(os.path.join(out, "model_e.tex"), glow)
        if S > 4096:
            write_tex(os.path.join(out, "tmp", "big_e.tex"), big_glow)
    for old in ("model_e.tex",) if not has_glow else ():
        if os.path.exists(os.path.join(out, old)):
            os.remove(os.path.join(out, old))
    for name, a, cs in (("sheet.png", col, None), ("sheet_n.png", nrm, "Non-Color"), ("sheet_e.png", glow if has_glow else None, None)):
        if a is None:
            continue
        im = bpy.data.images.new(name, a.shape[1], a.shape[0], alpha=False)
        if cs:
            im.colorspace_settings.name = cs
        px = a.astype(np.float32) / 255
        if name == "sheet_e.png":
            px[..., :3] = to_srgb(px[..., :3])
        im.pixels.foreach_set(px.ravel())
        im.filepath_raw, im.file_format = os.path.join(out, name), "PNG"
        im.save()
        if name == "sheet.png":
            sheet = im
    mt = bpy.data.materials.new("Avatar")
    mt.use_nodes = True
    bsdf = next(x for x in mt.node_tree.nodes if x.type == "BSDF_PRINCIPLED")
    bsdf.inputs["Metallic"].default_value, bsdf.inputs["Roughness"].default_value = 0.0, 1.0
    t = mt.node_tree.nodes.new("ShaderNodeTexImage")
    t.image = sheet
    mt.node_tree.links.new(t.outputs["Color"], bsdf.inputs["Base Color"])
    me.materials.clear()
    me.materials.append(mt)
    me.polygons.foreach_set("material_index", np.zeros(n, np.int32))
    return dict(materials=len(gl), glow=has_glow, glow_share=round(lit_total / total, 4), normals=len(has_normal), normal_strength=strength, smooth_skin=grain_off, size=S)


def pack(out, log):
    """model*.tex -> model*.dds with bcn.exe (its source is next to it). Returns how many MB they take, 0 if it failed."""
    here, total = os.path.dirname(os.path.abspath(__file__)), 0
    exe = os.path.join(here, "bcn.exe")
    for f in ("model.dds", "model_n.dds", "model_s.dds", "model_e.dds"):
        if os.path.exists(os.path.join(out, f)):
            os.remove(os.path.join(out, f))
    if not os.path.exists(exe):
        log("bcn.exe is missing, so the textures stay unpacked")
        return 0
    for e, mode in (("", "color"), ("_n", "normal"), ("_s", "raw"), ("_e", "raw")):
        big, plain = os.path.join(out, "tmp", f"big{e}.tex"), os.path.join(out, f"model{e}.tex")
        src, dst = big if os.path.exists(big) else plain, os.path.join(out, f"model{e}.dds")
        if not os.path.exists(src):
            continue
        r = subprocess.run([exe, src, dst, mode, str(max(1, (os.cpu_count() or 4) // 3))], capture_output=True, text=True, creationflags=0x08004000)  # no window, below normal
        if r.returncode or not os.path.exists(dst):
            log(f"packing {os.path.basename(src)} failed: {(r.stderr or r.stdout).strip()[-200:]}")
            for f in ("model.dds", "model_n.dds", "model_s.dds", "model_e.dds"):  # all or none
                if os.path.exists(os.path.join(out, f)):
                    os.remove(os.path.join(out, f))
            return 0
        total += os.path.getsize(dst)
    import weather_surface
    import wet_color
    stem = os.path.join(out, "model")
    if weather_surface.build(stem, log=log):
        total += sum(os.path.getsize(stem + suffix) for suffix in wet_color.build(stem, log))
    log(f"textures packed: {total / 1e6:.0f} MB")
    return round(total / 1e6, 1)


def json_key(m):
    t = lambda x: None if not x else (x["image"], tuple(x["offset"]), tuple(x["scale"]), x["rotation"], tuple(x["wrap"]), x["uv"])
    return (t(m["base"]), tuple(round(float(c), 3) for c in m["factor"]), t(m["glow"]), t(m["normal"]), float(m["normal_scale"]) if m["normal"] else None, m["alpha"] != "OPAQUE", m.get("glow_pick"), tuple(round(float(c), 3) for c in m["glow_factor"]))
