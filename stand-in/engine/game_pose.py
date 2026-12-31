"""Local, read-only sources for the converted-body motion inspector."""
import hashlib
import json
import os
from pathlib import Path
import re
import math
import stat
import struct

class PoseError(ValueError):
    pass

ROLE = {"jason", "lucia"}
MODEL_LIMIT = 96 * 1024 * 1024

def _plain(p):
    p=Path(p).absolute()
    if p.is_symlink() or os.path.normcase(str(p.resolve())) != os.path.normcase(str(p)):
        raise PoseError("That recording or model is linked rather than a regular local file.")
    return p

def _read(p, limit, missing):
    try:
        p=_plain(p)
        with p.open("rb") as f:
            a=os.fstat(f.fileno())
            if not stat.S_ISREG(a.st_mode) or not 0 < a.st_size <= limit: raise PoseError("This file is empty or exceeds the preview size limit.")
            data=f.read(limit+1); b=os.fstat(f.fileno())
        c=_plain(p).stat()
    except OSError as exc: raise PoseError(missing) from exc
    sig=lambda s:(s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns)
    if len(data)!=a.st_size or sig(a)!=sig(b) or sig(b)!=sig(c):
        raise PoseError("The file changed while loading. Try again after it finishes saving.")
    return data

def _source_model(data,role):
    if len(data)<28 or data[:4]!=b"glTF":raise PoseError("A Stand-In converted binary GLB is required.")
    version,total,jslen,kind=struct.unpack_from("<4I",data,4)
    if version!=2 or total!=len(data) or kind!=0x4e4f534a or not 0<jslen<=min(len(data)-20,8<<20):raise PoseError("Invalid converted GLB header.")
    try:j=json.loads(data[20:20+jslen])
    except (ValueError,UnicodeError,RecursionError):raise PoseError("Invalid glTF document.") from None
    if not isinstance(j,dict) or not j.get("skins") or not j.get("meshes"):raise PoseError("This is not a skinned converted model.")
    for field in ("skins","meshes","nodes","images","accessors","bufferViews","buffers"):
        arr=j.get(field,[])
        if not isinstance(arr,list) or not all(isinstance(item,dict) for item in arr):raise PoseError("Invalid converted model table.")
    # Replay is local-only; never let a user-selected converter artifact reference another local or remote resource.
    stack=[j]
    while stack:
        x=stack.pop()
        if isinstance(x,dict):
            if "uri" in x:raise PoseError("External images and buffers aren't supported by the game-motion inspector.")
            stack.extend(x.values())
        elif isinstance(x,list):stack.extend(x)
    if len(j.get("nodes",[]))>4096 or not all(isinstance(v,dict) and "bufferView" in v for v in j.get("images",[])):raise PoseError("Unsupported model layout.")
    # Role and a familiar filename alone do not prove the skin was fitted to this skeleton.
    # Check converted inverse-bind joint heads against the shipped target rig, in glTF axes.
    bindfile=Path(__file__).resolve().parent/"skeletons"/(role+".json")
    try:
        ref=json.loads(bindfile.read_bytes())["bones"]
        from numpy import frombuffer, isfinite, linalg, asarray
        chunk=20+jslen
        nbin,bt=struct.unpack_from("<2I",data,chunk)
        if bt!=0x004e4942 or chunk+8+nbin!=len(data):raise ValueError
        if not isinstance(j.get("skins"),list) or not 1<=len(j["skins"])<=32:raise ValueError
        for sk in j["skins"]:
            ids=sk["joints"];a=j["accessors"][sk["inverseBindMatrices"]];v=j["bufferViews"][a["bufferView"]]
            if not isinstance(ids,list) or not 3<=len(ids)<=512 or len(set(ids))!=len(ids) or a["componentType"]!=5126 or a["type"]!="MAT4" or a["count"]!=len(ids) or "sparse" in a or v.get("buffer",0)!=0 or v.get("byteStride",64)!=64:raise ValueError
            vs=v.get("byteOffset",0);ao=a.get("byteOffset",0);vl=v["byteLength"]
            if min(vs,ao,vl)<0 or vs+vl>nbin or ao+64*len(ids)>vl:raise ValueError
            mats=frombuffer(data,dtype="<f4",offset=chunk+8+vs+ao,count=16*len(ids)).reshape(-1,4,4).transpose(0,2,1).astype(float)
            if not isfinite(mats).all():raise ValueError
            heads=linalg.inv(mats)[:,:3,3];hits=set()
            for row,ind in enumerate(ids):
                if type(ind) is not int or ind<0 or ind>=len(j["nodes"]):raise ValueError
                nm=j["nodes"][ind].get("name")
                if not isinstance(nm,str):raise ValueError
                raw="SKEL_"+("Pelvis" if nm=="Hips" else nm)
                if raw not in ref:continue
                x,y,z=ref[raw]
                if linalg.norm(heads[row]-asarray([x,z,-y]))>0.002:
                    raise PoseError("This converted skeleton does not match the "+role.title()+" bind pose. Choose the role it was converted for.")
                if raw in hits:raise ValueError
                hits.add(raw)
            if "SKEL_Pelvis" not in hits or len(hits)<5:raise PoseError("Too few known bind landmarks to verify this converted role.")
    except PoseError:raise
    except (OSError,ValueError,KeyError,TypeError,IndexError,OverflowError,struct.error,ArithmeticError,RuntimeError):
        raise PoseError("The converted bind skeleton could not be verified for this character.") from None


def model(role, avatar, lib, get_installer):
    if role not in ROLE:raise PoseError("Choose Jason or Lucia.")
    if avatar is not None:
        if not re.fullmatch(r"[a-z0-9_]{1,160}",avatar):raise PoseError("Invalid avatar selection.")
        p=Path(lib.dir(avatar))/"build"/role/"model.glb"
        label="Last conversion"
    else:
        import gameplay_presets as gp
        i=get_installer()
        if i is None:raise PoseError("No game folder is configured. Choose a library conversion instead.")
        try:
            _,_,name=gp._table(_read(i.toml,1<<20,"The game assignment could not be read."),role)
        except (OSError, ValueError, gp.InstallError) as exc:raise PoseError("No unambiguous local GLB is assigned for that role.") from exc
        if not name or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 ()_.-]{0,160}\.glb",name,re.I):raise PoseError("No single supported .glb is assigned to that role.")
        p=Path(i.models)/name; label=name
    b=_read(p,MODEL_LIMIT,"That converted model isn't available. Choose the other model source.")
    _source_model(b,role)
    return b,label,hashlib.sha256(b).hexdigest()
