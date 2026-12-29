const {test,before}=require('node:test'), assert=require('node:assert/strict');
const fs=require('node:fs'), path=require('node:path');
const ui=path.join(__dirname,'..','ui'), read=f=>fs.readFileSync(path.join(ui,f),'utf8');
const uri=s=>'data:text/javascript;base64,'+Buffer.from(s).toString('base64');
let T,ExpressionPreview,empty;
before(async()=>{
  const u=uri(read('vendor/three.module.min.js'));
  T=await import(u);
  const m=await import(uri(read('preview-expression.js').replace("from 'three'","from "+JSON.stringify(u))));
  ExpressionPreview=m.ExpressionPreview;empty=m.emptyExpressionCapabilities;
});
function fixture(back=false){
  const root=new T.Group(), g=new T.BufferGeometry();g.setAttribute('position',new T.Float32BufferAttribute([0,0,0],3));
  g.morphAttributes.position=[
    new T.Float32BufferAttribute([0,.03,0],3),
    new T.Float32BufferAttribute([0,-.04,0],3),
    new T.Float32BufferAttribute([0,0,0],3), // zero-fill for other primitive
  ];g.morphTargetsRelative=true;
  const m=new T.Mesh(g,new T.MeshStandardMaterial());root.add(m);
  const spine=new T.Bone(), head=new T.Bone(), hips=new T.Bone(), hand=new T.Bone(), ear=new T.Bone(), tail=new T.Bone(), wing=new T.Bone(), edge=new T.Bone();
  root.add(hips,spine,head,hand);head.add(ear);hips.add(tail);(back?spine:hand).add(wing);wing.add(edge);
  ear.position.set(.07,1.55,0);tail.position.set(0,.8,-.1);wing.position.set(.1,1.3,-.05);edge.position.set(.2,.02,-.1);
  const nodes=new Map([['1',spine],['2',head],['3',hips],['4',hand],['5',ear],['6',tail],['7',wing],['8',edge]]);
  const info={found:{wings:back?'back':'wrist'},chains:[
    {id:'5',kind:1,joints:1,how:'file'}, {id:'6',kind:0,joints:3,how:'file'},{id:'7',kind:4,joints:2,how:'file'},
  ]};
  const gltf={parser:{json:{asset:{extras:{standinHumanoid:{spine:1,head:2,hips:3,leftHand:4}}},
    meshes:[{extras:{standinExpressions:{happy:[[0,0.8]],VisOpen:[[1,1]],sad:[[2,1]]},standinExpressionKinds:{happy:'clip',sad:'components'}}}]},
    associations:new Map([[m,{meshes:0,primitives:0}]])}};
  root.updateMatrixWorld(true);
  return {p:new ExpressionPreview(gltf,[m],nodes,root,1.7),m,ear,tail,wing,info};
}
test('actual nonzero source morph binds only, per preset capabilities, no fabricated mood face',()=>{
  const {p,info}=fixture();
  const c=p.caps(info,{},{});
  assert.equal(c.byPreset.happy.face,true);assert.equal(c.byPreset.sad.face,false);assert.equal(c.faceKinds.happy,'clip');assert.equal(c.faceKinds.sad,undefined);
  assert.equal(c.byPreset.talk.mouth,true);assert.equal(c.byPreset.happy.ears,true);
  assert.equal(c.byPreset.happy.wings,false);assert.equal(c.presets.sad,true);
  assert.equal(p.caps(info,{5:{as:'still'}},{tail_mood:false}).byPreset.sad.tail,false);
  assert.equal(p.caps(info,{},{springs:false}).presets.sad,false);
  assert.equal(empty().available,false);assert.equal(empty().presets.talk,false);
});
test('preview intensity, neutral restoration and non-compounding mapped bone pose',()=>{
  const {p,info,m,ear,tail}=fixture(), e=ear.quaternion.clone(), t=tail.quaternion.clone();
  p.set('happy',{face:1,ears:1,tail:1},info,{},{});p.step(0);
  assert.equal(m.morphTargetInfluences[0],.8);
  assert.ok(ear.quaternion.angleTo(e)>0.05&&tail.quaternion.angleTo(t)>0.05);
  const q=ear.quaternion.clone();p.step(0);assert.ok(ear.quaternion.angleTo(q)<1e-6);
  p.set('happy',{face:1.5,ears:0,tail:0},info,{},{});p.step(100);
  assert.ok(Math.abs(m.morphTargetInfluences[0]-1.2)<1e-6);
  assert.ok(ear.quaternion.angleTo(e)<1e-6&&tail.quaternion.angleTo(t)<1e-6);
  p.set('neutral',{},info,{},{});assert.deepEqual(m.morphTargetInfluences,[0,0,0]);
  p.set('talk',{mouth:.5},info,{},{});
  assert.ok(m.morphTargetInfluences[1]>.45&&m.morphTargetInfluences[1]<=.5);
  p.set('neutral',{},info,{},{});assert.deepEqual(m.morphTargetInfluences,[0,0,0]);
});
test('only spine-rooted independent wings get bounded mood effort, never hand/cloth',()=>{
  const arm=fixture(false), back=fixture(true);
  const q=arm.wing.quaternion.clone();
  arm.p.set('happy',{wings:1.5},arm.info,{},{});arm.p.step(100);
  assert.ok(arm.wing.quaternion.angleTo(q)<1e-6);
  assert.equal(back.p.caps(back.info,{},{}).byPreset.happy.wings,true);
  assert.equal(back.p.caps(back.info,{},{}).byPreset.angry.wings,false);
  const rest=back.wing.quaternion.clone();
  back.p.set('surprised',{wings:1.5},back.info,{},{});back.p.step(100);
  assert.ok(back.wing.quaternion.angleTo(rest)>0.05&&back.wing.quaternion.angleTo(rest)<=12.001*Math.PI/180);
  back.p.set('neutral',{},back.info,{},{});assert.ok(back.wing.quaternion.angleTo(rest)<1e-6);
});


test('loop eases through neutral and selected emotion, pause freezes, resume and gain drags preserve elapsed',()=>{
  const {p,info,m,ear,tail}=fixture(), e=ear.quaternion.clone(), t=tail.quaternion.clone();
  p.set('happy',{face:1,ears:1,tail:1},info,{},{});
  assert.equal(p.isPlaying(),false);assert.ok(m.morphTargetInfluences[0]>.79);
  assert.equal(p.setPlaying(true),true);
  const mouth=[],earAngles=[],tailAngles=[];
  // Dense simulated 60Hz playback crosses the full six-second loop.
  for(let k=0;k<400;k++){assert.equal(p.step(k*1000/60),true);
    mouth.push(m.morphTargetInfluences[0]);earAngles.push(ear.quaternion.angleTo(e));tailAngles.push(tail.quaternion.angleTo(t));}
  assert.ok(Math.min(...mouth)<1e-7&&Math.max(...mouth)>.79);
  assert.ok(Math.min(...earAngles)<1e-6&&Math.max(...earAngles)>.12);
  assert.ok(Math.min(...tailAngles)<1e-6&&Math.max(...tailAngles)>.25);
  const heldTime=p.state.elapsed, held=tail.quaternion.clone(), face=m.morphTargetInfluences[0];
  assert.equal(p.setPlaying(false),false);assert.equal(p.step(10e6),false);
  assert.equal(p.state.elapsed,heldTime);assert.ok(tail.quaternion.angleTo(held)<1e-6);assert.equal(m.morphTargetInfluences[0],face);
  p.set('happy',{face:1.5,ears:1,tail:1},info,{},{});
  assert.equal(p.state.elapsed,heldTime);assert.equal(p.isPlaying(),false);assert.ok(tail.quaternion.angleTo(held)<1e-6);
  p.setPlaying(true);p.step(20e6);assert.equal(p.state.elapsed,heldTime);
  p.step(20e6+16);assert.ok(p.state.elapsed>heldTime);
  p.set('happy',{face:0,ears:0,tail:0},info,{},{});
  assert.equal(p.isPlaying(),false);assert.equal(p.step(21e6),false);assert.equal(m.morphTargetInfluences[0],0);
  assert.ok(ear.quaternion.angleTo(e)<1e-6&&tail.quaternion.angleTo(t)<1e-6);
});
test('motion-envelope samples retain exact current paused or playing pose, including actual viseme pulses',()=>{
  const {p,info,m,ear,tail}=fixture();
  for(const preset of ['happy','talk']){
    p.set(preset,{face:1,ears:1,tail:1,mouth:1},info,{},{});p.setPlaying(true);p.step(33);p.step(99);
    const time=p.state.elapsed,q=ear.quaternion.clone(),r=tail.quaternion.clone(),w=m.morphTargetInfluences.slice();
    let n=0,seen=false;p.sampleMotion(()=>{n++;seen ||= m.morphTargetInfluences.some(x=>x>.2)});
    assert.ok(n>=2&&seen);assert.equal(p.state.elapsed,time);assert.equal(p.isPlaying(),true);
    assert.ok(ear.quaternion.angleTo(q)<1e-6&&tail.quaternion.angleTo(r)<1e-6);
    assert.deepEqual(m.morphTargetInfluences,w);p.step(1000);assert.equal(p.state.elapsed,time);
  }
});

test('weighted real main tail chain bends and lags by arc; small fin branches inherit but do not animate independently',()=>{
  const {p,info,tail}=fixture();
  const chain=[tail], branch=new T.Bone();branch.position.set(.06,0,0);tail.add(branch);
  // Same authored root, eleven actual serial joints, uneven and curved;
  // attach separate short fin branches to emulate Canine topology.
  for(let i=1;i<11;i++) {
    const b=new T.Bone();
    b.position.set(i%3===0 ? .025 : 0,-.013*i,-(.07+.007*i));chain.at(-1).add(b);chain.push(b);p.nodes.set(String(10+i),b);
  }
  p.nodes.set('90',branch);const ids=['6',...chain.slice(1).map((_,i)=>String(11+i))];
  const c={id:'6',kind:0,joints:11,joint_nodes:ids.map(Number),how:'file',bones:[...ids.map(Number),90],size:1.1};
  const input={...info,chains:[c,{id:'90',kind:0,joints:1,how:'file',size:.04}]};
  p.set('happy',{face:0,ears:0,tail:1.5},input,{},{});
  assert.equal(p.caps(input,{},{}).tailJoints,11);
  const seq=p.state.roots.tail[0].chain;
  assert.equal(seq.length,11);assert.ok(seq.every((x,i)=>x.b===chain[i]));
  p.restoreBones();const base=chain.map(b=>b.quaternion.clone()), fin=branch.quaternion.clone();
  const peak=seq.map(()=>({angle:-99,t:-1})), max=seq.map(()=>0);
  for(let k=0;k<180;k++){
    const time=2.3+k*.005;
    p.renderAt(time);
    for(let i=0;i<11;i++){
      const d=base[i].clone().invert().multiply(chain[i].quaternion);
      const signed=2*Math.atan2(new T.Vector3(d.x,d.y,d.z).dot(seq[i].localWag),d.w);
      if(signed>peak[i].angle)peak[i]={angle:signed,t:time};
      max[i]=Math.max(max[i],Math.abs(signed));
    }
    assert.ok(branch.quaternion.angleTo(fin)<1e-6);
  }
  assert.ok(max.every(a=>a>.015&&a<24.01*Math.PI/180));
  assert.ok(peak[10].t-peak[0].t>.075,'distal joint lags root');
  p.set('neutral',{},input,{},{});assert.ok(chain.every((b,i)=>b.quaternion.angleTo(base[i])<1e-6));
  // Old summary metadata: still traverse actual mapped hierarchy, exclude
  // the independent fin root rather than losing the whole main chain.
  const old={...input,chains:input.chains.map(x=>{const y={...x};delete y.joint_nodes;return y;})};
  assert.equal(p.caps(old,{},{}).tailJoints,11);
});

test('verified true single tails, two independent tails, and substantial forked branches work without fin double-driving',()=>{
  const {p,info,tail}=fixture();
  const one={...info,chains:[{id:'6',kind:0,joints:1,joint_nodes:[6],size:.075,how:'file'}]};
  assert.equal(p.caps(one,{},{}).tailJoints,1);
  p.set('happy',{tail:1.5},one,{},{});assert.ok(tail.quaternion.angleTo(new T.Quaternion())>.04);
  p.set('neutral',{},one,{},{});
  function add(parent,id,pos){const b=new T.Bone();b.position.set(...pos);parent.add(b);p.nodes.set(String(id),b);return b;}
  const t2=add(tail,11,[0,0,-.2]),t3=add(t2,12,[0,-.1,-.21]);
  const second=add(tail.parent,20,[.19,.8,-.1]),s2=add(second,21,[.02,.08,-.22]),s3=add(s2,22,[.02,0,-.2]);
  const fork=add(t2,30,[.07,0,-.12]),forkEnd=add(fork,31,[.09,0,-.25]);
  const tiny=add(t3,40,[.045,0,-.02]),tiny2=add(tiny,41,[.03,0,-.02]),tiny3=add(tiny2,42,[.02,0,-.015]);
  const chains=[{id:'6',kind:0,joints:3,joint_nodes:[6,11,12],size:.6,how:'file'},
    {id:'20',kind:0,joints:3,joint_nodes:[20,21,22],size:.57,how:'file'},
    {id:'30',kind:0,joints:2,joint_nodes:[30,31],size:.33,how:'file'},
    {id:'40',kind:0,joints:3,joint_nodes:[40,41,42],size:.045,how:'file'}];
  const many={...info,chains};
  p.set('happy',{tail:1.5},many,{},{});
  assert.equal(p.caps(many,{},{}).tailJoints,8);
  const rt=p.state.roots.tail;
  assert.equal(rt.length,3);assert.equal(rt.filter(x=>x.branch).length,1);
  assert.equal(new Set(rt.flatMap(x=>x.chain.map(y=>y.b))).size,8);
  const br=rt.find(x=>x.branch);
  assert.ok(br.b===fork&&br.budget<1&&br.offset>rt[0].offset);
  assert.ok(rt[0].offset!==rt[1].offset);
  p.renderAt(2.2);
  assert.ok( [tail,t2,t3,second,s2,s3,fork,forkEnd].every(b=>b.quaternion.angleTo(new T.Quaternion())>.01));
  assert.ok([tiny,tiny2,tiny3].every(b=>b.quaternion.angleTo(new T.Quaternion())<1e-6));
  p.set('neutral',{},many,{},{});
  assert.ok([tail,t2,t3,second,s2,s3,fork,forkEnd].every(b=>b.quaternion.angleTo(new T.Quaternion())<1e-6));
});
