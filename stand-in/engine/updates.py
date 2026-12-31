"""Is there a newer Stand-In or avatar mod? Asks GitHub's public list of releases, at most once a day unless somebody presses
the button. It only reads that list: nothing about the user, the avatars or the PC is sent. Installing is selfupdate.py's job.

A release's text says which mod is in it, in a line like: Avatar mod in this release: `<sha-256 of the dll>`"""
import json
import os
import re
import time
import urllib.request

REPO = "queefurban/Stand-in"
API = f"https://api.github.com/repos/{REPO}/releases?per_page=20"
PAGE = f"https://github.com/{REPO}/releases"
DAY = 24 * 3600


def number(v):
    """'v2.0.4' -> (2, 0, 4); None for anything else."""
    m = re.fullmatch(r"v?(\d{1,4})\.(\d{1,4})(?:\.(\d{1,4}))?", str(v or "").strip())
    return tuple(int(x or 0) for x in m.groups()) if m else None


def fetch(url=None, wait=8):
    q = urllib.request.Request(url or os.environ.get("STANDIN_UPDATES") or API, headers={"User-Agent": "Stand-In", "Accept": "application/vnd.github+json"})
    with urllib.request.urlopen(q, timeout=wait) as r:
        return json.loads(r.read(4 << 20).decode("utf8"))


def read(answer):
    """The releases people can download, newest first: [{version, url, test, mod, news}]."""
    out = []
    for r in answer if isinstance(answer, list) else []:
        if not isinstance(r, dict) or r.get("draft") or not number(r.get("tag_name")):
            continue
        if not any(str(a.get("name", "")).lower().endswith(".zip") for a in r.get("assets") or [] if isinstance(a, dict)):
            continue  # still being put together
        text, v = str(r.get("body") or ""), number(r["tag_name"])
        name = "Stand-In-" + ".".join(map(str, v)) + ".zip"
        z = next((a for a in r["assets"] if isinstance(a, dict) and a.get("name") == name), {})
        size, h = z.get("size"), re.fullmatch(r"sha256:([0-9a-f]{64})", str(z.get("digest") or "").lower())
        described=re.search(r"Stand-In ZIP SHA-256:\s*\x60?([0-9a-f]{64})\b",text,re.I)
        listed=h.group(1) if h else None
        declared=described.group(1).lower() if described else None
        verified_digest=None if listed and declared and listed!=declared else listed or declared
        m = re.search(r"avatar mod in this release:\W*([0-9a-f]{64})\b", text, re.I)
        n = re.search(r"\*\*New in [^*\n]*\*\*\s*\n((?:\s*[-*] [^\n]*\n?)+)", text)
        news = [re.sub(r"\[([^\]]*)\]\([^)]*\)|[*`]", lambda k: k.group(1) or "", x.strip()[2:]).strip()[:240] for x in n.group(1).strip().splitlines() if x.strip()][:6] if n else []
        out.append(dict(version=".".join(map(str, v)), url=f"{PAGE}/tag/{urllib.request.quote(str(r['tag_name']))}", test=bool(r.get("prerelease")), mod=m.group(1).lower() if m else None, news=news,
                        zip=str(z.get("browser_download_url") or "") or None, size=size if isinstance(size, int) else 0, sha=verified_digest))
    return sorted(out, key=lambda r: number(r["version"]), reverse=True)


def compare(releases, app, mod):
    """What to tell: mod is Mod.status() plus its sha. The mod counts as old only when that is certain, because people build their own."""
    if not releases:
        return dict(app=None, mod=None)
    top, now = releases[0], number(app)
    newer = top if now and number(top["version"]) > now else None
    sha, old = mod.get("sha"), None
    if top["mod"] and sha and sha != top["mod"]:
        known = next((r for r in releases if r["mod"] == sha), None)
        v = number(mod.get("version"))
        if known or (v and v < number(top["version"])) or mod.get("lacks"):
            old = top
    return dict(app=newer, mod=old, same_mod=bool(newer and sha and sha == top["mod"]))


class Updates:
    def __init__(self, config, save):
        self.config, self.save = config, save

    def on(self):
        return self.config.get("check_updates", True) is not False

    def look(self, app, mod, now=False):
        """now: somebody asked, so it asks GitHub again whatever the setting and the clock say."""
        c = self.config.get("updates")
        c = c if isinstance(c, dict) and isinstance(c.get("releases"), list) and isinstance(c.get("at"), (int, float)) else dict(at=0, releases=[])
        error = None
        if now or (self.on() and not 0 <= time.time() - c["at"] < DAY):
            try:
                c = dict(at=time.time(), releases=read(fetch()))
                self.config["updates"] = c
                self.save()
            except Exception:  # noqa: BLE001  no network, GitHub busy, an answer that makes no sense: never a reason to stop
                error = "GitHub couldn't be reached. Try again later, or look at the releases page yourself."
        r = compare(c["releases"], app, mod) if now or self.on() else dict(app=None, mod=None)
        return r | dict(on=self.on(), at=c["at"] or None, error=error, page=PAGE, skipped=self.config.get("skip_update"))
