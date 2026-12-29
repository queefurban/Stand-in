"""Optional Stand-In wetness maps. Never modifies an avatar's dry surface.
The actual game surface is R: translucency, G: roughness, B: occlusion.
Change only roughness endpoints; leave BC7 selectors, p-bits, alphabets and
all other channels bit-identical. Small raw fallback maps stay uncompressed.
No source asset names nor third-party libraries are required.
"""
from functools import lru_cache
from hashlib import sha256
from pathlib import Path
import stat
import struct
import tempfile
import os

LEVELS=(84,68,52)   # percent of authored dry roughness: damp, wet, soaked
MANIFEST="_weather.bin"
EXTS=(MANIFEST,)+tuple("_wet%d.%s"%(n,k) for k in ("dds","tex") for n in (1,2,3))
HDR=struct.Struct("<4sBBHII")
MAX_DDS=8*1024*1024
MAX_RAW=8+256*256*4
SIZE=HDR.size+4*32    # dry file SHA-256, then 3 wet variants
def _path(stem,suf):
    return Path(str(stem)+suf)
def _sig(p,limit):
    st=p.lstat()
    if not stat.S_ISREG(st.st_mode) or st.st_size>limit or getattr(st,"st_file_attributes",0)&0x400:
        raise ValueError("not a bounded regular surface file")
    return (str(p),st.st_dev,st.st_ino,st.st_mtime_ns,st.st_ctime_ns,st.st_size)
@lru_cache(maxsize=96)
def _finger(sig,kind):
    raw=Path(sig[0]).read_bytes()
    w,h=(_ddsinfo(raw)[:2] if kind==1 else _rawinfo(raw))
    return sha256(raw).digest(),w,h
def _has_native_color(p):
    try:
        sig=_sig(p,100*1024*1024)
        with p.open("rb") as f:b=f.read(128)
        if len(b)!=128 or b[:4]!=b"DDS " or b[84:88]!=b"BC7 ":return False
        u=lambda n:struct.unpack_from("<I",b,n)[0]
        W,H,n=u(16),u(12),u(28)
        if u(4)!=124 or u(76)!=32 or u(80)!=4 or not(u(8)&0x20000) or n!=max(W,H).bit_length() or not all(4<=x<=8192 and not (x&(x-1)) for x in (W,H)):return False
        end=128+16*sum(((max(1,W>>i)+3)//4)*((max(1,H>>i)+3)//4) for i in range(n))
        return sig[-1]>=end+65536
    except (OSError,ValueError,struct.error):return False
def _source(stem):
    p=_path(stem,"_s.dds")
    # Only the native DDS path is an authored source when both DDS maps are present.
    if p.exists() and _has_native_color(_path(stem,".dds")):
        return p,1
    return _path(stem,"_s.tex"),2
def _suffix(kind):
    return tuple("_wet%d.%s"%(n,"dds" if kind==1 else "tex") for n in (1,2,3))
def _rawinfo(b):
    if len(b)<8: raise ValueError("truncated surface")
    w,h=struct.unpack_from("<II",b)
    if not(1<=w<=256 and 1<=h<=256 and len(b)==8+w*h*4): raise ValueError("unsupported raw surface")
    return w,h
def _ddsinfo(b):
    if len(b)<128 or b[:4]!=b"DDS " or b[84:88]!=b"BC7 ": raise ValueError("not Stand-In BC7")
    u=lambda n:struct.unpack_from("<I",b,n)[0]
    w,h,m=u(16),u(12),u(28)
    if u(4)!=124 or u(76)!=32 or u(80)!=4 or not (u(8)&0x20000) or any(d<4 or d>2048 or d&(d-1) for d in (w,h)) or m!=max(w,h).bit_length(): raise ValueError("unsupported surface header")
    stop=128+16*sum(((max(1,w>>i)+3)//4)*((max(1,h>>i)+3)//4) for i in range(m))
    if not (65536<=len(b)-stop<=262144 and (len(b)-stop)%16==0 and len(b)<=MAX_DDS): raise ValueError("unsafe DDS padding")
    if b[stop:]!=b[stop-16:stop]*((len(b)-stop)//16):raise ValueError("unexpected source DDS padding")
    return w,h,stop
def _layout(block):
    mode=((block&-block).bit_length()-1)
    # Exact component order used by Stand-In bcn.rs: mode6: 2 RGBA endpoints;
    # mode1,3: four RGB endpoints plus shared/independent p-bits.
    if mode==6: return 21,7,2
    if mode==1: return 32,6,4
    if mode==3: return 38,7,4
    raise ValueError("unsupported BC7 mode")
def _change(block,pct):
    shift,bits,count=_layout(block)
    unit=(1<<bits)-1
    for _ in range(count):
        q=(block>>shift)&unit;new=(q*pct+50)//100
        block ^= (q^new)<<shift;shift+=bits
    return block
def _dds(b,pct):
    _,_,stop=_ddsinfo(b)
    cache={}
    out=bytearray(b); last=None
    for i in range(128,stop,16):
        k=b[i:i+16]
        v=cache.get(k)
        if v is None:
            v=_change(int.from_bytes(k,"little"),pct).to_bytes(16,"little")
            if len(cache)<65536:cache[k]=v
        out[i:i+16]=v;last=v
    out[stop:]=last*((len(b)-stop)//16)
    return bytes(out)
def _raw(b,pct):
    _rawinfo(b); out=bytearray(b)
    tbl=bytes((n*pct+50)//100 for n in range(256))
    out[9::4]=b[9::4].translate(tbl)
    return bytes(out)
def ready_parts(stem):
    """Return the exact complete install set, or empty on stale, partial or linked files."""
    try:
        dry,kind=_source(stem)
        p=_path(stem,MANIFEST);_sig(p,SIZE)
        m=p.read_bytes()
        magic,ver,k,flags,w,h=HDR.unpack_from(m)
        if len(m)!=SIZE or (magic,ver,k,flags)!=(b"SWET",1,kind,0):return ()
        cap=MAX_DDS if k==1 else MAX_RAW
        if not all(0<n<=(2048 if k==1 else 256) for n in (w,h)):return ()
        suf=_suffix(k)
        for i,f in enumerate((dry,)+tuple(_path(stem,s) for s in suf)):
            finger,fw,fh=_finger(_sig(f,cap),kind)
            if (fw,fh)!=(w,h) or finger!=m[HDR.size+32*i:HDR.size+32*(i+1)]:return ()
        return (MANIFEST,)+suf
    except (OSError,ValueError,struct.error): return ()
def ready(stem):
    return bool(ready_parts(stem))
def build(source_stem,dest_stem=None,log=lambda s:None):
    """Offline only. Optionally stage beside a separate copy; publish manifest last."""
    dest=Path(dest_stem or source_stem)
    try:
        dry,k=_source(source_stem);cap=MAX_DDS if k==1 else MAX_RAW
        _sig(dry,cap); b=dry.read_bytes()
        w,h=(_ddsinfo(b)[:2] if k==1 else _rawinfo(b))
        if dest_stem is None and ready(source_stem): return ready_parts(source_stem)
        with tempfile.TemporaryDirectory(prefix="standin-weather-",dir=dest.parent) as td:
            suf=_suffix(k)
            sums=[sha256(b).digest()]
            for s,pct in zip(suf,LEVELS):
                data=(_dds if k==1 else _raw)(b,pct)
                (Path(td)/s).write_bytes(data);sums.append(sha256(data).digest())
            (Path(td)/MANIFEST).write_bytes(HDR.pack(b"SWET",1,k,0,w,h)+b"".join(sums))
            for s in (*suf,MANIFEST):
                dst=_path(dest,s)
                if dst.is_symlink() or (dst.exists() and (not dst.is_file() or getattr(dst.lstat(),"st_file_attributes",0)&0x400)):raise ValueError("unsafe destination")
            for s in (*suf,MANIFEST):os.replace(Path(td)/s,_path(dest,s))
        log("Optional rain response maps prepared from the original surface (three levels).")
        return (MANIFEST,)+suf
    except (OSError,ValueError,struct.error) as exc:
        log("Optional rain response unavailable; dry surface unchanged: "+str(exc)); return ()
