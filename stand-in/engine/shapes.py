"""Body sliders (blendshapes) of a VRM: which there are, and how far each moves the skin. No Blender needed.

One slider stands for every mesh that has a shape of that name, so clothes, fluff and wings follow the body they sit on.
"""
import json
import math
import re

import numpy as np

MOST = 400  # changed sliders kept per avatar
# shapes that play while the character talks, blinks or shows a mood; they are listed last
FACE = re.compile(r"^(vrc[._]|fce_|fcl_|ft_|ftb_|ex_|vis_|v_|sync|mmd|mth_)|blink|wink|viseme|express|tongue|eyelid|eyeclosed|eyelook|eyewide|eyesquint|eyeball|pupil|brow|jaw|mouth|lips?[_.]|lip[A-Z]|smile|frown|sneer|snarl|cheekpuff|angry|joy|sorrow|surprise|corrective|^cor_|visual correct", re.I)


def choice(new):
    """{name: 0..1} in the right shape, whatever came in."""
    out = {}
    for k, v in (new or {}).items():
        if isinstance(k, str) and 0 < len(k) <= 200 and type(v) in (int, float) and math.isfinite(v) and len(out) < MOST:
            out[k] = round(min(1.0, max(0.0, float(v))), 4)
    return out


def places(v, name):
    """[(mesh, target)] with this name, the first of each mesh."""
    out = []
    for mi in v.mesh_nodes:
        names = v.target_names(mi)
        if name in names:
            t = names.index(name)
            if any(t < len(p.get("targets", [])) and "POSITION" in p["targets"][t] for p in v.js["meshes"][mi]["primitives"]):
                out.append((mi, t))
    return out


def reach(v, i):
    """The longest way a point goes along one axis. Files have to say so themselves; else it is looked up."""
    a = v.js["accessors"][i]
    lo, hi = a.get("min"), a.get("max")
    if isinstance(lo, list) and isinstance(hi, list) and len(lo) == len(hi) == 3:
        return max(abs(float(x)) for x in lo + hi)
    return float(np.abs(v.accessor(i)).max())


def listing(v):
    saved, out = v.saved_shapes(), {}
    for mi in v.mesh_nodes:
        seen, prims = set(), v.js["meshes"][mi]["primitives"]
        for t, name in enumerate(v.target_names(mi)):
            if name in seen or not name.strip() or len(name) > 200:
                continue
            seen.add(name)
            far = max((reach(v, p["targets"][t]["POSITION"]) for p in prims if t < len(p.get("targets", [])) and "POSITION" in p["targets"][t]), default=0.0)
            s = out.setdefault(name, dict(name=name, saved=0.0, far=0.0, face=bool(FACE.search(name))))
            s["far"] = max(s["far"], far)
            s["saved"] = max(s["saved"], round(saved.get(mi, {}).get(t, 0.0), 4))
    return [s for s in out.values() if s["far"] > 1e-5]


def delta(v, name):
    """For the 3D view: every point the slider moves. Header length, JSON, then for each part numbers, ways, turned normals."""
    saved, head, raw = v.saved_shapes(), [], []
    for mi, t in places(v, name):
        for pi, p in enumerate(v.js["meshes"][mi]["primitives"]):
            d = p["targets"][t] if t < len(p.get("targets", [])) else {}
            if "POSITION" not in d:
                continue
            go = np.asarray(v.accessor(d["POSITION"]), np.float32)
            turn = np.asarray(v.accessor(d["NORMAL"]), np.float32) if "NORMAL" in d and "NORMAL" in p["attributes"] else None
            at = np.flatnonzero((np.abs(go) > 1e-7).any(1) | ((np.abs(turn) > 1e-4).any(1) if turn is not None else False))
            head.append(dict(part=f"{mi}.{pi}", points=len(at), saved=saved.get(mi, {}).get(t, 0.0), normals=turn is not None))
            raw += [at.astype("<u4").tobytes(), np.ascontiguousarray(go[at]).astype("<f4").tobytes()]
            if turn is not None:
                raw.append(np.ascontiguousarray(turn[at]).astype("<f4").tobytes())
    h = json.dumps(head).encode()
    h += b" " * (-len(h) % 4)
    return len(h).to_bytes(4, "little") + h + b"".join(raw)
