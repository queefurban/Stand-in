"""Local, source-bound rig assistance. No executable profiles, asset edits, or network I/O."""
import copy
import hashlib
import json
import math
import os
import stat
import tempfile
from functools import lru_cache
from pathlib import Path

import numpy as np

LOCAL = object()
FILE = "rig-mapping.json"
LIMIT = 64 * 1024
MOUTH = ("VisOpen", "VisSpread", "VisRound")
POSES = (*MOUTH, "happy", "angry", "sad", "surprised", "relaxed")
PARENTS = dict(hips=None, spine="hips", chest="spine", upperChest="chest", neck="upperChest",
               head="neck", jaw="head", leftEye="head", rightEye="head")
for _s in ("left", "right"):
    def _chain(parent, *suffixes):
        for suffix in suffixes:
            child = _s + suffix
            PARENTS[child], parent = parent, child
    _chain("hips", "UpperLeg", "LowerLeg", "Foot", "Toes")
    _chain("upperChest", "Shoulder", "UpperArm", "LowerArm", "Hand")
    for _finger in ("Thumb", "Index", "Middle", "Ring", "Little"):
        _chain(_s + "Hand", *(_finger + a for a in (("Metacarpal", "Proximal", "Distal") if _finger == "Thumb" else ("Proximal", "Intermediate", "Distal"))))
REQUIRED = {"hips", "spine", "head", *(s + b for s in ("left", "right") for b in ("UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot"))}
KINDS = {None:"unassigned", 0:"tail", 1:"ears", 2:"hair / cloth", 3:"whiskers", 4:"wings"}
class MappingError(ValueError):
    pass


def _stat(p):
    s = p.stat()
    return (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)


@lru_cache(maxsize=48)
def _source_hash(p, signature):
    with open(p, "rb") as f:
        h = hashlib.sha256()
        while b := f.read(1024*1024):
            h.update(b)
    if _stat(Path(p)) != signature:
        raise MappingError("The source changed while it was being read. Reopen Rig Mapping.")
    return h.hexdigest()


def source_hash(source):
    p = Path(source).resolve(strict=True)
    return _source_hash(str(p), _stat(p))


def _local(source, strict=False):
    p = Path(source).absolute()
    # A disk profile is meaningful only in an actual unredirected library avatar folder.
    # Reject junctions too (a Windows junction need not report itself as a symlink).
    if p.name != "source.vrm" or os.path.normcase(os.path.realpath(p)) != os.path.normcase(str(p)):
        if strict: raise MappingError("Choose a local library avatar to edit its rig mapping.")
        return None
    dest = p.with_name(FILE)
    try:
        st = dest.lstat()
        if not stat.S_ISREG(st.st_mode) or (getattr(st,"st_file_attributes",0) & getattr(stat,"FILE_ATTRIBUTE_REPARSE_POINT",0)):
            raise MappingError("The saved mapping is not a regular local file.")
    except FileNotFoundError:
        pass
    except (OSError, MappingError):
        if strict: raise MappingError("The saved mapping must be a regular file in this avatar's folder.")
        return None
    return dest


def _read(source):
    p = _local(source)
    if p is None: return None, "none", ""
    try:
        with p.open("rb") as f: b = f.read(LIMIT + 1)
    except FileNotFoundError: return None, "none", ""
    except OSError: return None, "unreadable", "The saved mapping is unreadable; using the VRM's mapping."
    rev = hashlib.sha256(b).hexdigest()
    try:
        if len(b) > LIMIT: raise MappingError("The saved mapping is too large.")
        raw = json.loads(b)
        if type(raw) is not dict or set(raw) != {"format","source_sha256","bones","poses"} or type(raw["format"]) is not int or raw["format"] != 1 or type(raw["bones"]) is not dict or type(raw["poses"]) is not dict:
            raise MappingError("The saved mapping format is unsupported.")
        if raw["source_sha256"] != source_hash(source):
            raise MappingError("The saved mapping belongs to different source bytes.")
        return raw, rev, ""
    except (OSError, ValueError, RecursionError, UnicodeError):
        return None, rev, "The saved mapping does not match this VRM or is invalid. Using the VRM's mapping; reset to discard the saved copy."


def load(source):
    return _read(source)[0]


def stamp(source):
    raw, rev, error = _read(source)
    return rev if raw else None


def conversion_stamp(profile, options):
    """Do not invalidate builds for preview-only mood editing or inactive face controls."""
    if not profile: return None
    b = profile.get("bones") or {}
    p = profile.get("poses") or {}
    face = options.get("face", True) and options.get("face_strength", 1)>0
    use = {k:p[k] for k in MOUTH if k in p and (face or (k=="VisOpen" and options.get("jaw", True)))}
    if not b and not use: return None
    return hashlib.sha256(json.dumps([1,profile["source_sha256"],b,use],sort_keys=True,separators=(",",":")).encode()).hexdigest()


def joints(v):
    skins = {v.nodes[n]["skin"] for users in v.mesh_nodes.values() for n in users if "skin" in v.nodes[n]}
    return set().union(*(set(v.js["skins"][s]["joints"]) for s in skins))


def _targets(v):
    meshes = v.js["meshes"]
    for m, nodes in v.mesh_nodes.items():
        if len(nodes) != 1: continue  # a mesh-wide correction must not drive unselected copies
        names = v.target_names(m)
        eligible = {t for prim in meshes[m]["primitives"] if prim.get("mode",4) in (4,5,6) and "POSITION" in prim["attributes"]
                    for t, target in enumerate(prim.get("targets", [])) if "POSITION" in target}
        for t in sorted(eligible):
            yield m, t, str(names[t]) if t<len(names) and names[t] else f"Shape {t}"


def _movement(v, m, t):
    for p in v.js["meshes"][m]["primitives"]:
        if p.get("mode",4) not in (4,5,6) or "POSITION" not in p["attributes"]: continue
        ts = p.get("targets", [])
        if t < len(ts) and "POSITION" in ts[t]:
            delta = v.accessor(ts[t]["POSITION"])
            if np.isfinite(delta).all() and np.any(np.abs(delta)>1e-7): return True
    return False


def _check_tree(v, roles, changed):
    # Preserve permissive old imports. A new role may not break one of the affected
    # ancestor/descendant links, even if there are unnamed helpers between them.
    for child, parent in PARENTS.items():
        if child not in roles: continue
        while parent and parent not in roles: parent=PARENTS[parent]
        if parent and (child in changed or parent in changed):
            if roles[parent] not in v.ancestors(roles[child]):
                raise MappingError(f"{child} must descend from {parent}. Check the selected joint and its side.")


def validate(v, profile):
    if type(profile) is not dict or set(profile)!={"format","source_sha256","bones","poses"} or type(profile.get("format")) is not int or profile["format"]!=1:
        raise MappingError("This rig mapping is not supported.")
    if profile["source_sha256"] != source_hash(v.path):
        raise MappingError("This mapping is for a different source. Reopen the avatar.")
    b, p = profile["bones"], profile["poses"]
    if not isinstance(b,dict) or not set(b).issubset(PARENTS) or not isinstance(p,dict) or not set(p).issubset(POSES):
        raise MappingError("Choose a humanoid role or expression listed by this avatar.")
    actual = joints(v)
    bones = {}
    authored = v._rig_authored_human
    for role, n in b.items():
        if type(n) is not int or n not in actual:
            raise MappingError(f"{role} must use an existing, active skin joint.")
        if n == authored.get(role): continue
        if v.total[n]<=1e-7: raise MappingError(f"The selected joint for {role} has no weighted mesh in its branch.")
        bones[role] = n
    final = {**authored, **bones}
    if len(set(final.values())) != len(final): raise MappingError("Two humanoid roles cannot use the same joint.")
    _check_tree(v, final, bones)
    poses = {}
    if p:
        available = {(m,t) for m,t,_ in _targets(v)}
        defaults = v.default_shapes()
        moved = {}
        for role, rows in p.items():
            if not isinstance(rows,list) or not 1<=len(rows)<=12:
                raise MappingError(f"{role}: select 1 to 12 shape bindings, or remove its override to use the file.")
            out, seen = [], set()
            for row in rows:
                if type(row) is not dict or set(row)!={"mesh","target","weight"}: raise MappingError("A binding needs a mesh, shape and strength.")
                m,t,w = row["mesh"],row["target"],row["weight"]
                if type(m) is not int or type(t) is not int or (m,t) not in available:
                    raise MappingError(f"{role} must use an existing position shape on one active mesh instance.")
                if (m,t) in seen: raise MappingError(f"{role} uses the same shape twice.")
                seen.add((m,t))
                if type(w) not in (float,int) or not math.isfinite(w) or not 0<w<=1 or w<=defaults.get(m,{}).get(t,0.0)+1e-5:
                    raise MappingError(f"{role}: choose a strength above the saved neutral, up to 100%.")
                if (m,t) not in moved: moved[m,t] = _movement(v,m,t)
                if not moved[m,t]: raise MappingError(f"{role}: this shape moves no visible positions.")
                out.append(dict(mesh=m,target=t,weight=float(w)))
            poses[role]=sorted(out,key=lambda x:(x["mesh"],x["target"]))
    # The source preview has a 32-target texture budget per mesh. Never accept an
    # explicit mapping that cannot fit even its own chosen targets.
    chosen = {}
    for rows in poses.values():
        for r in rows: chosen.setdefault(r["mesh"], set()).add(r["target"])
    if any(len(x)>32 for x in chosen.values()): raise MappingError("Choose at most 32 distinct expression shapes on each mesh.")
    mouths={}
    for k in MOUTH:
        if k in poses:
            sig=tuple((r["mesh"],r["target"],r["weight"]) for r in poses[k])
            if sig in mouths: raise MappingError(f"{k} and {mouths[sig]} use identical poses; select distinct speech shapes.")
            mouths[sig]=k
    return dict(format=1,source_sha256=profile["source_sha256"],bones=bones,poses=poses)


def save(v, payload):
    if type(payload) is not dict: raise MappingError("A rig update must be an object.")
    if set(payload)-{"source_sha256","revision","bones","poses","reset"}: raise MappingError("The rig update contains an unknown field.")
    if payload.get("source_sha256") != source_hash(v.path):
        raise MappingError("The source changed; reopen Rig Mapping before saving.")
    dest = _local(v.path, strict=True)
    if payload.get("revision") != _read(v.path)[1]:
        raise MappingError("The rig mapping changed since it was opened; reload it before saving.")
    reset = payload.get("reset", False)
    if type(reset) is not bool or (reset and ("bones" in payload or "poses" in payload)):
        raise MappingError("Reset clears local overrides. Send it separately from edits.")
    if not reset:
        data = validate(v, dict(format=1, source_sha256=payload["source_sha256"], bones=payload.get("bones"), poses=payload.get("poses")))
        if data["bones"] or data["poses"]:
            raw = json.dumps(data,sort_keys=True,indent=1,ensure_ascii=False).encode("utf-8")
            if len(raw)>LIMIT: raise MappingError("This rig mapping is too large.")
            tmp=None
            try:
                with tempfile.NamedTemporaryFile(dir=dest.parent,prefix=".standin-rig-",suffix=".tmp",delete=False) as f:
                    tmp=f.name
                    f.write(raw); f.flush(); os.fsync(f.fileno())
                os.replace(tmp,dest)
            finally:
                if tmp and os.path.exists(tmp): os.unlink(tmp)
            return
    try: dest.unlink()
    except FileNotFoundError: pass


def report(v):
    authored = v._rig_authored_human
    prof = v._rig_profile or {}
    original = "VRM " + v.version + " humanoid"
    _, rev, disk_error = _read(v.path)
    warnings = [s for s in (disk_error,getattr(v,"_rig_warning","")) if s]
    js = joints(v)
    roles=[]
    for key in PARENTS:
        n = v.human.get(key)
        src = "User override" if key in prof.get("bones",{}) else original if n is not None else "Not mapped"
        if key=="jaw" and n is None:
            n=v.jaw()
            if n is not None: src="Named weighted jaw (fallback)"
        roles.append(dict(key=key,node=n,name=(v.names[n] or f"Node {n}") if n is not None else "",source=src,required=key in REQUIRED,
                          confidence="explicit" if key in v.human else "inferred" if n is not None else "none"))
    targets = [dict(mesh=m,target=t,name=name,mesh_name=v.js["meshes"][m].get("name") or v.names[v.mesh_nodes[m][0]] or f"Mesh {m}") for m,t,name in _targets(v)]
    poses = []
    for key in POSES:
        bindings=[]
        for m,t,w in v._rig_raw_poses.get(key,[]):
            names=v.target_names(m)
            bindings.append(dict(mesh=m,target=t,name=names[t] if t<len(names) and names[t] else f"Shape {t}",weight=float(w)))
        src=v._rig_pose_sources.get(key,"Not mapped")
        poses.append(dict(key=key,source=src,bindings=bindings,confidence={"VRM expression group":"explicit","Exact named shape":"named","Recognized components":"inferred","Local authored clip":"authored","User override":"explicit"}.get(src,"none"),
                          active=key in v._studio_poses,scope="source preview and supported speech conversion" if key in MOUTH else "source preview only"))
    stage = copy.copy(v)
    stage.springs = list(v.springs)
    stage.add_auto_springs()
    chain_source={"file":"VRM spring definition","auto":"Recognized weighted branch","none":"Unassigned weighted branch","own":"User-assigned branch"}
    chains=[dict(id=c["id"],name=c["name"],kind=KINDS.get(c["kind"],"other"),source=chain_source.get(c["how"],"Imported spring"),joints=c["joint_nodes"],
                 confidence="authored chain; inferred kind" if c["how"]=="file" else "inferred" if c["how"]=="auto" else "unassigned") for c in stage.chain_list()]
    if not all(k in v._studio_poses for k in MOUTH): warnings.append("Some speech shapes are missing. Full three-shape speech conversion needs Open, Spread and Round; a mapped jaw/open shape can still move.")
    if not chains: warnings.append("No weighted spring or free branch was identified; this rig has no appendage motion to preview.")
    if any(len(users)>1 for users in v.mesh_nodes.values()): warnings.append("Instanced meshes cannot be manually assigned a mesh-wide expression without also moving their copies.")
    if any(v.legs(s)[1]=="separate leg bones" for s in ("left","right")): warnings.append("Weighted leg chains differ from humanoid proxy legs. The full-body preview and converter follow the weighted chains.")
    return dict(version=1,source_sha256=source_hash(v.path),revision=rev,overrides={"bones":prof.get("bones",{}),"poses":prof.get("poses",{})},
                roles=roles,poses=poses,joints=[dict(node=n,name=v.names[n] or f"Node {n}",weighted=bool(v.total[n]>1e-7)) for n in sorted(js)],
                targets=targets,chains=chains,warnings=list(dict.fromkeys(warnings)))

