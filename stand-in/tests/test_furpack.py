"""The fur's installer on made-up folders. py -I test_furpack.py"""
import hashlib, os, shutil, sys, tempfile
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path.insert(0, os.path.join(ROOT, "engine"))
import furpack as F
from install import InstallError
J, WARD = "jason", F.WHO["jason"]["wardrobe"]


def tree(d):
    return {os.path.relpath(os.path.join(a, f), d): hashlib.sha256(open(os.path.join(a, f), "rb").read()).hexdigest() for a, _, fs in os.walk(d) for f in fs} | {os.path.relpath(os.path.join(a, x), d): "folder" for a, ds, _ in os.walk(d) for x in ds if x == F.WHO[J]["job"]}


def put(p, b):
    os.makedirs(os.path.dirname(p), exist_ok=True); open(p, "wb").write(b)


def coat(d, n, who="jason"):
    F_JOB = F.WHO[who]["job"]
    for i in range(7): put(os.path.join(d, F_JOB, "additem-"+F.WHO[who]["token"], "f%d" % i), b"%d-%d" % (n, i))
    put(os.path.join(d, F_JOB, "coat.sif"), b"sif%d" % n)


def refuses(what, f):
    try: f()
    except InstallError: return
    raise AssertionError("not refused: " + what)


with tempfile.TemporaryDirectory() as t:
    for fresh in (True, False):
        L = os.path.join(t, "launcher%d" % fresh); lib = os.path.join(t, "lib%d" % fresh); os.makedirs(lib); put(os.path.join(L, "vise_core.dll"), b"x"); put(os.path.join(L, "xinput1_4.dll"), b"x"); put(os.path.join(L, "vise.ini"), b"[vise]\r\nplugins_dir = my/plugins\r\n"); P = os.path.join(L, "my", "plugins"); os.makedirs(P)
        ward = b"# Modmee profile 2\r\nsize 0.1000\r\nwear 0 aaaa1111:bbbb2222\r\nwear 1\r\nwearwas 0 321aa4ad:44e21c90\r\n# End Modmee profile 2\r\n"
        if not fresh: put(os.path.join(P, WARD), ward); put(os.path.join(P, F.INI), b"enabled=1\r\nadditem=0\r\nother=7\r\n"); put(os.path.join(P, F.CORE), b"old core"); put(os.path.join(P, F.LOADER), b"own loader")
        why = [None]

        def guard():
            if why[0]: raise InstallError(why[0])
        assert F.plugins_of(L) == P and F.is_launcher(L); p = F.FurPack(L, lib, guard); a, b = os.path.join(t, "a"), os.path.join(t, "b"); coat(a, 1); coat(b, 2); start = tree(P)
        assert p.take_off("x", J) is False and tree(P) == start
        p.install(a, "C:\\g", "glb:one.glb", J); one = tree(P); w = open(os.path.join(P, WARD), newline="").read(); i = open(os.path.join(P, F.INI)).read(); assert "wear 0 bd55110c:44e21c90" in w and "wear 9 fe635241:44e21c90" in w and "additem=1" in i and "game_dir=C:\\g" in i and p.worn(J)
        assert fresh or ("wearwas 0 321aa4ad" in w and "size 0.1000" in w and "other=7" in i and "enabled=1" in i and open(os.path.join(P, F.LOADER), "rb").read() == b"own loader")
        put(os.path.join(P, p.coat[J], "additem-old", "left"), b"left over"); two0 = tree(P)
        p.install(b, "C:\\g", "glb:two.glb", J); assert not os.path.exists(os.path.join(P, p.coat[J], "additem-old", "left")); two = tree(P)
        assert p.can_undo("glb:two.glb", J) and not p.can_undo("glb:one.glb", J) and p.undo("glb:one.glb", J) is False
        p.take_off("glb:bare.glb", J); assert not p.worn(J); assert p.undo("glb:bare.glb", J) and tree(P) == two
        # a failure at every step leaves everything as it was
        real = os.replace
        for k in range(1, 12):
            n = [0]

            def bad(x, y):
                if y.startswith(P):
                    n[0] += 1
                    if n[0] == k: raise OSError("made up")
                real(x, y)
            os.replace = bad
            try: p.install(a, "C:\\other", "glb:three.glb", J); hit = False
            except InstallError: hit = True
            os.replace = real
            if not hit: assert p.undo("glb:three.glb", J)
            assert tree(P) == two, k
        why[0] = "the game runs"; refuses("while the game runs", lambda: p.install(a, "g", "v", J)); refuses("undo while the game runs", lambda: p.undo("glb:two.glb", J)); why[0] = None
        c = os.path.join(P, p.coat[J], "coat.sif"); put(c, b"changed"); refuses("a changed coat", lambda: p.undo("glb:two.glb", J)); shutil.copyfile(os.path.join(b, F.WHO[J]["job"], "coat.sif"), c)
        put(os.path.join(P, WARD), b"saved by the module"); assert p.undo("glb:two.glb", J, check=True) and p.undo("glb:two.glb", J); x, y = tree(P), dict(two0); x.pop(WARD); y.pop(WARD); assert x == y
        os.remove(os.path.join(P, p.coat[J], "additem-old", "left")); os.rmdir(os.path.join(P, p.coat[J], "additem-old")); put(os.path.join(P, F.CORE), b"changed"); refuses("a changed module", lambda: p.undo("glb:one.glb", J)); shutil.copyfile(os.path.join(F.SHIP, "modmee_core.dll"), os.path.join(P, F.CORE)); assert p.undo("glb:one.glb", J); assert tree(P) == start, (set(tree(P)) ^ set(start)); os.remove(os.path.join(b, F.WHO[J]["job"], "coat.sif")); refuses("half a coat", lambda: p.install(b, "g", "v", J))

# Jason and Lucia: each their own coat, installed and undone in any order
with tempfile.TemporaryDirectory() as t:
    L, lib = os.path.join(t, "launcher"), os.path.join(t, "lib"); os.makedirs(lib); put(os.path.join(L, "vise_core.dll"), b"x"); put(os.path.join(L, "xinput1_4.dll"), b"x"); put(os.path.join(L, "vise.ini"), b"[vise]\nplugins_dir = plugins\n"); P = os.path.join(L, "plugins")
    his, hers, a, b, c = F.WHO["jason"]["wardrobe"], F.WHO["lucia"]["wardrobe"], *(os.path.join(t, x) for x in "abc"); coat(a, 1); coat(b, 2, "lucia"); coat(c, 3)
    put(os.path.join(P, hers), b"# Modmee profile 2\r\nwear 0 aaaa1111:bbbb2222\r\nwear 3 cccc1111:bbbb2222\r\n# End\r\n"); put(os.path.join(P, F.CORE), b"old core"); put(os.path.join(P, F.INI), b"enabled=1\r\nadditem=0\r\n"); start = tree(P)
    p = F.FurPack(L, lib, lambda: None); p.install(a, "g", "glb:j.glb", "jason"); one = tree(P); assert p.worn("jason") and not p.worn("lucia")
    refuses("Jason's coat for Lucia", lambda: p.install(a, "g", "glb:l.glb", "lucia")); assert tree(P) == one
    os.rename(os.path.join(b, "standin-fur-lucia", "additem-gp51f0a002"), os.path.join(b, "standin-fur-lucia", "additem-gp51f0a001")); refuses("a coat of an earlier version", lambda: p.install(b, "g", "glb:l.glb", "lucia")); os.rename(os.path.join(b, "standin-fur-lucia", "additem-gp51f0a001"), os.path.join(b, "standin-fur-lucia", "additem-gp51f0a002")); assert tree(P) == one
    p.install(b, "g", "glb:l.glb", "lucia"); both = tree(P); assert p.worn("lucia") and p.worn("jason") and all(os.path.isfile(os.path.join(P, p.coat[w], "coat.sif")) for w in F.WHO)
    w = open(os.path.join(P, hers), newline="").read(); assert "wear 0 570fcb50:44e21c90\r\n" in w and "wear 9 db6ffe03:44e21c90\r\n" in w and "wear 3 cccc1111" in w
    only = lambda who, d: {k: v for k, v in d.items() if k == F.WHO[who]["wardrobe"] or k.startswith(p.coat[who])}
    rest = lambda d: {k: v for k, v in d.items() if k not in only("jason", d) and k not in only("lucia", d)}
    # hers first, then his
    assert p.undo("glb:l.glb", "lucia") and tree(P) == one and p.undo("glb:j.glb", "jason") and tree(P) == start and not p._all()
    # his first: hers stays whole, with the module it needs; then hers brings back what was there before both
    p.install(a, "g", "glb:j.glb", "jason"); p.install(b, "g", "glb:l.glb", "lucia"); assert tree(P) == both and p.undo("glb:j.glb", "jason", check=True) and tree(P) == both
    assert p.undo("glb:j.glb", "jason"); now = tree(P); assert only("lucia", now) == only("lucia", both) and rest(now) == rest(both) and only("jason", now) == only("jason", start) and not p.worn("jason") and p.worn("lucia")
    assert p.undo("glb:l.glb", "lucia") and tree(P) == start and not p._all()
    # three deep, the settings changed on the way (another game folder), undone in every order that is possible
    for order in ("jjl", "jlj", "ljj"):
        p.install(a, "g", "glb:j.glb", "jason"); p.install(b, "h", "glb:l.glb", "lucia"); p.install(c, "k", "glb:j2.glb", "jason"); j, last = ["glb:j2.glb", "glb:j.glb"], None
        assert p.undo("glb:j.glb", "jason") is False   # not the one he wears
        for x in order:
            before = tree(P); assert p.undo(j.pop(0) if x == "j" else "glb:l.glb", F.WHO[J] and ("jason" if x == "j" else "lucia")), order
            o = "lucia" if x == "j" else "jason"; assert only(o, before) == only(o, tree(P)), order
        assert tree(P) == start and not p._all(), order
    # one of them without fur: the other keeps theirs
    p.install(a, "g", "glb:j.glb", "jason"); p.install(b, "g", "glb:l.glb", "lucia"); assert p.take_off("glb:bare.glb", "jason") and p.worn("lucia") and not p.worn("jason") and p.undo("glb:bare.glb", "jason") and tree(P) == both

# a launcher without VISE gets its core, and loses it again with Undo
def all_of(d):
    return {k: v for k, v in tree(d).items() if v != "folder"}


with tempfile.TemporaryDirectory() as t:
    a, b = os.path.join(t, "a"), os.path.join(t, "b"); coat(a, 1); coat(b, 2, "lucia"); N = [0]

    def pc(more=()):
        N[0] += 1; L, lib = os.path.join(t, "VODKA %d & co's [x]" % N[0]), os.path.join(t, "lib%d" % N[0]); os.makedirs(lib); put(os.path.join(L, "vodka.exe"), b"MZ"); [put(os.path.join(L, n), c) for n, c in more]; assert F.is_launcher(L); return L, F.FurPack(L, lib, lambda: None)
    files = F.vise_files(); assert {"xinput1_4.dll", "vise_core.dll", "vise-bundle.json", "vise.ini", os.path.join("profiles", "1.0.2.1.json"), os.path.join("profiles", "natives.1.0.2.1.json")} <= set(files) and not [f for f in files if f.endswith(".asi")]
    whole = lambda L: all(F.sha(os.path.join(L, f)) == F.sha(os.path.join(F.VISE, f)) for f in files)
    L, p = pc(); start = all_of(L); assert p.plugins == os.path.join(L, "plugins")
    assert p.install(a, "g", "glb:j.glb", "jason") is True and whole(L) and p.worn("jason"); one = all_of(L)
    assert p.install(b, "g", "glb:l.glb", "lucia") is False and whole(L); both = all_of(L)
    assert p.undo("glb:l.glb", "lucia") and all_of(L) == one and p.undo("glb:j.glb", "jason") and all_of(L) == start and os.listdir(L).count("profiles") == 0
    p.install(a, "g", "glb:j.glb", "jason"); p.install(b, "g", "glb:l.glb", "lucia"); assert all_of(L) == both and p.undo("glb:j.glb", "jason") and whole(L) and p.worn("lucia") and p.undo("glb:l.glb", "lucia") and all_of(L) == start
    # by now something else uses it, or it was updated, or its settings were changed: it stays, whole
    for n, c in ((os.path.join("plugins", "vise-menu.asi"), b"menu"), (os.path.join("scripts", "x.luau"), b"s"), ("vise_core.dll", b"a newer one"), ("vise.ini", b"[vise]\nenable_overlay = true\n")):
        L, p = pc(); p.install(a, "g", "glb:j.glb", "jason"); put(os.path.join(L, n), c); had = {f: F.sha(os.path.join(L, f)) for f in files}
        assert p.undo("glb:j.glb", "jason") and {f: F.sha(os.path.join(L, f)) for f in files} == had and not p.worn("jason") and not os.path.exists(os.path.join(p.plugins, F.LOADER)) and open(os.path.join(L, n), "rb").read() == c, n
        assert p.install(a, "g", "glb:j.glb", "jason") is False and p.undo("glb:j.glb", "jason") and not p._all(), n
    # refused, with nothing changed
    B = lambda v: b'{"version": "%s"}' % v
    for what, more in (("another loader", [("xinput1_4.dll", b"other")]), ("switched off", [("vise_core.dll", b"x"), ("xinput1_4.dll.off", b"x")]), ("half of it", [("vise_core.dll", b"x")]),
                       ("too old", [("vise_core.dll", b"x"), ("xinput1_4.dll", b"x"), ("vise-bundle.json", B(b"0.9.5"))]), ("a little too old", [("vise_core.dll", b"x"), ("xinput1_4.dll", b"x"), ("vise-bundle.json", B(b"1.2.0"))])):
        L, p = pc(more); s = all_of(L); refuses(what, lambda: p.install(a, "g", "glb:j.glb", "jason")); assert all_of(L) == s and not p._all(), what
    # used as it is
    for v in (B(b"1.2.1"), B(b"1.3"), B(b"10.0.0-beta"), b"{}", b"\xff"):
        L, p = pc([("vise_core.dll", b"x"), ("xinput1_4.dll", b"x"), ("vise-bundle.json", v)]); s = all_of(L); assert p.install(a, "g", "glb:j.glb", "jason") is False and all(all_of(L)[k] == s[k] for k in s) and p.undo("glb:j.glb", "jason") and all_of(L) == s, v
    # a failure at every step leaves nothing behind
    L, p = pc(); s, real, k, hit = all_of(L), os.replace, 0, True
    while hit:
        k += 1; n = [0]

        def bad(x, y):
            if os.path.normpath(y).startswith(L):
                n[0] += 1
                if n[0] == k: raise OSError("made up")
            real(x, y)
        os.replace = bad
        try: p.install(a, "g", "glb:j.glb", "jason"); hit = False
        except InstallError: assert all_of(L) == s and not p._all(), k
        finally: os.replace = real
    assert k > 15 and whole(L)
    # the launcher that was used last is found, whatever its program is called; a folder that isn't one is not
    R = os.path.join(t, "Roaming"); old = os.environ.get("APPDATA"); os.environ["APPDATA"] = R
    try:
        assert F.find_launcher() is None and not F.is_launcher(t) and not F.is_launcher(None) and not F.is_launcher(os.path.join(t, "nowhere"))
        for i, exe in enumerate(("vodka-continued.exe", "strange name.exe")):
            d = os.path.join(t, "run%d" % i); put(os.path.join(d, exe), b"MZ"); c = os.path.join(R, "app.x%d" % i, "launcher-config.json"); put(c, F.json.dumps(dict(paths=dict(larpExe=os.path.join(d, exe)))).encode()); os.utime(c, (2e9 + i, 2e9 + i)); assert F.find_launcher() == d
        put(os.path.join(R, "app.y", "launcher-config.json"), b"broken"); os.utime(os.path.join(R, "app.y", "launcher-config.json"), (3e9, 3e9)); assert F.find_launcher() == d and F.find_launcher(L) == L
    finally:
        os.environ.pop("APPDATA") if old is None else os.environ.update(APPDATA=old)
print("PASS")
