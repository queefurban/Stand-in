"""Hair stays on the head, and a mane doesn't count as clothes. py -I tests/test_hair_and_mane.py"""
import math, sys, types
from pathlib import Path
import numpy as np
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engine"))
for m in ("bpy", "mathutils", "mathutils.bvhtree", "mathutils.kdtree"):   # springs.py and fur.py are also used inside Blender
    try: __import__(m)
    except ImportError: sys.modules[m] = types.SimpleNamespace(__spec__=None, Vector=object, Matrix=object, Quaternion=object, BVHTree=object, KDTree=object, __path__=[])
import springs, fur, fur_choice

def j(parent, kind=2, size=0.05, anchor="Head", lim=63, chain=0):
    return dict(parent=parent, kind=kind, head=np.zeros(3), tail=np.array([size, 0, 0]), anchor=anchor, limit=math.radians(lim) if lim else 0.0, chain=chain)
deg = lambda js: [round(math.degrees(x["limit"])) for x in js]
js = [j(-1), j(0), j(1), j(2), j(3), j(0)]; springs.keep_on(js, [1.0])
assert deg(js) == [5, 18, 28, 40, 40, 18], deg(js)                     # the hub barely gives, strands bend towards the tip
js = [j(-1, size=0.15), j(0, size=0.15), j(1, size=0.15)]; springs.keep_on(js, [1.0]); assert deg(js) == [18, 63, 63], deg(js)   # a ponytail keeps its swing
js = [j(-1, kind=0), j(0, kind=0), j(-1, kind=1)]; springs.keep_on(js, [1.0]); assert deg(js) == [63] * 3     # tail and ears stay as they are
js = [j(-1, anchor="Spine1")]; springs.keep_on(js, [1.0]); assert deg(js) == [63]                            # not on the head
js = [j(-1, lim=10)]; springs.keep_on(js, [1.0]); assert deg(js) == [10]                                     # never looser than before
js = [j(-1, lim=0)]; springs.keep_on(js, [4.0]); assert deg(js) == [36]                                      # no limit gets one; softer = further

p = lambda i, m, n="Body": dict(id=i, name=n, material_name=m)
assert fur_choice.manes([p(1, "FluffMembraneMatt_FruitBat"), p(2, "Wings_FruitBat", "Bat_Wings"), p(3, "Hair"), p(4, "cloth", "Hoodie"), p(5, "leather", "harness")]) == [1, 3]

class Sk:
    """One piece of skin with a sheet above it. share: how much the sheet swings."""
    def __init__(s, above, share):
        s.a = types.SimpleNamespace(T=np.array([[0, 1, 2], [3, 4, 5]]), joints=[dict(kind=2)], S=np.array([[0.0]] * 3 + [[share]] * 3))
        s.fn = np.array([[0, 0, 1.0], [0, 0, 1.0]]); s.mid = np.zeros((2, 3)); s.z = above
    def ray(s, o, d, far):
        x = (s.z - o[2]) / d[2] if d[2] > 0 else -1
        return (x, 1) if 0 < x < far else (np.inf, -1)
on = np.array([True, False]); c = lambda z, share: fur.cavities(Sk(z, share), on)[0]
assert c(0.008, 1.0) == 1      # a mane 8 mm above: fur under it
assert c(0.002, 1.0) == 0      # a mane lying right on the skin: none
assert c(0.008, 0.0) == 0      # clothes 8 mm above: none, as before
assert c(0.100, 0.0) == 1      # free
print("ALL PASSED")
