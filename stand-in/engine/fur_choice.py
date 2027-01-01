"""Detailed fur: the settings, and which parts of an avatar are furry. No Blender needed: the window asks this too.

A part is judged by the name of its material, then by the name of its mesh. When neither says anything, the part that covers
most of the skeleton is taken for the body. Everything here is a first guess the person can change with one click; what is
inside a furry part (eyes, nose, pads, claws, the inside of the mouth) is found on the finished model by fur.py.
"""
import math

import numpy as np

from vrm_prep import tokens

DEFAULT = dict(amount=0, mode="auto", parts={}, length=1.0, width=1.0, lift=1.0, messy=1.0, face=1.0, body=1.0, limbs=1.0, tail=1.0, ruff=1.0, shade=1.0, sway=1.0, soft=1.0)
RANGES = dict(amount=(0, 100), length=(0.4, 2.0), width=(0.5, 2.0), lift=(0.0, 2.0), messy=(0.0, 2.0), face=(0.0, 2.0), body=(0.0, 2.0), limbs=(0.0, 2.0), tail=(0.0, 2.0), ruff=(0.0, 2.0), shade=(0.0, 2.0), sway=(0.0, 1.5), soft=(0.5, 2.0))   # ruff: extra length at the neck, shade: how much darker the roots are, sway: how strongly the fur moves, soft: how slowly it swings

# word -> what it is. The first of the material's words that is in one of these decides, "no" before "yes".
NO = {
    "eyes": "eye eyes iris pupil pupils sclera cornea lens lenses eyelens eyewhite gloss eyelash eyelashes lash lashes eyeliner hitomi emiteyes fheyes",
    "mouth": "mouth teeth tooth tongue gum gums fang fangs jaw oral throat dent dents",
    "nose": "nose nostril nostrils",
    "claws": "claw claws nail nails talon talons hoof hooves hoofs",
    "horns": "horn horns antler antlers antenna antennae antennas beak spike spikes spine spines crystal gem gems",
    "pads": "pad pads bean beans paw_pad pawpads toebeans",
    "clothes": "cloth clothes clothing cloths shirt tshirt hoodie hood sweater jumper jacket coat vest robe robes dress skirt pants pant trousers jeans shorts short undies underwear "
               "panties boxers bra bikini jock jockstrap thong sock socks stocking stockings warmer warmers legwarmer legwarmers armwarmer armwarmers sleeve sleeves glove gloves shoe shoes boot boots sneaker sneakers "
               "scarf cape cloak fabric leather latex suit uniform apron bandana hat cap beanie helmet mask bag backpack pocket pockets tie bow ribbon lace armor armour outfit",
    "gear": "harness strap straps belt buckle buckles buckels clip clips collar cuff cuffs ring rings chain chains metal steel gold silver piercing piercings earring earrings glasses goggles visor "
            "watch bracelet necklace pendant tag bell screen screens display prop props headset headphones phone weapon gun sword mechanical robot cyber wire wires cable led light lights credit credits logo text",
    "private": "nsfw dick penis cock balls ball vag vagina pussy anus genital genitals sheath knot nipple nipples lewd fleshy",
    "clear": "transparent transparency opacity clear glass specular particle particles shadow",
    "hair": "hair haircut hairstyle bangs ponytail strand strands braid dread dreads eyebrow eyebrows brow brows whisker whiskers customhair volos",
    "wings": "wing wings membrane batfeathers feather feathers feathersmatt fin fins",
}
YES = {
    "fur": "body fur furry skin head face torso chest belly tail ear ears neck leg legs arm arms hand hands paw paws foot feet softfur main basecolor bodysg bodymatt fhbody naked base",
    "tufts": "fluff fluffs fluffy floof flooff floofs floofy mane tuft tufts cheekfluff ruff fhfluffbits headfluffandtufts",
}
WORD = {w: k for t in (YES, NO) for k, v in t.items() for w in v.split()}  # NO last: it wins
SAY = dict(eyes="eyes", mouth="mouth or teeth", nose="nose", claws="claws or hooves", horns="horns", pads="paw pads", clothes="clothes", gear="accessory", private="left out",
           clear="see-through", hair="hair already", wings="wing or feathers", fur="fur", tufts="fluff", body="most of the body", unsure="not sure", loose="no bones", seethrough="see-through picture")


class FurError(ValueError):
    pass


def words(name):
    t = tokens(name)
    low = "".join(c for c in (name or "").lower() if c.isalpha())
    return t + [low, "".join(x for x in t if x.isalpha())]


def judge(name):
    """What a name says: a key of NO or YES, or None."""
    hit = [WORD[w] for w in words(name) if w in WORD]
    return next((k for k in hit if k in NO), None) or next(iter(hit), None)


def guess(parts, area=None, tails=()):
    """{part: (furry, what it is)}. parts: dicts with id, name, material_name, skinned, tris. area: how much of an avatar's
    surface each covers, times how many body bones it follows; the biggest unnamed one can still be the body. tails: parts that hang on
    the bones of a tail (on_tail): without a name that says otherwise they are the tail."""
    out = {}
    for p in parts:
        m, n = judge(p.get("material_name")), judge(p.get("name"))
        if not p.get("skinned", True):
            k = "loose"
        elif n in NO and n not in ("wings", "claws"):  # "Undies" with the body's material; "Hand Claws" with the body's material is the hand
            k = n
        elif m == "hair" and any(WORD.get(w) == "tufts" for w in words(p.get("name"))):  # "Side_NeckFluff" in the hair's material
            k = "tufts"
        elif m:
            k = m
        else:
            k = n if n in NO or n == "tufts" else "fur" if p["id"] in tails else None
        out[p["id"]] = k
    furry = [i for i, k in out.items() if k in YES]
    weight = lambda p: (area or {}).get(p["id"], p["tris"])
    if not any(out[p["id"]] == "fur" and p["id"] not in tails for p in parts):
        open_ = [p for p in parts if out[p["id"]] is None and p.get("skinned", True)]
        if open_:
            best = max(open_, key=weight)
            if weight(best) >= 0.25 * max(weight(p) for p in parts):
                out[best["id"]] = "body"
    return {i: (k in YES or k == "body", k or "unsure") for i, k in out.items()}


def manes(parts):
    """Parts whose name says mane, fluff or hair, also when another word decided what they are ("FluffMembrane")."""
    return [p["id"] for p in parts if any(WORD.get(w) in ("tufts", "hair") for n in (p.get("material_name"), p.get("name")) for w in words(n))]


def validated(raw, info=None):
    """The person's settings, checked. Unknown things from an older version are dropped, wrong values refused."""
    if not isinstance(raw, dict):
        raise FurError("Fur settings have the wrong form.")
    v = dict(DEFAULT)
    for k, (lo, hi) in RANGES.items():
        x = raw.get(k, v[k])
        if isinstance(x, bool) or not isinstance(x, (int, float)) or not math.isfinite(x) or not lo <= x <= hi:
            raise FurError(f"Fur: {k} has to be between {lo} and {hi}.")
        v[k] = round(float(x), 3) if k != "amount" else int(round(x))
    if raw.get("mode", "auto") not in ("auto", "pick"):
        raise FurError("Fur: choose Automatic or Pick parts.")
    v["mode"] = raw.get("mode", "auto")
    v["coat"] = bool(raw.get("coat", False))   # real hairs from the coat module instead of hairs in the model
    parts = raw.get("parts", {})
    if not isinstance(parts, dict) or len(parts) > 400:
        raise FurError("Fur: the choice of parts has the wrong form.")
    known = {p["id"] for p in info["parts"]} if info else None
    v["parts"] = {}
    for i, x in parts.items():
        if known is not None and i not in known:
            continue
        if isinstance(x, bool) or not isinstance(x, (int, float)) or not math.isfinite(x) or not 0 <= x <= 2:
            raise FurError("Fur: how thick it is on a part has to be between 0 and 2.")
        v["parts"][i] = round(float(x), 2)
    return v


def chosen(fur, parts, area=None, tails=()):
    """{part: how thick, 1 = normal}, only parts that get fur. In "pick" mode only what was picked, whatever it is."""
    if fur["mode"] == "pick":
        return {p["id"]: fur["parts"][p["id"]] for p in parts if fur["parts"].get(p["id"], 0) > 0}
    g = guess(parts, area, tails)
    return {i: fur["parts"].get(i, 1.0) for i, (on, _) in g.items() if fur["parts"].get(i, 1.0 if on else 0.0) > 0}


def from_old(raw):
    """Settings of the first test's "Geometry fur" as today's."""
    if not isinstance(raw, dict) or "enabled" not in raw:
        return raw
    parts = [i for i in raw.get("parts") or [] if isinstance(i, str)]
    return dict(DEFAULT, parts={}) if not raw["enabled"] else dict(DEFAULT, amount=60, mode="pick" if parts else "auto", parts={i: 1.0 for i in parts})


def summary(v, height):
    """For the window: {part: [furry, what it is, its surface in cm2 on a character of game size]}."""
    m = measure(v)
    size = (1.75 / height) ** 2 * 1e4 if height > 0.01 else 1e4
    g = guess(v.parts, {i: a * n for i, (a, n) in m.items()}, on_tail(v))
    return {i: [on, k, int(m[i][0] * size)] for i, (on, k) in g.items()}


def on_tail(v):
    """The parts that follow the bones of a tail with more than 7 tenths of their weight."""
    parent = {c: i for i, n in enumerate(v.js["nodes"]) for c in n.get("children", [])}
    tail = np.zeros(len(v.js["nodes"]), bool)
    for i in range(len(tail)):
        j, seen = i, 0
        while j is not None and seen < len(tail) and not tail[i]:
            tail[i] = any(t in ("tail", "tails", "shippo", "sippo") for t in tokens(v.names[j]))
            j, seen = parent.get(j), seen + 1
    return {i for i, w in v.part_weight.items() if w[tail].sum() > 0.7 * max(w.sum(), 1e-9)}


def spread(v):
    """For guess(): how much of the body each part of a Vrm covers. Surface times the number of body bones it follows."""
    return {i: a * n for i, (a, n) in measure(v).items()}


def measure(v):
    out = {}
    body = {i for k, i in v.human.items() if not any(f in k for f in ("Thumb", "Index", "Middle", "Ring", "Little", "Eye", "jaw", "Jaw"))}
    for p in v.parts:
        try:
            prim = v.js["meshes"][p["mesh"]]["primitives"][p["prim"]]
            pos = v.accessor(prim["attributes"]["POSITION"]).astype(float)
            idx = v.accessor(prim["indices"]).ravel().astype(int) if "indices" in prim else np.arange(len(pos))
            t = pos[idx[:len(idx) // 3 * 3].reshape(-1, 3)]
            s = float(np.linalg.norm(np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0]), axis=1).sum() / 2)
            w = v.part_weight[p["id"]]
            n = sum(1 for i in body if w[i] > 0.002 * max(w.sum(), 1e-9))
            out[p["id"]] = (s, n)
        except (KeyError, IndexError, TypeError, ValueError):
            out[p["id"]] = (0.0, 0)
    return out
