"""Offline recovery/inspection regression. Builds and VRMs are synthetic and live in a temporary directory."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path[:0]=[str(Path(__file__).resolve().parents[1]/"engine"),str(Path(__file__).resolve().parent)]
import release_tools as rt
from test_preflight import triangle, glb

class ReleaseTools(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.base=Path(self.tmp.name)/"avatar";self.base.mkdir()
        self.active=self.base/"build"/"jason";self.active.mkdir(parents=True)
        j,b=triangle();(self.active/"model.glb").write_bytes(glb(j,b))
        self.setfile(b"first")
    def setfile(self,tag):
        (self.active/"sheet_n.tex").write_bytes(tag)
        (self.active/"report.json").write_text(json.dumps({"ok":True,"test":len(tag)}),encoding="utf8")
    def test_pin_byte_exact_displaced_undo_and_role_isolation(self):
        a=rt.inventory(self.active);k=rt.checkpoint(self.base,"jason")
        self.setfile(b"second version");b=rt.inventory(self.active)
        self.assertEqual(rt.entries(self.base,"lucia"),[])
        with self.assertRaises(rt.ToolError):rt.restore(self.base,"lucia",k)
        p=rt.restore(self.base,"jason",k)["previous"];self.assertEqual(rt.inventory(self.active),a)
        self.assertEqual(rt.restore(self.base,"jason",k),{"changed":False})
        rt.restore(self.base,"jason",p);self.assertEqual(rt.inventory(self.active),b)
    def test_corrupt_source_preserves_active_and_refuses_path_id(self):
        k=rt.checkpoint(self.base,"jason");self.setfile(b"untouched")
        (self.base/"recovery221"/"jason"/k/"files"/"sheet_n.tex").write_bytes(b"bad")
        for key in [k,"../other",None]:
            with self.assertRaises(rt.ToolError):rt.restore(self.base,"jason",key)
        self.assertEqual((self.active/"sheet_n.tex").read_bytes(),b"untouched")
        self.assertEqual(len(rt.entries(self.base,"jason")),1)
    def test_failure_after_rename_restores_prior_bytes(self):
        k=rt.checkpoint(self.base,"jason");self.setfile(b"second")
        true_rename=os.rename
        def exchange(x,y,*a,**kw):
            if Path(x).name.startswith(".swap-new-"):raise OSError("simulated held handle")
            return true_rename(x,y,*a,**kw)
        with patch.object(os,"rename",side_effect=exchange):
            with self.assertRaises(rt.ToolError):rt.restore(self.base,"jason",k)
        self.assertEqual((self.active/"sheet_n.tex").read_bytes(),b"second")
        rt.recover(self.base,"jason")
        self.assertEqual((self.active/"sheet_n.tex").read_bytes(),b"second")
    def test_interrupted_swap_reconciliation(self):
        k=rt.checkpoint(self.base,"jason");self.setfile(b"current")
        slot=(self.base/"recovery221"/"jason");token="2"*24
        rt.atomic_json(slot/"restore-in-progress.json",{"swap":token});self.active.rename(self.active.parent/(".swap-old-"+token))
        rt.recover(self.base,"jason")
        self.assertEqual((self.active/"sheet_n.tex").read_bytes(),b"current")
        self.assertTrue((slot/k/"files"/"report.json").is_file())
    def test_exact_source_even_same_size_timestamp_and_counts_only(self):
        p=self.base/"source.vrm";p.write_bytes(b"aaaa");t=p.stat();h=rt.digest(p)
        p.write_bytes(b"bbbb");os.utime(p,ns=(t.st_atime_ns,t.st_mtime_ns));h2=rt.digest(p)
        self.assertNotEqual(h,h2)
        self.assertEqual(rt.source_state({"source_sha256":h},h2),"stale")
        self.assertEqual(rt.source_state({},h2),"legacy-unverified")
        self.assertEqual(rt.source_state({},h2,h),"stale")
        info=dict(tris=456,name="PRIVATE-UNIQUE",found={},chains=[],parts=[],materials=[],preflight={"warnings":["PRIVATE-UNIQUE"],"info":{}})
        r=rt.doctor(info,"lucia",{});self.assertNotIn("PRIVATE-UNIQUE",json.dumps(r));self.assertEqual(r["estimate"]["single_rgba_atlas_mib"],64)
    def test_complete_snapshot_rejects_nested_unknown_and_disk_budget(self):
        (self.active/"nested").mkdir()
        with self.assertRaises(rt.ToolError):rt.checkpoint(self.base,"jason")
        (self.active/"nested").rmdir()
        class S:free=0
        with patch.object(rt.shutil,"disk_usage",return_value=S()):
            with self.assertRaises(rt.ToolError):rt.checkpoint(self.base,"jason")
        self.assertEqual(rt.entries(self.base,"jason"),[])
if __name__=="__main__":unittest.main()
