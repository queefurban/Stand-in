"""Fault injection for paired app/mod rollback without a real game or network."""
import sys,json,tempfile,hashlib
from pathlib import Path
import unittest
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"engine"))
import selfupdate as su,mod
class Native(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);r=Path(self.tmp.name)
        self.app=r/"app";self.app.mkdir();self.lib=r/"lib";self.lib.mkdir();self.mods=r/"mods";self.mods.mkdir()
        self.m=mod.Mod(str(self.app),str(self.lib),lambda:None,folder=str(self.mods))
        self.dll=Path(self.m.path);self.rec=Path(self.m.record);self.dll.write_bytes(b"old dll");self.rec.write_bytes(b'[{"legacy":"record"}]')
        self.after=hashlib.sha256(b"new dll").hexdigest()
    def test_partial_mod_write_after_app_swap_rolls_back_both(self):
        n=su.NativeCheckpoint(self.m,str(self.lib/"backup"),self.after)
        previous=self.rec.read_bytes();self.dll.write_bytes(b"new dll");self.rec.write_bytes(b'[{"new":"history"}]')
        app=type("Fake",(),{"back":lambda s:setattr(s,"done",True)})()
        su.CombinedSwap(app,n).back()
        self.assertEqual(self.dll.read_bytes(),b"old dll");self.assertEqual(self.rec.read_bytes(),previous);self.assertTrue(app.done)
    def test_unknown_concurrent_dll_not_overwritten(self):
        n=su.NativeCheckpoint(self.m,str(self.lib/"backup"),self.after);self.dll.write_bytes(b"outside edit")
        app=type("Fake",(),{"back":lambda s:setattr(s,"done",True)})()
        with self.assertRaises(Exception):su.CombinedSwap(app,n).back()
        self.assertEqual(self.dll.read_bytes(),b"outside edit");self.assertTrue(app.done)
    def test_added_record_removed_on_rollback(self):
        self.rec.unlink();n=su.NativeCheckpoint(self.m,str(self.lib/"backup"),self.after);self.dll.write_bytes(b"new dll");self.rec.write_bytes(b"new")
        n.back();self.assertEqual(self.dll.read_bytes(),b"old dll");self.assertFalse(self.rec.exists())
if __name__=="__main__":unittest.main()
