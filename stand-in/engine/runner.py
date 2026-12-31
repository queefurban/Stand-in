"""Finds Blender and starts a conversion in the background, quietly and at low priority."""
import glob
import os
import subprocess
import sys
import winreg

HERE = os.path.dirname(os.path.abspath(__file__))


def _steam():
    out = []
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Valve\Steam") as k:
            root = winreg.QueryValueEx(k, "SteamPath")[0]
        libs = [root]
        try:
            for line in open(os.path.join(root, "steamapps", "libraryfolders.vdf"), encoding="utf8"):
                if '"path"' in line:
                    libs.append(line.split('"')[3].replace("\\\\", "\\"))
        except OSError:
            pass
        out = [os.path.join(x, "steamapps", "common", "Blender", "blender.exe") for x in libs]
    except OSError:
        pass
    return out


def find_blender(saved=None):
    pf = [os.environ.get(k) for k in ("ProgramFiles", "ProgramW6432", "ProgramFiles(x86)") if os.environ.get(k)]
    c = [saved] if saved else []
    for p in dict.fromkeys(pf):
        c += sorted(glob.glob(os.path.join(p, "Blender Foundation", "Blender *", "blender.exe")), reverse=True)
        c.append(os.path.join(p, "Steam", "steamapps", "common", "Blender", "blender.exe"))
    return next((os.path.normpath(x) for x in c + _steam() if x and os.path.isfile(x)), None)


def start_coat(job_file, game, cache):
    """The fur coat, after Blender is done. Runs on the Python this program runs on."""
    cmd = [sys.executable, "-I", "-B", os.path.join(HERE, "coat", "build.py"), os.path.dirname(job_file), game, cache]
    return subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, text=True, encoding="utf8", errors="replace",
                            env=dict(os.environ, PYTHONIOENCODING="utf8"), creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS | subprocess.CREATE_NO_WINDOW)


def start(blender, job_file):
    threads = str(max(2, (os.cpu_count() or 8) // 3))
    cmd = [blender, "-b", "--factory-startup", "-t", threads, "--python-exit-code", "1", "--python", os.path.join(HERE, "convert.py"), "--", job_file]
    return subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, text=True, encoding="utf8", errors="replace",
                            creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS | subprocess.CREATE_NO_WINDOW)
