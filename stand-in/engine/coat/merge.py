"""Plans, proofs and the finished package of a coat. merge(work folder, hairs per block, facts) -> token's folder.
The joining itself, with all its checks, is aggregate.py."""
import hashlib, json, shutil, struct, subprocess, sys, zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import numpy as np
from rhash import joaat, mm3_64
H = Path(__file__).resolve().parent
SHA = lambda b: hashlib.sha256(b).hexdigest()
PALETTE = "a6c191f8686950d452f0f0adc3252190b4114617de9b9ccf677a7c865a5b029a"
LEVELS = {"HIGH": ("+hi", [("high", 0)]), "BASE": ("", [("base_primary", 0), ("base_alternate", 1)]), "LOW": ("+lo", [("low", 0)])}   # which block set, and which distance of its own file


def merge(root, roots, f, who):
    """f: picture's sha, key, bytes and the token. who: whose coat it is (person.py); the parts themselves always come with Jason's names."""
    asm = root / "assembly"; asm.mkdir(); jobs = root / "compiler/private-multi-role-v23/jobs"; blocks = {}
    for level, n in roots.items():
        lod = next(l for _, ls in LEVELS.values() for k, l in ls if k == level); sfx = next(s for s, ls in LEVELS.values() if level in [k for k, _ in ls]); blocks[level] = []
        for i, want in enumerate(n):
            name = "%s-%02d" % (level, i + 1); kit = "max" + "".join(c for c in name if c.isalnum()); d = jobs / name / "native-approved-shared" / ("additem-" + kit); z = d / ("modmee_imp_%s_m_full%s.zdd" % (kit, sfx))
            rec = json.loads((jobs / name / "COMPILE.json").read_text()); assert rec["exit"] == 0 and rec["roots"] == want == len(np.load(root / "sources" / name / "expected.npz")["root"])
            blocks[level].append(dict(job=name, file=str(z.resolve()), manifest_sha256=SHA((d / "manifest.txt").read_bytes()), source_lod=lod, expected_roots=want, sha=SHA(z.read_bytes())))
    receipt = asm / "RECEIPT.json"; receipt.write_text(json.dumps(dict(groups=[dict(job=g["job"], selected_native_file=g["file"], selected_sha256=g["sha"], selected_geometry_index=g["source_lod"], root_count=g["expected_roots"]) for gs in blocks.values() for g in gs])))
    plans = {}
    for kind, (sfx, ls) in LEVELS.items():
        plans[kind] = asm / (kind + "-PLAN.json"); plans[kind].write_text(json.dumps(dict(output_suffix=sfx, levels=[dict(output_lod=i, groups=[{k: g[k] for k in ("file", "manifest_sha256", "source_lod", "expected_roots")} for g in blocks[name]]) for i, (name, _) in enumerate(ls)])))
    src = root / "sources/SOURCE-MANIFEST.json"; spec = asm / "SPEC.json"
    spec.write_text(json.dumps(dict(scope="manifest-driven verified native fragments (private offline only)", upstream_files=[dict(file=str(p.resolve()), sha256=SHA(p.read_bytes())) for p in (src, receipt)], native_receipt=str(receipt.resolve()), native_receipt_sha256=SHA(receipt.read_bytes()),
        shared_picture_key=f["key"], shared_picture_sha256=f["sha"], picture_bytes=f["bytes"], ordered_palette_sha256=PALETTE, palette_count=86, expected_roots_per_group={s: [roots[k] for k, _ in ls] for s, ls in LEVELS.values()}, plan_hashes={LEVELS[k][0]: SHA(p.read_bytes()) for k, p in plans.items()})))
    token, dest = f["token"], root / "package"; kit = dest / ("additem-" + token); kit.mkdir(parents=True)

    def one(kind):
        def run(*more):
            r = subprocess.run([sys.executable, "-I", "-B", str(H / "aggregate.py"), str(plans[kind]), str(spec), *map(str, more)], capture_output=True, timeout=600, creationflags=0x08000000)
            if r.returncode: raise RuntimeError(kind + ": " + (r.stderr + r.stdout).decode(errors="replace")[-1500:])
            return r.stdout
        proof = asm / (kind + "-PROOF.json"); proof.write_bytes(run()); return json.loads(run(proof, dest, token))
    with ThreadPoolExecutor(3) as ex: row = {r["file"][:-4]: r for r in ex.map(one, LEVELS)}
    first = Path(blocks["high"][0]["file"]).parent; plan = (first / "additem.txt").read_text().splitlines(); assert plan[0] == "item m" and "donor 4336a5cf" in plan and "sex 1" in plan
    m = next(x.split() for x in plan if x.startswith("map ")); assert len(m) == 4 and m[1] == "27273d60373160da" and mm3_64(m[2]) == int(m[3], 16)
    stem = "modmee_imp_%s_m" % token; name = stem + "_full"; man = {k: {x: v[x] for x in ("sha256", "bytes", "header", "joaat_at")} for k, v in row.items()}; assert set(man) == {name + s for s in ("+hi", "", "+lo")}
    for k, x in man.items():
        b = (kit / (k + ".zdd")).read_bytes(); assert SHA(b) == x["sha256"] and len(b) == x["bytes"] and b[:16].hex() == x["header"] and struct.unpack_from("<I", b, x["joaat_at"])[0] == joaat(name)
    (kit / "manifest.txt").write_text(json.dumps(man, indent=2) + "\n", encoding="utf-8")
    (kit / "additem.txt").write_text("\n".join(["item m", "label Stand-In fur", "kit %08x %s" % (joaat(stem), stem), "donor " + who["donor"], "sex %d" % who["sex"]] + ["file %s.zdd %d" % (name + s, man[name + s]["bytes"]) for s in ("+hi", "", "+lo")] + ["map %s %s %016x" % (who["map"], name, mm3_64(name)), "end"]) + "\n", encoding="utf-8")
    for x in ("picture.ttpf", "picture.txt"): shutil.copyfile(first / x, kit / x)
    pic, note = (kit / "picture.ttpf").read_bytes(), (kit / "picture.txt").read_text().splitlines(); fl = next(x.split() for x in note if x.startswith("file ")); keys = [int(x.split()[1], 16) for x in note if x.startswith("key ")]; own = int(next(x.split()[1] for x in note if x.startswith("own ")))
    assert SHA(pic) == f["sha"] and len(pic) == f["bytes"] == int(fl[2]) and int(fl[3], 16) == zlib.crc32(pic) and keys[own] == int(f["key"], 16) and len(list(kit.iterdir())) == 7
    return kit
