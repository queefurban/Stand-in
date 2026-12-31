"""Puts the fur coat of an avatar next to it in the game, and takes it out again.

The coat is drawn by a module that VISE loads (Modmee, changed for this). It lives in the launcher's folder: the module, the coat's own
folder, and the wardrobe file of Jason or Lucia, which says that the coat is worn. Every install writes down what was there before, with a backup, and
Undo puts exactly that back. A launcher without VISE gets the core of it too, nothing more: no menu, no other plugins. Jason and Lucia can each have a coat, installed and undone on their own; the module and its settings are shared.
An avatar without fur takes its own coat off."""
import glob
import json
import os
import re
import shutil
import time

from install import InstallError, launchers, sha  # noqa: F401

HERE = os.path.dirname(os.path.abspath(__file__))
SHIP = os.path.join(HERE, "coat", "module")
VARIANT = "44e21c90"
# VISE's core, unchanged from its own release (MIT, licenses/vise). Only for a launcher that has none; one that is there is never touched.
VISE = os.path.join(HERE, "coat", "vise")
PROXY, ENGINE, BUNDLE = "xinput1_4.dll", "vise_core.dll", "vise-bundle.json"
VISE_NEEDED = (1, 2, 1)
RUNNER = re.compile(r"(?i)(vodka|tequila|larp|victory)[^\\/]*\.exe$")
# whose: the coat's folder, the outfit whose body it is drawn on, the wardrobe file (Lucia's has no number in its name)
WHO = dict(jason=dict(name="Jason", job="standin-fur-jason", coat="bd55110c", token="gp51f0a001", outfit="fe635241", wardrobe="modmee_character_072b3ff4.txt"),
           lucia=dict(name="Lucia", job="standin-fur-lucia", coat="570fcb50", token="gp51f0a002", outfit="db6ffe03", wardrobe="modmee_character.txt"))
WORN = r"(?m)^wear 0 (?:%s)" % "|".join(w["coat"] for w in WHO.values())
CORE, LOADER, HOSTS, INI = os.path.join("modmee_core", "modmee_core.dll"), "modmee.asi", os.path.join("modmee_core", "additem-hosts.txt"), "modmee.ini"
NEEDS = dict(additem="1", layered_clothing="1", garment_picture="1", additem_host_joaat="1", wear_any="1", dress_gate="0")
FRESH = dict(enabled="0", custom_looks="0", source_clothes="0", body_meshes="0", shape="0", frame="0", head_model="0", skin_match="0", stand="0", furrvi_studio="0", look_service="1", game_wardrobe="0", game_wardrobe_back="0", garment_muscles="0")
ITS_OWN = {w["wardrobe"] for w in WHO.values()}   # the module saves these itself while the game runs


def is_launcher(folder):
    try:
        here = os.listdir(folder) if folder else []
    except OSError:
        return False
    return any(RUNNER.match(n) for n in here) or {ENGINE, "vise.ini"} <= set(here)


def find_launcher(saved=None):
    """The folder of the launcher that was used last."""
    if is_launcher(saved):
        return os.path.normpath(saved)
    for f in sorted(glob.glob(os.path.join(glob.escape(os.environ.get("APPDATA", "")), "app.*", "launcher-config.json")), key=os.path.getmtime, reverse=True):
        try:
            with open(f, encoding="utf-8-sig") as h:
                exe = json.load(h)["paths"]["larpExe"]
            if os.path.isfile(exe):
                return os.path.normpath(os.path.dirname(exe))
        except (OSError, ValueError, KeyError, TypeError):
            continue
    return None


def vise_files():
    return [os.path.relpath(f, VISE) for f in sorted(glob.glob(os.path.join(glob.escape(VISE), "**", "*"), recursive=True)) if os.path.isfile(f)]


def vise_missing(folder):
    """True: VISE has to be put in. False: it is there. Raises when it is there in a way the fur can't use, or something else has its place."""
    has = lambda n: os.path.isfile(os.path.join(folder, n))
    if has(PROXY + ".off"):
        raise InstallError("VISE is switched off in your launcher's folder (xinput1_4.dll.off). The fur needs it: switch it on again, then press Install.")
    if has(PROXY) and not has(ENGINE):
        raise InstallError("Another mod loader sits in your launcher's folder (xinput1_4.dll), where VISE has to be for the fur. It was left alone. Take it out, or convert this avatar without fur.")
    if not has(ENGINE):
        return True
    if not has(PROXY):
        raise InstallError("VISE in your launcher's folder isn't complete: xinput1_4.dll is missing. Install VISE again, then press Install.")
    try:
        with open(os.path.join(folder, BUNDLE), encoding="utf-8-sig") as f:
            v = str(json.load(f)["version"])
        n = tuple(int(x) for x in re.match(r"\d+(?:\.\d+)*", v)[0].split("."))
    except (OSError, ValueError, KeyError, TypeError):
        return False   # it doesn't say; the drawing module looks for itself when the game starts
    if n < VISE_NEEDED:
        raise InstallError("Your VISE is version %s, the fur needs %s or newer. Update VISE, so that your other plugins fit it too, then press Install." % (v, ".".join(map(str, VISE_NEEDED))))
    return False


def plugins_of(folder):
    try:
        with open(os.path.join(folder, "vise.ini"), encoding="utf-8-sig", errors="replace") as h:
            m = re.search(r"^\s*plugins_dir\s*=\s*(.+?)\s*$", h.read(), re.M)
    except OSError:
        m = None
    return os.path.normpath(os.path.join(folder, m[1] if m else "plugins"))


def wear(text, on, who):
    """A wardrobe with the coat on or off. Other lines stay as they are."""
    if not text.strip():
        text = "# Modmee profile 2\nsize 0.0000\nwear 0\nwear 9\n# End Modmee profile 2\n"
    nl = "\r\n" if "\r\n" in text else "\n"
    rows = text.split(nl)

    def put(slot, item):
        at = [i for i, r in enumerate(rows) if re.match(r"wear %d(\s|$)" % slot, r)]
        if len(at) > 1:
            raise InstallError(WHO[who]["name"] + "'s wardrobe file has the same place twice, so it was left alone.")
        row = "wear %d%s" % (slot, " %s:%s" % (item, VARIANT) if item else "")
        if at:
            rows[at[0]] = row
        elif item:
            end = next((i for i, r in enumerate(rows) if r.startswith("# End")), len(rows))
            rows.insert(end, row)
    if on:
        put(0, WHO[who]["coat"]); put(9, WHO[who]["outfit"])
    elif re.search(WORN, text):
        put(0, None); put(9, None)
    return nl.join(rows)


def ini(text, game, fresh):
    nl = "\r\n" if "\r\n" in text else "\n"
    rows = [r for r in text.split(nl) if r.strip()] if text.strip() else ["%s=%s" % x for x in FRESH.items()] if fresh else []
    for k, v in dict(NEEDS, game_dir=game).items():
        at = next((i for i, r in enumerate(rows) if r.split("=")[0].strip().lower() == k), None)
        if at is None:
            rows.append("%s=%s" % (k, v))
        elif rows[at].split("=", 1)[1].strip() != v:
            rows[at] = "%s=%s" % (k, v)
    return nl.join(rows) + nl


class FurPack:
    def __init__(self, launcher, library, guard):
        """guard(): raises InstallError while anything of the game runs."""
        self.launcher, self.guard = launcher, guard
        self.plugins = plugins_of(launcher)
        self.record, self.keep = os.path.join(library, "fur-installs.json"), os.path.join(library, "fur-backups")
        self.coat = {w: os.path.join("modmee_conv", "kit", "ingame", x["job"]) for w, x in WHO.items()}

    def _all(self):
        try:
            with open(self.record, encoding="utf8") as f:
                return json.load(f)
        except FileNotFoundError:
            return []
        except ValueError:
            raise InstallError("The record of earlier fur installs can't be read: " + self.record)

    def _save(self, items):
        with open(self.record + ".new", "w", encoding="utf8") as f:
            json.dump(items, f, indent=1)
            f.flush()
            os.fsync(f.fileno())
        os.replace(self.record + ".new", self.record)

    def _here(self, items):
        return [e for e in items if os.path.normcase(e["plugins"]) == os.path.normcase(self.plugins)]

    def worn(self, who):
        try:
            with open(os.path.join(self.plugins, WHO[who]["wardrobe"]), encoding="utf8", errors="replace") as f:
                return bool(re.search(WORN, f.read()))
        except OSError:
            return False

    def _read(self, rel):
        try:
            with open(os.path.join(self.plugins, rel), encoding="utf8", newline="") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def _files(self, who):
        """What is in the launcher's folder of this one's coat."""
        d = os.path.join(self.plugins, self.coat[who])
        return [os.path.relpath(f, self.plugins) for f in glob.glob(os.path.join(glob.escape(d), "**", "*"), recursive=True) if os.path.isfile(f)]

    def _change(self, new, gone, value, who):
        """new: {file: source path or text}, gone: files that must not stay. All or nothing."""
        self.guard()
        if not os.path.isdir(self.launcher):
            raise InstallError("The launcher's folder wasn't found: " + self.launcher)
        n = 1
        while os.path.exists(os.path.join(self.keep, str(n))):
            n += 1
        bak = os.path.join(self.keep, str(n))
        os.makedirs(bak)
        entry, steps = dict(id=n, plugins=self.plugins, value=value, who=who, at=time.strftime("%Y-%m-%d %H:%M:%S"), files={}), []
        for i, (rel, src) in enumerate(list(new.items()) + [(g, None) for g in gone]):
            p = os.path.join(self.plugins, rel)
            tmp = os.path.join(bak, "new-%d" % i)
            if src is not None:
                if isinstance(src, tuple):
                    with open(tmp, "w", encoding="utf8", newline="") as f:
                        f.write(src[0])
                else:
                    shutil.copyfile(src, tmp)
                    if sha(tmp) != sha(src):
                        raise InstallError(os.path.basename(rel) + " didn't copy correctly.")
            was = sha(p) if os.path.isfile(p) else None
            now = sha(tmp) if src is not None else None
            if was == now:
                if src is not None:
                    os.remove(tmp)
                continue
            old = None
            if was:
                old = "old-%d" % i
                shutil.copy2(p, os.path.join(bak, old))
                if sha(os.path.join(bak, old)) != was:
                    raise InstallError("A file changed while it was being backed up, so nothing was changed: " + p)
            entry["files"][rel] = dict(was=was, now=now, old=old)
            steps.append((rel, tmp if src is not None else None))
        items = self._all()
        self._save(items + [entry])
        done = []
        try:
            self.guard()
            for rel, tmp in steps:
                p = os.path.join(self.plugins, rel)
                done.append(rel)
                if tmp is None:
                    os.remove(p)
                    continue
                os.makedirs(os.path.dirname(p), exist_ok=True)
                part = p + ".standin-new"
                shutil.copyfile(tmp, part)
                os.replace(part, p)
                if sha(p) != entry["files"][rel]["now"]:
                    raise InstallError(os.path.basename(rel) + " didn't copy correctly.")
                os.remove(tmp)
        except BaseException as e:
            self._back(entry, done)
            self._save(items)
            if isinstance(e, OSError):
                raise InstallError(f"Putting the fur into the launcher's folder failed: {e}")
            raise
        return entry

    def _old(self, entry, f):
        return os.path.join(self.keep, str(f.get("in", entry["id"])), f["old"])

    def _back(self, entry, only=None):
        for rel, f in entry["files"].items():
            if only is not None and rel not in only:
                continue
            p = os.path.join(self.plugins, rel)
            if os.path.isfile(p + ".standin-new"):   # a copy that broke off halfway
                os.remove(p + ".standin-new")
            if f["old"]:
                part = p + ".standin-new"
                os.makedirs(os.path.dirname(p), exist_ok=True)
                shutil.copy2(self._old(entry, f), part)
                os.replace(part, p)
            elif os.path.isfile(p):
                os.remove(p)
        self._tidy()

    def _tidy(self):
        for d in (os.path.join(self.plugins, c) for c in self.coat.values()):
            for x in sorted(glob.glob(os.path.join(glob.escape(d), "*")), reverse=True) + [d]:
                if os.path.isdir(x) and not os.listdir(x):
                    os.rmdir(x)
        for x in (os.path.join(self.launcher, "profiles"), os.path.join(self.plugins, "modmee_core")):
            if os.path.isdir(x) and not os.listdir(x):
                os.rmdir(x)

    def install(self, coat, game, value, who):
        """coat: the "coat" folder of a finished conversion. value: the avatar it belongs to, as in the mod's settings."""
        src = os.path.join(coat, WHO[who]["job"])
        files = [os.path.relpath(f, src) for f in glob.glob(os.path.join(glob.escape(src), "**", "*"), recursive=True) if os.path.isfile(f)]
        if len(files) != 8 or "coat.sif" not in files:
            raise InstallError("The fur of this avatar isn't complete. Press Convert again.")
        if any(os.path.dirname(f) != "additem-" + WHO[who]["token"] for f in files if f != "coat.sif"):
            raise InstallError("The fur of this avatar was made with an earlier version. Press Convert again, then Install.")
        new = {os.path.join(self.coat[who], f): os.path.join(src, f) for f in files}
        new[CORE] = os.path.join(SHIP, "modmee_core.dll")
        for rel in (LOADER, HOSTS):
            if not os.path.isfile(os.path.join(self.plugins, rel)):
                new[rel] = os.path.join(SHIP, os.path.basename(rel))
        new[INI] = (ini(self._read(INI), game, not os.path.isfile(os.path.join(self.plugins, INI))),)
        added = vise_missing(self.launcher)
        if added:
            files = vise_files()
            if not {PROXY, ENGINE, BUNDLE, "vise.ini"} <= set(files):
                raise InstallError("This copy of Stand-In isn't complete: VISE is missing. Your antivirus may have removed a file. Unpack the whole zip again.")
            # the loader last: it is what makes the rest start
            for f in sorted(files, key=lambda f: f == PROXY):
                new[self._up(f)] = os.path.join(VISE, f)
        mine = WHO[who]["wardrobe"]
        new[mine] = (wear(self._read(mine), True, who),)
        self._change(new, [g for g in self._files(who) if g not in new], value, who)
        self._tidy()
        return added

    def _up(self, f):
        """A file of the launcher's own folder, seen from the plugins folder like everything here."""
        return os.path.relpath(os.path.join(self.launcher, f), self.plugins)

    def _vise_stays(self, e):
        """VISE files of this install that Undo has to leave: something else uses VISE by now, or it was updated."""
        mine = [r for r in e["files"] if r in {self._up(f) for f in vise_files()}]
        others = [f for f in glob.glob(os.path.join(glob.escape(self.plugins), "*.asi")) if os.path.basename(f).lower() != LOADER] + [
            f for d in ("scripts", "packages") for f in glob.glob(os.path.join(glob.escape(self.launcher), d, "*"))]
        changed = [r for r in mine if e["files"][r]["was"] is None and os.path.isfile(os.path.join(self.plugins, r)) and sha(os.path.join(self.plugins, r)) != e["files"][r]["now"]]
        return set(mine) if others or changed else set()

    def take_off(self, value, who):
        """The next avatar has no fur: the coat must not stay on it. False when none was worn."""
        if not self.worn(who):
            return False
        w = WHO[who]["wardrobe"]
        self._change({w: (wear(self._read(w), False, who),)}, [], value, who)
        return True

    def _is_top(self, value, who):
        """The last change made for this one, if it was made for this avatar."""
        e = next((e for e in reversed(self._here(self._all())) if e.get("who", "jason") == who), None)
        return e if e and e["value"] == value else None

    def can_undo(self, value, who):
        return bool(self._is_top(value, who))

    def undo(self, value, who, check=False):
        """Back to before the install that belongs to this avatar. The other one's coat stays as it is, and with it what both need: what was
        there before then belongs to the other one's own undo. check: only says whether it would work."""
        self.guard()
        items = self._all()
        e = self._is_top(value, who)
        if not e:
            return False
        later = self._here(items[items.index(e) + 1:])
        own = [r for r in e["files"] if r == WHO[who]["wardrobe"] or os.path.dirname(r).startswith(self.coat[who])] if later else list(e["files"])
        stays = self._vise_stays(e) if not later else set()
        own = [r for r in own if r not in stays]
        for rel, f in e["files"].items():
            p = os.path.join(self.plugins, rel)
            now = sha(p) if os.path.isfile(p) else None
            if rel in own and rel not in ITS_OWN and now not in (f["now"], f["was"]):
                raise InstallError("A file of the fur was changed by something else, so nothing was put back: " + p)
            if f["old"] and sha(self._old(e, f)) != f["was"]:
                raise InstallError("A backup of the fur was changed, so nothing was put back: " + p)
        if check:
            return True
        self._back(e, own)
        for rel in e["files"]:
            if rel not in own and later:
                f, n = e["files"][rel], later[0]["files"].get(rel)
                later[0]["files"][rel] = dict(f, now=n["now"] if n else f["now"], **({"in": f.get("in", e["id"])} if f["old"] else {}))
        self._save([x for x in items if x is not e and x != e])
        return True
