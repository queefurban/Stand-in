"""Makes awkward.vrm: a VRM 0.x character with the things real files get wrong or do differently.
Short legs, no neck, chest or shoulder bones, repeated and Japanese bone names, repeating and shifted UVs, cut-out hair cards, a
see-through overlay, a whole-body "glow", glasses that aren't skinned, branching hair springs, a body slider left on,
blink and mouth shapes, a face that looks towards -Z. py -I make_test_vrm.py out.vrm [coat] (numpy only); coat: a long coat that hangs on spine and calves"""
import json, struct, sys, zlib
import numpy as np
nodes, meshes, acc, views, blob = [], [], [], [], bytearray()
def put(a, target=None, typ=None):
    a = np.ascontiguousarray(a); o = len(blob); blob.extend(a.tobytes()); blob.extend(b"\0" * (-len(blob) % 4)); views.append({"buffer": 0, "byteOffset": o, "byteLength": a.nbytes})
    if typ:
        d = {"bufferView": len(views) - 1, "componentType": {"f4": 5126, "u2": 5123, "u4": 5125}[a.dtype.str[1:]], "count": len(a) if a.ndim > 1 else a.size, "type": typ}
        if typ == "VEC3": d["min"], d["max"] = a.min(0).tolist(), a.max(0).tolist()
        acc.append(d); return len(acc) - 1
    return len(views) - 1
def png(a):
    h, w = a.shape[:2]; raw = b"".join(b"\0" + a[y].tobytes() for y in range(h)); c = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + c(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + c(b"IDAT", zlib.compress(raw, 6)) + c(b"IEND", b"")
W = {}
def bone(name, p, par=None):
    i = len(nodes); W[i] = np.array(p, float); nodes.append({"name": name, "translation": (W[i] - (W[par] if par is not None else 0)).tolist()})
    if par is not None: nodes[par].setdefault("children", []).append(i)
    return i
# T-pose facing -Z: the character's left is -X here (the 0.x way)
root = bone("Root", (0, 0, 0)); hips = bone("腰", (0, .62, 0), root); spine = bone("上半身", (0, .72, 0), hips); head = bone("頭", (0, 1.02, 0), spine); hb = {"hips": hips, "spine": spine, "head": head}
for s, x in (("left", -1), ("right", 1)):
    ua = bone("腕", (x * .12, .95, 0), spine); la = bone("ひじ", (x * .32, .95, 0), ua); ha = bone("手首", (x * .50, .95, 0), la)
    ul = bone("leg", (x * .07, .58, 0), hips); ll = bone("leg", (x * .07, .33, .01), ul); ft = bone("leg", (x * .07, .07, .02), ll)
    hb |= {s + "UpperArm": ua, s + "LowerArm": la, s + "Hand": ha, s + "UpperLeg": ul, s + "LowerLeg": ll, s + "Foot": ft}
    f1 = bone("指", (x * .56, .96, -.02), ha); f2 = bone("指", (x * .60, .96, -.02), f1); hb |= {s + "IndexProximal": f1, s + "IndexIntermediate": f2}
    hb[s + "Eye"] = bone("Eye", (x * .045, 1.12, -.10), head)
hr = bone("Hair_root", (0, 1.25, .08), head); h1 = bone("Hair_1", (0, 1.15, .14), hr); h2 = bone("Hair_2", (0, 1.0, .16), h1); hL = bone("Hair_L", (-.08, 1.15, .13), hr); hL2 = bone("Hair_L2", (-.09, 1.0, .14), hL)
sk = [bone(f"Skirt_{k}", (.13 * np.sin(k * np.pi / 3), .58, .13 * np.cos(k * np.pi / 3)), hips) for k in range(6)]; sk2 = [bone(f"Skirt_{k}_end", (.2 * np.sin(k * np.pi / 3), .40, .2 * np.cos(k * np.pi / 3)), sk[k]) for k in range(6)]
joints = [i for i in range(len(nodes)) if i not in (root, hb["leftUpperArm"])]  # a humanoid bone the skin forgot
JI = {n: k for k, n in enumerate(joints)}
def tube(a, b, ra, rb, n, m, wf, uvs=(0, 0, 1, 1), squash=1.0):
    a, b = np.array(a, float), np.array(b, float); d = (b - a) / np.linalg.norm(b - a); e = np.cross(d, [0, 0, 1.0] if abs(d[2]) < .9 else [0, 1.0, 0]); e /= np.linalg.norm(e); f = np.cross(d, e)
    P, N, U, wt = [], [], [], []
    for j in range(m + 1):
        t = j / m; r = ra + (rb - ra) * t
        for i in range(n + 1):
            q = 2 * np.pi * i / n; o = e * np.cos(q) + f * np.sin(q); o = o * [1, 1, squash]; p = a + (b - a) * t + o * r; P.append(p); N.append(o); U.append((uvs[0] + (uvs[2] - uvs[0]) * i / n, uvs[1] + (uvs[3] - uvs[1]) * t)); wt.append(wf(p, t))
    I = [(j * (n + 1) + i, j * (n + 1) + i + 1, (j + 1) * (n + 1) + i) for j in range(m) for i in range(n)] + [(j * (n + 1) + i + 1, (j + 1) * (n + 1) + i + 1, (j + 1) * (n + 1) + i) for j in range(m) for i in range(n)]
    I = np.array(I); P = np.array(P); N = np.array(N); q = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]]); flip = (q * N[I[:, 0]]).sum(1) < 0; I[flip] = I[flip][:, [0, 2, 1]]
    return [P, N, np.array(U), wt, I]
def ball(c, r, n, m, wf, uvs=(0, 0, 1, 1), s=(1, 1, 1)):
    P, N, U, wt = [], [], [], []
    for j in range(m + 1):
        v = np.pi * j / m
        for i in range(n + 1):
            q = 2 * np.pi * i / n; o = np.array([np.sin(v) * np.cos(q), np.cos(v), np.sin(v) * np.sin(q)]); p = np.array(c) + o * r * np.array(s); P.append(p); N.append(o); U.append((uvs[0] + (uvs[2] - uvs[0]) * i / n, uvs[1] + (uvs[3] - uvs[1]) * j / m)); wt.append(wf(p, 0))
    I = np.array([(j * (n + 1) + i, j * (n + 1) + i + 1, (j + 1) * (n + 1) + i) for j in range(m) for i in range(n)] + [(j * (n + 1) + i + 1, (j + 1) * (n + 1) + i + 1, (j + 1) * (n + 1) + i) for j in range(m) for i in range(n)]); P = np.array(P); N = np.array(N)
    q = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]]); I = I[np.linalg.norm(q, axis=1) > 1e-12]; q = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]]); fl = (q * N[I[:, 0]]).sum(1) < 0; I[fl] = I[fl][:, [0, 2, 1]]
    return [P, N, np.array(U), wt, I]
def join(*g):
    o = 0; I = []
    for x in g: I.append(x[4] + o); o += len(x[0])
    return [np.concatenate([x[0] for x in g]), np.concatenate([x[1] for x in g]), np.concatenate([x[2] for x in g]), sum((x[3] for x in g), []), np.concatenate(I)]
one = lambda b: (lambda p, t: {b: 1.0}); mix = lambda a, b: (lambda p, t: {a: 1 - t, b: t})
def prim(g, mat, targets=()):
    P, N, U, wt, I = g; J = np.zeros((len(P), 4), "<u2"); Q = np.zeros((len(P), 4), "<f4")
    for i, w in enumerate(wt):
        for k, (b, x) in enumerate(w.items()): J[i, k] = JI.get(b, JI[spine]); Q[i, k] = x
    p = {"attributes": {"POSITION": put(P.astype("<f4"), typ="VEC3"), "NORMAL": put(N.astype("<f4"), typ="VEC3"), "TEXCOORD_0": put(U.astype("<f4"), typ="VEC2"), "JOINTS_0": put(J, typ="VEC4"), "WEIGHTS_0": put(Q, typ="VEC4")}, "indices": put(I.astype("<u4").ravel(), typ="SCALAR"), "material": mat}
    if targets: p["targets"] = [{"POSITION": put(t.astype("<f4"), typ="VEC3")} for t in targets]; p["extras"] = {"targetNames": ["fat", "目閉じ", "口あ"]}
    return p
limbs = []
for s, x in (("left", -1), ("right", 1)):
    b = hb; limbs += [tube(W[b[s + "UpperArm"]], W[b[s + "LowerArm"]], .035, .03, 24, 30, mix(b[s + "UpperArm"], b[s + "LowerArm"]), (3, 0, 4, 1)), tube(W[b[s + "LowerArm"]], W[b[s + "Hand"]], .03, .022, 24, 30, mix(b[s + "LowerArm"], b[s + "Hand"]), (3, 0, 4, 1)),
        ball(W[b[s + "Hand"]] + [x * .05, 0, 0], .035, 16, 10, one(b[s + "Hand"])), tube(W[b[s + "UpperLeg"]], W[b[s + "LowerLeg"]], .06, .045, 28, 40, mix(b[s + "UpperLeg"], b[s + "LowerLeg"]), (-2, 0, -1, 1)), tube(W[b[s + "LowerLeg"]], W[b[s + "Foot"]], .045, .035, 28, 40, mix(b[s + "LowerLeg"], b[s + "Foot"])), ball(W[b[s + "Foot"]] + [0, -.03, -.04], .045, 18, 12, one(b[s + "Foot"]), s=(1, .8, 1.8))]
body = join(tube((0, .56, 0), (0, .98, 0), .11, .09, 48, 60, mix(hips, spine), squash=.75), tube((0, .96, 0), (0, 1.04, 0), .04, .04, 24, 10, one(head)), *limbs)
fat = np.zeros_like(body[0]); fat[body[0][:, 1] > .5] = body[1][body[0][:, 1] > .5] * .008
hd = ball((0, 1.14, 0), .15, 90, 60, one(head), (0, 0, 1, 1)); P = hd[0]; f = P[:, 2] < -.05
blink = np.zeros_like(P); m = f & (np.abs(P[:, 1] - 1.14) < .03) & (np.abs(np.abs(P[:, 0]) - .045) < .03); blink[m, 1] = -.02
aa = np.zeros_like(P); m = f & (P[:, 1] < 1.06) & (np.abs(P[:, 0]) < .06); aa[m, 1] = -.02
lash = tube((-.06, 1.17, -.149), (.06, 1.17, -.149), .012, .012, 8, 20, one(head), (0, 0, 1, 1), .1)
eyes = join(*(ball(W[hb[s + "Eye"]] + [0, 0, -.02], .025, 16, 12, one(hb[s + "Eye"])) for s in ("left", "right")))
cards = []
for a in np.linspace(-1.2, 1.2, 9):
    p0, p1 = np.array([.15 * np.sin(a), 1.24, .10 * np.cos(a)]), np.array([.19 * np.sin(a), .95, .17 * np.cos(a)]); e = np.array([np.cos(a), 0, -np.sin(a)]) * .035; n = np.array([np.sin(a), 0, np.cos(a)]); g = [[], [], [], [], []]
    for j in range(13):
        t = j / 12
        for k, sd in enumerate((-1, 1)): g[0].append(p0 + (p1 - p0) * t + e * sd); g[1].append(n); g[2].append((k, t)); g[3].append({(hr if t < .4 else h1 if a > -.5 else hL): 1.0} if t < .75 else {(h2 if a > -.5 else hL2): 1.0})
    I = np.array([(2 * j, 2 * j + 1, 2 * j + 2) for j in range(12)] + [(2 * j + 1, 2 * j + 3, 2 * j + 2) for j in range(12)]); G = np.array(g[0]); q = np.cross(G[I[:, 1]] - G[I[:, 0]], G[I[:, 2]] - G[I[:, 0]]); fl = (q * np.array(g[1])[I[:, 0]]).sum(1) < 0; I[fl] = I[fl][:, [0, 2, 1]]; cards.append([G, np.array(g[1]), np.array(g[2]), g[3], I])
def skw(p, t):
    k = int(round(np.arctan2(p[0], p[2]) / (np.pi / 3))) % 6; return {hips: 1 - min(1, t * 1.6), sk[k]: min(1, t * 1.6)}
skirt = tube((0, .62, 0), (0, .38, 0), .13, .21, 60, 24, skw, (0, 0, 6, 2)); coat = lambda p, t: {hips: .42 * (1 - t) + .36 * t, spine: .40 * (1 - t) + .10, hb[("left" if p[0] < 0 else "right") + "UpperLeg"]: .08 + .19 * t, hb[("left" if p[0] < 0 else "right") + "LowerLeg"]: .10 + .15 * t}
if "coat" in sys.argv: skirt = tube((0, .74, 0), (0, .20, 0), .15, .23, 60, 50, coat, (0, 0, 6, 2))  # one piece that follows spine and calves
shirt = tube((0, .66, 0), (0, .97, 0), .118, .098, 60, 40, mix(hips, spine), (0, 0, 1, 1), .78)
def mesh(name, prims, w=None):
    d = {"name": name, "primitives": prims}
    if w: d["weights"] = w
    meshes.append(d); nodes.append({"name": name, "mesh": len(meshes) - 1, "skin": 0}); return len(nodes) - 1
z = np.zeros_like
top = [root, mesh("Body", [prim(body, 0, (fat, z(fat), z(fat)))], [0.5, 0, 0]), mesh("Face", [prim(hd, 1, (z(P), blink, aa)), prim(lash, 2, (z(lash[0]),) * 3), prim(eyes, 3, (z(eyes[0]),) * 3)]), mesh("Hair", [prim(join(*cards), 4)]), mesh("Skirt", [prim(skirt, 5)]), mesh("Shirt", [prim(shirt, 6)])]
gl = join(*(tube((x * .05, 1.13, -.17), (x * .05, 1.13, -.175), .035, .03, 16, 1, one(head)) for x in (-1, 1))); meshes.append({"name": "Glasses", "primitives": [{k: v for k, v in prim([gl[0] - W[head], *gl[1:]], 7).items()}]}); [meshes[-1]["primitives"][0]["attributes"].pop(k) for k in ("JOINTS_0", "WEIGHTS_0")]; nodes.append({"name": "Glasses", "mesh": len(meshes) - 1}); nodes[head]["children"].append(len(nodes) - 1)
Y, X = np.mgrid[0:512, 0:512]
def img(f): a = np.zeros((512, 512, 4), np.uint8); a[..., 3] = 255; f(a); return a
def t_body(a): a[..., :3] = (235, 190, 165); a[(X // 32 + Y // 32) % 2 == 0, :3] = (225, 175, 150)
def t_face(a): a[..., :3] = (240, 200, 175); a[(abs(X - 384) < 60) & (Y > 330) & (Y < 345), :3] = (170, 60, 70)
def t_hair(a): a[..., :3] = (60, 90, 200); a[..., 3] = np.where(np.abs(X - 256) < 230 * (1 - Y / 512) ** .5, 255, 0); a[a[..., 3] == 0, :3] = 255
def t_plaid(a): a[..., :3] = (150, 30, 40); a[X % 128 < 24, :3] = (240, 220, 120); a[Y % 128 < 24, :3] = (30, 60, 30)
def t_shirt(a): a[..., :3] = (245, 245, 250); a[(np.hypot(X - 128, Y - 256) < 60), :3] = (40, 40, 40)
def t_mark(a): a[..., :3] = 0; a[(np.hypot(X - 128, Y - 256) < 50), :3] = (0, 255, 220)
def t_lash(a): a[..., :3] = (20, 10, 20); a[..., 3] = np.where(Y % 128 < 50, 160, 0)
def t_nrm(a): a[..., :3] = (128, 128, 255); a[(X // 16) % 2 == 0, 0] = 180
def t_eye(a): a[..., :3] = 255; a[np.hypot(X - 384, Y - 256) < 90, :3] = (40, 160, 60)
images = [put(np.frombuffer(png(img(f)), np.uint8)) for f in (t_body, t_face, t_hair, t_plaid, t_shirt, t_mark, t_lash, t_nrm, t_eye)]
M = lambda n, t, **k: dict({"name": n, "pbrMetallicRoughness": {"baseColorTexture": {"index": t}} if t is not None else {"baseColorFactor": [.1, .1, .12, 1]}, "extensions": {"KHR_materials_unlit": {}}}, **k)
mats = [M("肌", 0, emissiveTexture={"index": 0}, emissiveFactor=[.3, .3, .3]), M("Face", 1), M("Lash", 6, alphaMode="BLEND"), M("Eyes", 8), M("Hair", 2, alphaMode="MASK", alphaCutoff=.5), M("Skirt", 3), M("Shirt", 4, emissiveTexture={"index": 5}, emissiveFactor=[1, 1, 1], normalTexture={"index": 7}), M("Glasses", None)]
ibm = np.stack([np.linalg.inv(np.block([[np.eye(3), W[j][:, None]], [np.zeros((1, 3)), np.ones((1, 1))]])).T for j in joints]).astype("<f4").reshape(-1, 16)
js = {"asset": {"version": "2.0"}, "extensionsUsed": ["VRM", "KHR_materials_unlit"], "scene": 0, "scenes": [{"nodes": top}], "nodes": nodes, "meshes": meshes, "materials": mats,
      "skins": [{"joints": joints, "inverseBindMatrices": put(ibm, typ="MAT4")}], "textures": [{"source": i, "sampler": 0} for i in range(9)], "samplers": [{"wrapS": 10497, "wrapT": 10497}], "images": [{"bufferView": v, "mimeType": "image/png"} for v in images],
      "extensions": {"VRM": {"meta": {"title": "Awkward", "author": "StandIn tests", "licenseName": "CC0"}, "humanoid": {"humanBones": [{"bone": k, "node": v} for k, v in hb.items()]},
        "blendShapeMaster": {"blendShapeGroups": [{"name": "Blink", "presetName": "blink", "binds": [{"mesh": 1, "index": 1, "weight": 100}]}, {"name": "A", "presetName": "a", "binds": [{"mesh": 1, "index": 2, "weight": 100}]}]},
        "secondaryAnimation": {"boneGroups": [{"comment": "髪", "stiffiness": .8, "gravityPower": .1, "gravityDir": {"x": 0, "y": -1, "z": 0}, "dragForce": .4, "center": -1, "hitRadius": .02, "bones": [hr], "colliderGroups": [0]}, {"comment": "", "stiffiness": .5, "gravityPower": .2, "gravityDir": {"x": 0, "y": -1, "z": 0}, "dragForce": .4, "center": -1, "hitRadius": .02, "bones": sk, "colliderGroups": [1]}],
          "colliderGroups": [{"node": head, "colliders": [{"offset": {"x": 0, "y": .12, "z": 0}, "radius": .13}]}, {"node": hb["leftUpperLeg"], "colliders": [{"offset": {"x": 0, "y": -.1, "z": 0}, "radius": .06}]}]}, "materialProperties": []}},
      "accessors": acc, "bufferViews": views, "buffers": [{"byteLength": len(blob)}]}
h = json.dumps(js).encode(); h += b" " * (-len(h) % 4)
open(sys.argv[1], "wb").write(struct.pack("<4sII", b"glTF", 2, 28 + len(h) + len(blob)) + struct.pack("<I4s", len(h), b"JSON") + h + struct.pack("<I4s", len(blob), b"BIN\0") + bytes(blob)); print("ok", len(blob))
