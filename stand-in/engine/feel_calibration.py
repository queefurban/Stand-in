"""Local authoring recipes; no native/config/asset writes. Same-source check on every read/write."""
import json
import os
from pathlib import Path
import math
from release_tools import plain, digest, atomic_json, read, ToolError
VIEWS={"attachment","breath","ear","wet","seat","paw","lip"}
OPTIONS={"enabled":bool,"detached":bool,"guide":bool,"mode":{"inspect","rigid","flex","free"},"axis":{"x","y","z"},"sample":{"idle","walk","run","crouch","sit"}}
NUM={"angle":(-60,60),"wet":(0,1),"face":(0,1),"open":(0,1),"anchor":(0,511),"second":(0,511),"t":(0,20)}
MAX=65536
def validate(data):
    if not isinstance(data,dict) or set(data)-VIEWS:raise ToolError("Unknown calibration section.")
    for kind,d in data.items():
        if not isinstance(d,dict) or set(d)!={"p","marks"} or not isinstance(d["p"],dict) or not isinstance(d["marks"],dict):raise ToolError("Invalid calibration fields.")
        p=d["p"];m=d["marks"]
        for k,v in p.items():
            if k in OPTIONS:
                if OPTIONS[k] is bool:
                    if type(v) is not bool:raise ToolError("Invalid calibration toggle.")
                elif not isinstance(v,str) or v not in OPTIONS[k]:raise ToolError("Invalid calibration option.")
            elif k in NUM:
                if type(v) not in (float,int) or not math.isfinite(v) or not NUM[k][0]<=v<=NUM[k][1]:raise ToolError("Calibration value is outside the supported range.")
            elif k=="chain":
                if not isinstance(v,str) or len(v)>12 or (v and not v.isdecimal()):raise ToolError("Invalid source-chain id.")
            else:raise ToolError("Unknown calibration parameter.")
        if set(m)-{"A","B","C"}:raise ToolError("Invalid marker role.")
        for mark in m.values():
            if not isinstance(mark,dict) or set(mark)!={"mesh","vertex"} or not all(type(x) is int and 0<=x<=2000000 for x in mark.values()):raise ToolError("Invalid source marker.")
    if len(json.dumps(data))>MAX:raise ToolError("Recipe exceeds the local storage limit.")
    return data
def state(folder,expected=None,data=None):
    d=plain(folder);source=d/"source.vrm";sha=digest(source)
    file=plain(d/"calibration230.json")
    if expected is not None:
        if expected!=sha:raise ToolError("The source bytes changed. Reopen and explicitly calibrate the current revision.")
        payload=validate(data);atomic_json(file,{"format":1,"source_sha256":sha,"views":payload})
    if not file.exists():return {"source":sha,"views":{},"state":"new"}
    r=read(file,MAX)
    if r.get("format")!=1 or r.get("source_sha256")!=sha:return {"source":sha,"views":{},"state":"stale"}
    return {"source":sha,"views":validate(r.get("views")),"state":"saved"}
