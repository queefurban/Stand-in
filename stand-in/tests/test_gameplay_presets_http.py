"""Fake-game end-to-end gameplay profile regression. No real game folder or external connection."""
from contextlib import ExitStack
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
from types import SimpleNamespace
from unittest.mock import patch

def run():
    from time import time
    with tempfile.TemporaryDirectory(prefix="standin-gp-case-") as tmp,ExitStack() as stack:
        root=Path(tmp); gate=root/"fake-builds.json";game=root/"game";mods=game/"mods";models=mods/"models";models.mkdir(parents=True)
        libroot=root/"library";libroot.mkdir()
        for name in ("fox","hare"): (libroot/name).mkdir(); (libroot/name/"avatar.json").write_text('{"id":"'+name+'"}',"utf8")
        models.joinpath("One.glb").write_bytes(b"generic-shape-one");models.joinpath("Two.glb").write_bytes(b"generic-shape-two")
        os.environ.update(STANDIN_LIBRARY=str(libroot),STANDIN_MODS=str(root/"fakeviper"),APPDATA=str(root/"empty"),LOCALAPPDATA=str(root/"empty"))
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
        import server
        import gameplay_presets as gp
        sha="1"*64;gate.write_text(json.dumps({"schema":1,"builds":{sha:1}}))
        i=server.install.Installer(str(game),str(libroot/"installs.json"),running=lambda:[])
        base=b'# config\r\n[mod]\r\nfrom="lucia"\r\nto="glb:One.glb"\r\njason_to="glb:Two.glb"\r\nnative_face_gain=1.3\r\nwind_strength=0.7\r\n[other]\r\nnative_face_gain = 0.2'
        cf=Path(i.toml);cf.write_bytes(base)
        i._save([dict(game=str(game),target="lucia",avatar="fox",value="glb:One.glb",files={"One.glb":hashlib.sha256((models/"One.glb").read_bytes()).hexdigest()})])
        dll={"sha":sha};fake=SimpleNamespace(installed=lambda:dll)
        stack.enter_context(patch.object(gp,"BUILDS",gate));stack.enter_context(patch.object(server,"installer",lambda:i));stack.enter_context(patch.object(server,"avatar_mod",lambda:fake))
        h=stack.enter_context(ThreadingHTTPServer(("127.0.0.1",0),server.Handler));h.daemon_threads=True
        th=threading.Thread(target=h.serve_forever,daemon=True);th.start();checks=[]
        def testname(s):checks.append(s)
        def req(a="fox",t="lucia",post=None,token=True,foreign=False):
            c=HTTPConnection("127.0.0.1",h.server_port,timeout=8)
            headers={"X-Token":server.TOKEN} if token else {}
            if foreign:headers["Origin"]="https://invalid.example"
            c.request("POST" if post is not None else "GET",f"/api/avatar/{a}/gameplay?target={t}",json.dumps(post) if post is not None else None,headers)
            try:r=c.getresponse();return r.status,json.loads(r.read())
            finally:c.close()
        def snap(a="fox",t="lucia"):
            c,d=req(a,t);assert c==200,d;return d
        def msg(st,action,**kw):return dict(target=st["target"],action=action,revision=st["revision"],runtimeRevision=st["runtime"]["revision"],**kw)
        def post(st,act,code=200,avatar="fox",**kw):
            c,d=req(avatar,st["target"],msg(st,act,**kw));assert c==code,(act,c,d);return d
        try:
            assert req(token=False)[0]==403 and req(foreign=True)[0]==403 and req("missing")[0]==400 and req(t="random")[0]==400
            a=snap();assert a["values"]=={} and a["runtime"]["assignment"]=="managed" and a["runtime"]["active"] is None and a["runtime"]["canApply"]
            ss={c["key"]:c for c in a["controls"]};assert ss["wind_strength"]["inherited"]==.7 and ss["native_face_gain"]["inherited"]==1.3 and ss["wetness_strength"]["inherited"]==0
            assert not (libroot/"fox"/gp.PROFILE).exists() and cf.read_bytes()==base;testname("authenticated GET/read-only, inherited values and schema")
            vals={"native_face_gain":.6,"native_face_mouth":2.5,"native_viseme_mix":.3,"native_mood_ear_gain":1.4,"native_mood_tail_gain":0,"wind_enabled":True,"wind_strength":1.2,"wetness_strength":.7,"adaptive_secondary":True}
            for invalid in [None,[],{"unknown":True},{"wind_enabled":1},{"native_face_gain":True},{"wetness_strength":float("nan")},{"native_mood_ear_gain":1.55}]:
                post(a,"save",400,values=invalid)
            v=post(a,"save",values=vals);assert v["values"]==vals and cf.read_bytes()==base
            post(a,"save",400,values={"wind_enabled":False});assert snap("hare")["values"]=={} and snap(t="jason")["values"]=={}
            testname("library persistence, stale revisions, boolean/numeric bounds, per-avatar and per-slot isolation")
            i.running=lambda:["game.exe"];post(v,"apply",400);assert cf.read_bytes()==base;i.running=lambda:[]
            keep=dict(dll);dll["sha"]="b"*64;assert not snap()["runtime"]["compatible"];post(v,"apply",400);dll.update(keep)
            assert not list(mods.glob("*.bak"));res=post(v,"apply");r1=cf.read_bytes()
            assert r1.startswith(base+b"\r\n") and (mods/res["backup"]).read_bytes()==base
            active=res["runtime"]["active"];assert active==dict(values=vals,owned=True,matches=True)
            assert b'owner = "' in r1 and str(root).encode() not in r1 and b"fox" not in r1
            post(v,"apply",400);no=post(res,"apply");assert not no["changed"] and len(list(mods.glob("*.bak")))==1
            testname("closed-game guard, unknown-DLL denial, explicit apply, exact independent backup, stale runtime, no double write")
            other=snap("hare");assert other["runtime"]["assignment"]=="different-avatar" and not other["runtime"]["canApply"];post(other,"revert",400,avatar="hare")
            j=snap("hare","jason");j=post(j,"save",avatar="hare",values={"native_face_gain":1.8,"wetness_strength":.2});assert j["runtime"]["assignment"]=="manual"
            for wrong in ["One.glb","",r"..\Two.glb"]:post(j,"apply",400,avatar="hare",confirmFile=wrong)
            j=post(j,"apply",avatar="hare",confirmFile="Two.glb");assert (mods/j["backup"]).read_bytes()==r1
            assert snap()["runtime"]["active"]["values"]==vals and j["runtime"]["active"]["values"]=={"native_face_gain":1.8,"wetness_strength":.2}
            post(j,"revert",avatar="hare");assert cf.read_bytes()==r1
            aa=snap();back=post(aa,"revert");assert cf.read_bytes()==base and back["values"]==vals and (mods/back["backup"]).read_bytes()==r1;testname("manual confirmation, separate active identities, revert preserves sibling/global and exact prior bytes")
            model=models/"One.glb";original=model.read_bytes();model.write_bytes(b"changed model!")
            st=snap();assert not st["runtime"]["canApply"] and "differs" in st["runtime"]["reason"];model.write_bytes(original)
            # stale manual file despite unchanged length and preserved timestamp: action recomputes checksum.
            mx=snap("hare","jason");m=models/"Two.glb";orig=m.read_bytes();st=m.stat();m.write_bytes(b"q"*len(orig));os.utime(m,ns=(st.st_atime_ns,st.st_mtime_ns))
            post(mx,"apply",400,avatar="hare",confirmFile="Two.glb");m.write_bytes(orig);assert cf.read_bytes()==base
            for bad in [base.replace(b"One.glb",b"..\\One.glb"),base.replace(b"One.glb",b"One.glb|Two.glb"),base.replace(b"One.glb",b"none.glb"),base+b"\r\n[standin_preset_lucia]\r\nschema=444\r\n",base+b"\r\n[Mod]\r\n",base.replace(b"wind_strength=0.7",b"wind_strength=NaN"),base+b"X"*65536,base+b"\xff"]:
                cf.write_bytes(bad);s=snap();assert not s["runtime"]["canApply"],s;assert cf.read_bytes()==bad
            cf.write_bytes(base);testname("unassigned/multi/missing model, traversal, changed model bytes, duplicate/oversize/invalid config and unsupported schema fail closed")
            old=gp._local(libroot/"fox","fox","lucia")[1];lp=libroot/"fox"/gp.PROFILE
            for bad in [b'{}',b'{"schema":88,"roles":{}}',b'{"schema":1,"roles":{"jason":{"wetness_strength":NaN}}}',b'{"schema":1,"schema":1,"roles":{}}',b'']:
                lp.write_bytes(bad);assert req()[0]==400;assert lp.read_bytes()==bad
            lp.write_bytes(old)
            with patch.object(server,"installer",lambda:None):
                off=snap();assert not off["runtime"]["canApply"] and off["values"]==vals
                new=post(off,"save",values={"wind_enabled":False});assert new["values"]=={"wind_enabled":False} and cf.read_bytes()==base
            assert not (libroot/"fox"/"avatar.json").read_text().find('"id"')<0
            testname("legacy avatars unaffected; offline drafts; malformed library record preserved; no conversion, installation, or global settings touched")
            # The synthetic final separator must unwind properly for either removal order.
            for rawbase in (b"[mod]\nto='x'",b"[mod]\r\nto='x'\r\n"):
                for reverse in (False,True):
                    rows={k:dict(asset=k+".glb",size=1,crc32="0123abcd",owner="a"*64,values={"wind_enabled":True}) for k in gp.ROLE}
                    both=rawbase
                    for k,row in rows.items():both=gp._edit(both,k,row)
                    for k in (list(reversed(rows)) if reverse else list(rows)):both=gp._edit(both,k,None)
                    assert both==rawbase
            testname("byte-identical return for both revert orders, with LF/CRLF and absent original final newline")
            for c in checks:print("PASS:",c)
        finally:h.shutdown();th.join(7)
if __name__=="__main__":run()
