// Captured primary body replay. Local actor space; no game connection. No procedural fallback here.
import * as THREE from 'three';
const unit=new THREE.Vector3(1,1,1), Q=new THREE.Quaternion(), P=new THREE.Vector3(), Delta=new THREE.Matrix4(), Local=new THREE.Matrix4();
// Exact previously validated game bind calibration, per character (not a replacement/model fingerprint).
const captureBinds={jason:'0103de6ef84f8177911807844c7dce2704fcc6aff6233e73a721ce0e7e2429a3',lucia:'e0d73f2433d77b73c3851b93a02753995885806243caa4bb5557c9d13cfef0b5'};
const limits={frames:1000,joints:128,seconds:30,translation:20};
const fail=m=>{throw new Error(m);};
const hex=x=>typeof x==='string'&&/^[0-9a-f]{64}$/.test(x);
const nameOk=x=>typeof x==='string'&&/^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(x);
export function decodeClip(o,role){
  if(!o||o.magic!=='StandInGamePose'||o.version!==1||o.space!=='gltf-actor-bind-delta')fail('Not a supported Stand-In game recording.');
  if(!['jason','lucia'].includes(o.role)||o.role!==role)fail('This recording belongs to a different character. Choose the matching role.');
  if(o.provenance?.kind!=='local-game-capture'||!hex(o.provenance.sourceSha256)||!hex(o.provenance.bindSha256))fail('The capture is missing its source and bind-skeleton identities.');
  if(o.provenance.bindSha256!==captureBinds[role])fail('This recording uses an unverified bind calibration for that character.');
  const names=o.joints,t=o.times,f=o.frames,d=o.derivedJoints;
  if(!Array.isArray(names)||!names.length||names.length>limits.joints||!names.every(nameOk)||new Set(names).size!==names.length||!names.includes('Hips'))fail('Invalid or ambiguous capture joint table.');
  if(!Array.isArray(d)||!d.every(x=>names.includes(x))||new Set(d).size!==d.length)fail('Invalid derived-joint description.');
  if(!Array.isArray(t)||t.length<2||t.length>limits.frames||t[0]!==0||!t.every((x,i)=>Number.isFinite(x)&&x>=0&&x<=limits.seconds&&(!i||x>t[i-1])))fail('Recording timestamps must increase from zero and stay within 30 seconds.');
  if(!Array.isArray(f)||f.length!==t.length)fail('Recording frame count does not match its timestamps.');
  const data=new Float64Array(f.length*names.length*7);let ptr=0;
  for(const row of f){
    if(!Array.isArray(row)||row.length!==names.length)fail('A frame has the wrong number of joints.');
    for(const z of row){
      if(!Array.isArray(z)||z.length!==7||!z.every(Number.isFinite)||Math.abs(Math.hypot(...z.slice(0,4))-1)>.002||z.slice(4).some(x=>Math.abs(x)>limits.translation))fail('A recorded transform is not valid.');
      data.set(z,ptr);ptr+=7;
    }
  }
  const label=o.provenance.label;
  if(typeof label!=='string'||!label.trim()||label.length>180||/[\u0000-\u001f\u007f]/.test(label))fail('Invalid recording label.');
  return {names:[...names],derived:new Set(d),times:Float64Array.from(t),data,label,role,sourceSha256:o.provenance.sourceSha256,bindSha256:o.provenance.bindSha256};
}
export function sampleIndex(times,t){
  let lo=0,hi=times.length;
  while(lo<hi){const m=(lo+hi)>>>1;if(times[m]<=t)lo=m+1;else hi=m;}
  return Math.max(0,lo-1);
}
// The converted skin's IBMs, not source VRM bone rolls or current display poses,
// define how actor-local skin matrices affect baked mesh geometry. A captured
// D = posed * inverse(game bind) must yield BoneWorld * IBM = StageRoot * D.
// Local matrices avoid losing small nonuniform scales through TRS decomposition.
export class BodyReplay {
  constructor(stage,clip){
    this.stage=stage;this.clip=clip;this.active=true;
    if(stage.kind!=='build'||!stage.model)fail('Open a converted model to replay real body motion.');
    const idx=new Map(clip.names.map((n,i)=>[n,i])),nodes=new Map(),weighted=new Set(),byName=new Map();
    for(const mesh of stage.meshes||[]){
      if(!mesh.isSkinnedMesh)continue;
      const sk=mesh.skeleton,si=mesh.geometry.attributes.skinIndex,sw=mesh.geometry.attributes.skinWeight;
      if(!si||!sw||si.count!==sw.count||sk.bones.length!==sk.boneInverses.length||si.itemSize!==4||sw.itemSize!==4)fail('The converted skin has invalid joint weights.');
      const used=new Set();
      for(let v=0;v<si.count;v++)for(let k=0;k<4;k++)if(sw.getComponent(v,k)>0)used.add(si.getComponent(v,k));
      for(const n of used){
        const b=sk.bones[n],inv=sk.boneInverses[n];
        if(!b?.isBone||!inv||!inv.elements.every(Number.isFinite)||Math.abs(inv.determinant())<1e-10)fail('A weighted joint has no usable inverse bind matrix.');
        if(!idx.has(b.name))fail('Recording does not drive weighted joint '+b.name+'. No partial pose was applied.');
        if(byName.has(b.name)&&byName.get(b.name)!==b)fail('The converted skin has duplicate weighted joint names.');
        if(nodes.has(b)&&nodes.get(b).inverse.elements.some((v,k)=>Math.abs(v-inv.elements[k])>1e-5))fail('The model uses incompatible bind frames for the same joint.');
        byName.set(b.name,b);weighted.add(b);
        if(!nodes.has(b)){nodes.set(b,{bone:b,i:idx.get(b.name),inverse:inv.clone(),bind:inv.clone().invert(),base:b.matrix.clone(),auto:b.matrixAutoUpdate});}
      }
    }
    if(!weighted.size||!weighted.has(byName.get('Hips')))fail('No compatible converted humanoid skin is available.');
    this.rows=[];
    stage.model.traverse(b=>{if(nodes.has(b))this.rows.push(nodes.get(b));});
    if(this.rows.length!==weighted.size)fail('The recording cannot address every weighted bone in this model.');
    this.coverage={weighted:weighted.size,derived:[...byName.keys()].filter(n=>clip.derived.has(n)).length};
    this.frame=-1;
  }
  setFrame(n){
    if(!this.active||!Number.isInteger(n)||n<0||n>=this.clip.times.length)return false;
    const {stage,clip}=this;
    stage.model.updateWorldMatrix(true,true);
    const rootWorld=stage.model.matrixWorld;
    for(const {bone,i,bind} of this.rows){
      bone.parent.updateWorldMatrix(true,false);
      const p=7*(n*clip.names.length+i),a=clip.data;
      Q.fromArray(a,p).normalize();P.fromArray(a,p+4);
      Delta.compose(P,Q,unit);
      Local.copy(bone.parent.matrixWorld).invert().multiply(rootWorld).multiply(Delta).multiply(bind);
      bone.matrixAutoUpdate=false;bone.matrix.copy(Local);bone.matrixWorldNeedsUpdate=true;bone.updateWorldMatrix(false,false);
    }
    stage.model.updateMatrixWorld(true);
    this.frame=n;stage.draw();return true;
  }
  restore(){
    if(!this.active)return;
    for(const {bone,base,auto} of this.rows){bone.matrix.copy(base);bone.matrixAutoUpdate=auto;bone.matrixWorldNeedsUpdate=true;}
    this.stage.model?.updateMatrixWorld(true);this.stage.draw();this.active=false;
  }
}
