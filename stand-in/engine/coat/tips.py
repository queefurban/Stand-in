"""Fur that moves: patches of hair tips, each on a bone of its own that goes with the skin plus a small push (wind, swing, wet). The roots stay on the skin.
The drawing module (core/coat_tips.hpp) works the push out; how far it may go is measured here, patch by patch, so that hairs don't sink into the skin."""
import numpy as np
unit = lambda v: v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)
WET = lambda now: np.clip(.6 * now, np.radians(9.), np.radians(19.))   # how flat soaked fur lies, from how it lies dry


def groups(X, w, k, rng, rounds=12):
    """k-means; X hairs x numbers."""
    c = [X[rng.integers(len(X))]]
    for _ in range(k - 1):
        d = np.min([((X - q) ** 2).sum(1) for q in c], 0); c.append(X[np.searchsorted(np.cumsum(d), rng.random() * d.sum()).clip(0, len(X) - 1)])
    c = np.array(c)
    for _ in range(rounds):
        a = ((X[:, None] - c[None]) ** 2).sum(2).argmin(1); c = np.array([X[a == q].mean(0) if (a == q).any() else c[q] for q in range(k)])
    return c


def room(tip, n, L, w):
    """tip: root to tip, n: normals, w: how much of the push arrives. Returns lay (3), wet push (3), how far with the lay, against it, across."""
    h = (tip * n).sum(1); sunk = lambda d: float((h + w * (n @ d) < .12 * h).mean())
    flat = tip - n * h[:, None]; e, V = np.linalg.eigh(n.T @ n); v = V[:, 0]; v = v if (tip @ v).mean() > 0 else -v

    def far(d, cap):
        r = .001
        for x in np.arange(.0015, cap, .0005):
            if sunk(d * x) < .03 and np.percentile(np.linalg.norm(tip + w[:, None] * d * x, axis=1) / L, 90) < 1.35: r = float(x)
            else: break
        return r
    cap = 1.6 * float(np.median(L)); side = min(min(far(q * x, .5 * cap) for q in (1, -1) for x in (V[:, 1], V[:, 2])), .0045); side = max(side, .0015)
    f = WET(np.arcsin((h / L).clip(0, 1))); goal = unit(flat) * (np.cos(f) * L)[:, None] + n * (np.sin(f) * L)[:, None] - tip; g = goal.mean(0); s = 0.
    for x in np.arange(.05, 1.3, .05):
        if sunk(g * x) < .04: s = float(x)
        else: break
    return v, g * s, min(far(v, cap), .0145), min(far(-v, cap), .0145) * .8, side


def choose(full, bones_, C, n, count, log=print):
    """full: hairs x bones without the breathing and face ones. Returns (hairs x patches: share of the tip taken from the patch's anchor, rows)."""
    N = len(full); rng = np.random.default_rng(3); anchor = full.argmax(1); mass = np.bincount(anchor, minlength=full.shape[1]); order = [a for a in np.argsort(-mass) if mass[a] > .006 * N][:count]
    if not order or count < 1: return np.zeros((N, 0), np.float32), [], np.zeros(N, int)
    k = {a: 1 for a in order}
    for _ in range(count - len(order)): a = max(order, key=lambda a: mass[a] ** .75 / k[a] if mass[a] / k[a] > 400 else 0); k[a] += 1
    tip = C[:, 2] - C[:, :2].mean(1); L = np.linalg.norm(tip, axis=1); out, rows = np.zeros((N, sum(k.values())), np.float32), []
    for a in order:
        i = np.flatnonzero(anchor == a); X = np.concatenate([C[i, 2] / .11, n[i] * 1.0], 1); s = rng.choice(len(i), min(len(i), 6000), replace=False); c = groups(X[s], None, k[a], rng)
        d = ((X[:, None] - c[None]) ** 2).sum(2); share = np.exp(-(d - d.min(1, keepdims=True)) / .35)
        if k[a] > 2: share[share < np.sort(share, 1)[:, -2:-1]] = 0   # at most two patches each, or the file runs out of places
        share /= share.sum(1, keepdims=True)
        for q in range(k[a]):
            m = share[:, q] > .5
            if m.sum() < 20: m = share[:, q] >= np.sort(share[:, q])[-min(20, len(i))]
            j = i[m]; w = full[j, a] * share[m, q]; col = len(rows); out[i, col] = share[:, q]; lay, wet, fwd, back, side = room(tip[j], n[j], L[j], full[j, a])
            rows.append(dict(on=int(bones_[a]), mid=C[j, 2].mean(0), lay=lay, wet=wet, fwd=fwd, back=back, side=side, hairs=int(m.sum())))
    f = lambda key: tuple(np.percentile([r[key] * 1000 for r in rows], (0, 50, 100)))
    log("fur that moves: %d patches on %d bones, %.1f %% of the hairs | with the lay %.1f/%.1f/%.1f mm, against %.1f/%.1f/%.1f, across %.1f/%.1f/%.1f" % (len(rows), len(order), 100 * (out.sum(1) > 0).mean(), *f("fwd"), *f("back"), *f("side")))
    H = (tip * n).sum(1); P = tip + np.einsum("ip,pc->ic", out, np.array([r["wet"] for r in rows])) * full[np.arange(N), anchor][:, None]
    log("  soaked: height above the skin %.1f mm instead of %.1f in the middle case, tips under the skin %.1f %%" % (np.median((P * n).sum(1)) * 1000, np.median(H) * 1000, 100 * ((P * n).sum(1) < 0).mean()))
    return out, rows, anchor
