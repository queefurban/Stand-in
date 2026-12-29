"""Smoke test the actual local HTTP handler against a temporary fake game. No updater, game or window is started."""
import http.client
import json
import os
from pathlib import Path
import sys
import tempfile
import threading

def run():
    with tempfile.TemporaryDirectory(prefix="standin-diag-") as tmp:
        root=Path(tmp); game=root/"fakegame"; mods=game/"mods"; (mods/"models").mkdir(parents=True)
        library=root/"testlib"; library.mkdir()
        for k in ("APPDATA","LOCALAPPDATA"):
            os.environ[k]=str(root/"empty")
        os.environ["STANDIN_LIBRARY"]=str(library)
        os.environ["STANDIN_MODS"]=str(root/"fakeviper"/"mods")
        (library/"config.json").write_text(json.dumps(dict(game=str(game),check_updates=False)),encoding="utf8")
        (mods/"viper_model_replacement.toml").write_text('[mod]\nto = "glb:none.glb"\njason_to = "glb:secret-avatar.glb"\n',encoding="utf8")
        (mods/"viper-model-replacement.log").write_text('[ 4.3] SI_DIAG target=jason status=on reason=native_install file="secret-avatar.glb"\n',encoding="utf8")
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
        import server
        # Construct handler only (never main; no window, discovery, downloads or lifecycle code).
        with server.ThreadingHTTPServer(("127.0.0.1",0),server.Handler) as httpd:
            httpd.daemon_threads=True; worker=threading.Thread(target=httpd.serve_forever,daemon=True); worker.start()
            def get(endpoint,headers):
                c=http.client.HTTPConnection("127.0.0.1",httpd.server_address[1],timeout=8)
                try:
                    c.request("GET",endpoint,headers=headers); response=c.getresponse()
                    return response.status,response.read()
                finally:
                    c.close()
            try:
                path="/api/diagnostics"
                assert get(path,{})[0]==403
                hdr={"X-Token":server.TOKEN}
                assert get(path,dict(hdr,Origin="http://example.invalid"))[0]==403
                assert get(path,dict(hdr,Host="example.invalid"))[0]==403
                code,body=get(path,hdr); assert code==200,code
                report=json.loads(body); assert report["game_found"] and report["mod"]["found"] is False
                c=report["characters"]
                assert (c["jason"]["assignment"],c["jason"]["observation"]["status"])==("manual","on")
                assert c["jason"]["required_missing"]==1 and c["lucia"]["assignment"]=="original"
                assert not any(x in body for x in (b"secret-avatar",b"fakegame",b"testlib",b"SI_DIAG",b"Users"))
                assert b'id="diagExport"' in get("/",{})[1]
                print("PASS: actual HTTP handler, anonymous/foreign origin/foreign host rejected, authorized report, two assignments, sanitized JSON, modal linked")
            finally:
                httpd.shutdown()
                worker.join(8)
if __name__=="__main__":
    run()
