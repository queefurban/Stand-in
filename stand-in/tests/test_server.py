"""Talks to a running test server the way the window does. py -I test_server.py <test library> <a vrm> [another vrm]
Start the server first with STANDIN_LIBRARY set to a test folder whose config.json points at a made-up game."""
import http.client
import json
import os
import sys
import time
import urllib.parse

lib, vrm = sys.argv[1:3]
run = json.load(open(os.path.join(lib, "running.json"), encoding="utf8"))
fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more else ""), flush=True)


def req(method, path, body=None, token=run["token"], host=None, origin=None):
    c = http.client.HTTPConnection("127.0.0.1", run["port"], timeout=60)
    h = {"Host": host or f"127.0.0.1:{run['port']}"}
    if token:
        h["X-Token"] = token
    if origin:
        h["Origin"] = origin
    if isinstance(body, dict):
        body = json.dumps(body).encode()
    c.request(method, path, body, h)
    r = c.getresponse()
    d = r.read()
    c.close()
    try:
        d = json.loads(d)
    except ValueError:
        pass
    return r.status, d


ok("no secret: refused", req("GET", "/api/state", token=None)[0] == 403)
ok("wrong secret: refused", req("GET", "/api/state", token="x")[0] == 403)
ok("other host name: refused", req("GET", "/api/state", host="evil.example")[0] == 403)
ok("other site: refused", req("POST", "/api/undo", {"target": "lucia"}, origin="https://evil.example")[0] == 403)
for p in ("/ui/../server.py", "/ui/..%2fserver.py", "/ui/..%5cserver.py", "/ui/%2e%2e/library/running.json"):
    ok(f"outside the ui folder ({p}): refused", req("GET", p, token=None)[0] in (403, 404))
ok("F5: the empty page loads without the secret, nothing else does", req("GET", "/", token=None)[0] == 200 and req("GET", "/api/said?target=lucia", token=None)[0] == 403)
s = req("GET", "/api/state")[1]
ok("state", s["game"]["found"] and "scratchpad" in s["game"]["folder"], s["game"].get("folder"))
if "scratchpad" not in s["game"].get("folder", ""):
    sys.exit("This isn't the made-up game folder. Stopping.")

ok("not a VRM: plain message", req("POST", "/api/import?name=x.vrm", b"hello there")[0] == 400, str(req("POST", "/api/import?name=x.vrm", b"hello there")[1]))
data = open(vrm, "rb").read()
t = time.time()
code, a = req("POST", "/api/import?name=" + urllib.parse.quote(os.path.basename(vrm)), data)
ok("import", code == 200, f"{time.time() - t:.1f}s {a.get('id')} {a.get('error', '')}")
aid = a["id"]
ok("cut-off VRM: plain message", req("POST", "/api/import?name=y.vrm", data[:len(data) // 2])[0] == 400, str(req("POST", "/api/import?name=y.vrm", data[:len(data) // 2])[1]))
ok("no upload left behind", not [f for f in os.listdir(lib) if f.startswith("upload_")])
ok("preview", len(req("GET", f"/files/{aid}/preview.glb")[1]) > 1e5)
ok("source file isn't served", req("GET", f"/files/{aid}/source.vrm")[0] == 404)
ok("no way out of the library", req("GET", f"/files/{aid}/build/jason/../../avatar.json")[0] == 404)
part = max(a["info"]["parts"], key=lambda p: p["tris"])["id"]
tri = req("POST", f"/api/avatar/{aid}/piece", {"part": part, "triangle": 5})[1]["triangles"]
ok("piece under a click", 5 in tri, f"{len(tri)} triangles")
code, b = req("POST", f"/api/avatar/{aid}/settings", {"target": "jason", "hidden": ["nonsense"], "detail": {part: 99, "x": 2}, "options": {"legs": "sideways", "arms": False, "evil": 1}})
ok("settings: only sensible values kept", code == 200 and b["settings"]["hidden"] == [] and b["settings"]["detail"] == {part: 4.0} and b["settings"]["options"]["legs"] == "auto" and "evil" not in b["settings"]["options"] and not b["settings"]["options"]["arms"])
ok("fur: off at first, and every part has a guess", b["settings"]["fur"]["amount"] == 0 and set(b["info"]["fur"]) == {p["id"] for p in b["info"]["parts"]})
code, b = req("POST", f"/api/avatar/{aid}/settings", {"fur": {"amount": 60, "mode": "pick", "parts": {part: 1.5, "zz": 1}}})
ok("fur: kept, unknown parts dropped", code == 200 and b["settings"]["fur"]["amount"] == 60 and b["settings"]["fur"]["parts"] == {part: 1.5}, str(b["settings"]["fur"] if code == 200 else b))
ok("fur: nonsense refused", all(req("POST", f"/api/avatar/{aid}/settings", {"fur": x})[0] == 400 for x in ({"amount": 101}, {"parts": 3}, {"mode": "all"}, "x")))
code, b = req("POST", f"/api/avatar/{aid}/settings", {"fur": {"amount": 0}})
ok("fur: off again", code == 200 and b["settings"]["fur"]["amount"] == 0)
req("POST", f"/api/avatar/{aid}/settings", {"target": "lucia", "detail": {}, "options": {"arms": True}})
mats, chains = [str(m["index"]) for m in a["info"]["materials"]], [c["id"] for c in a["info"]["chains"]]
code, b = req("POST", f"/api/avatar/{aid}/settings", {"options": {"tail_angle": 999, "palm": "auto", "thumb": "auto", "wing_size": True, "sheet": "16K", "detail_level": "light", "face_strength": 1.5, "shoulders": -4},
                                                      "shine": {mats[0]: "wet", mats[-1]: "normal", "999": "wet", mats[1]: "evil"}, "chains": {chains[0]: {"as": "still", "soft": 99}, "zzz": {"as": "tail"}, chains[-1]: {"as": "evil"}}})
o = b["settings"]["options"]
ok("new settings: ends kept, nonsense left out", code == 200 and (o["tail_angle"], o["palm"], o["thumb"], o["wing_size"], o["sheet"], o["detail_level"], o["face_strength"], o["shoulders"]) == (60, "auto", 0, 1.0, "4K", "light", 1.5, 0), str(o)[:0])
ok("shine and swinging pieces: only known ones", b["settings"]["shine"] == {mats[0]: "wet"} and b["settings"]["chains"] == {chains[0]: {"as": "still", "soft": 4.0}})
req("POST", f"/api/avatar/{aid}/settings", {"options": {"tail_angle": 0, "face_strength": 1.0, "shoulders": "auto"}, "shine": {}, "chains": {}})
ok("portrait before converting: refused", req("POST", f"/api/avatar/{aid}/portrait", {"target": "lucia"})[0] == 400)
ok("texture that isn't a picture: refused", req("POST", f"/api/avatar/{aid}/texture?material={a['info']['materials'][0]['index']}&slot=normal", b"hello there")[0] == 400)
ok("install before converting: refused", req("POST", f"/api/avatar/{aid}/install", {"target": "lucia"})[0] == 400)


def convert(target):
    t = time.time()
    code, d = req("POST", f"/api/avatar/{aid}/convert", {"target": target})
    if code != 200:
        return d
    while (j := req("GET", "/api/state")[1]["job"])["on"]:
        if time.time() - t > 80:
            return dict(error="too slow")
        time.sleep(0.5)
    return j


code, d = req("POST", f"/api/avatar/{aid}/convert", {"target": "lucia"})
ok("second conversion at once: refused", req("POST", f"/api/avatar/{aid}/convert", {"target": "jason"})[0] == 400)
ok("remove while converting: refused", req("POST", f"/api/avatar/{aid}/remove", {})[0] == 400)
req("POST", "/api/stop", {})
time.sleep(1.5)
j = req("GET", "/api/state")[1]["job"]
ok("stop", not j["on"] and j["error"] == "Stopped.", str(j.get("error")))
t = time.time()
j = convert("lucia")
ok("convert", j.get("done") is True, f"{time.time() - t:.1f}s {j.get('error')}")
f = req("GET", f"/api/avatar/{aid}")[1]
ok("finished model is current", f["builds"]["lucia"]["current"])
req("POST", f"/api/avatar/{aid}/settings", {"detail": {part: 2}})
ok("changed settings: marked as out of date", not req("GET", f"/api/avatar/{aid}")[1]["builds"]["lucia"]["current"])
req("POST", f"/api/avatar/{aid}/settings", {"detail": {}})
ok("changed back: current again", req("GET", f"/api/avatar/{aid}")[1]["builds"]["lucia"]["current"])
was = req("GET", f"/files/{aid}/build/lucia/portrait.png")[1]
code, b = req("POST", f"/api/avatar/{aid}/settings", {"options": {"portrait_turn": -60, "portrait_zoom": 1.5}})
ok("portrait settings: the model stays current, the picture doesn't", b["builds"]["lucia"]["current"] and not b["builds"]["lucia"]["portrait_current"])
code, b = req("POST", f"/api/avatar/{aid}/portrait", {"target": "lucia"})
ok("picture taken again", code == 200 and b["builds"]["lucia"]["portrait_current"] and req("GET", f"/files/{aid}/build/lucia/portrait.png")[1] != was, str(b.get("error", "")))
code, r = req("POST", f"/api/avatar/{aid}/install", {"target": "lucia"})
ok("install says what an older mod leaves out", code == 200 and isinstance(r["result"]["left_out"], list), str(r.get("error") or r["result"]["left_out"]))
if req("GET", "/api/state")[1]["mod"]["new"]:  # an unpacked release has the mod next to it, the source hasn't
    ok("mod update with the one next to the program, and back", req("POST", "/api/mod/update", {})[0] == 200 and req("POST", "/api/mod/undo", {})[0] == 200)
else:
    ok("mod update without a newer mod: refused", req("POST", "/api/mod/update", {})[0] == 400)
ok("install into the made-up game", code == 200 and r["game"]["targets"]["lucia"]["avatar"] == aid, str(r.get("result") or r.get("error")))
code, w = req("GET", "/api/said?target=lucia")
ok("why it doesn't show up: the game hasn't run since", code == 200 and w["what"] == "old", str(w))
ok("why, for nobody: refused", req("GET", "/api/said?target=trevor")[0] == 400)
was = req("GET", "/api/state")[1].get("advanced")
req("POST", "/api/config", {"advanced": not was})
ok("advanced settings are remembered", req("GET", "/api/state")[1]["advanced"] is (not was))
req("POST", "/api/config", {"advanced": bool(was)})
ok("remove while in the game: refused", req("POST", f"/api/avatar/{aid}/remove", {})[0] == 400)
code, r = req("POST", "/api/undo", {"target": "lucia"})
ok("undo", code == 200 and r["result"]["file"] == "Vivid_lucia.glb", str(r.get("result") or r.get("error")))
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
