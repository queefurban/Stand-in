"""Safe independent library clone tests. No real files or game paths."""
import os,sys,json,tempfile,hashlib
from pathlib import Path
import unittest
from unittest.mock import patch
sys.path[:0]=[str(Path(__file__).resolve().parents[1]/"engine"),str(Path(__file__).resolve().parent)]
import library_copy as lc,gameplay_presets as gp,feel_calibration,release_tools as rt
from test_preflight import triangle,glb
class Copy(unittest.TestCase):
    def setUp(self):
        self.t=tempfile.TemporaryDirectory();self.addCleanup(self.t.cleanup)
        r=Path(self.t.name);self.old=r/"old";self.new=r/"new";self.old.mkdir();self.new.mkdir()
        self.a=self.old/"avatar";self.a.mkdir();j,b=triangle();(self.a/"source.vrm").write_bytes(glb(j,b))
        self.avatar={"id":"avatar","name":"Fixture","added":1,"settings":{"target":"jason","options":{"normal_strength":.35}},"info":{}}
        (self.a/"avatar.json").write_text(json.dumps(self.avatar));(self.a/"gameplay-preset.json").write_text('{"schema":1,"roles":{"jason":{"wind_enabled":false,"native_face_gain":0.65}}}')
        for n in ("installs.json","running.json","config.json","mod.json"):(self.old/n).write_text('{"do_not_copy":true}')
    def req(self,sep=False):return lc.copy_avatars(self.new,self.old,{"confirm":True,"ids":["avatar"],"separate":sep})["results"][0]
    def test_exact_legacy_copy_and_no_stale_install_identity(self):
        before=lc.manifest(self.a)[0]
        self.assertEqual(self.req()["status"],"copied");self.assertEqual(lc.manifest(self.new/"avatar")[0],before);self.assertEqual(lc.manifest(self.a)[0],before)
        self.assertEqual(self.req()["status"],"already")
        for n in ("installs.json","running.json","config.json","mod.json"):self.assertFalse((self.new/n).exists())
        r=gp.snapshot(self.new/"avatar","avatar","jason",None,None)
        self.assertEqual(r["values"],{"wind_enabled":False,"native_face_gain":.65})
        self.assertTrue(r["recommended"]["wind_enabled"])
    def test_collision_keep_both_once(self):
        self.req();record=self.new/"avatar"/"avatar.json";modified=dict(self.avatar);modified["name"]="Local edit";record.write_text(json.dumps(modified))
        self.assertEqual(self.req()["status"],"conflict");c=self.req(True);self.assertEqual(c["status"],"copied");self.assertNotEqual(c["id"],"avatar")
        self.assertEqual(json.loads(record.read_text())["name"],"Local edit");self.assertEqual((self.new/c["id"]/"source.vrm").read_bytes(),(self.a/"source.vrm").read_bytes())
        self.assertEqual(self.req(True)["status"],"already")
    def test_denied_and_insufficient_space(self):
        with self.assertRaises(rt.ToolError):lc.copy_avatars(self.new,self.old,{"ids":["avatar"],"confirm":False})
        class Disk:free=0
        with patch.object(lc.shutil,"disk_usage",return_value=Disk()):self.assertEqual(self.req()["status"],"refused")
        self.assertFalse((self.new/"avatar").exists())
    def test_source_mutates_mid_copy_not_published(self):
        true=lc.shutil.copyfile
        def change(a,b):
            ret=true(a,b)
            if Path(a).name=="source.vrm":Path(a).write_bytes(b"different")
            return ret
        with patch.object(lc.shutil,"copyfile",side_effect=change):self.assertEqual(self.req()["status"],"refused")
        self.assertFalse((self.new/"avatar").exists())
    def test_invalid_record_paths_rejected(self):
        a=dict(self.avatar,textures={"0":{"color":"../../secret.png"}});(self.a/"avatar.json").write_text(json.dumps(a))
        self.assertEqual(self.req()["status"],"refused");self.assertFalse((self.new/"avatar").exists())
    def test_interrupted_source_restore_refused(self):
        p=self.a/"recovery221"/"jason";p.mkdir(parents=True);(p/"restore-in-progress.json").write_text("{}")
        self.assertEqual(self.req()["status"],"refused")
if __name__=="__main__":unittest.main()
