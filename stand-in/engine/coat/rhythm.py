"""Dense coat, step 5: strands and tufts that move at their own time.
py rhythm.py <finished coat folder> <jason|lucia>      changed in place
Until here one bone moves all hair tips of a whole body part: the fur pulses. Now three bones per patch swing a third of a beat apart, and
every hair hangs on two of them so that it gets a beat of its own: waves along the fur, tufts of about a centimetre out of step, and single strands."""
import sys, re, json, struct, hashlib, numpy as np
from pathlib import Path
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
from geoms import geoms
from widen import widen
import person
WAVE, TUFT, STRAND = .055, .30, .13   # metres from crest to crest; how far tufts and strands are off it, in beats
HZ = (3., 2.55, 3.5)                  # how fast each of the three swings back by itself
SHA = lambda b: hashlib.sha256(b).hexdigest()


def rnd(c, seed):
    """-1 to 1 from whole numbers, the same for every file of the coat."""
    x = (c[:, 0] * 73856093 ^ c[:, 1] * 19349663 ^ c[:, 2] * 83492791 ^ seed * 2654435761) & 0xffffffff
    for m in (0x45d9f3b, 0x119de1f3): x = ((x >> 16 ^ x) * m) & 0xffffffff
    return (x >> 16 ^ x) / 2147483648. - 1


def tufts(p, size, seed):
    """Smooth noise, -1 to 1, with a grain of `size`."""
    q = p / size; c = np.floor(q).astype(np.int64); f = q - c; f = f * f * (3 - 2 * f); o = 0
    for k in range(8):
        d = np.array([k & 1, k >> 1 & 1, k >> 2]); o = o + np.prod(np.where(d, f, 1 - f), 1) * rnd(c + d, seed)
    return o


def beat(p, lay):
    """p: hair tips as the game has them. When each one's turn is, 0 to 1."""
    return (p @ lay / WAVE + TUFT * (tufts(p, .013, 1) + .5 * tufts(p, .006, 2)) * 1.5 + STRAND * rnd(np.rint(p * 1000).astype(np.int64), 3)) % 1


def bones_for(rows, who, sif):
    """Two more bones for each patch. One whose axes line up with the body bone's copies its uneven size (Lucia's thighs)."""
    P = person.PEOPLE[who]; use = {int(x) for x in re.findall(r"^(?:extra \d+|shift|tip) (\d+)", sif, re.M)} | set(P["skin"].values())
    pool = [b for b in dict.fromkeys(P["free"] + person.leaves(who)) if b not in use and b in person.bones(who)]
    role = {i: P["skin"][n] for i, n in enumerate(person.table(who)["roles"])}; line = {int(k): v for k, v in json.loads((H / "aligned.json").read_text())[who].items()}
    thigh = {P["skin"]["L_Thigh"], P["skin"]["R_Thigh"]}
    on = {k: (role.get(r["anchor"]) if not r["extra"] else None) for k, r in enumerate(rows)}
    want = [(k, j) for j in range(2) for k in sorted(on, key=lambda k: on[k] not in thigh) if on[k] is not None]; has = {}

    def find(w, seen):   # a lined-up bone for as many as possible; the thighs come first and keep theirs
        for b in line.get(on[w[0]], []):
            if b in pool and b not in seen:
                seen.add(b)
                if b not in has or find(has[b], seen): has[b] = w; return True
        return False
    for w in want: find(w, set())
    left = [b for b in pool if b not in has]; got = {k: [b for b, w in has.items() if w[0] == k] for k in on}
    for k in on:
        while len(got[k]) < 2: got[k].append(left.pop(0))
    return got, on, line


def main(folder, who):
    C = Path(folder); J = next(C.glob("additem-*")); sif = (C / "coat.sif").read_text(); ix = person.bones(who); rows = []
    for l in re.findall(r"^tip .*$", sif, re.M):
        v = l.split(); assert len(v) == 17, "this coat has its rhythms already"; rows.append(dict(bone=int(v[1]), anchor=int(v[2]), extra=int(v[3]), lay=np.array([float(x) for x in v[7:10]]), text=v))
    got, on, line = bones_for(rows, who, sif); own = [[r["bone"]] + got[k] for k, r in enumerate(rows)]; flat = [b for t in own for b in t]; assert len(set(flat)) == len(flat)
    print("patches", len(rows), "-> bones for tips", len(flat), "| lined up with a body bone", sum(b in line.get(on[k], []) for k in on for b in own[k]), "of", 3 * sum(v is not None for v in on.values()))
    man, add = (J / "manifest.txt").read_text(), (J / "additem.txt").read_text()
    for f in sorted(J.glob("*.zdd")):
        G, R, b = geoms(str(f)); was, size = SHA(b), len(b); b0 = b; pal = [int(x) for x in G[0]["pal"]]; more = [ix[x] for x in flat if ix[x] not in pal]
        b, at_ = widen(f, more); G, R, _ = geoms(str(f)); pal = [int(x) for x in G[0]["pal"]]; col = np.array([[pal.index(ix[x]) for x in t] for t in own]); b = bytearray(b); g0 = 16 + len(b) - 16 - len(R.gfx); n = one = 0; size_of = []
        for g in G:
            W, N = g["W"].astype(int).copy(), g["J"].astype(int).copy(); m = W.shape[1]; W0 = W.copy()
            for k in range(len(rows)):
                hit = (N == col[k, 0]) & (W > 0); i = np.flatnonzero(hit.any(1))
                if not len(i): continue
                assert (hit[i].sum(1) == 1).all(); s = hit[i].argmax(1); w = W[i, s]; h = beat(g["pos"][i], rows[k]["lay"]) * 3; a = h.astype(int) % 3; fr = h - np.floor(h); fr = fr * fr * (3 - 2 * fr)   # most hairs keep near one of the three, so their own beat stays strong
                y = np.rint(w * fr).astype(int); free = (W[i] == 0).argmax(1); room = (W[i] == 0).any(1); near = ~room | (y == 0) | (y == w); far = near & (fr > .5)
                N[i, s] = np.where(far, col[k][(a + 1) % 3], col[k][a]); q = np.flatnonzero(~near); W[i[q], s[q]] = w[q] - y[q]; W[i[q], free[q]] = y[q]; N[i[q], free[q]] = col[k][(a[q] + 1) % 3]; n += len(i); one += int((~room).sum())
                size_of.append(np.abs(np.where(near, 1, 1 - fr + fr * np.exp(2j * np.pi / 3))))
            o = np.argsort(-W, 1, kind="stable"); W = np.take_along_axis(W, o, 1); N = np.take_along_axis(N, o, 1); N[W == 0] = 0; assert (W.sum(1) == W0.sum(1)).all() and W.max() < 256
            for part, (sw, sj) in enumerate(((6, 8), (7, 9))[:m // 4]):
                for sec, v in ((sw, W), (sj, N)): a = g0 + g["vb"] + g["sec"][sec][0]; b[a:a + 4 * g["nv"]] = v[:, 4 * part:4 * part + 4].astype("u1").tobytes()
            g["new"] = W, N
        b = bytes(b); f.write_bytes(b); G2 = geoms(str(f))[0]; tri = {c: k for k in range(len(rows)) for c in col[k]}
        back = np.arange(len(pal))
        for k in range(len(rows)): back[col[k]] = col[k, 0]
        for g, h, o in zip(G, G2, geoms_of(b0)):   # read back: with the three taken as one again it must be the coat from before
            old = np.array([pal.index(int(x)) for x in o["pal"]]); A, B = np.zeros((2, h["nv"], len(pal)), np.int32); r = np.arange(h["nv"])
            for a in range(h["W"].shape[1]): np.add.at(A, (r, back[h["J"][:, a]]), h["W"][:, a].astype(int)); np.add.at(B, (r, old[o["J"][:, a]]), o["W"][:, a].astype(int))
            assert np.array_equal(A, B) and np.array_equal(h["pos"], o["pos"])
        e = json.loads(man); e[f.stem].update(sha256=SHA(b), bytes=len(b), header=b[:16].hex(), joaat_at=at_); man = json.dumps(e, indent=2) + "\n"
        assert add.count("file %s %d" % (f.name, size)) == 1; add = add.replace("file %s %d" % (f.name, size), "file %s %d" % (f.name, len(b)))
        sif = re.sub(r"^file %s .*$" % re.escape(f.name), "file %s %d %s %d" % (f.name, len(b), SHA(b), at_), sif, flags=re.M); print("%-8s bones %d, hair tips with a beat of their own %d, no room for two: %d | swing left after mixing: middle %.2f, least %.2f" % (f.stem[-4:], len(pal), n, one, np.median(np.concatenate(size_of)), np.concatenate(size_of).min()))
    for name, t in (("manifest.txt", man), ("additem.txt", add)):
        (J / name).write_text(t, newline=""); d = (J / name).read_bytes(); sif = re.sub(r"^file %s .*$" % re.escape(name), "file %s %d %s -1" % (name, len(d), SHA(d)), sif, flags=re.M)
    it = iter(range(len(rows)))
    def three(m):
        k = next(it); v = rows[k]["text"]; return "\n".join(" ".join(["tip", str(own[k][j])] + v[2:16] + ["%.3g" % (float(v[16]) * HZ[j] / 3), "%.5f" % (j / 3)]) for j in range(3))
    sif = re.sub(r"^tip .*$", three, sif, flags=re.M); (C / "coat.sif").write_text(sif, newline=""); print("DONE", C)


def geoms_of(b):
    import tempfile, os
    h, n = tempfile.mkstemp(suffix=".zdd"); os.write(h, b); os.close(h)
    try: return geoms(n)[0]
    finally: os.unlink(n)


if __name__ == "__main__": main(*sys.argv[1:3])
