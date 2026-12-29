"""Isolated expression read/save HTTP regression. No real DLL, game, library, desktop processes or network service."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
from types import SimpleNamespace
import json, os, sys, threading

def run():
    with TemporaryDirectory(prefix="standin-expression-test-") as tmp:
        root=Path(tmp); game=root/"fakegame"; mods=game/"mods"; (mods/"models").mkdir(parents=True)
        library=root/"lib"; library.mkdir()
        os.environ["STANDIN_LIBRARY"]=str(library); os.environ["STANDIN_MODS"]=str(root/"fakeviper")
        os.environ["APPDATA"]=os.environ["LOCALAPPDATA"]=str(root/"empty")
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
        import server
        backend=server.expression_settings; toml=mods/server.install.TOML
        raw=b'# hi\r\n[mod]\r\nto = "none.glb"\r\nNative_Face_Gain =  0.625\r\n[other]\r\nnative_face_gain = 1.5\r\n';toml.write_bytes(raw)
        i=server.install.Installer(str(game),str(library/"install.json"),running=lambda:[])
        baseline="bb2e2489e7c4b8440d437fcc620f8f0d991e89e8e607baafe330861dfe2f8c1e"
        dll={"sha":baseline}; fake=SimpleNamespace(installed=lambda:dll)
        assert set(backend.known(baseline))=={"native_face_gain","native_face_mouth"}
        with patch.object(server,"installer",lambda:i), patch.object(server,"avatar_mod",lambda:fake), ThreadingHTTPServer(("127.0.0.1",0),server.Handler) as httpd:
            httpd.daemon_threads=True;worker=threading.Thread(target=httpd.serve_forever,daemon=True);worker.start()
            def req(method="GET",data=None,auth=True,foreign=False):
                c=HTTPConnection("127.0.0.1",httpd.server_port,timeout=4)
                headers={"X-Token":server.TOKEN} if auth else {}
                if foreign: headers["Origin"]="https://invalid.example"
                c.request(method,"/api/game-expressions",None if data is None else json.dumps(data),headers)
                try:r=c.getresponse();return r.status,json.loads(r.read())
                finally:c.close()
            try:
                assert req(auth=False)[0]==403 and req(foreign=True)[0]==403
                code,state=req();assert code==200 and state["available"] and not state["blocked"]
                assert toml.read_bytes()==raw and len(list(mods.glob("*.bak")))==0
                assert [c["value"] for c in state["controls"]]==[.625,1]
                def payload(v):return dict(scope="all-avatars",revision=state["revision"],values=v)
                for bad in [dict(scope="one-avatar",revision=state["revision"],values={"native_face_gain":1}),payload({"native_viseme_mix":1}),payload({"native_face_gain":True}),payload({"native_face_gain":3}),payload({"native_face_gain":float("nan")})]:
                    assert req("POST",bad)[0]==400
                assert toml.read_bytes()==raw
                i.running=lambda:["game.exe"];assert req("POST",payload({"native_face_gain":1}))[0]==400;i.running=lambda:[]
                code,result=req("POST",payload({"native_face_gain":.5,"native_face_mouth":1.25}));assert code==200 and result["changed"],result
                assert toml.read_bytes()==raw.replace(b"0.625",b"0.5").replace(b"[other]",b"native_face_mouth = 1.25\r\n[other]")
                assert (mods/result["backup"]).read_bytes()==raw
                assert req("POST",payload({"native_face_gain":1}))[0]==400
                nochange=dict(scope="all-avatars",revision=result["settings"]["revision"],values={"native_face_gain":.5})
                assert req("POST",nochange)[1]["changed"] is False and len(list(mods.glob("*.bak")))==1
                for malformed in (b"[mod]\nx=1\n[mod]\n",b"[mod]\nnative_face_gain=1\nNative_FACE_GAIN=2\n",b"[mod]\nnative_face_gain=1 # text\n",b"[mod]\nnative_face_gain=NaN\n"):
                    toml.write_bytes(malformed)
                    assert req()[1]["available"] is False
                    assert toml.read_bytes()==malformed
                toml.write_bytes(raw)
                dll["sha"]="0f54435859ce67ce5fd8083eeb05518458c99abb262494fd72b726af4acd7e06"
                code, state=req()
                assert code==200 and [(c["value"],c["max"]) for c in state["controls"]]==[(.625,2),(1,3),(.25,1),(1,1.5),(1,1.5)]
                gains={"native_viseme_mix":.65,"native_mood_ear_gain":0,"native_mood_tail_gain":1.5}
                code, r=req("POST",payload(gains)); assert code==200 and r["changed"]
                assert {c["key"]:c["value"] for c in r["settings"]["controls"] if c["key"] in gains}==gains
                dll["sha"]="unknown";assert req()[1]["available"] is False
                print("PASS: local authenticated GET/POST, scope, bounds, defaults, closed-game guard, known DLL gate, stale revision, unchanged bytes, section-safe insert, independent backup and malformed config.")
            finally:httpd.shutdown();worker.join(8)
if __name__=="__main__":run()
