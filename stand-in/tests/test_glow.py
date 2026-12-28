"""The glow settings: which pixels light up, and what the window's settings turn into. py -I test_glow.py"""
import os
import sys
import tempfile
import types

sys.dont_write_bytecode = True
APP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path[:0] = [os.path.join(APP, "engine"), APP]
sys.modules.setdefault("bpy", types.ModuleType("bpy"))  # only needed to open picture files
import numpy as np  # noqa: E402
import atlas  # noqa: E402
import server  # noqa: E402

fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if len(str(more)) else ""))


CYAN, DARK, ORANGE, WHITE = (125, 250, 245), (60, 190, 185), (200, 80, 30), (250, 250, 250)
pic = np.zeros((4, 4, 4), np.uint8)
pic[..., 3] = 255
for row, c in enumerate((CYAN, DARK, ORANGE, WHITE)):
    pic[row, :, :3] = c


class File:
    def __init__(self, glow=None, factor=(0, 0, 0), base=True):
        tex = lambda i: dict(image=i, uv=0, offset=[0, 0], scale=[1, 1], rotation=0.0, wrap=[10497, 10497])
        self.m = dict(base=tex(0) if base else None, factor=[1, 1, 1, 1], normal=None, normal_scale=1, glow=tex(glow) if glow is not None else None, glow_factor=list(factor), glow_own=False, glow_flat=False)

    def material(self, i):
        return self.m


def pictures(v, glows=None, extra=None):
    p = atlas.Pictures(v, tempfile.gettempdir(), extra or {}, print, glows)
    p.cache.update({0: pic, 1: pic[::-1].copy(), "mine.png": pic})
    return p


p = pictures(File())
ok("no glow in the file: none", p.material(0)["glow"] is None and not p.material(0).get("glow_flat"))
p = pictures(File(1, (1, 1, 1)))
m = p.material(0)
ok("glow in the file: that picture", m["glow"]["image"] == 1 and (p.glow(m) == p.cache[1]).all())
p = pictures(File(1, (1, 1, 1)), {"0": dict(how="file", power=0.5)})
ok("half as bright", p.material(0)["glow_factor"] == [0.5] * 3)
ok("a map that is switched off in the file: no glow by itself", pictures(File(1)).material(0)["glow"] is None)
m = pictures(File(1), {"0": dict(how="file", power=0.5)}).material(0)
ok("  but when it is chosen", m["glow"]["image"] == 1 and m["glow_factor"] == [0.5] * 3 and m["glow_own"])
p = pictures(File(1, (1, 1, 1)), {"0": dict(how="off", power=1)})
ok("switched off", p.material(0)["glow"] is None)
ok("a glow colour without a picture: all of it", pictures(File(None, (0, 1, 1))).material(0)["glow_flat"] is True)
p = pictures(File(), {"0": dict(how="file", power=1)}, {"0": dict(glow="mine.png")})
ok("my own picture", p.material(0)["glow"]["image"] == "mine.png" and p.material(0)["glow_own"])
p = pictures(File(), {"0": dict(how="all", power=0.4)})
m = p.material(0)
ok("all of it: the colour picture", m["glow"]["image"] == 0 and (p.glow(m) == pic).all() and m["glow_factor"] == [0.4] * 3)
ok("all of it, without a picture", pictures(File(base=False), {"0": dict(how="all", power=1)}).material(0)["glow_flat"] is True)
p = pictures(File(), {"0": dict(how="color", power=1, range=0.35, colors=["#7dfaf5"])})
m = p.material(0)
g = p.glow(m)[:, 0, :3].astype(int)
ok("one colour: that one stays as it is", abs(g[0] - CYAN).max() <= 1, g[0])
ok("one colour: orange and white stay dark", g[2].max() == 0 and g[3].max() < 40, g[2:].tolist())
wide = atlas.alike(pic[:, :1, :3], ["#7dfaf5"], 1.0)[:, 0]
near = atlas.alike(pic[:, :1, :3], ["#7dfaf5"], 0.05)[:, 0]
ok("similar colours: more of them the wider it is", wide[1] >= near[1] and near[1] == 0 and wide[1] > 0, f"{near.round(2)} {wide.round(2)}")

v = server.glow_value
ok("settings: nonsense is no setting", v(dict(how="file", power=1)) == dict(how="file", power=1.0) and v("x") is None and v(dict(how="huh")) is None)
ok("settings: too much is cut", v(dict(how="all", power=9)) == dict(how="all", power=1.0) and v(dict(how="all", power=-1))["power"] == 0.05)
ok("settings: wrong colours are left out", v(dict(how="color", colors=["#7DFAF5", "red", 5, "#12"]))["colors"] == ["#7dfaf5"] and v(dict(how="color", colors=["red"])) is None)
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
