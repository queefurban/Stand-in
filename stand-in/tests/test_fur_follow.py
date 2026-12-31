"""Do the hairs move exactly with the skin under their roots?  py -I test_fur_follow.py <folder of a conversion made with STANDIN_FUR_DUMP=1> [poses]
Reads only the finished files (model.glb and the movement files), the way the mod does: shares rounded to 255ths, up to four each.
Every body joint, tail, ear, finger, the blink, every face movement, breathing and the wing's net are moved at random and together.
Then each root is held against the place on the skin's triangle it grew out of."""
import os, struct, sys
import numpy as np
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import rig
D = sys.argv[1]; N = int(sys.argv[2]) if len(sys.argv) > 2 else 60
a = rig.Avatar(os.path.join(D, "model.glb")); n = len(a.P)
z = np.load(os.path.join(D, "fur_roots.npz")); C, B = z["corners"], z["shares"]
_, _, nv, first, far = struct.unpack("<4s4I", open(os.path.join(D, "model_fur.bin"), "rb").read())
assert nv == n and first + len(C) == n and first <= far <= n, "model_fur.bin doesn't fit the model"
read = lambda e: open(os.path.join(D, "model" + e), "rb").read() if os.path.exists(os.path.join(D, "model" + e)) else None
J, W, _ = rig.top4(a.D)
q = np.floor(W * 255); r = W * 255 - q                       # the mod's own rounding: rest to the biggest fractions
for i in range(4):
    k = r.argmax(1); need = q.sum(1) < 255; q[need, k[need]] += 1; r[np.arange(n), k] = -1
W = q / 255
IBM = a.view(a.js["skins"][0]["inverseBindMatrices"]).reshape(-1, 4, 4).astype(float)
pos = np.array([np.linalg.inv(m.T)[:3, 3] for m in IBM]); pos = np.stack([pos[:, 0], -pos[:, 2], pos[:, 1]], 1)
nodes, js = a.js["nodes"], a.js["skins"][0]["joints"]
par = {c: i for i, x in enumerate(nodes) for c in x.get("children", [])}
def up(i):
    i = par.get(i)
    while i is not None and i not in js: i = par.get(i)
    return -1 if i is None else js.index(i)
parent = [up(i) for i in js]
rec = np.dtype([("v", "<u4"), ("p", "<f4", 3), ("j", "u1", 4), ("w", "u1", 4)])
f = read("_springs.bin"); _, sv, nj, nc, na, nr, nq = struct.unpack_from("<7I", f, 4); assert sv == n
sj = [struct.unpack_from("<hBB3f3f", f, 32 + 32 * na + 64 * i) for i in range(nj)]
o = 32 + 32 * na + 64 * nj + 32 * nc + 8 * nq; S = np.frombuffer(f, rec, nr, o); blink = np.zeros((n, 3))
if len(f) > o + 24 * nr:
    b = np.frombuffer(f, np.dtype([("v", "<u4"), ("d", "<f4", 3)]), -1, o + 24 * nr + 8); blink[b["v"]] = b["d"]
h = read("_hands.bin"); H = np.zeros(0, rec); hj = []
if h:
    _, sv, nf, nr2 = struct.unpack_from("<4I", h, 4); assert sv == n
    hj = [struct.unpack_from("<hBB32s3f", h, 20 + 48 * i) for i in range(nf)]; H = np.frombuffer(h, rec, nr2, 20 + 48 * nf)
assert not (np.isin(S["v"], H["v"])).any(), "a point follows springs and fingers"
c = read("_faces.bin"); faces = []
if c:
    _, sv, nch, v, rr = struct.unpack_from("<5I", c, 4); assert sv == n
    pt = np.frombuffer(c, np.dtype([("v", "<u4"), ("p", "<f4", 3), ("a", "<u4"), ("n", "<u4")]), v, 24 + 12 * nch); mv = np.frombuffer(c, np.dtype([("c", "<u4"), ("d", "<f4", 3)]), rr, 24 + 12 * nch + 24 * v)
    who = np.repeat(pt["v"], pt["n"]); names = [c[24 + 12 * i:36 + 12 * i].strip(b"\0").decode() for i in range(nch)]
    for i in range(nch):
        d = np.zeros((n, 3)); k = mv["c"] == i; d[who[k]] = mv["d"][k]; faces.append(d)
cl = read("_cloth.bin"); net = None
if cl:
    _, sv, ns, nc2, nn, nl, nt, nk, nq2, nh = struct.unpack_from("<10I", cl, 4); assert sv == n
    o = 44 + 32 * (ns + nc2); node = np.array([struct.unpack_from("<3f", cl, o + 32 * i) for i in range(nn)]); o += 32 * nn + 16 * nl + 6 * nt + (-6 * nt % 4) + 32 * nk
    net = np.frombuffer(cl, np.dtype([("v", "<u4"), ("p", "<f4", 3), ("q", "u1", 4), ("w", "u1", 4), ("k", "u1", 8), ("s", "<f4")]), nq2, o)
rng = np.random.default_rng(1)
def rot(deg):
    x = rng.normal(size=3); x /= np.linalg.norm(x); t = np.radians(deg); K = np.array([[0, -x[2], x[1]], [x[2], 0, -x[0]], [-x[1], x[0], 0]])
    return np.eye(3) + np.sin(t) * K + (1 - np.cos(t)) * K @ K
def chain(par, head, deg):
    M = []
    for p, h_, d in zip(par, head, deg):
        R, t = (np.eye(3), np.zeros(3)) if p < 0 else M[p]
        L = rot(d); h_ = np.asarray(h_, float); M.append((R @ L, R @ (h_ - L @ h_) + t))
    return M
def swing(P, r, M):
    if not len(r): return P
    R, t = np.stack([m[0] for m in M] + [np.eye(3)]), np.stack([m[1] for m in M] + [np.zeros(3)]); j = np.where(r["j"] == 255, len(M), r["j"]); w = np.where(r["j"] == 255, 0, r["w"]) / 255
    p = P[r["v"]]; x = np.einsum("nkab,nb->nka", R[j], p) + t[j]; Q = P.copy(); Q[r["v"]] = p + (w[..., None] * (x - p[:, None])).sum(1); return Q
roots = first + np.arange(len(C)).reshape(-1, 9)[:, :5].ravel(); Cr, Br = C.reshape(-1, 9, 3)[:, :5].reshape(-1, 3), B.reshape(-1, 9, 3)[:, :5].reshape(-1, 3)
tips = first + np.arange(len(C)).reshape(-1, 9)[:, 5:].ravel(); L0 = np.linalg.norm(a.P[tips] - a.P[tips - 5], axis=1)
def measure(P):
    s = (P[Cr] * Br[..., None]).sum(1); t = P[Cr]; m = np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0]); m /= np.maximum(np.linalg.norm(m, axis=1, keepdims=True), 1e-12)
    return np.linalg.norm(P[roots] - s, axis=1) * 1000, ((P[roots] - s) * m).sum(1) * 1000
rest, _ = measure(a.P); print(f"at rest: roots {np.median(rest):.2f} mm under the skin, at most {rest.max():.2f}")
def body(P, big):
    M = chain(parent, pos, rng.uniform(0, big, len(js))); R, t = np.stack([m[0] for m in M]), np.stack([m[1] for m in M])
    return (W[..., None] * (np.einsum("nkab,nb->nka", R[J], P) + t[J])).sum(1)
def run(name, make, k):
    off, out, st = [], [], []
    for _ in range(k):
        P = make(); d, g = measure(P); off.append(d); out.append(g); st.append(np.abs(np.linalg.norm(P[tips] - P[tips - 5], axis=1) - L0) * 1000)
    off, out, st = np.concatenate(off), np.concatenate(out), np.concatenate(st)
    print(f"{name:28s} root to its place on the skin: middle {np.median(off):.2f}, 99.9 % {np.percentile(off, 99.9):.2f}, most {off.max():.2f} mm | above the skin: most {max(out.max(), 0):.2f} mm, share {(out > 0.05).mean() * 100:.3f} % | hair length changes by 99.9 % {np.percentile(st, 99.9):.2f} mm")
    return off, out
A = [0.0]
def face(P):
    P = P + blink * rng.random()
    for d in faces: P = P + d * rng.random() * (0.6 if len(faces) > 4 else 1)
    return P
res = {}
res["bones"] = run("bones, up to 60 degrees", lambda: body(a.P, 60), N)
if len(S): res["springs"] = run("tail, ears and other springs", lambda: swing(a.P, S, chain([x[0] for x in sj], [x[3:6] for x in sj], rng.uniform(0, 40, nj))), N)
if len(H): res["fingers"] = run("fingers", lambda: swing(a.P, H, chain([x[0] for x in hj], [x[4:7] for x in hj], rng.uniform(0, 60, len(hj)))), N)
if faces or np.abs(blink).any(): res["face"] = run("face, blink, breathing", lambda: face(a.P), N)
if net is not None:
    def cloth():
        d = rng.normal(size=(3, 3)) * 0.12; move = np.sin(node @ rng.normal(size=(3, 3)) * 6) @ d; P = a.P.copy(); P[net["v"]] += net["s"][:, None] * (net["w"][..., None] / 255 * move[np.minimum(net["q"], nn - 1)]).sum(1); return P
    res["net"] = run("the wing's net", cloth, N)
if len(sys.argv) > 3:  # recorded poses: R (poses, bones, 3, 3), T (poses, bones, 3), names
    zp = np.load(sys.argv[3]); pn = list(zp["names"]); ix = [pn.index("Pelvis" if a.js["nodes"][i]["name"] == "Hips" else a.js["nodes"][i]["name"]) for i in js]; turn_ = iter(range(len(zp["R"])))
    def recorded():
        q = next(turn_); R, t = zp["R"][q][ix], zp["T"][q][ix]; return (W[..., None] * (np.einsum("nkab,nb->nka", R[J], a.P) + t[J])).sum(1)
    res["recorded"] = run("bones as recorded in play", recorded, len(zp["R"]))
def every():
    P = face(a.P); P = swing(P, S, chain([x[0] for x in sj], [x[3:6] for x in sj], rng.uniform(0, 30, nj))); P = swing(P, H, chain([x[0] for x in hj], [x[4:7] for x in hj], rng.uniform(0, 45, len(hj)))); return body(P, 45)
res["all"] = run("all of it together", every, N)
strict = {k: res[k] for k in res if k not in ("bones", "all", "springs")} or res
nm = [a.js["nodes"][i]["name"] for i in js]; full = np.zeros((n, len(js))); np.add.at(full, (np.arange(n)[:, None], J), W)
t = a.P[Cr]; knee = np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0])[:, 1] > 0  # behind the knees fur.py allows more, or they would be bald
knee &= sum(full[roots][:, nm.index(s + "_Thigh")] * full[roots][:, nm.index(s + "_Calf")] for s in "LR") > 0.02
part = lambda x, k: x[1][np.tile(k, len(x[1]) // len(k))]
worst = max(np.percentile(part(x, ~knee), 99.99) for x in strict.values()); top = max(x[1].max() for x in res.values())
back = max([part(x, knee).max() for x in strict.values()] + [0]) if knee.any() else 0
print(f"RESULT {os.path.basename(os.path.normpath(D))}: 99.99 % of the roots stay within {max(worst, 0):.2f} mm above the skin (played poses, face, fingers, wing net); behind bent knees up to {max(back, 0):.1f} mm ({knee.mean() * 100:.1f} % of the roots); worst single one in made-up extreme poses {top:.1f} mm")
sys.exit(0 if worst < 0.5 and back < 7 else 1)
