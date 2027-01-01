"""The coat's pictures: darker at a hair's root, lighter at its tip, unchanged when the setting is off.  py test_coat_shade.py   (needs numpy)"""
import sys
from pathlib import Path
import numpy as np
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "engine/coat"))
import coat
m = np.zeros((128, 128, 3), np.uint8); m[:] = (200, 100, 50); m[5, 7] = (255, 255, 255)
for px in (32, 16, 8):
    a = coat.along(m, px, 0.); assert np.array_equal(a, np.repeat(np.repeat(m, px, 0), px, 1))
    b = coat.along(m, px, 1.); r, t = b[int(6 * px / 32) - 1, 0].astype(float), b[px - 1, 0].astype(float)
    assert np.allclose(r, [140, 70, 35], atol=1) and np.allclose(t, [208, 104, 52], atol=1), (px, r, t)
    assert np.array_equal(b[0], b[px]) and (np.diff(b[:px, 0, 0].astype(int)) >= 0).all() and b[5 * px + px - 1, 7 * px].tolist() == [255] * 3
    c = coat.along(m, px, 2.); assert abs(int(c[0, 0, 0]) - 80) < 2
g = np.zeros((4, 4, 4), np.uint8); g[..., 3] = 255; g[..., 0] = 100; assert (coat.along(g, 8, 1.)[..., 3] == 255).all()
print("ALL PASS")
