"""Dense coat, step 4: the folder the drawing module takes.
py pack.py <work folder> <hairs.npz> <the converter's job.json>   tied -> ready/standin-fur-<jason|lucia>/{additem-<fixed name>/, coat.sif}"""
import sys, json, re, shutil, struct, hashlib, ast, numpy as np
from pathlib import Path
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
from rhash import joaat, mm3_64
import person


def main():
    T = person.table(json.loads(Path(sys.argv[3]).read_text())["target"]); z = np.load(sys.argv[2]); root = Path(sys.argv[1]); src = next((root / "tied").glob("additem-*")); old, new = src.name[8:], T["token"]
    job = root / "ready" / T["job"]; shutil.rmtree(root / "ready", ignore_errors=True); out = job / ("additem-" + new); out.mkdir(parents=True)
    names = [n % new for n in ("modmee_imp_%s_m", "modmee_imp_%s_m_full")]; was = [n % old for n in ("modmee_imp_%s_m", "modmee_imp_%s_m_full")]
    key = flat = json.loads((root / "coat.json").read_text())["key"]; pic = src; own = lambda d, k: "key " + k in (d / "picture.txt").read_text(); assert own(src, flat)
    if (root / "picture/shaded.key").exists(): pic, key = root / "picture/shaded", (root / "picture/shaded.key").read_text()   # darker roots: the coat was built with the flat picture
    man = json.loads((src / "manifest.txt").read_text()); shas, mtext = {}, (src / "manifest.txt").read_text().replace(old, new)
    for s in ("+hi", "", "+lo"):
        b = bytearray((src / (was[1] + s + ".zdd")).read_bytes()); m = man[was[1] + s]; at = m["joaat_at"]; assert hashlib.sha256(b).hexdigest() == m["sha256"] and struct.unpack_from("<I", b, at)[0] == joaat(was[1]) and b.count(struct.pack("<I", joaat(was[1]))) == 1
        struct.pack_into("<I", b, at, joaat(names[1])); k = struct.pack("<Q", int(flat, 16)); assert b.count(k) == 1; struct.pack_into("<Q", b, b.find(k), int(key, 16)); (out / (names[1] + s + ".zdd")).write_bytes(b); shas[s] = (len(b), hashlib.sha256(b).hexdigest(), at); mtext = mtext.replace(m["sha256"], shas[s][1])
    add = (src / "additem.txt").read_text(); assert mm3_64(was[1]) == int(re.search(r"^map \S+ \S+ (\S+)", add, re.M)[1], 16)
    add = add.replace("%08x" % joaat(was[0]), "%08x" % joaat(names[0])).replace("%016x" % mm3_64(was[1]), "%016x" % mm3_64(names[1])).replace(old, new); add = re.sub(r"^label .*$", "label Stand-In fur", add, flags=re.M)
    (out / "additem.txt").write_text(add, newline=""); (out / "manifest.txt").write_text(mtext, newline="")
    for f in ("picture.ttpf", "picture.txt"): shutil.copyfile(pic / f, out / f)
    assert own(out, key)
    B = json.loads((root / "bones.json").read_text()); role = {n: k for k, n in enumerate(T["roles"])}; springs = z["spring"].shape[1]; nm = z["names"].tolist()
    F = z["finger"].astype(float); x = z["root"][:, 0].astype(float); hand = {s: np.average(x, weights=z["body"][:, nm.index(s + "_Hand")] + 1e-12) for s in "LR"}; assert hand["L"] * hand["R"] < 0
    lines = ["standin-coat 1", "# Stand-In fur coat: fingerprints and moving parts. Written by the converter.", "picture " + key]
    for f in ("additem.txt", "manifest.txt", "picture.ttpf", "picture.txt"): b = (out / f).read_bytes(); lines.append("file %s %d %s -1" % (f, len(b), hashlib.sha256(b).hexdigest()))
    for s in ("+hi", "", "+lo"): lines.append("file %s %d %s %d" % (names[1] + s + ".zdd", *shas[s]))
    # with its joint's place: the drawing module then gives skin and hairs the same size when the game stretches the body bone
    J, root_ = [ast.literal_eval(str(j)) for j in z["joints"]], z["root"].astype(float); at = lambda p: " ".join("%.5f" % v for v in p); assert len(J) == springs
    for e in B["swing"]: assert J[e["joint"]]["anchor"] == e["anchor"]; lines.append("extra %d %d %d %s" % (e["joint"], e["bone"], role[e["anchor"]], at(J[e["joint"]]["head"])))
    for e in B["fingers"]:   # the avatar mod counts the fingers on after the swinging joints
        mx = np.average(x, weights=F[:, e["joint"]] + 1e-12); side = min("LR", key=lambda s: abs(hand[s] - mx)); assert mx * hand[side] > 0, (e, mx)
        w = F[:, e["joint"]]; lines.append("extra %d %d %d %s" % (springs + e["joint"], e["bone"], role[side + "_Hand"], at(w @ root_ / w.sum())))
    parts = [e["bone"] for e in B["swing"] + B["fingers"]]; body = {}
    for n in T["roles"]:
        if n in B["skin"]: body.setdefault(B["skin"][n], role[n])
    for n, b in B["skin"].items(): body.setdefault(b, role[n])
    for e in B.get("shifts", []):   # breathing and face: go with a moving part (1) or a body bone (0)
        on = e["on"] in parts; lines.append("shift %d %d %d %s" % (e["bone"], parts.index(e["on"]) if on else body[e["on"]], on, " ".join("%.6g" % v for p in e["at"] for v in p)))
    for e in B.get("tips", []):   # hair tips that move
        on = e["on"] in parts; lines.append("tip %d %d %d %s" % (e["bone"], parts.index(e["on"]) if on else body[e["on"]], on, " ".join("%.6g" % v for v in [*e["mid"], *e["lay"], *e["wet"], e["fwd"], e["back"], e["side"], e["hz"]])))
    (job / "coat.sif").write_text("\n".join(lines + ["end", ""]), newline="\n"); print("moving parts %d (%d swinging, %d finger joints) picture %s breathing and face %d -> %s" % (len(B["swing"]) + len(B["fingers"]), len(B["swing"]), len(B["fingers"]), key, len(B.get("shifts", [])), job))


if __name__ == "__main__": main()
