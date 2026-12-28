"""Clothes that bring a skeleton of their own must hang on the right body bones, also when they don't sit on them exactly.

    blender -b --factory-startup --python-exit-code 1 --python test_clothes.py
"""
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))
import convert  # noqa: E402
from mathutils import Vector  # noqa: E402

BODY = dict(Hips=(0, .03, 1.0), Spine=(0, .03, 1.1), Chest=(0, .02, 1.25), Neck=(0, .05, 1.45), Head=(0, .04, 1.55))
UP = dict(Spine="Hips", Chest="Spine", Neck="Chest", Head="Neck")
ROLE = dict(hips="Hips", spine="Spine", chest="Chest", neck="Neck", head="Head")
for s, x in (("Left", 1), ("Right", -1)):
    for n, p, up, role in (("shoulder", (.05, .03, 1.40), "Chest", "Shoulder"), ("arm", (.16, .03, 1.40), s + " shoulder", "UpperArm"), ("elbow", (.42, .05, 1.40), s + " arm", "LowerArm"),
                           ("wrist", (.68, .02, 1.40), s + " elbow", "Hand"), ("leg", (.09, .03, .95), "Hips", "UpperLeg"), ("knee", (.09, .02, .5), s + " leg", "LowerLeg"), ("ankle", (.09, .04, .1), s + " knee", "Foot")):
        BODY[f"{s} {n}"], UP[f"{s} {n}"], ROLE[s.lower() + role] = (x * p[0], *p[1:]), up, f"{s} {n}"
TORSO = [n for n in BODY if not n.endswith(("leg", "knee", "ankle"))]


class Fake:
    """As much of a Vrm as twins() looks at."""
    def __init__(self):
        self.names = list(BODY)
        self.human = {r: self.names.index(b) for r, b in ROLE.items()}

    def add(self, name):
        self.names.append(name)
        return convert.bone_name(len(self.names) - 1)


def case(title, rename, off=(0, 0, 0), extra=(), lost=()):
    v = Fake()
    at = {n: convert.bone_name(i) for i, n in enumerate(BODY)}
    body = {at[n]: (Vector(p), at.get(UP.get(n)), .1) for n, p in BODY.items()}
    ids = {n: v.add(rename(n, i)) for i, n in enumerate(TORSO)}
    cloth = {ids[n]: (Vector(BODY[n]) + (Vector(off) if "arm" not in n and "shoulder" not in n else Vector()), ids.get(UP.get(n)), .1) for n in TORSO}
    for name, p, up in extra:
        ids[name] = v.add(name)
        cloth[ids[name]] = (Vector(p), ids[up], .1)
    got = convert.twins(v, cloth, body, set(body), 1.55, set())
    bad = [f"{n} -> {v.names[int(got[ids[n]][1:])] if ids[n] in got else 'nothing'}" for n in TORSO if got.get(ids[n]) != at[n] and n not in lost]
    bad += [f"{name} -> {v.names[int(got[ids[name]][1:])]}" for name, *_ in extra if ids[name] in got]
    print("pass" if not bad else "FAIL", title, "; ".join(bad))
    return not bad


ok = [
    case("same names, exactly on the body", lambda n, i: n),
    case("the clothes' name in front, chest and hips 2.5 cm off", lambda n, i: "Hoodie " + n, (0, -.02, .015)),
    case("names of another kind (L_shoulder), 2.5 cm off", lambda n, i: ("L_" if n.startswith("Left ") else "R_" if n.startswith("Right ") else "") + n.split(" ")[-1], (0, -.02, .015)),
    case("names that say nothing, 2 cm off", lambda n, i: f"joint_{i:02d}", (0, -.02, 0)),
    case("strings and a hood keep their own bones", lambda n, i: "Hoodie " + n, (0, -.02, .015),
         (("Lace.L", (.05, -.06, 1.42), "Neck"), ("Lace.L.001", (.06, -.09, 1.38), "Lace.L"), ("Hood", (0, .12, 1.50), "Neck"))),
]
print(f"{sum(ok)} of {len(ok)}")
sys.exit(0 if all(ok) else 1)
