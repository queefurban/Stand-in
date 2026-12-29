"""Source-authored mouth poses and geometric emotion presets. No audio/phoneme classifier.
Mesh indices refer to the original glTF, never to the order of a destination export."""
import hashlib
import json
import math
from pathlib import Path
import re
from functools import lru_cache

import numpy as np

MOUTH = ("VisOpen", "VisSpread", "VisRound")
# A fallback is tried only if the preceding vowel is missing over the whole avatar.
POSES = {
    "VisOpen": [(("aa", "a"), ("vrc.v_aa", "v_aa", "viseme_aa", "viseme_ah", "vis_ah", "fcl_mth_a", "あ"))],
    "VisSpread": [(("ee", "e"), ("vrc.v_e", "v_e", "viseme_e", "viseme_ee", "vis_eh_e", "fcl_mth_e", "え")),
                  (("ih", "i"), ("vrc.v_ih", "v_ih", "viseme_ih", "vis_ee_ih", "fcl_mth_i", "い"))],
    "VisRound": [(("oh", "o"), ("vrc.v_oh", "v_oh", "viseme_oh", "vis_oh", "fcl_mth_o", "お")),
                 (("ou", "u"), ("vrc.v_ou", "v_ou", "viseme_ou", "vis_ou", "fcl_mth_u", "う"))],
    "happy": [(("happy", "joy"), ("happy", "joy", "ex_smile", "normal_smile", "fcl_all_joy"))],
    "angry": [(("angry",), ("angry", "ex_angry", "fcl_all_angry"))],
    "sad": [(("sad", "sorrow"), ("sad", "sorrow", "ex_sad", "fcl_all_sorrow"))],
    "relaxed": [(("relaxed", "fun"), ("relaxed", "fun", "fcl_all_fun", "fcl_all_relaxed"))],
    "surprised": [(("surprised", "surprise"), ("surprised", "surprise", "ex_surprised", "fcl_all_surprised"))],
}


# Semantic groups across VRChat/VRoid, ARKit, SRanipal and Unified Expressions exports.
# Each tuple is whole-face/whole-mouth aliases, then aliases containing a bilateral side marker.
# If only one side exists, it cannot establish a symmetric mood by itself. Whole shape wins over
# L/R alternatives on the same mesh. Never use shape-name substring matches.
ROLES={
    "smile": (("mouth_lips_smile","mouth_smile","mouth_corner_pull","lip_corner_puller","smile"),
              ("mouth_lips_smile#","mouth_smile#","mouth_corner_pull#","lip_corner_puller#","smile#")),
    "frown": (("mouth_lips_frown","mouth_frown","mouth_sad","frown"),
              ("mouth_lips_frown#","mouth_frown#","mouth_sad#","lip_corner_depressor#","frown#")),
    "snarl": (("mouth_lip_snarl","mouth_snarl","lip_snarl","snarl"),("mouth_lip_snarl#","mouth_snarl#","lip_snarl#")),
    "sneer": (("nose_snarl","nose_sneer"),("nose_snarl#","nose_sneer#")),
    "brow_angry": (("brow_angry","brows_angry","brow_down","brows_down"),("brow_angry#","brow_down#","brow_lowerer#")),
    "brow_sad": (("brow_sad","brows_sad","brow_inner_up","brow_worried"),("brow_sad#","brow_inner_up#","inner_brow_raiser#")),
    "eye_angry": (("eyes_angry","eye_angry","eye_squint","eyes_squint"),("eyes_angry#","eye_angry#","eye_squint#","eyes_squint#","lid_tightener#")),
    "eye_sad": (("eyes_sad","eye_sad"),("eyes_sad#","eye_sad#")),
    "eye_happy": (("eyes_happy","eye_happy"),("eyes_happy#","eye_happy#","eyes_lid_low_closed#","eye_squint#")),
    "eye_wide": (("eyes_lid_open","eyes_wide","eye_wide","eyes_surprised"),("eye_wide#","eyes_wide#","eye_upper_lid_raiser#","upper_lid_raiser#")),
    "brow_up": (("brow_up","brows_up","brow_outer_up","brow_inner_up"),("brow_up#","brow_outer_up#","brow_inner_up#","outer_brow_raiser#")),
    "mouth_open": (("mouth_open","jaw_open"),()),
}
PROFILE_FILE="expression-mapping.json"
MOODS={"happy","angry","sad","relaxed","surprised"}


def profile_stamp(source):
    """Optional per-avatar mapping content key; old builds never depend on this preview-only file."""
    path=Path(source)
    if path.name!="source.vrm":return None
    profile=path.with_name(PROFILE_FILE)
    try:
        if profile.is_symlink() or not profile.is_file() or profile.stat().st_size>64*1024:return None
        return hashlib.sha256(profile.read_bytes()).hexdigest()
    except OSError:return None


def _private_clip_poses(v,moves):
    """Load only a local non-executable static-clip map tied to the exact source bytes.
    Never search Unity projects here, fetch clips, or read paths supplied by the mapping.
    A malformed profile leaves source-derived geometry available.
    """
    stamp=profile_stamp(v.path)
    if not stamp:return {}
    try:
        path=Path(v.path)
        raw=path.with_name(PROFILE_FILE).read_bytes()
        if hashlib.sha256(raw).hexdigest()!=stamp:return {}
        profile=json.loads(raw)
        if not isinstance(profile,dict) or profile.get("format")!=1:return {}
        with path.open("rb") as f:
            if hashlib.file_digest(f,"sha256").hexdigest()!=profile.get("source_sha256"):return {}
        poses={}
        defaults=v.default_shapes()
        for key,entry in _mapping(profile.get("poses")).items():
            if key not in MOODS or not isinstance(entry,dict) or entry.get("kind")!="static_unity_clip":continue
            binds=_entries(entry.get("binds"))
            if not 0<len(binds)<=32:continue
            out=[];used=set()
            for row in binds:
                if not isinstance(row,list) or len(row)!=4:break
                m,i,nm,w=row
                if type(m) is not int or m not in v.mesh_nodes or len(v.mesh_nodes[m])!=1 or type(i) is not int:break
                names=v.target_names(m)
                if not 0<=i<len(names) or names[i]!=nm or (m,i) in used or not moves(m,i):break
                if type(w) not in (int,float) or not math.isfinite(w) or not 0<w<=1:break
                # The viewer layers positive geometry above saved neutral, not clip-driven
                # subtraction. Reject a clip that would need to undo a saved body shape.
                if defaults.get(m,{}).get(i,0)>w:break
                used.add((m,i));out.append((m,i,float(w)))
            else:
                poses[key]=out
        return poses
    except (OSError,ValueError,TypeError,IndexError,KeyError,OverflowError,AttributeError,RecursionError):
        return {}


def _norm(name):
    if not isinstance(name,str):return ""
    n=re.sub(r"^(?:FT|FCE)[_ ]+|^Facial_Blends\.", "", name, flags=re.I)
    return re.sub(r"[\s._-]+", "", n.casefold())


def _entries(raw):
    return raw if isinstance(raw, list) else ()


def _mapping(raw):
    return raw if isinstance(raw, dict) else {}


def discover(v):
    prims = {m: v.js["meshes"][m]["primitives"] for m in v.mesh_nodes}
    def exists(m, i):
        return type(m) is int and type(i) is int and i >= 0 and m in prims and any(
            i < len(p.get("targets", [])) and "POSITION" in p["targets"][i] for p in prims[m])
    @lru_cache(None)
    def moves(m, i):
        # Only scan the few matched targets, not every authoring slider. Zero-only accessory
        # duplicates or normals-only targets must not advertise a mouth/eyebrow movement.
        for p in prims[m]:
            ts = p.get("targets", [])
            if i < len(ts) and "POSITION" in ts[i]:
                a = v.accessor(ts[i]["POSITION"])
                if np.isfinite(a).all() and np.any(np.abs(a) > 1e-7):
                    return True
        return False
    def checked(binds, v1):
        # VRM 1 binds to a node. A mesh-level mapping is only valid for instanced meshes if every
        # instance explicitly receives the same weight. Never leak a node-only expression to its copy.
        result={}
        for b in _entries(binds):
            if not isinstance(b, dict): continue
            node = b.get("node")
            if v1:
                if type(node) is not int or not 0 <= node < len(v.nodes): continue
                m = v.nodes[node].get("mesh")
            else: m = b.get("mesh")
            i = b.get("index")
            if not exists(m, i) or not moves(m, i): continue
            w = b.get("weight", 1 if v1 else 100)
            if type(w) not in (int, float) or not math.isfinite(w) or not 0 < w <= (1 if v1 else 100): continue
            w = w if v1 else w/100
            result.setdefault((m,i), {}).setdefault(node if v1 else None, float(w))
        return [(m,i,next(iter(weights.values()))) for (m,i),weights in result.items()
                if not v1 or (set(weights)==set(v.mesh_nodes[m]) and len(set(weights.values()))==1)]

    groups={}
    if v.v1:
        expr = _mapping(v.v1.get("expressions"))
        for typ in ("preset", "custom"):
            for nm,obj in _mapping(expr.get(typ)).items():
                b = checked(_mapping(obj).get("morphTargetBinds"), True)
                if b: groups.setdefault(_norm(nm), b)
    else:
        for obj in _entries(_mapping(v.v0.get("blendShapeMaster")).get("blendShapeGroups")):
            obj = _mapping(obj)
            b=checked(obj.get("binds"), False)
            if b:
                for nm in (obj.get("presetName"), obj.get("name")):
                    if nm: groups.setdefault(_norm(nm), b)
    bymesh={}
    for m in prims:
        names=bymesh[m]={}
        for i,s in enumerate(v.target_names(m)):
            if exists(m,i): names.setdefault(_norm(s),i)
    poses={}
    kinds={}
    sources={}
    for key, choices in POSES.items():
        for presets, exact in choices:
            ordered=[_norm(nm) for nm in (*presets,*exact)]
            b=next((groups[nm] for nm in ordered if nm in groups), None)
            source = "VRM expression group" if b else "Exact named shape"
            if not b:
                # Don't match arbitrary bare vowels (body sliders can have those names). Only named
                # visemes and VRM expression presets, not tracking-only MouthOpen or emo mouth corners.
                names=[_norm(nm) for nm in exact]
                b=[]
                for m,h in bymesh.items():
                    t = next((h[nm] for nm in names if nm in h and moves(m, h[nm])), None)
                    if t is not None: b.append((m,t,1.0))
            if b:
                poses[key]=b
                kinds[key]="authored"
                sources[key]=source
                break
    @lru_cache(None)
    def role(which):
        whole,sides=ROLES[which]
        left,right,all_faces=[],[],[]
        def find(h,names):
            return next((h[_norm(n)] for n in names if _norm(n) in h and moves(m,h[_norm(n)])),None)
        for m,h in bymesh.items():
            t=find(h,whole)
            if t is not None:all_faces.append((m,t));continue
            for out,spellings in ((left,("left","l")), (right,("right","r"))):
                t=find(h,[n.replace("#",suffix) for n in sides for suffix in spellings])
                if t is not None:out.append((m,t))
        return all_faces + (left+right if left and right else [])
    def compose(key,needed,parts):
        if key in poses or not all(role(r) for r in needed):return
        # A component may be recognized by different aliases. Don't stack it twice.
        out={}
        for r,w in parts:
            for pair in role(r):out[pair]=max(w,out.get(pair,0))
        if out:
            poses[key]=[(m,t,w) for (m,t),w in out.items()]
            kinds[key]="components"
            sources[key]="Recognized components"
    compose("happy",("smile",),(("smile",.65),("eye_happy",.2)))
    compose("sad",("frown",),(("frown",.65),("brow_sad",.55),("eye_sad",.45)))
    if role("snarl"):
        compose("angry",("snarl",),(("snarl",.35),("sneer",.35),("brow_angry",.65),("eye_angry",.25)))
    elif role("sneer") and role("brow_angry"):
        compose("angry",("sneer","brow_angry"),(("sneer",.4),("brow_angry",.65),("eye_angry",.25)))
    else:
        compose("angry",("frown","brow_angry"),(("frown",.3),("brow_angry",.65),("eye_angry",.25)))
    # Mouth pose alone is speech, not surprise. Require independent eye/brow expression.
    compose("surprised",("mouth_open","eye_wide","brow_up"),(("mouth_open",.3),("eye_wide",.65),("brow_up",.45)))
    for key,binds in _private_clip_poses(v,moves).items():
        poses[key]=binds;kinds[key]="clip";sources[key]="Local authored clip"
    v._rig_pose_sources=sources
    v._studio_pose_kinds=kinds
    return poses


def above_neutral(poses, defaults):
    """Neutral keeps saved body/face sliders. A preset drives the remaining distance to its authored weight."""
    return {k: remained for k,b in poses.items() if (remained := [(m,t,w0) for m,t,w in b
            if (w0 := max(0.0, min(1.0, w - defaults.get(m, {}).get(t, 0.0)))) > 1e-5])}
