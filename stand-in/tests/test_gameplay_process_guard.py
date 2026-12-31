"""Read-only task-list fixtures; no actual process or game touched."""
from pathlib import Path
import os,sys,tempfile
from types import SimpleNamespace as R
from unittest.mock import patch
def run():
    sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"engine"));import install
    row=lambda name,pid:f'"{name}","{pid}","Console","1","4,300 K"\r\n'
    read=lambda text,rc=0:install._standin_process_names(R(returncode=rc,stdout=text))
    text=row("System",4)+row("explorer.exe",62)
    assert not read(text)
    assert read(text+row("Tequila-Launcher.exe",78)+row("vodka-launcher.exe",95)+row("VIper.exe",101))==["tequila-launcher.exe","viper.exe","vodka-launcher.exe"]
    for s,c in [("",0),(text,1),("Access is denied",0),('"file","x","a","1","0"\r\n',0),('failure\r\n'+text,0),(text+'"invalid',0)]:
        assert read(s,c)
    with tempfile.TemporaryDirectory() as t, patch.dict(os.environ,{"SystemRoot":t}), patch.object(install.subprocess,"run",side_effect=OSError("unavailable")):
        assert install.running()
    print("PASS: verified idle set and known game/VIper/launcher names, localization-tolerant CSV fields, empty/malformed/failed tasklist leaves game writes blocked.")
if __name__=="__main__":run()
