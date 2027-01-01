"""Body sliders (blendshapes): the list, what the 3D view gets, and what a conversion bakes in must agree. No Blender.
py -I test_shapes.py [real.vrm ...]    checks these files too"""
import json, sys, tempfile, unittest
from pathlib import Path

import numpy as np

sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1] / "engine")]
import shapes  # noqa: E402
from test_preflight import glb  # noqa: E402
from test_rig_mapping import fixture  # noqa: E402
from vrm_prep import Vrm  # noqa: E402

REAL = [Path(f) for f in sys.argv[1:]]; del sys.argv[1:]


def read(b):
    """The same as ui/preview-shape.js reads."""
    n = int.from_bytes(b[:4], "little"); head = json.loads(b[4:4 + n]); o = 4 + n; out = []
    for h in head:
        k = h["points"]; at = np.frombuffer(b, "<u4", k, o); o += k * 4
        go = np.frombuffer(b, "<f4", k * 3, o).reshape(-1, 3); o += k * 12
        o += k * 12 if h["normals"] else 0
        out.append((h, at, go))
    assert o == len(b), "nothing left over"
    return out


def check(t, v):
    """How many sliders; each one's points and reach fit the file."""
    found = shapes.listing(v); t.assertEqual(len({s["name"] for s in found}), len(found))
    for s in found[:25] + found[-5:]:
        parts = read(shapes.delta(v, s["name"])); t.assertTrue(parts, s["name"])
        far = max(float(np.abs(go).max()) for _, _, go in parts if len(go))
        t.assertLess(abs(far - s["far"]), 1e-4 + .01 * s["far"], s["name"])
        for h, at, go in parts:
            m, p = (int(x) for x in h["part"].split(".")); t.assertLess(int(at.max(initial=0)), v.js["accessors"][v.js["meshes"][m]["primitives"][p]["attributes"]["POSITION"]]["count"])
    return found


class Shapes(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory(); self.addCleanup(d.cleanup); f = Path(d.name) / "a.vrm"; f.write_bytes(glb(*fixture()[:2])); self.v = Vrm(f)

    def test_choice_takes_only_sane_values(self):
        self.assertEqual(shapes.choice({"a": .5, "b": 9, "c": -1, "d": "x", "e": float("nan"), "f": True, "": 1, 5: 1}), {"a": .5, "b": 1.0, "c": 0.0})
        self.assertEqual(shapes.choice(None), {}); self.assertEqual(len(shapes.choice({str(i): 1 for i in range(900)})), shapes.MOST)

    def test_the_picture_gets_what_the_file_says(self):
        self.assertTrue(check(self, self.v))

    def test_conversion_uses_the_choice_over_the_saved_value(self):
        name = shapes.listing(self.v)[0]["name"]; (mi, t), *_ = shapes.places(self.v, name)
        self.v.js["meshes"][mi]["weights"] = [0.0] * len(self.v.target_names(mi)); self.v.js["meshes"][mi]["weights"][t] = .7
        for n in self.v.nodes: n.pop("weights", None)
        self.assertAlmostEqual(self.v.default_shapes()[mi][t], .7); self.assertAlmostEqual(next(s for s in shapes.listing(self.v) if s["name"] == name)["saved"], .7)
        self.v.shape_choice = {name: .2}; self.assertAlmostEqual(self.v.default_shapes()[mi][t], .2)
        self.v.shape_choice = {name: 0.0}; self.assertNotIn(t, self.v.default_shapes().get(mi, {}))
        self.v.shape_choice = {"not there": 1.0}; self.assertAlmostEqual(self.v.default_shapes()[mi][t], .7)

    def test_real_files(self):
        for f in REAL:
            with self.subTest(f.name): print(f"{f.name}: {len(check(self, Vrm(f)))} sliders")


if __name__ == "__main__": unittest.main()
