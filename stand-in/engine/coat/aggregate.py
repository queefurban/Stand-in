"""Joins the blocks of one distance to one coat file, every byte checked against its source.
py aggregate.py <plan> <spec>                              the proof, to stdout
py aggregate.py <plan> <spec> <proof> <package> <token>    does it again, compares with the proof and writes the file"""
from pathlib import Path
import sys,struct,hashlib,math,json
H=Path(__file__).resolve().parent;sys.path.insert(0,str(H));p=Path(sys.argv[1]).resolve().parents[1]
import zdr,skinned_drawable as sd
import numpy as np,subprocess,json,math
SHA=lambda b:hashlib.sha256(b).hexdigest()
def read(f):
 b=f.read_bytes(); v=struct.unpack_from('<I',b,8)[0]&0x7ffffff0;R=zdr.Resource(b[16:],v);e=sd.read_pg_dictionary(R);assert len(e)==1
 return R,zdr.Drawable(R,e[0][1])
def buff(R,g):
 return tuple(bytes(R.gfx[x.data:x.data+x.count*x.stride]) for x in (g.vb,g.ib))
def geometry(R,dr,m,g):
 vb,ib=buff(R,g); nv=g.vertices; sec={}
 assert struct.unpack_from('<I',vb)[0]==0x4042
 for i in range(23):
  z=struct.unpack_from('<I',vb,4*i)[0]
  if z:sec[i]=(2*(z>>8),z&255)
 assert (min(o for o,f in sec.values() if o>128)-128)//8==nv
 sm=dict((s,(o,n,e)) for s,o,n,e in g.slots)
 decl={0:0,2:4,11:9,19:11,6:16,7:17,8:20,9:21,1:24,12:25,13:26,3:28,4:29,14:30,15:31,17:33,18:10}
 assert len(sec)==len(sm)
 for s,(o,f) in sec.items():
  off,n,enc=sm[decl[s]];assert o==off and o+n*nv<=len(vb)
 assert g.vb.data%16==0 and g.ib.data%16==0
 assert zdr.u32(vb,0x6c)==1
 q=np.frombuffer(vb,dtype='<u8',count=nv,offset=128)
 fields=np.column_stack([(((q>>16)&65535)<<8)|(q&255),(((q>>32)&65535)<<8)|((q>>8)&255),q>>48])
 pos=(fields.astype(float)*np.array(struct.unpack_from('<3f',vb,0x70))+np.array(struct.unpack_from('<3f',vb,0x60))).astype(np.float32)[:,[1,2,0]]
 assert np.isfinite(pos).all()
 P=sd.read_model_palette(R,m.at,g.at); assert P.kind=='hashes' and len(P.hashes)==PALETTE_COUNT
 W=np.concatenate([np.frombuffer(vb,dtype='u1',count=4*nv,offset=sec[s][0]).reshape(nv,4) for s in (6,7) if s in sec],axis=1)
 J=np.concatenate([np.frombuffer(vb,dtype='u1',count=4*nv,offset=sec[s][0]).reshape(nv,4) for s in (8,9) if s in sec],axis=1)
 assert np.all(W.sum(1)==255) and np.all(J<len(P.hashes)) and np.count_nonzero(W)>=nv
 ncl,unk,nt,nr=struct.unpack_from('<HHII',ib);assert 0<ncl<=2047 and 0<nv<=65535 and 0<nt<=65535 and 0<nr<=65535 and unk==32768
 assert (zdr.u16(R.sys,g.desc+8),zdr.u16(R.sys,g.desc+10),zdr.u32(R.sys,g.desc+12)>>8)==(ncl,nt,nr)
 q0=12+16*ncl;r0=q0+4*nt
 assert r0+2*nr<=len(ib)
 words=np.frombuffer(ib,dtype='<u4',count=nt,offset=q0)
 remap=np.frombuffer(ib,dtype='<u2',count=nr,offset=r0)
 ts=rs=0; tri_list=[]
 for i in range(ncl):
  a,r,t,c,d=struct.unpack_from('<IHHII',ib,12+16*i)
  # Exact local count and range (not just total buffer size).
  vc=(a&127)+1;tc=((a>>7)&127)+1
  assert (r,t)==(rs,ts) and 1<=vc<=128 and 1<=tc<=128 and r+vc<=nr and t+tc<=nt
  ls=words[t:t+tc];assert np.all(ls>>21==i)
  ids=np.column_stack([(ls>>(7*k))&127 for k in range(3)]);assert ids.max()<vc
  tri=remap[r+ids];assert tri.max()<nv;tri_list.append(tri)
  rr=struct.unpack('<e',struct.pack('<H',a>>16))[0]
  cc=np.array([(c&4095)-2047.5,((c>>12)&4095)-2047.5,(d&4095)-2047.5])/16.
  assert d>>12==0 and np.max(np.linalg.norm(pos[tri]-cc,axis=2))<=rr+0.0002
  rs+=vc;ts+=tc
 assert (rs,ts)==(nr,nt);tris=np.concatenate(tri_list);assert len(np.unique(tris))==nv
 box=R.sp(m.at+24);assert box is not None
 bm=np.array(struct.unpack_from('<8f',R.sys,box));assert bm[3]==bm[0] and bm[7]==bm[4]
 assert np.all(pos>=bm[:3]-0.0002) and np.all(pos<=bm[4:7]+0.0002)
 return {'nv':nv,'nt':nt,'meshlets':ncl,'remap':nr,'vb_sha256':SHA(vb),'ib_sha256':SHA(ib),'position_sha256':SHA(pos.tobytes()),'oriented_triangle_sha256':SHA(tris.tobytes()),'weighted_hashes':sorted(set(map(int,np.array(P.hashes)[J[W>0]]))),'palette_sha256':SHA(struct.pack('<'+'I'*PALETTE_COUNT,*P.hashes)),'model_box_ok':True,'meshlet_bounds_ok':True,'ranges':[(g.vb.data,g.vb.data+len(vb)),(g.ib.data,g.ib.data+len(ib))]},pos

# Public OpenRage name_hash64 = MurmurHash3 x64_128 low, ASCII-folded, seed 0.
def hash64(buf):
 mask=(1<<64)-1;rot=lambda x,n:((x<<n)|(x>>(64-n)))&mask
 c1=0x87c37b91114253d5;c2=0x4cf5ad432745937f
 mix1=lambda k:rot(k*c1&mask,31)*c2&mask
 mix2=lambda k:rot(k*c2&mask,33)*c1&mask
 a=b=0; data=buf.lower(); n=len(data)
 for i in range(0,n-n%16,16):
  x,y=struct.unpack_from('<QQ',data,i);a^=mix1(x);a=(rot(a,27)+b)&mask;a=(a*5+0x52dce729)&mask
  b^=mix2(y);b=(rot(b,31)+a)&mask;b=(b*5+0x38495ab5)&mask
 t=data[n-n%16:]
 if len(t)>8:b^=mix2(int.from_bytes(t[8:],'little'))
 if t:a^=mix1(int.from_bytes(t[:8],'little'))
 a^=n;b^=n;a=(a+b)&mask;b=(b+a)&mask
 def fm(x):
  x^=x>>33;x=x*0xff51afd7ed558ccd&mask;x^=x>>33;x=x*0xc4ceb9fe1a85ec53&mask;x^=x>>33;return x
 return (fm(a)+fm(b))&mask
def pairs(sizes):
 out=bytearray();n=0
 for z in sizes:
  assert 0<=z and n+z<=65535
  out.extend(struct.pack('<HH',n,n+z));n+=z
 return bytes(out)
def rows(r,dr):
 ex=r.sp(dr.at+0xb0);assert r.sys[dr.at+0xb8]>=3
 out=[]
 for k in range(5):
  at=r.sp(ex+k*16);n=zdr.u16(r.sys,ex+k*16+8);cap=zdr.u16(r.sys,ex+k*16+10)
  assert at is not None and n==cap and zdr.u32(r.sys,ex+k*16+12)==0
  out.append((at,n))
 return ex,out
def box_bytes(lo,hi):
 return struct.pack('<8f',*lo,float(lo[0]),*hi,float(hi[0]))

from collections import OrderedDict
import zlib
LAB=H/'bin'
PLAN=json.loads(Path(sys.argv[1]).read_text(encoding='utf-8-sig'))
assert PLAN['output_suffix'] in ('+hi','','+lo')
SPEC=json.loads(Path(sys.argv[2]).read_text(encoding='utf-8-sig'))
assert SPEC['scope']=='manifest-driven verified native fragments (private offline only)'
assert SPEC['plan_hashes'][PLAN['output_suffix']]==SHA(Path(sys.argv[1]).read_bytes())
for x in SPEC['upstream_files']:
 f=Path(x['file']).resolve();assert f.is_relative_to(p.resolve()) and SHA(f.read_bytes())==x['sha256']
KEY=int(SPEC['shared_picture_key'],16);POOL=SPEC['shared_picture_sha256'];POOL_BYTES=SPEC['picture_bytes'];PALETTE=SPEC['ordered_palette_sha256'];PALETTE_COUNT=SPEC['palette_count']
assert 1<=PALETTE_COUNT<=153 and 0<POOL_BYTES<=64*1024*1024
native_receipt=Path(SPEC['native_receipt']).resolve();assert SHA(native_receipt.read_bytes())==SPEC['native_receipt_sha256']
NATIVE_LEDGER=json.loads(native_receipt.read_text(encoding='utf-8-sig'))
ledger_by_file={(native_receipt.parent/g['selected_native_file']).resolve():g for g in NATIVE_LEDGER['groups']}
assert len(ledger_by_file)==len(NATIVE_LEDGER['groups'])
assert len(set(g['selected_sha256'] for g in NATIVE_LEDGER['groups']))==len(NATIVE_LEDGER['groups'])
used=set()
expected=['+hi','base','+lo']
# Only exact private shared source group directories, no game/live roots.
NATIVE=(p/'compiler/private-multi-role-v23/jobs').resolve()
groups=[];pins={};args=[]
for level in PLAN['levels']:
 li=level['output_lod'];gg=[]
 for job in level['groups']:
  f=Path(job['file']).resolve(); assert f.is_relative_to(NATIVE) and f.suffix=='.zdd'
  manifest=f.parent/'manifest.txt'; data=manifest.read_bytes();assert SHA(data)==job['manifest_sha256']
  man=json.loads(data); row=man[f.stem]; raw=f.read_bytes()
  assert len(raw)==row['bytes'] and SHA(raw)==row['sha256'] and raw[:16].hex()==row['header'] and len(raw)<64*1024*1024
  led=ledger_by_file[f];assert f not in used and led['selected_sha256']==SHA(raw) and led['root_count']==job['expected_roots'] and led['selected_geometry_index']==job['source_lod'];used.add(f)
  # Pin entire source kit high/base/low manifests and own texture exactly.
  for stem,item in man.items():
   ff=f.parent/(stem+'.zdd'); x=ff.read_bytes();assert SHA(x)==item['sha256'] and len(x)==item['bytes'] and x[:16].hex()==item['header'];pins[str(ff)]=item['sha256']
  pic=f.parent/'picture.ttpf'; b=pic.read_bytes();assert SHA(b)==POOL and len(b)==POOL_BYTES
  note=f.parent/'picture.txt';t=note.read_text().splitlines();file_line=next(x.split() for x in t if x.startswith('file '));assert int(file_line[2])==len(b) and int(file_line[3],16)==zlib.crc32(b)
  keys=[int(x.split()[1],16) for x in t if x.startswith('key ')];own=int(next(x.split()[1] for x in t if x.startswith('own ')));assert keys[own]==KEY
  pins[str(manifest)]=SHA(data);pins[str(pic)]=SHA(b);pins[str(note)]=SHA(note.read_bytes())
  r,dr=read(f);ex,rw=rows(r,dr);si=job['source_lod'];ms=dr.lods[si];assert ms is not None and len(ms)==1
  m=ms[0];assert len(m.geometries)==1 and m.shaders==[0];g=m.geometries[0]
  assert dr.shader_count==1 and struct.pack('<Q',KEY) in r.sys
  info,pos=geometry(r,dr,m,g);roots=job['expected_roots'];assert info['nv']==3*roots and info['nt']==2*roots
  assert info['nv']<=65535 and info['nt']<=40000 and info['remap']<=65535
  assert info['palette_sha256']==PALETTE
  n=sum(len(x or []) for x in dr.lods);assert rw[0][1]==4*n and all(rw[k][1]==n for k in (1,2,3,4))
  assert all(r.sys[rw[k][0]:rw[k][0]+4*n]==pairs([1]*n) for k in (1,2,3))
  dv=bytes(r.sys[rw[0][0]+16*si:rw[0][0]+16*(si+1)])
  tv=bytes(r.sys[rw[4][0]+80*si:rw[4][0]+80*(si+1)])
  box=tuple(struct.unpack_from('<8f',r.sys,r.sp(m.at+24)))
  args.append(f'{li}|{si}|{f}')
  gg.append({'r':r,'d':dr,'m':m,'g':g,'info':info,'pos':pos,'density':dv,'tilt':tv,'box':box,'path':str(f),'src_lod':si})
 groups.append((li,gg))
assert groups and all(li==i and gg for i,(li,gg) in enumerate(groups))
# Known exact level sizes, no accidental duplicate full-density alternative LOD.
expected_rows=SPEC['expected_roots_per_group'][PLAN['output_suffix']]
assert [[x['info']['nv']//3 for x in g] for _,g in groups]==expected_rows
assert sum(len(x) for x in expected_rows)==len(used)
base=groups[0][1][0];A=base['r'];ad=base['d'];ae,ar=rows(A,ad)
assert [len(x or []) for x in ad.lods]==[1]*len(groups)+[0]*(4-len(groups))
C=zdr.Resource(bytes(A.sys+A.gfx),len(A.sys));ash=A.sp(A.sp(ad.group+16));assert ash is not None
def alloc(n):
 off=(len(C.sys)+15)&~15;C.sys.extend(bytes(off-len(C.sys)+((n+15)&~15)));return off
def put(fmt,o,*v):struct.pack_into(fmt,C.sys,o,*v)
def ptr(o,t):put('<Q',o,zdr.SYS+t)
def blob(n,data):
 o=alloc(n);assert len(data)==n;C.sys[o:o+n]=data;return o
def gfx(data):
 o=(len(C.gfx)+15)&~15;C.gfx.extend(bytes(o-len(C.gfx)));C.gfx.extend(data);return o
def copy_geometry(entry, existing=None):
 r,d,m,g=entry['r'],entry['d'],entry['m'],entry['g']
 vbuf,ibuf=buff(r,g)
 if existing is None:
  base=alloc(0x280);new=base;nvb=base+0x50;decl=base+0xA0;rec=decl+0x140;nib=rec+0x40
 else:
  new=existing.at;nvb=existing.vb_at;decl=existing.format;rec=existing.desc;nib=existing.ib_at
 assert r.sp(g.vb_at+0x28)==g.desc+0x20 and r.sp(g.ib_at+0x28)==g.ib_at+0x40
 assert zdr.u64(r.sys,g.desc+0x30)==0xffffffffffff0214 and zdr.u64(r.sys,g.ib_at+0x50)==0xffffffffffff0214
 # Exact source object bytes, patch known references and documented fresh digest.
 for to,fr,sz in ((new,g.at,0x50),(nvb,g.vb_at,0x50),(decl,g.format,0x140),(rec,g.desc,0x40),(nib,g.ib_at,0x60)):
  assert to+sz<=len(C.sys) and fr+sz<=len(r.sys)
  C.sys[to:to+sz]=r.sys[fr:fr+sz]
 digest=hash64(vbuf+ibuf)
 while digest in digests:digest=(digest+1)&0xffffffffffffffff
 digests.add(digest);put('<Q',new+0x30,digest)
 ptr(new+8,nvb);ptr(new+0x40,rec)
 ptr(nvb+0x28,rec+0x20);ptr(nvb+0x40,decl);put('<Q',nvb+0x18,zdr.GFX+gfx(vbuf))
 ptr(rec,nib);ptr(nib+0x28,nib+0x40);put('<Q',nib+0x18,zdr.GFX+gfx(ibuf))
 return new
# Do not leave any old geometry records unreferenced. First geometry of original
# each level is reused; only additional actual groups allocate new typed objects.
digests=set();densities=[];tilted=[];poses=[];rootlo=[];roothi=[];rootrad=[];row2=[]
for li,gg in groups:
 m=ad.lods[li][0];ag=m.geometries[0];assert len(m.geometries)==1 and m.shaders==[0]
 geoadd=[];boxrecords=[]
 for i,x in enumerate(gg):
  r,d,sm,g=x['r'],x['d'],x['m'],x['g']
  assert d.shader_names==ad.shader_names and d.shader_count==ad.shader_count
  assert A.sys[m.at+0x30:m.at+0x36]==r.sys[sm.at+0x30:sm.at+0x36]
  # Keep original first payload for level0 exact; reuse actual first geometry of
  # subsequent alternative LOD, replacing with that specific lower source group.
  if li==0 and i==0:
   original_digest=zdr.u64(A.sys,ag.at+0x30);assert original_digest not in digests
   digests.add(original_digest);geoadd.append(ag.at)
  else:geoadd.append(copy_geometry(x,ag if i==0 else None))
  densities.append(x['density']);tilted.append(x['tilt']);poses.append(x['pos'])
  boxrecords.append(x['box']);rootlo.append(d.bmin);roothi.append(d.bmax);rootrad.append(d.radius)
 n=len(gg);row2.append(n)
 if n>1:
  bb=np.array(boxrecords); blo=bb[:,:3].min(0);bhi=bb[:,4:7].max(0)
  tb=blob(8*n,struct.pack('<'+'Q'*n,*[zdr.SYS+y for y in geoadd]))
  bb_at=blob(32*(n+1),box_bytes(blo,bhi)+b''.join(struct.pack('<8f',*box) for box in boxrecords))
  ss=blob(2*n,bytes(2*n))
  ptr(m.at+8,tb);ptr(m.at+24,bb_at);ptr(m.at+32,ss)
  for off in (0x10,0x12,0x36):put('<H',m.at+off,n)
 elif li!=0:
  # Specific alternative low-group single geometry uses source bound.
  b=m and A.sp(m.at+24);C.sys[b:b+32]=struct.pack('<8f',*boxrecords[0])
n=sum(row2);nl=len(groups);assert 4*n<=65535 and len(digests)==n
d0=blob(16*n,b''.join(densities));d2=blob(4*nl,pairs(row2));d3=blob(4*n,pairs([1]*n));d4=blob(80*n,b''.join(tilted))
for row,x,count in ((0,d0,4*n),(2,d2,nl),(3,d3,n),(4,d4,n)):
 off=ae+16*row;ptr(off,x);put('<HH',off+8,count,count)
lo=np.min(np.array(rootlo),axis=0);hi=np.max(np.array(roothi),axis=0);ctr=(lo+hi)/2
rad=max(max(rootrad),np.linalg.norm(hi-lo)/2)+.00001
put('<4f',ad.at+32,*ctr,rad);put('<3f',ad.at+48,*lo);put('<3f',ad.at+64,*hi)
assert len(C.sys)%16==0 and len(C.sys)<65536
C.gfx.extend(bytes((-len(C.gfx))%16))
# Native official low-level packer; preserve unchanged declared payload and sizes.
repacker=LAB/'NativeGeometryRepack.exe';out=subprocess.run([str(repacker)],input=struct.pack('<II',len(C.sys),n)+bytes(C.sys+C.gfx),capture_output=True,timeout=300,creationflags=0x08000000)
assert out.returncode==0,(out.returncode,out.stderr)
vnew=struct.unpack_from('<I',out.stdout)[0];P=zdr.Resource(out.stdout[4:],vnew)
dd=zdr.Drawable(P,sd.read_pg_dictionary(P)[0][1]);de,drs=rows(P,dd)
assert [len(x or []) for x in dd.lods]==[len(x or []) for x in ad.lods]
assert dd.shader_names==ad.shader_names and P.sys[ash:ash+64]==A.sys[ash:ash+64] and struct.pack('<Q',KEY) in P.sys
assert [x[1] for x in drs]==[4*n,nl,nl,n,n]
assert P.sys[drs[1][0]:drs[1][0]+4*nl]==pairs([1]*nl)
assert P.sys[drs[2][0]:drs[2][0]+4*nl]==pairs(row2)
assert P.sys[drs[3][0]:drs[3][0]+4*n]==pairs([1]*n)
assert P.sys[drs[0][0]:drs[0][0]+16*n]==b''.join(densities)
assert P.sys[drs[4][0]:drs[4][0]+80*n]==b''.join(tilted)
retained=[];ranges=[];j=0
for li,gg in groups:
 m=dd.lods[li][0];assert m.shaders==[0]*len(gg) and len(m.geometries)==len(gg)
 assert zdr.u16(P.sys,m.at+0x10)==zdr.u16(P.sys,m.at+0x12)==zdr.u16(P.sys,m.at+0x36)==len(gg)
 for gi,(g,src) in enumerate(zip(m.geometries,gg)):
  check,pos=geometry(P,dd,m,g);exp=src['info']
  assert all(check[k]==exp[k] for k in check if k!='ranges'),(li,gi)
  q=P.sp(m.at+24)+(32*(gi+1) if len(gg)>1 else 0)
  box=np.array(struct.unpack_from('<8f',P.sys,q));assert np.all(pos>=box[:3]-.0002) and np.all(pos<=box[4:7]+.0002)
  t=np.array(struct.unpack_from('<20f',tilted[j]));axes=t[8:].reshape(3,4)[:,:3]
  modelpos=pos@axes.T;assert np.all(modelpos>=t[:3]-.0002) and np.all(modelpos<=t[4:7]+.0002)
  ranges+=check['ranges'];retained.append({'lod':li,'geometry':gi,'source_file':src['path'],'source_lod':src['src_lod'],**check});j+=1
assert j==n
ranges=sorted(ranges);assert all(a[1]<=b[0] for a,b in zip(ranges,ranges[1:])) and all(0<=a<b<=len(P.gfx) for a,b in ranges)
root=np.concatenate(poses)+[0,0,1];center=np.array(struct.unpack_from('<3f',P.sys,dd.at+32))
assert np.all(root>=np.array(dd.bmin)-.0002) and np.all(root<=np.array(dd.bmax)+.0002) and np.linalg.norm(root-center,axis=1).max()<=dd.radius+.0002
page=P.sp(8);assert page is not None and P.sys[page+8]==1 and P.sys[page+9]==int(bool(len(P.gfx)&0x7fff0000))+int(bool(len(P.gfx)&0xfff0))
total=16+len(P.sys)+len(P.gfx);assert total<=64*1024*1024 and len(P.gfx)%16==0
# Public OpenRage addressed reader independently compares full semantic material
# and texture, RT masks/buckets/counts and unique digestion across all exact inputs.
readback=subprocess.run([str(LAB/'openrage-aggregate-readback.exe'),*args],input=struct.pack('<I',len(P.sys))+bytes(P.sys+P.gfx),capture_output=True,timeout=300,creationflags=0x08000000)
assert readback.returncode==0,(readback.returncode,readback.stdout,readback.stderr)
for path,sha in pins.items():assert SHA(Path(path).read_bytes())==sha
if len(sys.argv)==3:
 print(json.dumps({'scope':'Actual native unchanged shared-picture aggregate, in-memory only; no install or renderer certification','suffix':PLAN['output_suffix'],'source_plan_sha256':SHA(Path(sys.argv[1]).read_bytes()),'assembly_spec_sha256':SHA(Path(sys.argv[2]).read_bytes()),'native_build_receipt_sha256':SPEC['native_receipt_sha256'],'palette_count':PALETTE_COUNT,'input_originals_exact_before_after':pins,'groups_per_lod':row2,'geometries':retained,'density_words_exact_unchanged':True,'all_five_extension_ranges_verified':True,'all_bounds_and_skin_exact':True,'same_shared_native_picture_key':hex(KEY),'same_pool_sha256':POOL,'same_ordered_palette_sha256':PALETTE,'aggregate_serialized_size_bytes':total,'system_bytes':len(P.sys),'graphics_bytes':len(P.gfx),'page_map_counts':[P.sys[page+8],P.sys[page+9]],'decoded_payload_sha256':SHA(bytes(P.sys+P.gfx)),'no_physical_alias':True,'openrage_readback':readback.stdout.decode().splitlines(),'native_asset_written':False,'runtime_untested':True,'high_level_official_kit_guard_not_changed':True,'density_meaning_on_runtime_not_certified':True},indent=2))
 sys.exit(0)
# Explicit parent-authorized private serialization after ALL prior in-memory gates.
# Independent reviewer receives the written artifact; no game/runner/profile changes.
from rhash import joaat,mm3_64
proof_file=Path(sys.argv[3]); prior=json.loads(proof_file.read_text(encoding='utf-8-sig'))
expected_sha=prior['decoded_payload_sha256']
assert prior['source_plan_sha256']==SHA(Path(sys.argv[1]).read_bytes()) and prior['assembly_spec_sha256']==SHA(Path(sys.argv[2]).read_bytes()) and expected_sha==SHA(bytes(P.sys+P.gfx))
assert prior['aggregate_serialized_size_bytes']==total and prior['same_pool_sha256']==POOL and prior['groups_per_lod']==row2
dest=Path(sys.argv[4]).resolve(); token=sys.argv[5]
assert token.startswith('gp') and len(token)==10 and all(c in '0123456789abcdef' for c in token[2:])
assert dest==p.resolve()/'package'
kit=dest/f'additem-{token}';assert kit.is_dir()
source_stem=Path(base['path']).stem.removesuffix('+hi').removesuffix('+lo')
newname=f'modmee_imp_{token}_m_full'; newsuffix=PLAN['output_suffix'];oldkey=joaat(source_stem);newkey=joaat(newname)
assert oldkey!=newkey and sd.read_pg_dictionary(P)==[(oldkey,dd.at)]
oldbytes=bytes(P.sys); pattern=struct.pack('<I',oldkey)
hits=[i for i in range(len(P.sys)-3) if P.sys[i:i+4]==pattern];assert len(hits)==1
at=hits[0];assert at==P.sp(0x20)
struct.pack_into('<I',P.sys,at,newkey)
assert sd.read_pg_dictionary(P)==[(newkey,dd.at)]
assert all(at<=i<at+4 for i,(a,b) in enumerate(zip(oldbytes,P.sys)) if a!=b)
assert SHA(bytes(P.gfx))==SHA(out.stdout[4+len(P.sys):])
# Public addressed rekey readback (unchanged semantic fields and unique RT digests).
rekeyed=subprocess.run([str(LAB/'openrage-aggregate-readback.exe'),*args],input=struct.pack('<I',len(P.sys))+bytes(P.sys+P.gfx),capture_output=True,timeout=300,creationflags=0x08000000)
assert rekeyed.returncode==0 and rekeyed.stdout==readback.stdout,(rekeyed.returncode,rekeyed.stdout,rekeyed.stderr)
hdr=struct.pack('<4I',0x38435352,0x1fb1,len(P.sys)|0xb,len(P.gfx)|1)
serialized=hdr+bytes(P.sys+P.gfx);assert len(serialized)==total and total<=64*1024*1024
name=newname+newsuffix;path=kit/(name+'.zdd')
assert not path.exists()
with path.open('xb') as f:f.write(serialized)
assert SHA(path.read_bytes())==SHA(serialized)
print(json.dumps({'file':name+'.zdd','sha256':SHA(serialized),'bytes':len(serialized),'header':hdr.hex(),'joaat_at':16+at,'new_dictionary_hash':f'{newkey:08x}','source_dictionary_hash':f'{oldkey:08x}','proof_sha_before_rekey':expected_sha,'decoded_payload_sha_after_rekey':SHA(bytes(P.sys+P.gfx)),'only_unique_dictionary_code_changed':True,'public_addressed_readback':True}))

