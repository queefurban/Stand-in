"""Local, read-only diagnostics. All returned values are safe to share: no names or paths."""
import json
import math
import os
import re
import statistics

import install

MAX_LOG_BYTES = 16 * 1024 * 1024
VERSION_RE = re.compile(r"^[0-9]{1,5}(?:\.[0-9]{1,5}){1,3}(?:[-.](?:alpha|beta|rc|pre)(?:[.-]?[0-9]{1,5})?)?$")
EVENT = re.compile(r'\bSI_DIAG (?:target=(jason|lucia|other) )?status=(attempt|on|refused|fallback|missing|restored|waiting) reason=([a-z_]+) file=(.+)$')
STAMP = re.compile(r"^\[\s*(\d+(?:\.\d+)?)\]")
BARE_LOAD = re.compile(r"^\[\s*[\d.]+\]\s*'([^']+)' loaded\b", re.I)
QUOTED = re.compile(r"model-replacement: (?:no avatar |avatar )?'([^']+)'")
SPRINGS = re.compile(r"bytes from .*[/\\]([^/\\]+)_springs\.bin", re.I)
TICK = re.compile(r"long tick: ([\d.]+) ms.*?the log took ([\d.]+) ms; (\d+) memory queries took ([\d.]+) ms")
HEADER = re.compile(r"VIper ([\w.-]+) running viper-model-replacement ([\w.-]+).*?game timestamp (0x[\da-fA-F]{1,16})\b")
REASONS = {"native_install", "outfit_not_ready", "outfit_changed", "native_refused", "scene_retry", "restore", "streaming_drop"}


def safe_version(value):
    return value if isinstance(value, str) and VERSION_RE.fullmatch(value) else None


def base(value):
    return value.replace("\\", "/").rsplit("/", 1)[-1].lower()


def safe_avatar(name):
    return (isinstance(name, str) and 0 < len(name) <= 240 and
            re.fullmatch(r'[^/\\:|\x00-\x1f<>?*"]+\.(?:glb|vrm)', name, re.I) is not None and
            not re.match(r"^(?:CON|NUL|AUX|PRN|COM[1-9]|LPT[1-9])\.", name, re.I))


def parse_session(lines, assignments):
    """Return observations, NOT current game state. No guesses based on last spring file."""
    paths = {t: base(v) for t, v in assignments.items()
             if safe_avatar(v) and v.lower() != install.NONE and t in install.KEY}
    state = {t: dict(status="unseen", reason=None, at=None, last_success=None)
             for t in install.KEY}
    header = {}
    samples, queries, log_total, query_total = [], 0, 0., 0.
    unknown_refusals = 0
    structured, structured_files = set(), set()
    def match(f):
        return [t for t, p in paths.items() if base(f) == p]
    def set_event(t, status, reason, at):
        s = state[t]
        s.update(status=status, reason=reason, at=at)
        if status == "on":
            s["last_success"] = at

    for line in lines:
        low = line.lower()
        m = STAMP.match(line)
        at = float(m[1]) if m else None
        if at is not None and (not math.isfinite(at) or at > 1e9):
            at = None
        h = HEADER.search(line)
        if h:
            # A launcher may append sessions. Never carry an old success or timing sample forward.
            for t in state:
                state[t] = dict(status="unseen", reason=None, at=None, last_success=None)
            structured.clear()
            structured_files.clear()
            samples.clear()
            queries, unknown_refusals, log_total, query_total = 0, 0, 0., 0.
            header = dict(viper=safe_version(h[1]), runtime_mod=safe_version(h[2]), game_timestamp=h[3])
        tick = TICK.search(line)
        if tick:
            try:
                ms, lg, q, qm = float(tick[1]), float(tick[2]), int(tick[3]), float(tick[4])
                if all(math.isfinite(x) and x >= 0 for x in (ms, lg, qm)):
                    samples.append(ms)
                    log_total += lg
                    queries += q
                    query_total += qm
            except ValueError:
                pass
        event = EVENT.search(line)
        if event:
            who, status, reason, raw = event.groups()
            try:
                f = json.loads(raw)
            except (TypeError, ValueError):
                continue
            if not isinstance(f, str):
                continue
            ts = match(f)
            structured_files.add(base(f))
            # A target-less restoration is safe to attribute only for a unique file assignment.
            if who:
                ts = [who] if who in ts else []
            if len(ts) != 1:
                if not who and status == "restored":
                    for t in ts:
                        set_event(t, "unknown", None, at)
                continue
            t = ts[0]
            structured.add(t)
            set_event(t, status, reason if reason in REASONS else None, at)
            continue
        q = QUOTED.search(line) or BARE_LOAD.search(line)
        if q:
            ts = match(q[1])
            if len(ts) == 1 and (base(q[1]) not in structured_files or "no avatar" in low):
                t = ts[0]
                if "built into the character's own mesh" in low:
                    set_event(t, "on", "native_install", at)
                elif "overlay renderer" in low:
                    set_event(t, "fallback", None, at)
                elif "no avatar" in low:
                    set_event(t, "missing", None, at)
                elif ("loaded" in low or " is there" in low) and state[t]["status"] == "unseen":
                    set_event(t, "waiting", None, at)
        spring = SPRINGS.search(line)
        if spring:
            ts = match(spring[1] + ".glb") + match(spring[1] + ".vrm")
            if len(ts) == 1 and ts[0] not in structured and state[ts[0]]["status"] == "unseen":
                set_event(ts[0], "waiting", None, at)
        if "swap refused" in low and not event:
            # Legacy lines have no identity. Do not override either character's last observation.
            unknown_refusals += 1
    timing = dict(long_ticks=len(samples), thresholded=True, median_ms=round(statistics.median(samples), 1) if samples else None,
                  max_ms=round(max(samples), 1) if samples else None, sum_ms=round(sum(samples), 1),
                  memory_queries=queries, memory_ms=round(query_total, 1), logging_ms=round(log_total, 1))
    return dict(characters=state, timing=timing, versions=header, unattributed_refusals=unknown_refusals,
                explicit_events=bool(structured))


def read_session(path, assignments):
    try:
        before = os.stat(path)
        with open(path, "rb") as f:
            raw = f.read(MAX_LOG_BYTES + 1)
        after = os.stat(path)
    except OSError:
        return None
    truncated = len(raw) > MAX_LOG_BYTES or before.st_size > MAX_LOG_BYTES
    data = parse_session(raw[:MAX_LOG_BYTES].decode("utf8", "replace").splitlines(), assignments)
    data.update(truncated=truncated, incomplete=truncated or before.st_size != after.st_size
                or before.st_mtime_ns != after.st_mtime_ns, checked_until=after.st_mtime)
    return data


def check_files(i, t, s, entries):
    value, file = s["value"], s["file"]
    if value.lower() == "glb:" + install.NONE:
        return dict(assignment="original", required_missing=None, changed=None, missing_optional=None)
    # Only standalone files directly in the model directory, never project links or manual rules.
    if not value.lower().startswith(("glb:", "vrm:")) or not safe_avatar(file):
        return dict(assignment="manual", required_missing=None, changed=None, missing_optional=None)
    stem = os.path.splitext(file)[0]
    expected = {file, stem + ".tex"} if s["ours"] else {file}
    def in_models(n):
        path = os.path.join(i.models, n)
        # Also excludes junctions/symlinks pointing outside the selected models folder.
        if os.path.dirname(os.path.realpath(path)) != os.path.realpath(i.models) or os.path.islink(path):
            return None
        return path if os.path.isfile(path) else None
    r = dict(assignment="standin" if s["ours"] else "manual",
             required_missing=sum(in_models(n) is None for n in expected), changed=None, missing_optional=None)
    if s["ours"]:
        mine = i._mine(entries, t)
        record = mine[-1] if mine else {}
        hashes = record.get("files")
        allowed = {stem + suffix for suffix in install.PARTS}
        if (not isinstance(hashes, dict) or not expected.issubset(hashes) or record.get("value") != value or
                any(n not in allowed or not isinstance(h, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", h)
                    for n, h in hashes.items())):
            return r  # no complete trustworthy record; do not claim zero changed files
        changed, missing = 0, 0
        for n, want in hashes.items():
            path = in_models(n)
            if not path:
                missing += n not in expected
            else:
                try:
                    changed += install.sha(path) != want.lower()
                except OSError:
                    return r
        r.update(changed=changed, missing_optional=missing)
    return r


def snapshot(i, m, version, engine, library):
    out = dict(schema=1, app=safe_version(version), engine=engine, game_found=bool(i), mod=dict(found=bool(m.get("found")),
               version=safe_version(m.get("version")), compatible=None if not m.get("found") else not m.get("lacks", True),
               features=[k for k in m.get("can", []) if k in {"detail","waist","fingers","face","weight","cloth","twist","portrait","hips","chest","first","status212"}]),
               characters={t: dict(assignment="unknown", observation=dict(status="unknown")) for t in install.KEY},
               session=None)
    if not i:
        return out
    try:
        statuses, entries = i.status(), i._all()
        session = read_session(os.path.join(i.mods, install.MODLOG), {t: s["file"] for t, s in statuses.items()})
        stale = bool(session and session["checked_until"] < os.path.getmtime(i.toml))
        for t, s in statuses.items():
            r = check_files(i, t, s, entries)
            obs = session["characters"][t] if session else dict(status="no_log")
            if stale:
                obs = dict(status="stale", last_success=obs.get("last_success"))
            elif session and session["incomplete"]:
                obs = dict(obs, status="unknown", reason=None)
            # Build metadata only; never call the library getter, which can migrate old files.
            if s["ours"] and re.fullmatch(r"[a-z0-9_]+", s.get("avatar") or ""):
                try:
                    with open(os.path.join(library, s["avatar"], "build", t, "report.json"), encoding="utf8") as f:
                        build = json.load(f)
                    be = build.get("engine", 1)
                    if type(be) is int and 0 < be < 100000:
                        r["build_engine"] = be
                        r["build_current_engine"] = be == engine
                    if build.get("built") is not None and s.get("build") is not None:
                        r["build_record_matches"] = str(build["built"]) == str(s["build"])
                except (OSError, ValueError, AttributeError, TypeError):
                    pass
            r["observation"] = obs
            out["characters"][t] = r
        if session:
            out["session"] = {k: v for k, v in session.items() if k not in ("characters", "checked_until")}
            out["session"]["stale_config"] = stale
    except (OSError, ValueError, KeyError, TypeError, install.InstallError):
        out["configuration_error"] = True
    return out

