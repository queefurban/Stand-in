"""Exercise actual atlas normal encoding. No game, Blender or private avatar required."""
from pathlib import Path
import sys
import types
import numpy as np

sys.dont_write_bytecode = True
sys.modules.setdefault("bpy", types.ModuleType("bpy"))
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engine"))
import atlas

def run():
    rng = np.random.default_rng(234)
    src = rng.random((16,16,4), dtype=np.float32)
    before = src.copy()
    for material in (0, .25, 1, 2, -1):
        # Independent copy of the original converter's equations at 100%.
        t = src[..., :3]*2 - 1
        t[..., :2] *= material
        ln = np.sqrt((t[..., :2] ** 2).sum(-1, keepdims=True))
        t[..., :2] *= np.minimum(1, .98 / np.maximum(ln, 1e-6))
        t[..., 2] = np.sqrt(np.maximum(0, 1 - (t[..., :2] ** 2).sum(-1)))
        baseline = np.rint((t+1)/2*255).astype(np.uint8)
        assert np.array_equal(atlas.normal_rgb8(src, material, 1), baseline)
        assert (atlas.normal_rgb8(src, material, 0) == (128,128,255)).all()
        last = np.zeros(src.shape[:2])
        for k in (0, .25, .5, 1, 1.5, 2):
            rgb = atlas.normal_rgb8(src, material, k)
            n = rgb.astype(np.float64) / 127.5 - 1
            assert (n[...,2] >= 0).all()
            assert np.max(np.abs(np.linalg.norm(n,axis=2)-1)) < .007
            expected = t[...,:2] * k
            expected *= np.minimum(1,.98 / np.maximum(1e-6,np.linalg.norm(expected,axis=2,keepdims=True)))
            assert np.max(np.abs(n[...,:2]-expected)) < 1/255 + 1e-6
            d = np.linalg.norm(n[...,:2],axis=2)
            assert (d >= last - .009).all()
            last = d
    assert np.array_equal(src,before)
    # Two materials using the same normal image must not lose their own multiplier.
    tex = dict(image=3,offset=[0,0],scale=[1,1],rotation=0,wrap=[10497]*2,uv=0)
    mat = dict(base=None,glow=None,normal=tex,factor=[1]*4,glow_factor=[0]*3,alpha="OPAQUE",normal_scale=.25)
    assert atlas.json_key(mat) != atlas.json_key(dict(mat,normal_scale=1))
    print("PASS: flat to 200%, authored scales, unit vectors, legacy 100%, input channels, distinct atlas keys")
if __name__ == "__main__":
    run()
