"""Which parts get fur, and whether settings are checked.  py -I test_fur_choice.py [avatar.vrm ...]"""
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import fur_choice as f  # noqa: E402

fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more else ""), flush=True)


for name, want in dict(Body="fur", Fur_Main="fur", Tail="fur", Fluff="tufts", Eyes="eyes", L_Iris="eyes", Teeth="mouth", Tongue="mouth", Claws="claws", Horns="horns", PawPads="pads", Hoodie="clothes",
                       Harness="gear", Hair="hair", Whiskers="hair", Wing_Membrane="wings", Glass="clear", Material_12=None).items():
    ok(f"{name} is {want}", f.judge(name) == want, str(f.judge(name)))
P = lambda i, m, n="Mesh", t=1000, s=True: dict(id=i, material_name=m, name=n, tris=t, skinned=s)
parts = [P("a", "Material_1", t=20000), P("b", "Eyes"), P("c", "Material_2"), P("d", "Hoodie", t=30000), P("e", "Fur", s=False)]
g = f.guess(parts)
ok("without a name the biggest open part is the body", g["a"] == (True, "body") and not g["c"][0] and not g["d"][0] and not g["e"][0], str(g))
t = [P("a", "Body", t=900), P("t", "Material.001", "Circle.002", t=900), P("r", "Metal", "Ring"), P("n", "SergalHairColor", "Side_NeckFluff"), P("h", "HairColor", "Side_Hair")]
g = f.guess(t, None, {"t", "r"})
ok("an unnamed part on the tail's bones is the tail, a ring there is not, fluff in the hair's material is fluff", g["t"] == (True, "fur") and not g["r"][0] and g["n"] == (True, "tufts") and not g["h"][0] and not f.guess(t)["t"][0], str(g))
g = f.guess([P("a", "Material_1", t=900), P("t", "Material_2", t=900)], dict(a=900, t=400), {"t"})
ok("a tail found that way doesn't keep the body from being found", g["a"] == (True, "body") and g["t"][0], str(g))
ok("automatic takes it", f.chosen(f.DEFAULT, parts) == {"a": 1.0})
ok("a tick adds, another one takes away", f.chosen(dict(f.DEFAULT, parts={"a": 0, "c": 1.5}), parts) == {"c": 1.5})
ok("picked parts only", f.chosen(dict(f.DEFAULT, mode="pick", parts={"d": 1}), parts) == {"d": 1} and f.chosen(dict(f.DEFAULT, mode="pick"), parts) == {})
ok("off by default", f.DEFAULT["amount"] == 0)
info = dict(parts=parts)
ok("parts that are gone are dropped", f.validated(dict(amount=40, parts={"zz": 1, "a": 1}), info)["parts"] == {"a": 1.0})
bad = 0
for x in (None, [], dict(amount=101), dict(amount=True), dict(amount=float("nan")), dict(length=9), dict(mode="x"), dict(parts=[]), dict(parts={"a": 3}), dict(parts={"a": "1"})):
    try:
        f.validated(x, info)
    except f.FurError:
        bad += 1
ok("wrong settings are refused", bad == 10, f"{bad} of 10")
o = f.from_old(dict(enabled=True, parts=["a", "c"], roots=1500, regions=["arms"], length_mm=6))
ok("settings of the first test carry over", f.validated(o, info)["parts"] == {"a": 1.0, "c": 1.0} and o["mode"] == "pick" and f.from_old(dict(enabled=False))["amount"] == 0)
for p in sys.argv[1:]:
    from vrm_prep import Vrm
    s = Vrm(p).summary()["fur"]
    print(os.path.basename(p), {k: v for k, v in s.items() if v[0]})
    ok("something furry found", any(v[0] for v in s.values()))
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
