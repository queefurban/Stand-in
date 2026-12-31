"""2.2.1 local inspections and immutable per-role build snapshots (no game/config writes)."""
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import stat
import tempfile
import time

class ToolError(ValueError):
    pass

ROLES = {"jason", "lucia"}
RID = re.compile(r"[0-9a-f]{24}\Z")
MAX_FILES, MAX_BYTES = 256, 4 << 30

def plain(path):
    p = Path(path).absolute()
    if os.path.normcase(str(p)) != os.path.normcase(str(p.resolve())) or p.is_symlink():
        raise ToolError("Linked files and folders aren't used for this operation.")
    if p.exists() and getattr(p.stat(), "st_file_attributes", 0) & getattr(stat,"FILE_ATTRIBUTE_REPARSE_POINT",1024):
        raise ToolError("Linked files and folders aren't used for this operation.")
    return p

def digest(path, limit=2<<30):
    p = plain(path)
    def sig(s): return s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns
    try:
        with p.open("rb") as f:
            st=os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode) or st.st_size>limit: raise ToolError("A file isn't regular or exceeds the local size limit.")
            h=hashlib.sha256()
            for block in iter(lambda:f.read(1<<20), b""): h.update(block)
            end=os.fstat(f.fileno())
            # Python 3.12 on Windows reports different semantics for Path.stat and fstat ctime.
            if sig(st)!=sig(end) or st.st_ctime_ns!=end.st_ctime_ns or sig(st)!=sig(plain(p).stat()):
                raise ToolError("A file changed while being read. Wait for it to finish saving.")
            return h.hexdigest()
    except OSError as e: raise ToolError("A required local file could not be read.") from e

def source_state(record, current, current_source=None):
    previous=record.get("source_sha256")
    if previous: return "verified" if previous==current else "stale"
    if current_source and current_source!=current: return "stale"
    return "legacy-unverified"

def atomic_json(p,obj):
    p=plain(p)
    with tempfile.NamedTemporaryFile(dir=p.parent,prefix=".standin-write-",delete=False,mode="w",encoding="utf-8") as f:
        tmp=Path(f.name)
        json.dump(obj,f,separators=(",",":"));f.flush();os.fsync(f.fileno())
    try: os.replace(tmp,p)
    finally: tmp.unlink(missing_ok=True)

def read(p,limit=1<<20):
    try:
        p=plain(p)
        if p.stat().st_size>limit: raise ValueError
        return json.loads(p.read_bytes())
    except (OSError, ValueError, TypeError) as e: raise ToolError("A local recovery or conversion record is unreadable.") from e

def inventory(src):
    src=plain(src)
    if not src.is_dir():raise ToolError("No saved conversion for this character yet.")
    out={};total=0
    for p in src.iterdir():
        if len(out)>=MAX_FILES:raise ToolError("This conversion exceeds the snapshot file limit.")
        p=plain(p)
        if not p.is_file() or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 _.-]{0,120}",p.name):
            raise ToolError("This conversion contains a linked, nested or unsupported file. Nothing was replaced.")
        size=p.stat().st_size;total+=size
        if total>MAX_BYTES:raise ToolError("This conversion exceeds the 4 GiB recovery limit.")
        out[p.name]=[size,digest(p,MAX_BYTES)]
    if not {"report.json","model.glb"}.issubset(out) or read(src/"report.json").get("ok") is not True:
        raise ToolError("Only a completed conversion with a model and report can be saved.")
    with (src/"model.glb").open("rb") as f:
        if f.read(4)!=b"glTF":raise ToolError("The converted model is not a binary GLB.")
    return out

def paths(record,role):
    if role not in ROLES:raise ToolError("Choose Jason or Lucia.")
    d=plain(record)
    return plain(d/"build"/role),plain(d/"recovery221"/role)

def space(p,entries):
    if shutil.disk_usage(p).free<sum(row[0] for row in entries.values()) + (16<<20):
        raise ToolError("Not enough free space to preserve every file. Nothing was replaced.")

def copy_verified(src,dst,listing):
    dst.mkdir(parents=False)
    for name in listing:
        shutil.copyfile(plain(src/name),plain(dst/name))
    if inventory(dst)!=listing:raise ToolError("A copied file did not match its source. The saved version was not changed.")

def cleanup_owned(path,parent):
    path=plain(path);parent=plain(parent)
    if path.parent!=parent or not (path.name.startswith(".pending-") or path.name.startswith(".swap-")):
        raise ToolError("Refused to remove a folder outside the recovery operation.")
    if path.is_dir():shutil.rmtree(path)

def checkpoint(record,role,reason="pinned"):
    if reason not in ("pinned","before-restore"): raise ToolError("Unknown save operation.")
    active,store=paths(record,role)
    listing=inventory(active);store.mkdir(parents=True,exist_ok=True);space(store,listing)
    key=secrets.token_hex(12);scratch=plain(store/(".pending-"+key));scratch.mkdir()
    try:
        copy_verified(active,scratch/"files",listing)
        meta={"format":1,"id":key,"role":role,"at":time.time(),"kind":reason,"files":listing}
        atomic_json(scratch/"manifest.json",meta)
        os.rename(scratch,plain(store/key))
        return key
    finally:
        if scratch.exists():cleanup_owned(scratch,store)

def entries(record,role):
    _,store=paths(record,role)
    if not store.is_dir():return []
    out=[]
    for p in store.iterdir():
        if not RID.fullmatch(p.name):continue
        try:
            m=read(plain(p)/"manifest.json")
            if m["id"]!=p.name or m["role"]!=role or m["format"]!=1 or m["kind"] not in ("pinned","before-restore"):continue
            out.append(dict(id=p.name,at=float(m["at"]),kind=m["kind"]))
        except (ToolError,TypeError,KeyError,ValueError):continue
    return sorted(out,key=lambda m:m["at"],reverse=True)

def recover(record,role):
    active,store=paths(record,role);journal=plain(store/"restore-in-progress.json")
    if not journal.exists():return
    key=read(journal).get("swap")
    if not isinstance(key,str) or not RID.fullmatch(key):raise ToolError("Interrupted restore has an invalid recovery record.")
    old=plain(active.parent/(".swap-old-"+key))
    if not active.exists():
        if not old.is_dir():raise ToolError("Restore was interrupted. The saved builds are still available; do not convert over this folder.")
        os.rename(old,active)
    # If both exist, the new folder was already atomically published. Its predecessor was also checkpointed.
    if old.is_dir():cleanup_owned(old,active.parent)
    journal.unlink()

def restore(record,role,key):
    if not isinstance(key,str) or not RID.fullmatch(key):raise ToolError("Choose a saved build for this character.")
    recover(record,role);active,store=paths(record,role);saved=plain(store/key)
    m=read(saved/"manifest.json");source=plain(saved/"files")
    if m.get("id")!=key or m.get("role")!=role or m.get("format")!=1 or inventory(source)!=m.get("files"):
        raise ToolError("This saved build failed its integrity check. Nothing was replaced.")
    if active.is_dir() and inventory(active)==m["files"]:return {"changed":False}
    active.parent.mkdir(parents=True,exist_ok=True)
    nonce=secrets.token_hex(12);tmp=plain(active.parent/(".swap-new-"+nonce));old=plain(active.parent/(".swap-old-"+nonce))
    space(active.parent,m["files"])
    previous=checkpoint(record,role,"before-restore") if active.exists() else None
    journal=plain(store/"restore-in-progress.json")
    try:
        copy_verified(source,tmp,m["files"])
        if active.exists():
            atomic_json(journal,{"swap":nonce});os.rename(active,old)
        try:os.rename(tmp,active)
        except OSError:
            if old.is_dir() and not active.exists():os.rename(old,active)
            raise
        if old.is_dir():cleanup_owned(old,active.parent)
        journal.unlink(missing_ok=True)
        return {"changed":True,"previous":previous}
    except OSError as e: raise ToolError("Could not exchange the build folders. Saved versions were kept; close any files in use and retry.") from e
    finally:
        if tmp.exists():cleanup_owned(tmp,active.parent)

def doctor(info,role,settings,build=None):
    """Only numeric counts/known enums escape this allowlist: no paths, names, log lines, hashes or raw metadata."""
    if role not in ROLES:raise ToolError("Choose Jason or Lucia.")
    f=info.get("found") or {};pre=info.get("preflight") or {};counts=pre.get("info") or {}
    def number(v):return v if type(v) is int and 0<=v<=2**53 else None
    triangles=number(info.get("tris"));sheet=settings.get("options",{}).get("sheet","4K")
    iface={"role":role,"triangles":triangles,"vertices":number(counts.get("vertices")),"nodes":number(info.get("bones")),
      "parts":len(info.get("parts") or []),"materials":len(info.get("materials") or []),"images":number(counts.get("images")),
      "spring_chains":len(info.get("chains") or []),"mouth_channels":len(f.get("face") or []),"eyes":number(f.get("eyes")),
      "preflight_warnings":len(pre.get("warnings") or [])}
    tier="unknown" if triangles is None else ("light" if triangles<=80000 else "moderate" if triangles<=240000 else "heavy")
    side=8192 if sheet=="8K" else 4096
    hint={"source_complexity":tier,"atlas_side_px":side,"single_rgba_atlas_mib":side*side*4//1048576,
          "last_elapsed_s":None,"last_output_triangles":None}
    if isinstance(build,dict):
        t=build.get("elapsed_s");hint["last_elapsed_s"]=round(t,1) if type(t) in (float,int) and 0<t<86400 else None
        hint["last_output_triangles"]=number(build.get("tris_after"))
    fur=settings.get("fur") or {}
    if isinstance(fur,dict) and type(fur.get("amount")) is int and 0<fur["amount"]<=100:
        hint["fur_amount"]=fur["amount"]
    if isinstance(build,dict) and isinstance(build.get("fur"),dict):
        hairs=number(build["fur"].get("hairs"))
        if hairs is not None and hairs<=100000:
            hint["fur_last_hairs"]=hairs
    findings=[]
    if iface["preflight_warnings"]:findings.append("The importer reported warnings. Review the avatar's local preflight details before converting.")
    if not iface["mouth_channels"]:findings.append("No recognized mouth channels were reported. Check the face mappings before expecting lip sync.")
    if not iface["spring_chains"]:findings.append("No spring chains were recognized; secondary motion may be unavailable.")
    if not any(p.get("skinned") for p in info.get("parts") or []):findings.append("No skinned parts were reported. Check the source rig.")
    if not findings:findings.append("No warning from these checks. In-game testing is still required.")
    return dict(format=1,checks=iface,estimate=hint,findings=findings)
