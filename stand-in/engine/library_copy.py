"""Read-only import from the explicitly configured old library into this isolated test library.
Never imports library-wide config/installs/tokens/mod backups or traverses links."""
from pathlib import Path
import os,json,re,secrets,shutil,hashlib
from release_tools import plain,digest,atomic_json,ToolError
from gameplay_presets import _values
ID=re.compile(r"[a-z0-9_]{1,60}\Z")
SINGLE={"avatar.json","source.vrm","preview.glb","preview-format.json","thumb.png","expression-mapping.json","rig-mapping.json","gameplay-preset.json","calibration230.json","swing.vrm","swing.glb"}
BUILDFILE=re.compile(r"(?:report\.json|job\.json|log\.txt|blender\.txt|portrait\.png|sheet(?:_[a-z0-9]+)?\.png|model(?:_[a-z0-9]+)?\.(?:glb|tex|dds|bin|json))\Z",re.I)
TEXTURE=re.compile(r"[0-9]+_(color|normal|glow)_[0-9a-f]+\.(png|jpg)\Z")
LIMIT=20<<30
def roots(dest,source):
    d=plain(dest)
    if not source:return None,d
    s=plain(source)
    if not s.is_dir() or d==s or d.is_relative_to(s) or s.is_relative_to(d):return None,d
    return s,d
def record(folder,aid):
    p=plain(folder/"avatar.json")
    try:
        if p.stat().st_size>4<<20:raise ValueError
        a=json.loads(p.read_bytes())
        if a.get("id")!=aid or not isinstance(a.get("settings"),dict) or not isinstance(a.get("info"),dict) or not isinstance(a.get("name"),str) or not isinstance(a.get("added"),(int,float)):raise ValueError
        if not plain(folder/"source.vrm").is_file():raise ValueError
        for _,slots in (a.get("textures") or {}).items():
            if not isinstance(slots,dict):raise ValueError
            for k,f in slots.items():
                if not isinstance(f,str) or not TEXTURE.fullmatch(f) or not plain(folder/"textures"/f).is_file():raise ValueError
        swing=a.get("swing_from")
        if swing and (not isinstance(swing,str) or not re.fullmatch(r"swing(?:_[0-9a-f]{10})?\.(?:vrm|glb)",swing) or not plain(folder/swing).is_file()):raise ValueError
        return a
    except (ValueError,KeyError,TypeError,AttributeError,OSError) as e:raise ToolError("The source avatar record has unsupported or missing local files.") from e
def allowed(parts):
    if len(parts)==1:return parts[0] in SINGLE or bool(re.fullmatch(r"swing_[0-9a-f]{10}\.vrm",parts[0]))
    if len(parts)==2 and parts[0]=="textures":return bool(TEXTURE.fullmatch(parts[1]))
    if len(parts)==3 and parts[0]=="build" and parts[1] in ("jason","lucia"):return bool(BUILDFILE.fullmatch(parts[2]))
    if len(parts)==4 and parts[0]=="recovery221" and parts[1] in ("jason","lucia") and re.fullmatch(r"[0-9a-f]{24}",parts[2]):return parts[3]=="manifest.json"
    if len(parts)==5 and parts[0]=="recovery221" and parts[1] in ("jason","lucia") and re.fullmatch(r"[0-9a-f]{24}",parts[2]) and parts[3]=="files":return bool(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 _.-]{0,120}",parts[4]))
    return False
def folder_ok(parts):
    if len(parts)==1:return parts[0] in ("textures","build","recovery221")
    if len(parts)==2:return parts[0] in ("build","recovery221") and parts[1] in ("jason","lucia")
    if len(parts)==3:return parts[0]=="recovery221" and parts[1] in ("jason","lucia") and bool(re.fullmatch(r"[0-9a-f]{24}",parts[2]))
    if len(parts)==4:return folder_ok(parts[:3]) and parts[3]=="files"
    return False
def manifest(folder,*,hashes=True):
    f=plain(folder)
    entries={};total=0;skipped=0
    stack=[f]
    while stack:
        base=stack.pop()
        for raw in base.iterdir():
            p=plain(raw);rel=p.relative_to(f);parts=rel.parts
            # An interrupted restore could otherwise copy neither active nor prior build.
            if p.name=="restore-in-progress.json":raise ToolError("Source avatar has an interrupted build restore; finish it in the original library first.")
            if p.is_dir():
                if folder_ok(parts):stack.append(p)
                else:skipped+=1
                continue
            if not p.is_file() or not allowed(parts):skipped+=1;continue
            size=p.stat().st_size;total+=size
            if total>LIMIT or len(entries)>2500:raise ToolError("Avatar exceeds this copy operation's size or file-count limit.")
            entries[rel.as_posix()]=[size,digest(p,LIMIT) if hashes else ""]
    if not {"avatar.json","source.vrm"}.issubset(entries):raise ToolError("Source avatar files missing.")
    return entries,total,skipped
def fingerprint(entries):
    return hashlib.sha256(json.dumps(entries,sort_keys=True,separators=(",",":")).encode()).hexdigest()
def plan(dest,source):
    s,d=roots(dest,source)
    if not s:return {"available":False,"reason":"No separate existing library is configured.","items":[]}
    items=[]
    for p in sorted(s.iterdir()):
        if not ID.fullmatch(p.name) or not (p/"avatar.json").is_file():continue
        try:
            a=record(plain(p),p.name);_,size,skip=manifest(p,hashes=False)
            exists=(d/p.name).exists()
            items.append({"id":p.name,"name":a["name"][:80],"bytes":size,"conflict":exists,"skipped":skip,"ready":True})
        except (ToolError,OSError,ValueError):
            items.append({"id":p.name,"name":"An avatar that could not be safely read","bytes":0,"ready":False,"conflict":False})
    return {"available":True,"items":items,"free":shutil.disk_usage(d).free}
def copy_avatars(dest,source,request):
    s,d=roots(dest,source)
    if s is None:raise ToolError("No separate existing library is configured.")
    choices=request.get("ids");allow_conflict=request.get("separate") is True
    if request.get("confirm") is not True or not isinstance(choices,list) or not 0<len(choices)<=150 or any(not isinstance(x,str) or not ID.fullmatch(x) for x in choices) or len(choices)!=len(set(choices)):
        raise ToolError("Choose avatars and confirm the independent copy.")
    staging=plain(d/".copy-work")
    staging.mkdir(exist_ok=True)
    results=[]
    for aid in choices:
        work=None
        try:
            src=plain(s/aid);a=record(src,aid);files,total,skip=manifest(src)
            dest_id=aid;fp=fingerprint(files)
            known=plain(d/aid)
            if known.exists():
                try:
                    if manifest(known)[0]==files:
                        results.append({"id":aid,"name":a["name"],"status":"already"});continue
                except (ToolError,OSError):pass
                if not allow_conflict:
                    results.append({"id":aid,"name":a["name"],"status":"conflict"});continue
                # Stable source fingerprint on previous independent copies prevents repeated duplicates.
                prefix=aid[:46]+"_copy_"
                for candidate in d.iterdir():
                    if candidate.name.startswith(prefix) and ID.fullmatch(candidate.name):
                        try:
                            if record(plain(candidate),candidate.name).get("copied_source_fingerprint")==fp:
                                dest_id=candidate.name;break
                        except (ToolError,OSError):pass
                if dest_id!=aid:
                    results.append({"id":dest_id,"name":a["name"],"status":"already"});continue
                dest_id=(prefix+fp[:8])[:60];suffix=2
                while (d/dest_id).exists():dest_id=(prefix+fp[:6]+"_"+str(suffix))[:60];suffix+=1
            if shutil.disk_usage(d).free<total+(32<<20):raise ToolError("Not enough free space for an independent copy.")
            work=plain(staging/secrets.token_hex(12));work.mkdir()
            for rel in files:
                tp=plain(work.joinpath(*rel.split("/")));tp.parent.mkdir(parents=True,exist_ok=True)
                shutil.copyfile(plain(src.joinpath(*rel.split("/"))),tp)
            if manifest(work)[0]!=files or manifest(src)[0]!=files:raise ToolError("Source changed during verification; no avatar was copied.")
            # All source bytes and every allowed asset are verified before changing only the
            # record identity for an explicitly selected conflict copy. No stale install record.
            if dest_id!=aid:
                a["id"]=dest_id;a["copied_source_fingerprint"]=fp;atomic_json(work/"avatar.json",a)
            target=plain(d/dest_id)
            if target.exists():raise ToolError("A destination avatar appeared during the copy. Nothing was replaced.")
            os.rename(work,target);work=None
            results.append({"id":dest_id,"name":a["name"],"status":"copied","skipped":skip})
        except (OSError,ValueError,ToolError) as e:
            results.append({"id":aid,"name":aid,"status":"refused","reason":str(e) if isinstance(e,ToolError) else "A local file could not be copied safely."})
        finally:
            if work is not None and work.exists():
                work=plain(work)
                if work.parent==staging and re.fullmatch(r"[0-9a-f]{24}",work.name):shutil.rmtree(work)
    return {"results":results}
