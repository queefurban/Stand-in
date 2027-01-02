"""Fur in tufts (rhythm.py) and moving parts that stretch like the skin (the joint's place in the `extra` lines)."""
import re, sys, unittest
from pathlib import Path
import numpy as np
E = Path(__file__).resolve().parents[1] / "engine" / "coat"; sys.path.insert(0, str(E))
import person, rhythm


def tips(who, n=28):
    s = person.PEOPLE[who]["skin"]; roles = person.table(who)["roles"]; names = [r for r in roles if r in s]; pool = [b for b in dict.fromkeys(person.PEOPLE[who]["free"] + person.leaves(who)) if b in person.bones(who)]
    rows = [dict(bone=pool[k], anchor=roles.index(names[k % len(names)]), extra=0) for k in range(n)]
    return rows, "\n".join("tip %d %d 0" % (r["bone"], r["anchor"]) for r in rows)


class Rhythm(unittest.TestCase):
    def test_every_patch_gets_two_more_bones_nobody_else_uses(self):
        for who in ("jason", "lucia"):
            with self.subTest(who=who):
                rows, sif = tips(who); got, _, _ = rhythm.bones_for(rows, who, sif); flat = [b for v in got.values() for b in v]
                self.assertTrue(all(len(v) == 2 for v in got.values())); self.assertEqual(len(set(flat)), len(flat))
                self.assertFalse(set(flat) & ({r["bone"] for r in rows} | set(person.PEOPLE[who]["skin"].values())))

    def test_near_hairs_are_out_of_step(self):
        p = np.random.default_rng(1).uniform(0, .2, (4000, 3)); lay = np.array([0, 0, -1.]); a, b = rhythm.beat(p, lay), rhythm.beat(p + [.02, 0, 0], lay); d = np.abs((a - b + .5) % 1 - .5)
        self.assertTrue(((a >= 0) & (a < 1)).all()); self.assertGreater(d.mean(), .12); self.assertTrue(np.array_equal(a, rhythm.beat(p, lay)))

    def test_the_builder_uses_both(self):
        b, p = (E / "build.py").read_text(encoding="utf8"), (E / "pack.py").read_text(encoding="utf8"); self.assertLess(b.index('"pack.py"'), b.index('"rhythm.py"')); self.assertLess(b.index('"rhythm.py"'), b.index('"check.py"'))
        self.assertEqual(len(re.findall(r'"extra %d %d %d %s"', p)), 2)


if __name__ == "__main__": unittest.main()
