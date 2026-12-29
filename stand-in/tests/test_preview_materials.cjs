// Isolated renderer contract tests: uses the bundled Three, no browser, game,
// avatar library, network or writes. Browser pixel tests cover shader output.
const {test,before}=require('node:test'), assert=require('node:assert/strict');
const fs=require('node:fs'), path=require('node:path');
const ui=path.join(__dirname,'..','ui'), read=f=>fs.readFileSync(path.join(ui,f),'utf8');
const uri=s=>'data:text/javascript;base64,'+Buffer.from(s).toString('base64');
let T,mod,Stage,ExpressionPreview;
before(async()=>{
  const tu=uri(read('vendor/three.module.min.js'));
  T=await import(tu);
  const mu=uri(read('preview-material.js').replace("from 'three'","from "+JSON.stringify(tu)));
  mod=await import(mu);
  const ep=uri(read('preview-expression.js').replace("from 'three'","from "+JSON.stringify(tu)));
  ({ExpressionPreview}=await import(ep));
  const stage=read('stage.js').replace("from 'three'","from "+JSON.stringify(tu))
    .replace("from '/ui/preview-material.js'","from "+JSON.stringify(mu))
    .replace("from '/ui/preview-expression.js'","from "+JSON.stringify(ep))
    .replace(/^import \{ (?:OrbitControls|GLTFLoader) \}.*$/gm,'');
  ({Stage}=await import(uri(stage)));
});
function fixture(){
  const m=new T.MeshStandardMaterial(), g=new T.BufferGeometry();
  g.setAttribute('uv',new T.Float32BufferAttribute([0,0],2));m.normalMap=new T.Texture();
  const o=new T.Mesh(g,m);
  o.userData={mat:4,part:'body',baseColor:new T.Color(.25,.5,.75),
    glow0:{map:new T.Texture(),color:new T.Color(.6,.2,0)},preview:mod.tuneMaterial(m),normalBase:new T.Vector2(2,-2)};
  const s=Object.assign(Object.create(Stage.prototype),{model:new T.Group(),meshes:[o],hidden:new Set(),cut:{},flags:{},sky:{},sun:{},back:{},kind:'source',draw(){},sourceNormalStrength:1});
  return {s,o,m,u:o.userData.preview};
}
test('normal source keeps limited author scale and draft separately; comparison is reversible',()=>{
  const {s,o,u}=fixture();
  for(const v of [0,.35,.5,1,2]){
    s.normalStrength(v); assert.equal(u.siStrength.value,v);assert.deepEqual(u.siBase.value.toArray(),[2,-2]);
    s.set('authoredNormals',true);assert.equal(u.siStrength.value,1);
    s.set('authoredNormals',false);assert.equal(u.siStrength.value,v);
  }
  assert.equal(s.hasNormalMaps(),true);s.hidden.add('body');s.apply();assert.equal(s.hasNormalMaps(),false);
  s.hidden.clear();s.apply();o.material.normalMap.channel=1;assert.equal(s.hasNormalMaps(),false);
});
test('uses atlas green, not metalness; built settings stay frozen',()=>{
  const {s,m}=fixture();
  for(const [name,n] of Object.entries({matte:232,normal:206,satin:165,shiny:120,wet:92})) {
    s.shine(4,name);assert.equal(m.roughness,n/255);assert.equal(m.metalness,0);
  }
  s.kind='build';s.shine(4,'matte');s.set('glow',false);assert.equal(m.roughness,92/255);
  assert.equal(m.emissiveIntensity,.25);
});
test('global emission off preserves chosen map; range/power reuse original texel source',()=>{
  const {s,o,m,u}=fixture();m.map=new T.Texture();
  s.glow(4,{how:'color',colors:['#ff0000'],range:.5,power:2});
  assert.equal(m.emissiveMap,m.map);assert.deepEqual(m.emissive.toArray(),[.5,1,1.5]);assert.equal(u.siMask.value,1);
  const version=m.version;
  for (const r of [.3,.5,.7]) {
    s.glow(4,{how:'color',colors:['#ff0000'],range:r,power:.4});
    assert.equal(u.siReach.value,r);assert.equal(m.emissiveMap,m.map);assert.equal(m.version,version);
  }
  s.set('glow',false);assert.equal(u.siExposure.value,0);
  s.set('glow',true);s.set('night',true);assert.equal(u.siExposure.value,1.6);
  s.glow(4,null);assert.equal(m.emissiveMap,o.userData.glow0.map);assert.equal(u.siMask.value,0);
  assert.deepEqual(m.emissive.toArray(),[.6,.2,0]);
  const shader={uniforms:{},fragmentShader:'#include <normal_fragment_maps>\n#include <emissivemap_fragment>'};
  m.onBeforeCompile(shader);assert.match(shader.fragmentShader,/siLimit\(siLimit\(mapN.xy \* siBase\)/);
  assert.match(shader.fragmentShader,/sqrt\(max\(0., 1. - dot\(mapN.xy, mapN.xy\)\)\)/);
  assert.equal(shader.uniforms.siStrength,u.siStrength);
});
test('converter X tilt uses mapped outer roots, not name guesses, and reset restores rest pose',()=>{
  const {s}=fixture(), parent=new T.Bone(), root=new T.Bone(), kid=new T.Bone();
  s.model.add(parent);parent.add(root);root.add(kid);parent.rotation.y=.9;root.rotation.z=.3;
  const orig=root.quaternion.clone(), world=root.getWorldQuaternion(new T.Quaternion());
  s.posed=new Map();s.previewNodes=new Map([['6',root],['7',kid]]);
  const c=['6','7'].map(id=>({id,kind:0,how:'file'}));
  const axis=new T.Vector3(1,0,0), expected=new T.Quaternion().setFromAxisAngle(axis,Math.PI/4).multiply(world);
  for(let i=0;i<3;i++){
    assert.deepEqual(s.poseDraft(c,{}, {tail_angle:45}),{tail:true,ears:false});
    assert.ok(root.getWorldQuaternion(new T.Quaternion()).angleTo(expected)<1e-6);
    assert.equal(kid.quaternion.w,1);
  }
  s.poseDraft(c,{6:{as:'still'},7:{as:'still'}}, {tail_angle:45});assert.equal(root.quaternion.angleTo(orig)<1e-6,true);
  const res=s.poseDraft([{id:'6',kind:1,how:'auto'}],{}, {auto_swing:false});assert.equal(res.ears,false);
});
test('reads current and legacy converted RGBA roughness without sRGB conversion or vertical flip; rejects corrupt sizes',async()=>{
  const prev=global.fetch;
  try{
    const a=new ArrayBuffer(8+1024*1024*4),v=new DataView(a);v.setUint32(0,1024,true);v.setUint32(4,1024,true);
    new Uint8Array(a)[9]=92;global.fetch=async()=>({ok:true,arrayBuffer:async()=>a});
    const t=await mod.readSurface('/standin-fixture');assert.equal(t.image.data[1],92);assert.equal(t.colorSpace,T.NoColorSpace);assert.equal(t.flipY,false);
    const old=new ArrayBuffer(8+256*256*4), header=new DataView(old); header.setUint32(0,256,true);header.setUint32(4,256,true);
    global.fetch=async()=>({ok:true,arrayBuffer:async()=>old});assert.equal((await mod.readSurface('/old')).image.width,256);
    global.fetch=async()=>({ok:true,arrayBuffer:async()=>a});
    v.setUint32(4,2048,true);await assert.rejects(()=>mod.readSurface('/standin-fixture'),/Invalid/);
  }finally{global.fetch=prev;}
});

test('reset fits both tall/narrow and extra-wide/deep wing bounds without changing draft controls',()=>{
  const s=Object.assign(Object.create(Stage.prototype),{
    model:new T.Group(),height:2,draw(){},cam:new T.PerspectiveCamera(30,1,.01,100),
    ctl:{target:new T.Vector3(),update(){s.cam.lookAt(this.target);s.cam.updateMatrixWorld(true);}},
  });
  for (const aspect of [.4,.8,1.6,2.7]) for(const width of [.6,5,8]) {
    s.cam.aspect=aspect;
    const box=new T.Box3(new T.Vector3(-width/2,0,-1.2),new T.Vector3(width/2,2,.8));
    assert.equal(s.resetView(box),true);
    for(const x of [box.min.x,box.max.x])
    for(const y of [box.min.y,box.max.y])
    for(const z of [box.min.z,box.max.z]){
      const v=new T.Vector3(x,y,z).project(s.cam);
      assert.ok(Math.abs(v.x)<=.85+1e-6, [aspect,width,'x',v.x]);
      assert.ok(Math.abs(v.y)<=.78+1e-6, [aspect,width,'y',v.y]);
      assert.ok(v.z>=-1 && v.z<=1);
    }
  }
});

test('full avatar one-shot camera fits real skinned wide body and long animated tail on narrow viewport',()=>{
  const root=new T.Group(), g=new T.BufferGeometry(), body=new T.Mesh(g,new T.MeshStandardMaterial());
  g.setAttribute('position',new T.Float32BufferAttribute([-2.5,0,.1,2.5,0,.1,0,2,.3],3));
  body.userData.points=3;root.add(body);
  const bone=new T.Bone(), child=new T.Bone();
  bone.position.set(0,.8,-.1);child.position.set(0,0,-1);bone.add(child);root.add(bone);
  const tg=new T.BufferGeometry();
  const verts=[-.12,.8,-.1,.12,.8,-.1,0,.8,-3.5];
  tg.setAttribute('position',new T.Float32BufferAttribute(verts,3));
  tg.setAttribute('skinIndex',new T.Uint16BufferAttribute([0,0,0,0,0,0,0,0,0,0,0,0],4));
  tg.setAttribute('skinWeight',new T.Float32BufferAttribute([1,0,0,0,1,0,0,0,1,0,0,0],4));
  const tail=new T.SkinnedMesh(tg,new T.MeshStandardMaterial());tail.userData.points=3;root.add(tail);
  root.updateMatrixWorld(true);tail.bind(new T.Skeleton([bone,child]));
  const p=new ExpressionPreview({parser:{json:{},associations:new Map()}},[body,tail],new Map([['1',bone],['2',child]]),root,2);
  p.set('happy',{tail:1.5}, {chains:[{id:'1',kind:0,joints:3,how:'file'}]}, {}, {});
  p.setPlaying(true);p.step(0);p.step(80);
  const s=Object.assign(Object.create(Stage.prototype),{
    model:root,kind:'source',height:2,meshes:[body,tail],expressionPreview:p,draw(){},cam:new T.PerspectiveCamera(30,.4,.01,100),
    ctl:{target:new T.Vector3(),update(){s.cam.lookAt(this.target);s.cam.updateMatrixWorld(true);}},
  });
  const elapsed=p.state.elapsed, held=bone.quaternion.clone();
  for(const a of [.4,.9,1.6]){
    s.cam.aspect=a;assert.equal(s.fullAvatarView(),true);
    assert.equal(p.state.elapsed,elapsed);assert.equal(p.isPlaying(),true);assert.ok(bone.quaternion.angleTo(held)<1e-6);
    const saved=s.cam.position.clone(), aim=s.ctl.target.clone();
    for(let k=0;k<=300;k++){
      p.renderAt(k/50);root.updateMatrixWorld(true);
      for(const o of [tail,body])for(let i=0;i<3;i++){
        const v=o.getVertexPosition(i,new T.Vector3()).applyMatrix4(o.matrixWorld).project(s.cam);
        assert.ok(Math.abs(v.x)<1&&Math.abs(v.y)<1&&v.z>=-1&&v.z<=1,[a,k,v.toArray()]);
      }
    }
    p.reapply();assert.deepEqual(s.cam.position.toArray(),saved.toArray());assert.deepEqual(s.ctl.target.toArray(),aim.toArray());
  }
});
