"""Would the game's mod take what the converter makes? No Blender needed, only numpy.
py -I test_accept.py [finished model.glb ...]    models named here have to be accepted"""
import os
import random
import sys
import types

sys.dont_write_bytecode = True
sys.modules["bpy"] = types.ModuleType("bpy")
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "engine"))
import atlas  # noqa: E402
import numpy as np  # noqa: E402
import rig  # noqa: E402

fails = 0


def ok(what, cond, more=""):
    global fails
    fails += not cond
    print(("ok    " if cond else "WRONG ") + what + (f"  {more}" if more else ""), flush=True)


# the texture sheet: the mod takes one corner of it for eyes and refuses an avatar whose head lies there
random.seed(3)
good, used = True, 0
for _ in range(3000):
    S = random.choice((4096, 8192))
    G = [dict(size=min(S // 2, 2 ** random.randint(6, 12)), value=random.random(), head=random.random() < 0.6, hard=random.random() < 0.3, share=random.random() ** 3)
         for _ in range(random.choice((1, 2, 3, 4, 5, 8, 14, 30)))]
    atlas.layout(G, random.random() < 0.5, S)
    m = np.zeros((S // 64, S // 64), int)
    for g in G:
        (x, y), s = g["at"], g["size"]
        good &= x + s <= S and y + s <= S and x % s == 0 and y % s == 0
        m[y // 64:(y + s) // 64, x // 64:(x + s) // 64] += 1
        corner = x + s > 0.75 * S and y + s > 0.5 * S and y < 0.75 * S
        good &= not (g["head"] and corner)
        used += corner and not g["head"]
    good &= m.max() == 1
ok("3000 made-up sheets: nothing overlaps, nothing of the head in the eye corner", good, f"others used it {used} times")

# the blocks: a closed skin shares its points, loose triangles don't
n = 150
g = np.stack(np.meshgrid(np.arange(n), np.arange(n), indexing="ij"), -1).reshape(-1, 2)
P = np.concatenate([g / n, np.zeros((n * n, 1))], 1)
i = np.arange(n * n).reshape(n, n)
q = [i[:-1, :-1], i[1:, :-1], i[:-1, 1:], i[1:, 1:]]
T = np.concatenate([np.stack([q[0], q[1], q[2]], -1).reshape(-1, 3), np.stack([q[1], q[3], q[2]], -1).reshape(-1, 3)])
a = rig.blocks(P, T)
b = rig.blocks(P[T].reshape(-1, 3), np.arange(3 * len(T)).reshape(-1, 3))
ok("a closed skin fills few blocks", len(T) / 128 <= a[0] < len(T) / 100 and a[1] < len(T), f"{len(T)} triangles, {a}")
ok("loose triangles count three points each", b[1] == 3 * len(T) and b[0] >= 3 * len(T) / 128, str(b))
ok("no triangles, no blocks", rig.blocks(P, T[:0]) == (0, 0))

for f in sys.argv[1:]:
    ok("accepted: " + os.path.basename(os.path.dirname(f)), rig.refused(f) == [], "; ".join(rig.refused(f)))
print("ALL PASSED" if not fails else f"{fails} FAILED")
sys.exit(bool(fails))
