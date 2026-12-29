"""Check per-avatar options against a temporary library, never the installed game."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

class NormalSettingTests(unittest.TestCase):
    def test_persistence_defaults_and_build_invalidation(self):
        with tempfile.TemporaryDirectory() as temp:
            from unittest.mock import patch
            with patch.dict(os.environ, {"STANDIN_LIBRARY": temp}):
                import server
                with patch.object(server, "LIB", temp):
                    lib = server.Library()
                    for name in ("first", "other"):
                        d = Path(temp, name)
                        d.mkdir()
                        # A record without options represents an avatar saved by an older version.
                        (d / "avatar.json").write_text(json.dumps(dict(
                            id=name, name=name, added=0, info=dict(format=server.INFO_FORMAT, parts=[], materials=[], chains=[]),
                            settings=dict(target="jason"), textures={}, marks={})), encoding="utf-8")
                    def legacy_mark(j, a):
                        mark = {k: v for k, v in j.items() if k not in ("vrm", "skeleton", "name", "swing_from")}
                        mark.update(files=a.get("marks", {}), swing=bool(a.get("swing_from")), engine=server.ENGINE)
                        mark["options"] = {k: v for k, v in j["options"].items() if not k.startswith("portrait_")}
                        return hashlib.sha256(json.dumps(mark, sort_keys=True).encode()).hexdigest()[:16]

                    before = lib.get("first")
                    self.assertEqual(before["settings"]["options"]["normal_strength"], 1)
                    job, mark = lib.job(before, "jason")
                    self.assertEqual(job["options"]["normal_strength"], 1)
                    self.assertEqual(mark, legacy_mark(job, before))
                    for value in (0, .5, 1, 2):
                        lib.settings("first", {"options": {"normal_strength": value}})
                        reopened = server.Library().get("first")
                        job, newmark = lib.job(reopened, "jason")
                        self.assertEqual(job["options"]["normal_strength"], value)
                        self.assertEqual(lib.get("other")["settings"]["options"]["normal_strength"], 1)
                        if value != 1:
                            self.assertNotEqual(mark, newmark)
                            self.assertNotEqual(legacy_mark(job, reopened), newmark)
                        else:
                            self.assertEqual(legacy_mark(job, reopened), newmark)
                        build = Path(temp, "first", "build", "jason")
                        build.mkdir(parents=True, exist_ok=True)
                        record = dict(ok=True, mark=legacy_mark(job, reopened), engine=server.ENGINE)
                        (build / "report.json").write_text(json.dumps(record), encoding="utf-8")
                        self.assertEqual(lib.full("first")["builds"]["jason"]["current"], value == 1)
                        record["mark"] = newmark
                        (build / "report.json").write_text(json.dumps(record), encoding="utf-8")
                        self.assertTrue(lib.full("first")["builds"]["jason"]["current"])
                    for value, expected in ((-5, 0), (10, 2), ("bad", 2), (False, 2)):
                        a = lib.settings("first", {"options": {"normal_strength": value}})
                        self.assertEqual(a["settings"]["options"]["normal_strength"], expected)

if __name__ == "__main__":
    unittest.main()
