"""Breathing and face: the avatar mod moves the skin itself there, so some extra bones of the coat repeat it. This picks which bone repeats what."""
import numpy as np
FACE = "BlinkL BlinkR WideL WideR SquintL SquintR BrowDownL BrowDownR BrowInUpL BrowInUpR BrowOutUpL BrowOutUpR SmileL SmileR FrownL FrownR StretchL StretchR Pucker Funnel UpperUpL UpperUpR LowerDownL LowerDownR CheekL CheekR SneerL SneerR Closed Press MouthL MouthR VisOpen VisSpread VisRound Breath".split()


def pg(X, T, U, mask, cap, it):
    H = T @ T.T; L = np.linalg.eigvalsh(H)[-1] + 1e-12; XT = X @ T.T
    for _ in range(it):
        U = np.maximum(U - (U @ H - XT) / L, 0) * mask; U *= np.minimum(1, cap / np.maximum(U.sum(1), 1e-9))[:, None]
    return U


def fit(X, K, cap, sp, rounds=45):
    """X (hairs x numbers) as K moves with a share each: X = U T, U >= 0, at most `sp` moves a hair and `cap` in all."""
    everything, room = X, cap; rng = np.random.default_rng(0)
    if len(X) > 9000: k = rng.choice(len(X), 9000, replace=False); X, cap = X[k], cap[k]
    l = np.linalg.norm(X, axis=1); N = X / np.maximum(l, 1e-9)[:, None]; C = [N[np.argmax(l)]]
    for _ in range(K - 1): C.append(N[np.argmax(l * (1 - np.max(N @ np.array(C).T, 1)).clip(0))])
    T = np.array(C) * np.percentile(l, 99) * 4; U = np.full((len(X), K), .05); full = np.ones_like(U)
    def few(U):
        o = np.argsort(-U, 1)[:, :sp]; m = np.zeros_like(U); np.put_along_axis(m, o, 1, 1); return m
    def scale(T, U):   # shares big enough for the file's 1/255 steps, moves within what the reader takes
        s = np.maximum(np.percentile(U, 99.8, axis=0).clip(1e-4) / .30, 1e-9); s = np.minimum(s, .22 / np.maximum(np.abs(T).max(1), 1e-9)); return T * s[:, None], U / s
    for q in range(rounds):
        U = pg(X, T, U + 1e-4, full, cap, 40)
        if q > 8: m = few(U); U = pg(X, T, U * m, m, cap, 40)
        T = np.linalg.lstsq(U.T @ U + 1e-9 * np.eye(K), U.T @ X, rcond=None)[0]; T, U = scale(T, U)
    U = pg(everything, T, np.full((len(everything), K), .05), np.ones((len(everything), K)), room, 300); m = few(U)
    return T, pg(everything, T, U * m, m, room, 300)


def share(full, used, O, channels, room, log=print):
    """full: hairs x bones (changed in place: the new bones take their share from the bone they go with). Returns (new columns, [(anchor bone, moves 36x3)])."""
    add, rows = np.zeros((len(full), 0)), []; size = np.linalg.norm(O, axis=2)
    if not len(channels) or room < 3: return add, rows
    bi = channels.index("Breath") if "Breath" in channels else -1; fc = [k for k in range(len(channels)) if k != bi]
    def groups(m, w, most, least):
        dom = np.where(m, full.argmax(1), -1); mass = np.array([w[dom == k].sum() for k in range(full.shape[1])]); o = [k for k in np.argsort(-mass)[:most] if mass[k] > least * mass.sum() and mass[k] > 0]
        if not o: return []
        side = full[:, o]; return [(k, m & (side.argmax(1) == q) & (side.max(1) > .02), mass[k]) for q, k in enumerate(o)]
    def put(k, mask, K, chans, sp):
        nonlocal add
        if mask.sum() < 20 or K < 1: return
        X = O[mask][:, chans].reshape(mask.sum(), -1); K = min(K, int(mask.sum()) // 5, 3 * len(chans) + 1); T, U = fit(X, K, full[mask, k] * .98, sp)
        W = np.zeros((len(full), K)); W[mask] = U; add = np.concatenate([add, W], 1); full[mask, k] -= U.sum(1); S = np.zeros((K, 36, 3)); S[:, [FACE.index(channels[c]) for c in chans]] = T.reshape(K, len(chans), 3); rows.extend((used[k], s) for s in S)
        r = np.linalg.norm((U @ T - X).reshape(len(X), -1, 3), axis=2).max(1) * 1000; log("  on bone %d: %d hairs, %d bones for %s, off at full share: median %.2f, 99 %% %.2f, most %.2f mm" % (used[k], mask.sum(), K, "breathing" if chans == [bi] else "the face", *np.percentile(r, (50, 99, 100))))
    if bi >= 0:
        m = size[:, bi] > 3e-4; g = groups(m, size[:, bi], 4, .03); n = min(3, max(1, room // 2 // max(len(g), 1)))
        for k, q, _ in g: put(k, q, n, [bi], 3)
    left = room - len(rows)
    if fc and left > 0:
        m = size[:, fc].max(1) > 3e-4; g = groups(m, size[:, fc].max(1), 4, .02)
        if g:
            p = np.sqrt([x[2] for x in g]); n = np.maximum(1, np.floor(left * p / p.sum())).astype(int); n[0] += left - n.sum()
            for (k, q, _), c in zip(g, n): put(k, q, min(int(c), 24), fc, 4)
    return add, rows
