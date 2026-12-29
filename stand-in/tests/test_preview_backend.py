"""Local source and converted preview contract. Synthetic VRM, private temporary library, no Blender or live game."""
import base64
import http.client
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1])]
from test_preflight import REQUIRED, glb, triangle


def fixture(explicit=False):
    js, binary = triangle()
    js["extensions"] = {"VRM": {"humanoid": {"humanBones": [{"bone": role, "node": i} for i, role in enumerate(REQUIRED)]},
                                 "materialProperties": [{"textureProperties": {"_MainTex": 0, "_BumpMap": 1, "_EmissionMap": 0},
                                                         "vectorProperties": {"_EmissionColor": [.4, .3, .2, 1]}}]}}
    js["extensionsUsed"] = ["VRM"]
    pic = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
    js["images"] = [{"bufferView": len(js["bufferViews"]), "mimeType": "image/png"}]
    js["bufferViews"].append({"buffer": 0, "byteOffset": len(binary), "byteLength": len(pic)})
    binary.extend(pic)
    js["buffers"][0]["byteLength"] = len(binary)
    js["textures"] = [{"source": 0}, {"source": 0}]
    if explicit:
        js["materials"][0].update(pbrMetallicRoughness={"baseColorTexture": {"index": 1, "texCoord": 1}},
                                  normalTexture={"index": 0, "scale": .25}, emissiveTexture={"index": 1})
    return glb(js, binary)


def materials(data):
    return json.loads(data[20:20 + struct.unpack_from("<I", data, 12)[0]])["materials"]


class PreviewPipeline(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        libdir = self.root / "testlib"
        env = patch.dict(os.environ, {"STANDIN_LIBRARY": str(libdir)})
        env.start(); self.addCleanup(env.stop)
        import server
        self.s = server
        p = patch.object(server, "LIB", str(libdir))
        p.start(); self.addCleanup(p.stop)
        self.lib = server.Library()
        p = patch.object(server, "lib", self.lib)
        p.start(); self.addCleanup(p.stop)
        self.avatar = libdir / "synthetic"
        self.avatar.mkdir()
        self.record = {"id": "synthetic", "name": "Synthetic", "added": 0, "settings": {"target": "jason"},
                       "info": {"format": server.INFO_FORMAT, "parts": [], "materials": [], "chains": []}, "marks": {}}
        (self.avatar / "avatar.json").write_text(json.dumps(self.record), encoding="utf8")
        (self.avatar / "source.vrm").write_bytes(fixture())
        self.build = self.avatar / "build" / "jason"
        self.build.mkdir(parents=True)
        (self.build / "model_s.tex").write_bytes(struct.pack("<II4B", 1, 1, 8, 206, 0, 255))
        (self.build / "report.json").write_text('{"ok":true}', encoding="utf8")

    def test_material_fallback_and_gltf_precedence(self):
        for explicit in (False, True):
            p = self.root / "material.vrm"
            p.write_bytes(fixture(explicit))
            v = self.s.Vrm(str(p))
            before = json.dumps(v.js["materials"])
            preview, blender = self.root / "preview.glb", self.root / "import.glb"
            v.write_copy(str(preview), for_blender=False)
            v.write_copy(str(blender), for_blender=True)
            m = materials(preview.read_bytes())[0]
            self.assertEqual(m["pbrMetallicRoughness"]["baseColorTexture"], {"index": 1, "texCoord": 1} if explicit else {"index": 0})
            self.assertEqual(m["normalTexture"], {"index": 0, "scale": .25} if explicit else {"index": 1})
            self.assertEqual(m["emissiveTexture"], {"index": 1 if explicit else 0})
            self.assertEqual(json.dumps(v.js["materials"]), before)
            self.assertNotIn("normalTexture", materials(blender.read_bytes())[0])

    def test_actual_http_surface_and_on_demand_source(self):
        s, a = self.s, self.avatar
        srv = s.ThreadingHTTPServer(("127.0.0.1", 0), s.Handler)
        worker = threading.Thread(target=srv.serve_forever, daemon=True)
        worker.start()
        try:
            def get(name, headers=None):
                url = "/files/synthetic/" + name
                c = http.client.HTTPConnection("127.0.0.1", srv.server_address[1], timeout=8)
                try:
                    c.request("GET", url, headers={"X-Token": s.TOKEN} if headers is None else headers)
                    r = c.getresponse()
                    return r.status, r.read(), r.getheader("Content-Type")
                finally:
                    c.close()

            surface = "build/jason/model_s.tex"
            self.assertEqual(get(surface), (200, (self.build / "model_s.tex").read_bytes(), "application/octet-stream"))
            self.assertIn("model_s.tex", self.lib.full("synthetic")["builds"]["jason"]["pictures"])
            for hdr in ({}, {"X-Token": "wrong"}, {"X-Token": s.TOKEN, "Origin": "https://untrusted.invalid"},
                        {"X-Token": s.TOKEN, "Host": "untrusted.invalid"}):
                self.assertEqual(get(surface, hdr)[0], 403)
            for path in ("build/jason/../../avatar.json", "build/jason/%2e%2e%5c%2e%2e%5cavatar.json", "build/jason/model_n.tex",
                         "build/jason.previous/model_s.tex", "build/jason/model_s.tex%00.png", "source.vrm", "preview-format.json"):
                self.assertEqual(get(path)[0], 404, path)
            with patch.object(s.runner, "start", side_effect=AssertionError("No Blender")), patch.object(s, "installer", side_effect=AssertionError("No installs")):
                (a / "preview.glb").write_bytes(b"old")
                unchanged = {p: p.read_bytes() for p in [a / "source.vrm", a / "avatar.json", self.build / "model_s.tex", self.build / "report.json"]}
                self.assertEqual(get("preview.glb", {})[0], 403)
                self.assertEqual((a / "preview.glb").read_bytes(), b"old")
                code, data, _ = get("preview.glb")
                self.assertEqual(code, 200)
                self.assertEqual(materials(data)[0]["normalTexture"]["index"], 1)
                with patch.object(self.lib, "vrm", side_effect=AssertionError("Already cached")):
                    self.assertEqual(get("preview.glb")[1], data)
                for p, old in unchanged.items():
                    self.assertEqual(p.read_bytes(), old)
        finally:
            srv.shutdown()
            srv.server_close()
            worker.join(3)

    def test_failed_source_preview_preserves_previous(self):
        path = self.avatar / "preview.glb"
        path.write_bytes(b"still the last good preview")
        with patch.object(self.s.Vrm, "write_copy", side_effect=OSError("test disk full")), self.assertRaises(self.s.Bad):
            self.lib.preview("synthetic")
        self.assertEqual(path.read_bytes(), b"still the last good preview")
        self.assertFalse((self.avatar / "preview-format.json").exists())
        self.assertFalse(list(self.avatar.glob(".preview-*")))

    def test_failed_conversion_start_releases_controls(self):
        conv = self.s.Converter()
        with patch.object(self.s.runner, "find_blender", return_value="not-real"), patch.object(self.s.runner, "start", side_effect=OSError("test launch failure")), self.assertRaises(self.s.Bad):
            conv.start("synthetic", "jason")
        self.assertFalse(conv.state["on"])
        self.assertTrue((self.build / "model_s.tex").exists())

    def test_local_publish_rolls_back_or_advances_the_snapshot(self):
        stage = self.build.with_name("jason.new")
        stage.mkdir()
        (stage / "report.json").write_text('{"ok":true,"new":true}')
        replace = os.replace
        def fail(a, b):
            if Path(a) == stage:
                raise OSError("test busy")
            return replace(a, b)
        with patch.object(os, "replace", fail), self.assertRaises(OSError):
            self.s.Converter.publish(str(stage))
        self.assertTrue((self.build / "model_s.tex").exists())
        self.assertTrue((stage / "report.json").exists())
        self.s.Converter.publish(str(stage))
        self.assertTrue(json.loads((self.build / "report.json").read_text())["new"])
        self.assertFalse(stage.exists())
        self.assertFalse(stage.with_name("jason.previous").exists())


if __name__ == "__main__":
    unittest.main()

