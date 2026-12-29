// Source-only movement samples. These are not captured game clips. No model 
// assets, native settings or user-authored animation keys are changed.
import * as T from 'three';

const V=(x=0,y=0,z=0)=>new T.Vector3(x,y,z), Q=()=>new T.Quaternion();
const Y=V(0,1,0), TAU=2*Math.PI, EPS=1e-8;
const clamp=(n,lo,hi)=>Math.min(hi,Math.max(lo,n));
const number=(n,lo,hi,d)=>Number.isFinite(n)?clamp(n,lo,hi):d;
const ease=n=>{n=clamp(n,0,1);return n*n*(3-2*n);};
const p=b=>b.getWorldPosition(V()), q=b=>b.getWorldQuaternion(Q());
const under=(b,a)=>{if(!b||!a)return false; for(let n=b.parent;n;n=n.parent)if(n===a)return true;return false;};
const upright=b=>{const v=b.getWorldScale(V());return Math.min(v.x,v.y,v.z)>0 && Math.max(v.x,v.y,v.z)/Math.min(v.x,v.y,v.z)<1.005;};
const along=(a,b)=>b.clone().sub(a);
const proj=(v,n)=>v.clone().addScaledVector(n,-v.dot(n));
const dirs=['left','right'];
const vowels=['VisOpen','VisSpread','VisRound'];
const periods={walk:1.16,run:.78,crouch:3.4,sit:4.4};
export function emptyMotionCapabilities() {
  return {source:false,clips:{idle:false,walk:false,run:false,crouch:false,sit:false,talk:false},
    reason:'Open Original to test source movement.',label:'Original rig sample, not captured game animation.'};
}

function influences(meshes) {
  const weighted=new Set();
  for(const o of meshes) {
    if(!o.isSkinnedMesh || !o.skeleton) continue;
    const {skinIndex:si,skinWeight:sw}=o.geometry.attributes;
    if(!si||!sw) continue;
    const seen=new Uint8Array(o.skeleton.bones.length);
    for(let i=0;i<si.count;i++) for(let k=0;k<Math.min(4,si.itemSize,sw.itemSize);k++) {
      const ix=si.getComponent(i,k);
      if(!seen[ix] && sw.getComponent(i,k)>.002 && o.skeleton.bones[ix]) {
        seen[ix]=1;weighted.add(o.skeleton.bones[ix]);
      }
    }
  }
  const trees=new Set(weighted);
  for(const b of weighted) for(let n=b.parent;n;n=n.parent)trees.add(n);
  return trees;
}

// Rotate the measured chord in world space, changing only this joint's
// local orientation. Extra intervening twist/hock joints keep their pose.
function aim(start,end,want) {
  const from=along(p(start),p(end));
  if(from.lengthSq()<EPS*EPS || want.lengthSq()<EPS*EPS)return;
  from.normalize();want=want.clone().normalize();
  if(from.dot(want)<-.9998)return; // no ambiguous 180-degree twist
  const parent=q(start.parent),delta=Q().setFromUnitVectors(from,want);
  start.quaternion.premultiply(parent.clone().invert().multiply(delta).multiply(parent)).normalize();
}
function rotateWorld(b,a,r) {
  if(!b||!r)return;
  const parent=q(b.parent);
  b.quaternion.premultiply(parent.clone().invert().multiply(Q().setFromAxisAngle(a,r)).multiply(parent)).normalize();
}
function requireRig(ok,why){if(!ok)throw new Error(why);}
function getBody(human,legs,nodes,trees) {
  const B=Object.fromEntries(Object.entries(human).map(([k,id])=>[k,nodes.get(String(id))]));
  const get=k=>B[k];
  const h=get('hips'),sp=get('spine'),head=get('head');
  requireRig(h&&sp&&head&&under(sp,h)&&under(head,sp),'A connected hips, spine and head mapping is needed.');
  const legs3=dirs.map(side=>{
    const explicit=legs?.[side];
    // Separate named humanoid leg proxies often carry no weight on anthro
    // rigs. Keep the converter's verified alternate joints, not name guesses.
    const list=Array.isArray(explicit)&&explicit.length===3 ?
      explicit.map(id=>nodes.get(String(id))) : ['UpperLeg','LowerLeg','Foot'].map(k=>get(side+k));
    const [a,b,c]=list;
    requireRig(a&&b&&c&&under(a,h)&&!under(a,sp)&&under(b,a)&&under(c,b)&&trees.has(a)&&trees.has(b)&&trees.has(c),
      'Both legs need a connected, skinned hip-to-foot mapping.');
    const H=p(a),K=p(b),A=p(c),l1=H.distanceTo(K),l2=K.distanceTo(A),L=l1+l2;
    requireRig(L>.0001&&l1>L*.12&&l2>L*.12&&H.y-A.y>L*.35&&K.y> A.y-.04*L,'This leg posture is outside the safe range of this biped sample.');
    return {leg:list,H,K,A,l1,l2,L,footQ:q(c)};
  });
  const use=[h,sp,head,...legs3.flatMap(l=>l.leg)];
  requireRig(new Set(use).size===use.length && use.every(upright),'A unique, uniformly scaled humanoid mapping is needed.');
  const span=Math.min(...legs3.map(l=>l.L)), hp=p(h),top=p(head);
  requireRig([hp,top,...legs3.flatMap(l=>[l.H,l.K,l.A])].every(v=>v.toArray().every(Number.isFinite)) &&
    top.y-hp.y>span*.15&&Math.abs(legs3[0].L-legs3[1].L)<span*.6,'This is not a supported upright biped stance.');
  const lateral=proj(along(legs3[1].H,legs3[0].H),Y);
  requireRig(lateral.length()>span*.03,'The two leg sides cannot be distinguished.');
  lateral.normalize();
  const forward=lateral.clone().cross(Y).normalize();
  for(const l of legs3) {
    const ray=along(l.H,l.A).normalize(), perp=proj(along(l.H,l.K),ray);
    // Preserve an authored reverse bend (and the real hock vectors). An
    // almost straight leg has no reliable pole; use measured avatar front.
    l.pole=perp.length()>l.L*.044 && Math.abs(perp.clone().normalize().dot(lateral))<.85 ?
      perp.normalize() : forward.clone();
  }
  const arms=dirs.map((s,i)=>{
    const [a,b,c]=['UpperArm','LowerArm','Hand'].map(k=>get(s+k));
    if(!a||!b||!c||!under(a,sp)||!under(b,a)||!under(c,b)||!trees.has(b)||![a,b,c].every(upright))return null;
    const D=p(b).sub(p(a)),E=p(c).sub(p(b));
    if(Math.min(D.length(),E.length())<span*.025)return null;
    const sign=(i===0?1:-1);
    // Refuse arms which point across the torso in the source stance.
    if(D.clone().normalize().dot(lateral)*sign<-.45)return null;
    return {a,b,c,sign};
  }).filter(Boolean);
  const controlled=[h,sp,...legs3.flatMap(x=>x.leg),...arms.flatMap(x=>[x.a,x.b])];
  return {h,sp,legs:legs3,arms,span,hp,lateral,forward,controlled,
    rest:new Map(controlled.map(b=>[b,{p:b.position.clone(),q:b.quaternion.clone()}]))};
}

function ankle(l,phase,run,fwd,span) {
  const u=phase-Math.floor(phase),stance=run?.48:.62,stride=span*(run?.25:.15);
  let reach,lift=0;
  if(u<stance) reach=1-2*ease(u/stance);
  else {const s=(u-stance)/(1-stance);reach=2*ease(s)-1;lift=span*(run?.145:.075)*Math.sin(Math.PI*s)**2;}
  return l.A.clone().addScaledVector(fwd,reach*stride).addScaledVector(Y,lift);
}
function legIK(l,target) {
  const [a,b,c]=l.leg,H=p(a),delta=target.clone().sub(H),dist=delta.length();
  if(dist<EPS)return;
  const dir=delta.divideScalar(dist);
  const d=clamp(dist,Math.abs(l.l1-l.l2)+l.L*.00003,l.L*.99998);
  const pole=proj(l.pole,dir);
  if(pole.lengthSq()<1e-8)return;
  pole.normalize();
  const adjacent=clamp((l.l1*l.l1-l.l2*l.l2+d*d)/(2*d),-l.l1,l.l1);
  const knee=H.clone().addScaledVector(dir,adjacent).addScaledVector(pole,Math.sqrt(Math.max(0,l.l1*l.l1-adjacent*adjacent)));
  aim(a,b,along(H,knee));
  const goal=H.clone().addScaledVector(dir,d);
  aim(b,c,along(p(b),goal));
  // Preserve the actual rest ankle's roll and toe spread, including paws.
  c.quaternion.copy(q(c.parent).invert().multiply(l.footQ));
}
export class MotionPreview {
  constructor(g,meshes,nodes,model,express) {
    this.model=model;this.nodes=nodes;this.express=express;
    this.clip='idle';this.playing=false;this.speed=1;this.last=null;this.t=0;this.fade=null;
    model.updateMatrixWorld(true);
    const j=g?.parser?.json||{},ex=j.asset?.extras||j.scenes?.[j.scene||0]?.extras||{};
    this.human=ex.standinHumanoid||{};this.weighted= influences(meshes);
    try {this.body=getBody(this.human,ex.standinPreviewLegs,nodes,this.weighted);this.reason='';}
    catch(e){this.body=null;this.reason=e.message;}
    this.wind=new Breeze(this.human,nodes,this.weighted);
  }
  voice() {return vowels.filter(k=>this.express?.morphs.some(({o,valid})=>o.visible&&valid[k]?.length));}
  caps() {
    const has=!!this.body, talk=this.voice().length>0;
    return {source:true,clips:{idle:true,walk:has,run:has,crouch:has,sit:has,talk},reason:this.reason,
      arms:this.body?.arms.length||0,label:'Approximate source rig movement, not captured game animation.'};
  }
  restoreBody() {
    if(!this.body)return;
    for(const [b,v] of this.body.rest){b.position.copy(v.p);b.quaternion.copy(v.q);}
  }
  restoreVoice() {this.express?.restoreMorphs();}
  set(clip='idle',{playing=true,speed=this.speed}={}) {
    if(!Object.hasOwn(this.caps().clips,clip)||!this.caps().clips[clip])return false;
    this.setSpeed(speed);
    if(clip===this.clip){this.setPlaying(playing);return true;}
    const previous=this.clip;
    const snapshot=this.body&&new Map(this.body.controlled.map(b=>[b,{p:b.position.clone(),q:b.quaternion.clone()}]));
    if(previous!=='idle'&&previous!=='talk')this.restoreBody();
    if(previous==='talk')this.restoreVoice();
    this.clip=clip;this.playing=clip!=='idle'&&!!playing;this.last=null;
    this.t=clip==='talk'?1/6:clip==='crouch'||clip==='sit'?(periods[clip]*.44):.06;
    this.fade=this.playing&&this.body&&clip!=='talk' ? {snapshot,age:0} : null;
    if(clip==='idle'){this.fade=null;this.model.updateMatrixWorld(true);return true;}
    this.render();return true;
  }
  setSpeed(n) {this.speed=number(n,.25,2,1);return this.speed;}
  setPlaying(on) {const v=!!on&&this.clip!=='idle';if(v!==this.playing)this.last=null;this.playing=v;return v;}
  step(ms) {
    if(!this.playing||this.clip==='idle')return false;
    const dt=Number.isFinite(ms)&&this.last!==null?clamp((ms-this.last)*.001,0,.12):0;
    this.last=Number.isFinite(ms)?ms:null;
    const period=periods[this.clip]||Math.max(1,this.voice().length)/3;
    this.t=(this.t+dt*this.speed)%period;
    if(this.fade){this.fade.age+=dt;if(this.fade.age>=.24)this.fade=null;}
    this.render();return true;
  }
  render(time=this.t,transition=true) {
    const clip=this.clip,b=this.body;
    if(clip==='idle')return;
    if(clip==='talk'){
      this.restoreVoice();const vv=this.voice();if(!vv.length)return;
      const u=time*3,i=Math.floor(u),amount=Math.sin(Math.PI*(u-i))**2,key=vv[i%vv.length];
      for(const {o,valid} of this.express.morphs) if(o.visible)for(const [idx,w] of valid[key]||[])
        o.morphTargetInfluences[idx]=clamp(o.morphTargetInfluences[idx]+w*amount,-1.5,1.5);
      return;
    }
    if(!b)return;
    this.restoreBody();
    const phase=(time/periods[clip])%1,loc=clip==='walk'||clip==='run',run=clip==='run',sit=clip==='sit';
    const weight=loc?1:ease((phase-.02)/.25)*ease((.98-phase)/.25);
    const knees=b.legs,targets=knees.map((l,i)=>loc?ankle(l,phase+i*.5,run,b.forward,b.span):
      l.A.clone().addScaledVector(b.forward,(sit?.04:0)*weight*b.span));
    const back=loc?0:-(sit?.40:.13)*weight*b.span;
    let down=loc?-b.span*((run?.059:.025)+(run?.02:.008)*(1+Math.sin(TAU*2*phase))):
      -(sit?.48:.28)*weight*b.span;
    // Move the pelvis just enough for planted feet to remain reachable. Do
    // not stretch bones or force motions along an assumed local joint axis.
    for(const [i,l] of knees.entries()){
      const d=targets[i].clone().sub(l.H).addScaledVector(b.forward,-back);
      const max=l.L*.998, planar=d.x*d.x+d.z*d.z;
      down=Math.min(down,d.y+Math.sqrt(Math.max(0,max*max-planar)));
    }
    b.h.position.copy(b.h.parent.worldToLocal(b.hp.clone().addScaledVector(Y,down).addScaledVector(b.forward,back)));
    const swing=Math.cos(TAU*phase);
    rotateWorld(b.sp,b.lateral,loc?(run?.10:.03):(sit?.035:.18)*weight);
    if(loc)rotateWorld(b.sp,Y,swing*(run?.07:.035));
    for(const [i,l] of knees.entries())legIK(l,targets[i]);
    for(const {a,b:el,c,sign} of b.arms) {
      const side=sign,sw=loc?-side*swing*(run?.49:.29):0;
      const dir=b.lateral.clone().multiplyScalar(side*.20).addScaledVector(Y,-1)
        .addScaledVector(b.forward,sw+(loc?0:weight*(sit?.46:.25))).normalize();
      const fore=b.lateral.clone().multiplyScalar(side*.11).addScaledVector(Y,-(run?.66:.95))
        .addScaledVector(b.forward,sw+(loc?(run?.82:.26):weight*(sit?1.15:.66)+.14)).normalize();
      aim(a,el,dir);aim(el,c,fore);
    }
    if(transition&&this.fade){
      const u=ease(this.fade.age/.24);
      for(const [joint,s] of this.fade.snapshot){
        joint.position.lerp(s.p,1-u);joint.quaternion.slerp(s.q,1-u);
      }
    }
  }
  sample(read) {
    if(this.clip==='idle')return;
    const times=this.clip==='talk'?this.voice().map((_,i)=>(i+.5)/3):
      [0,.125,.25,.375,.5,.625,.75,.875].map(t=>t*periods[this.clip]);
    try {for(const t of times){this.render(t,false);read();}}
    finally {this.render();if(this.playing)this.last=null;}
  }
}

export const wetRoughness=(dry,amount)=>dry*(1-.48*number(amount,0,1,0));

// A bounded, sideways studio breeze. Does not query the game, simulate cloth
// collision, or touch any humanoid joint. Only descendants of verified roots
// with actual mapped joint IDs and a visible deformation path participate.
class Breeze {
  constructor(human,nodes,weighted) {
    this.nodes=nodes;this.human=new Set(Object.values(human).map(id=>nodes.get(String(id))).filter(Boolean));
    this.labels=new Map(Object.entries(human).map(([k,id])=>[nodes.get(String(id)),k]).filter(([n])=>n));
    this.rest=new Map([...nodes.values()].map(b=>[b,{p:p(b),inv:q(b).invert()}]));
    this.torso=new Set(['spine','chest','upperChest'].map(k=>nodes.get(String(human[k]))).filter(Boolean));
    this.protected=new Set(this.human);for(const b of this.human)for(let a=b.parent;a;a=a.parent)this.protected.add(a);
    this.weighted=weighted;this.joints=[];this.applied=false;this.delta=Q();this.amount=0;this.t=0;this.last=null;
  }
  strip() {
    if(!this.applied)return;
    for(const j of this.joints)j.b.quaternion.copy(j.before);
    this.applied=false;
  }
  configure(amount,info={},overrides={},opts={}) {
    this.strip();this.amount=number(amount,0,1.5,0);
    const old=this.joints.length;
    const chains=info?.chains||[], key=JSON.stringify([opts.springs!==false,opts.auto_swing!==false,info?.found?.wings,overrides||{}]);
    // A drag changes gain, not bind-space axes or eligibility.
    if(this.cacheChains===chains && key===this.cacheKey){
      if(!this.amount){this.t=0;this.last=null;}return this.joints.length;
    }
    this.cacheChains=chains;this.cacheKey=key;
    this.joints=[];const used=new Set();
    if(opts.springs!==false)for(const c of info?.chains||[]){
      const ok=c.how==='file'||(c.how==='auto'&&opts.auto_swing!==false);
      const kind=overrides?.[c.id]?.as||['tail','ears','hair','whiskers','wings'][c.kind];
      if(!ok||!['tail','ears','hair','whiskers','wings'].includes(kind))continue;
      const ids=c.joint_nodes||[],bones=ids.map(id=>this.nodes.get(String(id)));
      if(!bones.length||!bones[0]||String(ids[0])!==String(c.id)||!bones.every((b,i)=>b&&!this.protected.has(b)&&(!i||under(b,bones[i-1]))))continue;
      // Wrist/arm membrane seam or unknown wing topology must never get
      // independent wind rotations that could lever away its attachments.
      let parent=bones[0].parent;while(parent&&!this.human.has(parent))parent=parent.parent;
      if(!parent||/jaw|eye|thumb|index|middle|ring|little|toes/i.test(this.labels.get(parent)||''))continue;
      if(kind==='wings' && info.found?.wings!=='back')continue;
      if(kind==='wings') {
        let ancestor=bones[0].parent;while(ancestor&&!this.human.has(ancestor))ancestor=ancestor.parent;
        if(!ancestor||!this.torso?.has(ancestor))continue;
      }
      const max=.42*({tail:.14,ears:.23,hair:.53,whiskers:.30,wings:.13}[kind]);
      for(const [i,b] of bones.entries()){
        if(used.has(b)||!this.weighted.has(b)||this.joints.length>=96)continue;
        const end=bones[i+1]||this.nodes.get(String(c.joint_tails?.[i]))||b.children.find(x=>x.isBone&&!this.protected.has(x));
        const here=this.rest.get(b), there=this.rest.get(end);
        const to=there?along(here.p,there.p):(i?along(this.rest.get(bones[i-1]).p,here.p):null);
        if(!to||to.lengthSq()<1e-10)continue;
        // Choose flexion, not axial twist. Wind direction is the stage's
        // diagonal; per-joint phase offset produces a mild distal lag.
        const axis=to.normalize().cross(V(.83,.09,.54).normalize());
        if(axis.lengthSq()<1e-5)continue;
        axis.normalize().applyQuaternion(here.inv);
        this.joints.push({b,axis,before:Q(),k:max/Math.sqrt(bones.length),phase:i*.30+(Number(c.id)%13)*.14});used.add(b);
      }
    }
    if(!this.amount||!old||!this.joints.length)this.last=null;
    if(!this.amount)this.t=0;
    return this.joints.length;
  }
  paint(time=this.t) {
    if(!this.amount || !this.joints.length)return;
    this.strip(); // idempotent even when a fit or held frame is sampled twice
    this.applied=true;
    for(const j of this.joints){
      j.before.copy(j.b.quaternion);
      const gust=.42+.44*Math.sin(.91*time-j.phase)+.14*Math.sin(2.03*time-j.phase*1.5);
      j.b.quaternion.multiply(this.delta.setFromAxisAngle(j.axis,j.k*this.amount*gust)).normalize();
    }
  }
  tick(ms,advance=true) {
    if(!this.amount||!this.joints.length)return false;
    if(advance){if(this.last!==null)this.t+=number((ms-this.last)*.001,0,.12,0);this.last=ms;}
    else this.last=null;
    this.paint();return advance;
  }
}

