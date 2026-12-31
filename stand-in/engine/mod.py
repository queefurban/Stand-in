"""The avatar mod itself: what the installed one can do, and putting in a newer one with a way back.

The mod is one file, viper_model_replacement.dll, in VIper's mods folder. A release has it in "Avatar mod" next to the program,
together with mod.json, which says its version and SHA-256. Nothing is downloaded here.
"""
import json
import os
import shutil
import time

from install import InstallError, sha
from updates import number

NAME = "viper_model_replacement.dll"
MARKS = {"coat": b"fur coat:", "detail": b"full detail", "waist": b"waist:", "fingers": b"MHND", "face": b"MFAC", "weight": b"MWGT", "cloth": b"MCLO", "twist": b"forearms turn", "portrait": b"portraits:", "hips": b"pointed at the pelvis", "chest": b" near and far (bone", "first": b"the head stays (goes under", "status212": b"SI_DIAG target="}
WORDS = {"coat": "the fur coat", "first": "a clear view in first person", "hips": "hips and a tail that keep their size in a crouch", "chest": "a chest that keeps its width on Jason", "fingers": "moving fingers", "face": "facial expressions", "weight": "heavy tails and wings", "cloth": "wing skin that hangs", "twist": "forearms that turn with the hand", "portrait": "the picture at the character switch"}
FILES = {"fingers": "model_hands.bin", "face": "model_faces.bin", "weight": "model_weight.bin", "cloth": "model_cloth.bin", "portrait": "model_portrait.tex"}


class Mod:
    def __init__(self, app, library, guard, folder=None):
        """guard(): raises InstallError while the game runs."""
        self.folder = folder or os.path.join(os.environ.get("LOCALAPPDATA", ""), "VIper", "mods")
        self.path, self.guard = os.path.join(self.folder, NAME), guard
        self.ship = next((d for d in (os.path.join(app, "mod"), os.path.join(os.path.dirname(os.path.abspath(app)), "Avatar mod")) if os.path.isfile(os.path.join(d, "mod.json"))), os.path.join(app, "mod"))
        self.keep, self.record = os.path.join(library, "mod-backups"), os.path.join(library, "mod.json")
        self._seen = (None, None)

    def installed(self):
        """{sha, can: [features]} of the mod that is in place, or None."""
        try:
            s = os.stat(self.path)
        except OSError:
            return None
        key = (s.st_mtime_ns, s.st_size)
        if self._seen[0] != key:
            with open(self.path, "rb") as f:
                b = f.read()
            self._seen = (key, dict(sha=sha(self.path), can=[k for k, m in MARKS.items() if m in b]))
        return self._seen[1]

    def shipped(self):
        """The mod that came with this release, if there is one and it is whole."""
        try:
            with open(os.path.join(self.ship, "mod.json"), encoding="utf8") as f:
                d = json.load(f)
            want = (d.get("sha256") or d["files"][NAME]).lower()
            return dict(version=str(d["version"]), sha=want) if sha(os.path.join(self.ship, NAME)) == want else None
        except (OSError, ValueError, KeyError, AttributeError, TypeError):
            return None

    def _log(self):
        try:
            with open(self.record, encoding="utf8") as f:
                return json.load(f)
        except (OSError, ValueError):
            return []

    def status(self):
        i, s, log = self.installed(), self.shipped(), self._log()
        known = {e["sha"]: e["version"] for e in log}
        try:  # the mod's own installer leaves a note of what it put in
            with open(os.path.join(os.path.dirname(self.folder), "avatar-mod", "installed.json"), encoding="utf-8-sig") as f:
                d = json.load(f)
            known[str(d["sha256"]).lower()] = str(d["version"])
        except (OSError, ValueError, KeyError, TypeError):
            pass
        if s:
            known[s["sha"]] = s["version"]
        have = number(known.get(i["sha"])) if i else None
        if s and have and (number(s["version"]) or have) < have:
            s = None  # an old copy of Stand-In next to a newer mod
        return dict(found=bool(i), sha=i["sha"] if i else None, lacks=bool(i and len(i["can"]) < len(MARKS)), version=known.get(i["sha"]) if i else None, can=i["can"] if i else [], new=s["version"] if s and (not i or i["sha"] != s["sha"]) else None,
                    undo=bool(i and log and log[-1]["sha"] == i["sha"] and log[-1].get("backup")))

    def fits(self, build, level):
        """(why this avatar can't go in with the installed mod or None, what the mod will leave out)."""
        i = self.installed()
        if not i:
            return "The avatar mod isn't installed. Run its installer, then press Install again.", []
        if "waist" not in i["can"]:
            return "Your avatar mod is too old for this version of Stand-In. Run the installer of the newer mod first.", []
        if level != "light" and "detail" not in i["can"]:
            return "Your avatar mod can't show this much detail. Update the mod, or convert again with Detail set to Light.", []
        return None, [WORDS[k] for k, f in FILES.items() if k not in i["can"] and os.path.isfile(os.path.join(build, f))] + [WORDS[k] for k in ("hips", "chest", "first") if k not in i["can"]] + ([WORDS["coat"]] if "coat" not in i["can"] and os.path.isdir(os.path.join(build, "coat")) else [])

    def _put(self, src, want):
        tmp = self.path + ".standin-new"
        try:
            shutil.copyfile(src, tmp)
            if sha(tmp) != want:
                raise InstallError("The mod's file didn't copy correctly, so the old one was kept.")
            os.replace(tmp, self.path)
        except OSError as e:
            raise InstallError(f"Windows didn't let the mod's file be changed ({e.strerror or e}). Close the game and VIper and try again.")
        finally:
            if os.path.exists(tmp):
                os.remove(tmp)

    def update(self):
        self.guard()
        s = self.shipped()
        if not s:
            raise InstallError("This copy of Stand-In has no mod file with it.")
        if not os.path.isdir(self.folder):
            raise InstallError("VIper's mods folder wasn't found: " + self.folder)
        i, bak = self.installed(), None
        if i and i["sha"] == s["sha"]:
            raise InstallError("That version is already installed.")
        if i:
            os.makedirs(self.keep, exist_ok=True)
            bak = os.path.join(self.keep, f"{i['sha'][:12]}.dll")
            if not os.path.isfile(bak) or sha(bak) != i["sha"]:
                shutil.copyfile(self.path, bak)
            if sha(bak) != i["sha"]:
                raise InstallError("The old mod couldn't be backed up, so nothing was changed.")
        self._put(os.path.join(self.ship, NAME), s["sha"])
        self._write(self._log() + [dict(sha=s["sha"], version=s["version"], backup=os.path.basename(bak) if bak else None, before=i["sha"] if i else None, at=time.strftime("%Y-%m-%d %H:%M:%S"))])
        return dict(version=s["version"])

    def undo(self):
        self.guard()
        log, i = self._log(), self.installed()
        if not log or not i or log[-1]["sha"] != i["sha"] or not log[-1].get("backup"):
            raise InstallError("There is no earlier mod to go back to.")
        e = log[-1]
        bak = os.path.join(self.keep, os.path.basename(e["backup"]))
        if not os.path.isfile(bak) or sha(bak) != e["before"]:
            raise InstallError("The backup of the earlier mod is gone or was changed: " + bak)
        self._put(bak, e["before"])
        self._write(log[:-1])
        return dict(version=next((x["version"] for x in log[:-1] if x["sha"] == e["before"]), None))

    def _write(self, log):
        with open(self.record + ".new", "w", encoding="utf8") as f:
            json.dump(log, f, indent=1)
        os.replace(self.record + ".new", self.record)
