"""py -I run_job.py <name> <vrm> <jason|lucia> <out folder> [json with more job fields]"""
import json, os, sys
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "engine"))
import runner
sys.stdout.reconfigure(encoding="utf8", errors="replace")
name, vrm, target, out = sys.argv[1:5]
os.makedirs(out, exist_ok=True)
job = dict(vrm=vrm, target=target, skeleton=os.path.join(ROOT, "engine", "skeletons", target + ".json"), out=out, name=name, options={})
if len(sys.argv) > 5:
    job.update(json.load(open(sys.argv[5], encoding="utf8")))
jf = os.path.join(out, "job.json")
json.dump(job, open(jf, "w", encoding="utf8"), indent=1)
p = runner.start(runner.find_blender(), jf)
for line in p.stdout:
    if line.startswith("[") or line.startswith("@@") or "rror" in line or "Traceback" in line:
        print(line.rstrip()[:420], flush=True)
print("exit", p.wait())
