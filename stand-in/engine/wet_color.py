"""Prepare and verify an optional darkened color atlas for the soaked material."""
from functools import lru_cache
from hashlib import sha256
from pathlib import Path
import os
import subprocess
import tempfile

import weather_surface

COLOR = "_soaked.dds"
MANIFEST = "_soaked.bin"
EXTS = (COLOR, MANIFEST)
MAGIC = b"SCOL\x01"
SIZE = len(MAGIC) + 64
MAX_COLOR_BYTES = 100 * 1024 * 1024


@lru_cache(maxsize=64)
def _digest(signature):
    digest = sha256()
    with open(signature[0], "rb") as stream:
        for chunk in iter(lambda: stream.read(4 * 1024 * 1024), b""):
            digest.update(chunk)
    return digest.digest()


def _color_signature(path):
    return weather_surface._sig(path, MAX_COLOR_BYTES)


def ready_parts(stem):
    """Only approve a complete wet color set whose dry and soaked bytes match."""
    try:
        dry, wet = Path(str(stem) + ".dds"), Path(str(stem) + COLOR)
        manifest = Path(str(stem) + MANIFEST)
        weather_surface._sig(manifest, SIZE)
        expected = MAGIC + _digest(_color_signature(dry)) + _digest(_color_signature(wet))
        return EXTS if manifest.read_bytes() == expected else ()
    except (OSError, ValueError):
        return ()


def build(stem, log, map_=None):
    """map_: 128 x 128 bytes, how many percent of its brightness each place keeps (fur coats). Without it everywhere 86."""
    stem = Path(stem)
    dry = Path(str(stem) + ".dds")
    if not weather_surface.ready(stem) or not weather_surface._has_native_color(dry):
        return ()
    if map_ is None and ready_parts(stem):
        return ready_parts(stem)
    helper = Path(__file__).with_name("wet_color.exe")
    try:
        dry_signature = _color_signature(dry)
        with tempfile.TemporaryDirectory(prefix="standin-soaked-", dir=stem.parent) as temporary:
            folder = Path(temporary)
            wet = folder / "soaked.dds"
            extra = []
            if map_ is not None:
                (folder / "map").write_bytes(map_)
                extra = [str(folder / "map")]
            result = subprocess.run([str(helper), str(dry), str(wet), *extra], capture_output=True,
                                    text=True, check=True, timeout=90,
                                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            wet_signature = _color_signature(wet)
            if dry_signature != _color_signature(dry) or wet_signature[-1] != dry_signature[-1]:
                raise ValueError("color atlas changed during preparation or mip layout differs")
            stamp = folder / "soaked.bin"
            stamp.write_bytes(MAGIC + _digest(dry_signature) + _digest(wet_signature))
            final_color, final_stamp = (Path(str(stem) + suffix) for suffix in EXTS)
            for final, limit in ((final_color, MAX_COLOR_BYTES), (final_stamp, SIZE)):
                if os.path.lexists(final):
                    weather_surface._sig(final, limit)
            os.replace(wet, final_color)
            os.replace(stamp, final_stamp)
        log("Darker soaked color prepared from the dry atlas.")
        return EXTS
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        detail = (getattr(error, "stderr", None) or str(error)).strip()
        log(f"Optional soaked color unavailable: {detail[-200:]}")
        return ()
