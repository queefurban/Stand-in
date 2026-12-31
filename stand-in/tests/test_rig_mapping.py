"""Synthetic pack-free VRM0/1, checked through the same Vrm class the UI/converter use."""
import copy
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"engine"))
import rig_mapping as rm
from vrm_prep import Vrm, VrmError
from test_preflight import triangle, glb


def fixture(v0=False, names=("vrc.v_aa","ee_custom","oo_custom","Smile","optional_custom")):
    j,b=triangle()
    nodes=j["nodes"]
    hm=j["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"]
    at={k:r["node"] for k,r in hm.items()}
    for n in nodes: n.pop("children",None)
    def link(parent,child):
        nodes[parent].setdefault("children",[]).append(child)
    link(at["hips"],at["spine"])
    extra=len(nodes); nodes.append({"name":"aux-01","translation":[0,.2,0]})
    link(at["spine"],extra);link(extra,at["head"])
    jaw=len(nodes);nodes.append({"name":"axle","translation":[.1,.1,0]})
    link(at["head"],jaw)
    for s in ("left","right"):
        a=extra
        for k in ("UpperArm","LowerArm","Hand"):
            link(a,at[s+k]); a=at[s+k]
        a=at["hips"]
        for k in ("UpperLeg","LowerLeg","Foot"):
            link(a,at[s+k]); a=at[s+k]
    joints=j["skins"][0]["joints"]
    joints.extend([extra,jaw])
    for i in range(3):
        b[j["bufferViews"][1]["byteOffset"]+i*4]=joints.index(jaw)
    # Repeated node labels are allowed; mapping is by node index, not display names.
    nodes[at["rightHand"]]["name"]=nodes[at["leftHand"]]["name"]='hand <&>'
    m=j["meshes"][0]; m["extras"]={"targetNames":list(names)}
    p=m["primitives"][0];p["targets"]=[]
    for i,_ in enumerate(names):
        b.extend(bytes(-len(b)%4))
        j["bufferViews"].append({"buffer":0,"byteOffset":len(b),"byteLength":36})
        b.extend(struct.pack("<9f",0,0,0,0,0,0,(i+1)/200,0,0))
        j["accessors"].append({"type":"VEC3","componentType":5126,"count":3,"bufferView":len(j["bufferViews"])-1})
        p["targets"].append({"POSITION":len(j["accessors"])-1})
    j["buffers"][0]["byteLength"]=len(b)
    if v0:
        j["extensions"]={"VRM":{"specVersion":"0.0","meta":{"title":"Synthetic"}, "humanoid":{"humanBones":[{"bone":k,"node":n} for k,n in at.items()]}}}
        j["extensionsUsed"]=["VRM"]
    return j,b,extra,jaw


class RigMaps(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.base=Path(self.tmp.name)
        self.source=self.base/"source.vrm"
        self.j,self.b,self.extra,self.jaw=fixture()
        self.write()

    def write(self):
        self.source.write_bytes(glb(self.j,self.b)); self.v=Vrm(self.source)

    def save(self, bones=None, poses=None):
        report=rm.report(self.v)
        payload=dict(source_sha256=report["source_sha256"],revision=report["revision"],bones=bones or {},poses=poses or {})
        rm.save(self.v,payload); self.v=Vrm(self.source)

    def output(self,blender=False):
        path=self.base/"out.glb"
        self.v.write_copy(path,for_blender=blender)
        data=path.read_bytes()
        return json.loads(data[20:20+struct.unpack_from("<I",data,12)[0]])

    def test_source_preview_and_converter_share_real_indices_and_shapes(self):
        before=self.source.read_bytes(); r=rm.report(self.v)
        self.assertEqual(r["revision"],"none")
        self.assertEqual(next(x for x in r["poses"] if x["key"]=="VisOpen")["source"],"Exact named shape")
        rows=lambda t,w=1: [dict(mesh=0,target=t,weight=w)]
        self.save({"chest":self.extra,"jaw":self.jaw},{"VisOpen":rows(4,.7),"VisSpread":rows(1,.6),"VisRound":rows(2,.4)})
        r=rm.report(self.v)
        self.assertNotEqual(r["revision"],"none")
        self.assertEqual(next(x for x in r["roles"] if x["key"]=="jaw")["source"],"User override")
        self.assertEqual(self.v.aa,[(0,4,.7)])
        self.assertEqual(self.v.jaw(),self.jaw)
        self.assertTrue(set(rm.MOUTH).issubset(n for n,bs,h in self.v.face))
        g=self.output()
        self.assertEqual(g["asset"]["extras"]["standinHumanoid"]["chest"],self.extra)
        self.assertEqual(g["asset"]["extras"]["standinPreviewLegs"]["left"],[self.v.human["left"+k] for k in ("UpperLeg","LowerLeg","Foot")])
        self.assertEqual(g["meshes"][0]["extras"]["standinExpressionKinds"]["VisOpen"],"mapped")
        bg=self.output(True); self.assertIn("k0004",bg["meshes"][0]["extras"]["targetNames"])
        self.assertNotIn("extras",bg["asset"])
        self.assertEqual(before,self.source.read_bytes())
        self.assertIsNotNone(rm.conversion_stamp(rm.load(self.source),{}))
        self.assertEqual(rm.report(Vrm(self.source,rig_profile=None))["overrides"],{"bones":{},"poses":{}})
        frozen=rm.load(self.source)
        rm.save(self.v,{"source_sha256":r["source_sha256"],"revision":r["revision"],"reset":True})
        self.assertIsNone(rm.load(self.source)); self.assertNotIn("chest",Vrm(self.source).human)
        self.assertEqual(Vrm(self.source,rig_profile=frozen).human["chest"],self.extra)
        self.assertEqual(before,self.source.read_bytes())

    def test_zero_source_pose_and_hash_bound_revision(self):
        self.save(poses={"happy":[dict(mesh=0,target=3,weight=.55)]})
        r=rm.report(self.v); unchanged=(self.base/rm.FILE).read_bytes()
        self.assertIsNone(rm.conversion_stamp(rm.load(self.source),{}))
        with self.assertRaisesRegex(rm.MappingError,"changed"):
            rm.save(self.v,dict(source_sha256=r["source_sha256"],revision="none",reset=True))
        with self.assertRaisesRegex(rm.MappingError,"source changed"):
            rm.save(self.v,dict(source_sha256="0"*64,revision=r["revision"],reset=True))
        self.assertEqual(unchanged,(self.base/rm.FILE).read_bytes())
        self.j["asset"]["generator"]="Another exporter";self.write()
        self.assertFalse(self.v._rig_profile)
        self.assertIsNone(rm.stamp(self.source))
        self.assertTrue(any("does not match" in w for w in rm.report(self.v)["warnings"]))
        with self.assertRaisesRegex(VrmError,"different source"):Vrm(self.source,rig_profile=json.loads(unchanged))

    def test_saves_refuse_unsafe_or_ambiguous_assignments(self):
        rows=lambda t,w:[dict(mesh=0,target=t,weight=w)]
        at=self.v.human
        for label,b,p in [
                ("invalid node",{"jaw":999},{}),("bool node",{"jaw":True},{}),
                ("duplicate role",{"chest":at["head"]},{}),("bad hierarchy",{"jaw":self.extra},{}),
                ("nonskin",{"jaw":len(self.j["nodes"])-3},{}),("unweighted",{"spine":at["rightHand"]},{}),
                ("unknown role",{"ww":self.jaw},{}),("bad shape",{},{"happy":rows(-1,.5)}),("bool",{},{"angry":rows(True,1)}),
                ("nonfinite",{},{"angry":rows(2,float("nan"))}),("strength",{},{"angry":rows(2,1.1)}),
                ("dup binds",{},{"happy":rows(0,.5)*2}),("zero weight",{},{"happy":rows(2,0)}),
                ("duplicate speech",{},{"VisOpen":rows(1,.5),"VisSpread":rows(1,.5)})]:
            with self.subTest(label=label), self.assertRaises(rm.MappingError): self.save(b,p)
        self.assertFalse((self.base/rm.FILE).exists())
        self.j["meshes"][0]["weights"]=[0,.5,0,0,0];self.write()
        with self.assertRaisesRegex(rm.MappingError,"neutral"):self.save(poses={"VisOpen":rows(1,.25)})
        ai=self.j["meshes"][0]["primitives"][0]["targets"][2]["POSITION"]
        self.j["accessors"][ai].pop("bufferView");self.write()
        with self.assertRaisesRegex(rm.MappingError,"no visible"):self.save(poses={"VisOpen":rows(2,.75)})
        n=next(n for n,x in enumerate(self.j["nodes"]) if "mesh" in x)
        self.j["nodes"].append(copy.deepcopy(self.j["nodes"][n]));self.j["scenes"][0]["nodes"].append(len(self.j["nodes"])-1);self.write()
        self.assertEqual(rm.report(self.v)["targets"],[])
        with self.assertRaisesRegex(rm.MappingError,"instance"):self.save(poses={"VisOpen":rows(1,.75)})

    def test_vrm0_repeat_names_and_thumbnail_side_effects(self):
        self.j,self.b,self.extra,self.jaw=fixture(v0=True)
        self.write()
        before=self.source.read_bytes()
        r=rm.report(self.v);self.assertGreaterEqual(len([x for x in r["joints"] if x["name"]=='hand <&>']),2)
        self.save({"jaw":self.jaw});self.assertEqual(self.v.human["jaw"],self.jaw)
        self.assertEqual(self.output()["asset"]["extras"]["standinHumanoid"]["jaw"],self.jaw)
        self.assertEqual(before,self.source.read_bytes())
        with self.assertRaises(rm.MappingError):self.save({"jaw":len(self.v.nodes)-1}) # generated VRM0 orientation node

    def test_limited_conversion_invalidation(self):
        rows=lambda t:[dict(mesh=0,target=t,weight=.8)]
        self.save(poses={"VisSpread":rows(2)})
        p=rm.load(self.source)
        self.assertIsNone(rm.conversion_stamp(p,dict(face=False,jaw=True)))
        self.assertIsNotNone(rm.conversion_stamp(p,dict(face=True)))
        self.save(poses={"VisOpen":rows(2)})
        p=rm.load(self.source)
        self.assertIsNone(rm.conversion_stamp(p,dict(face=False,jaw=False)))
        self.assertIsNotNone(rm.conversion_stamp(p,dict(face=False,jaw=True)))
        self.save({"jaw":self.jaw});self.assertIsNotNone(rm.conversion_stamp(rm.load(self.source),{}))

    def test_stale_local_file_does_not_poison_original_or_evaluate_paths(self):
        external=self.base/"unrelated.txt";external.write_text("untouched")
        raw=dict(format=1,source_sha256=rm.source_hash(self.source),bones={"jaw":self.extra},poses={})
        (self.base/rm.FILE).write_text(json.dumps(raw))
        v=Vrm(self.source)
        self.assertFalse(v._rig_profile)
        self.assertIn("ignored"," ".join(rm.report(v)["warnings"]))
        with self.assertRaises(VrmError): Vrm(self.source,rig_profile=raw)
        r=rm.report(v)
        with self.assertRaisesRegex(rm.MappingError,"unknown"):rm.save(v,dict(source_sha256=r["source_sha256"],revision=r["revision"],path=str(external),reset=True))
        self.assertEqual(external.read_text(),"untouched")
        rm.save(v,dict(source_sha256=r["source_sha256"],revision=r["revision"],reset=True))
        self.assertFalse((self.base/rm.FILE).exists())

    def test_authored_group_precedes_named_alias_until_selected(self):
        n=next(i for i,x in enumerate(self.j["nodes"]) if "mesh" in x)
        self.j["extensions"]["VRMC_vrm"]["expressions"]={"preset":{"aa":{"morphTargetBinds":[{"node":n,"index":2,"weight":.55}]}}};self.write()
        r=next(x for x in rm.report(self.v)["poses"] if x["key"]=="VisOpen");self.assertEqual(r["source"],"VRM expression group")
        self.assertEqual(r["bindings"][0]["target"],2)
        self.save(poses={"VisOpen":[dict(mesh=0,target=4,weight=.75)]})
        self.assertEqual(self.v.aa,[(0,4,.75)])
        self.save();self.assertEqual(self.v.aa,[(0,2,.55)])


if __name__=="__main__": unittest.main()

