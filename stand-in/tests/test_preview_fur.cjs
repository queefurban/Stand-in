// Offline: the hair maker of the 3D view on a made-up body. No window, no graphics card.
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const load=()=>import('data:text/javascript;base64,'+Buffer.from(fs.readFileSync(path.join(__dirname,'../ui/fur-worker.js'),'utf8')).toString('base64'));
// a tube of 1.5 m, 0.2 m wide, and if wanted a wider tube around it (clothes)
function skin(coat){
  const P=[],N=[],UV=[],T=[],part=[],tube=(r,p)=>{const a=P.length/3,U=40,V=60;for(let v=0;v<=V;v++)for(let u=0;u<U;u++){const w=u/U*2*Math.PI;P.push(r*Math.cos(w),v/V*1.5,r*Math.sin(w));N.push(Math.cos(w),0,Math.sin(w));UV.push(u/U,v/V);}
    for(let v=0;v<V;v++)for(let u=0;u<U;u++){const i=a+v*U+u,j=a+v*U+(u+1)%U;T.push(i,i+U,j,j,i+U,j+U);part.push(p,p);}};
  tube(.2,0);if(coat)tube(.26,1);
  const n=P.length/3,m=T.length/3,J=new Uint32Array(n*4),W=new Float32Array(n*4);for(let i=0;i<n;i++)W[i*4]=1;
  const id=new Float32Array(16);for(let i=0;i<4;i++)id[i*5]=1;const z=()=>new Uint8Array(1);
  return {P:new Float32Array(P),N:new Float32Array(N),UV:new Float32Array(UV),T:new Uint32Array(T),J,W,part:new Uint16Array(part),mesh:new Uint16Array(m),meshAt:new Uint16Array(n),scale:1,
    parts:[{id:'0.0',kind:'fur'},{id:'1.0',kind:'gear'}],meshes:[{inverse:id,firstJoint:0,color:null,tint:[1,.5,0],glow:null,glowTint:[0,0,0],keys:[],reach:.3}],
    joints:{dir:new Float32Array([0,-1,0]),len:new Float32Array([.02]),group:z(),head:z(),foot:z(),eye:z(),swing:z(),bare:z(),whisk:z()},up:[0,1,0],ahead:[0,0,1],head:[0,1.4,0],eye:null,nose:[0,9,0],palms:[]};
}
const F=(x={})=>({amount:100,length:1,width:1,lift:1,messy:1,face:1,body:1,limbs:1,tail:1,parts:{'0.0':1},hidden:[],...x});
async function make(coat){const w=await load(),s=w.prepare(skin(coat));s.cut=new Uint8Array(s.m);s.cutName='';return [w,s];}
const out=(h)=>{let a=0,l=0;for(let i=0;i<h.hairs;i++){const o=i*9,p=h.pos,x=(p[o]+p[o+3])/2,z=(p[o+2]+p[o+5])/2;a+=Math.hypot(p[o+6],p[o+8])-Math.hypot(x,z);l+=Math.hypot(p[o+6]-x,p[o+7]-(p[o+1]+p[o+4])/2,p[o+8]-z);}return [a/h.hairs,l/h.hairs];};
test('full coat: the promised amount, rooted on the skin, lying down, the same every time',async()=>{
  const [w,s]=await make(),a=w.grow(s,F()),b=w.grow(s,F());assert.equal(a.hairs,296000);assert.deepEqual(a.meshes[0].pos,b.meshes[0].pos);
  const p=a.meshes[0].pos;for(let i=0;i<p.length;i+=9){const r=Math.hypot((p[i]+p[i+3])/2,(p[i+2]+p[i+5])/2);assert.ok(r>.1985&&r<.2001);}
  let down=0;for(let i=0;i<p.length;i+=9)down+=p[i+7]<p[i+1];assert.ok(down/a.hairs>.99);assert.ok(p.every(Number.isFinite));
  assert.deepEqual([...a.meshes[0].col.slice(0,3)],[255,127,0]);
});
test('every slider changes the hairs in its own way',async()=>{
  const [w,s]=await make(),g=(x)=>w.grow(s,F(x)),base=out(g().meshes[0]);
  assert.ok(out(g({lift:1.6}).meshes[0])[0]>base[0]*1.2);assert.ok(out(g({lift:.4}).meshes[0])[0]<base[0]*.6);assert.ok(out(g({length:1.5}).meshes[0])[1]>base[1]*1.4);
  assert.equal(g({amount:50}).hairs,148000);assert.equal(g({parts:{}}).hairs,0);assert.equal(g({hidden:[0]}).hairs,0);
  assert.notDeepEqual(g({messy:2}).meshes[0].pos,g().meshes[0].pos);
});
test('nothing under clothes, unless they are hidden; cut pieces lose their hair',async()=>{
  const [w,s]=await make(true),under=w.grow(s,F()),free=w.grow(s,F({hidden:[1]}));assert.equal(free.hairs,296000);assert.ok(under.hairs<free.hairs*.75,String(under.area));
  s.cut.fill(1,0,s.m/4);s.cutName='x';const p=w.grow(s,F({hidden:[1]})).meshes[0].pos;for(let i=0;i<p.length;i+=9)assert.ok(p[i+1]>.74);
});

test('the ruff only lengthens the neck',async()=>{
  const w=await load(),k=skin();k.joints.neck=new Uint8Array([1]);const s=w.prepare(k);s.cut=new Uint8Array(s.m);s.cutName='';
  const l=(x)=>out(w.grow(s,F(x)).meshes[0])[1],off=l({ruff:0});assert.ok(l({ruff:1})>off+.004&&l({ruff:1})<off+.0062);assert.ok(l({ruff:2})>off+.008);
  const [w2,s2]=await make();assert.deepEqual(w2.grow(s2,F({ruff:0})).meshes[0].pos,w2.grow(s2,F({ruff:2})).meshes[0].pos);
});
