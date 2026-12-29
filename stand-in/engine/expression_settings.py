"""Global runtime sliders for exact, verified native builds; independent of the avatar library."""
import hashlib
import json
import math
import os
import pathlib
import re
import tempfile
import time

from install import InstallError

# Native key -> (label, default, upper bound, plain-language scope).
KEYS = {
    "native_face_gain": ("Face expressions",1,2,"Strength of mapped facial expressions."),
    "native_face_mouth": ("Mouth movement",1,3,"Strength of mapped mouth movement."),
    "native_viseme_mix": ("Authored mouth shape blend",0.25,1,"Blends available authored vowel shapes with the jaw response; not phoneme detection."),
    "native_mood_ear_gain": ("Ear reactions",1,1.5,"Scales mood reactions on supported ear chains."),
    "native_mood_tail_gain": ("Tail reactions",1,1.5,"Scales mood reactions on supported tail chains."),
}
NUM = re.compile(rb"""^([ \t]*[^=\r\n]+=[ \t]*)(['"]?)([-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[Ee][-+]?\d+)?)(\2)([ \t]*)(\r?\n)?$""")

def known(sha):
    try:
        table = json.loads(pathlib.Path(__file__).with_name("expression_builds.json").read_text("utf8"))
        return [k for k in KEYS if k in table.get(sha, [])]
    except (OSError, TypeError, ValueError, AttributeError):
        return []

def _scan(raw,keys):
    # Follow native section and key case semantics. Be stricter on duplicates and unsupported syntax:
    # never overwrite ambiguous/commented numbers or change unrelated bytes.
    lines=raw.splitlines(True); active=False; start=None; stop=len(lines); values={}; slots={}
    for i,line in enumerate(lines):
        s=line.strip()
        if s.startswith(b"["):
            if not s.endswith(b"]"):
                raise InstallError("A section heading in the game settings is ambiguous. Nothing was changed.")
            if active: stop=i
            active=s[1:-1].strip().lower()==b"mod"
            if active:
                if start is not None: raise InstallError("The game settings contain more than one [mod] table.")
                start=i
            continue
        if not active or s.startswith(b"#") or b"=" not in s: continue
        key=s.split(b"=",1)[0].strip().lower().decode("ascii","ignore")
        if key not in keys: continue
        if key in slots: raise InstallError(f"The game settings repeat {key}. Nothing was changed.")
        m=NUM.fullmatch(line)
        if not m:
            raise InstallError(f"Unsupported value for {key}. The settings file was left alone.")
        v=float(m[3])
        if not math.isfinite(v) or not 0<=v<=KEYS[key][2]:
            raise InstallError(f"{key} is outside its supported range. The settings file was left alone.")
        values[key]=v;slots[key]=(i,m)
    if start is None: raise InstallError("No [mod] table in the game settings.")
    return lines,stop,slots,{k:values.get(k,KEYS[k][1]) for k in keys}

def _read(i):
    path=pathlib.Path(i.toml)
    if os.path.normcase(str(path.absolute())) != os.path.normcase(str(path.resolve())):
        raise InstallError("The game settings use a link. Stand-In will not edit them.")
    with path.open("rb") as f: raw=f.read(1024*1024+1)
    if len(raw)>1024*1024: raise InstallError("The game settings are too large to edit safely.")
    return path,raw

def _revision(path,dll,raw):
    return hashlib.sha256(os.fsencode(os.path.normcase(str(path.absolute())))+b"\x00"+dll.encode()+b"\x00"+raw).hexdigest()

def snapshot(i,mod):
    keys=known(mod.get("sha") if mod else None)
    if not i or not keys:
        return dict(available=False, reason="No configured game and verified matching avatar mod were found." if not i else "This installed avatar mod has no verified gameplay sliders in this build.")
    try:
        path,raw=_read(i);_,_,_,vals=_scan(raw,keys); why=i.blocked()
        return dict(available=True,blocked=why,revision=_revision(path,mod["sha"],raw),controls=[
            dict(key=k,label=KEYS[k][0],value=vals[k],default=KEYS[k][1],max=KEYS[k][2],hint=KEYS[k][3]) for k in keys])
    except (OSError, InstallError, ValueError, OverflowError) as e:
        return dict(available=False,reason=str(e) if isinstance(e,InstallError) else "Could not safely read the game settings.")

def save(i,mod,d):
    keys=known(mod.get("sha") if mod else None)
    if not keys or not i: raise InstallError("No verified runtime is available for these sliders.")
    if d.get("scope")!="all-avatars" or not isinstance(d.get("values"),dict) or not d["values"]:
        raise InstallError("The all-avatars save must include changed slider values.")
    if any(k not in keys or type(v) not in (float,int) or not 0<=v<=KEYS[k][2] for k,v in d["values"].items()):
        raise InstallError("One of these settings is unsupported or outside its range.")
    i._guard()
    path,raw=_read(i)
    if _revision(path,mod["sha"],raw)!=d.get("revision"):
        raise InstallError("The game, installed mod or settings changed. Reopen Settings before saving.")
    lines,stop,slots,vals=_scan(raw,keys)
    changed={k:v for k,v in d["values"].items() if v!=vals[k]}
    if not changed: return dict(changed=False,settings=snapshot(i,mod))
    if b"\r\n" in raw: nl=b"\r\n"
    else: nl=b"\n"
    extra=[]
    for k,v in changed.items():
        encoded=str(float(v)).encode("ascii")
        if k in slots:
            index,m=slots[k]
            lines[index]=lines[index][:m.start(3)]+encoded+lines[index][m.end(3):]
        else: extra.append(k.encode()+b" = "+encoded+nl)
    if extra:
        if stop and not lines[stop-1].endswith(b"\n"): lines[stop-1]+=nl
        lines[stop:stop]=extra
    new=b"".join(lines)
    if _scan(new,keys)[3] != {**vals,**changed}: raise InstallError("The proposed settings could not be verified.")
    # Keep backup alongside the TOML (exclusive creation), then replace the original atomically.
    temp=None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent,prefix=path.name+".expressions-",suffix=".tmp",delete=False) as f:
            temp=f.name; f.write(new); f.flush(); os.fsync(f.fileno())
        if _read(i)[1]!=raw: raise InstallError("The game settings changed. Nothing was overwritten.")
        with tempfile.NamedTemporaryFile(dir=path.parent,prefix=path.name+".before-expressions-"+time.strftime("%Y%m%d-%H%M%S")+"-",suffix=".bak",delete=False) as f:
            backup=pathlib.Path(f.name); f.write(raw); f.flush(); os.fsync(f.fileno())
        if _read(i)[1]!=raw: raise InstallError("Another program changed the game settings. Nothing was overwritten.")
        os.replace(temp,path); temp=None
    finally:
        if temp is not None:
            try: os.unlink(temp)
            except OSError: pass
    return dict(changed=True,backup=backup.name,settings=snapshot(i,mod))
