"""Brings Stand-In and the avatar mod to a newer release when somebody presses Update.

Download the release's zip from the project's GitHub page, check it against the size and SHA-256 GitHub lists, unpack it next to the
library, try whether the new version starts, then swap the files one by one with a backup of each. If anything goes wrong, the
old files are put back. Only an unpacked release updates itself; a folder with the source is left alone."""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
import zipfile

from install import InstallError, sha
from updates import REPO

APP, MOD, START = "Stand-In", "Avatar mod", "2 Open Stand-In.cmd"
MOST = 200 << 20  # a release is about 5 MB
AGAIN = " Nothing was changed. Try again, or download it from the releases page yourself."


def root(app):
    """The folder of the unpacked release this program runs from, or None."""
    top = os.path.dirname(os.path.abspath(app))
    ok = os.path.basename(os.path.abspath(app)) == APP and os.path.isfile(os.path.join(top, START)) and os.path.isfile(os.path.join(top, MOD, "mod.json"))
    return top if ok and not os.path.exists(os.path.join(top, ".git")) else None


def trusted(url):
    """Only files of this project's releases. For tests the list can come from this PC, and then the file too."""
    u, test = urllib.parse.urlsplit(url or ""), urllib.parse.urlsplit(os.environ.get("STANDIN_UPDATES") or "")
    if test.hostname == "127.0.0.1":
        return u.netloc == test.netloc
    return u.scheme == "https" and u.netloc == "github.com" and u.path.startswith(f"/{REPO}/releases/download/") and ".." not in u.path


def possible(r):
    return bool(r and re.fullmatch(r"[0-9a-f]{64}", r.get("sha") or "") and 0 < (r.get("size") or 0) <= MOST and trusted(r.get("zip")))


def download(r, path, tell):
    if not possible(r):
        raise InstallError("This release can't be checked, so it can't install by itself. Download it from the releases page.")
    try:
        with urllib.request.urlopen(urllib.request.Request(r["zip"], headers={"User-Agent": "Stand-In"}), timeout=20) as a, open(path, "wb") as f:
            if urllib.parse.urlsplit(a.geturl()).scheme != "https" and not os.environ.get("STANDIN_UPDATES"):
                raise InstallError("The download didn't come over a safe connection." + AGAIN)
            h, n = hashlib.sha256(), 0
            while b := a.read(1 << 16):
                n += len(b)
                if n > r["size"]:
                    break
                h.update(b)
                f.write(b)
                tell(5 + 60 * n / r["size"], f"Downloading {r['version']}")
    except OSError:
        raise InstallError("The download broke off." + AGAIN)
    if n != r["size"] or h.hexdigest() != r["sha"]:
        raise InstallError("The download didn't arrive whole." + AGAIN)


def unpack(path, r, to):
    """The unpacked release's folder, after checking that it is one."""
    top = f"Stand-In-{r['version']}"
    try:
        with zipfile.ZipFile(path) as z:
            total = 0
            for i in z.infolist():
                n = i.filename
                part = n.rstrip("/").split("/")
                total += i.file_size
                if part[0] != top or "\\" in n or ":" in n or any(p in ("", ".", "..") or p != p.rstrip(". ") for p in part) or total > 4 * MOST:
                    raise InstallError("The download holds something that doesn't belong there." + AGAIN)
            z.extractall(to)  # checks every file's checksum
        d = os.path.join(to, top)
        with open(os.path.join(d, APP, "VERSION"), encoding="utf8") as f:
            version = f.read().strip()
        good = version == r["version"] and all(os.path.isfile(os.path.join(d, *p)) for p in ((START,), (APP, "server.py"), (APP, "launch.ps1"), (APP, "ui", "index.html")))
        with open(os.path.join(d, MOD, "mod.json"), encoding="utf8") as f:
            m = json.load(f)["files"]["viper_model_replacement.dll"].lower()
        good = good and sha(os.path.join(d, MOD, "viper_model_replacement.dll")) == m and r.get("mod") in (None, m)
    except (OSError, ValueError, KeyError, AttributeError, TypeError, zipfile.BadZipFile, NotImplementedError, RuntimeError):
        good = False
    if not good:
        raise InstallError("The download isn't a complete release." + AGAIN)
    return d


def try_out(d, version):
    """Does the new version start on this PC's Blender Python? It only loads itself and says its number."""
    with tempfile.TemporaryDirectory() as t:
        env = {k: v for k, v in os.environ.items() if not k.startswith("STANDIN_")} | dict(STANDIN_LIBRARY=t)
        try:
            a = subprocess.run([sys.executable, "-I", "-B", os.path.join(d, APP, "server.py"), "--check"], capture_output=True, text=True, errors="replace", env=env, cwd=t, timeout=60,
                               stdin=subprocess.DEVNULL, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            ok = a.returncode == 0 and a.stdout.split()[-1:] == [version]
        except (OSError, subprocess.SubprocessError):
            ok = False
    if not ok:
        raise InstallError("The new version doesn't start on this PC." + AGAIN)


def files(d):
    out = []
    for p, ds, fs in os.walk(d):
        ds[:] = [x for x in ds if x != "__pycache__"]
        out += [os.path.relpath(os.path.join(p, f), d) for f in fs]
    last = os.path.join(APP, "VERSION")
    return sorted(out, key=lambda n: (n == last, n))  # the number changes last


def put(src, dst):
    """Copies a file so that it is there whole or not at all."""
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    tmp = dst + ".standin-new"
    try:
        shutil.copyfile(src, tmp)
        for t in range(6):  # an antivirus can hold a new file for a moment
            try:
                return os.replace(tmp, dst)
            except PermissionError:
                if t == 5:
                    raise
                time.sleep(0.3)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)


class Swap:
    """The files of a release changed for newer ones, with the way back."""

    def __init__(self, new, top, keep):
        self.new, self.top, self.keep, self.names = new, top, keep, files(new)
        self.note = os.path.join(keep, "swap.json")

    def go(self):
        if os.path.isdir(self.keep):
            shutil.rmtree(self.keep)
        os.makedirs(self.keep)
        try:
            had = [n for n in self.names if os.path.isfile(os.path.join(self.top, n))]
            for n in had:
                put(os.path.join(self.top, n), os.path.join(self.keep, "files", n))
            with open(self.note, "w", encoding="utf8") as f:
                json.dump(dict(top=self.top, had=had, names=self.names), f)
        except OSError as e:
            raise InstallError(f"The old version couldn't be backed up ({e.strerror or e})." + AGAIN)
        try:
            for n in self.names:
                put(os.path.join(self.new, n), os.path.join(self.top, n))
                if sha(os.path.join(self.top, n)) != sha(os.path.join(self.new, n)):
                    raise OSError("a file didn't copy correctly")
        except OSError as e:
            self.back()
            raise InstallError(f"Windows didn't let the program's files be changed ({e.strerror or e}). The old version was put back.")
        shutil.rmtree(os.path.join(self.top, APP, "engine", "__pycache__"), ignore_errors=True)

    def back(self):
        with open(self.note, encoding="utf8") as f:
            d = json.load(f)
        wrong = []
        for n in d["names"]:
            try:
                p = os.path.join(d["top"], n)
                if n in d["had"]:
                    put(os.path.join(self.keep, "files", n), p)
                elif os.path.isfile(p):
                    os.remove(p)
            except OSError:
                wrong.append(n)
        shutil.rmtree(os.path.join(self.top, APP, "engine", "__pycache__"), ignore_errors=True)
        if wrong:
            raise InstallError(f"The old version couldn't be put back completely. Download Stand-In again, your avatars are safe. Its old files are in {self.keep}.")


def prepare(r, work, tell):
    """Everything that can go wrong before a file is touched. Returns the unpacked new release."""
    if os.path.isdir(work):
        shutil.rmtree(work)
    os.makedirs(work)
    if shutil.disk_usage(work).free < 300 << 20:
        raise InstallError("Less than 300 MB free on this drive. Make some room first.")
    z = os.path.join(work, "release.zip")
    tell(3, f"Downloading {r['version']}")
    download(r, z, tell)
    tell(70, "Checking it")
    d = unpack(z, r, os.path.join(work, "new"))
    try_out(d, r["version"])
    return d
