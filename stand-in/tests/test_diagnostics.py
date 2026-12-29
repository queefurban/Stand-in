"""Offline diagnostics acceptance cases. No game, launcher, network, or user files needed."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engine"))
import diagnostics as d
import install

A = {"lucia": "private_avatar.glb", "jason": "secret.glb"}
HEADER = "[ 0.0] VIper 0.2.27-beta.1 running viper-model-replacement 2.1.2, game timestamp 0x123456AB"
TICK = "[ 12.0] long tick: 20.1 ms, parts (ms): 18; the log took 2.3 ms; 17 memory queries took 6.5 ms"
def event(n, who, status, reason="native_install", name=None):
    return f"[ {n:.1f}] SI_DIAG " + (f"target={who} " if who else "") + f"status={status} reason={reason} file=" + json.dumps(name or A[who])
def parse(lines, a=A):
    return d.parse_session(lines, a)

class DiagnosticsTest(unittest.TestCase):
    def test_interleaved_attempts_then_fallback(self):
        r=parse([HEADER,event(1,"jason","attempt"),event(2,"lucia","attempt"),event(3,"jason","on"),
                 event(4,"lucia","refused","outfit_not_ready"),event(5,"lucia","waiting","scene_retry"),
                 event(6,"lucia","fallback","outfit_changed"),TICK,TICK])
        self.assertEqual(r["characters"]["jason"]["last_success"],3.)
        self.assertEqual(r["characters"]["lucia"],dict(status="fallback",reason="outfit_changed",at=6.,last_success=None))
        self.assertEqual(r["timing"]["median_ms"],20.1)
        self.assertEqual(r["timing"]["memory_queries"],34)
        self.assertEqual(r["versions"]["viper"],"0.2.27-beta.1")
    def test_restore_after_success(self):
        for reason in ("restore","streaming_drop"):
            a=parse([event(3,"jason","on"),event(9,None,"restored",reason,A["jason"])])["characters"]
            self.assertEqual((a["jason"]["status"],a["jason"]["last_success"],a["lucia"]["status"]),("restored",3.,"unseen"))
    def test_shared_manual_file_requires_identity(self):
        a=dict.fromkeys(A,"Shared.glb")
        lines=["[ 1.0] model-replacement: 'Shared.glb' is built into the character's own mesh",
               event(2,"jason","on",name="Shared.glb")]
        self.assertEqual(parse(lines,a)["characters"]["lucia"]["status"],"unseen")
        r=parse(lines+[event(3,None,"restored","restore","Shared.glb")],a)["characters"]
        self.assertEqual([r[t]["status"] for t in a],["unknown","unknown"])
        self.assertEqual(r["jason"]["last_success"],2.)
    def test_legacy_refusal_never_blames_last_springs(self):
        r=parse([r"[ 0.1] model-replacement: springs 32 bytes from C:\private\private_avatar_springs.bin",
                 r"[ 0.2] model-replacement: springs 32 bytes from C:\private\secret_springs.bin",
                 "[ 0.3] native_mesh: swap refused (something)",
                 "[ 0.4] model-replacement: 'private_avatar.glb' is built into the character's own mesh"])
        self.assertEqual(r["unattributed_refusals"],1)
        self.assertEqual((r["characters"]["jason"]["status"],r["characters"]["lucia"]["status"]),("waiting","on"))
    def test_manual_missing_legacy_fallback(self):
        r=parse(["[ 1.1] model-replacement: no avatar 'SECRET.GLB' in mods\\models, that character stays the original",
                 "[ 1.2] model-replacement: 'private_avatar.glb' can't be built; drawn by the overlay renderer instead"])
        self.assertEqual((r["characters"]["jason"]["status"],r["characters"]["lucia"]["status"]),("missing","fallback"))
    def test_other_target_not_reported_as_a_lead(self):
        r=parse([event(1,"other","on",name=A["lucia"]),
                 "[ 1.1] model-replacement: 'private_avatar.glb' is built into the character's own mesh"])
        self.assertEqual(r["characters"]["lucia"]["status"],"unseen")
    def test_appended_sessions_reset(self):
        r=parse([HEADER,event(1,"jason","on"),TICK,HEADER,event(2,"lucia","attempt")])
        self.assertEqual(r["characters"]["jason"]["status"],"unseen")
        self.assertEqual(r["timing"]["long_ticks"],0)
    def test_malformed_and_private_data_not_exported(self):
        r=parse(["[ 1.1] SI_DIAG target=lucia status=on reason=x file=<private text>",
                 event(2,"lucia","refused","privatereason"),TICK.replace("20.1","....")])
        self.assertIsNone(r["characters"]["lucia"]["reason"])
        self.assertEqual(r["timing"]["long_ticks"],0)
        self.assertNotRegex(json.dumps(r),"private|secret|C:\\\\")
        self.assertIsNone(d.safe_version("1.2.3-privateusername"))
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name); self.lib=self.root/"library"; self.lib.mkdir()
        game=self.root/"game"; mods=game/"mods"; self.models=mods/"models"; self.models.mkdir(parents=True)
        self.i=install.Installer(str(game),str(self.lib/"installs.json"),running=lambda:[])
        self.toml=mods/install.TOML; self.log=mods/install.MODLOG
        self.toml.write_text('[mod]\nto = "glb:private_avatar.glb"\njason_to = "glb:secret.glb"\n',encoding="utf8")
        self.mod=dict(found=True,version="2.1.2-private",lacks=False,can=["cloth","status212","private"])
    def snap(self):
        return d.snapshot(self.i,self.mod,"2.1.2",10,str(self.lib))
    def test_manual_stale_and_bounded_log(self):
        a=self.snap()["characters"]
        self.assertEqual((a["jason"]["assignment"],a["jason"]["required_missing"],a["lucia"]["observation"]["status"]),("manual",1,"no_log"))
        self.log.write_text(event(2,"lucia","on"),encoding="utf8")
        os.utime(self.log,(100,100)); os.utime(self.toml,(101,101))
        self.assertEqual(self.snap()["characters"]["lucia"]["observation"]["status"],"stale")
        os.utime(self.log,(102,102))
        with patch.object(d,"MAX_LOG_BYTES",12):
            r=self.snap()
        self.assertTrue(r["session"]["truncated"])
        self.assertEqual(r["characters"]["lucia"]["observation"]["status"],"unknown")
    def test_hash_counts_and_redaction(self):
        file=A["lucia"]; stem="private_avatar"
        h=hashlib.sha256(b"original").hexdigest()
        files={stem+s:h for s in (".glb",".tex","_s.tex")}
        (self.models/file).write_bytes(b"changed"); (self.models/(stem+".tex")).write_bytes(b"original")
        self.i._save([dict(target="lucia",game=self.i.game,value="glb:"+file,avatar=stem,before="glb:none.glb",files=files,build=123)])
        r=self.snap(); c=r["characters"]["lucia"]
        self.assertEqual((c["required_missing"],c["changed"],c["missing_optional"]),(0,1,1))
        self.assertIsNone(r["mod"]["version"])
        self.assertEqual(r["mod"]["features"],["cloth","status212"])
        self.assertNotRegex(json.dumps(r),"private|secret|library|[A-Za-z]:\\\\")
        (self.models/(stem+".tex")).unlink()
        self.assertEqual(self.snap()["characters"]["lucia"]["required_missing"],1)
        for bad in ({},{"../unrelated.tex":h},dict(files,**{"private_avatar.foo":h}),dict(files,**{file:"invalid"})):
            record=self.i._all(); record[0]["files"]=bad; self.i._save(record)
            self.assertIsNone(self.snap()["characters"]["lucia"]["changed"])
    def test_original_and_unknown_manual_path_not_checked(self):
        for value,kind in (("glb:none.glb","original"),("glb:../secret.glb","manual"),("game:JASON","manual"),("glb:NUL.glb","manual"),("glb:first.glb|second.glb","manual")):
            c=d.check_files(self.i,"jason",dict(value=value,file=value.split(":",1)[1],ours=False),[])
            self.assertEqual(c["assignment"],kind); self.assertIsNone(c["required_missing"])
    def test_no_game_no_leak(self):
        r=d.snapshot(None,self.mod,"2.1.2",10,str(self.lib)); self.assertFalse(r["game_found"])
        self.assertNotRegex(json.dumps(r),"private|secret")

if __name__ == "__main__":
    unittest.main(verbosity=2)
