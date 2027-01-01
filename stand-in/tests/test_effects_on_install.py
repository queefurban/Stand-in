"""Install puts wind and wetness into the game by itself. Made-up game folder. py -I tests/test_effects_on_install.py"""
import hashlib, json, os, sys, tempfile, tomllib
from pathlib import Path
from unittest.mock import patch
A = Path(__file__).resolve().parents[1]; sys.path.insert(0, str(A / "engine"))
import gameplay_presets as gp, install
with tempfile.TemporaryDirectory(prefix="standin-fx-") as t:
    t = Path(t); models = t / "game/mods/models"; models.mkdir(parents=True); lib = t / "library/fox"; lib.mkdir(parents=True); (lib / "avatar.json").write_text('{"id":"fox"}')
    (models / "One.glb").write_bytes(b"one"); (models / "Two.glb").write_bytes(b"two"); sha = "1" * 64; (t / "b.json").write_text(json.dumps(dict(schema=1, builds={sha: 1})))
    i = install.Installer(str(t / "game"), str(t / "installs.json"), running=lambda: []); f = Path(i.toml); base = b'[mod]\r\nto = "glb:One.glb"\r\njason_to = "glb:Two.glb"\r\n'; f.write_bytes(base)
    i._save([dict(game=str(t / "game"), target="lucia", avatar="fox", value="glb:One.glb", files={"One.glb": hashlib.sha256(b"one").hexdigest()})]); mod = lambda: dict(sha=sha)
    with patch.object(gp, "BUILDS", t / "b.json"):
        assert "no verified" in gp.on_install(lib, "fox", "lucia", i, lambda: dict(sha="2" * 64)) and f.read_bytes() == base, "an unknown mod: a reason, nothing changed"
        assert gp.on_install(lib, "fox", "lucia", i, mod) is None
        r = tomllib.loads(f.read_text())["standin_preset_lucia"]; assert r["wind_enabled"] is True and r["wind_strength"] == 1 and r["wetness_strength"] == 1 and r["asset"] == "One.glb", r
        s = gp.snapshot(lib, "fox", "lucia", i, mod); gp.change(lib, "fox", dict(target="lucia", action="save", revision=s["revision"], values=dict(wind_enabled=False)), i, mod)
        assert gp.on_install(lib, "fox", "lucia", i, mod) is None; r = tomllib.loads(f.read_text())["standin_preset_lucia"]; assert r["wind_enabled"] is False and "wetness_strength" not in r, "own settings win"
        b = f.read_bytes(); assert gp.on_install(lib, "fox", "jason", i, mod) and f.read_bytes() == b, "a file Stand-In did not install: a reason, nothing changed"
builds = json.loads((A / "engine/gameplay_builds.json").read_text())["builds"]; mj = A.parent / "Avatar mod/mod.json"
if mj.exists(): assert json.loads(mj.read_text())["files"]["viper_model_replacement.dll"] in builds, "the mod of this release must be on the list"
print("ALL PASSED")
