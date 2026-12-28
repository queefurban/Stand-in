"""Wings that hang on the hands and grow out of the back: the skin between arm and back becomes a net that hangs, folds
and stays off the body.

Works on the arrays of rig.Avatar; a wing that is one piece with the body, or
that never reaches the back, is left as it is.
"""
import heapq

import numpy as np

import rig

from rig import components, st, unit, weld

RIM, REACH, HOLD, CROSS, FS, SQ, BEND, POWER = 0.055, 0.027, 1.4, 0.02, 0.9, 0.03, 0.4, 1.5
DEEP, UPTO = 0.012, 0.45
SHORT = 0.045


def sheet(a, side):
    """One wing's skin: (points, their welded number, welded places, triangles in points, in welded numbers), or None."""
    w = [i for i, j in enumerate(a.joints) if j["kind"] == 4 and j["anchor"] == "LR"[side < 0] + "_Hand"]
    if not w:
        return None
    key = weld(a.P)
    comp = components(key.max() + 1, key[a.T])[key]
    on = a.S[:, w].sum(1) > 0.5
    if on.sum() < 20:
        return None
    ids, c = np.unique(comp[on], return_counts=True)
    k = np.nonzero(comp == ids[c.argmax()])[0]
    body = np.bincount(comp).argmax()
    q, wi = np.unique(key[k], return_inverse=True)
    wi = wi.ravel()
    at = np.full(len(a.P), -1)
    at[k] = wi
    T = a.T[np.isin(a.T, k).all(1)]
    P = np.zeros((len(q), 3))
    P[wi] = a.P[k]
    fused = ids[c.argmax()] == body or (a.share("Head", "L_Calf", "R_Calf")[k] > 0.5).any()
    return dict(k=k, wi=wi, P=P, T=T, F=at[T], w=w, fused=fused)


def tri_near(p, A, B, C):
    """Distance of p to each triangle, and the three shares of the nearest place on it."""
    ab, ac, ap, bp, cp = B - A, C - A, p - A, p - B, p - C
    dot = lambda x, y: (x * y).sum(1)
    d1, d2, d3, d4, d5, d6 = dot(ab, ap), dot(ac, ap), dot(ab, bp), dot(ac, bp), dot(ab, cp), dot(ac, cp)
    va, vb, vc = d3 * d6 - d5 * d4, d5 * d2 - d1 * d6, d1 * d4 - d3 * d2
    s = va + vb + vc
    s = np.where(abs(s) < 1e-18, 1e-18, s)
    v, w = vb / s, vc / s
    best, W = np.full(len(A), 9.0), np.zeros((len(A), 3))
    for P0, P1, i, j in ((A, B, 0, 1), (B, C, 1, 2), (C, A, 2, 0)):
        t = np.clip(dot(p - P0, P1 - P0) / np.maximum(dot(P1 - P0, P1 - P0), 1e-18), 0, 1)
        d = np.linalg.norm(p - P0 - t[:, None] * (P1 - P0), axis=1)
        z = d < best
        best[z] = d[z]
        u = np.zeros((int(z.sum()), 3))
        u[:, i], u[:, j] = 1 - t[z], t[z]
        W[z] = u
    d = np.linalg.norm(p - A - v[:, None] * ab - w[:, None] * ac, axis=1)
    z = (va >= 0) & (vb >= 0) & (vc >= 0) & (d < best)
    best[z] = d[z]
    W[z] = np.stack([1 - v - w, v, w], 1)[z]
    return best, W


def mids(P, T):
    """For every place of the sheet the place half-way through to its other side."""
    A, B, C = (P[T[:, i]] for i in range(3))
    TN = np.cross(B - A, C - A)
    N = np.zeros_like(P)
    for j in range(3):
        np.add.at(N, T[:, j], TN)
    N, TN = unit(N), unit(TN)
    c = (A + B + C) / 3
    rad = np.linalg.norm(np.stack([A, B, C]) - c, axis=2).max(0)
    out = P.copy()
    for i in range(len(P)):
        k = np.nonzero((np.linalg.norm(c - P[i], axis=1) < rad + 0.045) & (TN @ N[i] < -0.2))[0]
        if len(k):
            d, W = tri_near(P[i], A[k], B[k], C[k])
            j = int(np.argmin(d))
            if d[j] < 0.045:
                out[i] = (P[i] + W[j] @ np.stack([A[k[j]], B[k[j]], C[k[j]]])) / 2
    return out


class Body:
    """The body's skin without wings, arms and head: the nearest place on it, with its joints and the tail's."""

    def __init__(self, a, wings):
        bad = np.zeros(len(a.P), bool)
        for w in wings:
            bad[w["k"]] = True
        bad |= a.share(*[n for n in a.names if any(x in n for x in ("Arm", "arm", "Hand", "Head", "Neck"))]) > 0.5
        tail = [i for i, j in enumerate(a.joints) if j["kind"] == 0]
        kids = {i: [k for k in tail if a.joints[k]["parent"] == i] for i in tail}
        deep = lambda i: 1 + max([deep(k) for k in kids[i]], default=0)
        main, roots = [], [k for k in tail if a.joints[k]["parent"] < 0]
        if roots:
            i = max(roots, key=deep)
            main = [i]
            while kids[i]:
                i = max(kids[i], key=deep)
                main.append(i)
        rest = [i for i in range(len(a.joints)) if i not in main]
        if rest:
            bad |= a.S[:, rest].sum(1) > 0.05  # what swings by itself holds nothing
        self.T, self.a = a.T[~bad[a.T].any(1)], a
        self.A, self.B, self.C = (a.P[self.T[:, i]] for i in range(3))
        self.mid = (self.A + self.B + self.C) / 3
        self.rad = np.linalg.norm(np.stack([self.A, self.B, self.C]) - self.mid, axis=2).max(0)
        self.cell = {}
        for i, c in enumerate(np.floor(self.mid / 0.05).astype(int).tolist()):
            self.cell.setdefault(tuple(c), []).append(i)
        self.big = np.nonzero(self.rad > 0.02)[0]

    def about(self, Q, r):
        """Which of Q are within about r of the skin's points."""
        V, o = self.a.P[np.unique(self.T)].astype(np.float32), []
        for i in range(0, len(Q), 500):
            q = Q[i:i + 500].astype(np.float32)
            o.append(((q ** 2).sum(1)[:, None] + (V ** 2).sum(1) - 2 * q @ V.T).min(1) < (r + self.rad.max() * 0.5) ** 2)
        return np.concatenate(o) if o else np.zeros(0, bool)

    def near(self, p, r):
        k, c0 = int(np.ceil((r + 0.02) / 0.05)), np.floor(p / 0.05).astype(int)
        c = np.array([i for x in range(-k, k + 1) for y in range(-k, k + 1) for z in range(-k, k + 1) for i in self.cell.get((c0[0] + x, c0[1] + y, c0[2] + z), ())], int)
        c = np.concatenate([c, self.big])
        c = c[np.linalg.norm(self.mid[c] - p, axis=1) < self.rad[c] + r]
        if not len(c):
            return None
        d, W = tri_near(p, self.A[c], self.B[c], self.C[c])
        i = int(np.argmin(d))
        t = self.T[c[i]]
        return (d[i], W[i] @ self.a.D[t], W[i] @ self.a.S[t], W[i] @ self.a.P[t]) if d[i] < r else None


# ---------------------------------------------------------------- 1. finer and thinner
def refine(a, wings, line, log, h, fan_h, room, room_t, thin=0.5):
    """Splits the wing's triangles until no edge is longer than h (fan_h on the hand's fan). New points lie in the
    middle of an edge, so the shape at rest, colours and light stay. Then takes `thin` of the gap between the sheet's two
    layers away, or one comes through the other in tight folds."""
    use = np.unique(np.concatenate([w["k"] for w in wings]))
    mine = np.isin(a.T, use).all(1)
    fan = a.S[:, sorted({i for w in wings for i in w["w"]})].sum(1)
    n0, mid, halves = len(a.P), {}, []
    P, F = [p for p in a.P], list(fan)

    def half(x, y):
        k = (min(x, y), max(x, y))
        if k not in mid:
            mid[k] = len(P)
            halves.append(k)
            P.append((P[x] + P[y]) / 2)
            F.append((F[x] + F[y]) / 2)
        return mid[k]

    out, todo = [], [tuple(t) for t in a.T[mine]]
    while todo:
        t = todo.pop()
        r = []
        for i in range(3):  # an edge is judged by its own ends alone, so both triangles at it split it the same way
            x, y = t[i], t[(i + 1) % 3]
            r.append(np.linalg.norm(P[x] - P[y]) / (h + (fan_h - h) * min(max((max(F[x], F[y]) - 0.3) / 0.4, 0), 1)))
        i = int(np.argmax(r))
        if r[i] <= 1:
            out.append(t)
            continue
        x, y, z = t[i], t[(i + 1) % 3], t[(i + 2) % 3]
        m = half(x, y)
        todo += [(x, m, z), (m, y, z)]
    before = int(mine.sum())
    if len(halves) > room or len(out) - before > room_t:
        return False
    if halves:
        grown = [list(x) for x in (a.N, a.UV, a.D, a.S, a.F)] + ([list(a.blink)] if a.blink is not None else []) + [list(d) for _, d in a.faces]
        for x, y in halves:
            for g in grown:
                g.append((g[x] + g[y]) / 2)
        new = [np.array(g[n0:]) for g in grown]
        N = np.array([n if np.linalg.norm(n) > 1e-3 else a.N[min(k)] if min(k) < n0 else [0, 0, 1.0] for n, k in zip(new[0], halves)])
        fc = new[5 + (a.blink is not None):]
        a.grow(np.array(P[n0:]), unit(N), new[1], new[2], new[3], new[4], new[5] if a.blink is not None else None, fc)
    a.T = np.concatenate([a.T[~mine], np.array(out)])
    a.wing[use] = True
    k = np.nonzero(a.wing)[0]
    key = weld(a.P[k])
    V = np.zeros((key.max() + 1, 3))
    V[key] = a.P[k]
    fw = np.zeros(len(V))
    np.maximum.at(fw, key, a.S[:, sorted({i for w in wings for i in w["w"]})].sum(1)[k])
    at = np.full(len(a.P), -1)
    at[k] = key
    T = at[a.T[np.isin(a.T, k).all(1)]]
    T = T[(T[:, 0] != T[:, 1]) & (T[:, 1] != T[:, 2]) & (T[:, 2] != T[:, 0])]
    to = V.copy()
    for s in (1, -1):
        t = T[(V[T][:, :, 0] * s > 0).all(1)]
        if len(t):
            q, ti = np.unique(t, return_inverse=True)
            to[q] = mids(V[q], ti.reshape(-1, 3))
    da = np.minimum(*(arm_way(V, line, s)[0] for s in (1, -1)))
    g = thin * st((da - 0.045) / 0.05) * (1 - st((fw - 0.2) / 0.5))
    d = (to - V) * g[:, None]
    a.P[k] = (V + d)[key]
    log(f"wing: {before} -> {len(out)} triangles, {n0} -> {len(a.P)} points in all; its two layers up to {np.linalg.norm(d, axis=1).max() * 1000:.0f} mm closer")
    return True


# ---------------------------------------------------------------- 2. the net
def seg_near(p, a, b):
    t = np.clip((p - a) @ (b - a) / ((b - a) @ (b - a)), 0, 1)
    q = a + t[:, None] * (b - a)
    return np.linalg.norm(p - q, axis=1), q, t


def arm_way(p, line, side):
    """Distance to the arm, the nearest place on it and how far along (0 shoulder, 1 elbow, 2 wrist)."""
    sh, el, wr = line["LR"[side < 0]]
    x, y = seg_near(p, sh, el), seg_near(p, el, wr)
    k = x[0] <= y[0]
    return np.where(k, x[0], y[0]), np.where(k[:, None], x[1], y[1]), np.where(k, x[2], 1 + y[2])


def finer(P, T, h):
    """Splits triangles until no edge is longer than h: (places, triangles, {point: share} per place)."""
    P, B, T, mid, out = [tuple(x) for x in P], [{i: 1.0} for i in range(len(P))], [tuple(t) for t in T], {}, []

    def m(x, y):
        k = (min(x, y), max(x, y))
        if k not in mid:
            mid[k] = len(P)
            P.append(tuple((np.array(P[x]) + P[y]) / 2))
            d = {}
            for z in (x, y):
                for i, w in B[z].items():
                    d[i] = d.get(i, 0) + w / 2
            B.append(d)
        return mid[k]

    while T:
        a, b, c = T.pop()
        l = [np.linalg.norm(np.subtract(P[x], P[y])) for x, y in ((a, b), (b, c), (c, a))]
        i = int(np.argmax(l))
        if l[i] <= h:
            out.append((a, b, c))
            continue
        a, b, c = ((a, b, c), (b, c, a), (c, a, b))[i]
        x = m(a, b)
        T += [(a, x, c), (x, b, c)]
    return np.array(P), np.array(out), B


def walk(adj, src, far=9.0):
    D, q = {}, [(0.0, s) for s in src]
    heapq.heapify(q)
    while q:
        d, i = heapq.heappop(q)
        if i in D or d > far:
            continue
        D[i] = d
        for j, l in adj[i]:
            if j not in D:
                heapq.heappush(q, (d + l, j))
    return D


def net(a, wg, side, line, body, SP, log):
    """The net of one wing: nodes, links, corners and folds, and which nodes each point of the skin hangs on."""
    k, wi, P, T, w = wg["k"], wg["wi"], wg["P"], wg["F"], wg["w"]
    L = "LR"[side < 0]
    G, F, B = finer(P, T, 0.03)
    n, nP, nb, nj = len(G), len(P), len(a.names), len(a.joints)
    a0, f0 = np.zeros((nP, nb)), np.zeros((nP, nj))
    a0[wi], f0[wi] = a.D[k], a.S[k]
    at, fan = np.zeros((n, nb)), np.zeros((n, nj))
    for i, d in enumerate(B):
        for j, x in d.items():
            at[i] += x * a0[j]
            fan[i] += x * f0[j]
    fs, N = fan[:, w].sum(1), np.zeros((n, 3))
    c = np.cross(G[F[:, 1]] - G[F[:, 0]], G[F[:, 2]] - G[F[:, 0]])
    for j in range(3):
        np.add.at(N, F[:, j], c)
    N, adj = unit(N), [[] for _ in range(n)]
    for x, y in {tuple(sorted(e)) for t in F.tolist() for e in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0]))}:
        l = float(np.linalg.norm(G[x] - G[y]))
        adj[x].append((y, l))
        adj[y].append((x, l))
    # through to the other side: nearly no way at all, so both layers hang on the same nodes and don't cut through each other
    cell, grid = {}, np.floor(G / 0.05).astype(int)
    for i, p in enumerate(grid.tolist()):
        cell.setdefault(tuple(p), []).append(i)
    for i, p in enumerate(grid.tolist()):
        c = np.array([j for x in (-1, 0, 1) for y in (-1, 0, 1) for z in (-1, 0, 1) for j in cell.get((p[0] + x, p[1] + y, p[2] + z), [])])
        l = np.linalg.norm(G[c] - G[i], axis=1)
        ok = (l < 0.048) & (N[c] @ N[i] < -0.3)
        if ok.any():
            j, d = int(c[ok][np.argmin(l[ok])]), CROSS * float(l[ok].min())
            adj[i].append((j, d))
            adj[j].append((i, d))
    da, _, ta = arm_way(G, line, side)
    used = np.zeros(n, bool)
    used[F.ravel()] = True

    # the rim: where the sheet lies on the body
    c = np.nonzero(used & (da > 0.07) & (fs < 0.3))[0]
    c = c[body.about(G[c], REACH + 0.03)] if len(c) else c
    rd, rp, rb, rs = np.full(n, 9.0), np.zeros((n, 3)), np.zeros((n, nb)), np.zeros((n, nj))
    for i in c:
        x = body.near(G[i], REACH + 0.01)
        if x is not None:
            rd[i], rb[i], rs[i], rp[i] = x
    rim = rd < REACH
    loose = used & ~rim & (da > 0.07) & (fs < 0.3)
    if rim.sum() < 12 or np.ptp(G[rim][:, 2]) < 0.12 or loose.sum() < 60:
        log(f"{L} wing: doesn't reach the back, so there is no skin to hang")
        return None
    mine, far, nodes, own, NB = used & (fs < 0.985), np.full(n, 9.0), [], np.full(n, -1), []
    top = [a.names.index(b) for b in (L + "_Clavicle", "Spine5", "Spine3") if b in a.names][:2]
    hold = (fs > FS) | ((da < 0.05) & (ta < 1.999)) | (at[:, top].sum(1) > 0.5)
    D = walk(adj, np.nonzero(used & ~hold)[0].tolist(), HOLD * SP)
    mine &= ~hold | np.array([i in D for i in range(n)])  # held ones only next to the free sheet, not all over the hand's fan
    onrim, RG = [], []

    def add(s, D, r):
        nodes.append(int(s))
        NB.append(D)
        onrim.append(r)
        for i, d in D.items():
            far[i] = min(far[i], d)

    # one row of nodes along the rim, from the shoulder blade down; its length by slices of 1 cm in height
    rk = np.nonzero(rim)[0]
    z = G[rk, 2]
    zs = np.arange(z.min(), z.max() + 0.01, 0.01)[::-1]
    mid = np.array([G[rk[abs(z - x) < 0.012]].mean(0) if (abs(z - x) < 0.012).any() else [np.nan] * 3 for x in zs])
    ok = np.isfinite(mid[:, 0])
    zs, mid = zs[ok], mid[ok]
    mid = np.stack([np.convolve(np.pad(mid[:, j], 3, "edge"), np.ones(7) / 7, "valid") for j in range(3)], 1)
    al = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(mid, axis=0), axis=1))])
    ra = np.interp(-z, -zs, al)
    for x in np.linspace(0.01, al[-1] - 0.002, int(np.ceil(al[-1] / RIM)) + 1):
        c = rk[abs(ra - x) < 0.012] if x < al[-1] - 0.01 else rk[z < z.min() + 0.006]
        c = c if len(c) else rk[[int(np.argmin(abs(ra - x)))]]
        RG.append(c)
        add(c[np.argmin(rd[c])], walk(adj, c.tolist(), 0.4), True)
    s = int(np.argmax(np.where(mine, far, -1)))
    while len(nodes) < 250:
        add(s, walk(adj, [s], 0.4), False)
        z = np.where(mine, far, -1)
        s = int(np.argmax(z))
        if z[s] < SP * (1.0 if fs[s] < FS + 0.05 else 1.35):
            break
    K = len(nodes)
    pos, BW, FW = np.zeros((K, 3)), np.zeros((K, nb)), np.zeros((K, nj))
    for q in range(K):
        if onrim[q]:
            pos[q], BW[q], FW[q] = rp[RG[q]].mean(0), rb[RG[q]].mean(0), rs[RG[q]].mean(0)
            continue
        c = np.array([i for i, d in NB[q].items() if d < 0.032])
        e = np.exp(-np.array([NB[q][i] for i in c]) ** 2 / 0.018 ** 2)
        e /= e.sum()
        pos[q], BW[q], FW[q] = e @ G[c], e @ at[c], e @ fan[c]
    onrim = np.array(onrim)
    pin, best = hold[nodes] | onrim, np.full(n, 9.0)
    for q in range(K):
        c = np.array([i for i, d in NB[q].items() if d < SP * 2.5])
        d = np.linalg.norm(G[c] - pos[q], axis=1)
        z = d < best[c]
        best[c[z]], own[c[z]] = d[z], q
    # corners of the net: where the areas of three nodes meet. Where four do, one of the two ways to cut the square
    count = {}
    for t in F:
        o = tuple(sorted(own[t].tolist()))
        if len(set(o)) == 3 and o[0] >= 0:
            count[o] = count.get(o, 0) + 1
    sides, E = lambda t: ((t[0], t[1]), (t[1], t[2]), (t[0], t[2])), {}
    for t in sorted(count, key=lambda t: -count[t]):
        if all(len(E.get(x, [])) < 2 for x in sides(t)) and (count[t] > 1 or min(len(E.get(x, [])) for x in sides(t)) == 0):
            for x in sides(t):
                E.setdefault(x, []).append(t)
    for _ in range(K):  # nodes left over (the tips) get a triangle on the nearest border
        inn = {i for x in E for i in x}
        lone = [i for i in range(K) if i not in inn and not pin[i]]
        if not lone:
            break
        z = min(((np.linalg.norm(pos[i] - pos[x[0]]) + np.linalg.norm(pos[i] - pos[x[1]]), i, x) for i in lone for x in E if len(E[x]) == 1), key=lambda z: z[0], default=None)
        if z is None:
            return None
        t = tuple(sorted((z[1], *z[2])))
        for x in sides(t):
            E.setdefault(x, []).append(t)
    tri = sorted({t for x in E.values() for t in x})
    E = {}
    for i, t in enumerate(tri):
        for e in sides(t):
            E.setdefault(e, []).append(i)
    way = [None] * len(tri)  # both triangles of an edge the same way round
    for r in range(len(tri)):
        if way[r] is not None:
            continue
        way[r], todo = tri[r], [r]
        while todo:
            t = way[todo.pop()]
            for x, y in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0])):
                for j in E[tuple(sorted((x, y)))]:
                    if way[j] is None:
                        way[j] = (y, x, next(q for q in tri[j] if q not in (x, y)))
                        todo.append(j)
    ln = lambda x, y: float(np.linalg.norm(pos[x] - pos[y]))
    links = [(x, y, ln(x, y), 1.0, SQ) for x, y in E if not (pin[x] and pin[y]) and ln(x, y) > 2e-3]
    # A tug makes a very short link many times as long, and past four times the mod starts the whole skin anew, which shows.
    # The longer links around it hold the place as well, so it goes if both ends keep two others.
    deg = np.bincount([i for q in links for i in q[:2]], minlength=K)
    for q in sorted(links, key=lambda q: q[2]):
        if q[2] >= SHORT:
            break
        if all(pin[i] or deg[i] > 2 for i in q[:2]):
            links.remove(q)
            deg[list(q[:2])] -= 1
    hinges = []
    for (x, y), ts in E.items():
        for i in range(len(ts)):
            for j in range(i):
                c, d = (next(q for q in tri[t] if q not in (x, y)) for t in (ts[i], ts[j]))
                if c == d or all(pin[z] for z in (x, y, c, d)) or ln(x, y) < 2e-3:
                    continue
                # unfolded flat: x at 0, y on the first axis, c above, d below; then the numbers with sum f = 0 and sum f * place = 0
                l = ln(x, y)

                def flat(q, sg):
                    u = (ln(x, q) ** 2 + l * l - ln(y, q) ** 2) / 2 / l
                    return np.array([1, u, sg * np.sqrt(max(ln(x, q) ** 2 - u * u, 1e-8))])

                f = np.linalg.svd(np.array([[1, 0, 0], [1, l, 0], flat(c, 1), flat(d, -1)]).T)[2][3]
                hinges.append((x, y, c, d, *f, BEND))
    near = da[nodes] < 0.085  # nodes at the arm: no contact with it
    for x, y in E:
        if pin[x] and da[nodes[x]] < 0.05:
            near[y] = True
        if pin[y] and da[nodes[y]] < 0.05:
            near[x] = True
    # points: up to four nodes, by the way along the sheet. Both layers use the place half-way between them
    middle = mids(P, T)
    dr = np.array([np.linalg.norm(G[rim] - p, axis=1).min() for p in P])
    hang, pts = [[] for _ in range(nP)], []
    for q in range(K):
        c = G[RG[q]].mean(0) if onrim[q] else pos[q]
        for i, d in NB[q].items():
            if i < nP and d < SP * 3.2:
                hang[i].append((float(np.linalg.norm(middle[i] - c)), q))
    for v, b in zip(k, wi):
        if not used[b] or fs[b] > 0.985 or not hang[b]:
            continue
        c = sorted(hang[b])
        r = max(c[4][0], c[3][0] * 1.001) if len(c) > 4 else max(SP * 2.6, c[-1][0] * 1.05)
        c = c[:4]
        q = [y for _, y in c]
        x = np.maximum(1 - np.array([d for d, _ in c]) / r, 0) ** POWER + 1e-6
        e = np.clip(dr[b] / 0.035, 0, 1)
        x = np.where(onrim[q], x, x * (e * e * (3 - 2 * e) + 1e-6))  # what lies on the body goes with it alone
        x /= x.sum()
        s = float(st(float(x @ (~pin[q] | onrim[q])) / 0.45))
        if s > 0.004:
            pts.append([int(v), q, x, s])
    log(f"{L} wing: {K} nodes, {int(pin.sum())} held ({int(onrim.sum())} on the body), {len(tri)} corners, {len(pts)} points hang on them")
    return dict(pos=pos, BW=BW, FW=FW, pin=pin, tri=way, links=links, hinges=hinges, near=near, pts=pts)


def build(a, line, room, room_t, log, room_b=1 << 30):
    """a.cloth for every wing that has such a skin. line: {"L": (shoulder, elbow, wrist) of the avatar's own arm, "R": …};
    room, room_t: how many more points and triangles the model may have; room_b: points over all blocks of the body part."""
    wings = {}
    for side in (1, -1):
        w = sheet(a, side)
        if w is None:
            continue
        if w["fused"]:
            log(f"{'LR'[side < 0]} wing: one piece with the body, so its skin stays as it is")
            continue
        wings[side] = w
    if not wings:
        return False
    keep = {k: (v.copy() if isinstance(v, np.ndarray) else v) for k, v in vars(a).items()}
    h = 0.05
    while True:  # finer, but not beyond the room there is
        fits = refine(a, list(wings.values()), line, log, h, h * 2.4, room, room_t)
        if fits:
            off = a.D[:, [i for i, n in enumerate(a.names) if n not in rig.LEG_JOINTS]].sum(1) > rig.SPINE_SHARE
            if rig.blocks(a.P, a.T[off[a.T].any(1)])[1] > room_b:
                vars(a).update({k: (v.copy() if isinstance(v, np.ndarray) else v) for k, v in keep.items()})
                fits = False
        if fits or h > 0.12:
            break
        h *= 1.12
    if not fits:
        log("wing: no room for a finer skin, so it stays as it is")
        return False
    wings = {s: sheet(a, s) for s in wings}
    body, sp = Body(a, list(wings.values())), 0.058
    if len(body.T) < 50:
        vars(a).update(keep)
        return False
    while True:
        nets = [n for n in (net(a, w, s, line, body, sp, log) for s, w in wings.items()) if n]
        if sum(len(n["pos"]) for n in nets) <= 250:
            break
        sp *= 1.2
    if not nets:
        vars(a).update(keep)
        return False
    c = dict(pos=[], BW=[], FW=[], pin=[], near=[], tri=[], links=[], hinges=[], pts=[])
    off = 0
    for n in nets:
        for k in ("pos", "BW", "FW", "pin", "near"):
            c[k].append(n[k])
        c["tri"] += [tuple(i + off for i in t) for t in n["tri"]]
        c["links"] += [(x + off, y + off, *r) for x, y, *r in n["links"]]
        c["hinges"] += [(*(i + off for i in h[:4]), *h[4:]) for h in n["hinges"]]
        c["pts"] += [[v, [i + off for i in q], x, s] for v, q, x, s in n["pts"]]
        off += len(n["pos"])
    for k in ("pos", "BW", "FW", "pin", "near"):
        c[k] = np.concatenate(c[k])
    c["deep"] = np.full(len(a.P), -9.0)
    a.cloth = c
    return True


# ---------------------------------------------------------------- 3. its hidden end inside the arm
def cut(a, at, log):
    """A wing's edge often runs on inside the arm and comes out in the bend of the elbow. There it ends DEEP under the
    skin. Towards the wrist it stays whole: a turning hand would pull a cut edge out of the skin."""
    gone, moved = np.zeros(len(a.T), bool), {}
    key = weld(a.P)
    for s in "LR":
        sh, el, wr = (np.array(at[f"{s}_{n}"], float) for n in ("UpperArm", "Forearm", "Hand"))
        arm = ~a.wing & (a.S.sum(1) < 0.05) & (a.share(*(f"{s}_{n}" for n in ("Clavicle", "UpperArm", "Forearm", "Hand"))) > 0.5)
        T = a.T[arm[a.T].all(1)]
        side = np.sign(sh[0])
        w = np.nonzero(a.wing & (a.P[:, 0] * side > 0) & (np.minimum(seg_near(a.P, sh + (sh - el) * 0.15, el)[0], seg_near(a.P, el, wr + (wr - el) * 0.02)[0]) < 0.075))[0]
        if len(T) < 40 or not len(w):
            continue
        A, B, C = (a.P[T[:, i]] for i in range(3))
        fn = unit(np.cross(B - A, C - A))
        mix = ((1 / 3, 1 / 3, 1 / 3), (1, 0, 0), (0, 1, 0), (0, 0, 1), (0.5, 0.5, 0), (0, 0.5, 0.5), (0.5, 0, 0.5))
        S, N = np.concatenate([x * A + y * B + z * C for x, y, z in mix]), np.concatenate([fn] * len(mix))
        dep = np.full(len(a.P), -9.0)
        for i in range(0, len(w), 200):  # inside when the nearest skin faces away
            q = w[i:i + 200]
            d = a.P[q][:, None] - S[None]
            l = (d ** 2).sum(2)
            j = l.argmin(1)
            v = -(d[np.arange(len(q)), j] * N[j]).sum(1)
            dep[q] = np.where(v > 0, 1, -1) * np.sqrt(l[np.arange(len(q)), j])
        a.cloth["deep"] = np.maximum(a.cloth["deep"], np.where(dep > -0.02, dep, -9.0))
        dep = np.where((a.P - el) @ (wr - el) / ((wr - el) @ (wr - el)) > UPTO, np.minimum(dep, DEEP * 0.999), dep)
        wt = np.nonzero(a.wing[a.T].all(1))[0]
        out = (dep[a.T[wt]] > DEEP).all(1)
        gone[wt[out]] = True
        pull = {}
        for t in a.T[wt[~out]]:
            for x in t:
                if dep[x] > DEEP:
                    y = min((z for z in t if dep[z] <= DEEP), key=lambda z: dep[z])
                    f = (DEEP - dep[y]) / (dep[x] - dep[y])
                    pull.setdefault(int(key[x]), []).append((int(x), a.P[y] + f * (a.P[x] - a.P[y]), a.UV[y] + f * (a.UV[x] - a.UV[y])))
        for l in pull.values():
            p = np.mean([c[1] for c in l], 0)
            for x in {c[0] for c in l}:
                moved[x] = (p, np.mean([c[2] for c in l if c[0] == x], 0))
        log(f"{s} wing in the arm: {int((dep > 0).sum())} points inside, deepest {max(dep.max(), 0) * 100:.1f} cm; {int(out.sum())} triangles left out")
    for x, (p, uv) in moved.items():
        a.P[x], a.UV[x] = p, uv
    a.T = a.T[~gone]
    d = a.cloth["deep"]
    for p in a.cloth["pts"]:  # inside the arm it goes with the arm, not with the cloth
        if d[p[0]] > -0.02:
            p[3] *= float(1 - st((d[p[0]] + 0.015) / 0.015))
