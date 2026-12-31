"""One writer per library. New launchers never reuse a different build or seize an uncertain old process."""
import ctypes,hashlib,json,os,re
from pathlib import Path
import urllib.request,urllib.error
import msvcrt

class LibraryLease:
    def __init__(self,library):
        self.file=open(Path(library)/".instance.lock","a+b")
        self.locked=False
        self.file.seek(0,os.SEEK_END)
        if self.file.tell()==0:self.file.write(b"0");self.file.flush()
    def acquire(self):
        self.file.seek(0)
        try:msvcrt.locking(self.file.fileno(),msvcrt.LK_NBLCK,1)
        except OSError:return False
        self.locked=True
        return True
    def close(self):
        try:
            if self.locked:
                self.file.seek(0);msvcrt.locking(self.file.fileno(),msvcrt.LK_UNLCK,1)
        finally:self.file.close()

def build(here,version):
    p=Path(here);marker=p.parent/"LOCAL-TEST.json"
    test=None
    if marker.is_file():
        try:
            x=json.loads(marker.read_text(encoding="utf8"));v=x.get("test")
            if isinstance(v,int) and 0<v<10000:test=v
        except (OSError,ValueError,TypeError):pass
    tag=version + (f" · Local Test {test}" if test else " · Local Test" if marker.is_file() else "")
    h=hashlib.sha256()
    h.update((tag+"\0").encode())
    files=[p/"server.py",p/"VERSION",p/"launch.ps1",p/"Stand-In.cmd"]
    for folder in ("engine","ui"):
        files.extend(x for x in (p/folder).rglob("*") if x.is_file() and x.suffix.lower() in (".py",".js",".css",".html",".json",".svg",".exe") and "__pycache__" not in x.parts)
    for x in sorted(set(files),key=lambda x:x.relative_to(p).as_posix()):
        if not x.is_file():continue
        h.update(x.relative_to(p).as_posix().encode()+b"\0")
        with x.open("rb") as f:
            for b in iter(lambda:f.read(1<<20),b""):h.update(b)
        h.update(b"\0")
    return dict(version=version,label=tag,build_id=h.hexdigest(),test=test)

def process_state(pid):
    if type(pid) is not int or not 0<pid<2**32:return "unknown"
    # Only ask whether the recorded process is alive; no process mutation or taskkill.
    k=ctypes.WinDLL("kernel32",use_last_error=True)
    k.OpenProcess.argtypes=(ctypes.c_ulong,ctypes.c_int,ctypes.c_ulong);k.OpenProcess.restype=ctypes.c_void_p
    k.WaitForSingleObject.argtypes=(ctypes.c_void_p,ctypes.c_ulong);k.WaitForSingleObject.restype=ctypes.c_ulong
    k.CloseHandle.argtypes=(ctypes.c_void_p,);k.CloseHandle.restype=ctypes.c_int
    h=k.OpenProcess(0x100000,0,pid)
    if not h:return "dead" if ctypes.get_last_error()==87 else "unknown"
    try:
        q=k.WaitForSingleObject(h,0)
        return "dead" if q==0 else "alive" if q==0x102 else "unknown"
    finally:k.CloseHandle(h)

def read_record(path):
    p=Path(path)
    if not p.is_file():return None
    try:
        r=json.loads(p.read_text(encoding="utf8"))
        if not isinstance(r,dict) or type(r.get("port")) is not int or not 0<r["port"]<65536 or not re.fullmatch(r"[\w-]{32}",r.get("token","")) or type(r.get("pid")) is not int:return {}
        return r
    except (OSError,ValueError,TypeError):return {}

def probe(r):
    # Lightweight authenticated new handshake; older builds have only /api/state.
    if not r:return None
    base=f"http://127.0.0.1:{r['port']}"
    for path in ("/api/instance","/api/state"):
        try:
            q=urllib.request.Request(base+path,headers={"X-Token":r["token"]})
            with urllib.request.urlopen(q,timeout=2) as f:
                data=json.loads(f.read(1<<20))
                return data if isinstance(data,dict) else None
        except urllib.error.HTTPError as e:
            if e.code!=404:return None
        except (OSError,ValueError,TypeError):return None
    return None

def decision(record,current,owns_lock,check=probe,alive=process_state):
    if record is None:return "start" if owns_lock else "busy"
    if not record:return "blocked"
    other=check(record)
    if other is not None:
        if other.get("build_id")==current["build_id"] and other.get("pid")==record["pid"] and record.get("build_id")==current["build_id"]:
            return "reuse"
        # Older version lacks the build ID: never show its old UI as the new app.
        return "different"
    # Timeout alone is never proof of a dead writer. Only a positively dead PID plus
    # the library lease makes a stale record safe to supersede.
    return "start" if owns_lock and alive(record.get("pid"))=="dead" else "blocked"

def message(reason,label):
    if reason=="different":return f"{label} cannot open because a different Stand-In copy is using this library. Close all older Stand-In windows, then wait about 20 seconds and open this copy again. Your avatars have not been changed."
    if reason=="busy":return "Stand-In is already starting with this library. Wait a few seconds and try again. No second writer was started."
    return "Another Stand-In copy may still be using this library, but could not be verified. Close all Stand-In windows, wait about 20 seconds, then retry. If it persists, restart Windows; no library files have been replaced."
