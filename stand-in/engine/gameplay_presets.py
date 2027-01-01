"""Opt-in gameplay presets. Source auditions never edit these; viewing a profile never writes anything.
The two protagonists' runtime tables refer to actual, loaded model bytes, not display names."""
from functools import lru_cache
import hashlib
import json
import math
import os
from pathlib import Path
import re
import tempfile
import zlib

import expression_settings
import install
from install import InstallError

SCHEMA = 1
ROLE = {"lucia": "to", "jason": "jason_to"}
PROFILE = "gameplay-preset.json"
BUILDS = Path(__file__).with_name("gameplay_builds.json")
KEYS = {k:(label, default, maximum, hint) for k,(label,default,maximum,hint) in expression_settings.KEYS.items()}
KEYS.update({
    "wind_enabled": ("Wind and movement",False,None,"Let supported spring chains respond to outdoor air and the character's movement."),
    "wind_strength": ("Wind response",1,1.5,"Strength of that response. Has no effect while wind is off."),
    "wetness_strength": ("Wet appearance",0,1,"Controls the visible wet surface on a prepared model. Zero keeps the dry material."),
    "adaptive_secondary": ("Adaptive secondary motion",False,None,"Update some cosmetic motion less often on distant companions. Primary animation and cloth collision stay at their usual rate."),
})
# New imports start with supported effects enabled; older missing/partial profiles
# retain inheritance. The optional experimental runtime is independent.
RECOMMENDED={k:a[1] for k,a in KEYS.items()}|{"wind_enabled":True,"wetness_strength":1.0,"adaptive_secondary":True}
META = {"asset","owner","schema","size","crc32"}
LIMIT = 64*1024
def fail(s): raise InstallError(s)

def _exact_json(raw):
    def unique(pairs):
        d={}
        for k,v in pairs:
            if k in d: raise ValueError("duplicate JSON key")
            d[k]=v
        return d
    try: return json.loads(raw,object_pairs_hook=unique)
    except (ValueError,UnicodeError,TypeError): fail("The saved gameplay file is invalid. It was not changed.")

def _known(sha):
    if not isinstance(sha,str) or not re.fullmatch(r"[0-9a-f]{64}",sha): return False
    try:
        d=_exact_json(BUILDS.read_bytes())
        return type(d) is dict and type(d.get("schema")) is int and d["schema"]==SCHEMA and type(d.get("builds")) is dict and type(d["builds"].get(sha)) is int and d["builds"][sha]==SCHEMA
    except (InstallError,OSError): return False

def _values(d):
    if type(d) is not dict or any(k not in KEYS for k in d): fail("A gameplay control is not supported by this version.")
    for k,v in d.items():
        limit=KEYS[k][2]
        if limit is None:
            if type(v) is not bool: fail("Use on or off for "+KEYS[k][0]+".")
        elif type(v) not in (float,int) or not 0<=v<=limit or not math.isfinite(v):
            fail("Choose a supported value for "+KEYS[k][0]+".")
    return d.copy()

def _plain(p):
    p=Path(p).absolute()
    if os.path.normcase(str(p))!=os.path.normcase(str(p.resolve())) or p.is_symlink():
        fail("The preset, model or settings use a file link. Stand-In left it alone.")
    return p

def _read_file(path,limit):
    with _plain(path).open("rb") as f: b=f.read(limit+1)
    if len(b)>limit: fail("The gameplay file is too large to safely use.")
    return b

def _digest(*parts):
    h=hashlib.sha256()
    for x in parts:
        b=x if isinstance(x,bytes) else str(x).encode("utf8")
        h.update(len(b).to_bytes(8,"big"));h.update(b)
    return h.hexdigest()

def _local(directory,aid,target):
    d=_plain(directory); owner=_digest("standin-gameplay-v1",os.path.normcase(str(d)),aid)
    if target not in ROLE: fail("Pick Jason or Lucia for this preset.")
    if not re.fullmatch(r"[a-z0-9_]{1,60}",aid or "") or d.name!=aid or not _plain(d/"avatar.json").is_file(): fail("No such library avatar.")
    p=_plain(d/PROFILE)
    try: raw=_read_file(p,32*1024)
    except FileNotFoundError: raw=b""
    if not raw and p.exists(): fail("The gameplay file is empty. It was not changed.")
    data=_exact_json(raw) if raw else dict(schema=SCHEMA,roles={})
    if not isinstance(data,dict) or set(data)!={"schema","roles"} or type(data["schema"]) is not int or data["schema"]!=SCHEMA or type(data["roles"]) is not dict or any(k not in ROLE for k in data["roles"]):
        fail("This saved gameplay preset has an unknown format. It was not changed.")
    for v in data["roles"].values(): _values(v)
    return p,raw,data,_digest(owner,target,raw),owner

def _safe_file(s):
    if not isinstance(s,str) or not s or len(s.encode("utf8"))>240 or s.startswith(("."," ")) or ".." in s or any(ord(c)<32 or 127<=ord(c)<=159 or c in '/\\:<>"|?*' for c in s):return False
    if not s.lower().endswith((".glb",".vrm")) or s.lower()=="none.glb":return False
    first=s.split(".")[0].rstrip().upper()
    return not re.fullmatch(r"(?:CON|PRN|AUX|NUL|CLOCK\$|CONIN\$|CONOUT\$|(?:LPT|COM)[0-9¹²³])",first)

def _unquote(v):
    return v[1:-1] if len(v)>=2 and v[0]==v[-1] and v[0] in "'\"" else v

def _field(k,v):
    if KEYS[k][2] is None:
        if v not in ("true","false"): fail("An on/off setting in the game file is ambiguous.")
        return v=="true"
    if not re.fullmatch(r"[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[Ee][-+]?\d+)?",v,re.ASCII):fail("An existing gameplay value cannot be read safely.")
    return _values({k:float(v)})[k]

def _table(raw,target):
    try: t=raw.decode("utf-8-sig")
    except UnicodeError: fail("The game settings aren't UTF-8.")
    globals_={k:spec[1] for k,spec in KEYS.items()}; seen={}; section=""; mod_seen=False
    for ln in t.splitlines():
        line=ln.strip()
        if not line or line.startswith("#"):continue
        if line.startswith("["):
            if not line.endswith("]"):fail("A section in the game settings is ambiguous.")
            section=line[1:-1].strip().lower()
            if section.startswith("standin_preset_") and (section not in {"standin_preset_lucia","standin_preset_jason"} or line!=f"[{section}]"):
                fail("An unexpected preset section was left untouched.")
            if section=="mod":
                if mod_seen:fail("The game file contains two [mod] sections.")
                mod_seen=True
            continue
        if section!="mod" or "=" not in line: continue
        k,v=line.split("=",1);k=k.strip().lower();v=_unquote(v.strip())
        if k!=ROLE[target] and k not in KEYS: continue
        if k in seen:fail("The game contains duplicate gameplay or assignment settings.")
        seen[k]=v
        if k in KEYS: globals_[k]=_field(k,v)
    if not mod_seen:fail("No [mod] settings were found.")
    raw_name=seen.get(ROLE[target],"")
    filename=re.sub(r"^(?:glb|vrm):","",raw_name,flags=re.I)
    return globals_,raw_name,filename if _safe_file(filename) else None

def _markers(role):
    return ("# Stand-In gameplay v1 BEGIN "+role+" ").encode(),("# Stand-In gameplay v1 END "+role).encode(),("[standin_preset_"+role+"]").encode()

def _row(raw,role):
    b,e,tab=_markers(role)
    rows=raw.splitlines(True); begin=end=None; tabpos=[]; pos=0; payload={}; lengths=[]
    for line in rows:
        stripped=line.strip()
        if stripped.startswith(b):
            if begin is not None or stripped not in (b+b"joined=0",b+b"joined=1"):fail("A gameplay block has an ambiguous start. Nothing was changed.")
            begin=(pos,stripped.endswith(b"=1")); lengths.append(len(line))
        elif stripped==e:
            if begin is None or end is not None:fail("A gameplay block has an ambiguous end. Nothing was changed.")
            end=pos+len(line)
        elif stripped.lower()==tab:
            tabpos.append(pos)
            if begin is not None and end is None and len(lengths)==1:lengths.append(len(line))
            elif begin is not None and end is None:fail("The preset section begins in the wrong place.")
        elif begin is not None and end is None:
            if len(lengths)!=2 or b"=" not in stripped or stripped.startswith((b"#",b"[")):fail("An edited preset block was left untouched.")
            k,v=stripped.split(b"=",1)
            try: k=k.strip().decode("ascii");v=_unquote(v.strip().decode("utf8"))
            except UnicodeError:fail("The preset block is not valid text.")
            if k in payload or k not in KEYS and k not in META:fail("An edited preset block was left untouched.")
            payload[k]=v
        pos+=len(line)
    if begin is None and not tabpos and end is None:return None,None
    if begin is None or end is None or len(tabpos)!=1 or not begin[0]<tabpos[0]<end or not META<=payload.keys():
        fail("This game has an unmanaged or incomplete preset section. Stand-In won't overwrite it.")
    # After the closing marker, don't let foreign data silently become part of our table.
    for line in raw[end:].splitlines():
        st=line.strip()
        if st.startswith(b"["):break
        if st and not st.startswith(b"#"):fail("Unexpected settings follow this preset block. Nothing was overwritten.")
    if payload["schema"]!="1" or not re.fullmatch("[0-9a-f]{64}",payload["owner"]) or not _safe_file(payload["asset"]) or not re.fullmatch(r"\d{1,10}",payload["size"],re.ASCII) or not 0<int(payload["size"])<=2<<30 or not re.fullmatch("[0-9a-f]{8}",payload["crc32"]): fail("The identity in this preset has an unknown format.")
    vals=_values({k:_field(k,v) for k,v in payload.items() if k in KEYS})
    if not vals: fail("The runtime preset does not contain an override.")
    before,joined=begin
    return (before,end,joined),dict(asset=payload["asset"],owner=payload["owner"],size=int(payload["size"]),crc32=payload["crc32"],values=vals)

def _edit(raw,role,row):
    span,old=_row(raw,role)
    if old==row:return raw
    lf=b"\r\n" if b"\r\n" in raw else b"\n"
    if span:
        start,end,j=span
        if row is None:
            # Drop our synthetic separator if this was the final appended item and the original lacked a newline.
            tail=raw[end:]
            if j and raw[:start].endswith(lf):
                if not tail:start-=len(lf)
                else:
                    # If the next owned block is adjacent, it now owns the separator that was
                    # injected after an originally unterminated config. No sibling value changes.
                    other=next(x for x in ROLE if x!=role);heading=_markers(other)[0]
                    if tail.startswith(heading+b"joined=0"+lf):
                        tail=heading+b"joined=1"+tail[len(heading)+len(b"joined=0"):]
            return raw[:start]+tail
    else:
        if row is None:return raw
        start=end=len(raw);j=bool(raw and not raw.endswith(b"\n"))
    b,e,tab=_markers(role)
    put=[b+(b"joined=1" if j else b"joined=0"),tab,b"schema = 1",b'owner = "'+row["owner"].encode()+b'"',b'asset = "'+row["asset"].encode("utf8")+b'"',b"size = "+str(row["size"]).encode(),b'crc32 = "'+row["crc32"].encode()+b'"']
    for k in KEYS:
        if k in row["values"]:
            v=row["values"][k]
            put.append(k.encode()+b" = "+(("true" if v else "false") if type(v) is bool else str(float(v))).encode())
    put.append(e)
    new=raw[:start]+(lf if not span and j else b"")+lf.join(put)+lf+raw[end:]
    if len(new)>LIMIT or _row(new,role)[1]!=row:fail("The proposed gameplay block couldn't be verified.")
    return new

def _sig(st):
    # CPython on Windows can return creation time for stat().ctime and change time for fstat().ctime.
    # Identifier, length and mtime agree across both; apply also re-hashes the actual bytes uncached.
    return (st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns)

def _measure(p,stamp,managed_digest):
    crc=0; h=hashlib.sha256() if managed_digest else None
    with _plain(p).open("rb") as f:
        if _sig(os.fstat(f.fileno()))!=stamp:fail("The model changed while it was being checked.")
        for chunk in iter(lambda:f.read(1024*1024),b""):
            crc=zlib.crc32(chunk,crc)
            if h:h.update(chunk)
        if _sig(os.fstat(f.fileno()))!=stamp:fail("The model changed while it was being checked.")
    if _sig(_plain(p).stat())!=stamp:fail("The assigned model changed.")
    if h and h.hexdigest()!=managed_digest:fail("The installed model differs from the copy Stand-In installed. Reinstall or verify the assignment first.")
    return f"{crc:08x}"

_cached_measure=lru_cache(maxsize=8)(_measure)

def _model(i,file,managed_digest=None,fresh=False):
    p=_plain(Path(i.models)/file); st=p.stat()
    if not p.is_file() or not 0<st.st_size<=2<<30:fail("The assigned model is missing, empty, or over the verified size limit.")
    stamp=_sig(st);crc=(_measure if fresh else _cached_measure)(p,stamp,managed_digest)
    return st.st_size,crc,stamp,p

def _installed(mod):
    v=mod() if callable(mod) else mod
    return v.get("sha") if isinstance(v,dict) else None

def _runtime(i,mod,aid,owner,role,*,fresh=False):
    rt=dict(compatible=False,assignment="unknown",file=None,reason=None,blocked=None,revision=None,active=None,canApply=False,canRevert=False,capabilities=dict(wetness=False))
    inherited={k:a[1] for k,a in KEYS.items()};detail={}
    sha=_installed(mod)
    if not i or not _known(sha):
        rt["reason"]="No game folder is configured." if not i else "The installed mod has no verified per-avatar gameplay support. You can still save a library preset."
        return rt,inherited,detail
    rt["compatible"]=True
    try:
        path=_plain(i.toml); raw=_read_file(path,LIMIT); inherited,value,file=_table(raw,role)
        _,row=_row(raw,role);_row(raw,next(k for k in ROLE if k!=role))
        rt["blocked"]=i.blocked()
        if row:rt["active"]=dict(values=row["values"],owned=row["owner"]==owner,matches=False)
        if not file:fail("This slot has no unambiguous local avatar file. Use one .glb or .vrm file.")
        items=i._mine(i._all(),role); top=items[-1] if items else {}
        managed=top.get("value")==value
        rt.update(file=file,assignment=("managed" if top.get("avatar")==aid else "different-avatar") if managed else "manual")
        want=top.get("files",{}).get(file) if managed else None
        if managed and not re.fullmatch(r"[0-9a-f]{64}",want or ""):fail("The install record does not verify this model.")
        size,crc,stamp,asset=_model(i,file,want,fresh)
        try:
            import weather_surface
            rt["capabilities"]["wetness"]=bool(weather_surface.ready(asset.with_suffix("")))
        except (ImportError,AttributeError,OSError,ValueError):pass
        if row: rt["active"]["matches"]=row["asset"]==file and row["size"]==size and row["crc32"]==crc
        if rt["assignment"]=="different-avatar":rt["reason"]="A different library avatar is installed in this role."
        if rt["assignment"]=="manual":rt["reason"]="Stand-In didn't install this file. Confirm its exact name before attaching this avatar's preset."
        rt["revision"]=_digest(owner,role,sha,os.path.normcase(str(path)),raw,file,size,crc,stamp,rt["assignment"])
        rt["canApply"]=not rt["blocked"] and rt["assignment"] in ("managed","manual")
        rt["canRevert"]=not rt["blocked"] and bool(row and row["owner"]==owner)
        detail=dict(path=path,asset=asset,raw=raw,sha=sha,file=file,size=size,crc32=crc,stamp=stamp,row=row)
    except InstallError as e:rt["reason"]=str(e)
    except (OSError,ValueError,KeyError,TypeError,AttributeError):rt["reason"]="The game settings, install record or assigned file could not be verified."
    return rt,inherited,detail

def _response(role,local,rt,inherited):
    _,_,d,rev,_=local
    controls=[dict(key=k,kind="boolean" if limit is None else "number",label=label,min=None if limit is None else 0,max=limit,step=None if limit is None else .01,default=default,inherited=inherited[k],hint=hint) for k,(label,default,limit,hint) in KEYS.items()]
    return dict(schema=SCHEMA,target=role,revision=rev,values=d["roles"].get(role,{}),recommended=RECOMMENDED.copy(),controls=controls,runtime=rt)

def snapshot(directory,aid,role,i,mod):
    local=_local(directory,aid,role);rt,inh,_=_runtime(i,mod,aid,local[4],role)
    return _response(role,local,rt,inh)

def _atomic(path,new,check,before=None):
    temp=None;bak=None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent,prefix="."+path.name+"-preset-",suffix=".tmp",delete=False) as f:
            temp=f.name;f.write(new);f.flush();os.fsync(f.fileno())
        check()
        if before is not None:
            with tempfile.NamedTemporaryFile(dir=path.parent,prefix=path.name+".before-gameplay-",suffix=".bak",delete=False) as f:
                bak=Path(f.name);f.write(before);f.flush();os.fsync(f.fileno())
            if _read_file(bak,LIMIT)!=before:fail("The backup could not be verified.")
        check();os.replace(temp,path);temp=None
    finally:
        if temp:
            try:os.unlink(temp)
            except OSError:pass
    return bak.name if bak else None

def on_install(directory,aid,role,i,mod):
    """Install puts the avatar's wind, wetness and face settings into the game by itself. An avatar without saved ones gets the recommended ones.
    Never a reason to call a finished install failed: returns None when they are in, else why not."""
    try:
        shot=snapshot(directory,aid,role,i,mod)
        if not shot["values"]: shot=change(directory,aid,dict(target=role,action="save",revision=shot["revision"],values=RECOMMENDED.copy()),i,mod)
        if not shot["runtime"]["canApply"]: return shot["runtime"]["reason"] or shot["runtime"]["blocked"] or "They can't be applied here."
        change(directory,aid,dict(target=role,action="apply",revision=shot["revision"],runtimeRevision=shot["runtime"]["revision"]),i,mod)
    except InstallError as e: return str(e)
    except (OSError,ValueError,KeyError,TypeError,AttributeError): return "The game's settings file could not be changed."

def change(directory,aid,d,i,mod):
    role=d.get("target");action=d.get("action"); local=_local(directory,aid,role);p,raw,data,revision,owner=local
    if d.get("revision")!=revision:fail("This library preset has changed. Reopen it before saving.")
    vals=data["roles"].get(role,{})
    changed=False;backup=None
    if action=="save":
        nv=_values(d.get("values"))
        if nv!=vals:
            if nv:data["roles"][role]=nv
            else:data["roles"].pop(role,None)
            enc=(json.dumps(data,sort_keys=True,indent=2,ensure_ascii=False)+"\n").encode("utf8")
            def ch():
                if _local(directory,aid,role)[3]!=revision:fail("Another window changed the preset.")
            _atomic(p,enc,ch);changed=True
    elif action in ("apply","revert"):
        rt,_,info=_runtime(i,mod,aid,owner,role,fresh=True)
        if not rt["revision"] or d.get("runtimeRevision")!=rt["revision"]:fail(rt["reason"] if not rt["revision"] and rt["reason"] else "The mod, assignment, model, or settings changed. Reopen the preset.")
        i._guard()
        if action=="revert":
            if not rt["canRevert"]:fail("Only this library avatar's own gameplay block can be removed.")
            row=None
        else:
            if not rt["canApply"]:fail(rt["blocked"] or rt["reason"] or "This preset can't be applied here.")
            if rt["assignment"]=="manual" and d.get("confirmFile")!=rt["file"]:fail("Confirm the exact manually assigned filename first.")
            if not vals:fail("Save at least one override first, or choose Revert to inherit everything.")
            row=dict(owner=owner,asset=info["file"],size=info["size"],crc32=info["crc32"],values=vals)
        new=_edit(info["raw"],role,row)
        if new!=info["raw"]:
            def ch():
                i._guard()
                if _installed(mod)!=info["sha"] or _read_file(info["path"],LIMIT)!=info["raw"] or _local(directory,aid,role)[3]!=revision:fail("The mod, settings or library changed. Nothing was overwritten.")
                st=_plain(info["asset"]).stat()
                if _sig(st)!=info["stamp"]:fail("The assigned model changed. Nothing was overwritten.")
            backup=_atomic(info["path"],new,ch,info["raw"]);changed=True
    else:fail("Choose Save, Apply or Revert for an avatar gameplay preset.")
    return dict(snapshot(directory,aid,role,i,mod),changed=changed,backup=backup)
