"""Puts a converted avatar into the game, and takes it out again.

Nothing that is already there is overwritten: every install gets its own file names, the settings file is backed up,
and only one line in it changes ("to" for Lucia, "jason_to" for Jason). Undo puts that line back and removes the
files this program copied, but only while they are still exactly what it copied."""
import glob
import hashlib
import json
import os
import re
import shutil
import subprocess
import time
import tempfile

KEY = {"lucia": "to", "jason": "jason_to"}
PARTS = (".glb", ".tex", "_n.tex", "_s.tex", "_e.tex", ".dds", "_n.dds", "_s.dds", "_e.dds",
         "_springs.bin", "_hands.bin", "_faces.bin", "_weight.bin", "_cloth.bin", "_fur.bin", "_portrait.tex", "_coat_e.tex", "_coat_wet1.tex", "_coat_wet2.tex", "_coat_wet3.tex")
import weather_surface
import wet_color
PARTS += weather_surface.EXTS + wet_color.EXTS
NEEDED = (".glb", ".tex")
TOML = "viper_model_replacement.toml"
MODLOG = "viper-model-replacement.log"
NONE = "none.glb"  # the mod's settings name this file, which never exists, for a character that has no avatar
QUIET = 120  # seconds the mod's log has to be still


class InstallError(Exception):
    """Something the user has to sort out first. The text is shown as it is."""


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 22), b""):
            h.update(b)
    return h.hexdigest()


def _standin_process_names(result):
    import csv
    from io import StringIO
    unknown=["(the list of running programs couldn't be verified)"]
    if result.returncode or not result.stdout:return unknown
    try:
        rows=list(csv.reader(StringIO(result.stdout.lstrip("\\ufeff")),strict=True))
        if not rows or any(len(row)<5 or not row[0] or not row[1].strip().isdigit() for row in rows):return unknown
    except (csv.Error, ValueError, TypeError):return unknown
    prefixes=("game_scarlett","game_scarlet","vodka","viper","darner","tequila","larp","victory","clancy",
              "gta6","gta 6","gta_vi","gtavi","gta-vi","rockstarlauncher","americaslauncher","americas",
              "sixng","broadside","revictory","re victory","leonida","vicehook","vicemods","foxhound")
    return sorted({row[0].strip().lower() for row in rows if row[0].strip().lower().startswith(prefixes)})

def running():
    """Names of the game, VIper, or launcher programs that block writes; unknown process lists block too."""
    try:
        exe=os.path.join(os.environ["SystemRoot"],"System32","tasklist.exe")
        result=subprocess.run([exe, "/fo", "csv", "/nh"],capture_output=True,text=True,errors="replace",
                              creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0),timeout=20)
        return _standin_process_names(result)
    except (KeyError, OSError, subprocess.SubprocessError):
        return ["(the list of running programs couldn't be verified)"]


def is_game(folder):
    return bool(folder) and os.path.isfile(os.path.join(folder, "mods", TOML)) and os.path.isdir(os.path.join(folder, "mods", "models"))


def launchers():
    """Game folders that the mod's installer, VODKA's launchers and VIper have in their own settings."""
    out = []
    try:
        with open(os.path.join(os.environ.get("LOCALAPPDATA", ""), "VIper", "avatar-mod", "installed.json"), encoding="utf-8-sig") as h:
            out.append(json.load(h).get("game"))
    except (OSError, ValueError, AttributeError):
        pass
    for f in sorted(glob.glob(os.path.join(glob.escape(os.environ.get("APPDATA", "")), "app.*", "launcher-config.json")), key=os.path.getmtime, reverse=True):
        try:
            with open(f, encoding="utf-8-sig") as h:
                out.append(json.load(h)["paths"]["gameDir"])
        except (OSError, ValueError, KeyError, TypeError):
            pass
    try:
        with open(os.path.join(os.environ.get("LOCALAPPDATA", ""), "VIper", ".viper-update-state.toml"), encoding="utf8") as h:
            m = re.search(r"""^game_exe\s*=\s*(['"])(.+?)\1""", h.read(), re.M)
        if m:
            out.append(os.path.dirname(m[2].replace("\\\\", "\\")))
    except (OSError, ValueError):
        pass
    return [g for g in out if isinstance(g, str) and g]


def find_game(saved=None):
    for g in [saved] + launchers():
        if g and is_game(g):
            return os.path.normpath(g)
    home = os.path.expanduser("~")
    for base in (os.path.join(home, "Downloads"), os.path.join(home, "Desktop"), os.path.join(home, "Documents"), "C:\\Games", "D:\\Games", "D:\\", "E:\\"):
        for t in glob.glob(os.path.join(glob.escape(base), "*", "mods", TOML)):
            g = os.path.dirname(os.path.dirname(t))
            if is_game(g):
                return os.path.normpath(g)
    return None


def _line(raw, key):
    """The one live `key = "..."` line of the [mod] table: (start of the value, end of the value, the value)."""
    table, hits, pos = b"", [], 0
    for ln in raw.splitlines(keepends=True):
        s = ln.strip()
        if not pos: s = s.removeprefix(b"\xef\xbb\xbf").lstrip()
        if s.startswith(b"["):
            table = s
        m = re.match(rb'^[ \t]*' + key.encode() + rb'[ \t]*=[ \t]*"([^"\r\n]*)"', ln)
        if m and table == b"[mod]":
            hits.append((pos + m.start(1), pos + m.end(1), m.group(1).decode("utf8")))
        pos += len(ln)
    if len(hits) != 1:
        raise InstallError(f"The mod's settings file has {len(hits)} \"{key}\" lines where one is expected, so it was left alone.")
    return hits[0]


class Installer:
    def __init__(self, game, record, running=running, now=time.time):
        self.game, self.record, self.running, self.now = game, record, running, now
        self.mods = os.path.join(game, "mods")
        self.models = os.path.join(self.mods, "models")
        self.toml = os.path.join(self.mods, TOML)

    # ---------------------------------------------------------------- the record of what was installed
    def _all(self):
        try:
            with open(self.record, encoding="utf8") as f:
                return json.load(f)
        except FileNotFoundError:
            return []
        except ValueError:
            raise InstallError("The record of earlier installs can't be read: " + self.record)

    def _save(self, items):
        tmp = self.record + ".new"
        with open(tmp, "w", encoding="utf8") as f:
            json.dump(items, f, indent=1)
        os.replace(tmp, self.record)

    def _mine(self, items, target):
        g = os.path.normcase(os.path.abspath(self.game))
        return [i for i in items if i["target"] == target and os.path.normcase(os.path.abspath(i["game"])) == g]

    # ---------------------------------------------------------------- looking
    def blocked(self):
        """Why nothing may be changed right now, or None."""
        if not is_game(self.game):
            return "The avatar mod isn't set up in this game folder. Run its installer first."
        on = self.running()
        if on:
            return "Close the game first. Still running: " + ", ".join(on)
        try:
            left = QUIET - (self.now() - os.path.getmtime(os.path.join(self.mods, MODLOG)))
        except OSError:
            left = 0
        if left > 0:
            return f"The game only just closed. Try again in {int(left) + 1} seconds."
        return None

    def said(self, target):
        """What the avatar mod wrote about this character's avatar the last time the game ran. Only reads.
        on = it was put on, refused = the mod kept the original (cost: how badly it didn't fit), waiting = loaded but never put
        on, other = that session used another file, old = the game hasn't run since the install, none = no log."""
        import diagnostics
        statuses = self.status()
        s, p = statuses.get(target), os.path.join(self.mods, MODLOG)
        d = diagnostics.read_session(p, {t: v["file"] for t, v in statuses.items()}) if s else None
        if not d:
            return dict(what="none", log=p)
        r = dict(what="other", log=p, at=d["checked_until"], file=s["file"])
        if d["checked_until"] < os.path.getmtime(self.toml):
            return dict(r, what="old")
        status = d["characters"][target]["status"]
        if not d["incomplete"]:
            r["what"] = {"on":"on", "refused":"refused", "waiting":"waiting", "attempt":"waiting"}.get(status, "other")
        return r

    def status(self):
        with open(self.toml, "rb") as f:
            raw = f.read()
        items, out = self._all(), {}
        for t, key in KEY.items():
            v = _line(raw, key)[2]
            mine = self._mine(items, t)
            top = mine[-1] if mine else None
            on = bool(top) and v == top["value"]
            out[t] = dict(value=v, file=v.split(":", 1)[-1], ours=on, avatar=top["avatar"] if on else None, build=top.get("build") if on else None,
                          back_to=top["before"].split(":", 1)[-1] if on else None)
        return out

    # ---------------------------------------------------------------- changing
    def _guard(self):
        b = self.blocked()
        if b:
            raise InstallError(b)

    def _set(self, key, value, expect=None, before_switch=None):
        """Changes the one value, leaving every other byte as it is. Returns (old value, backup file)."""
        with open(self.toml, "rb") as f:
            raw = f.read()
        a, b, old = _line(raw, key)
        if expect is not None and old != expect:
            raise InstallError(f"The settings file was changed by something else (\"{key}\" is now \"{old}\"), so it was left alone.")
        new = raw[:a] + value.encode("utf8") + raw[b:]
        if _line(new, key)[2] != value:
            raise InstallError("The new settings line didn't read back right, so nothing was changed.")
        n, stamp = 0, time.strftime("%Y%m%d-%H%M%S", time.localtime(self.now()))
        while True:
            bak = f"{self.toml}.before-standin-{stamp}{'-' + str(n) if n else ''}.bak"
            if not os.path.exists(bak):
                break
            n += 1
        shutil.copy2(self.toml, bak)
        if sha(bak) != hashlib.sha256(raw).hexdigest():
            raise InstallError("The settings file changed while it was being backed up, so nothing was changed.")
        # A complete recovery entry (including backup name) must be durable before the
        # configuration can point at new files. No fallible ledger write follows the swap.
        tmp = None
        try:
            with tempfile.NamedTemporaryFile(dir=self.mods, prefix=".standin-toml-", suffix=".tmp", delete=False) as f:
                tmp = f.name
                f.write(new)
                f.flush()
                os.fsync(f.fileno())
            if before_switch: before_switch(old, bak)
            with open(self.toml, "rb") as f:
                if f.read() != raw:
                    raise InstallError("The settings file changed during preparation; those edits were left alone.")
            os.replace(tmp, self.toml)
            tmp = None
        finally:
            if tmp:
                try: os.unlink(tmp)
                except OSError: pass
        return old, bak

    def install(self, build, target, slug, avatar, stamp=""):
        self._guard()
        key = KEY[target]
        src = {p: os.path.join(build, "model" + p) for p in PARTS if os.path.isfile(os.path.join(build, "model" + p))}
        # Manifest pins the exact dry surface and each optional weather file. Never install a partial or stale set.
        stem_in_build = os.path.join(build, "model")
        approved = weather_surface.ready_parts(stem_in_build)
        if approved:
            approved += wet_color.ready_parts(stem_in_build)
        optional_wet = weather_surface.EXTS + wet_color.EXTS
        src = {key: value for key, value in src.items() if key not in optional_wet or key in approved}
        for p in NEEDED:
            if p not in src:
                raise InstallError("This avatar hasn't been converted yet.")
        need = sum(os.path.getsize(f) for f in src.values())
        if shutil.disk_usage(self.models).free < need + 200 * 1024 * 1024:
            raise InstallError(f"Not enough room on the game's drive: {need / 1e6:.0f} MB needed.")
        slug = re.sub(r"[^a-z0-9]+", "_", slug.lower()).strip("_") or "avatar"
        # the mod turns the game's skin grain off only for files with muspo_jason in the name
        slug, tail = slug.replace("muspo_jason", "muspo"), "muspo_jason" if target == "jason" else "lucia"
        n = 1
        while any(os.path.exists(os.path.join(self.models, f"SI_{slug}_{n}_{tail}{p}")) for p in PARTS):
            n += 1
        stem = f"SI_{slug}_{n}_{tail}"
        value, made = f"glb:{stem}.glb", []
        items = self._all()
        try:
            for p, f in src.items():
                dst = os.path.join(self.models, stem + p)
                made.append(dst)
                shutil.copyfile(f, dst)
                want = sha(f)
                if sha(dst) != want:
                    raise InstallError(f"{stem + p} didn't copy correctly.")
            entry = dict(target=target, avatar=avatar, build=stamp, game=os.path.abspath(self.game), value=value, before=None,
                         files={os.path.basename(d): sha(d) for d in made}, at=time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(self.now())))
            self._guard()  # copying takes a moment: look again right before the switch
            with open(self.toml, "rb") as f:
                entry["before"] = _line(f.read(), key)[2]
            recorded = False
            def record_before_switch(old, backup):
                nonlocal recorded
                entry["before"], entry["backup"] = old, backup
                self._save(items + [entry])
                recorded = True
                # The library may be on a different and slower disk. Check once more
                # after that write, while the old config is still in effect.
                self._guard()
            try:
                self._set(key, value, expect=entry["before"], before_switch=record_before_switch)
            except BaseException:
                if recorded:
                    # Refuse to guess if a concurrent editor, or a failed filesystem,
                    # has made our prepared assignment live. Never remove files it uses.
                    try:
                        with open(self.toml, "rb") as f:
                            cfg = f.read()
                        active = False
                        for target_key in KEY.values():
                            try: selected = _line(cfg, target_key)[2]
                            except InstallError:
                                # Current key must be readable; the other character may
                                # legitimately not be configured. Fail closed on ambiguity.
                                if target_key == key or re.search(rb"(?m)^[ \t]*" + target_key.encode() + rb"[ \t]*=", cfg): raise
                                continue
                            names = [os.path.basename(x.strip()).casefold() for x in selected.split(":",1)[-1].split("|")]
                            if (stem + ".glb").casefold() in names: active = True
                    except (OSError, UnicodeError, InstallError):
                        active = True
                    if active:
                        made.clear()
                        raise InstallError("The prepared avatar may now be selected. Its files and recovery record were kept; check Diagnostics before retrying.")
                    # Do not overwrite another writer's unrelated library changes.
                    if self._all() == items + [entry]: self._save(items)
                raise
        except BaseException as e:
            for d in made:
                if os.path.exists(d):
                    os.remove(d)
            if isinstance(e, OSError):
                raise InstallError(f"Copying into the game folder failed: {e}")
            raise
        return dict(value=value, file=stem + ".glb", before=entry["before"].split(":", 1)[-1])

    def undo(self, target):
        self._guard()
        items = self._all()
        mine = self._mine(items, target)
        if not mine:
            raise InstallError("There is nothing to undo.")
        e = mine[-1]
        back = e["before"].split(":", 1)[-1]
        for f in back.split("|"):
            if f.strip() != NONE and e["before"].startswith(("glb:", "vrm:")) and not os.path.isfile(os.path.join(self.models, f.strip())):
                raise InstallError(f"The earlier avatar's file is gone ({f.strip()}), so going back to it would leave no avatar.")
        self._set(KEY[target], e["before"], expect=e["value"])
        self._save([i for i in items if i is not e])
        kept = []
        for name, want in e["files"].items():
            p = os.path.join(self.models, name)
            if os.path.isfile(p):
                if sha(p) == want:
                    os.remove(p)
                else:
                    kept.append(name)
        return dict(file=back, kept=kept)
