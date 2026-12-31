"""Gives single-layer sheets a back.

VRM files mark every material "double sided", so a wing or a loose cloth made of one layer looks fine from both sides in
other programs. The game only draws the side a triangle faces, so from the other side such a wing is not there at all.
back() finds the triangles whose back can be seen from outside and lays a second, turned copy just behind them.
"""
import bmesh
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

import rig

FAR = 1.2         # a look this far without hitting anything counts as open (metres)
SEEN = 0.40       # share of looks from the back that must be open
SMALL = 6e-4      # a patch smaller than this (m2) is left alone
MOST = 14000      # triangles added at most, the largest patches first


def _looks(n):
    """n directions over a half sphere around +Z, a little off the rim."""
    i = np.arange(n) + 0.5
    z = 1 - i / n * 0.88
    a = np.pi * (1 + 5 ** 0.5) * i
    r = np.sqrt(1 - z * z)
    return np.stack([r * np.cos(a), r * np.sin(a), z], 1)


def geometry(me):
    co = np.empty(len(me.vertices) * 3, np.float32)
    me.vertices.foreach_get("co", co)
    me.calc_loop_triangles()
    m = len(me.loop_triangles)
    t, p = np.empty(m * 3, np.int32), np.empty(m, np.int32)
    me.loop_triangles.foreach_get("vertices", t)
    me.loop_triangles.foreach_get("polygon_index", p)
    return co.reshape(-1, 3).astype(float), t.reshape(-1, 3), p


def scene(meshes):
    """One tree of everything the avatar has, to see what covers what."""
    C, T, n = [], [], 0
    for me in meshes:
        co, t, _ = geometry(me)
        C.append(co)
        T.append(t + n)
        n += len(co)
    return BVHTree.FromPolygons(np.concatenate(C).tolist(), np.concatenate(T).tolist())


def seen(co, T, tree):
    """For each triangle the share of looks from its back that meet nothing."""
    n = np.cross(co[T[:, 1]] - co[T[:, 0]], co[T[:, 2]] - co[T[:, 0]])
    area = np.linalg.norm(n, axis=1)
    out, few, many = np.zeros(len(T)), _looks(5), _looks(20)
    for i in np.nonzero(area > 1e-10)[0]:
        b = -n[i] / area[i]
        x = np.cross(b, [0.0, 0, 1] if abs(b[2]) < 0.9 else [1.0, 0, 0])
        x /= np.linalg.norm(x)
        M = np.stack([x, np.cross(b, x), b])
        o = Vector(co[T[i]].mean(0) + b * 2e-5)
        free = lambda D: sum(tree.ray_cast(o, Vector(d), FAR)[0] is None for d in D @ M)
        if free(few) >= 2:
            out[i] = free(many) / len(many)
    return out, area / 2


def pick(co, T, tree):
    """Which triangles get a back: smoothed over the surface, so a sheet is taken whole and a stray look is not."""
    s, area = seen(co, T, tree)
    if not (s > SEEN).any():
        return np.zeros(len(T), bool)
    key = rig.weld(co)
    K, n = key[T], key.max() + 1
    for _ in range(3):
        w, v = np.zeros(n), np.zeros(n)
        for k in range(3):
            np.add.at(w, K[:, k], area)
            np.add.at(v, K[:, k], area * s)
        s = 0.5 * s + 0.5 * (v / np.maximum(w, 1e-15))[K].mean(1)
    take = s > SEEN
    comp = rig.components(n, K[take])[K[:, 0]]
    size = np.bincount(comp[take], weights=area[take], minlength=n)
    many = np.bincount(comp[take], minlength=n)
    left = MOST
    keep = np.zeros(n, bool)
    for c in np.argsort(-size):
        if size[c] < SMALL:
            break
        if many[c] <= left:
            keep[c] = True
            left -= many[c]
    return take & keep[comp]


def back(me, tree, gap=0.0024):
    """Adds the backs to one mesh and marks both sides ("twin"). Returns (triangles added, their area in cm2)."""
    co, T, poly = geometry(me)
    if len(T) < 2:
        return 0, 0.0
    take = pick(co, T, tree)
    if not take.any():
        return 0, 0.0
    faces = np.unique(poly[take])
    area = float(np.linalg.norm(np.cross(co[T[take, 1]] - co[T[take, 0]], co[T[take, 2]] - co[T[take, 0]]), axis=1).sum() / 2)
    nor = np.empty(len(me.loops) * 3, np.float32)
    me.corner_normals.foreach_get("vector", nor)
    nor = nor.reshape(-1, 3)
    own = me.has_custom_normals
    old = me.attributes.get("twin")
    if old is None:
        me.attributes.new("twin", "INT", "FACE")
    bm = bmesh.new()
    bm.from_mesh(me)
    bm.faces.ensure_lookup_table()
    src, twin = bm.loops.layers.int.new("sheet_src"), bm.faces.layers.int["twin"]
    i = 0
    for f in bm.faces:
        for l in f.loops:
            l[src] = i
            i += 1
    front = [bm.faces[int(x)] for x in faces]
    for f in front:
        f[twin] = 1
    n0 = len(bm.faces)
    got = bmesh.ops.duplicate(bm, geom=front)["geom"]
    new = [g for g in got if isinstance(g, bmesh.types.BMFace)]
    vs = [g for g in got if isinstance(g, bmesh.types.BMVert)]
    # the way back is the same for all points of one place, or the copy would tear along its seams
    place = {}
    at = lambda v: tuple(np.round(np.array(v.co[:]) * 2e4).astype(int))
    for f in new:
        a = f.calc_area()
        for v in f.verts:
            place[at(v)] = place.get(at(v), Vector((0, 0, 0))) + f.normal * a
    step = {}
    for v in vs:
        d = place[at(v)]
        rim = any(len(e.link_faces) < 2 for e in v.link_edges)
        step[v] = (d.normalized() if d.length > 1e-14 else Vector((0, 0, 0)), rim)
    for v, (d, rim) in step.items():
        v.co -= d * (gap * (0.15 if rim else 1.0))
    bmesh.ops.reverse_faces(bm, faces=new)
    bm.to_mesh(me)
    bm.free()
    a = me.attributes["sheet_src"]
    idx = np.empty(len(me.loops), np.int32)
    a.data.foreach_get("value", idx)
    me.attributes.remove(a)
    if own:
        n2 = nor[idx]
        start = np.empty(len(me.polygons), np.int32)
        me.polygons.foreach_get("loop_start", start)
        n2[start[n0]:] *= -1
        me.normals_split_custom_set(n2.tolist())
    me.update()
    return len(new), area * 1e4
