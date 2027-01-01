"""A VRM with a picture of its own (most exporters offer one) must import, whatever that picture is. No Blender, no network.
py test_thumbnail.py [real.vrm ...]    gives each of these a picture in a temporary copy and imports it"""
import base64, json, os, struct, sys, tempfile, unittest
from pathlib import Path

sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1]), str(Path(__file__).resolve().parents[1] / "engine")]
from test_preflight import glb
from test_rig_mapping import fixture

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
JPG = b"\xff\xd8\xff\xe0" + bytes(60)
REAL = [Path(f) for f in sys.argv[1:]]; del sys.argv[1:]


def put(js, binary, pic, how="ok"):
    """Adds the picture the way the two VRM versions do it."""
    binary = bytearray(binary); binary.extend(bytes(-len(binary) % 4))
    js.setdefault("images", []).append({"bufferView": len(js["bufferViews"]), "mimeType": "image/png"} if how != "outside" else {"uri": "thumb.png"})
    js["bufferViews"].append({"buffer": 0, "byteOffset": len(binary), "byteLength": len(pic)}); binary.extend(pic); js["buffers"][0]["byteLength"] = len(binary)
    i = len(js["images"]) - 1; e = js["extensions"]
    if "VRM" in e:
        js.setdefault("textures", []).append({"source": i}); e["VRM"].setdefault("meta", {})["texture"] = len(js["textures"]) - 1
    else: e["VRMC_vrm"].setdefault("meta", {})["thumbnailImage"] = i
    return glb(js, binary)


class Thumbnails(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(); self.addCleanup(t.cleanup); self.lib = Path(t.name); os.environ["STANDIN_LIBRARY"] = t.name
        import server
        self.old, server.LIB = server.LIB, t.name; self.addCleanup(setattr, server, "LIB", self.old); self.s = server

    def add(self, data, name):
        f = self.lib / "upload_x"; f.write_bytes(data); a = self.s.Library().add(str(f), name); d = self.lib / a["id"]
        self.assertTrue((d / "preview.glb").stat().st_size > 100); self.assertTrue((d / "avatar.json").is_file()); return d / "thumb.png"

    def test_every_kind(self):
        for v0 in (True, False):
            for what, pic, how, kept in (("png", PNG, "ok", True), ("jpg", JPG, "ok", False), ("odd", b"abc", "ok", False),
                                         ("file outside", PNG, "outside", False)):
                with self.subTest(vrm=0 if v0 else 1, what=what):
                    j, b, *_ = fixture(v0=v0); t = self.add(put(j, b, pic, how), f"{what} {v0}.vrm")
                    self.assertEqual(t.is_file(), kept)
                    if kept: self.assertEqual(t.read_bytes(), PNG)

    def test_real(self):
        for f in REAL:
            with self.subTest(f=f.name):
                raw = f.read_bytes(); n = struct.unpack_from("<I", raw, 12)[0]; t = self.add(put(json.loads(raw[20:20 + n]), raw[28 + n:], PNG), f.name); self.assertEqual(t.read_bytes(), PNG); print("ok", f.name)


if __name__ == "__main__": unittest.main()
