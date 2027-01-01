"""Offline authored hard-vs-smooth normal groups; no Blender or game required."""
import copy
from pathlib import Path
import struct
import sys
import tempfile
import unittest
import numpy as np

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"engine"))
from normal_groups import crease_pairs,source_has_creases
from test_preflight import triangle,glb
from vrm_prep import Vrm

P=np.array([[0,0,0],[1,0,0],[0,1,0],[0,0,0],[1,0,0],[0,-1,0]],float)
T=np.array([[0,1,2],[3,5,4]])
N=np.array([[0,0,1]]*3+[[0,0,-1]]*3,float)
def pairs(P,T,N):
    n=T.size
    return crease_pairs(P,T.ravel(),np.arange(n).reshape(-1,3)[:,[1,2,0]].ravel(),N,
                        np.repeat(np.arange(len(T)),3))

class Creases(unittest.TestCase):
    def test_split_opposite_preserved_smooth_uv_not_marked(self):
        self.assertEqual(len(pairs(P,T,N)),1)
        self.assertEqual(len(pairs(P,T,np.repeat([[0.,0.,1.]],6,axis=0))),0)
        nq=N.copy();nq[3:]=[.1,0,np.sqrt(.99)]
        self.assertEqual(len(pairs(P,T,nq)),0)
    def test_facing_edge_endpoint_orientation(self):
        # Reversed winding swaps endpoint indices; dot test should still compare the right corners.
        n0=np.array([[0,0,1],[1,0,0],[0,1,0],[0,0,1],[0,1,0],[1,0,0]],float)
        self.assertEqual(len(pairs(P,T,n0)),0)
        n0[5]=[-1,0,0]
        self.assertEqual(len(pairs(P,T,n0)),1)
    def test_four_incident_overlay_and_degenerate_dont_invent_crease(self):
        self.assertEqual(len(pairs(np.tile(P,(2,1)),np.concatenate([T,T+6]),np.tile(N,(2,1)))),0)
        bad=N.copy();bad[0]=np.nan
        self.assertEqual(len(pairs(P,T,bad)),0)
    def test_source_detection_across_primitive_seam(self):
        j,b=triangle()
        a=j["meshes"][0]["primitives"][0];p2=copy.deepcopy(a)
        def accessor(raw,typ,count):
            b.extend(bytes((-len(b))%4));v=j["bufferViews"];a=j["accessors"]
            v.append({"buffer":0,"byteOffset":len(b),"byteLength":len(raw)});b.extend(raw)
            a.append({"bufferView":len(v)-1,"componentType":5126,"type":typ,"count":count})
            return len(a)-1
        a["attributes"]["POSITION"]=accessor(P[:3].astype("<f4").tobytes(),"VEC3",3)
        a["attributes"]["NORMAL"]=accessor(N[:3].astype("<f4").tobytes(),"VEC3",3)
        p2["attributes"]["POSITION"]=accessor(P[[3,5,4]].astype("<f4").tobytes(),"VEC3",3)
        p2["attributes"]["NORMAL"]=accessor(N[3:].astype("<f4").tobytes(),"VEC3",3)
        j["meshes"][0]["primitives"]=[a,p2]
        j["buffers"][0]["byteLength"]=len(b)
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"fixture.vrm";p.write_bytes(glb(j,b));v=Vrm(p)
            self.assertTrue(source_has_creases(v));self.assertTrue(v.summary()["found"]["authored_crease_groups"])
            p2["attributes"]["NORMAL"]=a["attributes"]["NORMAL"]
            p.write_bytes(glb(j,b));v=Vrm(p)
            self.assertFalse(source_has_creases(v))
    def test_conversion_fingerprint_scoped_preserves_other_avatar_builds(self):
        import json,os
        from unittest.mock import patch
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ,{"STANDIN_LIBRARY":temp}):
            import server as app
            with patch.object(app,"LIB",temp):
                lib=app.Library();d=Path(temp)/"sample";d.mkdir()
                record={"id":"sample","name":"sample","added":0,"info":{"format":app.INFO_FORMAT,"found":{}},
                        "settings":{"target":"jason"},"textures":{},"marks":{}}
                (d/"avatar.json").write_text(json.dumps(record),encoding="utf8")
                a=lib.get("sample");old=lib.job(a,"jason",legacy_crease=True)[1]
                self.assertEqual(lib.job(a,"jason")[1],old)
                a["info"]["found"]["authored_crease_groups"]=True;lib.put(a)
                new=lib.job(a,"jason")[1];self.assertNotEqual(new,old)
                self.assertEqual(lib.job(a,"jason",legacy_crease=True)[1],old)
                build=d/"build"/"jason";build.mkdir(parents=True)
                (build/"report.json").write_text(json.dumps(dict(ok=True,mark=old,engine=app.ENGINE)),encoding="utf8")
                status=lib.full("sample")["builds"]["jason"]
                self.assertFalse(status["current"]);self.assertTrue(status["engine_old"])
                self.assertEqual(app.ENGINE,7)

if __name__=="__main__":unittest.main()
