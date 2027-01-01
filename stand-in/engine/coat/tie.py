"""Dense coat, step 3: every hair moves exactly as the avatar's own skin under its root.
py tie.py <work folder> <hairs.npz> <jason|lucia>   package/additem-* -> tied/additem-*, and bones.json
In place only: weights, bone numbers and bone lists change."""
import os, sys, json, hashlib, shutil, struct, ast, re
import numpy as np
from pathlib import Path
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
from geoms import geoms
from rhash import joaat
from widen import widen
import person, shapes, tips
TIPS = lambda free: min(28, max(10, free - 28))   # bones kept for hair tips that move; face and breathing get theirs first
LIST, PARTS = int(os.environ.get("STANDIN_COAT_BONES", 140)), 64   # bones in a coat's list (140 played on 12-31, more never tried in the game), moving parts the drawing module takes
SHA = lambda b: hashlib.sha256(b).hexdigest()


def main():
    z = np.load(sys.argv[2]); root = Path(sys.argv[1]); who = sys.argv[3]; SKIN, FREE = person.PEOPLE[who]["skin"], person.PEOPLE[who]["free"]
    src = next((root / "package").glob("additem-*")); out = root / "tied" / src.name; shutil.rmtree(root / "tied", ignore_errors=True); shutil.copytree(src, out)
    ix = person.bones(who); known = set(ix.values())
    names = z["names"].tolist(); joints = [ast.literal_eval(str(j)) for j in z["joints"]]; body, S, F = z["body"].astype(float), z["spring"].astype(float), z["finger"].astype(float)
    assert not set(names) - set(SKIN), set(names) - set(SKIN)
    cover = S.max(0); need = [j for j in np.argsort(-S.sum(0)) if cover[j] > .004]
    print("skin joints", len(names), "| swinging joints under the fur", len(need), "of", S.shape[1], "| finger share of the hairs max %.2f, hairs over 5 %%: %d" % (F.sum(1).max(), (F.sum(1) > .05).sum()))
    print("  kinds", {k: sum(joints[j]["kind"] == k for j in need) for k in sorted({joints[j]["kind"] for j in need})}, "keys", sorted(joints[0]))
    ids = [SKIN[n] for n in names]; fing = [k for k in range(F.shape[1]) if F[:, k].max() > .004]; pool = FREE + [b for b in person.leaves(who) if b not in FREE and b not in ids]
    # A tip bone copies an uneven size of its body bone (the game makes Lucia's thighs 27 % wider) only if their axes line up. Otherwise the tips
    # of a big patch land centimetres off and sink into the skin: bare fronts of the thighs. So those bones are kept for the tips.
    line = {int(k): v for k, v in json.loads((H / "aligned.json").read_text())[who].items()}; kept = [b for k in ("L_Thigh", "R_Thigh", "L_Calf", "R_Calf", "Hips", "Neck0", "L_UpperArm", "R_UpperArm", "Spine3") if k in names for b in line.get(SKIN[k], [])[:3] if b not in ids]
    pool = [b for b in pool if b not in kept] + [b for b in dict.fromkeys(kept) if b in pool]
    ch = [c for c in z["channels"].tolist() if c] if "channels" in z else []; move = 14 + (0 if not ch else 9 + (12 if len(ch) > 1 else 0))
    room = min(LIST - len(set(ids)) - move, PARTS) - len(fing); folded = 0
    while len(need) > room:   # too many: the one that matters least goes with the joint it hangs on
        j = need.pop(); p = joints[j]["parent"]; folded += 1; S = S.copy(); full_p = p if isinstance(p, int) and p in need else None
        if full_p is not None: S[:, full_p] += S[:, j]
        S[:, j] = 0
    if folded: print("  swinging joints folded into the one they hang on:", folded)
    free_s, free_f = pool[:len(need)], pool[len(need):len(need) + len(fing)]; used = sorted(set(ids)) + free_s + free_f; col = {b: k for k, b in enumerate(used)}; full = np.zeros((len(body), len(used)))
    left = 1 - (S.sum(1) + F.sum(1)).clip(0, 1)
    for q, b in enumerate(ids): full[:, col[b]] += body[:, q] * left
    for j, b in zip(need, free_s): full[:, col[b]] += S[:, j]
    for j, b in zip(fing, free_f): full[:, col[b]] += F[:, j]
    full /= full.sum(1, keepdims=True)
    add, rows = shapes.share(full, used, z["shape"].astype(float), ch, min(LIST - len(used) - TIPS(LIST - len(used)), 48)) if ch else (np.zeros((len(full), 0)), [])
    mine = [b for b in pool if b not in used][:len(rows)]; assert len(mine) == len(rows); own = len(used); full, used = np.concatenate([full, add], 1), used + mine
    sway, soft = (float(z[k]) if k in z else 1.0 for k in ("sway", "soft")); C3 = z["C"].astype(float).reshape(-1, 3, 3); take, moving, anchor = tips.choose(full[:, :own], used[:own], C3, z["n"].astype(float), min(28, LIST - len(used)))
    for e in moving: e.update(fwd=e["fwd"] * min(1, sway), back=e["back"] * sway, side=e["side"] * sway, hz=3 / soft)
    left_t = [b for b in pool if b not in used]; mine_t = [None] * len(moving)
    for m_ in sorted(range(len(moving)), key=lambda m_: ("Thigh" not in next((k for k in names if SKIN[k] == moving[m_]["on"]), ""), -moving[m_]["hairs"])):   # the best for the thighs, then for the biggest patches
        good = [b for b in line.get(moving[m_]["on"], []) if b in left_t]; mine_t[m_] = good[0] if good else None; left_t = [b for b in left_t if b != mine_t[m_]]
    mine_t = [left_t.pop(0) if b is None else b for b in mine_t]; assert len(set(mine_t)) == len(mine_t) and len(mine_t) == len(moving); take *= full[np.arange(len(full)), anchor][:, None]
    full = np.concatenate([full, np.zeros((len(full), len(moving)))], 1); used = used + mine_t; end = full.astype(np.float32)   # of the tips
    end[:, len(used) - len(moving):] = take; end[np.arange(len(end)), anchor] -= take.sum(1); end = end.clip(0)
    weights = lambda i: np.where((i % 3 == 2)[:, None], end[i // 3], full[i // 3])
    print("bones", len(used), "of them breathing and face", len(mine))
    lod = np.load(root / "sources/lod.npz"); C = z["C"].astype(float).reshape(-1, 3)
    key = lambda p: np.rint(p * 5000).astype(np.int64)
    from collections import defaultdict
    ok_all, man = True, (out / "manifest.txt").read_text()
    order = np.lexsort(np.round(C / 1e-4).T); worst_all = {}
    for s in ("+hi", "", "+lo"):
        f = next(out.glob("*_m_full%s.zdd" % s)); G, Rz, b = geoms(str(f))
        if len(used) > len(G[0]["pal"]):
            was, size = SHA(b), len(b); have = G[0]["pal"]; more = [ix[i] for i in used if ix[i] not in have]; spare = [h for h in ix.values() if h not in have and h not in more]; more = (more + spare)[:LIST - len(have)]; assert len(have) + len(more) == LIST
            nb, at_ = widen(f, more); m_ = json.loads(man); e = m_[f.stem]; assert e["sha256"] == was; e.update(sha256=SHA(nb), bytes=len(nb), header=nb[:16].hex(), joaat_at=at_); man = json.dumps(m_, indent=2) + "\n"
            t = (out / "additem.txt").read_text(); assert t.count("file %s %d" % (f.name, size)) == 1; (out / "additem.txt").write_text(t.replace("file %s %d" % (f.name, size), "file %s %d" % (f.name, len(nb))), newline=""); G, Rz, b = geoms(str(f))
        b = bytearray(b); ob = bytes(b); old = G[0]["pal"]; n = len(old); pat = struct.pack("<%dI" % n, *old)
        new = [ix[i] for i in used]
        for x in old:
            if len(new) < n and x not in new and x in known: new.append(x)
        new += [h for h in ix.values() if h not in new][:n - len(new)]   # the list came with Jason's bones: hers instead of the few she lacks
        new.sort(); assert len(set(new)) == n; at = np.array([new.index(ix[i]) for i in used]); k = b.find(pat); lists = 0; may = np.zeros(len(b), bool)
        while k >= 0: b[k:k + 4 * n] = struct.pack("<%dI" % n, *new); may[k:k + 4 * n] = 1; lists += 1; k = b.find(pat, k + 1)
        g0 = 16 + (len(b) - 16 - len(Rz.gfx)); far, L1, cut, seen = 0, [], [], []
        for g in G:
            i = match(C, g["pos"]); tol = rounding(g["pos"]); d = np.linalg.norm(C[i] - g["pos"], axis=1); far = max(far, d.max()); assert len(np.unique(i)) == len(i) and d.max() < tol, (d.max(), tol); r = i // 3; seen.append(np.unique(r))
            m = g["W"].shape[1]; X = weights(i); g["i"] = i; o = np.argsort(-X, 1, kind="stable")[:, :m]; w = np.take_along_axis(X, o, 1); cut.append(1 - w.sum(1)); w /= w.sum(1, keepdims=True)
            q = np.floor(w * 255).astype(int); rest = 255 - q.sum(1); fr = np.argsort(-(w * 255 - q), 1)
            for t in range(m): np.add.at(q, (np.arange(len(q)), fr[:, t]), (rest > t).astype(int))
            oo = np.argsort(-q, 1, kind="stable"); q = np.take_along_axis(q, oo, 1); o = np.take_along_axis(o, oo, 1); assert (q.sum(1) == 255).all(); jj = at[o]; jj[q == 0] = 0
            for part, (sw, sj) in enumerate(((6, 8), (7, 9))[:m // 4]):
                for sec, v in ((sw, q), (sj, jj)):
                    a = g0 + g["vb"] + g["sec"][sec][0]; b[a:a + 4 * g["nv"]] = v[:, 4 * part:4 * part + 4].astype("u1").tobytes(); may[a:a + 4 * g["nv"]] = 1
            g["r"] = r
        assert not ((np.frombuffer(bytes(b), "u1") != np.frombuffer(ob, "u1")) & ~may).any() and len(b) == len(ob); f.write_bytes(bytes(b))
        G2 = geoms(str(f))[0]; off = []
        for g, g1 in zip(G2, G):   # read back: every point of every hair against the skin
            M = np.zeros((g["nv"], n)); [np.add.at(M, (np.arange(g["nv"]), g["J"][:, a]), g["W"][:, a] / 255.) for a in range(g["W"].shape[1])]
            if rows: off.append(np.linalg.norm(np.tensordot(M[:, at][:, own:own + len(rows)], np.stack([x[1] for x in rows]), (1, 0))[:, [shapes.FACE.index(c) for c in ch]] - z["shape"][g1["r"]], axis=2).max(1) * 1000)
            E = np.zeros_like(M); E[:, at] = weights(g1["i"]); L1.append(abs(M - E).sum(1)); assert list(g["pal"]) == new
        if off: print("    breathing and face off by at most (mm, full share): median %.2f, 99 %% %.2f, worst %.2f" % tuple(np.percentile(np.concatenate(off), (50, 99, 100))))
        L1, cut = np.concatenate(L1), np.concatenate(cut); pts = sum(g["nv"] for g in G)
        man = man.replace(SHA(ob), SHA(bytes(b)))
        print("%-4s lists %d, points %d all paired once, place off %.4f mm at most | weights off: median %.4f, 99 %% under %.4f, most %.4f | cut %.3f most" % (s or "base", lists, pts, far * 1000, np.median(L1), np.percentile(L1, 99), L1.max(), cut.max()))
    hi = np.unique(np.concatenate(seen)) if 0 else None
    (out / "manifest.txt").write_text(man, newline="")
    (root / "bones.json").write_text(json.dumps(dict(skin={n: SKIN[n] for n in names}, swing=[dict(joint=int(j), bone=b, kind=joints[j]["kind"], anchor=joints[j]["anchor"], share=float(cover[j])) for j, b in zip(need, free_s)], fingers=[dict(joint=int(j), bone=b) for j, b in zip(fing, free_f)], shifts=[dict(bone=int(b), on=int(a), at=s.tolist()) for b, (a, s) in zip(mine, rows)], tips=[dict(e, bone=int(b), mid=e["mid"].tolist(), lay=e["lay"].tolist(), wet=e["wet"].tolist()) for b, e in zip(mine_t, moving)], list=new), indent=1))
    print("DONE", out)


def rounding(p):
    """How far the game's file may move a point: it keeps 65536 places along each side of the box around the block, so long avatars get bigger steps."""
    return max(2.5e-5, 0.55 * float(np.linalg.norm(p.max(0) - p.min(0))) / 65535)


def match(C, p):
    """Which point of the hairs is this? Exact pairing through a fine grid."""
    q = 2e-4; lo = np.minimum(C.min(0), p.min(0)) - 1; h = lambda c: (c[:, 0] * 1000003 + c[:, 1]) * 1000003 + c[:, 2]
    A = np.floor((C - lo) / q).astype(np.int64); ka = h(A); o = np.argsort(ka, kind="stable"); ka = ka[o]; B = np.floor((p - lo) / q).astype(np.int64); best = np.full(len(p), 9.0); at = np.full(len(p), -1)
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            for dz in (-1, 0, 1):
                kb = h(B + [dx, dy, dz]); s, e = np.searchsorted(ka, kb), np.searchsorted(ka, kb, "right")
                for t in range(int((e - s).max())):
                    k = np.flatnonzero(s + t < e); c = o[s[k] + t]; d = np.linalg.norm(C[c] - p[k], axis=1); y = d < best[k]; best[k[y]] = d[y]; at[k[y]] = c[y]
    assert (at >= 0).all(); return one_each(C, p, at)


def one_each(C, p, at):
    """Points closer together than the file's rounding can pick the same original: share those few out, one each, nearest pairs first."""
    u, n = np.unique(at, return_counts=True)
    if len(u) == len(at): return at
    at = at.copy(); free = np.ones(len(C), bool); free[at] = False
    for c in u[n > 1]:
        k = np.flatnonzero(at == c); near = np.append(np.flatnonzero(free & (abs(C - C[c]) < 6e-5).all(1)), c); d = np.linalg.norm(p[k][:, None] - C[near][None], axis=2); got = set(); used = set()
        for q in np.argsort(d, axis=None):
            i, j = divmod(int(q), len(near))
            if i in got or j in used: continue
            assert d[i, j] < rounding(p), d[i, j]; at[k[i]] = near[j]; got.add(i); used.add(j)
        assert len(got) == len(k); free[near] = True; free[at[k]] = False
    print("    points shared out one to one:", int((n > 1).sum())); return at


main()
