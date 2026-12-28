"""Clear layers over the eyes. py -I test_eyes.py [file.vrm=words of the material that has to be found, or file.vrm= for none ...]"""
import io
import os
import struct
import sys
import zlib

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import numpy as np  # noqa: E402
from vrm_prep import Vrm, lies_over, png_alpha  # noqa: E402

fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more else ""))


def cap(r, wide, n=14):
    """Triangles of a ball's front (towards +z), "wide" degrees to each side; 180 is the whole ball."""
    t, p = np.meshgrid(np.radians(np.linspace(0, wide, n)), np.linspace(0, 2 * np.pi, 2 * n), indexing="ij")
    v = r * np.stack([np.sin(t) * np.cos(p), np.sin(t) * np.sin(p), np.cos(t)], -1)
    a, b, c, d = v[:-1, :-1], v[1:, :-1], v[1:, 1:], v[:-1, 1:]
    return np.concatenate([np.stack([a, b, c], -2).reshape(-1, 3, 3), np.stack([a, c, d], -2).reshape(-1, 3, 3)])


ball, iris = cap(0.020, 180), cap(0.0202, 35)
ok("a clear ball around an eyeball covers it", lies_over(cap(0.021, 180), ball, 0.03) > 0.97)
ok("a clear front covers the iris", lies_over(cap(0.021, 60), iris, 0.03) > 0.97)
ok("an iris doesn't cover the whole eyeball", lies_over(iris, ball, 0.03) < 0.2)
ok("what lies behind covers nothing", lies_over(iris, cap(0.021, 60), 0.03) == 0)
ok("too far away doesn't count", lies_over(cap(0.08, 180), ball, 0.03) == 0)


def png(a, how):
    """An RGBA picture written with one of the five row filters."""
    h, w, _ = a.shape
    rows, up = [], np.zeros(w * 4, int)
    for y in range(h):
        r = a[y].ravel().astype(int)
        left, corner = np.r_[0, 0, 0, 0, r[:-4]], np.r_[0, 0, 0, 0, up[:-4]]
        g = left + up - corner
        da, db, dc = abs(g - left), abs(g - up), abs(g - corner)
        guess = [0 * r, left, up, (left + up) // 2, np.where((da <= db) & (da <= dc), left, np.where(db <= dc, up, corner))][how]
        rows.append(bytes([how]) + ((r - guess) % 256).astype(np.uint8).tobytes())
        up = r
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    b = io.BytesIO(b"")
    b.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(rows))) + chunk(b"IEND", b""))
    return b.getvalue()


pic = np.random.default_rng(3).integers(0, 256, (40, 33, 4)).astype(np.uint8)
ok("see-through channel read with every row filter", all((png_alpha(png(pic, f)) == pic[..., 3]).all() for f in range(5)))
for arg in sys.argv[1:]:
    f, want = arg.rsplit("=", 1)
    v = Vrm(f)
    got = v.clear_layers()
    names = [v.material(p["material"])["name"] for p in v.parts if p["id"] in got]
    ok(os.path.basename(f), len(names) == bool(want) and all(want.lower() in n.lower() for n in names), str(names))
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
