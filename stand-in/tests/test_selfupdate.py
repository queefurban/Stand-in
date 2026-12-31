"""The Update button from start to end, with a made-up GitHub, game and mods folder on this PC. No network.
py -I test_selfupdate.py      about 20 seconds; starts and stops the program three times, in temporary folders only"""
import hashlib
import http.server
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import zipfile
HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(HERE, "engine"))
import selfupdate as S  # noqa: E402
import updates as U  # noqa: E402
from install import InstallError  # noqa: E402
fails = 0
h = lambda b: hashlib.sha256(b).hexdigest()
X = tempfile.mkdtemp(prefix="standin-update-")
DLL = "viper_model_replacement.dll"


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more and not cond else ""), flush=True)


def write(p, b):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.write(b if isinstance(b, bytes) else b.encode())


def tree(d):
    out = {}
    for p, ds, fs in os.walk(d):
        ds[:] = [x for x in ds if x != "__pycache__"]
        for f in fs:
            with open(os.path.join(p, f), "rb") as g:
                out[os.path.relpath(os.path.join(p, f), d).replace("\\", "/")] = h(g.read())
    return out


def release(version, dll, change=None):
    """The files of a release: this program, a made-up mod."""
    r = {}
    for p, ds, fs in os.walk(HERE):
        ds[:] = [x for x in ds if x not in ("__pycache__", "library", "tests")]
        for f in fs:
            with open(os.path.join(p, f), "rb") as g:
                r["Stand-In/" + os.path.relpath(os.path.join(p, f), HERE).replace("\\", "/")] = g.read()
    r["Stand-In/VERSION"] = version.encode()
    r["2 Open Stand-In.cmd"] = b"@echo off"
    r["Avatar mod/" + DLL] = dll
    r["Avatar mod/mod.json"] = json.dumps(dict(version=version, files={DLL: h(dll)})).encode()
    r.update(change or {})
    return {k: v for k, v in r.items() if v is not None}


def pack(version, r, top=None):
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for k, v in r.items():
            z.writestr(k if k.startswith("!") else f"{top or 'Stand-In-' + version}/{k}", v)
    return b.getvalue()


web = {}


class Web(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        b = web.get(self.path)
        self.send_response(200 if b is not None else 404)
        self.send_header("Content-Length", str(len(b or b"") + (1000 if self.path.startswith("/broken") else 0)))
        self.end_headers()
        self.wfile.write(b or b"")


srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web)
srv.daemon_threads = True
threading.Thread(target=srv.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{srv.server_address[1]}"


def entry(version, z, dll, path=None, **k):
    path = path or f"/{version}.zip"
    web[path] = z
    return dict(tag_name="v" + version, draft=False, prerelease=False, body=f"**New in {version}**\n\n- Something\n\nAvatar mod in this release: `{h(dll)}`",
                assets=[dict(name=f"Stand-In-{version}.zip", size=len(z), digest="sha256:" + h(z), browser_download_url=base + path) | k])


OLD, NEW = b"MZ old mod" * 50, b"MZ new mod" * 60
good = pack("9.9.9", release("9.9.9", NEW))

# ---- where it may load from
E = entry("9.9.9", good, NEW)
R = U.read([E])[0]
ok("the list says where the zip is, its size and its checksum", R["zip"] == base + "/9.9.9.zip" and R["size"] == len(good) and R["sha"] == h(good))
ok("another PC's address isn't taken", not S.possible(R))
real = "https://github.com/queefurban/Stand-in/releases/download/v9.9.9/Stand-In-9.9.9.zip"
ok("the project's own address is", S.possible(R | dict(zip=real)))
for u in ("http" + real[5:], real.replace("queefurban", "someone"), real.replace("github.com", "github.com.evil.org"), real.replace("github.com", "x@evil.org"), "https://github.com/queefurban/Stand-in/releases/download/../../../../x/y.zip", "file:///c:/x.zip", None):
    ok(f"not from {u}", not S.possible(R | dict(zip=u)))
ok("no checksum, no update", not S.possible(R | dict(zip=real, sha=None)) and not S.possible(U.read([entry("9.9.9", good, NEW, digest=None)])[0] | dict(zip=real)))
ok("only the release's own zip counts", U.read([entry("9.9.9", good, NEW, name="other.zip")])[0]["zip"] is None)
os.environ["STANDIN_UPDATES"] = base + "/list"

# ---- downloads that are not what they should be
said = []
tell = lambda p, t: said.append(p)


def refused(what, r):
    w = os.path.join(X, "work")
    try:
        S.prepare(r, w, tell)
        ok(what, False, "was taken")
    except InstallError as e:
        ok(what, "Nothing was changed" in str(e), str(e))


bad = lambda z, dll=NEW, **k: U.read([entry("9.9.9", z, dll, **k)])[0]
refused("a download that breaks off", bad(good, path="/broken.zip") | dict(size=len(good) + 1000))
refused("a file that was changed", bad(good) | dict(sha="0" * 64))
refused("a file that is too long", bad(good) | dict(size=len(good) - 10))
refused("nothing there", bad(good) | dict(zip=base + "/none.zip"))
refused("not a zip", bad(b"hello" * 100))
refused("half a zip", bad(good[:len(good) // 2]))
for n in ("!../evil.txt", "!Stand-In-9.9.9/../../evil.txt", "!/evil.txt", "!C:/evil.txt", "!Stand-In-9.9.9/..\\evil.txt", "!other/evil.txt"):
    z = io.BytesIO(good)
    with zipfile.ZipFile(z, "a") as f:
        f.writestr(n[1:], b"x")
    refused(f"a zip that writes to {n[1:]}", bad(z.getvalue()))
refused("another version inside", bad(pack("9.9.9", release("9.9.8", NEW))))
refused("a missing program", bad(pack("9.9.9", release("9.9.9", NEW, {"Stand-In/server.py": None}))))
refused("another mod than the text says", bad(pack("9.9.9", release("9.9.9", OLD)), NEW))
refused("a mod that doesn't fit its own list", bad(pack("9.9.9", release("9.9.9", NEW, {"Avatar mod/" + DLL: OLD}))))
refused("a program that doesn't start", bad(pack("9.9.9", release("9.9.9", NEW, {"Stand-In/engine/rig.py": b"import nothing_like_that"}))))
ok("none of them left something outside its folder", not [p for p, _, fs in os.walk(X) if "evil.txt" in fs] and not os.path.exists(os.path.join(os.path.dirname(X), "evil.txt")))
web["/9.9.9.zip"] = good
said.clear()
d = S.prepare(R, os.path.join(X, "work"), tell)
ok("a good one is taken", os.path.isfile(os.path.join(d, "Stand-In", "server.py")) and said == sorted(said))

# ---- changing the files
top = os.path.join(X, "swap", "Stand-In-2.1.1")
for k, v in release("2.1.1", OLD, {"Stand-In/engine/gone.py": b"x = 1"}).items():
    write(os.path.join(top, k), v)
write(os.path.join(top, "Stand-In", "my own file.txt"), b"mine")
ok("a release is known as one", S.root(os.path.join(top, "Stand-In")) == top)
ok("the source folder isn't", S.root(HERE) is None or os.path.isfile(os.path.join(os.path.dirname(HERE), "2 Open Stand-In.cmd")))
before, keep = tree(top), os.path.join(X, "keep")
with open(os.path.join(top, "Stand-In", "ui", "style.css"), "rb"):  # Windows won't replace a file that is open like this
    try:
        S.Swap(d, top, keep).go()
        ok("a file in use stops it", False)
    except InstallError as e:
        ok("a file in use stops it", "put back" in str(e), str(e))
ok("and everything is as before", tree(top) == before, [k for k in before if tree(top).get(k) != before[k]][:4])
s = S.Swap(d, top, keep)
s.go()
now, want = tree(top), tree(d)
ok("afterwards every file is the new one", all(now[k] == v for k, v in want.items()))
ok("the user's own file is still there", now["Stand-In/my own file.txt"] == h(b"mine"))
s.back()
ok("going back gives every old file", tree(top) == before)

# ---- the running program
STARTER = os.path.join(X, "starter.py")
write(STARTER, "import os,sys,runpy\napp=sys.argv[1]\nsys.path.insert(0,app+'/engine')\nimport install\ninstall.running.__code__=(lambda: %s).__code__\nsys.argv=[app+'/server.py','--stay','--no-window']\nsys.path.insert(0,app)\nrunpy.run_path(app+'/server.py',run_name='__main__')\n" % "['vodka.exe'] if os.path.exists(os.path.join(os.environ['STANDIN_LIBRARY'],'game-is-on')) else []")


def program(name, listing, have=OLD, on=False):
    """Starts 2.1.1 in folders of its own; returns what is needed to talk to it."""
    t = os.path.join(X, name)
    app, lib, mods, game = (os.path.join(t, *p) for p in (("Stand-In-2.1.1", "Stand-In"), ("lib",), ("VIper", "mods"), ("game",)))
    for k, v in release("2.1.1", OLD).items():
        write(os.path.join(t, "Stand-In-2.1.1", k), v)
    write(os.path.join(mods, DLL), have)
    write(os.path.join(game, "mods", "viper_model_replacement.toml"), b'to = "glb:none.glb"\r\njason_to = "glb:none.glb"\r\n')
    os.makedirs(os.path.join(game, "mods", "models"))
    write(os.path.join(lib, "config.json"), json.dumps(dict(game=game)))
    if on:
        write(os.path.join(lib, "game-is-on"), b"")
    web["/list"] = json.dumps(listing).encode()
    env = os.environ | dict(STANDIN_LIBRARY=lib, STANDIN_MODS=mods, STANDIN_UPDATES=base + "/list", LOCALAPPDATA=t)
    env.pop("STANDIN_PORT", None)
    log = open(os.path.join(t, "log.txt"), "w")
    p = subprocess.Popen([sys.executable, "-I", STARTER, app], env=env, stdout=log, stderr=log, stdin=subprocess.DEVNULL)
    f = os.path.join(lib, "running.json")
    for _ in range(100):
        if os.path.exists(f):
            break
        time.sleep(0.1)
    with open(f) as g:
        r = json.load(g)

    def ask(path, body=None):
        q = urllib.request.Request(f"http://127.0.0.1:{r['port']}{path}", headers={"X-Token": r["token"]}, data=None if body is None else json.dumps(body).encode())
        try:
            with urllib.request.urlopen(q, timeout=20) as a:
                return json.loads(a.read())
        except urllib.error.HTTPError as e:
            return json.loads(e.read())
        except OSError:
            return None

    def wait():
        for _ in range(240):
            a = ask("/api/updates/state")
            if a and not a["on"]:
                return a
            time.sleep(0.25)
        return {}

    def end():
        for q in {p.pid, (json.load(open(f)) if os.path.exists(f) else {}).get("pid", p.pid)}:
            subprocess.run(["taskkill", "/f", "/pid", str(q)], capture_output=True)
        p.wait()
        log.close()
    installed = lambda: open(os.path.join(mods, DLL), "rb").read()
    return ask, wait, end, installed, os.path.join(t, "Stand-In-2.1.1"), lib


mine = entry("2.1.1", b"x", OLD)
ask, wait, end, dll, top, lib = program("full", [E, mine], on=True)
try:
    was = tree(top)
    u = ask("/api/updates", {"now": True})
    ok("the window is offered the update", u["how"] == "app" and u["app"]["version"] == "9.9.9" and bool(u["mod"]), u)
    ask("/api/updates/install", {})
    a = wait()
    ok("with the game open it says so and changes nothing", bool(a.get("error")) and tree(top) == was and dll() == OLD, a)
    os.remove(os.path.join(lib, "game-is-on"))
    a = ask("/api/updates/install", {})
    ok("a second press while it runs is refused", "already" in (ask("/api/updates/install", {}) or {}).get("error", "already"))
    a = wait()
    s = ask("/api/state")
    ok("it comes back as the new version, under the same address", s and s["version"] == "9.9.9", (a, s and s["version"]))
    ok("and says what happened", s and "and the matching avatar mod were updated to 9.9.9" in s["note"], s and s["note"])
    ok("the new mod is in", dll() == NEW and s["mod"]["version"] == "9.9.9" and s["mod"]["undo"])
    want = tree(d) if os.path.isdir(d) else {}
    ok("no download is left behind",not os.path.exists(os.path.join(lib,"updates","new")))
    native=[x for x in os.listdir(os.path.join(lib,"updates")) if x.startswith("native-")]
    ok("native rollback checkpoint retains exact prior DLL",bool(native) and open(os.path.join(lib,"updates",native[0],"previous.dll"),"rb").read()==OLD)
    u = ask("/api/updates", {"now": True})
    ok("nothing more is offered", not u["app"] and not u["mod"] and u["how"] is None, u)
finally:
    end()

# passes the trial start, but dies when it should serve
dead = pack("9.9.9", release("9.9.9", NEW, {"Stand-In/server.py": b"import sys\nif '--check' in sys.argv:\n    print('9.9.9')\nelse:\n    sys.exit(3)\n"}))
ask, wait, end, dll, top, lib = program("dead", [entry("9.9.9", dead, NEW, path="/dead.zip"), mine])
try:
    was = tree(top)
    ask("/api/updates/install", {})
    wait()
    s = ask("/api/state")
    ok("a new version that dies: the old one is back by itself", s and s["version"] == "2.1.1" and "previous app and mod were restored" in s["note"], s and s["note"])
    ok("the previous native DLL was restored as well",dll()==OLD)
    ok("with every file as before", tree(top) == was, [k for k in was if tree(top).get(k) != was[k]][:4])
finally:
    end()

# the program is new, only the installed mod is old
ask, wait, end, dll, top, lib = program("mod", [mine, entry("2.1.0", b"y", b"older")], have=b"older")
try:
    u = ask("/api/updates", {"now": True})
    ok("only the mod is old: the one next to the program is offered", u["how"] == "mod" and not u["app"], u)
    ask("/api/updates/install", {})
    a = wait()
    ok("and put in", dll() == OLD and not a.get("error"), a)
    r = ask("/api/mod/undo", {})
    ok("going back to the earlier mod works", dll() == b"older", r)
finally:
    end()
srv.shutdown()
for _ in range(5):
    shutil.rmtree(X, ignore_errors=True)
    if not os.path.exists(X):
        break
    time.sleep(1)
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
