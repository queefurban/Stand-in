"""Dense coat, step 2: from the hairs of grow.py to the three finished coat files. Works for any avatar; writes only in the work folder.
py coat.py <work folder> <hairs.npz> <folder with the game files> <jason|lucia>"""
import sys, json, hashlib, shutil, subprocess, os, struct, time, zlib, ctypes, copy
import numpy as np
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
from merge import merge
from person import PEOPLE
SHA = lambda b: hashlib.sha256(b).hexdigest()
FRAG, COLS, ROWS = 18500, 86, 82
KEEP = (157787 / 296000, 70128 / 157787, 28051 / 70128)   # hairs left at each distance, as in the coat it is modelled on


def tiles(rgb, lit):
    """At most COLS*ROWS colours; like ones lie next to each other. A glowing hair never shares one with a dark hair."""
    step = 1
    while True:
        cell = rgb.astype(int) // step
        k = (lit.astype(int) << 24) | (cell[:, 0] << 16) | (cell[:, 1] << 8) | cell[:, 2]
        u, inv, n = np.unique(k, return_inverse=True, return_counts=True)
        if len(u) <= COLS * ROWS: break
        step += 1
    col = np.stack([np.bincount(inv, rgb[:, c].astype(float)) / n for c in range(3)], 1).round().astype(np.uint8)
    m = np.zeros(len(col), int)
    for bit in range(8):
        for c in range(3): m |= ((col[:, c].astype(int) >> bit) & 1) << (3 * bit + c)
    o = np.argsort(m, kind="stable"); r = np.empty(len(o), int); r[o] = np.arange(len(o))
    return col[o], r[inv], step


BODY = [((0, .01, .06), (0, .07, .42)), ((0, .07, .42), (0, 0, .78))] + [((x * a[0], *a[1:]), (x * b[0], *b[1:])) for x in (1, -1) for a, b in
        (((.02, .02, .46), (.19, .04, .45)), ((.19, .04, .45), (.41, .01, .26)), ((.41, .01, .26), (.60, -.18, .06)), ((.09, 0, -.04), (.13, .01, -.48)), ((.13, .01, -.48), (.16, .06, -.90)), ((.16, .06, -.90), (.17, -.12, -1.0)))]


def far_off(p):
    """Hairs a good way off the game's own body (tail, long ears). The compiler refuses a block that is mostly made of them."""
    d = np.full(len(p), 9.0)
    for a, b in BODY:
        a, b = np.array(a), np.array(b); t = np.clip((p - a) @ (b - a) / ((b - a) @ (b - a)), 0, 1)
        d = np.minimum(d, np.linalg.norm(p - a - t[:, None] * (b - a), axis=1))
    return d > .24


def blocks(a, far):
    """Full blocks; the far-off hairs are shared out evenly over all of them."""
    A, B = a[~far[a]], a[far[a]]; n = len(a); k = -(-n // FRAG); size = [min(FRAG, n - i * FRAG) for i in range(k)]
    cut = np.round(np.cumsum([0] + size).astype(float) * len(B) / n).astype(int); fb = np.diff(cut); fa = np.cumsum([0] + [s - f for s, f in zip(size, fb)])
    r = [np.concatenate([A[fa[i]:fa[i + 1]], B[cut[i]:cut[i + 1]]]) for i in range(k)]; assert [len(x) for x in r] == size and len(np.unique(np.concatenate(r))) == n, 'hairs lost'   # Blender's numpy counts in 32 bits
    return r


def short(p):
    """The old 8.3 name: the coat writer doesn't take spaces or long paths."""
    b = ctypes.create_unicode_buffer(32768); n = ctypes.windll.kernel32.GetShortPathNameW(str(p), b, len(b)); assert n and n < len(b) and os.path.samefile(b.value, p); return Path(b.value)


def png(a):
    c = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d)); h, w = a.shape[:2]
    return b"\x89PNG\r\n\x1a\n" + c(b"IHDR", struct.pack(">2I5B", w, h, 8, 2, 0, 0, 0)) + c(b"IDAT", zlib.compress(np.concatenate([np.zeros((h, 1), np.uint8), a.reshape(h, -1)], 1).tobytes(), 6)) + c(b"IEND", b"")


def write_glb(t, picture, ibm, P, N, U, J, W, I):
    """One block of hairs in the form the coat writer reads."""
    bb, views, accs = bytearray(), [], []

    def raw(b, target=None):
        bb.extend(bytes(-len(bb) % 4)); views.append(dict(buffer=0, byteOffset=len(bb), byteLength=len(b), **({"target": target} if target else {}))); bb.extend(b); return len(views) - 1

    def put(a, kind, typ, target=None, box=False):
        accs.append(dict(bufferView=raw(np.ascontiguousarray(a).tobytes(), target), componentType=kind, count=len(a), type=typ, **(dict(min=a.min(0).tolist(), max=a.max(0).tolist()) if box else {}))); return len(accs) - 1
    at = dict(POSITION=put(P, 5126, "VEC3", 34962, True), NORMAL=put(N, 5126, "VEC3", 34962), TEXCOORD_0=put(U, 5126, "VEC2", 34962), JOINTS_0=put(J, 5123, "VEC4", 34962), WEIGHTS_0=put(W, 5126, "VEC4", 34962))
    ix, ib, iv = put(I.reshape(-1), 5123, "SCALAR", 34963), put(ibm, 5126, "MAT4"), raw(picture); d = {k: copy.deepcopy(t[k]) for k in ("scene", "scenes", "nodes", "skins", "materials", "textures")}; d["skins"][0]["inverseBindMatrices"] = ib; bb.extend(bytes(-len(bb) % 4))
    d.update(asset=dict(version="2.0", generator="Stand-In fur"), meshes=[dict(name="Fur", primitives=[dict(attributes=at, indices=ix, material=0, mode=4)])], images=[dict(bufferView=iv, mimeType="image/png")], bufferViews=views, accessors=accs, buffers=[dict(byteLength=len(bb))])
    js = json.dumps(d, separators=(",", ":"), allow_nan=False).encode(); js += b" " * (-len(js) % 4)
    return struct.pack("<4s2I", b"glTF", 2, 28 + len(js) + len(bb)) + struct.pack("<2I", len(js), 0x4E4F534A) + js + struct.pack("<2I", len(bb), 0x004E4942) + bb


def along(m, px, shade):
    """The tiles `px` wide, darker at the hair's root and a little lighter at its tip (root and tip lie at 6 and 26 of 32)."""
    t = np.clip(((np.arange(px) + .5) * 32 / px - 6) / 20, 0, 1); gain = np.tile((1 - .30 * shade) * (1 - t) + (1 + .04 * shade) * t, len(m))[:, None, None]
    b = np.repeat(np.repeat(m, px, 0), px, 1); b[..., :3] = np.rint(np.clip(b[..., :3] * gain, 0, 255)).astype(np.uint8); return b


def native(out, pixels, name):
    """Packs 2048 x 2048 pixels into the game's form: sha and key."""
    (out / (name + ".rgb")).write_bytes(pixels.tobytes())
    r = subprocess.run([str(H / "bin/coat-picture.exe"), str(out / (name + ".rgb")), str(out / name)], capture_output=True, text=True, creationflags=0x08000000)
    assert r.returncode == 0, r.stderr + r.stdout
    t = (out / name / "picture.txt").read_text().splitlines()
    keys = [x.split()[1] for x in t if x.startswith("key ")]; own = int(next(x.split()[1] for x in t if x.startswith("own ")))
    return SHA((out / name / "picture.ttpf").read_bytes()), "%016x" % int(keys[own], 16)


def picture(out, col, shade=0.):
    """The flat picture the coat is built and checked with. The shaded one of the finished coat takes its place in pack.py."""
    i = np.arange(len(col)); g = np.full((128, 128, 3), 128, np.uint8); g[i // COLS, i % COLS] = col
    (out / "source-4096.png").write_bytes(png(np.repeat(np.repeat(g, 32, 0), 32, 1)))
    if shade: (out / "shaded.key").write_text(native(out, along(g, 16, shade), "shaded")[1])
    return native(out, np.repeat(np.repeat(g, 16, 0), 16, 1), "native")


WET = ((.72, 1.07), (.52, 1.15), (.36, 1.22))   # damp, wet, soaked: how bright (light, not colour numbers) and how strong the colours


def wet(root, col, shade=0.):
    """The coat's picture for each wet step."""
    c = col / 255.; lin = np.where(c <= .04045, c / 12.92, ((c + .055) / 1.055) ** 2.4); i = np.arange(len(col))
    for k, (dark, s) in enumerate(WET):
        l = np.clip(lin @ (dark * (np.full((3, 3), (1 - s) / 3) + np.eye(3) * s)).T, 0, 1)
        w = np.rint(255 * np.where(l <= .0031308, 12.92 * l, 1.055 * np.maximum(l, 1e-9) ** (1 / 2.4) - .055)).astype(np.uint8)
        m = np.full((128, 128, 4), 255, np.uint8); m[..., :3] = w.mean(0).round(); m[i // COLS, i % COLS, :3] = w
        (root / ("coat_wet%d.tex" % (k + 1))).write_bytes(struct.pack("<2I", 1024, 1024) + along(m, 8, shade).tobytes())


def exact(n):
    """The nearest direction the game format stores exactly (10 + 10 bits), so packing can't tilt it."""
    n = n / np.abs(n).sum(1, keepdims=True); s = np.where(n[:, :2] >= 0, 1., -1.); o = np.where(n[:, 2:] < 0, (1 - np.abs(n[:, 1::-1])) * s, n[:, :2])
    o = np.clip(np.rint((o + 1) / 2 * 1023), 0, 1023) / 1023 * 2 - 1; z = 1 - np.abs(o).sum(1); t = np.maximum(-z, 0)[:, None]
    v = np.concatenate([o + np.where(o >= 0, -t, t), z[:, None]], 1); return v / np.linalg.norm(v, axis=1, keepdims=True)


def compile_(root, name, pool, sha, key, game):
    src, job = root / "sources" / name, root / "compiler/private-multi-role-v23/jobs" / name
    job.mkdir(parents=True); kit = "max" + "".join(c for c in name if c.isalnum())
    for f in ("owned.glb", "expected.npz"): shutil.copyfile(src / f, job / f)
    shutil.copyfile(pool, job / "shared-picture.ttpf"); shutil.copyfile(H / "palette86.bin", job / "common-role-palette86.bin")
    dst = job / "p/modmee_garments/reference"; shutil.copytree(game, dst)
    for f in ("t", "home", "app", "local"): (job / f).mkdir()
    s = short
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("MODMEE_", "MGS_", "VICERPF"))}
    env.update(TEMP=str(s(job / "t")), TMP=str(s(job / "t")), USERPROFILE=str(s(job / "home")), HOME=str(s(job / "home")), APPDATA=str(s(job / "app")), LOCALAPPDATA=str(s(job / "local")))
    n = json.loads((src / "n.json").read_text()); g = SHA((job / "owned.glb").read_bytes())
    exe = root / "compiler/private-multi-role-v23/build/coat-writer.exe"
    with (job / "shared-convert.log").open("xb") as log:
        r = subprocess.run([str(s(exe)), str(s(job)), "top", g, str(n), kit, "--allow-documented-body-fallback", sha, key, "--use-pinned-shared-picture", "--use-pinned-common-role-palette86"],
                           cwd=s(job), env=env, stdout=log, stderr=subprocess.STDOUT, timeout=900, creationflags=subprocess.CREATE_NO_WINDOW)
    (job / "COMPILE.json").write_text(json.dumps(dict(name=name, roots=n, kit=kit, exit=r.returncode, glb_sha256=g)))
    return name, r.returncode, (job / "shared-convert.log").read_text(errors="replace")[-600:]


def main():
    t0 = time.time(); log = lambda *x: print("[%5.1fs]" % (time.time() - t0), *x, flush=True)
    z = np.load(sys.argv[2]); root = Path(sys.argv[1]); game = Path(sys.argv[3])
    (root / "sources").mkdir(parents=True); b = root / "compiler/private-multi-role-v23/build"; b.mkdir(parents=True); shutil.copyfile(H / "bin/coat-writer.exe", b / "coat-writer.exe")
    n = len(z["tri"]); C, nn, rgb = z["C"].astype(float), exact(z["n"].astype(float)), z["rgb"]; log("directions turned by at most %.2f degrees" % np.degrees(np.arccos(np.clip((nn * z["n"]).sum(1), -1, 1))).max())
    turn = lambda v: np.stack([v[..., 0], v[..., 2], -v[..., 1]], -1)   # Blender's axes to the game file's
    far = far_off(C.mean(1)); log('hairs far off the body %.1f %%' % (100 * far.mean())); assert far.mean() < .97, 'too much of this avatar is far from the body'
    C, nn = turn(C), turn(nn)
    glow = z["glow"] if "glow" in z.files else np.zeros((n, 3), np.uint8); lit = glow.max(1) > 24; col, tid, step = tiles(rgb, lit); err = np.abs(col[tid].astype(int) - rgb).max()
    shade = float(z["shade"]) if "shade" in z.files else 0.; (root / "picture").mkdir(); psha, key = picture(root / "picture", col, shade); log("colours", len(col), "off by at most", err, "of 255, picture key", key)
    if lit.any():   # the same picture for the glow
        m = np.zeros((128, 128, 4), np.uint8); m[..., 3] = 255; num = np.maximum(np.bincount(tid, minlength=len(col)), 1); i = np.arange(len(col))
        g3 = np.stack([np.bincount(tid, glow[:, c].astype(float) * lit, minlength=len(col)) / num for c in range(3)], 1).round().astype(np.uint8); m[i // COLS, i % COLS, :3] = g3
        assert not (g3[tid[~lit]].max(1) > 0).any(), "a dark hair would glow"
        (root / "coat_e.tex").write_bytes(struct.pack("<2I", 1024, 1024) + np.repeat(np.repeat(m, 8, 0), 8, 1).tobytes()); log("glowing hairs", int(lit.sum()), "of", n, "colour off by median", int(np.median(np.abs(g3[tid[lit]].astype(int) - glow[lit]).max(1))))
    wet(root, col, shade)
    sx, sy = tid % COLS * 32, tid // COLS * 32
    U = np.stack([np.stack((sx + 6, sy + 6), 1), np.stack((sx + 26, sy + 6), 1), np.stack((sx + 16, sy + 26), 1)], 1) / 4096.
    tj = json.loads((H / "template.json").read_text()); image = (root / "picture/source-4096.png").read_bytes()
    names = [tj["nodes"][k]["name"] for k in tj["skins"][0]["joints"]]; head = names.index("SKEL_Head")
    ibm = np.array(tj["ibm"], "<f4").reshape(-1, 16)
    # near hairs in one block: walk through the body cell by cell
    q = np.clip(((C[:, 0] - C[:, 0].min(0)) / .02).astype(int), 0, 1023); m = np.zeros(n, np.int64)
    for bit in range(10):
        for c in range(3): m |= ((q[:, c] >> bit) & 1).astype(np.int64) << (3 * bit + c)
    order = np.argsort(m, kind="stable"); rng = np.random.default_rng(58)
    lod = {"high": order}
    for name, k, frm in (("base_primary", KEEP[0], "high"), ("base_alternate", KEEP[1], "base_primary"), ("low", KEEP[2], "base_alternate")):
        a = lod[frm]; lod[name] = a[np.sort(rng.choice(len(a), int(round(len(a) * k)), replace=False))]
    ROOTS, jobs = {}, []
    for name, a in lod.items():
        ROOTS[name] = []
        for i, g in enumerate(blocks(a, far)):
            f = root / "sources" / ("%s-%02d" % (name, i + 1)); f.mkdir(); k = len(g); ROOTS[name].append(k)
            ix = (np.array([[0, 1, 2], [0, 2, 1]], "<u2")[None] + (np.arange(k, dtype="<u2") * 3)[:, None, None]).reshape(-1, 3)
            J = np.zeros((3 * k, 4), "<u2"); J[:, 0] = head; W = np.zeros((3 * k, 4), "<f4"); W[:, 0] = 1   # the real ties are written in step 3
            (f / "owned.glb").write_bytes(write_glb(tj, image, ibm, C[g].reshape(-1, 3).astype("<f4"), np.repeat(nn[g], 3, 0).astype("<f4"), U[g].reshape(-1, 2).astype("<f4"), J, W, ix))
            np.savez(f / "expected.npz", root=C[g].mean(1), high_index=g); (f / "n.json").write_text(str(k)); jobs.append(f.name)
    (root / "sources/SOURCE-MANIFEST.json").write_text(json.dumps(dict(hairs=n, roots=ROOTS))); np.savez_compressed(root / "sources/lod.npz", **lod)
    log("blocks", len(jobs), {k: (len(v), sum(v)) for k, v in ROOTS.items()})
    with ThreadPoolExecutor(8) as ex: res = list(ex.map(lambda j: compile_(root, j, root / "picture/native/picture.ttpf", psha, key, game), jobs))
    bad = [r for r in res if r[1]]; log("compiled", len(res) - len(bad), "of", len(res))
    if bad: print(bad[0][0], bad[0][2]); sys.exit(1)
    token = "gp" + SHA(psha.encode() + np.asarray(C[0]).tobytes())[:8]
    if token[2:].isdigit(): token = token[:-1] + "a"
    facts = dict(sha=psha, key=key, bytes=(root / "picture/native/picture.ttpf").stat().st_size, token=token, hairs=n)
    merge(root, ROOTS, facts, PEOPLE[sys.argv[4]]); (root / "coat.json").write_text(json.dumps(facts)); log("merged")


if __name__ == "__main__": main()
