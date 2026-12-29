"""A synthetic VRM0/1 asset and MFAC regression suite: no game, real avatar, or Blender installation needed."""
import copy
import json
from pathlib import Path
import struct
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engine"))
from test_preflight import triangle, glb
from vrm_prep import Vrm
from small import faces
import numpy as np


class ExpressionAssets(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name)
        self.j,self.b = triangle()

    def morphs(self, names):
        m=self.j["meshes"][0]
        m["extras"]={"targetNames":names}
        m["primitives"][0]["targets"]=[]
        for i,_ in enumerate(names):
            raw=struct.pack("<9f",0,0,0,0,0,0,(i+1)*.002,(i+1)*-.001,0)
            self.b.extend(bytes((-len(self.b))%4))
            vs=self.j["bufferViews"]; ac=self.j["accessors"]
            vs.append({"buffer":0,"byteOffset":len(self.b),"byteLength":len(raw)});self.b.extend(raw)
            ac.append({"type":"VEC3","componentType":5126,"count":3,"bufferView":len(vs)-1})
            m["primitives"][0]["targets"].append({"POSITION":len(ac)-1})
        self.j["buffers"][0]["byteLength"]=len(self.b)
        return m

    def load(self):
        src=self.path/"a.vrm";src.write_bytes(glb(self.j,self.b));return Vrm(src)

    def exported(self,v,blender=False,express=True):
        p=self.path/"output.glb";v.write_copy(p,for_blender=blender,expression_preview=express)
        b=p.read_bytes();n=struct.unpack_from("<I",b,12)[0]
        return json.loads(b[20:20+n]), b[28+n:]

    def test_v1_authored_before_aliases_and_saved_neutral(self):
        m=self.morphs(["vrc.v_aa","FCL_MTH_O","Utterance","CustomMood","vrc.v_e","belt_size"])
        m["weights"]=[0,0,.2,0,0,.75]
        n=len(self.j["nodes"])-1
        self.j["extensions"]["VRMC_vrm"]["expressions"]={"preset":{
            "aa":{"morphTargetBinds":[{"node":n,"index":2,"weight":.7}]},
            "happy":{"morphTargetBinds":[{"node":n,"index":3,"weight":.4}]}}}
        v=self.load(); b=v.expression_preview_bindings()
        self.assertEqual(set(b),{"VisOpen","VisSpread","VisRound","happy"})
        self.assertEqual(b["VisOpen"][0][:2],(0,2));self.assertAlmostEqual(b["VisOpen"][0][2],.5)
        self.assertEqual(b["happy"],[(0,3,.4)])
        g,data=self.exported(v); mesh=g["meshes"][0]; order=[int(x.split("_")[1]) for x in mesh["extras"]["targetNames"]]
        self.assertEqual(mesh["weights"],[0]*len(order));self.assertNotIn(5,order)
        self.assertEqual(g["asset"]["extras"]["standinHumanoid"]["head"],2)
        self.assertAlmostEqual(mesh["extras"]["standinExpressions"]["VisOpen"][0][1],.5)
        self.assertEqual(order[mesh["extras"]["standinExpressions"]["VisOpen"][0][0]],2)
        p=mesh["primitives"][0];a=g["accessors"][p["attributes"]["POSITION"]];off=g["bufferViews"][a["bufferView"]]["byteOffset"]
        q=np.frombuffer(data,"<f4",9,off).reshape(-1,3)
        # The neutral mesh really contains BOTH saved offsets exactly once.
        np.testing.assert_allclose(q[2],[.2*.006+.75*.012,1-.2*.003-.75*.006,0],rtol=1e-6)
        plain,_=self.exported(v,express=False);self.assertNotIn("targets",plain["meshes"][0]["primitives"][0])

    def test_v0_weighted_preset_with_unnamed_target_and_group_name(self):
        self.morphs(["custom1","custom2","custom3","custom4"])
        v1=self.j["extensions"].pop("VRMC_vrm")
        names=v1["humanoid"]["humanBones"]
        self.j["extensions"]["VRM"]={"specVersion":"0.0","humanoid":{"humanBones":[{"bone":k,**v} for k,v in names.items()]},
            "blendShapeMaster":{"blendShapeGroups":[{"presetName":n,"name":"named" if i!=3 else "surprised",
             "binds":[{"mesh":0,"index":i,"weight":w}]} for i,(n,w) in enumerate([("a",35),("i",75),("u",48),("unknown",88)])]}}
        b=self.load().expression_preview_bindings()
        for i,(k,w) in enumerate([("VisOpen",.35),("VisSpread",.75),("VisRound",.48),("surprised",.88)]): self.assertEqual(b[k],[(0,i,w)])

    def test_name_aliases_and_positionless_primitive(self):
        m=self.morphs(["Vis_AH_Small","Vis_AH","Vis_EH_E","Vis_OH","EX_Smile","EX_Angry","EX_Sad","EX_Surprised","Vis_PP","Tail"])
        m["primitives"].append({k:copy.deepcopy(v) for k,v in m["primitives"][0].items() if k!="targets"})
        v=self.load()
        self.assertEqual(v.expression_preview_bindings()["VisOpen"],[(0,1,1)])
        self.assertEqual(set(v.expression_preview_bindings()),{"VisOpen","VisSpread","VisRound","happy","angry","sad","surprised"})
        self.assertTrue(all(n in [x[0] for x in v.face] for n in ("VisOpen","VisSpread","VisRound")))
        for blender in (False,True):
            g,_=self.exported(v,blender)
            m=g["meshes"][0]
            self.assertEqual(len(m["primitives"][0]["targets"]),len(m["primitives"][1]["targets"]))
            t=m["primitives"][1]["targets"][0]["POSITION"]
            self.assertNotIn("bufferView",g["accessors"][t])

    def test_invalid_partial_or_instanced_bind_never_fabricates_vowel(self):
        self.morphs(["vrc.v_sil","mouthopen","vrc.v_ff","viseme_ih","Unrelated"])
        n=len(self.j["nodes"])-1
        self.j["nodes"].append(copy.deepcopy(self.j["nodes"][n]))
        self.j["scenes"][0]["nodes"].append(n+1)
        self.j["extensions"]["VRMC_vrm"]["expressions"]={"preset":{"aa":{"morphTargetBinds":[
            {"node":-1,"index":2},{"node":900,"index":1},{"node":n,"index":-3},{"node":n,"index":4,"weight":12},
            {"node":n,"index":4,"weight":.8}]}}}
        v=self.load()
        self.assertNotIn("VisOpen",v.expression_preview_bindings())
        self.assertEqual(v.expression_preview_bindings(),{"VisSpread":[(0,3,1)]})
        self.assertFalse(any(n.startswith("Vis") for n,b,h in v.face))
        self.assertEqual(v.aa,[(0,1,1.0)]) # legacy named jaw fallback, not leaked node-only pose

    def test_empty_motion_does_not_advertise_and_falls_back_to_secondary(self):
        m=self.morphs(["vrc.v_e","vrc.v_ih","JawOpen","Funnel","FCE_Sad_L","vrc.v_pp"])
        idx=m["primitives"][0]["targets"][0]["POSITION"]
        a=self.j["accessors"][idx];a.pop("bufferView")
        self.assertEqual(self.load().expression_preview_bindings(),{"VisSpread":[(0,1,1.0)]})

    def test_mfac_prior_layers_alias_budget_and_sparse_fallback(self):
        def run(xs):
            n=len(xs[0][1]); p=self.path/"face.bin"
            num=faces(SimpleNamespace(P=np.zeros((n,3)),faces=xs),str(p),lambda _:None)
            if not num:return []
            buf=p.read_bytes();return [buf[24+12*i:36+12*i].rstrip(b"\0").decode() for i in range(num)]
        a=np.eye(3)*.01
        full=[("BlinkL",a*.4),("Funnel",a),("VisOpen",a*2),("VisSpread",a*3),("VisRound",a)]
        self.assertEqual(run(full),[k for k,_ in full])
        self.assertEqual(run(full[:-1]),["BlinkL","Funnel"])
        big=np.ones((60001,3))*.005; small=np.zeros_like(big);small[0]=.006
        self.assertEqual(run([("BlinkL",small),("VisOpen",big),("VisSpread",big*2),("VisRound",big*3)]),["BlinkL"])

    def test_job_hash_only_changes_for_compatible_active_mouths(self):
        import os
        from unittest.mock import patch
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
        with patch.dict(os.environ, {"STANDIN_LIBRARY":str(self.path)}):
            import server as app
            with patch.object(app,"LIB",str(self.path)):
                lib=app.Library();d=self.path/"a";d.mkdir()
                record={"id":"a","name":"example","added":0,"info":{"format":app.INFO_FORMAT},
                        "settings":{"target":"jason"},"textures":{},"marks":{}}
                (d/"avatar.json").write_text(json.dumps(record),encoding="utf8")
                a=lib.get("a"); a["info"]["found"]={"face":[]}
                def changed(): return lib.job(a,"jason")[1] != lib.job(a,"jason",legacy_face=True)[1]
                self.assertEqual(app.ENGINE,5);self.assertGreaterEqual(app.PREVIEW_FORMAT,3)
                self.assertFalse(changed())
                a["info"]["found"]["face"]=["VisOpen","VisSpread"]
                self.assertFalse(changed())
                a["info"]["found"]["face"].append("VisRound"); self.assertTrue(changed())
                a["settings"]["options"]["face"]=False;self.assertFalse(changed())
                a["info"]["found"]["viseme_jaw"]=True;self.assertTrue(changed())
                a["settings"]["options"]["jaw"]=False;self.assertFalse(changed())
                a["settings"]["options"].update(face=True,face_strength=0);self.assertFalse(changed())

    def test_component_fallback_clips_and_vrc_distinct_ee(self):
        import hashlib
        self.morphs(["Mouth_Lips_Smile","Mouth_Lips_Frown","Mouth_LipSnarl","Mouth_Open","Eyes_Lid_Open","Brow_Up",
            "Brow_Angry","Viseme_AH","Viseme_EE","Viseme_IH","Viseme_OH"])
        source=self.path/"source.vrm";source.write_bytes(glb(self.j,self.b))
        v=Vrm(source);b=v.expression_preview_bindings()
        self.assertEqual(b["VisSpread"],[(0,8,1.0)]) # descriptor's e is distinct from ih
        self.assertEqual(v._studio_pose_kinds["happy"],"components")
        self.assertEqual(v._studio_pose_kinds["angry"],"components")
        self.assertEqual(v._studio_pose_kinds["surprised"],"components")
        self.assertEqual(b["happy"],[(0,0,.65)])
        self.assertNotIn("relaxed",b)
        profile=self.path/"expression-mapping.json"
        pack={"format":1,"source_sha256":hashlib.sha256(source.read_bytes()).hexdigest(),"poses":{
            "happy":{"kind":"static_unity_clip","binds":[[0,0,"Mouth_Lips_Smile",.42],[0,4,"Eyes_Lid_Open",.3]]},
            "angry":{"kind":"static_unity_clip","binds":[[0,2,"Mouth_LipSnarl",.26],[0,6,"WRONG_SHAPE",.5]]},
            "sad":{"kind":"static_unity_clip","binds":[[0,1,"Mouth_Lips_Frown",5]]}}}
        profile.write_text(json.dumps(pack),encoding="utf8")
        v=Vrm(source);b=v.expression_preview_bindings()
        self.assertEqual(b["happy"],[(0,0,.42),(0,4,.3)])
        self.assertEqual(v._studio_pose_kinds["happy"],"clip")
        self.assertEqual(v._studio_pose_kinds["sad"],"components")
        self.assertEqual(v._studio_pose_kinds["angry"],"components")
        g,_=self.exported(v)
        mesh=g["meshes"][0]["extras"]
        self.assertEqual(mesh["standinExpressionKinds"]["happy"],"clip")
        self.assertEqual(mesh["standinExpressionKinds"]["angry"],"components")
        pack["source_sha256"]="0"*64;profile.write_text(json.dumps(pack),encoding="utf8")
        v=Vrm(source)
        self.assertEqual(v._studio_pose_kinds["happy"],"components")
        self.assertEqual(v.expression_preview_bindings()["happy"],[(0,0,.65)])

    def test_profile_cache_tracks_add_change_and_remove(self):
        import hashlib,os
        from unittest.mock import patch
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
        self.morphs(["Mouth_Lips_Smile"])
        with patch.dict(os.environ,{"STANDIN_LIBRARY":str(self.path)}):
            import server as app
            with patch.object(app,"LIB",str(self.path)):
                lib=app.Library()
                tmp=self.path/"temp.vrm"
                tmp.write_bytes(glb(self.j,self.b))
                a=lib.add(str(tmp),"source.vrm"); aid=a["id"]
                d=Path(lib.dir(aid));profile=d/"expression-mapping.json"
                def check(kind,want):
                    destination=Path(lib.preview(aid)); raw=destination.read_bytes();n=struct.unpack_from("<I",raw,12)[0]
                    g=json.loads(raw[20:20+n]);ex=g["meshes"][0]["extras"]
                    self.assertEqual(ex["standinExpressionKinds"]["happy"],kind)
                    self.assertAlmostEqual(ex["standinExpressions"]["happy"][0][1],want)
                    return hashlib.sha256(raw).hexdigest()
                start=check("components",.65)
                pack={"format":1,"source_sha256":hashlib.sha256((d/"source.vrm").read_bytes()).hexdigest(),"poses":{
                    "happy":{"kind":"static_unity_clip","binds":[[0,0,"Mouth_Lips_Smile",.3]]}}}
                profile.write_text(json.dumps(pack),encoding="utf8")
                first=check("clip",.3);self.assertNotEqual(first,start)
                pack["poses"]["happy"]["binds"][0][-1]=.8;profile.write_text(json.dumps(pack),encoding="utf8")
                self.assertNotEqual(check("clip",.8),first)
                profile.unlink();self.assertEqual(check("components",.65),start)

    def test_diverse_components_bilateral_or_missing_and_explicit_group_wins(self):
        names=["FT_MouthSmile_L","FT_MouthSmile_R","MouthFrownLeft","MouthFrownRight",
               "NoseSneerLeft","NoseSneerRight","BrowDownLeft","BrowDownRight","MouthOpen",
               "EyeWideLeft","EyeWideRight","BrowOuterUpLeft","BrowOuterUpRight","custom_happy"]
        self.morphs(names);v=self.load()
        got=v.expression_preview_bindings()
        self.assertEqual(set(got),{"happy","sad","angry","surprised"})
        self.assertEqual({i for _,i,_ in got["happy"]},{0,1})
        self.assertTrue({4,5,6,7}.issubset(i for _,i,_ in got["angry"]))
        self.assertTrue({8,9,10,11,12}.issubset(i for _,i,_ in got["surprised"]))
        n=len(self.j["nodes"])-1
        self.j["extensions"]["VRMC_vrm"]["expressions"]={"preset":{"happy":{"morphTargetBinds":[{"node":n,"index":13,"weight":.25}]}}}
        v=self.load();self.assertEqual(v.expression_preview_bindings()["happy"],[(0,13,.25)])
        self.assertEqual(v._studio_pose_kinds["happy"],"authored")

    def test_partial_semantic_matches_do_not_make_whole_moods(self):
        self.morphs(["FT_MouthSmile_L","Mouth_Frown_R","body_smile_size","Mouth_Open","Brow_Up","JawAngle","EyeWideLeft"])
        b=self.load().expression_preview_bindings()
        self.assertEqual(b,{}) # mouth alone isn't surprise, and no symmetrical smiles/frowns

    def test_native_face_aliases_match_semantics_and_dont_fabricate_channels(self):
        self.morphs(["Eyes_Blink_L","Eyes_Blink_R","Mouth_Lips_Smile_L","Mouth_Lips_Smile_R",
                     "Mouth_Lips_Frown","Mouth_LipsWide","Mouth_LipSnarl","Brow_Angry_L","Brow_Angry_R"])
        v=self.load();got={n for n,b,h in v.face}
        self.assertTrue({"BlinkL","BlinkR","SmileL","SmileR","FrownL","FrownR","StretchL","StretchR","BrowDownL","BrowDownR"}.issubset(got))
        self.assertFalse(got.intersection({"VisOpen","UpperUpL","Pucker","Funnel"}))
        f=v.summary()["found"];self.assertTrue(f["native_alias_blink"]);self.assertTrue(f["native_alias_face"])

if __name__=="__main__": unittest.main()
