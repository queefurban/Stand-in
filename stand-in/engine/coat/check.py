"""Independent look at finished coats: bone counts in all three places, sizes, fingerprints against the manifest, both sides of the hair.
py check.py <work folder>"""
import sys, struct, json, hashlib, numpy as np
from pathlib import Path
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
from geoms import geoms, zdr, sd
bad = 0
for who in sys.argv[1:]:
    d = next((Path(who) / "tied").glob("additem-*"), None)
    if d is None: print(who, "NOT BUILT"); bad += 1; continue
    man = json.loads((d / "manifest.txt").read_text()); out = []
    for s in ("+hi", "", "+lo"):
        f = next(d.glob("*_m_full%s.zdd" % s)); G, Rz, b = geoms(str(f)); m = man[f.stem]; n = len(G[0]["pal"]); dr = zdr.Drawable(Rz, sd.read_pg_dictionary(Rz)[0][1])
        c = {struct.unpack_from("<H", Rz.sys, q.at + 0x14)[0] for ms in dr.lods for q in ms or []} | {Rz.sys[q.at + 0x30] for ms in dr.lods for q in ms or []} | {struct.unpack_from("<H", Rz.sys, g["g"].at + 0x2c)[0] for g in G}
        ok = c == {n} and hashlib.sha256(b).hexdigest() == m["sha256"] and len(b) == m["bytes"] <= 64 << 20 and all((g["W"].sum(1) == 255).all() and g["J"].max() < n for g in G) and len(set(G[0]["pal"])) == n
        out.append("%s %d hairs %.1f MB bones %s %s" % (s or "base", sum(g["nv"] for g in G) // 3, len(b) / 1e6, sorted(c), "ok" if ok else "WRONG")); bad += not ok
    print(" | ".join(out), "|", d.name)
sys.exit(bad > 0)
