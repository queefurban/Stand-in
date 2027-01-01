"""Reads any VRM (0.x or 1.0) without Blender: what it is made of, which bones do what, and a small
clean GLB for the next step. Only needs numpy, so the app's server and the Blender script share it.

Everything downstream refers to things by number, never by the author's names (which can repeat, be
very long or be in any language): node 12 is bone "n0012", primitive 1 of mesh 3 is part "3.1".
"""
import json
import math
import os
import re
import struct
import zlib

import numpy as np

from expression_poses import MOUTH, discover, above_neutral
from normal_groups import source_has_creases
import rig_mapping
import shapes

DTYPES = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT2": 4, "MAT3": 9, "MAT4": 16}
REQUIRED = ["hips", "spine", "head"] + [s + b for s in ("left", "right") for b in
            ("UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot")]
KIND_NAMES = {0: "tail", 1: "ears", 2: "hair and cloth", 3: "whiskers", 4: "wings", 5: "jaw", 6: "eyes"}


INFO_FORMAT = 12  # goes up when summary() says more; the window then reads stored files again
KIND_IDS = {"tail": 0, "ears": 1, "hair": 2, "whiskers": 3, "wings": 4}

# The face movements the mod knows. For each: names of shapes that do it, as they come in face-tracking sets (ARKit, Unified
# Expressions, SRanipal), VRoid, MMD and by hand. "#" stands for the side; a name without it moves both sides and is split down the
# middle. Compared without capitals, spaces and underscores.
FACE = [
    ("Blink", ["eyeblink#", "eyeclosed#", "eyesclosed#", "blink#", "eyeclose#", "wink#", "eye#blink", "fcleyeclose#"]),
    ("Wide", ["eyewide#", "eyewiden#", "eyeupperlidraiser#", "upperlidraiser#", "eye#wide", "eyewide", "eyeswide", "fcleyesurprised", "\u3073\u3063\u304f\u308a", "\u898b\u958b\u304d"]),
    ("Squint", ["eyesquint#", "lidtightener#", "eye#squeeze", "squint#", "eyesquint", "squint", "\u3058\u3068\u76ee"]),
    ("BrowDown", ["browdown#", "browlowerer#", "browdown", "browsdown", "browangry", "browsangry", "fclbrwangry", "\u6012\u308a", "\u771f\u9762\u76ee"]),
    ("BrowInUp", ["browinnerup#", "innerbrowraiser#", "browinnerup", "browsad", "browssad", "browworried", "fclbrwsorrow", "\u56f0\u308b"]),
    ("BrowOutUp", ["browouterup#", "browoutterup#", "outerbrowraiser#", "browup#", "browouterup", "browup", "browsup", "fclbrwsurprised", "\u4e0a"]),
    ("Smile", ["mouthsmile#", "mouthcornerpull#", "lipcornerpuller#", "smile#", "mouthsmile", "smile", "fclmthfun", "fclmthjoy", "\u53e3\u89d2\u4e0a\u3052", "\u306b\u3084\u308a"]),
    ("Frown", ["mouthfrown#", "mouthsad#", "lipcornerdepressor#", "frown#", "mouthfrown", "mouthsad", "frown", "fclmthsorrow", "\u53e3\u89d2\u4e0b\u3052", "\u2227"]),
    ("Stretch", ["mouthstretch#", "lipstretcher#", "mouthstretch"]),
    ("Pucker", ["mouthpucker", "lippucker", "mouthpout", "fclmthu", "vrcvou", "\u3046"]),
    ("Funnel", ["mouthfunnel", "lipfunnel", "lippuckeroutopen", "fclmtho", "vrcvoh", "\u304a"]),
    ("UpperUp", ["mouthupperup#", "upperlipraiser#", "mouthupperup"]),
    ("LowerDown", ["mouthlowerdown#", "lowerlipdepressor#", "mouthlowerdown"]),
    ("Cheek", ["cheeksquint#", "cheekraiser#", "cheeksquint"]),
]
# Additional exact component names in custom anthro/VRChat rigs. Existing recognized
# authored controls keep priority. Exclude snarl, tongue, pupil, arbitrary mood/viseme
# controls from unrelated native channels.
FACE_EXTRA = {
    "Blink": ["eyesblink#", "vrcblink#"],
    "Wide": ["eyeslidopen"],
    "BrowDown": ["browangry#"],
    "BrowInUp": ["browsad#"],
    "Smile": ["mouthlipssmile#", "mouthlipssmile"],
    "Frown": ["mouthlipsfrown#", "mouthlipsfrown"],
    "Stretch": ["mouthlipswide#", "mouthlipswide"],
}
ONE_SIDED = {"Pucker", "Funnel"}  # one movement for the whole mouth


def plain(name):
    """A shape's name without the parts that differ from tool to tool: 'FT_Mouth_Smile_L' -> 'mouthsmilel'."""
    s = re.sub(r"^.*\.(?=[A-Za-z_])", "", name or "") if not (name or "").lower().startswith("vrc.") else name
    s = re.sub(r"[^0-9a-z\u2227\u3040-\u30ff\u4e00-\u9fff]", "", s.lower())
    return s[2:] if re.match(r"(?i)ft[_ ]", name or "") else s


class VrmError(Exception):
    """A problem worth showing to the person as it is written."""


def bone_name(i):
    return f"n{i:04d}"


def tokens(name):
    """'J_Sec_Hair1_01' -> ['j', 'sec', 'hair', '1', '01']; 'WingRootL' -> ['wing', 'root', 'l']."""
    s = re.sub(r"([a-z])([A-Z])", r"\1 \2", name or "")
    return [t for t in re.split(r"[^0-9a-z\u3040-\u30ff\u4e00-\u9fff]+|(?<=[a-z])(?=\d)|(?<=\d)(?=[a-z])", s.lower()) if t]


CLOTH = {"skirt", "bust", "breast", "breasts", "boob", "mane", "fluff", "ribbon", "scarf", "cape", "sleeve", "coat", "strand", "bang", "fringe",
         "ahoge", "cloth", "tassel", "string", "necktie", "hood"}


def kind_of(names, default=2):
    """What a swinging chain is, from its label and bone names (first name that says something wins)."""
    for nm in names:
        t = set(tokens(nm))
        low = (nm or "").lower()
        if t & {"whisker", "whiskers", "hige"}:
            return 3
        if t & {"wing", "wings", "backwing", "hane", "tsubasa"} or "翼" in low or "羽" in low:
            return 4
        if t & {"hair", "kami", "bangs", "ponytail", "twintail", "pigtail", "pony", "twin"} or "髪" in low:
            return 2
        if t & {"tail", "tails", "shippo", "sippo"} or "尻尾" in low or "しっぽ" in low:
            return 0
        if t & {"ear", "ears", "mimi", "kemomimi", "nekomimi"} or "耳" in low:
            return 1
        if t & CLOTH:
            return 2
    return default


def node_worlds(nodes):
    parent = {c: i for i, n in enumerate(nodes) for c in n.get("children", [])}

    def local(n):
        if "matrix" in n:
            return np.array(n["matrix"], float).reshape(4, 4).T
        x, y, z, w = n.get("rotation", [0, 0, 0, 1])
        r = np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                      [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                      [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]])
        m = np.eye(4)
        m[:3, :3] = r * np.array(n.get("scale", [1, 1, 1]), float)
        m[:3, 3] = n.get("translation", [0, 0, 0])
        return m

    worlds = [None] * len(nodes)
    for start in range(len(nodes)):
        chain, x = [], start
        while x is not None and worlds[x] is None:
            if x in chain:
                raise VrmError("The file's bone tree loops back on itself, so it can't be read.")
            chain.append(x)
            x = parent.get(x)
        m = worlds[x] if x is not None else np.eye(4)
        for y in reversed(chain):
            m = m @ local(nodes[y])
            worlds[y] = m
    return worlds, parent


def lies_over(front, back, reach):
    """Share of the surface "back" that has "front" before it, looking straight out of each triangle."""
    n = np.cross(back[:, 1] - back[:, 0], back[:, 2] - back[:, 0])
    ln = np.linalg.norm(n, axis=1)
    use = np.nonzero(ln > 1e-14)[0]
    if not len(use):
        return 0.0
    use = use[np.linspace(0, len(use) - 1, min(len(use), 400)).astype(int)]
    o, d, area = back[use].mean(1), n[use] / ln[use, None], ln[use]
    a, e1, e2 = front[:, 0], front[:, 1] - front[:, 0], front[:, 2] - front[:, 0]
    hit = np.zeros(len(use), bool)
    for i in range(len(use)):
        h = np.cross(d[i], e2)
        det = (e1 * h).sum(1)
        ok = np.abs(det) > 1e-16
        f = 1 / np.where(ok, det, 1)
        s = o[i] - a
        u = f * (s * h).sum(1)
        q = np.cross(s, e1)
        v, t = f * (q @ d[i]), f * (e2 * q).sum(1)
        hit[i] = (ok & (u >= 0) & (v >= 0) & (u + v <= 1) & (t > 1e-6) & (t < reach)).any()
    return float(area[hit].sum() / area.sum())


def png_alpha(b):
    """The see-through channel of an 8-bit PNG (rows x columns), or None when it has none or is of another kind."""
    w, h, depth, kind, _c, _f, lace = struct.unpack(">IIBBBBB", b[16:29])
    if depth != 8 or kind not in (4, 6) or lace:
        return None
    o, data = 8, []
    while o < len(b):
        n, tag = struct.unpack(">I4s", b[o:o + 8])
        if tag == b"IDAT":
            data.append(b[o + 8:o + 8 + n])
        o += 12 + n
    ch = 2 if kind == 4 else 4
    raw = np.frombuffer(zlib.decompress(b"".join(data)), np.uint8).reshape(h, 1 + w * ch)
    how, a = raw[:, 0], raw[:, ch::ch]
    if not a.any() and (how <= 4).all():
        return np.zeros((h, w), np.uint8)
    out, up = np.zeros((h, w), np.uint8), np.zeros(w, np.uint8)
    for y in range(h):  # every filter works on one channel at a time, so the other three aren't needed
        r, k = a[y], how[y]
        if k == 1:
            r = np.cumsum(r, dtype=np.uint8)
        elif k == 2:
            r = r + up
        elif k >= 3:
            v, left, corner, u = r.tolist(), 0, 0, up.tolist()
            for x in range(w):
                c = u[x]
                if k == 3:
                    left = v[x] + (left + c >> 1) & 255
                else:
                    g = left + c - corner
                    da, db, dc = abs(g - left), abs(g - c), abs(g - corner)
                    left = v[x] + (left if da <= db and da <= dc else c if db <= dc else corner) & 255
                    corner = c
                v[x] = left
            r = np.array(v, np.uint8)
        out[y] = up = r
    return out


class Vrm:
    def __init__(self, path, rig_profile=rig_mapping.LOCAL):
        try:
            self._read(path, rig_profile)
        except (KeyError, IndexError, TypeError, ValueError, AttributeError, OverflowError) as e:
            # Optional extensions and exporter-specific metadata can also be malformed.
            raise VrmError("The VRM contains malformed model data. Re-export the avatar and try again.") from e

    def _read(self, path, rig_profile):
        self.path = path
        size = os.path.getsize(path)
        with open(path, "rb") as f:
            head = f.read(20)
            if len(head) < 20 or head[:4] != b"glTF":
                raise VrmError("This isn't a VRM file. VRM files are binary glTF; this one starts differently.")
            _magic, ver, _total, jl, jt = struct.unpack("<4sIII4s", head)
            if ver != 2 or _total != size or jt != b"JSON" or jl % 4 or 20 + jl + 8 > size:
                raise VrmError("This VRM file is damaged or incomplete. Try exporting it again.")
            try:
                self.js = json.loads(f.read(jl))
            except (ValueError, UnicodeError, RecursionError):
                raise VrmError("This VRM file is damaged or incomplete. Try exporting it again.")
            bh = f.read(8)
        bl = struct.unpack("<I", bh[:4])[0] if len(bh) == 8 else 0
        if not bl or bh[4:] != b"BIN\0" or bl % 4 or 28 + jl + bl > size:
            raise VrmError("This VRM file is cut short: its mesh data is missing. Try exporting it again.")
        # read whole, not mapped: Windows won't move or delete a file that is mapped
        self.bin = np.fromfile(path, np.uint8, min(bl, size - 28 - jl), offset=28 + jl)
        self.notes = []
        js = self.js
        if not isinstance(js, dict):
            raise VrmError("The VRM JSON is not an object.")
        ext = js.get("extensions", {})
        if not isinstance(ext, dict):
            raise VrmError("The VRM extensions must be an object.")
        self.v1 = ext.get("VRMC_vrm")
        self.v0 = None if self.v1 else ext.get("VRM")
        if not self.v1 and not self.v0:
            raise VrmError("This file has a model but no VRM character data, so the app can't tell which bone is which. "
                           "Export it as VRM from Unity, VRoid Studio or Blender's VRM add-on.")
        self.version = "1.0" if self.v1 else "0.x"
        for e in ("EXT_meshopt_compression", "KHR_draco_mesh_compression"):
            if e in js.get("extensionsRequired", []):
                raise VrmError(f"This VRM is compressed ({e}), which the app can't unpack yet. Export it without mesh compression.")
        self._structure()
        self.names = [n.get("name", "") for n in js["nodes"]]
        if self.v0:  # 0.x models face the other way: one turned node above everything makes them equal
            sc = js["scenes"][js.get("scene", 0)]
            js["nodes"].append({"name": "vrm0_turn", "rotation": [0, 1, 0, 0], "children": list(sc["nodes"])})
            self.names.append("vrm0_turn")
            sc["nodes"] = [len(js["nodes"]) - 1]
        self.nodes = js["nodes"]
        self.worlds, self.parent = node_worlds(self.nodes)
        self.kids = [list(n.get("children", [])) for n in self.nodes]
        self.human = self._human()
        self._parts()
        self._weights()
        self._rig_authored_human = dict(self.human)
        self._rig_profile, self._rig_warning = None, ""
        local = rig_profile is rig_mapping.LOCAL
        raw = rig_mapping.load(path) if local else rig_profile
        if raw is not None:
            try:
                self._rig_profile = rig_mapping.validate(self, raw)
                self.human.update(self._rig_profile["bones"])
            except rig_mapping.MappingError as exc:
                if not local:
                    raise VrmError("The conversion's saved rig mapping is invalid: " + str(exc)) from exc
                self._rig_warning = "The saved rig mapping was ignored: " + str(exc)
                self.notes.append(self._rig_warning)
        try:
            self.springs, self.colliders = self._springs()
            self._check_springs()
        except (IndexError, KeyError, TypeError, ValueError, VrmError, OverflowError, AttributeError):
            self.notes.append("Some spring bone or collider data is invalid; authored spring motion is disabled. The app can still add its automatic chains.")
            self.springs, self.colliders = [], []
        self.blink = self._binds(("blink",), ("blinkLeft", "blinkRight"), ("blink_l", "blink_r"), [
            "fce_blink_both", "blink", "blink_both", "vrc.blink", "eyes_closed", "eyeclose", "eyesclosed", "まばたき",
            "fcl_eye_close", "fcl_all_close"], ("eyeblinkleft", "eyeblinkright"))
        self.aa = self._binds(("aa", "a"), (), (), ["vrc.v_aa", "v_aa", "fcl_mth_a", "あ", "jawopen", "mouthopen", "mouth_open", "aa"], ())
        self._rig_raw_poses = discover(self)
        for role, rows in (self._rig_profile or {}).get("poses", {}).items():
            self._rig_raw_poses[role] = [(b["mesh"], b["target"], b["weight"]) for b in rows]
            self._studio_pose_kinds[role] = "mapped"
            self._rig_pose_sources[role] = "User override"
        self._studio_poses = above_neutral(self._rig_raw_poses, self.default_shapes())
        self._vowel_jaw_fallback = not self.aa and bool(self._studio_poses.get("VisOpen"))
        if self._vowel_jaw_fallback or "VisOpen" in (self._rig_profile or {}).get("poses", {}):
            self.aa = self._studio_poses["VisOpen"]
        legacy_face = self._face()
        self._enhanced_blink = False
        if not self.blink:
            for names,pair in ((["eyes_blink"],("eyes_blink_l","eyes_blink_r")),
                               ([],("vrc.blink_left","vrc.blink_right"))):
                self.blink=self._binds((),(),(),names,pair)
                if self.blink:self._enhanced_blink=True;break
        self.face = self._face(enhanced=True)
        self._enhanced_face = self.face != legacy_face
        # Full poses: optional new runtime takes a restrained convex share, never three
        # independent phoneme guesses. Older MFAC readers ignore these names.
        if all(k in self._studio_poses for k in MOUTH):
            self.face.extend((k, self._studio_poses[k], "") for k in MOUTH)

    def expression_preview_bindings(self):
        """Source mesh, source target, authored weight above the saved neutral."""
        return self._studio_poses

    # ---------------------------------------------------------------- basics
    @staticmethod
    def _index(value, items, label):
        if type(value) is not int or not 0 <= value < len(items):
            raise VrmError(f"{label}: invalid reference {value!r}. Re-export the VRM.")
        return value

    @staticmethod
    def _uint(value, label):
        if type(value) is not int or value < 0:
            raise VrmError(f"{label}: expected a nonnegative integer.")
        return value

    def _view_spec(self, vi, off, count, dt, n, *, packed=False):
        vs = self.js.get("bufferViews", [])
        v = vs[self._index(vi, vs, "Buffer view")]
        base = self._uint(v.get("byteOffset", 0), "Buffer offset")
        length = self._uint(v.get("byteLength"), "Buffer length")
        off = self._uint(off, "Accessor offset")
        count = self._uint(count, "Accessor count")
        bufs = self.js.get("buffers", [])
        bi = self._index(v.get("buffer", 0), bufs, "Buffer")
        limit = self._uint(bufs[bi].get("byteLength"), "Buffer declared length")
        width = dt.itemsize * n
        stride = self._uint(v.get("byteStride", width), "Buffer stride")
        if (bi != 0 or "uri" in bufs[bi] or limit > len(self.bin) or base + length > limit
                or stride < width or stride % dt.itemsize or (packed and stride != width)
                or (base + off) % dt.itemsize or off > length
                or (count and off + (count - 1) * stride + width > length)):
            raise VrmError(f"Buffer view {vi} has invalid bounds, alignment or stride. Re-export the VRM.")
        return base + off, stride

    def accessor(self, i):
        ac = self.js.get("accessors", [])
        a = ac[self._index(i, ac, "Accessor")]
        try:
            dt, n = np.dtype(DTYPES[a["componentType"]]).newbyteorder("<"), WIDTH[a["type"]]
        except (KeyError, TypeError):
            raise VrmError(f"Accessor {i} has an unsupported component type or shape.")
        c = self._uint(a.get("count"), f"Accessor {i} count")
        if not c:
            raise VrmError(f"Accessor {i} is empty.")
        # Small-component matrices have glTF per-column padding, which this pipeline cannot decode.
        if a["type"].startswith("MAT") and dt.itemsize < 4:
            raise VrmError(f"Accessor {i} has unsupported packed matrix components.")
        def view(vi, off, count, dt, n, packed=False):
            o, st = self._view_spec(vi, off, count, dt, n, packed=packed)
            # ndarray validates the actual buffer span; never create an unchecked as_strided view.
            return np.ndarray((count, n), dtype=dt, buffer=self.bin, offset=o,
                              strides=(st, dt.itemsize))
        if "bufferView" in a:
            out = view(a["bufferView"], a.get("byteOffset", 0), c, dt, n)
        else:
            # Sparse/base-zero accessors have no input-byte bound; cap materialized allocation.
            if c * n * dt.itemsize > min(512 * 1024 * 1024, max(64 * 1024 * 1024, len(self.bin) * 16)):
                raise VrmError(f"Accessor {i} would allocate an unreasonable amount of memory.")
            out = np.zeros((c, n), dt)
        sp = a.get("sparse")
        if sp:
            sc = self._uint(sp.get("count"), "Sparse count")
            if not 0 < sc <= c or sp["indices"].get("componentType") not in (5121, 5123, 5125):
                raise VrmError(f"Accessor {i} has invalid sparse indices or count.")
            ix = view(sp["indices"]["bufferView"], sp["indices"].get("byteOffset", 0), sc,
                      np.dtype(DTYPES[sp["indices"]["componentType"]]).newbyteorder("<"), 1, True).ravel()
            if int(ix[-1]) >= c or np.any(ix[1:] <= ix[:-1]):
                raise VrmError(f"Accessor {i} has out-of-range or unordered sparse indices.")
            out = np.array(out)
            out[ix] = view(sp["values"]["bufferView"], sp["values"].get("byteOffset", 0), sc, dt, n, True)
        if a.get("normalized") and dt.kind in "iu":
            out = np.maximum(out.astype(np.float32) / np.iinfo(dt).max, -1.0)
        return out

    def _structure(self):
        js = self.js
        if not isinstance(js, dict):
            raise VrmError("The VRM JSON is not an object.")
        nodes = js.get("nodes", [])
        scenes = js.get("scenes", [])
        meshes = js.get("meshes", [])
        skins = js.get("skins", [])
        ac = js.get("accessors", [])
        mats = js.get("materials", [])
        for label in ("nodes", "scenes", "meshes", "skins", "accessors", "materials",
                      "buffers", "bufferViews", "images", "textures", "samplers"):
            items = js.get(label, [])
            if not isinstance(items, list) or any(not isinstance(x, dict) for x in items):
                raise VrmError(f"The VRM {label} field must be an array of objects.")
        parents = {}
        for i, n in enumerate(nodes):
            for c in n.get("children", []):
                self._index(c, nodes, f"Node {i} child")
                if c in parents:
                    raise VrmError(f"Node {c} has multiple parent references.")
                parents[c] = i
            for key, width in (("matrix", 16), ("rotation", 4), ("scale", 3), ("translation", 3)):
                if key in n:
                    a = np.asarray(n[key])
                    if a.shape != (width,) or a.dtype.kind not in "iuf" or not np.isfinite(a).all():
                        raise VrmError(f"Node {i} has an invalid {key} transform.")
            if "mesh" in n:
                self._index(n["mesh"], meshes, f"Node {i} mesh")
            if "skin" in n:
                self._index(n["skin"], skins, f"Node {i} skin")
        scene = scenes[self._index(js.get("scene", 0), scenes, "Scene")]
        roots = scene.get("nodes", [])
        if not isinstance(roots, list) or not roots:
            raise VrmError("The active VRM scene has no root nodes.")
        for ri in roots:
            self._index(ri, nodes, "Scene root")
            if ri in parents:
                raise VrmError(f"Scene root {ri} already has a parent.")
        for i, skin in enumerate(skins):
            joints = skin.get("joints", [])
            for j in joints:
                self._index(j, nodes, f"Skin {i} joint")
            if not joints or len(set(joints)) != len(joints):
                raise VrmError(f"Skin {i} has no joints or duplicate joint references.")
            if "skeleton" in skin:
                self._index(skin["skeleton"], nodes, f"Skin {i} skeleton")
            if "inverseBindMatrices" in skin:
                ai = self._index(skin["inverseBindMatrices"], ac, f"Skin {i} inverse bind matrices")
                if ac[ai].get("type") != "MAT4" or ac[ai].get("componentType") != 5126:
                    raise VrmError(f"Skin {i} inverse bind matrices must be float MAT4 values.")
                ib = self.accessor(ai)
                if ib.shape != (len(joints), 16) or not np.isfinite(ib).all():
                    raise VrmError(f"Skin {i} has invalid inverse bind matrices.")
        for mi, mesh in enumerate(meshes):
            for pi, prim in enumerate(mesh.get("primitives", [])):
                at = prim.get("attributes", {})
                for key, ai in at.items():
                    self._index(ai, ac, f"Mesh {mi}.{pi} {key}")
                    # Validate each referenced stream, not just positions/weights.
                    if key != "POSITION" and not key.startswith(("JOINTS_", "WEIGHTS_")):
                        self.accessor(ai)
                if "indices" in prim:
                    idx = self.accessor(prim["indices"])
                    if idx.shape[1] != 1 or idx.dtype.kind != "u" or "POSITION" not in at or int(idx.max()) >= ac[at["POSITION"]]["count"]:
                        raise VrmError(f"Mesh {mi}.{pi} has invalid triangle indices.")
                if "material" in prim:
                    self._index(prim["material"], mats, "Material")
                if "POSITION" in at:
                    pos = self.accessor(at["POSITION"])
                    for target in prim.get("targets", []):
                        for key, ai in target.items():
                            delta = self.accessor(ai)
                            if key in ("POSITION", "NORMAL", "TANGENT") and (
                                delta.shape != (len(pos), 3) or not np.isfinite(delta).all()
                            ):
                                raise VrmError(f"Mesh {mi}.{pi} has invalid {key} morph target data.")
                    if pos.shape[1] != 3 or not np.isfinite(pos).all():
                        raise VrmError(f"Mesh {mi}.{pi} contains invalid positions.")
                    for key, ai in at.items():
                        if ac[ai]["count"] != len(pos):
                            raise VrmError(f"Mesh {mi}.{pi} {key} has a different vertex count.")
        for i, im in enumerate(js.get("images", [])):
            if "bufferView" in im:
                self._view_spec(im["bufferView"], 0, 1, np.dtype(np.uint8), 1)
        for i, t in enumerate(js.get("textures", [])):
            if "source" in t:
                self._index(t["source"], js.get("images", []), f"Texture {i} image")
            webp = t.get("extensions", {}).get("EXT_texture_webp")
            if webp is not None:
                self._index(webp.get("source"), js.get("images", []), f"Texture {i} WebP image")
            if "sampler" in t:
                self._index(t["sampler"], js.get("samplers", []), f"Texture {i} sampler")
        for mi, m in enumerate(mats):
            pbr = m.get("pbrMetallicRoughness", {})
            for owner, key in ((pbr, "baseColorTexture"), (pbr, "metallicRoughnessTexture"),
                               (m, "normalTexture"), (m, "emissiveTexture"), (m, "occlusionTexture")):
                if key in owner:
                    ref = owner[key]
                    self._index(ref.get("index") if isinstance(ref, dict) else None,
                                js.get("textures", []), f"Material {mi} {key}")
        if len(skins) > 1:
            self.notes.append("This avatar uses multiple skins. Check clothing fit and separate armatures after conversion.")
        if any(m.get("alphaMode", "OPAQUE") != "OPAQUE" for m in mats):
            self.notes.append("Transparent or cutout materials may look different after conversion.")
        if len(self.bin) > 256 * 1024 * 1024:
            self.notes.append("This is a large avatar; conversion and textures may need substantial memory.")

    def _check_springs(self):
        for c in self.colliders:
            if c is None:
                continue
            self._index(c["node"], self.nodes, "Collider node")
            if len(c["a"]) != 3 or len(c["b"]) != 3 or not np.isfinite([*c["a"], *c["b"], c["r"]]).all() or c["r"] < 0:
                raise VrmError("Invalid collider parameters.")
        for chain in self.springs:
            if chain["center"] is not None:
                self._index(chain["center"], self.nodes, "Spring center")
            for i in chain["colliders"]:
                self._index(i, self.colliders, "Spring collider")
            for j in chain["joints"]:
                self._index(j["node"], self.nodes, "Spring joint")
                if j["tail"] is not None:
                    self._index(j["tail"], self.nodes, "Spring tail")
                if len(j["gdir"]) != 3 or not np.isfinite([j["stiff"], j["drag"], j["gpow"], j["hit"], j["limit"], *j["gdir"]]).all() or j["hit"] < 0:
                    raise VrmError("Invalid spring parameters.")

    def pos(self, node):
        """A node's place in glTF space (Y up)."""
        return self.worlds[node][:3, 3]

    def subtree(self, node):
        out, st = [], [node]
        while st:
            x = st.pop()
            out.append(x)
            st.extend(self.kids[x])
        return out

    def ancestors(self, node):
        x = self.parent.get(node)
        while x is not None:
            yield x
            x = self.parent.get(x)

    def _human(self):
        out = {}
        if self.v1:
            for k, v in self.v1.get("humanoid", {}).get("humanBones", {}).items():
                out[k] = v.get("node")
        else:
            for b in self.v0.get("humanoid", {}).get("humanBones", []):
                k = b["bone"]
                m = re.fullmatch(r"(left|right)Thumb(Proximal|Intermediate)", k)
                if m:  # 0.x counts the thumb's joints one further out than 1.0
                    k = m.group(1) + "Thumb" + {"Proximal": "Metacarpal", "Intermediate": "Proximal"}[m.group(2)]
                out[k] = b.get("node")
        # VRM 0.x gets a synthetic turn node above the scene. Never accept its new
        # index as a bone that was present in the source file.
        source_count = len(self.nodes) - int(bool(self.v0))
        for k, v in out.items():
            if type(v) is not int or not 0 <= v < source_count:
                raise VrmError(f"Humanoid bone {k} refers to an invalid node. Check the humanoid mapping.")
        gone = [k for k in REQUIRED if k not in out]
        if gone:
            raise VrmError("The VRM doesn't say which bones are: " + ", ".join(gone) + ". Set up the humanoid bones and export again.")
        if len(set(out.values())) != len(out):
            raise VrmError("Multiple humanoid roles use the same bone. Check the humanoid mapping.")
        return out

    # ---------------------------------------------------------------- parts and materials
    def _parts(self):
        js = self.js
        live = set()
        for r in js["scenes"][js.get("scene", 0)]["nodes"]:
            live.update(self.subtree(r))
        self.mesh_nodes = {}
        for i, n in enumerate(self.nodes):
            if "mesh" in n and i in live:
                self.mesh_nodes.setdefault(n["mesh"], []).append(i)
        self.parts = []
        for mi, users in sorted(self.mesh_nodes.items()):
            for pi, p in enumerate(js["meshes"][mi]["primitives"]):
                if p.get("mode", 4) not in (4, 5, 6) or "POSITION" not in p["attributes"]:
                    continue
                nv = js["accessors"][p["attributes"]["POSITION"]]["count"]
                ni = js["accessors"][p["indices"]]["count"] if "indices" in p else nv
                mat = p.get("material")
                self.parts.append(dict(
                    id=f"{mi}.{pi}", mesh=mi, prim=pi, material=mat,
                    name=self.names[users[0]] or js["meshes"][mi].get("name") or f"Mesh {mi}",
                    material_name=(js["materials"][mat].get("name") if mat is not None else "") or "",
                    tris=(ni // 3 if p.get("mode", 4) == 4 else max(0, ni - 2)) * len(users),
                    skinned="skin" in self.nodes[users[0]] and "JOINTS_0" in p["attributes"]))
        if not self.parts:
            raise VrmError("There is no visible mesh in this VRM.")

    def texture(self, info):
        if not info or "index" not in info:
            return None
        textures = self.js.get("textures", [])
        t = textures[self._index(info["index"], textures, "Material texture")]
        src = t.get("source")
        for e in ("EXT_texture_webp",):
            src = t.get("extensions", {}).get(e, {}).get("source", src)
        if src is None:
            self.notes.append("A texture is stored in a format the app can't open (KTX2); that part gets a plain colour.")
            return None
        smp = self.js.get("samplers", [{}])[t["sampler"]] if "sampler" in t else {}
        tr = info.get("extensions", {}).get("KHR_texture_transform", {})
        return dict(image=src, uv=tr.get("texCoord", info.get("texCoord", 0)), offset=tr.get("offset", [0, 0]), scale=tr.get("scale", [1, 1]),
                    rotation=tr.get("rotation", 0.0), wrap=[smp.get("wrapS", 10497), smp.get("wrapT", 10497)])

    def material(self, i):
        blank = dict(name="", base=None, factor=[1, 1, 1, 1], alpha="OPAQUE", cutoff=0.5, normal=None, normal_scale=1.0,
                     glow=None, glow_factor=[0, 0, 0])
        if i is None:
            return blank
        m = self.js["materials"][i]
        pbr = m.get("pbrMetallicRoughness", {})
        g = m.get("emissiveFactor", [0, 0, 0])
        k = m.get("extensions", {}).get("KHR_materials_emissive_strength", {}).get("emissiveStrength", 1.0)
        out = dict(blank, name=m.get("name", ""), base=self.texture(pbr.get("baseColorTexture")), factor=(list(pbr.get("baseColorFactor", [])) + [1, 1, 1, 1][len(pbr.get("baseColorFactor", [])):])[:4],
                   alpha=m.get("alphaMode", "OPAQUE"), cutoff=m.get("alphaCutoff", 0.5), normal=self.texture(m.get("normalTexture")),
                   normal_scale=(m.get("normalTexture") or {}).get("scale", 1.0), glow=self.texture(m.get("emissiveTexture")), glow_factor=[c * k for c in g])
        props = (self.v0 or {}).get("materialProperties") or []
        if i < len(props):  # 0.x keeps the MToon originals here; the plain glTF fields can be left empty
            tp, vp = props[i].get("textureProperties", {}), props[i].get("vectorProperties", {})
            if out["base"] is None and tp.get("_MainTex") not in (None, -1):
                out["base"] = self.texture({"index": tp["_MainTex"]})
            if out["normal"] is None and tp.get("_BumpMap") not in (None, -1):
                out["normal"] = self.texture({"index": tp["_BumpMap"]})
            if out["glow"] is None and tp.get("_EmissionMap") not in (None, -1):
                out["glow"] = self.texture({"index": tp["_EmissionMap"]})
                out["glow_factor"] = (vp.get("_EmissionColor") or [0, 0, 0])[:3]
        return out

    def image_bytes(self, i):
        images = self.js.get("images", [])
        im = images[self._index(i, images, "Image")]
        if "bufferView" not in im:
            raise VrmError("This VRM points at texture files outside itself. Export it with the textures included.")
        v = self.js["bufferViews"][im["bufferView"]]
        o = v.get("byteOffset", 0)
        b = bytes(self.bin[o:o + v["byteLength"]])
        ext = "png" if b[:4] == b"\x89PNG" else "jpg" if b[:2] == b"\xff\xd8" else "webp" if b[8:12] == b"WEBP" else "bin"
        return b, ext

    def thumbnail(self):
        try:
            if self.v1:
                i = self.v1.get("meta", {}).get("thumbnailImage")
            else:
                t = self.v0.get("meta", {}).get("texture")
                i = self.js["textures"][t].get("source") if isinstance(t, int) and t >= 0 else None
            return self.image_bytes(i) if isinstance(i, int) else None
        except (VrmError, KeyError, IndexError):
            return None

    # ---------------------------------------------------------------- which bones move what
    def _weights(self):
        n = len(self.nodes)
        self.part_weight = {}
        for p in self.parts:
            w = np.zeros(n)
            prim = self.js["meshes"][p["mesh"]]["primitives"][p["prim"]]
            at = prim["attributes"]
            for u in self.mesh_nodes[p["mesh"]]:
                if "skin" not in self.nodes[u]:
                    continue
                joints = np.array(self.js["skins"][self.nodes[u]["skin"]]["joints"])
                total = np.zeros(self.js["accessors"][at["POSITION"]]["count"], float)
                for s in range(4):
                    jk, wk = f"JOINTS_{s}", f"WEIGHTS_{s}"
                    if (jk in at) != (wk in at):
                        raise VrmError(f"Part {p['id']} has unmatched {jk}/{wk} attributes.")
                    if jk in at:
                        ja, ga = self.accessor(at[jk]), self.accessor(at[wk])
                        if ja.shape != ga.shape or ja.shape != (len(total), 4) or ja.dtype.kind != "u":
                            raise VrmError(f"Part {p['id']} has malformed skin attributes.")
                        if np.any(ja >= len(joints)) or not np.isfinite(ga).all() or np.any(ga < 0):
                            raise VrmError(f"Part {p['id']} has invalid joint indices or weights.")
                        total += ga.sum(axis=1)
                        np.add.at(w, joints[ja.astype(np.int64).ravel()], ga.astype(np.float64).ravel())
                if np.any(total <= 1e-8):
                    self.notes.append(f"Part {p['id']} has unweighted vertices; check attachment and fit.")
                if np.any((total > 1e-8) & (np.abs(total - 1) > .02)):
                    self.notes.append(f"Part {p['id']} has non-normalized skin weights; check deformation.")
            self.part_weight[p["id"]] = w
        self.own = sum(self.part_weight.values())
        self.total = np.zeros(n)
        for i in range(n):
            if self.own[i] > 0:
                self.total[i] += self.own[i]
                for a in self.ancestors(i):
                    self.total[a] += self.own[i]

    def legs(self, side):
        """The three bones that really move this leg. Usually the humanoid ones; avatars with animal legs
        often list hidden human legs there while the mesh hangs on another chain."""
        hu = [self.human[side + b] for b in ("UpperLeg", "LowerLeg", "Foot")]
        if any(side + k in (self._rig_profile or {}).get("bones", {}) for k in ("UpperLeg", "LowerLeg", "Foot")):
            return hu, "user-mapped leg bones"
        sx = 1.0 if side == "left" else -1.0
        humanoid = set(self.subtree(self.human["leftUpperLeg"])) | set(self.subtree(self.human["rightUpperLeg"]))
        upper = set(self.subtree(self.human["spine"]))
        reach = 0.15 * max(0.3, float(self.pos(self.human["hips"])[1] - self.pos(hu[2])[1]))
        best = None
        for c in self.subtree(self.human["hips"])[1:]:
            if c in humanoid or c in upper or self.total[c] <= 0 or self.pos(c)[0] * sx <= 0:
                continue
            if np.linalg.norm(self.pos(c) - self.pos(hu[0])) > reach:
                continue
            ch = [c]
            ks = [k for k in self.kids[c] if self.total[k] > 0 and self.pos(k)[1] < self.pos(c)[1]]
            if ks:
                ch.append(max(ks, key=lambda k: self.total[k]))
                # Animal legs have a hock between knee and ankle: the ankle is the bone at the real foot
                # (the first one there; a toe bone can share its place).
                low = [k for k in self.subtree(ch[1])[1:] if self.total[k] > 0]
                if low:
                    d = {k: float(np.linalg.norm(self.pos(k) - self.pos(hu[2]))) for k in low}
                    near = [k for k in low if d[k] < min(d.values()) + 0.02]
                    ch.append(min(near, key=lambda k: len(list(self.ancestors(k)))))
            if len(ch) == 3 and self.own[ch[0]] > 0 and (best is None or self.total[c] > self.total[best[0]]):
                best = ch
        if best and self.total[hu[0]] < 0.25 * self.total[best[0]]:
            return best, "separate leg bones"
        return hu, "standard"

    def eyes(self):
        out = [self.human[k] for k in ("leftEye", "rightEye") if k in self.human]
        return [i for i in out if self.own[i] > 0 or self.total[i] > 0]

    def jaw(self):
        c = [self.human["jaw"]] if "jaw" in self.human else []
        head = set(self.subtree(self.human["head"]))
        c += [i for i in sorted(head) if "jaw" in tokens(self.names[i])]
        c = [i for i in c if self.total[i] > 0]
        return c[0] if c else None

    # ---------------------------------------------------------------- springs, in one form for both versions
    def _springs(self):
        chains, cols = [], []
        def groups_for(refs, groups):
            return [c for g in refs for c in groups[self._index(g, groups, "Spring collider group")]]
        if self.v1:
            sb = self.js.get("extensions", {}).get("VRMC_springBone") or {}
            for c in sb.get("colliders", []):
                shp = c.get("shape", {})
                s = shp.get("sphere") or shp.get("capsule")
                cols.append(None if not s else dict(node=c["node"], capsule="capsule" in shp, a=s.get("offset", [0, 0, 0]),
                                                    b=s.get("tail", s.get("offset", [0, 0, 0])), r=float(s.get("radius", 0))))
            groups = [g.get("colliders", []) for g in sb.get("colliderGroups", [])]
            for sp in sb.get("springs", []):
                js = sp.get("joints", [])
                for j in js:
                    self._index(j.get("node"), self.nodes, "Spring joint")
                label = sp.get("name", "").split("]")[-1].strip()
                chains.append(dict(label=label, center=sp.get("center"), colliders=groups_for(sp.get("colliderGroups") or [], groups),
                                   joints=[dict(node=a["node"], tail=b["node"], stiff=float(a.get("stiffness", 1)), drag=float(a.get("dragForce", 0.5)),
                                                gpow=float(a.get("gravityPower", 0)), gdir=a.get("gravityDir", [0, -1, 0]), hit=float(a.get("hitRadius", 0)),
                                                limit=self._limit(a)) for a, b in zip(js, js[1:])]))
        else:
            sa = self.v0.get("secondaryAnimation") or {}
            groups = []
            for g in sa.get("colliderGroups", []):
                ids = []
                for c in g.get("colliders", []):
                    o = c.get("offset", {})
                    off = [o.get("x", 0), o.get("y", 0), -o.get("z", 0)]  # 0.x stores this one in Unity's handedness
                    ids.append(len(cols))
                    cols.append(dict(node=g["node"], capsule=False, a=off, b=off, r=float(c.get("radius", 0))))
                groups.append(ids)
            for g in sa.get("boneGroups", []):
                gd = g.get("gravityDir", {})
                base = dict(stiff=float(g.get("stiffiness", 1)), drag=float(g.get("dragForce", 0.4)), gpow=float(g.get("gravityPower", 0)),
                            gdir=[gd.get("x", 0), gd.get("y", -1), gd.get("z", 0)], hit=float(g.get("hitRadius", 0.02)), limit=0.0)
                ctr = g.get("center", -1)
                for root in g.get("bones", []):
                    self._index(root, range(len(self.nodes) - 1), "Spring root")
                    todo = [root]
                    while todo:
                        x, js = todo.pop(), []
                        while True:
                            ks = self.kids[x]
                            js.append(dict(base, node=x, tail=ks[0] if ks else None))
                            if not ks:
                                break
                            todo += ks[1:]
                            x = ks[0]
                        chains.append(dict(label=g.get("comment", ""), center=ctr if ctr >= 0 else None,
                                           colliders=groups_for(g.get("colliderGroups", []), groups), joints=js))
        for c in chains:
            if c["joints"]:
                r = c["joints"][0]["node"]
                c["kind"] = kind_of([c["label"], self.names[r]] + [self.names[a] for a in list(self.ancestors(r))[:2]])
        return [c for c in chains if c["joints"]], cols

    AUTO = {0: (1.3, 0.75, 0.05), 1: (1.8, 0.8, 0.045), 2: (0.6, 0.65, 0.03), 3: (1.15, 0.9, 0.02), 4: (1.5, 0.6, 0.03)}  # stiffness, drag, radius

    def _still(self):
        """Bones that never get a swing of their own: the body, the feet, the eyes and the jaw."""
        human = set(self.human.values())
        feet = set().union(*(self.subtree(self.legs(s)[0][2]) for s in ("left", "right")))
        legs = {i for s in ("left", "right") for i in self.legs(s)[0]}
        return human | legs | feet | set(self.eyes()) | ({self.jaw()} if self.jaw() is not None else set())

    def _grow(self, root, kind, have, still, how):
        """Chains from this bone outwards, one per branch, with typical settings."""
        todo, n = [root], 0
        while todo:
            x, js = todo.pop(), []
            while x not in still and x not in have:
                have.add(x)
                ks = sorted((q for q in self.kids[x] if q not in still), key=lambda q: -self.total[q])
                st, dr, hit = self.AUTO[kind]
                js.append(dict(node=x, tail=ks[0] if ks else None, stiff=st, drag=dr, gpow=0.0, gdir=[0, -1, 0], hit=hit, limit=0.45 if kind == 4 else 1.1))
                if not ks or self.total[ks[0]] <= 0:
                    break
                todo += [q for q in ks[1:] if self.total[q] > 0]
                x = ks[0]
            if js:
                self.springs.append(dict(label="", center=None, colliders=[], joints=js, kind=kind, how=how))
                n += 1
        return n

    def add_auto_springs(self):
        """Swing for tails, ears, hair, cloth and wings that have bones but no settings in the file. The numbers are
        typical of avatars that do have them."""
        have = {j["node"] for c in self.springs for j in c["joints"]}
        kinds, still, n = {c["kind"] for c in self.springs}, self._still(), 0
        for i in self.subtree(self.human["hips"])[1:]:
            if i in still or i in have or self.own[i] <= 0:
                continue
            k = kind_of([self.names[i]], None)
            if k is not None and k not in kinds and self.parent[i] not in have:
                n += self._grow(i, k, have, still, "auto")
        return n

    def loose(self):
        """Bones that move something but have no swing and no name that says what they are: (first bone, how far they reach)."""
        have, still, out = {j["node"] for c in self.springs for j in c["joints"]}, self._still(), []
        for i in self.subtree(self.human["hips"])[1:]:
            if i in still or i in have or self.total[i] <= 0 or not (self.parent[i] in still or self.parent[i] == self.human["hips"]):
                continue
            sub = [x for x in self.subtree(i) if self.total[x] > 0]
            if any(x in still for x in sub):  # a helper in the middle of the body
                continue
            far = max(float(np.linalg.norm(self.pos(x) - self.pos(i))) for x in sub)
            if far > 0.03 or self.own[i] > 0:
                out.append((i, far))
        return out

    def set_chains(self, want):
        """The person's own say on single chains: {first bone: {"as": what it is or "still", "soft": how soft}}."""
        roots = {c["joints"][0]["node"]: c for c in self.springs}
        for k, w in want.items():
            i, kind = int(k), KIND_IDS.get(w.get("as"))
            c = roots.get(i)
            if c is not None:
                if w.get("as") == "still":
                    self.springs = [x for x in self.springs if x is not c]
                elif kind is not None:
                    c["kind"] = kind
            elif kind is not None and 0 <= i < len(self.nodes):
                before = len(self.springs)
                self._grow(i, kind, {j["node"] for x in self.springs for j in x["joints"]}, self._still(), "own")
                for x in self.springs[before:]:
                    x["root"] = i
        for c in self.springs:
            w = want.get(str(c.get("root", c["joints"][0]["node"])), {})
            c["soft"] = float(w.get("soft", 1.0))

    def hand_wings(self):
        """True when wing chains hang under a hand."""
        hands = {self.human[s + "Hand"] for s in ("left", "right")}
        return any(c["kind"] == 4 and (c["joints"][0]["node"] in hands or hands & set(self.ancestors(c["joints"][0]["node"]))) for c in self.springs)

    def chain_list(self):
        """What the window shows under "Tail, ears, hair and wings". Works on what add_auto_springs leaves."""
        out = []
        for c in self.springs:
            js = [j["node"] for j in c["joints"]]
            if not any(self.total[i] > 0 for i in js):
                continue
            ends = [self.pos(i) for i in js] + [self.pos(j["tail"]) for j in c["joints"][-1:] if j["tail"] is not None]
            out.append(dict(id=str(js[0]), name=self.names[js[0]] or c["label"] or f"Bone {js[0]}", kind=c["kind"], joints=len(js), joint_nodes=js, joint_tails=[j["tail"] for j in c["joints"]], feel=[[round(float(j.get(k) or 0), 4) for k in ("stiff", "drag", "gpow", "limit")] for j in c["joints"]], how=c.get("how", "file"),
                            size=round(float(sum(np.linalg.norm(b - a) for a, b in zip(ends, ends[1:]))), 3), bones=[i for i in self.subtree(js[0]) if self.own[i] > 0]))
        for i, far in self.loose():
            out.append(dict(id=str(i), name=self.names[i] or f"Bone {i}", kind=None, joints=0, joint_nodes=[], joint_tails=[], how="none", size=round(far, 3), bones=[x for x in self.subtree(i) if self.own[x] > 0]))
        return out

    def borrow_springs(self, other):
        """Swing settings from another copy of the same avatar (same bone names in the same places)."""
        # Names can repeat on mirrored/independent limbs or clothing armatures.
        # A whole chain must match one-to-one; never take a final same-name joint
        # or join disconnected partial chains just because some labels matched.
        ref = {}
        for i, name in enumerate(self.names):
            if name: ref.setdefault(name, []).append(i)
        size = max(0.3, float(self.pos(self.human["head"])[1]))
        limit = 0.002 * size
        their_roles = {n:k for k,n in other.human.items()}
        our_roles = {n:k for k,n in self.human.items()}
        def address(v, roles, i):
            path = []
            for j in (i, *v.ancestors(i)):
                if j in roles: return roles[j], tuple(path)
                path.append(v.names[j])
            return None, tuple(path)
        referenced = set()
        for c in other.springs:
            if c["center"] is not None: referenced.add(c["center"])
            for ix in c["colliders"]:
                coll = other.colliders[ix]
                if coll: referenced.add(coll["node"])
            for j in c["joints"]:
                referenced.add(j["node"])
                if j["tail"] is not None: referenced.add(j["tail"])
        chosen = {}
        for i in referenced:
            candidates = [j for j in ref.get(other.names[i], ()) if np.linalg.norm(self.pos(j)-other.pos(i)) < limit]
            key = address(other,their_roles,i)
            if key[0] is not None:
                candidates = [j for j in candidates if address(self,our_roles,j)[0] == key[0]]
            if len(candidates)>1:
                candidates = [j for j in candidates if address(self,our_roles,j) == key]
            if len(candidates)==1: chosen[i]=candidates[0]
        # Different source joints must never collapse onto one remaining candidate.
        inverse = {}
        for i,j in chosen.items(): inverse.setdefault(j,[]).append(i)
        for ids in inverse.values():
            if len(ids)>1:
                for i in ids: chosen.pop(i)
        got, cmap, cols = [], {}, []
        for c in other.springs:
            js = c["joints"]
            if not js or any(j["node"] not in chosen or (j["tail"] is not None and j["tail"] not in chosen) for j in js): continue
            if c["center"] is not None and c["center"] not in chosen: continue
            if any(not other.colliders[ix] or other.colliders[ix]["node"] not in chosen for ix in c["colliders"]): continue
            ids = [chosen[j["node"]] for j in js]
            if len(ids)!=len(set(ids)) or any(parent not in self.ancestors(child) for parent,child in zip(ids,ids[1:])): continue
            remapped = [dict(j,node=chosen[j["node"]],tail=chosen.get(j["tail"]),
                             tail_at=None if j["tail"] is None else other.pos(j["tail"])) for j in js]
            mapped_cols=[]
            for ix in c["colliders"]:
                if ix not in cmap:
                    coll=other.colliders[ix]
                    cmap[ix]=len(self.colliders)+len(cols)
                    cols.append(dict(coll,node=chosen[coll["node"]]))
                mapped_cols.append(cmap[ix])
            got.append(dict(c,joints=remapped,center=chosen.get(c["center"]),lost_center=False,colliders=mapped_cols))
        if got:
            replaced = {j["node"] for c in got for j in c["joints"]}
            self.springs = [c for c in self.springs if not any(j["node"] in replaced for j in c["joints"])] + got
            self.colliders.extend(cols)
        return len(got)

    @staticmethod
    def _limit(jt):
        """Largest swing of a joint in radians (0 = none given), from VRMC_springBone_limit."""
        lim = ((jt.get("extensions") or {}).get("VRMC_springBone_limit") or {}).get("limit") or {}
        for kind, v in lim.items():
            if kind in ("cone", "hinge"):
                return min(max(float(v.get("angle", 0)), 0.0), math.pi)
            if kind == "spherical":
                return min(max(float(v.get("pitch", 0)), float(v.get("yaw", 0)), 0.0), math.pi)
        return 0.0

    # ---------------------------------------------------------------- face shapes
    def target_names(self, mi):
        m = self.js["meshes"][mi]
        t = m.get("extras", {}).get("targetNames") if isinstance(m.get("extras"), dict) else None
        if not t:
            for p in m["primitives"]:
                if isinstance(p.get("extras"), dict) and p["extras"].get("targetNames"):
                    t = p["extras"]["targetNames"]
                    break
        return [str(x) for x in t or []]

    def _binds(self, one, pair1, pair0, by_name, name_pair, custom_names=False):
        """[(mesh, target, weight)] of an expression; when the file's list is empty, by the shape's name."""
        def valid(m,t,w,unit):
            return (type(m) is int and m in self.mesh_nodes and type(t) is int and t >= 0 and
                    any(t < len(p.get("targets", [])) and "POSITION" in p["targets"][t] for p in self.js["meshes"][m]["primitives"])
                    and type(w) in (int,float) and math.isfinite(w) and 0 < w <= unit)
        out = []
        if self.v1:
            ex = self.v1.get("expressions", {})
            ex = {(plain(k) if custom_names else k):v for kind in ("custom","preset") for k,v in (ex[kind].items() if isinstance(ex,dict) and isinstance(ex.get(kind),dict) else [])}
            for names in (one, pair1):
                for k in names:
                    g = ex.get(k)
                    inst = {}
                    for b in g.get("morphTargetBinds", []) or [] if isinstance(g,dict) else ():
                        if not isinstance(b, dict): continue
                        n,t,w = b.get("node"),b.get("index"),b.get("weight",1)
                        if type(n) is not int or not 0 <= n < len(self.nodes): continue
                        m = self.nodes[n].get("mesh")
                        if valid(m,t,w,1): inst.setdefault((m,t),{})[n] = float(w)
                    out.extend((m,t,next(iter(ws.values()))) for (m,t),ws in inst.items()
                               if set(ws) == set(self.mesh_nodes[m]) and len(set(ws.values())) == 1)
                    if names is one and out: break
                if out: break
        else:
            gs = (self.v0.get("blendShapeMaster") or {}).get("blendShapeGroups", [])
            for names in (one, pair0):
                for g in gs or []:
                    if not isinstance(g,dict): continue
                    key = plain(str(g.get("name", ""))) if custom_names else str(g.get("presetName", "")).lower()
                    if key not in names: continue
                    for b in g.get("binds", []) or []:
                        if not isinstance(b,dict): continue
                        m,t,w = b.get("mesh"), b.get("index"), b.get("weight",100)
                        if valid(m,t,w,100): out.append((m,t,float(w)/100))
                    if names is one and out: break
                if out: break
        if out:
            return out
        for mi in self.mesh_nodes:
            low = [plain(t) if custom_names else t.lower() for t in self.target_names(mi)]
            hit = next((low.index(n) for n in by_name if n in low), None)
            if hit is not None and (not custom_names or valid(mi, hit, 1.0, 1)):
                out.append((mi, hit, 1.0))
            elif name_pair and all(n in low for n in name_pair):
                out += [(mi, low.index(n), 1.0) for n in name_pair]
        return out

    def breathing(self):
        """Prefer an authored VRM expression, then unambiguous inhale target names."""
        names = ("breathing", "breath", "inhale", "breathin", "breathe",
                 "idlebreathing", "idlebreath", "chestbreathing", "chestbreath",
                 "breathingidle", "breathingin", "breathingblendshape")
        binds = self._binds(names, (), names, names, (), custom_names=True)
        if binds:
            return binds
        chest = ("idlebreathingchest", "breathingchest", "chestinhale")
        belly = ("idlebreathingbelly", "breathingbelly", "bellyinhale")
        return [(m, t, w * gain) for group, gain in ((chest, 0.58), (belly, 0.42))
                for m, t, w in self._binds((), (), (), group, (), custom_names=True)]

    def _face(self, enhanced=False):
        """[(movement, [(mesh, target, weight)], half)]: half is '<' or '>' when only the character's left or right half of a
        two-sided shape counts, else ''."""
        have = {mi: {} for mi in self.mesh_nodes}
        for mi in self.mesh_nodes:
            if self.js["meshes"][mi]["primitives"][0].get("targets"):
                n = len(self.js["meshes"][mi]["primitives"][0]["targets"])
                for i, t in enumerate(self.target_names(mi)[:n]):
                    have[mi].setdefault(plain(t), i)
        presets = {"Pucker": ("ou", "u"), "Funnel": ("oh", "o")}

        def look(names):
            """The first name that some mesh has, on every mesh that has it."""
            for nm in names:
                b = [(mi, h[nm], 1.0) for mi, h in have.items() if nm in h]
                if b:
                    return b
            return []

        out = []
        for mv, names in FACE:
            if enhanced:names=names+FACE_EXTRA.get(mv,[])
            if mv in ONE_SIDED:
                b = look(names) or self._binds(presets[mv], (), (), [], ())
                if b:
                    out.append((mv, b, ""))
                continue
            sides = {s: look([n.replace("#", w) for n in names if "#" in n for w in ws]) for s, ws in (("L", ("left", "l")), ("R", ("right", "r")))}
            if not (sides["L"] and sides["R"]):
                both = self.blink if mv == "Blink" else look([n for n in names if "#" not in n])
                if not both:
                    continue
                out += [(mv + "L", both, "<"), (mv + "R", both, ">")]
            else:
                out += [(mv + s, sides[s], "") for s in "LR"]
        return out

    shape_choice = {}  # {name: 0..1}, the person's own body sliders; only a conversion sets them

    def default_shapes(self):
        """{mesh: {target: weight}} the avatar stands there with: as saved, then as the person set its body sliders."""
        out = self.saved_shapes()
        for name, w in self.shape_choice.items():
            for mi, t in shapes.places(self, name):
                out.setdefault(mi, {})[t] = float(w)
        return {mi: d for mi, e in out.items() if (d := {t: w for t, w in e.items() if abs(w) > 1e-4})}

    def saved_shapes(self):
        """{mesh: {target: weight}} the avatar is saved with (body sliders left on)."""
        out = {}
        for mi, users in self.mesh_nodes.items():
            w = self.nodes[users[0]].get("weights") or self.js["meshes"][mi].get("weights") or []
            d = {i: float(x) for i, x in enumerate(w) if abs(x) > 1e-4}
            if d:
                out[mi] = d
        return out

    # ---------------------------------------------------------------- loose pieces inside a part
    def pieces(self, pid):
        """Cache immutable exact topology within this source Vrm instance."""
        cache=getattr(self,"_piece_cache",None)
        if cache is None:self._piece_cache=cache={}
        if pid in cache:return cache[pid]
        tri,lab=self._pieces_uncached(pid)
        # Bounded to one million triangles; the source instance itself is replaced on any
        # source/profile/hash change. Cache never crosses a revision.
        if len(tri)<=1_000_000:
            if sum(len(q[0]) for q in cache.values())+len(tri)>1_000_000:cache.clear()
            tri.flags.writeable=False;lab.flags.writeable=False
            cache[pid]=(tri,lab)
        return tri,lab

    def _pieces_uncached(self, pid):
        """(triangles x 3 vertex numbers, a piece label per triangle). A piece is what hangs together."""
        mi, pi = (int(x) for x in pid.split("."))
        p = self.js["meshes"][mi]["primitives"][pi]
        pos = self.accessor(p["attributes"]["POSITION"])
        idx = self.accessor(p["indices"]).ravel().astype(np.int64) if "indices" in p else np.arange(len(pos))
        tri = idx[:len(idx) // 3 * 3].reshape(-1, 3)
        _, w = np.unique(np.round(pos * 1e5).astype(np.int64), axis=0, return_inverse=True)
        t = w.reshape(-1)[tri]
        if not len(t):return tri,np.empty(0,dtype=np.int64)
        lab = np.arange(t.max() + 1)
        while True:
            m = np.minimum(np.minimum(lab[t[:, 0]], lab[t[:, 1]]), lab[t[:, 2]])
            q = lab.copy()
            for k in range(3):
                np.minimum.at(q, t[:, k], m)
            q = q[q]
            if (q == lab).all():
                return tri, lab[t[:, 0]]
            lab = q

    def piece_at(self, pid, triangle):
        """Numbers of the triangles that hang together with this one."""
        tri, lab = self.pieces(pid)
        if not 0 <= triangle < len(tri):
            return []
        return np.nonzero(lab == lab[triangle])[0].tolist()

    # ---------------------------------------------------------------- clear layers over the eyes
    def eye_pieces(self):
        """Loose pieces that turn with an eye: (eye, part, a triangle of it, its corners in the world as triangles x 3 x 3,
        its vertex numbers). Without eye bones: small pieces on the head that are called eye or are see-through."""
        out, body, eyes = [], set(self.human.values()), self.eyes()
        for e in eyes or [self.human["head"]]:
            # some rigs have a second eye bone in the same place that shares the weight
            both = [e] + [i for i in range(len(self.nodes)) if i not in body and self.own[i] > 0 and np.linalg.norm(self.pos(i) - self.pos(e)) < 2e-3]
            for p in self.parts:
                if self.part_weight[p["id"]][both].sum() <= 0:
                    continue
                if not eyes:
                    m = self.material(p["material"])
                    if not re.search(r"(?i)eye(?!brow|lash|lid|liner)|iris|pupil|cornea|sclera", f"{m['name']} {p['name']}") and m["factor"][3] >= 0.9:
                        continue
                prim = self.js["meshes"][p["mesh"]]["primitives"][p["prim"]]
                at = prim["attributes"]
                u = next(u for u in self.mesh_nodes[p["mesh"]] if "skin" in self.nodes[u])
                sk = self.js["skins"][self.nodes[u]["skin"]]
                on = [sk["joints"].index(i) for i in both if i in sk["joints"]]
                if not on or "inverseBindMatrices" not in sk or prim.get("mode", 4) != 4:
                    continue
                pos = self.accessor(at["POSITION"]).astype(np.float64)
                w = np.zeros(len(pos))
                for s in range(4):
                    if f"JOINTS_{s}" in at and f"WEIGHTS_{s}" in at:
                        w += (self.accessor(at[f"WEIGHTS_{s}"]).astype(np.float64) * np.isin(self.accessor(at[f"JOINTS_{s}"]), on)).sum(1)
                m = self.worlds[sk["joints"][on[0]]] @ self.accessor(sk["inverseBindMatrices"]).astype(np.float64).reshape(-1, 4, 4)[on[0]].T
                xyz = pos @ m[:3, :3].T + m[:3, 3]
                tri, lab = self.pieces(p["id"])
                share = np.bincount(lab, w[tri].mean(1)) / np.maximum(np.bincount(lab), 1)
                for k in np.nonzero(share > 0.6)[0]:
                    own = tri[lab == k]
                    at3 = xyz[own]
                    if eyes or np.ptp(at3.reshape(-1, 3), axis=0).max() < 0.1 * max(self.pos(e)[1], 0.5):
                        out.append((e, p, int(np.nonzero(lab == k)[0][0]), at3, own))
        return out

    def clear_layers(self):
        """{part: a triangle of each piece, or True when it is the whole part} of the clear gloss layers over the eyes. The game draws everything solid, so
        such a layer would be a lid. Exporters often lose the note that it is see-through, so this goes by what it does:
        a painted eye that is covered all over was meant to be seen through its cover."""
        reach, out = 0.02 * max(self.pos(self.human["head"])[1], 0.5), {}
        them = self.eye_pieces()
        for e, p, seed, front, tri in them:
            m = self.material(p["material"])
            others = [back for e2, q, _s, back, _t in them if e2 == e and q["material"] != p["material"] and self.material(q["material"])["base"] is not None]
            covers = max((lies_over(front, b, reach) for b in others), default=0.0)
            clear = m["factor"][3] < 0.9
            if covers >= 0.75 or clear and (covers >= 0.25 or max((lies_over(b, front[:, ::-1], reach) for b in others), default=0.0) >= 0.5) \
                    or covers >= 0.4 and m["base"] is not None and self.picture_alpha(p, m, tri) < 0.25:
                out.setdefault(p["id"], []).append(seed)
        return {k: True if len(v) == len(np.unique(self.pieces(k)[1])) else v for k, v in out.items()}

    def picture_alpha(self, p, m, tri):
        """How solid the picture is where these triangles use it, 0 to 1. 1 when that can't be told."""
        at = self.js["meshes"][p["mesh"]]["primitives"][p["prim"]]["attributes"]
        t = m["base"]
        if f"TEXCOORD_{t['uv']}" not in at:
            return 1.0
        raw, ext = self.image_bytes(t["image"])
        a = png_alpha(raw) if ext == "png" else None
        if a is None:
            return 1.0
        uv = self.accessor(at[f"TEXCOORD_{t['uv']}"]).astype(np.float64)[tri]
        uv = np.concatenate([uv.mean(1), (uv * [[[0.6], [0.2], [0.2]]]).sum(1), (uv * [[[0.2], [0.6], [0.2]]]).sum(1), (uv * [[[0.2], [0.2], [0.6]]]).sum(1)])
        uv = uv * t["scale"] + t["offset"]
        x, y = (np.floor(uv[:, i] * n).astype(int) % n for i, n in ((0, a.shape[1]), (1, a.shape[0])))
        return float(a[y, x].mean()) / 255

    # ---------------------------------------------------------------- writing a cut-down copy
    def write_copy(self, out, hidden=(), for_blender=True, cut=None, expression_preview=True):
        """The same model without what isn't needed. For Blender: numbered names, one material per part, no
        textures, only the face shapes that are used. For the preview: textures, materials, compact geometric expressions and body sliders as they
        are saved.
        cut = {part: [a triangle of each loose piece to leave out]}."""
        js = self.js
        nodes = [{k: v for k, v in n.items() if k in ("name", "children", "translation", "rotation", "scale", "matrix", "mesh", "skin")} for n in self.nodes]
        keep_t, defaults = {}, self.default_shapes()
        if for_blender:
            for m, t, _w in self.blink + self.aa + [b for _, bs, _ in self.face for b in bs]:
                keep_t.setdefault(m, set()).add(t)
            for m, d in defaults.items():
                keep_t.setdefault(m, set()).update(d)
        studio = self.expression_preview_bindings() if expression_preview and not for_blender else {}
        if studio and self._rig_profile:
            # Give deliberately selected poses priority over automatic extras under the
            # preview texture budget. Keep regressions isolated to avatars with overrides.
            user_poses = self._rig_profile["poses"]
            studio = {k:studio[k] for k in (*user_poses, *studio) if k in studio}
        # Limit morph texture growth. A binding is exported in full or not at all, never as a partial emotion.
        for key, binds in list(studio.items()):
            new = {}
            for m, t, _ in binds:
                new.setdefault(m, set()).add(t)
            if any(len(keep_t.get(m, set()) | ts) > 32 for m, ts in new.items()):
                studio = {k: b for k, b in studio.items() if k != key}
                continue
            for m, ts in new.items(): keep_t.setdefault(m, set()).update(ts)
        ids = {p["id"]: p for p in self.parts}
        acc_map, accessors, bv_map, views, blobs, pos = {}, [], {}, [], [], 0

        def put(raw):
            nonlocal pos
            blobs.append(raw)
            pos += len(raw)
            pad = -len(raw) % 4
            if pad:
                blobs.append(np.zeros(pad, np.uint8))
                pos += pad

        def bview(i):
            if i not in bv_map:
                v = js["bufferViews"][i]
                o = v.get("byteOffset", 0)
                nv = {"buffer": 0, "byteOffset": pos, "byteLength": v["byteLength"]}
                if "byteStride" in v:
                    nv["byteStride"] = v["byteStride"]
                bv_map[i] = len(views)
                views.append(nv)
                put(np.asarray(self.bin[o:o + v["byteLength"]]))
            return bv_map[i]

        def acc(i):
            if i not in acc_map:
                a = json.loads(json.dumps({k: v for k, v in js["accessors"][i].items() if k not in ("name", "extras")}))
                if "bufferView" in a:
                    a["bufferView"] = bview(a["bufferView"])
                if "sparse" in a:
                    for k in ("indices", "values"):
                        a["sparse"][k]["bufferView"] = bview(a["sparse"][k]["bufferView"])
                acc_map[i] = len(accessors)
                accessors.append(a)
            return acc_map[i]

        zero = {}
        def empty_delta(p):
            count = js["accessors"][p["attributes"]["POSITION"]]["count"]
            if count not in zero:
                # A glTF accessor without a bufferView is initialized with zeros (no big zero buffers).
                zero[count] = len(accessors)
                accessors.append({"componentType":5126, "count":count, "type":"VEC3", "min":[0.,0.,0.], "max":[0.,0.,0.]})
            return zero[count]
        def targets(p, order):
            src = p.get("targets", [])
            return [{"POSITION": acc(src[t]["POSITION"]) if t < len(src) and "POSITION" in src[t] else empty_delta(p)}
                    for t in order]

        slid = {}

        def with_sliders(mi, p, q):
            """The preview shows the body the way its sliders are saved, like the finished avatar."""
            for k in ("POSITION", "NORMAL"):
                on = [(t, w) for t, w in defaults[mi].items() if t < len(p.get("targets", [])) and k in p["targets"][t]] if k in q["attributes"] else []
                if not on:
                    continue
                key = (p["attributes"][k], tuple((p["targets"][t][k], w) for t, w in on))
                if key not in slid:
                    a = self.accessor(p["attributes"][k]).astype(np.float64)
                    for t, w in on:
                        a = a + w * self.accessor(p["targets"][t][k])
                    if k == "NORMAL":
                        a = a / np.maximum(np.linalg.norm(a, axis=1, keepdims=True), 1e-9)
                    a = np.ascontiguousarray(a.astype("<f4"))
                    views.append({"buffer": 0, "byteOffset": pos, "byteLength": a.nbytes})
                    put(a.ravel().view(np.uint8))
                    accessors.append({"bufferView": len(views) - 1, "componentType": 5126, "count": len(a), "type": "VEC3", "min": a.min(0).tolist(), "max": a.max(0).tolist()})
                    slid[key] = len(accessors) - 1
                q["attributes"][k] = slid[key]

        materials = [] if for_blender else [{k: v for k, v in m.items() if k not in ("extras",)} for m in js.get("materials", [])]
        props = (self.v0 or {}).get("materialProperties") or []
        for i, m in enumerate(materials):
            # Match the converter: prefer authored glTF bindings, including texture transforms/scale;
            # VRM 0.x MToon may instead carry these bindings only in its legacy property table.
            legacy = props[i].get("textureProperties", {}) if i < len(props) else {}
            for key, slot in (("_MainTex", "baseColorTexture"), ("_BumpMap", "normalTexture"), ("_EmissionMap", "emissiveTexture")):
                idx = legacy.get(key)
                if type(idx) is not int or not 0 <= idx < len(js.get("textures", [])):
                    continue
                if key == "_MainTex":
                    pbr = m.get("pbrMetallicRoughness", {})
                    if slot not in pbr:
                        m["pbrMetallicRoughness"] = dict(pbr, baseColorTexture={"index": idx})
                elif slot not in m:
                    m[slot] = {"index": idx}
                    if key == "_EmissionMap":
                        m["emissiveFactor"] = [min(1.0, max(0.0, float(c))) for c in self.material(i)["glow_factor"]]
            m["extensions"] = {k: v for k, v in m.get("extensions", {}).items() if k in ("KHR_materials_unlit", "KHR_materials_emissive_strength")}
        meshes, mesh_map = [], {}
        for mi in self.mesh_nodes:
            prims, order = [], sorted(keep_t.get(mi, ()))
            for pi, p in enumerate(js["meshes"][mi]["primitives"]):
                pid = f"{mi}.{pi}"
                if pid not in ids or pid in hidden:
                    continue
                q = {"attributes": {k: acc(v) for k, v in p["attributes"].items() if re.match(r"POSITION|NORMAL|TEXCOORD_|JOINTS_|WEIGHTS_", k)}}
                if (cut or {}).get(pid) and p.get("mode", 4) == 4:
                    tri, lab = self.pieces(pid)
                    gone = {int(lab[t]) for t in cut[pid] if 0 <= t < len(tri)}
                    tri = tri[~np.isin(lab, list(gone))]
                    if not len(tri):
                        continue
                    views.append({"buffer": 0, "byteOffset": pos, "byteLength": tri.size * 4})
                    put(tri.astype("<u4").ravel().view(np.uint8))
                    accessors.append({"bufferView": len(views) - 1, "componentType": 5125, "count": int(tri.size), "type": "SCALAR"})
                    q["indices"] = len(accessors) - 1
                elif "indices" in p:
                    q["indices"] = acc(p["indices"])
                if p.get("mode", 4) != 4:
                    q["mode"] = p["mode"]
                if for_blender:
                    q["material"] = len(materials)
                    materials.append({"name": f"p{pid}"})
                    if order:
                        q["targets"] = targets(p, order)
                else:
                    if "material" in p:
                        q["material"] = p["material"]
                    q["extras"] = {"part": pid}
                    if mi in defaults:
                        with_sliders(mi, p, q)
                    if order:
                        q["targets"] = targets(p, order)
                if not q.get("targets", 1):
                    q.pop("targets")
                prims.append(q)
            if prims:
                mesh_map[mi] = len(meshes)
                nm = {"name": f"m{mi:03d}", "primitives": prims}
                if order and all("targets" in q for q in prims):
                    nm["extras"] = {"targetNames": [f"k{t:04d}" if for_blender else f"si_{t}" for t in order]}
                    if not for_blender:
                        nm["weights"] = [0.0] * len(order)
                        nm["extras"]["standinExpressions"] = {
                            k: [[order.index(t), w] for m,t,w in binds if m==mi] for k,binds in studio.items() if any(m==mi for m,t,w in binds)}
                        nm["extras"]["standinExpressionKinds"] = {k: self._studio_pose_kinds[k] for k in nm["extras"]["standinExpressions"]}
                else:
                    for q in prims:
                        q.pop("targets", None)
                meshes.append(nm)
        used_skins = {}
        for i, n in enumerate(nodes):
            if for_blender:
                n["name"] = bone_name(i)
            if "mesh" in n:
                if n["mesh"] in mesh_map:
                    n["mesh"] = mesh_map[n["mesh"]]
                    if "skin" in n:
                        n["skin"] = used_skins.setdefault(n["skin"], len(used_skins))
                else:
                    n.pop("mesh")
                    n.pop("skin", None)
            else:
                n.pop("skin", None)
        if not meshes:
            raise VrmError("Every part is hidden, so there is nothing to convert.")
        skins = []
        for old in used_skins:
            s = js["skins"][old]
            skins.append({"joints": list(s["joints"]), "inverseBindMatrices": acc(s["inverseBindMatrices"])} if "inverseBindMatrices" in s
                         else {"joints": list(s["joints"])})
        if for_blender and skins:
            # Every humanoid bone has to exist as a bone, even one that moves no vertex.
            have = set().union(*(set(s["joints"]) for s in skins))
            need = [n for n in dict.fromkeys(self.human.values()) if n not in have]
            main = max(skins, key=lambda s: len(set(s["joints"]) & set(self.human.values())))
            if need and "inverseBindMatrices" in main:
                a = accessors[main["inverseBindMatrices"]]
                v = views[a["bufferView"]]
                whole = np.concatenate([np.asarray(b) for b in blobs])
                o = v["byteOffset"] + a.get("byteOffset", 0)
                old = whole[o:o + 64 * a["count"]]
                new = np.concatenate([np.linalg.inv(self.worlds[n]).T.astype("<f4").ravel() for n in need]).view(np.uint8)
                views.append({"buffer": 0, "byteOffset": pos, "byteLength": len(old) + len(new)})
                put(np.concatenate([old, new]))
                accessors.append({"bufferView": len(views) - 1, "componentType": 5126, "count": a["count"] + len(need), "type": "MAT4"})
                main["inverseBindMatrices"] = len(accessors) - 1
                main["joints"] += need
        g = {"asset": {"version": "2.0", "generator": "StandIn"}, "scene": 0, "scenes": [{"nodes": js["scenes"][js.get("scene", 0)]["nodes"]}],
             "nodes": nodes, "meshes": meshes, "accessors": accessors, "materials": materials}
        if not for_blender and expression_preview:
            # Original node indices are retained. Helps the viewer avoid rotating a shared arm/hand for a wing.
            g["asset"]["extras"] = {"standinHumanoid": {k:i for k,i in self.human.items() if type(i) is int and 0 <= i < len(nodes)},
                                    "standinPreviewLegs": {side:list(self.legs(side)[0]) for side in ("left","right")}}
        if skins:
            g["skins"] = skins
        used = sorted({"KHR_texture_transform"}.union(*(m.get("extensions", {}) for m in materials))) if materials else []
        if used:
            g["extensionsUsed"] = used
        if not for_blender and js.get("images"):
            g["images"] = [{"bufferView": bview(im["bufferView"]), "mimeType": im.get("mimeType", "image/png")} if "bufferView" in im
                           else {"uri": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="} for im in js["images"]]
            g["textures"] = js.get("textures", [])
            g["samplers"] = js.get("samplers", [])
            if not g["samplers"]:
                g.pop("samplers")
        g["bufferViews"] = views
        g["buffers"] = [{"byteLength": pos}]
        head = json.dumps(g, separators=(",", ":")).encode()
        head += b" " * (-len(head) % 4)
        with open(out, "wb") as f:
            f.write(struct.pack("<4sII", b"glTF", 2, 28 + len(head) + pos))
            f.write(struct.pack("<I4s", len(head), b"JSON") + head)
            f.write(struct.pack("<I4s", pos, b"BIN\0"))
            for b in blobs:
                f.write(memoryview(np.ascontiguousarray(b)))

    # ---------------------------------------------------------------- what the app shows
    def summary(self):
        try:
            return self._summary()
        except (KeyError, IndexError, TypeError, ValueError, AttributeError, OverflowError) as e:
            raise VrmError("The VRM has malformed metadata, mesh or material properties. Re-export the avatar and try again.") from e

    def _summary(self):
        import fur_choice
        meta = (self.v1 or self.v0).get("meta", {}) or {}
        if self.v1:
            lic = dict(title=meta.get("name", ""), author=", ".join(meta.get("authors", [])), modify=meta.get("modification", "prohibited"),
                       redistribute=bool(meta.get("allowRedistribution", False)))
        else:
            ln = meta.get("licenseName", "")
            lic = dict(title=meta.get("title", ""), author=meta.get("author", ""), modify="prohibited" if "ND" in ln else "not stated",
                       redistribute=ln.startswith("CC"))
        legs = {s: self.legs(s) for s in ("left", "right")}
        self.add_auto_springs()
        chains, kinds = self.chain_list(), {}
        for c in chains:
            if c["kind"] is not None:
                kinds[KIND_NAMES[c["kind"]]] = kinds.get(KIND_NAMES[c["kind"]], 0) + 1
        height = float(max(self.pos(self.human["head"])[1] - min(self.pos(self.human[s + "Foot"])[1] for s in ("left", "right")), 0))
        mats = []
        for i in sorted({p["material"] for p in self.parts if p["material"] is not None}):
            m = self.material(i)
            mats.append(dict(index=i, name=m["name"] or f"Material {i}", color=m["base"] is not None, normal=m["normal"] is not None,
                             glow=max(m["glow_factor"]) > 0.01, glow_map=m["glow"] is not None, alpha=m["alpha"]))
        return dict(version=self.version, license=lic, tris=sum(p["tris"] for p in self.parts), height=height, bones=len(self.nodes),
                    parts=[{k: p[k] for k in ("id", "name", "material", "material_name", "tris", "skinned")} for p in self.parts], materials=mats,
                    found=dict(legs=legs["left"][1], leg_bones=[self.names[i] for i in legs["left"][0]], swing=kinds, eyes=len(self.eyes()),
                               blink=bool(self.blink), jaw="bone" if self.jaw() is not None else "shape" if self.aa else "none",
                               viseme_jaw=self._vowel_jaw_fallback and self.jaw() is None,
                               native_alias_blink=self._enhanced_blink, native_alias_face=self._enhanced_face, authored_crease_groups=source_has_creases(self),
                               viseme_spread_ee=any(self.target_names(m)[t].lower()=="viseme_ee" for m,t,w in self._studio_poses.get("VisSpread",[])), face=[m for m, _, _ in self.face], fingers=sum("Thumb" in k or any(f in k for f in ("Index", "Middle", "Ring", "Little")) for k in self.human),
                               wings="wrist" if self.hand_wings() else "back" if any(c["kind"] == 4 for c in self.springs) else "",
                               glow=any(m["glow"] for m in mats), normals=any(m["normal"] for m in mats)),
                    fur=fur_choice.summary(self, height), clear=self.clear_layers(), chains=chains, notes=sorted(set(self.notes)),
                    preflight=dict(warnings=sorted(set(self.notes)), info=dict(vertices=sum(self.js["accessors"][p["attributes"]["POSITION"]]["count"] for m in self.js.get("meshes", []) for p in m.get("primitives", []) if "POSITION" in p.get("attributes", {})), images=len(self.js.get("images", [])), binary_bytes=len(self.bin))), format=INFO_FORMAT)


if __name__ == "__main__":
    import sys
    import time
    for f in sys.argv[1:]:
        t = time.time()
        s = Vrm(f).summary()
        print(os.path.basename(f), f"{time.time() - t:.1f}s", json.dumps(s, indent=1, ensure_ascii=False))
