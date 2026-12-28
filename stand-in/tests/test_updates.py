"""The update check, with made-up answers from GitHub. No network. py -I test_updates.py"""
import os
import sys
import time
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import updates as U  # noqa: E402
fails = 0


def ok(what, cond):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what)


A, B, C = "a" * 64, "b" * 64, "c" * 64
Z = [dict(name="Stand-In.zip")]
R = lambda tag, body="", **k: dict(dict(tag_name=tag, body=body, assets=Z, draft=False, prerelease=True), **k)
line = lambda s: f"text\r\n\r\nAvatar mod in this release: `{s}`"
L = U.read([R("v2.0.9", line(A)), R("v2.0.10", "**New in 2.0.10**\r\n\r\n- One **bold** [link](https://x.y) `code`\r\n- Two\r\n\r\nMore\r\n- not news\r\n" + line(B)), R("v3.0.0", draft=True), R("v2.9.0", assets=[]), R("nonsense"), None])
ok("newest first, by number and not by letter", [r["version"] for r in L] == ["2.0.10", "2.0.9"])
ok("drafts, empty and odd ones are left out", len(L) == 2)
ok("news without markup, only its own list", L[0]["news"] == ["One bold link code", "Two"])
ok("links stay on the project's page", L[0]["url"] == "https://github.com/queefurban/Stand-in/releases/tag/v2.0.10")
c = lambda app, **m: U.compare(L, app, m)
ok("older app is told", c("2.0.9", sha=B)["app"]["version"] == "2.0.10" and c("2.0.9", sha=B)["same_mod"] and not c("2.0.9", sha=B)["mod"])
ok("current and newer apps are left alone", not c("2.0.10", sha=B)["app"] and not c("2.1.0", sha=B)["app"])
ok("mod of an older release is old", bool(c("2.0.10", sha=A)["mod"]))
ok("mod with an older number is old", bool(c("2.0.10", sha=C, version="2.0.3")["mod"]))
ok("mod that lacks features is old", bool(c("2.0.10", sha=C, lacks=True)["mod"]))
ok("somebody's own mod isn't called old", not c("2.0.10", sha=C, version=None, lacks=False)["mod"])
ok("no mod, no claim about it", not c("2.0.10")["mod"])
ok("nothing online", U.compare([], "2.0.3", {}) == dict(app=None, mod=None))
for x in (None, {}, "x", [1, {}], [dict(tag_name="v9.9.9", assets=None)], [dict(tag_name="v9.9.9", assets=[3], body=None)]):
    ok(f"odd answer {x!r}"[:60], U.read(x) == [])
n = [0]


def fake(*_a, **_k):
    n[0] += 1
    return [R("v2.0.10", line(B))]


U.fetch, cfg, saved = fake, {}, []
u = U.Updates(cfg, lambda: saved.append(1))
ok("first look asks", u.look("2.0.9", dict(sha=B))["app"]["version"] == "2.0.10" and n[0] == 1 and saved)
ok("second look on the same day doesn't", bool(u.look("2.0.9", {})["app"]) and n[0] == 1)
ok("the same list after an update of the app is quiet", not u.look("2.0.10", {})["app"])
cfg["updates"]["at"] -= 90000
u.look("2.0.9", {})
ok("a day later it asks again", n[0] == 2)
cfg["updates"]["at"] = time.time() + 1e6
u.look("2.0.9", {})
ok("a clock that was wrong doesn't stop it", n[0] == 3)
cfg["check_updates"] = False
cfg["updates"]["at"] = 0
ok("switched off: silent and no question", not u.look("2.0.9", {})["app"] and n[0] == 3)
ok("switched off, but the button works", bool(u.look("2.0.9", {}, True)["app"]) and n[0] == 4)


def broken(*_a, **_k):
    raise OSError("no network")


U.fetch = broken
r = u.look("2.0.9", {}, True)
ok("no network: a message, and the last answer still counts", bool(r["error"]) and bool(r["app"]))
cfg.clear()
r = u.look("2.0.9", {})
ok("no network on the first start", bool(r["error"]) and not r["app"])
cfg["updates"] = "rubbish"
ok("a damaged note is ignored", not u.look("2.0.9", {})["app"])
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
