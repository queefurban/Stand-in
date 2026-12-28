"""The app's server for tests: a made-up game folder, and the real game's programs don't count as running.
blender-python -I run_server.py <test library>   (its config.json must name a folder called fakegame)"""
import json
import os
import sys

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
os.environ["STANDIN_LIBRARY"] = sys.argv[1]
os.environ["STANDIN_PORT"] = "8977"
game = json.load(open(os.path.join(sys.argv[1], "config.json"), encoding="utf8"))["game"]
if os.path.basename(os.path.normpath(game)) != "fakegame":
    sys.exit("Only for a made-up game folder called fakegame.")
sys.path.insert(0, root)
sys.argv += ["--no-window", "--stay"]
import server  # noqa: E402

make = server.install.Installer.__init__


def only_fake(self, g, record, **_):
    if os.path.basename(os.path.normpath(g)) != "fakegame":
        raise SystemExit("not the made-up game")
    make(self, g, record, running=lambda: [])


server.install.Installer.__init__ = only_fake
server.main()
