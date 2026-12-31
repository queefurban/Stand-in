"""Gives a finished coat file a longer list of bones (86 -> N). Points, weights and triangles stay; only the bone numbers move with the list.
The list's length stands in three places of the file; all three are set (one left behind stretched the first coat on 12-30)."""
import sys, struct, subprocess, hashlib, numpy as np
from pathlib import Path
from geoms import geoms, zdr, sd
EXE = Path(__file__).resolve().parent / "bin/NativeGeometryRepack.exe"


def hash64(buf):
    mask=(1<<64)-1;rot=lambda x,n:((x<<n)|(x>>(64-n)))&mask
    c1=0x87c37b91114253d5;c2=0x4cf5ad432745937f
    mix1=lambda k:rot(k*c1&mask,31)*c2&mask
    mix2=lambda k:rot(k*c2&mask,33)*c1&mask
    a=b=0;data=buf.lower();n=len(data)
    for i in range(0,n-n%16,16):
        x,y=struct.unpack_from('<QQ',data,i);a^=mix1(x);a=(rot(a,27)+b)&mask;a=(a*5+0x52dce729)&mask
        b^=mix2(y);b=(rot(b,31)+a)&mask;b=(b*5+0x38495ab5)&mask
    t=data[n-n%16:]
    if len(t)>8:b^=mix2(int.from_bytes(t[8:],'little'))
    if t:a^=mix1(int.from_bytes(t[:8],'little'))
    a^=n;b^=n;a=(a+b)&mask;b=(a+b)&mask
    # NOTE previous line b addition must use old b + new a. (a+b symmetric)
    def fm(x):
        x^=x>>33;x=x*0xff51afd7ed558ccd&mask;x^=x>>33;x=x*0xc4ceb9fe1a85ec53&mask;x^=x>>33;return x
    return (fm(a)+fm(b))&mask
def models(d):return [m for ms in d.lods for m in ms or []]


def widen(path, extra):
    """extra: hashes to add. Returns (bytes, offset of the name's hash)."""
    G, r, b = geoms(str(path)); draw = zdr.Drawable(r, sd.read_pg_dictionary(r)[0][1]); old = np.array(G[0]["pal"], np.uint32)
    assert all(g["pal"] == G[0]["pal"] for g in G) and not set(map(int, old)) & set(extra) and len(set(extra)) == len(extra)
    new = np.array(sorted(list(map(int, old)) + list(extra)), np.uint32); n = len(new); assert n <= 114; go = np.searchsorted(new, old).astype("u1")
    s, gfx = r.sys, r.gfx; s.extend(bytes(-len(s) % 16)); at = len(s); s.extend(new.astype("<u4").tobytes()); s.extend(bytes(-len(s) % 16)); assert len(s) < 65536
    for m in models(draw):
        assert struct.unpack_from("<H", s, m.at + 0x14)[0] == s[m.at + 0x30] == len(old)
        struct.pack_into("<Q", s, m.at + 0x28, zdr.SYS + at); s[m.at + 0x30] = n; struct.pack_into("<H", s, m.at + 0x14, n)
        for g in m.geometries: struct.pack_into("<H", s, g.at + 0x2c, n)
    for q in G:
        g = q["g"]
        for part, sec in enumerate((8, 9)[:q["J"].shape[1] // 4]):
            a = q["vb"] + q["sec"][sec][0]; gfx[a:a + 4 * q["nv"]] = go[q["J"][:, 4 * part:4 * part + 4]].tobytes()
        v, i = bytes(gfx[g.vb.data:g.vb.data + g.vb.count * g.vb.stride]), bytes(gfx[g.ib.data:g.ib.data + g.ib.count * g.ib.stride]); struct.pack_into("<Q", s, g.at + 0x30, hash64(v + i))
    p = subprocess.run([str(EXE)], input=struct.pack("<II", len(s), len(G)) + bytes(s + gfx), capture_output=True, timeout=180, creationflags=0x08000000); assert p.returncode == 0, p.stderr
    virt = struct.unpack_from("<I", p.stdout)[0]; V = zdr.Resource(p.stdout[4:], virt); h = struct.unpack_from("<4I", b)
    out = struct.pack("<4I", h[0], h[1], len(V.sys) | (h[2] & 15), len(V.gfx) | (h[3] & 15)) + bytes(V.sys + V.gfx); assert len(out) <= 64 << 20
    tmp = Path(str(path) + ".new"); tmp.write_bytes(out); G2, r2, _ = geoms(str(tmp)); assert len(G2) == len(G)
    for a, c in zip(G, G2):   # nothing but the numbers may have moved
        assert np.array_equal(a["pos"], c["pos"]) and np.array_equal(a["W"], c["W"]) and np.array_equal(np.array(c["pal"], np.uint32), new) and np.array_equal(old[a["J"]][a["W"] > 0], new[c["J"]][c["W"] > 0])
    name = sd.read_pg_dictionary(r2)[0][0]; at = int(r2.sp(0x20)) + 16; assert struct.unpack_from("<I", out, at)[0] == name; tmp.replace(path); return out, at
