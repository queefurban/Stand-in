"""Stand-In: the app's local half. Serves the window, keeps the avatar library, runs conversions, installs.

Runs on Blender's own Python, so nothing else has to be installed. Listens on 127.0.0.1 only, and only answers
requests that carry this start's secret. From the internet it only gets GitHub's list of releases (engine/updates.py) and, when
somebody presses Update, the new release itself (engine/selfupdate.py)."""
import hashlib
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import threading
import tempfile
import time
import traceback
import urllib.parse
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "engine"))
import install  # noqa: E402
import diagnostics  # noqa: E402
import game_pose
import release_tools as tools221
import feel_calibration
import feel_runtime_settings
import library_copy
import instance_guard
import fur_choice
import furpack
import expression_settings  # noqa: E402
import gameplay_presets  # noqa: E402
import mod  # noqa: E402
import rig  # noqa: E402
import rig_mapping  # noqa: E402
import shapes  # noqa: E402
import runner  # noqa: E402
import selfupdate  # noqa: E402
import updates  # noqa: E402
from vrm_prep import INFO_FORMAT, Vrm, VrmError  # noqa: E402
from expression_poses import profile_stamp  # noqa: E402

LIB = os.environ.get("STANDIN_LIBRARY") or os.path.join(os.path.expanduser("~"), "Stand-In library")  # launch.ps1 decides and passes it on
UI = os.path.join(HERE, "ui")
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".png": "image/png", ".jpg": "image/jpeg",
         ".glb": "model/gltf-binary", ".json": "application/json", ".txt": "text/plain; charset=utf-8", ".svg": "image/svg+xml"}
PREVIEW_FORMAT = 5  # only the derived source GLB, never the conversion or an installed model
BUILD_PICTURES = ("sheet.png", "sheet_n.png", "sheet_e.png", "model_s.tex", "portrait.png", "model_coatpreview.bin")
SERVED = re.compile(r"^(preview\.glb|thumb\.png|textures/[0-9]+_(color|normal|glow)_[0-9a-f]+\.(png|jpg)|build/(jason|lucia)/(model\.glb|model_s\.tex|model_coatpreview\.bin|sheet\.png|sheet_n\.png|sheet_e\.png|portrait\.png|log\.txt))$")
ENGINE = 7  # goes up when the converter makes something new; finished avatars of an older one are marked as out of date
# Every setting of an avatar: its start value, then True/False, a list of words, or (least, most); "auto" next to numbers means "work it out".
OPTIONS = dict(
    detail_level=("full", ("full", "balanced", "light")), sheet=("4K", ("4K", "8K")), packed=(True, bool), hide_covered=(True, bool),
    arms=(True, bool), legs=("auto", ("auto", "on", "off")), shoulders=("auto", (0, 100)), hand_fit=(True, bool), palm=("auto", (-1, 5)), thumb=(0, (-20, 45)),
    fingers=(True, bool), joints=(True, bool), twist=(True, bool),
    springs=(True, bool), auto_swing=(True, bool), tail_soft=(1.0, (0.25, 4)), ears_soft=(1.0, (0.25, 4)), hair_soft=(1.0, (0.25, 4)), wings_soft=(1.0, (0.25, 4)),
    tail_weight=(1.0, (0, 2)), wing_weight=(1.0, (0, 2)), tail_mood=(True, bool), ear_mood=(True, bool), tail_angle=(0, (-45, 60)), ear_angle=(0, (-45, 45)),
    wing_spread=(0, (-45, 45)), wing_back=(0, (-60, 60)), wing_size=(1.0, (0.5, 1.3)), cloth=(True, bool),
    face=(True, bool), face_strength=(1.0, (0, 2)), jaw=(True, bool), eyes=(True, bool),
    glow=(True, bool), normal_strength=(1.0, (0, 2)), smooth_skin=(True, bool), portrait_zoom=(1.0, (0.5, 2.5)), portrait_turn=(20, (-90, 90)), portrait_height=(0, (-25, 25)))
SHINE, KINDS = ("matte", "normal", "satin", "shiny", "wet"), ("tail", "ears", "hair", "whiskers", "wings", "still")
DEFAULTS = dict(target="lucia", hidden=[], cut={}, detail={}, shine={}, glows={}, chains={}, shapes={}, fur=fur_choice.DEFAULT, options={k: v[0] for k, v in OPTIONS.items()})
with open(os.path.join(HERE, "VERSION"), encoding="utf8") as _f:
    VERSION = _f.read().strip()
INSTANCE = instance_guard.build(HERE, VERSION)


def glow_value(v):
    """How one material glows, None for "as in the file"."""
    if not isinstance(v, dict) or v.get("how") not in ("file", "off", "all", "color"):
        return None
    n = lambda k, first, lo: min(1.0, max(lo, float(v[k]))) if isinstance(v.get(k), (int, float)) and v[k] == v[k] else first
    g = dict(how=v["how"], power=n("power", 1.0, 0.05))
    if g["how"] == "color":
        g["colors"] = [c.lower() for c in v.get("colors") or [] if isinstance(c, str) and re.fullmatch(r"#[0-9a-fA-F]{6}", c)][:6]
        g["range"] = n("range", 0.35, 0.05)
        if not g["colors"]:
            return None
    return g


def allowed_value(key, v):
    """The setting if it is one of the allowed ones, None if not."""
    first, rule = OPTIONS[key]
    if rule is bool:
        return v if isinstance(v, bool) else None
    if isinstance(rule[0], str):
        return v if v in rule else None
    if v == "auto":
        return v if first == "auto" else None
    if isinstance(v, bool) or not isinstance(v, (int, float)) or v != v:
        return None
    return min(rule[1], max(rule[0], v))


TOKEN = os.environ.pop("STANDIN_TOKEN", "")  # an update restarts the program under the same window
if not re.fullmatch(r"[\w-]{32}", TOKEN):
    TOKEN = secrets.token_urlsafe(24)
NOTE = os.environ.pop("STANDIN_NOTE", "")  # what to say after such a restart
lock = threading.RLock()


class Bad(Exception):
    """A plain sentence for the user."""


def read_json(p, default=None):
    try:
        with open(p, encoding="utf8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def write_json(p, d):
    tmp = p + ".new"
    with open(tmp, "w", encoding="utf8") as f:
        json.dump(d, f, indent=1, ensure_ascii=False)
    os.replace(tmp, p)


def leave_out_clear(a):
    """Clear layers over the eyes start hidden: the game draws everything solid. They can be ticked again."""
    s, ids = a["settings"], {p["id"] for p in a["info"]["parts"]}
    for k, v in a["info"].get("clear", {}).items():
        if v is not True:
            s["cut"][k] = sorted({*s["cut"].get(k, []), *v})
        elif len({*s["hidden"], k}) < len(ids):
            s["hidden"] = sorted({*s["hidden"], k})


# ---------------------------------------------------------------- the library
class Library:
    def __init__(self):
        os.makedirs(LIB, exist_ok=True)
        self.config = read_json(os.path.join(LIB, "config.json"), {})
        self.open = (None, None)  # the last avatar read, to answer clicks quickly

    def save_config(self):
        write_json(os.path.join(LIB, "config.json"), self.config)

    def dir(self, aid):
        if not re.fullmatch(r"[a-z0-9_]{1,60}", aid or ""):
            raise Bad("No such avatar.")
        d = os.path.join(LIB, aid)
        if not os.path.isfile(os.path.join(d, "avatar.json")):
            raise Bad("No such avatar.")
        return d

    def get(self, aid):
        """The avatar's record. One from an earlier version of the app gets the settings and findings that are new since."""
        a = read_json(os.path.join(self.dir(aid), "avatar.json"))
        s = a["settings"]
        for k, v in DEFAULTS.items():
            s.setdefault(k, json.loads(json.dumps(v)))
        s["options"] = {k: s["options"].get(k, v[0]) for k, v in OPTIONS.items()}
        s["fur"] = fur_choice.from_old(s["fur"])
        if a["info"].get("format", 0) < INFO_FORMAT:
            known = "clear" in a["info"]
            v = Vrm(os.path.join(self.dir(aid), "source.vrm"))
            a["info"] = v.summary()
            if not known:
                leave_out_clear(a)
            self.put(a)
        return a

    def put(self, a):
        write_json(os.path.join(self.dir(a["id"]), "avatar.json"), a)

    def vrm(self, aid, source_hash=None):
        source = os.path.join(self.dir(aid), "source.vrm")
        st = os.stat(source)
        key = (aid, profile_stamp(source), rig_mapping.stamp(source), st.st_size, st.st_mtime_ns, source_hash or tools221.digest(source))
        if self.open[0] != key:
            self.open = (key, Vrm(source))
        return self.open[1]

    def vrm_soon(self, aid):
        """The open avatar without reading the whole file again, as long as its size and time are the same."""
        st = os.stat(os.path.join(self.dir(aid), "source.vrm"))
        k = self.open[0]
        return self.open[1] if k and k[0] == aid and k[3:5] == (st.st_size, st.st_mtime_ns) else self.vrm(aid)

    def preview(self, aid):
        """Open the current derived preview; refresh older copies on demand, never settings, builds or installs."""
        with lock:
            d = self.dir(aid)
            path, stamp = os.path.join(d, "preview.glb"), os.path.join(d, "preview-format.json")
            source = os.path.join(d, "source.vrm")
            profile = profile_stamp(source)
            st = os.stat(source)
            digest = tools221.digest(source)
            key = {"format":PREVIEW_FORMAT, "source_sha256":digest, "expression_mapping":profile,
                   "source_size":st.st_size, "source_mtime_ns":st.st_mtime_ns}
            mapping_stamp = rig_mapping.stamp(source)
            if mapping_stamp:
                key = (dict(key) if isinstance(key,dict) else {"format":PREVIEW_FORMAT}) | {"rig_mapping":mapping_stamp}
            if os.path.isfile(path) and read_json(stamp) == key:
                return path
            # No Blender or game access. A failed rebuild leaves the old preview and avatar intact.
            tmp = None
            try:
                with tempfile.NamedTemporaryFile(dir=d, prefix=".preview-", suffix=".glb", delete=False) as f:
                    tmp = f.name
                self.vrm(aid, digest).write_copy(tmp, for_blender=False)
                os.replace(tmp, path)
                write_json(stamp, key)
            except (OSError, VrmError) as e:
                raise Bad(f"The source preview couldn't be refreshed: {e}") from e
            finally:
                if tmp and os.path.isfile(tmp):
                    os.remove(tmp)
            return path

    def job(self, a, target, *, legacy_face=False, legacy_spread=False, legacy_aliases=False, legacy_crease=False):
        """What a conversion is made from. Its fingerprint tells whether a finished one is still current."""
        d = self.dir(a["id"])
        s = a["settings"]
        tex = {m: {k: os.path.join(d, "textures", f) for k, f in slots.items()} for m, slots in a.get("textures", {}).items() if slots}
        j = dict(vrm=os.path.join(d, "source.vrm"), target=target, skeleton=os.path.join(HERE, "engine", "skeletons", target + ".json"), name=a["name"],
                 options=s["options"], hidden=sorted(s["hidden"]), cut=s["cut"], detail=s["detail"], shine=s["shine"], glows=s["glows"], chains=s["chains"], textures=tex)
        if s["shapes"]:
            j["shapes"] = s["shapes"]
        if s["fur"]["amount"] > 0:
            j["fur"] = dict(s["fur"], coat=True)
        if a.get("swing_from"):
            j["swing_from"] = os.path.join(d, a["swing_from"])
        mark = {k: v for k, v in j.items() if k not in ("vrm", "skeleton", "name", "swing_from")} | dict(files=a.get("marks", {}), swing=bool(a.get("swing_from")), engine=ENGINE)
        if a.get("swing_from"):
            mark["borrowed_spring_identity"] = 1
        gameplay_mapping = self.vrm(a["id"])._rig_profile if rig_mapping.stamp(j["vrm"]) else None
        if gameplay_mapping:
            j["rig_mapping"] = gameplay_mapping
            if (conversion_mapping := rig_mapping.conversion_stamp(gameplay_mapping, s["options"])):
                mark["rig_mapping"] = conversion_mapping
        mark["options"] = {k: v for k, v in s["options"].items() if not k.startswith("portrait_")}  # the picture alone can be taken again
        # Earlier non-default bakes applied scaling before limiting the authored
        # normals. The revised multiplier acts on that limited baseline.
        # Leave the fingerprints of unchanged 100% builds alone.
        if s["options"]["normal_strength"] != 1.0:
            mark["normal_strength_curve"] = 2
        found = a.get("info", {}).get("found", {})
        if not legacy_face and (
                (s["options"].get("face") and s["options"].get("face_strength", 1)>0 and
                 {"VisOpen","VisSpread","VisRound"}.issubset(found.get("face", [])))
                or (s["options"].get("jaw") and found.get("viseme_jaw"))):
            # Only rebuild if a new optional mouth pose or jaw source can actually affect this conversion.
            # Preview refresh itself never invalidates builds or writes to the game.
            mark["authored_viseme_geometry"] = 2 if found.get("viseme_spread_ee") and not legacy_spread and s["options"].get("face") and s["options"].get("face_strength",1)>0 and {"VisOpen","VisSpread","VisRound"}.issubset(found.get("face",[])) else 1
        if not legacy_face and not legacy_aliases and (found.get("native_alias_blink") or
                (found.get("native_alias_face") and s["options"].get("face") and s["options"].get("face_strength",1)>0)):
            mark["authored_face_aliases"] = 1
        if not legacy_crease and not legacy_face and found.get("authored_crease_groups"):
            mark["authored_crease_groups"] = 1
        return j, hashlib.sha256(json.dumps(mark, sort_keys=True).encode()).hexdigest()[:16]

    def full(self, aid):
        a, d = self.get(aid), self.dir(aid)
        a["builds"] = {}
        source_hash = None
        for t in ("jason", "lucia"):
            if os.path.isfile(os.path.join(d,"recovery221",t,"restore-in-progress.json")):
                with lock: tools221.recover(d,t)
            r = read_json(os.path.join(d, "build", t, "report.json"))
            if r and r.get("ok"):
                r["current"] = r.get("mark") == self.job(a, t)[1]
                r["engine_old"] = r.get("engine", 1) != ENGINE or (not r["current"] and r.get("mark") in (self.job(a, t, legacy_face=True)[1], self.job(a, t, legacy_spread=True, legacy_aliases=True, legacy_crease=True)[1], self.job(a,t,legacy_crease=True)[1]))
                if source_hash is None:
                    sourcepath=os.path.join(d,"source.vrm")
                    source_hash=tools221.digest(sourcepath) if os.path.isfile(sourcepath) else ""
                r["source_status"]=tools221.source_state(r,source_hash,a.get("source_sha256")) if source_hash else "source-unavailable"
                if r["source_status"]=="stale": r["current"]=False
                r["pictures"] = [n for n in BUILD_PICTURES if os.path.isfile(os.path.join(d, "build", t, n))]
                r["portrait_current"] = r.get("portrait") == {k: v for k, v in a["settings"]["options"].items() if k.startswith("portrait_")}
                a["builds"][t] = r
        sourcepath=os.path.join(d,"source.vrm")
        try:
            a["fur_source_sha256"]=source_hash or (tools221.digest(sourcepath) if os.path.isfile(sourcepath) else "")
        except tools221.ToolError:
            a["fur_source_sha256"]=""  # Doctor/recovery must still open when the source is unavailable.
        return a

    def list(self):
        out = []
        for n in os.listdir(LIB):
            a = read_json(os.path.join(LIB, n, "avatar.json"))
            if a:
                out.append(dict(id=a["id"], name=a["name"], added=a["added"], target=a["settings"]["target"], thumb=os.path.isfile(os.path.join(LIB, n, "thumb.png")),
                                built=[t for t in ("jason", "lucia") if os.path.isfile(os.path.join(LIB, n, "build", t, "report.json"))]))
        return sorted(out, key=lambda a: a["added"])

    def add(self, tmp, filename):
        name = os.path.splitext(os.path.basename(filename.replace("\\", "/")))[0].strip()[:80] or "Avatar"
        try:
            v = Vrm(tmp)
            info = v.summary()
        except VrmError:
            raise
        except Exception as e:
            raise Bad(f"This file couldn't be read as a VRM ({type(e).__name__}: {e}).")
        slug = re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")[:40] or "avatar"
        aid, n = slug, 2
        while os.path.exists(os.path.join(LIB, aid)):
            aid, n = f"{slug}_{n}", n + 1
        d = os.path.join(LIB, aid)
        os.makedirs(d)
        os.replace(tmp, os.path.join(d, "source.vrm"))
        a = dict(id=aid, name=name, file=os.path.basename(filename), added=time.time(), info=info, source_sha256=tools221.digest(os.path.join(d,"source.vrm")), settings=json.loads(json.dumps(DEFAULTS)), textures={}, marks={})
        leave_out_clear(a)
        try:
            v.write_copy(os.path.join(d, "preview.glb"), for_blender=False)
            write_json(os.path.join(d, "preview-format.json"), PREVIEW_FORMAT)
            pic, kind = v.thumbnail() or (b"", "")
            if kind == "png":  # without one the window takes its own picture
                with open(os.path.join(d, "thumb.png"), "wb") as f:
                    f.write(pic)
        except Exception as e:
            shutil.rmtree(d, ignore_errors=True)
            raise Bad(f"The preview couldn't be made ({type(e).__name__}: {e}).")
        # An explicit local preset for newly imported avatars, not a game setting.
        write_json(os.path.join(d,gameplay_presets.PROFILE),dict(schema=gameplay_presets.SCHEMA,roles={r:gameplay_presets.RECOMMENDED.copy() for r in ("jason","lucia")}))
        write_json(os.path.join(d, "avatar.json"), a)
        self.open = (None, None)
        return a

    def settings(self, aid, new):
        """Takes only what it knows, and only in the right shape."""
        a = self.get(aid)
        ids, s = {p["id"] for p in a["info"]["parts"]}, a["settings"]
        if new.get("target") in ("jason", "lucia"):
            s["target"] = new["target"]
        if isinstance(new.get("name"), str) and new["name"].strip():
            a["name"] = new["name"].strip()[:80]
        if isinstance(new.get("hidden"), list):
            s["hidden"] = sorted({h for h in new["hidden"] if h in ids})
        if isinstance(new.get("cut"), dict):
            s["cut"] = {k: sorted({int(t) for t in v})[:500] for k, v in new["cut"].items() if k in ids and v}
        if isinstance(new.get("detail"), dict):
            s["detail"] = {k: min(4.0, max(0.25, float(v))) for k, v in new["detail"].items() if k in ids and abs(float(v) - 1) > 1e-3}
        if isinstance(new.get("shine"), dict):
            mats = {str(m["index"]) for m in a["info"]["materials"]}
            s["shine"] = {str(k): v for k, v in new["shine"].items() if str(k) in mats and v in SHINE and v != "normal"}
        if isinstance(new.get("glows"), dict):
            mats = {str(m["index"]) for m in a["info"]["materials"]}
            s["glows"] = {str(k): g for k, v in new["glows"].items() if str(k) in mats and (g := glow_value(v))}
        if isinstance(new.get("chains"), dict):
            known = {c["id"] for c in a["info"]["chains"]}
            s["chains"] = {}
            for k, v in new["chains"].items():
                if k in known and isinstance(v, dict):
                    c = {}
                    if v.get("as") in KINDS:
                        c["as"] = v["as"]
                    if isinstance(v.get("soft"), (int, float)) and abs(v["soft"] - 1) > 1e-3:
                        c["soft"] = min(4.0, max(0.25, float(v["soft"])))
                    if c:
                        s["chains"][k] = c
        if isinstance(new.get("shapes"), dict):
            s["shapes"] = shapes.choice(new["shapes"])
        if "fur" in new:
            try:
                s["fur"] = fur_choice.validated(fur_choice.from_old(new["fur"]), a["info"])
            except fur_choice.FurError as e:
                raise Bad(str(e)) from e
        for k, v in (new.get("options") or {}).items():
            v = allowed_value(k, v) if k in OPTIONS else None
            if v is not None:
                s["options"][k] = v
        self.put(a)
        return self.full(aid)

    def texture(self, aid, mat, slot, tmp):
        a, d = self.get(aid), self.dir(aid)
        if slot not in ("color", "normal", "glow") or mat not in {str(m["index"]) for m in a["info"]["materials"]}:
            raise Bad("No such texture slot.")
        slots, key = a["textures"].setdefault(mat, {}), f"{mat}.{slot}"
        if tmp:
            with open(tmp, "rb") as f:
                head = f.read(4)
            ext = ".png" if head == b"\x89PNG" else ".jpg" if head[:3] == b"\xff\xd8\xff" else None
            if not ext:
                raise Bad("Use a PNG or JPG picture.")
            os.makedirs(os.path.join(d, "textures"), exist_ok=True)
            name = f"{mat}_{slot}_{install.sha(tmp)[:10]}{ext}"
            os.replace(tmp, os.path.join(d, "textures", name))
            slots[slot], a["marks"][key] = name, name
        else:
            slots.pop(slot, None)
            a["marks"].pop(key, None)
        a["textures"] = {m: s for m, s in a["textures"].items() if s}
        self.put(a)
        return self.full(aid)

    def swing(self, aid, tmp):
        a, d = self.get(aid), self.dir(aid)
        if tmp:
            other = Vrm(tmp)
            n = Vrm(os.path.join(d, "source.vrm")).borrow_springs(other)
            if not n:
                raise Bad("That VRM's bones don't match this avatar's, or it has no swing settings.")
            a["swing_from"] = f"swing_{install.sha(tmp)[:10]}.vrm"
            os.replace(tmp, os.path.join(d, a["swing_from"]))
            a["marks"]["swing"], a["swing_chains"] = a["swing_from"], n
        else:
            a["marks"].pop("swing", None)
            a.pop("swing_from", None)
            a.pop("swing_chains", None)
        self.put(a)
        return self.full(aid)

    def portrait(self, aid, target):
        """Only the picture for the character switch again, from the finished model."""
        a, d = self.full(aid), self.dir(aid)
        if target not in a["builds"]:
            raise Bad("Convert this avatar first.")
        out = os.path.join(d, "build", target)
        want = {k: v for k, v in a["settings"]["options"].items() if k.startswith("portrait_")}
        r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "engine", "portrait.py"), out, json.dumps(want)], capture_output=True, text=True, errors="replace",
                           timeout=300, creationflags=0x08004000)  # no window, below normal priority
        if r.returncode:
            raise Bad("The picture couldn't be made. " + (r.stderr.strip().splitlines() or [""])[-1][-200:])
        rep = read_json(os.path.join(out, "report.json"))
        rep.update(portrait=want, built=time.time())  # a new build: an installed avatar can be installed again with it
        write_json(os.path.join(out, "report.json"), rep)
        return self.full(aid)

    def remove(self, aid):
        d = self.dir(aid)
        used = [t for t, s in game_status().get("targets", {}).items() if s.get("avatar") == aid]
        if used:
            raise Bad("This avatar is in the game right now. Undo the install first.")
        self.open = (None, None)
        recycle(d)


def recycle(path):
    """To the Windows Recycle Bin, so it can be taken back."""
    import ctypes
    from ctypes import wintypes

    class OP(ctypes.Structure):
        _fields_ = [("hwnd", wintypes.HWND), ("wFunc", wintypes.UINT), ("pFrom", wintypes.LPCWSTR), ("pTo", wintypes.LPCWSTR), ("fFlags", ctypes.c_ushort),
                    ("aborted", wintypes.BOOL), ("map", ctypes.c_void_p), ("title", wintypes.LPCWSTR)]
    if not hasattr(ctypes, "windll"):
        raise Bad("The Recycle Bin isn't available here.")
    op = OP(None, 3, os.path.abspath(path) + "\0", None, 0x40 | 0x10 | 0x4 | 0x400, False, None, None)  # undo, no questions, no window, no error boxes
    if ctypes.windll.shell32.SHFileOperationW(ctypes.byref(op)) or op.aborted or os.path.exists(path):
        raise Bad("Windows didn't move the avatar to the Recycle Bin. A file in it may be open.")


# ---------------------------------------------------------------- converting
class Converter:
    def __init__(self):
        self.state = dict(on=False)
        self.proc = None
        self.stopped = False

    def start(self, aid, target):
        with lock:
            if self.state.get("on"):
                raise Bad("Another avatar is being converted. Wait for it to finish.")
            if updater.state["on"]:
                raise Bad("Stand-In is being updated. Wait a moment.")
            if target not in install.KEY:
                raise Bad("Pick Jason or Lucia.")
            blender = runner.find_blender(lib.config.get("blender"))
            if not blender:
                raise Bad("Blender wasn't found. Set its location in Settings.")
            a, d = lib.get(aid), lib.dir(aid)
            if shutil.disk_usage(d).free < 1 << 30:
                raise Bad("Less than 1 GB free on this drive. Make some room first.")
            if os.path.isfile(os.path.join(d,"recovery221",target,"restore-in-progress.json")):
                tools221.recover(d,target)
            source_digest=tools221.digest(os.path.join(d,"source.vrm"))
            if a.get("source_sha256") and source_digest!=a["source_sha256"]:
                raise Bad("This library source changed outside Stand-In. Open Import Doctor & recovery and add it as a new source revision before converting.")
            job, mark = lib.job(a, target)
            job["source_sha256"]=source_digest
            if job.get("fur"):
                g, f, gone = a["info"]["fur"], job["fur"], set(a["settings"]["hidden"])
                if not any(f["parts"].get(i, 1 if on and f["mode"] == "auto" else 0) > 0 for i, (on, *_) in g.items() if i not in gone):
                    raise Bad("Fur is on, but no part has any. Tick the parts that should get fur, or slide Fur to off.")
                if job["fur"].get("coat") and not (lib.config.get("game") or install.find_game()):
                    raise Bad("Fur is made with a few files of your own game. Set the game folder in Settings first.")
            final = os.path.join(d, "build", target)
            out = final + ".new"
            # Recover an interrupted Windows directory exchange before starting another job.
            previous = final + ".previous"
            if not os.path.exists(final) and os.path.isdir(previous):
                os.replace(previous, final)
            shutil.rmtree(out, ignore_errors=True)
            os.makedirs(out)
            job["out"] = out
            jf = os.path.join(out, "job.json")
            write_json(jf, job)
            try:
                self.proc = runner.start(blender, jf)
            except OSError as e:
                raise Bad(f"Blender couldn't start: {e}") from e
            self.stopped = False
            self.state = dict(on=True, avatar=aid, target=target, pct=1, text="Starting Blender", error=None, done=False, at=time.time())
        threading.Thread(target=self._watch, args=(aid, target, out, mark), daemon=True).start()
        tell()

    def _watch(self, aid, target, out, mark):
        err, done, tail, jf = None, False, [], os.path.join(out, "job.json")
        try:
            for line in self._lines(jf):
                line = line.rstrip()
                tail = (tail + [line])[-60:]
                if line.startswith("@@STEP "):
                    _, pct, text = line.split(" ", 2)
                    self.state.update(pct=int(pct), text=text)
                    tell()
                elif line.startswith("@@FAIL "):
                    err = line[7:]
                elif line.startswith("@@DONE"):
                    done = True
            code = self.proc.wait()
            rep = read_json(os.path.join(out, "report.json"))
            if not err and code == 0 and os.path.isfile(os.path.join(out, "coat_hairs.npz")):
                facts = read_json(os.path.join(out, "coat", "coat.json"))
                if not facts:
                    err = "The fur coat wasn't finished. Details are in the log."
                else:
                    rep["fur"] = dict(rep.get("fur") or {}, hairs=facts["hairs"], coat=True)
                    for e in ("_e", "_wet1", "_wet2", "_wet3"):
                        if os.path.isfile(os.path.join(out, "coat", "coat" + e + ".tex")):
                            os.replace(os.path.join(out, "coat", "coat" + e + ".tex"), os.path.join(out, "model_coat" + e + ".tex"))
                    os.remove(os.path.join(out, "coat_hairs.npz"))
            if self.stopped:
                err = "Stopped."
            elif not err and not (done and code == 0 and rep and rep.get("ok")):
                err = "Blender stopped before it was finished. Details are in the log."
            if err:
                with open(os.path.join(out, "blender.txt"), "w", encoding="utf8") as f:
                    f.write("\n".join(tail))
            else:
                with open(os.path.join(out, "job.json"), encoding="utf8") as f:
                    job = json.load(f)
                    o = job["options"]
                if job.get("source_sha256") != tools221.digest(os.path.join(lib.dir(aid),"source.vrm")):
                    raise Bad("The source changed during conversion. The previous build has been kept.")
                rep["source_sha256"]=job["source_sha256"]
                rep["elapsed_s"]=round(max(0,time.time()-self.state["at"]),2)
                rep.update(mark=mark, engine=ENGINE, built=time.time(), portrait={k: v for k, v in o.items() if k.startswith("portrait_")})
                write_json(os.path.join(out, "report.json"), rep)
                self.publish(out)
        except Exception as e:
            traceback.print_exc()
            err = f"The conversion couldn't be finished ({type(e).__name__}: {e})."
        self.state.update(on=False, done=not err, error=err, pct=100 if not err else self.state["pct"])
        tell()

    def _lines(self, job_file):
        """What the converter says, and after it what the fur coat's own steps say."""
        yield from self.proc.stdout
        out = os.path.dirname(job_file)
        if self.proc.wait() or self.stopped or not os.path.isfile(os.path.join(out, "coat_hairs.npz")):
            return
        self.proc = runner.start_coat(job_file, install.find_game(lib.config.get("game")) or "", os.path.join(LIB, "game-files"))
        yield from self.proc.stdout

    @staticmethod
    def publish(out):
        """Only complete local builds replace the snapshot. Never delete the good one to make room."""
        final = out[:-4]  # the converter's own fixed build/<target>.new path
        previous = final + ".previous"
        with lock:
            if os.path.isdir(previous) and not os.path.isdir(final):
                os.replace(previous, final)
            if os.path.isdir(previous):  # a successful previous publish might have left locked files
                shutil.rmtree(previous)
            had_final = os.path.isdir(final)
            if had_final:
                os.replace(final, previous)
            try:
                os.replace(out, final)
            except OSError:
                if had_final:
                    os.replace(previous, final)
                raise
            if had_final:
                shutil.rmtree(previous, ignore_errors=True)

    def stop(self):
        if self.state.get("on") and self.proc:
            self.stopped = True
            subprocess.run(["taskkill", "/pid", str(self.proc.pid), "/t", "/f"], capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)  # with the steps it started
            self.proc.kill()


# ---------------------------------------------------------------- the game
def installer():
    g = install.find_game(lib.config.get("game"))
    return install.Installer(g, os.path.join(LIB, "installs.json")) if g else None


def fur_pack(needed=True):
    """Where the fur coat goes, or None when it isn't needed and there is no launcher."""
    f = furpack.find_launcher(lib.config.get("launcher"))
    if not f:
        if needed:
            raise Bad("The fur goes into your launcher's folder, and VODKA wasn't found. Start the game from its launcher once, or set the launcher's folder in Settings.")
        return None

    def guard():
        why = installer().blocked()
        if why:
            raise Bad(why)
    return furpack.FurPack(f, LIB, guard)


def avatar_mod():
    def guard():
        i = installer()
        if not i:
            raise Bad("The game folder wasn't found. Set it in Settings.")
        why = i.blocked()
        if why:
            raise Bad(why)
    return mod.Mod(HERE, LIB, guard, os.environ.get("STANDIN_MODS"))


WORD_COAT = mod.WORDS["coat"]


def test_copy():
    return os.environ.get("STANDIN_TEST_MODE")=="1" or os.path.isfile(os.path.join(os.path.dirname(HERE),"LOCAL-TEST.json"))


class Updater:
    """One press on Update: the newer release and its mod, then a restart of this program."""

    def __init__(self):
        self.state = dict(on=False, pct=0, text="", error=None)
        self.restart = None  # the Swap to go back to if the new version doesn't answer

    def plan(self,u):
        if test_copy():
            return None,"This is an isolated test copy. Public updates are available from the normal Stand-In installation."
        m=avatar_mod();have=m.installed();ship=m.shipped();have_sha=have["sha"] if have else None
        cached=lib.config.get("updates") or {};cached=cached if isinstance(cached,dict) else {}
        known=bool(have_sha and ((ship and ship["sha"]==have_sha) or any(r.get("mod")==have_sha for r in cached.get("releases",[]) if isinstance(r,dict))))
        if feel_runtime_settings.accepted(have) or (have_sha and not known and have_sha!=(u.get("app") or u.get("mod") or {}).get("mod")):
            return None,"A custom or experimental avatar mod is installed. Restore a verified published runtime before updating both."
        if u.get("app"):
            if not selfupdate.root(HERE):return None,"Automatic updating needs an unpacked Stand-In release folder."
            if not selfupdate.possible(u["app"]):return None,"This release is missing a verifiable ZIP checksum, size or official asset link."
            return "app",None
        if u.get("mod"):
            return ("mod",None) if ship and ship["sha"]==u["mod"]["mod"] else (None,"No verified matching avatar mod is bundled with this copy.")
        return None,"Stand-In is up to date."

    def how(self,u):
        return self.plan(u)[0]

    def info(self,u):
        how,reason=self.plan(u)
        m=avatar_mod().installed();release=u.get("app") or u.get("mod") or {}
        return {"how":how,"howReason":reason,"willUpdateMod":bool(how and m and (release.get("mod") is None or m["sha"]!=release.get("mod")))}

    def start(self):
        with lock:
            if test_copy():raise Bad("Public self-update is disabled in this isolated test copy.")
            if self.state["on"]:
                raise Bad("The update is already running.")
            if conv.state.get("on"):
                raise Bad("Wait for the conversion to finish first.")
            self.state = dict(on=True, pct=1, text="Looking", error=None)
        threading.Thread(target=self.run, daemon=True).start()

    def tell(self, pct, text):
        self.state.update(pct=int(pct), text=text)

    def run(self):
        work = os.path.join(LIB, "updates", "new")
        try:
            m = avatar_mod()
            u = updates.Updates(lib.config, lib.save_config).look(VERSION, m.status(), True)
            if u["error"]:
                raise Bad(u["error"])
            how,why = self.plan(u)
            if not how:raise Bad(why)
            oldmod=m.installed()
            if oldmod or how=="mod":m.guard()
            if how=="mod":
                checkpoint=selfupdate.NativeCheckpoint(m,os.path.join(LIB,"updates","native-"+secrets.token_hex(8)),m.shipped()["sha"])
                try:
                    with lock:m.update()
                except Exception:
                    checkpoint.back();raise
                self.state.update(on=False,pct=100,text="The avatar mod was updated.")
                return
            new = selfupdate.prepare(u["app"],work,self.tell)
            manifest=read_json(os.path.join(new,selfupdate.MOD,"mod.json"),{})
            desired=manifest["files"]["viper_model_replacement.dll"].lower()
            note,v=f"Stand-In was updated to {u['app']['version']}.",u["app"]["version"]
            self.tell(80,"Putting it in")
            with lock:
                if conv.state.get("on"):raise Bad("Wait for the conversion to finish first.")
                check=m.installed()
                if check!=oldmod:raise Bad("The installed avatar mod changed during download. Nothing was updated.")
                if oldmod:m.guard()
                native=None
                if oldmod and oldmod["sha"]!=desired:
                    native=selfupdate.NativeCheckpoint(m,os.path.join(LIB,"updates","native-"+secrets.token_hex(8)),desired)
                appSwap=selfupdate.Swap(new,selfupdate.root(HERE),os.path.join(LIB,"updates","before"))
                combined=selfupdate.CombinedSwap(appSwap,native)
                appSwap.go()
                try:
                    if native:
                        avatar_mod().update()
                        installed=avatar_mod().installed()
                        if not installed or installed["sha"]!=desired:raise Bad("The matching mod was not installed.")
                        note=f"Stand-In and the matching avatar mod were updated to {v}."
                except Exception:
                    combined.back();raise
                self.tell(95,"Restarting")
                self.restart=(combined,v,note)
        except (Bad, install.InstallError) as e:
            self.state.update(on=False, error=str(e))
        except Exception as e:  # noqa: BLE001
            traceback.print_exc()
            self.state.update(on=False, error=f"The update stopped: {type(e).__name__}: {e}")
        finally:
            shutil.rmtree(work, ignore_errors=True)


def game_status():
    try:
        i = installer()
        if not i:
            return dict(found=False)
        return dict(found=True, folder=i.game, blocked=i.blocked(), targets=i.status())
    except install.InstallError as e:
        return dict(found=True, folder=i.game, blocked=str(e), targets={})
    except OSError as e:
        return dict(found=False, error=str(e))


# ---------------------------------------------------------------- the window
streams, seq, wake = 0, 0, threading.Condition()
last_seen = time.time() + 45  # time for the window to open


def tell():
    global seq
    with wake:
        seq += 1
        wake.notify_all()


class Handler(BaseHTTPRequestHandler):
    server_version = "StandIn"
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, code, body, kind="application/json", extra=()):
        if not isinstance(body, bytes):
            body = json.dumps(body, ensure_ascii=False).encode("utf8")
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Cache-Control", "no-store")
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def allowed(self, q):
        port = self.server.server_address[1]
        if self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}"):
            return False
        o = self.headers.get("Origin")
        if o and o not in (f"http://127.0.0.1:{port}", f"http://localhost:{port}"):
            return False
        return secrets.compare_digest((self.headers.get("X-Token") or q.get("t", [""])[0]).encode(), TOKEN.encode())

    def send_file(self, p):
        size = os.path.getsize(p)
        self.send_response(200)
        self.send_header("Content-Type", TYPES.get(os.path.splitext(p)[1].lower(), "application/octet-stream"))
        self.send_header("Content-Length", str(size))
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        with open(p, "rb") as f:
            shutil.copyfileobj(f, self.wfile, 1 << 20)

    def body_file(self, limit):
        """Stores what is being uploaded in a temporary file of the library."""
        n = int(self.headers.get("Content-Length") or 0)
        if not 0 < n <= limit:
            self.close_connection = True
            raise Bad(f"That file is empty or larger than {limit >> 20} MB.")
        tmp = os.path.join(LIB, f"upload_{secrets.token_hex(6)}.tmp")
        with open(tmp, "wb") as f:
            while n:
                b = self.rfile.read(min(n, 1 << 20))
                if not b:
                    break
                f.write(b)
                n -= len(b)
        if n:
            os.remove(tmp)
            self.close_connection = True
            raise Bad("The file didn't arrive completely.")
        return tmp

    def body_json(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n > 4 << 20:
            self.close_connection = True
            raise Bad("Too much data.")
        d = json.loads(self.rfile.read(n) or b"{}")
        if not isinstance(d, dict):
            raise Bad("That request makes no sense.")
        return d

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(u.query)
        path = urllib.parse.unquote(u.path)
        # the program's own files are public; everything that is the user's needs the secret
        if path.startswith("/ui/"):
            p = os.path.normpath(os.path.join(UI, path[4:]))
            if p.startswith(UI + os.sep) and os.path.isfile(p):
                return self.send_file(p)
            return self.reply(404, dict(error="Not found."))
        if path != "/" and not self.allowed(q):  # the empty page is the program's own; F5 loads it again without the secret, which the window still has
            return self.reply(403, dict(error='Open Stand-In with "2 Open Stand-In".'))
        try:
            if path == "/":
                csp = "default-src 'self'; script-src 'self' 'sha256-%s'; img-src 'self' blob: data:; connect-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'"
                with open(os.path.join(UI, "index.html"), "rb") as f:
                    html = f.read()
                import base64
                m = re.search(rb'<script type="importmap">(.*?)</script>', html, re.S)
                mark = base64.b64encode(hashlib.sha256(m.group(1).replace(b"\r\n", b"\n")).digest()).decode()
                return self.reply(200, html, TYPES[".html"], [("Content-Security-Policy", csp % mark)])
            m = re.fullmatch(r"/api/captured/model/(jason|lucia)",path)
            if m:
                selected = q.get("avatar", [None])
                if len(selected) != 1: raise Bad("Choose one model.")
                with lock:
                    data, label, digest = game_pose.model(m.group(1), selected[0], lib, installer)
                return self.reply(200, data, TYPES[".glb"], [("X-StandIn-Model", urllib.parse.quote(label,safe="")),("X-StandIn-SHA256",digest)])
            if path == "/api/events":
                return self.events()
            if path == "/api/updates/state":
                return self.reply(200, updater.state)
            if path == "/api/library-copy":
                with lock:return self.reply(200,library_copy.plan(LIB,os.environ.get("STANDIN_COPY_SOURCE")))
            if path == "/api/instance":
                return self.reply(200, INSTANCE | dict(pid=os.getpid()))
            if path == "/api/state":
                return self.reply(200, state())
            m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)/gameplay", path)
            if m:
                aid=m.group(1)
                with lock:
                    result=gameplay_presets.snapshot(lib.dir(aid),aid,(q.get("target") or [""])[0],installer(),avatar_mod().installed)
                return self.reply(200,result)
            m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)/rig", path)
            if m:
                with lock:
                    return self.reply(200,rig_mapping.report(lib.vrm(m.group(1))))
            m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)/shapes", path)
            if m:
                with lock:
                    v = lib.vrm_soon(m.group(1))
                    if "name" in q:
                        return self.reply(200, shapes.delta(v, q["name"][0]), "application/octet-stream")
                    return self.reply(200, shapes.listing(v))
            if path == "/api/game-expressions":
                return self.reply(200, expression_settings.snapshot(installer(), avatar_mod().installed()))
            m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)/recovery",path)
            if m:
                role=(q.get("target") or [""])[0]
                with lock:
                    record=lib.full(m.group(1));folder=lib.dir(m.group(1))
                    sourcepath=os.path.join(folder,"source.vrm")
                    current=tools221.digest(sourcepath) if os.path.isfile(sourcepath) else None
                    build=record["builds"].get(role,{})
                    report=tools221.doctor(record["info"],role,record["settings"],build)
                    report["source_status"]=("changed-outside-app" if record.get("source_sha256") not in (None,current) else
                        ("verified" if record.get("source_sha256") else "legacy-unverified"))
                    report["build_status"]=build.get("source_status","no-build")
                    if current is None:
                        report["source_status"]="source-unavailable"
                        report["findings"].insert(0,"Source file is missing. Counts are from the original import; build recovery does not change the source.")
                    if report["source_status"]=="changed-outside-app":
                        report["findings"].insert(0,"Source bytes changed outside Stand-In. These counts describe the recorded import. Add a new source revision to re-inspect safely.")
                    return self.reply(200,{"doctor":report,"has_build":bool(build),"saved":tools221.entries(folder,role)})
            m=re.fullmatch(r"/api/avatar/([a-z0-9_]+)/feelcalibration",path)
            if m:
                with lock:return self.reply(200,feel_calibration.state(lib.dir(m.group(1))))
            if path == "/api/native-feel":
                with lock:
                    i,m=installer(),avatar_mod()
                    return self.reply(200,feel_runtime_settings.snapshot(i,m.installed())|{"experiment":feel_runtime_settings.experiment_status(i,m,os.path.join(os.path.dirname(HERE),"Experimental native"))})
            if path == "/api/diagnostics":
                try:
                    m = avatar_mod().status()
                except (OSError, ValueError, KeyError, TypeError):
                    m = {}
                return self.reply(200, diagnostics.snapshot(installer(), m, VERSION, ENGINE, LIB))
            if path == "/api/said":
                i, t = installer(), (q.get("target") or [""])[0]
                if t not in install.KEY:
                    raise Bad("Pick Jason or Lucia.")
                return self.reply(200, i.said(t) if i else dict(what="none"))
            m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)", path)
            if m:
                return self.reply(200, lib.full(m.group(1)))
            m = re.fullmatch(r"/files/([a-z0-9_]+)/(.+)", path)
            if m and SERVED.fullmatch(m.group(2)):
                aid, name = m.groups()
                lib.dir(aid)  # includes ID and avatar-record checks
                p = os.path.join(os.path.realpath(LIB), aid, *name.split("/"))
                # Do not follow links/junctions to records outside the named artifact.
                if os.path.normcase(os.path.realpath(p)) == os.path.normcase(p):
                    if name == "preview.glb":
                        p = lib.preview(aid)
                    if os.path.isfile(p):
                        return self.send_file(p)
            self.reply(404, dict(error="Not found."))
        except (Bad, VrmError, install.InstallError, rig_mapping.MappingError, game_pose.PoseError, tools221.ToolError) as e:
            self.reply(400, dict(error=str(e)))
        except (BrokenPipeError, ConnectionError):
            self.close_connection = True

    def do_POST(self):
        u = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(u.query)
        if not self.allowed(q):
            self.close_connection = True
            return self.reply(403, dict(error="Not allowed."))
        try:
            self.reply(200, self.post(u.path, {k: v[0] for k, v in q.items()}))
        except (Bad, VrmError, install.InstallError, rig_mapping.MappingError, game_pose.PoseError, tools221.ToolError) as e:
            self.reply(400, dict(error=str(e)))
        except (BrokenPipeError, ConnectionError):
            self.close_connection = True
        except Exception as e:
            traceback.print_exc()
            self.close_connection = True
            self.reply(500, dict(error=f"Something went wrong: {type(e).__name__}: {e}"))

    def post(self, path, q):
        if path == "/api/import-check":
            tmp=self.body_file(2<<30)
            try:
                info=Vrm(tmp).summary()
                return tools221.doctor(info,q.get("target","lucia"),DEFAULTS)
            except VrmError:
                raise Bad("This file could not be imported as a supported VRM. Re-export as a self-contained humanoid VRM and retry.")
            finally:
                if os.path.isfile(tmp): os.remove(tmp)
        if path == "/api/import":
            tmp = self.body_file(2 << 30)
            try:
                with lock:
                    a = lib.add(tmp, q.get("name", "Avatar.vrm"))
            finally:
                if os.path.exists(tmp):
                    os.remove(tmp)
            tell()
            return lib.full(a["id"])
        m = re.fullmatch(r"/api/avatar/([a-z0-9_]+)/(\w+)", path)
        if m:
            aid, what = m.groups()
            if what == "revision":
                tmp=self.body_file(2<<30)
                try:
                    with lock:
                        if conv.state.get("on") or updater.state.get("on"): raise Bad("Wait until conversion or updating finishes.")
                        previous=lib.get(aid);source=os.path.join(lib.dir(aid),"source.vrm")
                        original=tools221.digest(source);incoming=tools221.digest(tmp)
                        if original==incoming and previous.get("source_sha256") in (None,original):
                            return {"id":aid,"changed":False}
                        # New sibling record is deliberately used rather than replacing a source or reusing topology-bound edits.
                        _,raw,_,_,_=gameplay_presets._local(lib.dir(aid),aid,previous["settings"]["target"])
                        fresh=lib.add(tmp,q.get("name","Revised avatar.vrm"))
                        fresh["settings"]["target"]=previous["settings"]["target"]
                        fresh["settings"]["options"]=previous["settings"]["options"].copy()
                        fresh["source_parent"]=aid
                        # Revision of an existing record preserves its role-level profile,
                        # including legacy inheritance; never replace with new-import defaults.
                        newfile=os.path.join(lib.dir(fresh["id"]),gameplay_presets.PROFILE)
                        if raw:
                            tools221.atomic_json(newfile,json.loads(raw))
                        elif os.path.isfile(newfile):os.unlink(newfile)
                        lib.put(fresh);tell()
                        return {"id":fresh["id"],"changed":True}
                finally:
                    if os.path.isfile(tmp): os.remove(tmp)
            if what in ("texture", "swing", "thumb"):
                tmp = self.body_file((1 << 30) if what == "swing" else (256 << 20)) if int(self.headers.get("Content-Length") or 0) else None
                try:
                    with lock:
                        if what == "texture":
                            return lib.texture(aid, q.get("material", ""), q.get("slot", ""), tmp)
                        if what == "swing":
                            return lib.swing(aid, tmp)
                        if tmp and open(tmp, "rb").read(4) == b"\x89PNG":
                            os.replace(tmp, os.path.join(lib.dir(aid), "thumb.png"))
                        return dict(ok=True)
                finally:
                    if tmp and os.path.exists(tmp):
                        os.remove(tmp)
            d = self.body_json()
            if what == "feelcalibration":
                with lock:
                    if not isinstance(d.get("source"),str):raise Bad("A source identity must be provided.")
                    return feel_calibration.state(lib.dir(aid),d["source"],d.get("views"))
            if what == "recovery":
                with lock:
                    if conv.state.get("on") or updater.state.get("on"): raise Bad("Wait until conversion or updating finishes.")
                    folder=lib.dir(aid);role=d.get("target")
                    tools221.recover(folder,role)
                    if d.get("action")=="pin":return {"id":tools221.checkpoint(folder,role)}
                    if d.get("action")=="restore":
                        result=tools221.restore(folder,role,d.get("id"));tell();return result
                    raise Bad("Unknown build recovery action.")
            if what == "gameplay":
                with lock:
                    if d.get("action") in ("apply","revert") and (updater.state["on"] or conv.state.get("on")):
                        raise Bad("Wait until the current conversion or update has finished.")
                    return gameplay_presets.change(lib.dir(aid),aid,d,installer(),avatar_mod().installed)
            if what == "rig":
                with lock:
                    if conv.state.get("on") and conv.state.get("avatar")==aid:
                        raise Bad("Wait until this avatar's conversion has finished.")
                    rig_mapping.save(lib.vrm(aid),d)
                    lib.open=(None,None)
                    a=lib.get(aid)
                    a["info"]=lib.vrm(aid).summary()
                    lib.put(a)
                    return rig_mapping.report(lib.vrm(aid))
            if what == "settings":
                with lock:
                    return lib.settings(aid, d)
            if what == "piece":
                with lock:
                    source=tools221.digest(os.path.join(lib.dir(aid),"source.vrm"))
                    if d.get("source_sha256") is not None and d["source_sha256"]!=source:
                        raise Bad("The source changed since this preview. Reopen the avatar or use Import Doctor before selecting pieces.")
                    v=lib.vrm(aid,source)
                    pid=d.get("part");triangle=d.get("triangle")
                    part=next((p for p in v.parts if p["id"]==pid),None)
                    if part is None or type(triangle) is not int or triangle<0 or triangle>=part["tris"]:
                        return dict(triangles=[])
                    if v.js["meshes"][part["mesh"]]["primitives"][part["prim"]].get("mode",4)!=4:
                        return dict(triangles=[],reason="This primitive is not a triangle list. Hide the whole part using Parts.")
                    return dict(triangles=v.piece_at(pid,triangle))
            if what == "convert":
                conv.start(aid, d.get("target"))
                return state()
            if what == "portrait":
                if conv.state.get("on"):
                    raise Bad("Wait for the conversion to finish first.")
                return lib.portrait(aid, d.get("target"))
            if what == "install":
                return self.install(aid, d.get("target"))
            if what == "remove":
                with lock:
                    if conv.state.get("on") and conv.state["avatar"] == aid:
                        raise Bad("This avatar is being converted right now.")
                    lib.remove(aid)
                return state()
        d = self.body_json()
        if path == "/api/library-copy":
            with lock:
                if conv.state.get("on") or updater.state.get("on"):raise Bad("Wait until conversion or updating completes.")
                result=library_copy.copy_avatars(LIB,os.environ.get("STANDIN_COPY_SOURCE"),d)
                lib.open=(None,None);tell();return result
        if path == "/api/stop":
            conv.stop()
            return dict(ok=True)
        if path == "/api/undo":
            with lock:
                i = installer()
                if not i or d.get("target") not in install.KEY:
                    raise Bad("The game folder wasn't found.")
                now = i.status()
                value = now[d["target"]]["value"]
                pack = fur_pack(False)
                fur = bool(pack and pack.undo(value, d["target"], check=True))
                r = i.undo(d["target"])
                if fur:
                    pack.undo(value, d["target"])
            return dict(result=r, **state())
        if path == "/api/updates":  # without the lock: a slow network must not hold up the rest
            if test_copy():
                return {"app":None,"mod":None,"how":None,"error":None,"howReason":"Public updates are disabled in this isolated test copy.","testCopy":True}

            try:
                m = avatar_mod().status()
            except OSError:
                m = {}
            u = updates.Updates(lib.config, lib.save_config).look(VERSION, m, d.get("now") is True)
            return u | updater.info(u)
        if path == "/api/updates/install":
            updater.start()
            return updater.state
        if path in ("/api/mod/update", "/api/mod/undo"):
            with lock:
                if updater.state["on"]:
                    raise Bad("Stand-In is being updated. Wait a moment.")
                m = avatar_mod()
                r = m.update() if path.endswith("update") else m.undo()
            return dict(result=r, **state())
        if path == "/api/native-feel/mod":
            with lock:
                if updater.state["on"] or conv.state.get("on"):raise Bad("Wait for conversion or update.")
                return feel_runtime_settings.change_experiment(installer(),avatar_mod(),os.path.join(os.path.dirname(HERE),"Experimental native"),d)
        if path == "/api/native-feel":
            with lock:
                if updater.state["on"] or conv.state.get("on"):raise Bad("Wait for conversion or update.")
                return feel_runtime_settings.save(installer(),avatar_mod().installed(),d)
        if path == "/api/game-expressions":
            with lock:
                if updater.state["on"] or conv.state.get("on"):
                    raise Bad("Wait until the current update or conversion is finished.")
                return expression_settings.save(installer(), avatar_mod().installed(), d)
        if path == "/api/config":
            if d.get("game"):
                g = d["game"].strip().strip('"')
                if not install.is_game(g):
                    raise Bad("The avatar mod isn't set up in that folder. Run its installer first, or pick the folder that contains mods\\viper_model_replacement.toml.")
                lib.config["game"] = os.path.normpath(g)
            if d.get("blender"):
                b = d["blender"].strip().strip('"')
                if os.path.basename(b).lower() != "blender.exe" or not os.path.isfile(b):
                    raise Bad("Pick the file blender.exe.")
                lib.config["blender"] = os.path.normpath(b)
            if d.get("launcher"):
                b = d["launcher"].strip().strip('"')
                if not furpack.is_launcher(b):
                    raise Bad("That isn't a launcher's folder. Pick the one with vodka.exe in it.")
                lib.config["launcher"] = os.path.normpath(b)
            if isinstance(d.get("advanced"), bool):
                lib.config["advanced"] = d["advanced"]
            if isinstance(d.get("check_updates"), bool):
                lib.config["check_updates"] = d["check_updates"]
            if updates.number(d.get("skip_update")):
                lib.config["skip_update"] = d["skip_update"]
            lib.save_config()
            return state()
        raise Bad("Unknown request.")

    def install(self, aid, target):
        with lock:
            if target not in install.KEY:
                raise Bad("Pick Jason or Lucia.")
            if conv.state.get("on"):
                raise Bad("Wait for the conversion to finish first.")
            a = lib.full(aid)
            b = a["builds"].get(target)
            if not b:
                raise Bad("Convert this avatar first.")
            if b.get("source_status")=="stale":
                raise Bad("This build is from different source bytes. Convert the current source or choose the original library revision.")
            i = installer()
            if not i:
                raise Bad("The game folder wasn't found. Set it in Settings.")
            build = os.path.join(lib.dir(aid), "build", target)
            bad = rig.refused(os.path.join(build, "model.glb"))
            if bad:  # made by an earlier version
                raise Bad("The game would keep the original character with this one: " + "; ".join(bad) + ". Press Convert again, then Install.")
            why, less = avatar_mod().fits(build, b.get("level", "light"))
            if why:
                raise Bad(why)
            coat = os.path.join(build, "coat")
            has = os.path.isdir(coat) and WORD_COAT not in less
            pack = fur_pack(has)
            r = i.install(build, target, a["name"], aid, str(b.get("built", "")))
            added = False
            try:
                if has:
                    added = pack.install(coat, i.game, r["value"], target)
                elif pack:
                    pack.take_off(r["value"], target)
            except BaseException:
                i.undo(target)   # never the avatar without its fur, or another avatar's fur on it
                raise
            still = gameplay_presets.on_install(lib.dir(aid), aid, target, i, avatar_mod().installed)
        return dict(result=r | dict(left_out=less, added_vise=bool(added), no_effects=still), **state())

    def events(self):
        """One open line per window: tells it when something changed, and tells this program the window is still there."""
        global streams, last_seen
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        with wake:
            streams += 1
        try:
            seen = -1
            while True:
                with wake:
                    if seen == seq:
                        wake.wait(5)
                    seen = seq
                self.wfile.write(b"data: " + json.dumps(dict(job=conv.state)).encode() + b"\n\n")
                self.wfile.flush()
        except OSError:
            pass
        finally:
            with wake:
                streams -= 1
                last_seen = time.time()


def state():
    try:
        m = avatar_mod().status()
    except OSError:
        m = dict(found=False, version=None, can=[], new=None, undo=False)
    return dict(avatars=lib.list(), job=conv.state, game=game_status(), mod=m, blender=runner.find_blender(lib.config.get("blender")), launcher=furpack.find_launcher(lib.config.get("launcher")), version=VERSION, build_id=INSTANCE["build_id"], build_label=INSTANCE["label"], note=NOTE, library=LIB, advanced=bool(lib.config.get("advanced")), check_updates=lib.config.get("check_updates", True) is not False,
                defaults=DEFAULTS["options"], ranges={k: v[1] for k, v in OPTIONS.items() if isinstance(v[1], tuple) and not isinstance(v[1][0], str)})


def open_window(url):
    for pf in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
        e = os.path.join(os.environ.get(pf, ""), "Microsoft", "Edge", "Application", "msedge.exe")
        if os.path.isfile(e):
            subprocess.Popen([e, "--app=" + url, "--window-size=1400,880"])
            return
    webbrowser.open(url)


def launch_notice(text):
    print(text,flush=True)
    if "--no-window" not in sys.argv:
        try:
            import ctypes
            ctypes.windll.user32.MessageBoxW(None,text,"Stand-In",0x50030)
        except OSError:
            pass

def answers(port, version, wait):
    """Whether a program with this start's secret and that version answers."""
    import urllib.request
    end = time.time() + wait
    while time.time() < end:
        try:
            with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{port}/api/state", headers={"X-Token": TOKEN}), timeout=5) as r:
                return json.loads(r.read())["version"] == version
        except (OSError, ValueError, KeyError):
            time.sleep(0.3)
    return False


def start_again(port, swap, version, note):
    """The new version under the same address, so that the open window goes on. If it doesn't answer, the old one comes back."""
    def go(note):
        flags = [a for a in sys.argv[1:] if a in ("--stay",)] + ["--no-window"]
        return subprocess.Popen([sys.executable, "-I", os.path.join(HERE, "server.py"), *flags], cwd=HERE, stdin=subprocess.DEVNULL, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
                                env=os.environ | dict(STANDIN_LIBRARY=LIB, STANDIN_PORT=str(port), STANDIN_TOKEN=TOKEN, STANDIN_NOTE=note))
    p = go(note)
    if answers(port, version, 40):
        return
    p.kill()
    p.wait()
    try:
        swap.back()
        note = "The new version did not start, so the previous app and mod were restored."
    except (install.InstallError, OSError) as e:
        note = str(e)
    go(note)


def tidy():
    """Releases up to 2.4.0 started with .cmd files. An update leaves them behind: they go once the programs that replace them are there."""
    top = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    for n in ("1 Install the avatar mod", "2 Open Stand-In", "3 Report a problem"):
        old = os.path.join(top, n + ".cmd")
        try:
            if os.path.isfile(os.path.join(top, n + ".exe")) and os.path.isfile(old) and os.path.getsize(old) < 2000:
                os.remove(old)
        except OSError:
            pass


def serve():
    global last_seen
    tidy()
    for n in os.listdir(LIB):  # half-finished uploads of an earlier start
        if re.fullmatch(r"upload_[0-9a-f]{12}\.tmp", n):
            os.remove(os.path.join(LIB, n))
    srv = ThreadingHTTPServer(("127.0.0.1", int(os.environ.get("STANDIN_PORT", "0"))), Handler)
    srv.daemon_threads = True
    port = srv.server_address[1]
    run = os.path.join(LIB, "running.json")
    write_json(run, dict(port=port, token=TOKEN, pid=os.getpid(), build_id=INSTANCE["build_id"], build_label=INSTANCE["label"]))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    if "--no-window" not in sys.argv:
        open_window(f"http://127.0.0.1:{port}/?t={TOKEN}")
    last_seen = time.time() + 45
    while "--stay" in sys.argv or updater.state["on"] or streams or conv.state.get("on") or time.time() - last_seen < 20:
        time.sleep(1 if updater.state["on"] else 2)
        if updater.restart:
            break
    srv.shutdown()
    srv.server_close()
    if (read_json(run) or {}).get("pid") == os.getpid():
        os.remove(run)
    return (port, *updater.restart) if updater.restart else None


def main():
    lease=instance_guard.LibraryLease(LIB)
    restart=None
    try:
        owns=lease.acquire()
        r=instance_guard.read_record(os.path.join(LIB,"running.json"))
        choice=instance_guard.decision(r,INSTANCE,owns)
        if choice=="reuse":
            if "--no-window" not in sys.argv:
                open_window(f"http://127.0.0.1:{r['port']}/?t={r['token']}")
            else:print("Stand-In is already running: "+INSTANCE["label"],flush=True)
            return
        if choice!="start":
            launch_notice(instance_guard.message(choice,INSTANCE["label"]))
            return
        restart=serve()
    finally:
        lease.close()
    # The already-verified paired updater restarts only AFTER the old writer
    # released its lease and removed its own running record.
    if restart:
        start_again(*restart)


lib, conv, updater = Library(), Converter(), Updater()
if __name__ == "__main__" and "--check" in sys.argv:  # an update asks a new version whether it runs here
    print(VERSION if os.path.isfile(os.path.join(UI, "app.js")) else "no window")
elif __name__ == "__main__":
    main()
