"""Bones of moving hair tips must line up with the body bones they go with: the game makes Lucia's thighs wider, and a tip bone that is turned
can't copy that, so the tips sink into the skin (bare fronts of the thighs)."""
import json, sys, unittest
from pathlib import Path
E = Path(__file__).resolve().parents[1] / "engine" / "coat"; sys.path.insert(0, str(E))
import person


class LineUp(unittest.TestCase):
    def test_every_body_bone_has_bones_for_its_tips(self):
        d = json.loads((E / "aligned.json").read_text())
        for who in ("jason", "lucia"):
            free = set(person.leaves(who))
            for name, b in person.PEOPLE[who]["skin"].items():
                with self.subTest(who=who, bone=name):
                    self.assertIn(str(b), d[who]); self.assertTrue(d[who][str(b)]); self.assertTrue(set(d[who][str(b)]) <= free)

    def test_both_thighs_can_have_one_each(self):
        d = json.loads((E / "aligned.json").read_text())
        for who in ("jason", "lucia"):
            s = person.PEOPLE[who]["skin"]; l, r = (d[who][str(s[k])][:2] for k in ("L_Thigh", "R_Thigh")); self.assertGreater(len(set(l) | set(r)), 1)

    def test_tie_uses_the_list(self): self.assertIn("aligned.json", (E / "tie.py").read_text(encoding="utf8"))


if __name__ == "__main__": unittest.main()
