// Expression Studio previews real exported morph deltas and mapped source bones.
// Emotions use representative requests from Feel in work/regular/mood212_mesh.py,
// not invented face shapes or a promise of the game's cloth/physics response.
import * as THREE from 'three';

const EMOTIONS=['happy','sad','angry','relaxed','surprised'];
const VISEMES=['VisOpen','VisSpread','VisRound'];
const zero=()=>({face:false,mouth:false,ears:false,tail:false,wings:false});
const gain=(x)=>Number.isFinite(+x)?Math.min(1.5,Math.max(0,+x)):1;
const bounded=(x,a,b)=>Math.max(a,Math.min(b,x));
const rad=Math.PI/180, X=new THREE.Vector3(1,0,0), Z=new THREE.Vector3(0,0,1);
const LOOP=6, smooth=x=>{x=bounded(x,0,1);return x*x*(3-2*x);};
// Neutral hold, soft approach, an expressive dwell, soft release.
const envelope=t=>{t=((t%LOOP)+LOOP)%LOOP;return smooth((t-.45)/.95)*smooth((5.35-t)/1.2);};
const E={
  happy:{ear:-15,out:-4,up:22,wag:62,wing:9,hz:1.3},
  sad:{ear:10,out:28,up:-14,wag:8,wing:-10,hz:.2},
  angry:{ear:40,out:5,up:0,wag:36,wing:0,hz:.5},
  relaxed:{ear:12,out:20,up:-5,wag:0,wing:-5,hz:.2},
  surprised:{ear:-13,out:-6,up:9,wag:8,wing:10,hz:.2},
};
function worldRotate(b,axis,angle) {
  if(!angle || !b.parent) return;
  const q=b.parent.getWorldQuaternion(new THREE.Quaternion());
  const d=new THREE.Quaternion().setFromAxisAngle(axis,angle*rad);
  b.quaternion.premultiply(q.clone().invert().multiply(d).multiply(q));
  b.updateMatrixWorld(true);
}
// Bone IDs, not names, are the source of truth. The converter's exact
// ordered spring joint list (joint_nodes) is preferred. Older cached info
// has just weighted descendants (bones), including accessory branches;
// in that case take the longest coherent real bone path, not every fin.
const descends=(b,ancestor)=>{for(let p=b?.parent;p;p=p.parent)if(p===ancestor)return true;return false;};
const point=b=>b.getWorldPosition(new THREE.Vector3());
function tailPath(root, c, nodes, otherRoots) {
  const exact=(c.joint_nodes||[]).map(i=>nodes.get(String(i))).filter(Boolean);
  if(exact[0]===root && exact.every((b,i)=>!i||descends(b,exact[i-1]))) return exact;
  const allowed=new Set((c.bones||[]).map(i=>nodes.get(String(i))).filter(Boolean));
  const max=Math.max(1,c.joints||1);
  function best(b,depth) {
    let path=[b], length=0;
    if(depth>=max) return {path,length};
    for(const ch of b.children) {
      if(!ch.isBone||otherRoots.has(ch))continue;
      const sub=best(ch,depth+1);
      if(allowed.size && !sub.path.some(x=>allowed.has(x)))continue;
      const d=point(ch).distanceTo(point(b))+sub.length;
      if(d>length+1e-7 || (Math.abs(d-length)<1e-7&&sub.path.length+1>path.length)){length=d;path=[b,...sub.path];}
    }
    return {path,length};
  }
  return best(root,1).path;
}

function mappedTail(root,c,nodes,otherRoots) {
  const bones=tailPath(root,c,nodes,otherRoots), origins=bones.map(point), n=bones.length;
  const segments=[], lengths=[];
  // Last segment uses an authored endpoint if present, otherwise its
  // actual preceding bone chord. A literal one-joint tail can use its
  // authored child or its direction away from the mounting parent.
  const tailIds=(c.joint_nodes||[]).map(String), ends=c.joint_tails||[], ids=new Map([...nodes].map(([id,b])=>[b,String(id)]));
  for(let i=0;i<n;i++) {
    const pair=tailIds.indexOf(ids.get(bones[i]));
    const explicit=pair>=0?nodes.get(String(ends[pair])):null;
    let to=bones[i+1]||explicit;
    if(!to && n===1) to=bones[i].children.find(b=>b.isBone);
    let d=to?point(to).sub(origins[i]):i>0?origins[i].clone().sub(origins[i-1]):
      bones[i].parent?origins[i].clone().sub(point(bones[i].parent)):new THREE.Vector3(0,0,-1);
    // A coincident end marker may be a real joint, but it has no long
    // lever. Keep its negligible arc weight instead of fabricating length.
    const len=d.length();
    if(len<1e-5) d=i>0?segments[i-1].clone():new THREE.Vector3(0,0,-1);
    lengths.push(Math.max(1e-5,len));segments.push(d.normalize());
  }
  const total=lengths.reduce((a,b)=>a+b,0), progress=[];
  let distance=0;
  for(let i=0;i<n;i++){progress.push(n>1?i===n-1?1:distance/Math.max(1e-5,total-lengths[n-1]):0);distance+=lengths[i];}
  // Unity clips use much more mid/tip flexion than a rigid root swing.
  // Distribute a bounded rotation budget by rest arc and increase distal
  // contribution; a little root pivot keeps the whole tail expressive.
  const weights=progress.map((u,i)=>(.60+1.0*u)*Math.sqrt(lengths[i]/(total/n)));
  const norm=weights.reduce((a,b)=>a+b,0), lift=[.5,.3,.2].slice(0,n), liftNorm=lift.reduce((a,b)=>a+b,0);
  let prevAxis=null;
  return bones.map((b,i)=>{
    const dir=segments[i], u=progress[i];
    // Cross with transverse X: true bend perpendicular to this bone,
    // not twist around its length. Near a strongly lateral curl, carry
    // forward a perpendicular axis rather than guessing the local axis.
    let wag=new THREE.Vector3().crossVectors(X,dir);
    if(wag.lengthSq()<.0025) {
      const basis=prevAxis||new THREE.Vector3(0,1,0);
      wag=basis.clone().addScaledVector(dir,-basis.dot(dir));
      if(wag.lengthSq()<1e-8)wag=new THREE.Vector3(0,0,1).cross(dir);
    }
    wag.normalize();prevAxis=wag.clone();
    const pitch=X.clone().addScaledVector(dir,-X.dot(dir));
    const inv=b.getWorldQuaternion(new THREE.Quaternion()).invert();
    const localWag=wag.applyQuaternion(inv).normalize();
    const localPitch=pitch.lengthSq()<.0025?null:pitch.normalize().applyQuaternion(inv).normalize();
    return {b,localWag,localPitch,arc:lengths[i],lag:.90*u,share:n===1 ? .5 :.92*weights[i]/norm+(i===0 ? .08 : 0),
      lift:n===1 ? .5 :(lift[i]||0)/liftNorm};
  });
}
function localBend(b,axis,angle) {
  if(axis&&angle) b.quaternion.multiply(new THREE.Quaternion().setFromAxisAngle(axis,angle*rad)).normalize();
}

export class ExpressionPreview {
  constructor(g,meshes,nodes,model,height) {
    this.model=model;this.nodes=nodes;this.height=height;this.morphs=[];this.posed=new Map();
    const j=g?.parser?.json||{};
    const human=j.asset?.extras?.standinHumanoid || j.scenes?.[j.scene||0]?.extras?.standinHumanoid || {};
    this.humanByNode=new Map(Object.entries(human).map(([name,id])=>[String(id),name]));
    this.nodeIds=new Map([...nodes].map(([id,b])=>[b,String(id)]));
    for (const o of meshes) {
      if (!o.morphTargetInfluences?.length) continue;
      const link=g.parser.associations.get(o), mi=link?.meshes;
      let ex=j.meshes?.[mi]?.extras?.standinExpressions, kinds=j.meshes?.[mi]?.extras?.standinExpressionKinds;
      for(let a=o;a&&(!ex||!kinds);a=a.parent) { ex ||= a.userData?.standinExpressions; kinds ||= a.userData?.standinExpressionKinds; }
      if (!ex) continue;
      const valid={};
      for(const k of [...EMOTIONS,...VISEMES]) {
        const list=(ex[k]||[]).filter(([i,w])=>Number.isInteger(i)&&i>=0&&i<o.morphTargetInfluences.length&&Number.isFinite(w)&&w!==0);
        // Zero-filled primitive targets exist for glTF consistency only. A
        // primitive with no actual deltas cannot claim that it has a pose.
        const attrs=o.geometry.morphAttributes.position || [];
        const usable=list.filter(([i])=>attrs[i]?.array?.some(x=>Math.abs(x)>1e-7));
        if(usable.length) valid[k]=usable;
      }
      if(Object.keys(valid).length) this.morphs.push({o,valid,kinds:kinds||{},rest:o.morphTargetInfluences.slice()});
    }
    this.state=null;
  }

  activeRoots(info, overrides={}, opts={}) {
    const roots={ears:[],tail:[],wings:[]};
    if(opts.springs===false) return roots;
    this.model.updateMatrixWorld(true);
    const scale=Math.max(.1,this.height/1.7);
    const all=info?.chains||[];
    const chainStarts=new Set(all.map(c=>this.nodes.get(String(c.id))).filter(Boolean));
    const tailSize=Math.max(0,...all.filter(c=>(overrides[c.id]?.as||['tail','ears','hair','whiskers','wings'][c.kind])==='tail').map(c=>Number(c.size)||0));
    const humanParent=b=>{for(let a=b.parent;a;a=a.parent){const h=this.humanByNode.get(this.nodeIds.get(a));if(h)return h;}return '';};
    const hipsId=[...this.humanByNode].find(([,name])=>name==='hips')?.[0];
    const hips=hipsId?this.nodes.get(hipsId):null;
    const hipsAt=hips?point(hips):null;
    for(const c of all) {
      const kind=overrides[c.id]?.as || ['tail','ears','hair','whiskers','wings'][c.kind];
      if(!roots[kind] || c.how==='none' || (c.how==='auto'&&opts.auto_swing===false)) continue;
      const b=this.nodes.get(String(c.id)); if(!b) continue;
      const at=b.getWorldPosition(new THREE.Vector3());
      if(kind==='ears'&&(opts.ear_mood===false||Math.abs(at.x)<.02*scale)) continue;
      if(kind==='tail') {
        if(opts.tail_mood===false)continue;
        if((c.joints||0)<3) {
          // A real short/single-bone tail with confirmed pelvis ancestry is
          // supported when it is substantial for THIS avatar. Don't mistake
          // a tiny tuft on an existing long tail for a separate tail.
          const size=Number(c.size)||0, hp=humanParent(b);
          const verified=hp==='hips'&&hipsAt&&at.z<=hipsAt.z+.025*scale&&size>=Math.max(.025*scale,tailSize*.18);
          const legacy=!hp&&size>=Math.max(.16*scale,tailSize*.20)&&Math.abs(at.x)<.08*scale&&at.z<-.025*scale;
          if(!verified&&!legacy)continue;
        }
      }
      if(kind==='wings') {
        // Same physical limitation as the runtime: no arm/cloth-bound
        // wings. Only explicit VRM humanoid provenance may certify a back
        // attachment; without it we leave the wing to conversion/physics.
        if(info.found?.wings!=='back'||c.joints<2||Math.abs(at.x)<.035*scale) continue;
        let parentName='';
        for(let a=b.parent;a;a=a.parent) {
          const h=this.humanByNode.get(this.nodeIds.get(a));
          if(h) {parentName=h;break;}
        }
        if(!['spine','chest','upperChest'].includes(parentName)) continue;
        const child=b.children.find(a=>a.isBone);
        if(!child|| (child.getWorldPosition(new THREE.Vector3()).x-at.x)*Math.sign(at.x)<.06*scale) continue;
      }
      roots[kind].push({b,side:Math.sign(at.x)||1,c});
    }
    for(const k of ['ears','wings']) {
      const arr=roots[k], unique=arr.filter((q,i)=>arr.findIndex(p=>p.b===q.b)===i);
      const set=new Set(unique.map(q=>q.b));
      roots[k]=unique.filter(q=>{for(let a=q.b.parent;a;a=a.parent)if(set.has(a))return false;return true;});
    }
    // Independent tails are separate drivers. For a truly forked tail,
    // a substantial nonoverlapping child chain may bend with a lower
    // budget and extra phase delay. Small nested fin/tuft branches just
    // inherit their main joint; no accessory-name assumptions.
    const tails=roots.tail.filter((q,i,arr)=>arr.findIndex(p=>p.b===q.b)===i);
    const depth=b=>{let n=0;for(let a=b.parent;a;a=a.parent)n++;return n;};
    tails.sort((a,b)=>depth(a.b)-depth(b.b));
    const chosen=[], owners=new Map();
    for(const q of tails) {
      const other=new Set(chainStarts);other.delete(q.b);
      const chain=mappedTail(q.b,q.c,this.nodes,other);
      if(!chain.length||chain.some(j=>owners.has(j.b)))continue;
      let attached=null;
      for(let a=q.b.parent;a;a=a.parent){if(owners.has(a)){attached=owners.get(a);break;}}
      const length=Number(q.c.size)||chain.reduce((n,j)=>n+j.arc,0);
      if(attached&&(chain.length<2||length<Math.max(.10*scale,attached.owner.length*.25)))continue;
      const item={...q,chain,length,short:chain.length<3,budget:attached?.owner?.budget ? attached.owner.budget*.60 : 1,
        offset:attached?attached.joint.lag+attached.owner.offset+.12:0,branch:!!attached,attached};
      chosen.push(item);for(const joint of chain)owners.set(joint.b,{owner:item,joint});
    }
    const primary=chosen.filter(q=>!q.branch);
    if(primary.length>1)primary.forEach((q,i)=>q.offset+=(i/(primary.length-1)-.5)*.24);
    for(const q of chosen)if(q.attached)q.offset=q.attached.owner.offset+q.attached.joint.lag+.12;
    roots.tail=chosen;
    return roots;
  }

  caps(info, overrides, opts) {
    const roots=this.activeRoots(info,overrides,opts);
    const morph=(k)=>this.morphs.some(m=>m.o.visible && m.valid[k]?.length);
    const byPreset={neutral:zero(),talk:{...zero(),mouth:VISEMES.some(morph)}};
    for(const k of EMOTIONS) byPreset[k]={...zero(),face:morph(k),ears:!!roots.ears.length,tail:!!roots.tail.length,wings:!!roots.wings.length&&E[k].wing!==0};
    const channels=zero();
    for(const p of Object.values(byPreset)) for(const k of Object.keys(channels)) channels[k] ||= !!p[k];
    const available=Object.values(channels).some(Boolean);
    const faceKinds={}, priority={authored:1,components:2,clip:3,mapped:4};
    for(const k of EMOTIONS) for(const m of this.morphs) {
      if(!m.o.visible||!m.valid[k]?.length)continue;
      const kind=m.kinds[k]||'authored';
      if(priority[kind]>(priority[faceKinds[k]]||0))faceKinds[k]=kind;
    }
    const tailJoints=roots.tail.reduce((n,q)=>n+q.chain.length,0);
    return {available,faceKinds,tailJoints,sourceLabel:'Original · authored face poses and mapped appendage preview (not game physics)',
      presets:Object.fromEntries(Object.entries(byPreset).map(([k,p])=>[k,k==='neutral'?available:Object.values(p).some(Boolean)])),
      channels,byPreset};
  }

  restoreBones() {
    for(const [b,q] of this.posed) b.quaternion.copy(q);
    this.posed.clear();
    this.model.updateMatrixWorld(true);
  }

  restoreMorphs() {
    for(const {o,rest} of this.morphs) for(let i=0;i<rest.length;i++) o.morphTargetInfluences[i]=rest[i];
  }

  set(preset, levels={}, info, overrides={}, opts={}) {
    const previous=this.state;
    this.restoreBones();this.restoreMorphs();
    const c=this.caps(info,overrides,opts);
    if(!c.presets[preset]||preset==='neutral') {this.state=null;return c;}
    const same=previous?.preset===preset;
    this.state={preset,levels:Object.fromEntries(Object.keys(zero()).map(k=>[k,gain(levels[k] ?? 1)])),
      roots:this.activeRoots(info,overrides,opts), channels:c.byPreset[preset],
      talk:VISEMES.filter(k=>this.morphs.some(m=>m.o.visible&&m.valid[k]?.length)),
      elapsed:same?previous.elapsed:preset==='talk'?1/6:2,
      playing:same&&previous.playing, last:null};
    this.reapply();
    return c;
  }

  isPlaying() {
    const s=this.state;
    return !!(s?.playing&&Object.keys(s.levels).some(k=>s.channels[k]&&s.levels[k]>0));
  }

  setPlaying(on) {
    if(!this.state) return false;
    const s=this.state;
    if(s.playing!==!!on){s.playing=!!on;s.last=null;}
    return this.isPlaying();
  }

  reapply() {
    if(this.state) this.renderAt(this.state.elapsed);
  }

  step(t) {
    const s=this.state;
    if(!this.isPlaying()) return false;
    // Paused time, an inactive tab, or a slow fit calculation must not
    // become a discontinuity in the loop when playback resumes.
    const dt=s.last===null||!Number.isFinite(t)?0:bounded((t-s.last)/1000,0,.1);
    s.last=t;
    s.elapsed=(s.elapsed+dt)%(s.preset==='talk'?Math.max(1,s.talk.length)/3:LOOP);
    this.renderAt(s.elapsed);
    return true;
  }

  // Reusable pure-time pose evaluation. Geometry fitting can evaluate a
  // selection's motion envelope without changing actual playback time.
  renderAt(sec) {
    const s=this.state;
    if(!s) return;
    this.restoreBones();
    let poses=[];
    const amount=s.preset==='talk'?1:envelope(sec);
    if(s.preset==='talk') {
      if(s.talk.length) {
        const f=sec*3, index=Math.floor(f)%s.talk.length, u=f-Math.floor(f);
        poses=[[s.talk[index],Math.sin(Math.PI*u)**2*s.levels.mouth]];
      }
    } else poses=[[s.preset,s.levels.face*amount]];
    this.restoreMorphs();
    for (const {o,valid} of this.morphs) {
      for(const [key,v] of poses) for(const [i,w] of valid[key]||[])
        o.morphTargetInfluences[i]=bounded(o.morphTargetInfluences[i]+w*v,-1.5,1.5);
    }
    if(s.preset==='talk') return;
    const m=E[s.preset];if(!m) return;
    const e=s.levels.ears, q=s.levels.tail;
    for(const {b,side} of s.roots.ears) {
      this.posed.set(b,b.quaternion.clone());
      const bob=s.preset==='happy'?5*Math.sin(sec*2*Math.PI*2.6):0;
      worldRotate(b,X,-bounded((m.ear+bob)*e,-30,60)*.6*amount);
      worldRotate(b,Z,-bounded(m.out*e,-16,42)*side*.6*amount);
    }
    for(const {chain,short,budget,offset} of s.roots.tail) {
      const wag=Math.min(short?32:80,m.wag*q)*budget, lift=bounded(m.up*q,-30,36)*budget;
      const phase=sec*2*Math.PI*m.hz-offset;
      for(const {b,localWag,localPitch,lag,share,lift:part} of chain) {
        this.posed.set(b,b.quaternion.clone());
        localBend(b,localPitch,lift*part*amount);
        localBend(b,localWag,Math.min(24,wag*share)*Math.sin(phase-lag)*amount);
      }
    }
    if(s.roots.tail.length)this.model.updateMatrixWorld(true);
    for(const {b,side} of s.roots.wings) {
      this.posed.set(b,b.quaternion.clone());
      worldRotate(b,Z,bounded(m.wing*s.levels.wings,-12,12)*side*amount);
    }
  }

  // Sample the neutral and selected pose, transitions, plus actual positive
  // and negative wag/bob peaks. Never change held time or Play/Pause state.
  sampleMotion(readBounds) {
    const s=this.state;
    if(!s) {readBounds();return;}
    let times;
    if(s.preset==='talk') times=[0,...s.talk.map((_,i)=>(i+.5)/3)];
    else {
      times=[0,.9,1.4,2,3,4.15,4.75,5.35];
      const hz=E[s.preset]?.hz || 0;
      if(hz&&s.channels.tail&&s.levels.tail>0) {
        for(let k=0;k<24;k++) {
          const t=(.25+k*.5)/hz;
          if(t>=5.35) break;
          if(t>=.65){times.push(t);const late=t+.90/(2*Math.PI*hz);if(late<5.35)times.push(late);}
        }
      }
      // Happy ear bob peaks are a faster periodic component.
      if(s.preset==='happy'&&s.channels.ears&&s.levels.ears>0) times.push(1.25/2.6,4.25/2.6,4.75/2.6);
    }
    try {
      readBounds(); // include exact frame currently held
      for(const t of times){this.renderAt(t);readBounds();}
    } finally {
      this.reapply();
      if(s.playing) s.last=null;
    }
  }

}
export function emptyExpressionCapabilities() {
  const presets=Object.fromEntries(['neutral',...EMOTIONS,'talk'].map(k=>[k,false]));
  return {available:false,faceKinds:{},tailJoints:0,sourceLabel:'Preview expressions on Original',presets,channels:zero(),
    byPreset:Object.fromEntries(Object.keys(presets).map(k=>[k,zero()]))};
}

