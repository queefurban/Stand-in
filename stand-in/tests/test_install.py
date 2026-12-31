"""Install and undo, on a made-up game folder. py -I test_install.py (an optional synthetic TOML fixture path may also be supplied)
Works only inside a temporary folder; the real game is never touched."""
import json
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import install
import mod
from install import Installer, InstallError

real = (open(sys.argv[1], "rb").read() if len(sys.argv) > 1 else
        b'[mod]\r\nto = "glb:Vivid_lucia.glb"\r\njason_to = "glb:Muspo_jason.glb"\r\nnative_glow = 3\r\n')
fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more and not cond else ""))


def refused(what, fn, part):
    try:
        fn()
    except InstallError as e:
        ok(f"{what}: refused ({e})", part in str(e))
    else:
        ok(what + ": should have been refused", False)


with tempfile.TemporaryDirectory(prefix="standin-test-") as root:
    game, build = os.path.join(root, "game"), os.path.join(root, "build")
    models = os.path.join(game, "mods", "models")
    os.makedirs(models)
    os.makedirs(build)
    toml, log = os.path.join(game, "mods", install.TOML), os.path.join(game, "mods", install.MODLOG)
    write = lambda p, b: open(p, "wb").write(b)
    read = lambda p: open(p, "rb").read()
    write(toml, real)
    write(log, b"x")
    for n in ("Vivid_lucia.glb", "Muspo_jason.glb"):
        write(os.path.join(models, n), b"mine " + n.encode())
    for p in install.PARTS:
        if p != "_e.tex":
            write(os.path.join(build, "model" + p), os.urandom(5000) + p.encode())
    start = set(os.listdir(models))
    procs, clock = [], [time.time() + 1000]
    I = Installer(game, os.path.join(root, "installs.json"), running=lambda: procs, now=lambda: clock[0])
    changed = lambda: [(a, b) for a, b in zip(real.split(b"\r\n"), read(toml).split(b"\r\n")) if a != b]

    s = I.status()
    ok("sees what is in the game now", s["lucia"]["file"] == "Vivid_lucia.glb" and s["jason"]["file"] == "Muspo_jason.glb" and not s["lucia"]["ours"])
    procs[:] = ["vodka.exe"]
    refused("game running", lambda: I.install(build, "lucia", "x", "x"), "Close the game")
    procs[:] = []
    clock[0] = os.path.getmtime(log) + 30
    refused("game only just closed", lambda: I.install(build, "lucia", "x", "x"), "only just closed")
    clock[0] = os.path.getmtime(log) + 1000
    refused("nothing converted", lambda: I.install(root, "lucia", "x", "x"), "hasn't been converted")
    refused("nothing to undo", lambda: I.undo("lucia"), "nothing to undo")
    ok("refusals left everything alone", read(toml) == real and set(os.listdir(models)) == start)

    r = I.install(build, "lucia", "Fluffy Dragon!", "a1")
    c = changed()
    ok("Lucia: one line changed", len(c) == 1 and c[0][0] == b'to = "glb:Vivid_lucia.glb"' and c[0][1] == b'to = "glb:SI_fluffy_dragon_1_lucia.glb"')
    ok("line endings kept", read(toml).count(b"\r\n") == real.count(b"\r\n") and read(toml).count(b"\n") == real.count(b"\n"))
    ok("files copied exactly", all(read(os.path.join(models, "SI_fluffy_dragon_1_lucia" + p)) == read(os.path.join(build, "model" + p)) for p in install.PARTS if p != "_e.tex" and p not in (install.weather_surface.EXTS + install.wet_color.EXTS)))
    ok("untrusted/incomplete weather payload is not installed", all(not os.path.exists(os.path.join(models, "SI_fluffy_dragon_1_lucia" + p)) for p in install.weather_surface.EXTS))
    ok("unverified weather and soaked color sidecars were not installed", all(not os.path.exists(os.path.join(models,"SI_fluffy_dragon_1_lucia"+ext)) for ext in install.weather_surface.EXTS+install.wet_color.EXTS))
    baks = [f for f in os.listdir(os.path.dirname(toml)) if "before-standin" in f]
    ok("settings backed up", len(baks) == 1 and read(os.path.join(os.path.dirname(toml), baks[0])) == real)
    ok("status says it is ours", I.status()["lucia"]["avatar"] == "a1" and I.status()["lucia"]["back_to"] == "Vivid_lucia.glb")

    r = I.install(build, "jason", "muspo_jason", "a2")
    ok("Jason: name turns the skin grain off", r["file"] == "SI_muspo_1_muspo_jason.glb" and len(changed()) == 2)
    r = I.install(build, "lucia", "muspo_jason", "a3")
    ok("Lucia: name does not", "muspo_jason" not in r["file"])
    r = I.install(build, "lucia", "Fluffy Dragon!", "a1")
    ok("same avatar again gets a new name", r["file"] == "SI_fluffy_dragon_2_lucia.glb")
    ok("undo goes back one step", I.undo("lucia")["file"] == "SI_muspo_1_lucia.glb" and I.undo("lucia")["file"] == "SI_fluffy_dragon_1_lucia.glb")

    write(os.path.join(models, "SI_fluffy_dragon_1_lucia.tex"), b"edited by hand")
    r = I.undo("lucia")
    ok("a file edited since is kept", r["kept"] == ["SI_fluffy_dragon_1_lucia.tex"])
    os.remove(os.path.join(models, "SI_fluffy_dragon_1_lucia.tex"))
    I.undo("jason")
    ok("all undone: settings byte for byte the same", read(toml) == real)
    ok("all undone: no files left over", set(os.listdir(models)) == start)
    ok("your own avatars untouched", all(read(os.path.join(models, n)) == b"mine " + n.encode() for n in ("Vivid_lucia.glb", "Muspo_jason.glb")))

    I.install(build, "lucia", "v", "a1")
    now = read(toml)
    write(toml, now.replace(b"native_glow = 3", b"native_glow = 0"))
    I.undo("lucia")
    ok("undo keeps settings you changed in between", read(toml) == real.replace(b"native_glow = 3", b"native_glow = 0"))
    write(toml, real)
    I.install(build, "lucia", "v", "a1")
    write(toml, real)
    refused("undo after you switched by hand", lambda: I.undo("lucia"), "changed by something else")
    ok("  and your line stays", read(toml) == real)
    write(toml, real.replace(b'jason_to = "glb:Muspo_jason.glb"\r\n', b""))
    before = set(os.listdir(models))
    refused("no jason_to line", lambda: I.install(build, "jason", "v", "a1"), "left alone")
    ok("  and the copies are cleaned up", set(os.listdir(models)) == before)
    write(toml, real)
    I2 = Installer(game, os.path.join(root, "i2.json"), running=lambda: [], now=lambda: clock[0])
    I2.install(build, "jason", "v", "a1")
    os.remove(os.path.join(models, "Muspo_jason.glb"))
    refused("undo when the old avatar is gone", lambda: I2.undo("jason"), "is gone")
with tempfile.TemporaryDirectory(prefix="standin-test-") as root:
    app, lib, mods = (os.path.join(root, n) for n in ("app", "lib", "mods"))
    for d in (os.path.join(app, "mod"), lib, mods):
        os.makedirs(d)
    dll = os.path.join(mods, mod.NAME)
    write = lambda p, b: open(p, "wb").write(b)
    read = lambda p: open(p, "rb").read()
    old, new = b"old mod " + os.urandom(3000), b"new mod " + os.urandom(3000) + b"".join(mod.MARKS.values())
    busy = []

    def guard():
        if busy:
            raise InstallError("Close the game first.")

    M = mod.Mod(app, lib, guard, mods)
    build = os.path.join(root, "build")
    os.makedirs(build)
    for f in mod.FILES.values():
        write(os.path.join(build, f), b"x")
    ok("mod: missing one is noticed", not M.status()["found"] and "isn't installed" in M.fits(build, "full")[0])
    write(dll, old)
    ok("mod: a too old one is refused", "too old" in M.fits(build, "light")[0])
    refused("mod: nothing shipped", M.update, "no mod file")
    write(os.path.join(app, "mod", mod.NAME), new)
    write(os.path.join(app, "mod", "mod.json"), b'{"version": "9.1", "sha256": "' + b"0" * 64 + b'"}')
    ok("mod: a damaged one isn't offered", M.status()["new"] is None)
    write(os.path.join(app, "mod", "mod.json"), ('{"version": "9.1", "sha256": "' + install.sha(os.path.join(app, "mod", mod.NAME)) + '"}').encode())
    ok("mod: the newer one is offered", M.status()["new"] == "9.1")
    busy.append(1)
    refused("mod: game running", M.update, "Close the game")
    ok("  and it stays", read(dll) == old)
    busy.clear()
    M.update()
    ok("mod: updated, old one backed up", read(dll) == new and M.status()["version"] == "9.1" and M.status()["undo"] and M.status()["new"] is None and [read(os.path.join(lib, "mod-backups", f)) for f in os.listdir(os.path.join(lib, "mod-backups"))] == [old])
    ok("mod: takes everything now", M.fits(build, "full") == (None, []))
    refused("mod: same version again", M.update, "already installed")
    M.undo()
    ok("mod: undo brings the old one back", read(dll) == old and not M.status()["undo"] and os.listdir(mods) == [mod.NAME])
    refused("mod: nothing left to undo", M.undo, "no earlier mod")
    write(dll, new.replace(mod.MARKS["hips"], b""))
    ok("mod: says that hips and tail shrink in a crouch with an older one", M.fits(build, "full") == (None, [mod.WORDS["hips"]]))
    write(dll, new.replace(mod.MARKS["chest"], b""))
    ok("mod: says that Jason's chest gets narrow with an older one", M.fits(build, "full") == (None, [mod.WORDS["chest"]]))
    write(dll, new.replace(mod.MARKS["first"], b""))
    ok("mod: says that the head is in the way in first person with an older one", M.fits(build, "full") == (None, [mod.WORDS["first"]]))
    part = new.replace(mod.MARKS["cloth"], b"")
    write(dll, part)
    ok("mod: says what an older one leaves out", M.fits(build, "full") == (None, [mod.WORDS["cloth"]]))
    M.update()
    write(dll, b"changed by hand")
    ok("mod: no undo over a file someone else put there", not M.status()["undo"])
    refused("  also when asked", M.undo, "no earlier mod")

    # the note of the mod's own installer
    note = os.path.join(root, "avatar-mod", "installed.json")
    os.makedirs(os.path.dirname(note))
    write(dll, new[::-1])
    ok("mod: unknown version", M.status()["version"] is None)
    write(note, b'\xef\xbb\xbf{"version": "test1", "sha256": "' + install.sha(dll).upper().encode() + b'"}')
    ok("mod: version from the installer's note", M.status()["version"] == "test1")

    # a game folder fresh from the mod's installer: nobody has an avatar yet
    game = os.path.join(root, "new")
    os.makedirs(os.path.join(game, "mods", "models"))
    empty = real.replace(b"glb:Vivid_lucia.glb", b"glb:none.glb").replace(b"glb:Muspo_jason.glb", b"glb:none.glb")
    toml = os.path.join(game, "mods", install.TOML)
    write(toml, empty)
    for f in os.listdir(build):
        os.remove(os.path.join(build, f))
    for q in install.NEEDED:
        write(os.path.join(build, "model" + q), b"x" + q.encode())
    I = Installer(game, os.path.join(root, "new.json"), running=lambda: [], now=lambda: time.time() + 1000)
    ok("fresh: both are the original", [I.status()[t]["file"] for t in ("jason", "lucia")] == [install.NONE] * 2)
    I.install(build, "jason", "cat", "a1")
    I.install(build, "lucia", "cat", "a1")
    ok("fresh: both installed", I.status()["jason"]["file"] == "SI_cat_1_muspo_jason.glb" and I.status()["lucia"]["file"] == "SI_cat_1_lucia.glb")
    ok("fresh: undo goes back to the original", I.undo("jason")["file"] == install.NONE and I.undo("lucia")["file"] == install.NONE and read(toml) == empty and not os.listdir(os.path.join(game, "mods", "models")))
    for k, sub, body in (("APPDATA", os.path.join("app.x.vodka", "launcher-config.json"), json.dumps({"paths": {"gameDir": game}})),
                         ("LOCALAPPDATA", os.path.join("VIper", "avatar-mod", "installed.json"), json.dumps({"version": "1", "sha256": "", "game": game})),
                         ("LOCALAPPDATA", os.path.join("VIper", ".viper-update-state.toml"), "game_exe = '" + game + "\\game_scarlett_master.exe'\n")):
        for j in ("APPDATA", "LOCALAPPDATA"):
            os.environ[j] = os.path.join(root, "nowhere")
        os.environ[k] = os.path.join(root, k)
        f = os.path.join(root, k, sub)
        os.makedirs(os.path.dirname(f), exist_ok=True)
        write(f, body.encode())
        ok(f"finds the game through {os.path.basename(f)}", install.find_game() == os.path.normpath(game), install.find_game())
        os.remove(f)

    # why an avatar didn't show up, from the mod's own log
    game = os.path.join(root, "said")
    os.makedirs(os.path.join(game, "mods"))
    write(os.path.join(game, "mods", install.TOML), b'[mod]\r\nto = "glb:SI_cat_1_lucia.glb"\r\njason_to = "glb:Old.glb"\r\n')
    I = Installer(game, os.path.join(root, "said.json"), running=lambda: [])
    log = os.path.join(game, "mods", install.MODLOG)
    load = "[ 38.5] model-replacement: springs 4 bytes from C:\\g\\mods\\models\\{}_springs.bin\n".format
    on = "[ 38.6] model-replacement: '{}.glb' is built into the character's own mesh and follows the game's animation\n".format
    no = "[ 38.6] native_mesh: swap refused (native_strict_split): 2 outfit parts, worst cost 7266000.0; the original character stays\n"
    ok("said: no log", I.said("lucia")["what"] == "none")
    for what, text in (("other", load("Old") + on("Old")), ("other", load("Old") + no), ("waiting", "[ 1.0] 'SI_cat_1_lucia.glb' loaded\n" + load("Old") + no),
                       ("waiting", load("SI_cat_1_lucia") + no), ("on", load("SI_cat_1_lucia") + no + load("SI_cat_1_lucia") + on("SI_cat_1_lucia")),
                       ("on", load("SI_cat_1_lucia") + on("SI_cat_1_lucia") + load("Old") + no)):
        write(log, text.encode())
        os.utime(log, (time.time() + 5,) * 2)
        ok(f"said: {what}", I.said("lucia")["what"] == what)
    os.utime(log, (time.time() - 99,) * 2)
    ok("said: the game hasn't run since", I.said("lucia")["what"] == "old")
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
