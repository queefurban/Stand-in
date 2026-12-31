from pathlib import Path
import json,os,sys,tempfile
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"engine"))
import instance_guard as g
current={"build_id":"a","label":"Test"}
r={"pid":1234,"port":12345,"token":"a"*32,"build_id":"a"}
same=lambda _:{"pid":1234,"build_id":"a"}
other=lambda _:{"pid":1234,"build_id":"older"}
old=lambda _:{"version":"2.3.0"}
none=lambda _:None
dead=lambda _:"dead"
alive=lambda _:"alive"
unknown=lambda _:"unknown"
assert g.decision(None,current,True)=="start"
assert g.decision(None,current,False)=="busy"
assert g.decision({},current,True)=="blocked"
assert g.decision(r,current,True,same,alive)=="reuse"
assert g.decision(r,current,False,same,alive)=="reuse"
assert g.decision(r,current,True,other,alive)=="different"
assert g.decision(r,current,True,old,alive)=="different"
assert g.decision(r,current,True,none,alive)=="blocked"
assert g.decision(r,current,True,none,unknown)=="blocked"
assert g.decision(r,current,False,none,dead)=="blocked"
assert g.decision(r,current,True,none,dead)=="start"
assert g.process_state(os.getpid())=="alive"
with tempfile.TemporaryDirectory() as d:
 l1=g.LibraryLease(d);l2=g.LibraryLease(d)
 try:
  assert l1.acquire() and not l2.acquire()
 finally:l1.close()
 try:assert l2.acquire()
 finally:l2.close()
 p=Path(d)/'running.json';p.write_text(json.dumps(r))
 assert g.read_record(p)==r
 p.write_text('{}');assert g.read_record(p)=={}
print("PASS new library lease, matching identity, legacy distinction, uncertain timeout refusal, dead-record takeover")
