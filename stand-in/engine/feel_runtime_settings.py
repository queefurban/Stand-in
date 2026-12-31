"""Explicit closed-game global toggles for the tested experimental native DLL only."""
import json,os,pathlib,re,tempfile,time
from install import InstallError
from expression_settings import _read,_revision
KEYS={
"native_effort_breath":("Effort-sensitive breathing","Uses verified movement velocity and on-foot/out-of-water guard, not game stamina."),
"native_ear_gaze":("Gentle ear gaze","Uses a fresh mapped game face gaze; only independent upright head-owned ear roots. Strong moods take priority."),
"native_wet_hair_motion":("Wet hair damping","Only typed, unlocked free hair springs. Confirm attachment mapping before enabling; shared hair weights can move hardware.")
}
def accepted(mod):
    try:
        r=json.loads(pathlib.Path(__file__).with_name("feel_builds.json").read_text("utf8"))
        sha=mod.get("sha") if mod else None
        return isinstance(sha,str) and sha in r["experimental"] and r["format"]==1
    except (OSError,TypeError,ValueError,AttributeError,KeyError):return False
def scan(raw):
    lines=raw.splitlines(True);start=None;stop=len(lines);inside=False;slots={};values=dict.fromkeys(KEYS,False)
    for i,line in enumerate(lines):
        t=line.strip()
        if t.startswith(b"["):
            if not t.endswith(b"]"):raise InstallError("An ambiguous section header was left untouched.")
            if inside:stop=i
            inside=t[1:-1].strip().lower()==b"mod"
            if inside:
                if start is not None:raise InstallError("More than one [mod] table.")
                start=i
        elif inside and not t.startswith(b"#") and b"=" in t:
            k=t.split(b"=",1)[0].strip().decode("ascii","ignore").lower()
            if k not in KEYS:continue
            m=re.fullmatch(rb"([ \t]*[^=\r\n]+=[ \t]*)(true|false)([ \t]*)(\r?\n)?",line)
            if k in slots or not m:raise InstallError("Duplicate or unsupported experimental setting. Nothing was changed.")
            slots[k]=(i,m);values[k]=m[2]==b"true"
    if start is None:raise InstallError("No [mod] settings table.")
    return lines,stop,slots,values
def snapshot(i,mod):
    if not i or not accepted(mod):
        return {"available":False,"reason":"Compiled native experiment is not installed and hash-verified. Studio calibration works without it."}
    try:
        path,raw=_read(i);_,_,_,vals=scan(raw)
        return {"available":True,"blocked":i.blocked(),"revision":_revision(path,mod["sha"],raw),"controls":[{"key":k,"label":v[0],"hint":v[1],"value":vals[k]} for k,v in KEYS.items()]}
    except (OSError,InstallError,ValueError):
        return {"available":False,"reason":"Cannot safely read these native settings."}
def save(i,mod,d):
    if not i or not accepted(mod):raise InstallError("No hash-verified experimental native DLL.")
    if d.get("scope")!="all-avatars" or not isinstance(d.get("values"),dict) or set(d["values"])!=set(KEYS) or any(type(v) is not bool for v in d["values"].values()):
        raise InstallError("Specify the three explicit global switches.")
    i._guard()
    path,raw=_read(i)
    if _revision(path,mod["sha"],raw)!=d.get("revision"):raise InstallError("Stale native settings. Reopen before saving.")
    lines,stop,slots,old=scan(raw);new=d["values"]
    if new==old:return {"changed":False,"settings":snapshot(i,mod)}
    nl=b"\r\n" if b"\r\n" in raw else b"\n";extra=[]
    for k,v in new.items():
        if old[k]==v:continue
        q=b"true" if v else b"false"
        if k in slots:
            at,m=slots[k];lines[at]=lines[at][:m.start(2)]+q+lines[at][m.end(2):]
        else:extra.append(k.encode()+b" = "+q+nl)
    if extra:
        if not lines[stop-1].endswith(b"\n"):lines[stop-1]+=nl
        lines[stop:stop]=extra
    payload=b"".join(lines)
    if scan(payload)[3]!=new:raise InstallError("Could not verify proposed toggles.")
    tmp=None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent,prefix=path.name+".feel-",suffix=".tmp",delete=False) as f:
            tmp=f.name;f.write(payload);f.flush();os.fsync(f.fileno())
        if _read(i)[1]!=raw:raise InstallError("Settings changed during preparation.")
        i._guard()
        with tempfile.NamedTemporaryFile(dir=path.parent,prefix=path.name+".before-native-feel-"+time.strftime("%Y%m%d-%H%M%S")+"-",suffix=".bak",delete=False) as f:
            bak=pathlib.Path(f.name);f.write(raw);f.flush();os.fsync(f.fileno())
        if _read(i)[1]!=raw:raise InstallError("Settings changed; not replaced.")
        i._guard();os.replace(tmp,path);tmp=None
    finally:
        if tmp:
            try:os.unlink(tmp)
            except OSError:pass
    return {"changed":True,"backup":bak.name,"settings":snapshot(i,mod)}

PUBLIC_SHA="1a8487b2d1a11924c4931289d10ef2530ac2366e1ef125de6514b8874eb6892f"
def experiment_status(i,m,folder):
    from release_tools import plain
    official=m.shipped()
    installed=m.installed()
    current=installed.get("sha") if installed else None
    own=m.ship
    candidate=None
    try:
        plain(pathlib.Path(folder)/"mod.json");plain(pathlib.Path(folder)/"viper_model_replacement.dll")
        m.ship=str(folder);candidate=m.shipped()
    except (OSError,ValueError):pass
    finally:m.ship=own
    valid=bool(candidate and accepted(candidate))
    if not valid or not official or official["sha"]!=PUBLIC_SHA:
        return {"available":False,"reason":"No complete matching native experiment and published rollback DLL in this test kit."}
    if not i:return {"available":False,"reason":"Configure the game folder before changing the native mod."}
    if current not in (PUBLIC_SHA,candidate["sha"]):
        return {"available":False,"reason":"Installed mod is not the exact published baseline or this experiment. Your custom mod was left untouched."}
    return {"available":True,"installed":current==candidate["sha"],"blocked":i.blocked(),"sha":candidate["sha"]}
def change_experiment(i,m,folder,d):
    state=experiment_status(i,m,folder)
    if not state.get("available") or state.get("blocked"):raise InstallError(state.get("blocked") or state.get("reason") or "Native experiment unavailable.")
    if d.get("sha")!=state["sha"] or d.get("confirm") is not True:raise InstallError("Confirm the exact experiment or public rollback.")
    action=d.get("action");was=m.ship
    try:
        if action=="install" and not state["installed"]:m.ship=str(folder)
        elif action=="restore" and state["installed"]:pass
        else:raise InstallError("Native mod state changed; reopen the panel.")
        # Mod.update uses the existing game guard, verifies the artifact hash, copies
        # the current DLL to backup, then atomically replaces it. Never touches game models/TOML.
        m.update()
    finally:m.ship=was
    new=experiment_status(i,m,folder)
    if not new.get("available") or new.get("installed")!=(action=="install"):raise InstallError("Native mod could not be verified after the operation.")
    return new
