"""Fur coat of a converted avatar, start to finish. Runs on Blender's own Python, without Blender.
py build.py <converted folder: coat_hairs.npz, job.json> <game folder> <cache for the game files>   -> <converted folder>/coat/{standin-fur-<jason|lucia>/, coat_e.tex}
Prints @@STEP <percent> <text> while it works, @@FAIL <text for the person> when it can't."""
import json, shutil, struct, subprocess, sys, tempfile, time
from pathlib import Path
H = Path(__file__).resolve().parent; sys.path.insert(0, str(H))
import game_files
LOW = 0x4000 | 0x08000000
say = lambda *x: print(*x, flush=True)


def main():
    out, game, cache = map(Path, sys.argv[1:4]); hairs, t0 = out / "coat_hairs.npz", time.time(); done = out / "coat"; log = open(out / "coat.txt", "w", encoding="utf8")
    who = json.loads((out / "job.json").read_text(encoding="utf8"))["target"]; name = "standin-fur-" + who
    if shutil.disk_usage(tempfile.gettempdir()).free < 4 << 30: raise game_files.GameFiles("Fur needs 4 GB of free room on the Windows drive while it is made.")
    say("@@STEP 86 Reading the game's body")   # the writer's own reference, the same for both: the real ties are written afterwards
    ref = game_files.get(game, "jason", cache, H / "bin/vicerpf.exe")
    with tempfile.TemporaryDirectory(prefix="si", ignore_cleanup_errors=True) as t:
        work = Path(t).resolve() / "c"; work.mkdir()
        for pct, text, *cmd in ((88, "Making the fur coat (about a minute)", "coat.py", work, hairs, ref, who), (95, "Tying every hair to the skin", "tie.py", work, hairs, who), (97, "Packing the fur", "pack.py", work, hairs, out / "job.json"), (98, "Giving tufts and strands a beat of their own", "rhythm.py", work / "ready" / name, who), (99, "Checking the fur", "check.py", work)):
            say("@@STEP", pct, text); r = subprocess.run([sys.executable, "-I", "-B", str(H / cmd[0]), *map(str, cmd[1:])], capture_output=True, creationflags=LOW); log.write("---- %s, %.0f s\n%s%s\n" % (cmd[0], time.time() - t0, r.stdout.decode(errors="replace"), r.stderr.decode(errors="replace"))); log.flush()
            if r.returncode: raise RuntimeError(cmd[0])
        shutil.rmtree(done, ignore_errors=True); done.mkdir(); shutil.copytree(work / "ready" / name, done / name)
        facts = json.loads((work / "coat.json").read_text())
        for f in work.glob("coat_*.tex"): shutil.copyfile(f, done / f.name)
    # wet: the coat's darker pictures are bound with the glow's own material, so an avatar without markings gets black ones
    black = struct.pack("<2I", 4, 4) + bytes((0, 0, 0, 255)) * 16
    for f in (done / "coat_e.tex", out / "model_e.tex"):
        if not f.exists() and not f.with_suffix(".dds").exists(): f.write_bytes(black)
    sys.path.insert(0, str(H.parent)); import numpy as np, wet_color
    with np.load(hairs) as z: wet_color.build(out / "model", lambda *x: log.write(" ".join(map(str, x)) + "\n"), z["wetmap"].tobytes())
    (done / "coat.json").write_text(json.dumps(dict(facts, seconds=round(time.time() - t0))))
    say("@@DONE")


if __name__ == "__main__":
    try: main()
    except game_files.GameFiles as e: say("@@FAIL", e); sys.exit(1)
    except Exception as e: say("@@FAIL The fur coat couldn't be made (%s). Details are in coat.txt." % e); sys.exit(1)
