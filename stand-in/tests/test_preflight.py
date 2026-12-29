"""Offline preflight contract tests. No Blender UI, game, user avatars or install needed."""
import json
import struct
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engine"))
from vrm_prep import INFO_FORMAT, REQUIRED, Vrm, VrmError


def triangle():
    # A self-contained, three-vertex VRM 1.0 test rig.
    nodes = [{"name": n} for n in REQUIRED]
    nodes[0]["children"] = list(range(1, len(nodes)))
    nodes[2]["translation"] = [0, 1, 0]
    nodes.append({"name": "triangle", "mesh": 0, "skin": 0})
    binary = bytearray()
    views, accessors = [], []

    def stream(raw, component, typ):
        binary.extend(bytes((-len(binary)) % 4))
        views.append({"buffer": 0, "byteOffset": len(binary), "byteLength": len(raw)})
        binary.extend(raw)
        accessors.append({"bufferView": len(views)-1, "componentType": component, "type": typ, "count": 3})
        return len(accessors)-1

    pos = stream(struct.pack("<9f", 0, 0, 0, 1, 0, 0, 0, 1, 0), 5126, "VEC3")
    joints = stream(bytes(12), 5121, "VEC4")
    weights = stream(struct.pack("<12f", *([1, 0, 0, 0] * 3)), 5126, "VEC4")
    indices = stream(bytes([0, 1, 2]), 5121, "SCALAR")
    return {
        "asset": {"version": "2.0"},
        "extensions": {"VRMC_vrm": {"specVersion": "1.0", "meta": {"name": "Test", "authors": ["Test"]},
            "humanoid": {"humanBones": {role: {"node": i} for i, role in enumerate(REQUIRED)}}}},
        "extensionsUsed": ["VRMC_vrm"],
        "nodes": nodes, "scenes": [{"nodes": [0, len(nodes)-1]}],
        "skins": [{"joints": list(range(len(REQUIRED)))}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": pos, "JOINTS_0": joints, "WEIGHTS_0": weights},
                                    "indices": indices, "material": 0}]}],
        "materials": [{"name": "Test"}],
        "buffers": [{"byteLength": len(binary)}], "bufferViews": views, "accessors": accessors,
    }, binary


def glb(js, binary):
    j = json.dumps(js, allow_nan=False, separators=(",", ":")).encode()
    j += b" " * ((-len(j)) % 4)
    binary = bytes(binary) + bytes((-len(binary)) % 4)
    return struct.pack("<4sIII4s", b"glTF", 2, len(j)+len(binary)+28, len(j), b"JSON") + j + struct.pack("<I4s", len(binary), b"BIN\0") + binary


class Preflight(unittest.TestCase):
    def load(self, change=None, edit=None):
        js, binary = triangle()
        if change:
            change(js, binary)
        data = glb(js, binary)
        with TemporaryDirectory() as td:
            p = Path(td) / "fixture.vrm"
            p.write_bytes(edit(data) if edit else data)
            return Vrm(p)

    def test_clean_summary(self):
        s = self.load().summary()
        self.assertEqual(s["format"], INFO_FORMAT)
        self.assertEqual(s["preflight"]["warnings"], [])
        self.assertEqual(s["preflight"]["info"]["vertices"], 3)
        self.assertEqual(s["tris"], 1)

    def test_container_checks(self):
        for label, edit in (("short", lambda data: data[:-4]), ("magic", lambda data: b"NOPE" + data[4:]),
                            ("json", lambda data: data[:20] + b"!" + data[21:])):
            with self.subTest(label=label), self.assertRaises(VrmError):
                self.load(edit=edit)

    def test_structure_errors_are_actionable(self):
        cases = [
            ("child", lambda j,b: j["nodes"][0]["children"].append(len(j["nodes"])), "Node 0 child"),
            ("parent", lambda j,b: j["nodes"][1].update(children=[2]), "multiple parent"),
            ("cycle", lambda j,b: (j["nodes"][0].update(children=[2]),j["nodes"][1].update(children=[1])), "loops back"),
            ("transform", lambda j,b: j["nodes"][0].update(rotation=["0","0","0","1"]), "invalid rotation"),
            ("bone index", lambda j,b: j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"]["head"].update(node=-1), "Humanoid bone head"),
            ("duplicate role", lambda j,b: j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"]["head"].update(node=0), "same bone"),
            ("skin ref", lambda j,b: j["nodes"][-1].update(skin=42), "skin"),
            ("empty skin", lambda j,b: j["skins"][0].update(joints=[]), "no joints"),
            ("index ref", lambda j,b: j["meshes"][0]["primitives"][0].update(indices=-1), "Accessor"),
            ("index values", lambda j,b: b.__setitem__(j["bufferViews"][3]["byteOffset"], 3), "triangle indices"),
            ("bad view", lambda j,b: j["accessors"][0].update(bufferView=-1), "Buffer view"),
            ("bounds", lambda j,b: j["bufferViews"][0].update(byteLength=12), "bounds"),
            ("stride", lambda j,b: j["bufferViews"][0].update(byteStride=8), "stride"),
            ("alignment", lambda j,b: j["accessors"][0].update(byteOffset=1), "alignment"),
            ("nonfinite", lambda j,b: struct.pack_into("<f", b, 0, float("nan")), "invalid positions"),
            ("inverse bind", lambda j,b: j["skins"][0].update(inverseBindMatrices=0), "MAT4"),
            ("unpaired", lambda j,b: j["meshes"][0]["primitives"][0]["attributes"].pop("JOINTS_0"), "unmatched"),
            ("joint index", lambda j,b: b.__setitem__(j["bufferViews"][1]["byteOffset"], 99), "joint indices"),
            ("negative weight", lambda j,b: struct.pack_into("<f",b,j["bufferViews"][2]["byteOffset"], -0.5), "weights"),
            ("bad material", lambda j,b: j["materials"][0].update(normalTexture={"index": -1}), "normalTexture"),
            ("bad WebP", lambda j,b: j.update(textures=[{"extensions":{"EXT_texture_webp":{"source": -1}}}]), "WebP image"),
            ("bad morph", lambda j,b: j["meshes"][0]["primitives"][0].update(targets=[{"POSITION": 3}]), "morph target"),
        ]
        for label, change, reason in cases:
            with self.subTest(label=label), self.assertRaisesRegex(VrmError, reason):
                self.load(change)

    def test_sparse_base_zero_and_invalid_order(self):
        def sparse(js,b):
            a = js["accessors"][0]
            a.pop("bufferView")
            a["sparse"] = {"count": 3, "indices": {"bufferView": 3, "componentType": 5121}, "values": {"bufferView": 0}}
        self.assertEqual(self.load(sparse).summary()["tris"], 1)
        def unordered(js,b):
            sparse(js,b)
            b[js["bufferViews"][3]["byteOffset"]+1] = 0
        with self.assertRaisesRegex(VrmError, "unordered"):
            self.load(unordered)

    def test_invalid_springs_only_disable_authored_motion(self):
        def bad(js,b):
            js["extensions"]["VRMC_springBone"] = {"colliderGroups":[{"colliders":[]}],
                "springs":[{"joints":[{"node":1},{"node":2}], "colliderGroups":[-1]}]}
        v = self.load(bad)
        self.assertEqual(v.springs, [])
        self.assertTrue(any("authored spring motion is disabled" in note for note in v.summary()["preflight"]["warnings"]))

    def test_advisories_do_not_block_import(self):
        def change(js,b):
            js["skins"].append({"joints": [0]})
            js["materials"][0]["alphaMode"] = "BLEND"
            o = js["bufferViews"][2]["byteOffset"]
            struct.pack_into("<f", b, o, 0.0)
            struct.pack_into("<f", b, o+16, 0.5)
        notes = self.load(change).summary()["preflight"]["warnings"]
        for tag in ("multiple skins", "Transparent", "unweighted", "non-normalized"):
            self.assertTrue(any(tag in x for x in notes), tag)

if __name__ == "__main__":
    unittest.main()

