// Native-feel calibration: explicit picked geometry and source-only authoring experiments.
import * as T from 'three';
const clamp=(x,l,h)=>Math.min(h,Math.max(l,x)), rad=Math.PI/180, vec=()=>new T.Vector3();
export const VIEWS=['attachment','breath','ear','wet','seat','paw','lip'];
export function effortAt(t){
  // Clearly labelled scenario: rest 0-2s, sprint 2-7s, recovery thereafter.
  t=clamp(t,0,30);let effort=0,phase=0;
  for(let x=0;x<t;){const dt=Math.min(.02,t-x),target=x>=2&&x<7?1:0;
    effort+=(target-effort)*(1-Math.exp(-dt/(target>effort?1.7:4.5)));
    phase+=dt*(1+effort*1.6)/4.4;x+=dt;}
  const p=phase%1,q=p<.364?p/.364:(1-p)/.636;return {effort,phase,share:.65*q*q*(3-2*q)};
}
export function wetAngle(t,wet,strength){
  t=Math.max(0,t);wet=clamp(wet,0,1);return strength*Math.exp(-(0.85+2.3*wet)*t)*Math.sin((8-2*wet)*t);
}
export function island(index,count,seed,limit=350000){
  if(!Number.isInteger(seed)||seed<0||seed>=count||count>limit||index.length>3*limit)return null;
  const link=new Map();for(let i=0;i<index.length;i+=3){const a=index[i],b=index[i+1],c=index[i+2];
    if(![a,b,c].every(x=>Number.isInteger(x)&&x>=0&&x<count))return null;
    for(const [v,x,y] of [[a,b,c],[b,c,a],[c,a,b]]){let r=link.get(v);if(!r)link.set(v,r=[]);r.push(x,y);}}
  const done=new Set([seed]),queue=[seed];for(let k=0;k<queue.length;k++)for(const n of link.get(queue[k])||[])if(!done.has(n)){done.add(n);queue.push(n);}
  return queue.sort((a,b)=>a-b);
}
export function weightsAt(mesh,vertices){
 const {skinIndex:i,skinWeight:w}=mesh.geometry.attributes;if(!i||!w||!mesh.skeleton)return [];
 const map=new Map();for(const v of vertices)for(let k=0;k<Math.min(i.itemSize,w.itemSize,4);k++){
   const id=i.getComponent(v,k),n=w.getComponent(v,k);if(n>0)map.set(id,(map.get(id)||0)+n);}
 return [...map].map(([slot,total])=>({slot,bone:mesh.skeleton.bones[slot]?.name||'Unnamed joint',weight:total/vertices.length})).sort((a,b)=>b.weight-a.weight);
}
export function anchorWeights(p,a,b){
 const d=b.clone().sub(a);if(d.lengthSq()<1e-10)throw Error('Choose distinct endpoints.');
 const u=clamp(p.clone().sub(a).dot(d)/d.lengthSq(),0,1);return [1-u,u];
}
export class Calibration {
 constructor(stage,avatar){
   this.s=stage;this.a=avatar;this.mp=stage.motionPreview;this.exp=stage.expressionPreview;this.nodes=this.mp?.nodes||new Map();this.marks={};this.kind='attachment';this.original=new Map();this.bind=new Map();this.markers=[];this.guide=new T.Mesh(new T.BoxGeometry(1,1,1),new T.MeshBasicMaterial({color:0x86c4de,wireframe:true,transparent:true,opacity:.4,depthTest:true}));this.guide.visible=false;stage.scene.add(this.guide);
   this.s.model.traverse(o=>{if(o.isBone)this.bind.set(o,{q:o.quaternion.clone(),p:o.position.clone(),scale:o.scale.clone()});});
   const r=Math.max(.002,(stage.height||1.7)*.004);
   for(let i=0;i<3;i++){const mesh=new T.Mesh(new T.SphereGeometry(r,10,8),new T.MeshBasicMaterial({color:[0x28f9ff,0xffb449,0xc9a5ff][i],depthTest:false}));mesh.renderOrder=1000;mesh.visible=false;stage.scene.add(mesh);this.markers.push(mesh);}
 }
 reset(){
  this.mp?.wind.strip();this.mp?.set('idle',{playing:false});this.mp?.restoreBody();this.exp?.restoreBones();this.exp?.restoreMorphs();
  for(const [b,r] of this.bind){b.position.copy(r.p);b.quaternion.copy(r.q);b.scale.copy(r.scale);}
  for(const [o,r] of this.original){o.geometry.setAttribute('skinIndex',r.i);o.geometry.setAttribute('skinWeight',r.w);}
  this.s.model.updateMatrixWorld(true);
 }
 stop(){this.reset();for(const o of this.markers){o.removeFromParent();o.geometry.dispose();o.material.dispose();}this.markers=[];this.guide?.removeFromParent();this.guide?.geometry.dispose();this.guide?.material.dispose();this.s.draw();}
 vertex(mark){
   const o=this.s.meshes[mark?.mesh];if(!o||!Number.isInteger(mark.vertex)||mark.vertex<0||mark.vertex>=o.geometry.attributes.position.count)throw Error('Mark is absent on this source. Select a vertex.');
   return o.getVertexPosition(mark.vertex,vec()).applyMatrix4(o.matrixWorld);
 }
 capture(e){
  const r=this.s.canvas.getBoundingClientRect(),ray=new T.Raycaster();ray.setFromCamera(new T.Vector2((e.clientX-r.left)/r.width*2-1,1-(e.clientY-r.top)/r.height*2),this.s.cam);
  this.s.model.updateMatrixWorld(true);const hit=ray.intersectObjects(this.s.meshes,false)[0];if(!hit||!hit.face)return null;
  const mesh=this.s.meshes.indexOf(hit.object),vs=[hit.face.a,hit.face.b,hit.face.c].map(vertex=>({mesh,vertex}));
  vs.sort((a,b)=>this.vertex(a).distanceToSquared(hit.point)-this.vertex(b).distanceToSquared(hit.point));
  return vs[0];
 }
 selection(){
  const mark=this.marks.A,o=this.s.meshes[mark?.mesh];if(!o)return null;
  const geom=o.geometry,pos=geom.attributes.position,idx=geom.index?.array;
  const list=idx?island(idx,pos.count,mark.vertex):null;
  if(!list||!list.length)throw Error('Indexed island unavailable or too large. This island cannot be safely reweighted.');
  if(list.length===pos.count)throw Error('Selection covers the whole primitive. Use a separately modeled attachment to avoid reweighting the body.');
  return {o,list};
 }
 attachment(p){
   const mark=this.marks.A,o=this.s.meshes[mark?.mesh];if(!o)return 'Pick A on a detached hardware, strap or fur island.';
   const geom=o.geometry,pos=geom.attributes.position,idx=geom.index?.array,list=idx?island(idx,pos.count,mark.vertex):null;
   if(!list?.length)return 'Indexed connected island cannot be isolated safely.';
   const w=weightsAt(o,list);
   const chans=this.a.info.chains||[],weights=w.map(row=>row.bone+' '+(row.weight*100).toFixed(1)+'%').slice(0,8).join(', ');
   const bones=new Map([...this.nodes].map(([id,b])=>[b,id]));
   const eligible=w.filter(r=>chans.some(c=>(c.bones||[]).map(String).includes(bones.get(o.skeleton?.bones[r.slot])))).map(r=>r.bone);
   let msg=list.length+' connected indexed vertices. Mean skin influences: '+(weights||'no skinned weights')+'. Spring-associated weighted bones: '+(eligible.join(', ')||'none')+'.';
   if(p.mode==='free'||p.mode==='inspect')return msg+' Source weights unchanged.';
   if(!o.skeleton||!w.length)return msg+' No valid skin palette for editing.';
   if(list.length===pos.count&&!p.detached)return msg+' Whole primitive selected; explicit detached-piece confirmation required.';
   if(!Number.isInteger(p.anchor)||!o.skeleton.bones[p.anchor])return msg+' Pick an explicit anchor from this mesh’s palette.';
   const flex=p.mode==='flex';if(flex&&(!o.skeleton.bones[p.second]||p.second===p.anchor||!this.marks.B||this.marks.B.mesh!==mark.mesh||!list.includes(this.marks.B.vertex)))return msg+' Flexible strap requires B on the same island and a distinct second joint.';
   const a=this.vertex(mark),b=flex?this.vertex(this.marks.B):a.clone();
   if(flex&&a.distanceToSquared(b)<1e-10)return msg+' Endpoints coincide.';
   if(!this.original.has(o))this.original.set(o,{i:geom.attributes.skinIndex,w:geom.attributes.skinWeight});
   const r=this.original.get(o),ids=r.i.clone(),ws=r.w.clone();
   for(const v of list){const [l,h]=flex?anchorWeights(this.vertex({mesh:mark.mesh,vertex:v}),a,b):[1,0];ids.setXYZW(v,p.anchor,flex?p.second:0,0,0);ws.setXYZW(v,l,h,0,0);}
   geom.setAttribute('skinIndex',ids);geom.setAttribute('skinWeight',ws);
   return msg+' Trial only: '+(flex?'two-anchor strap weights':'rigid anchor')+' on selected island. Unselected vertices unchanged.';
 }
 chain(p,kind){
   const kinds=['tail','ears','hair','whiskers','wings'];const c=(this.a.info.chains||[]).find(c=>String(c.id)===String(p.chain));const as=this.a.settings.chains?.[p.chain]?.as||kinds[c?.kind];
   if(!c||as!==kind||c.how==='none'||!c.joint_nodes?.length)return null;
   const map=c.joint_nodes.map(id=>this.nodes.get(String(id)));
   if(map.some(b=>!b||!this.bind.has(b))||new Set(map).size!==map.length)return null;
   const human=new Set(Object.values(this.mp?.human||{}).map(String));
   if(c.joint_nodes.some(i=>human.has(String(i))))return null;
   if(map.some((b,i)=>{if(!i)return false;for(let n=b.parent;n;n=n.parent)if(n===map[i-1])return false;return true;}))return null;
   return map;
 }
 turn(list,angle,axis){
   const v=new T.Vector3(axis==='x'?1:0,axis==='y'?1:0,axis==='z'?1:0),q=new T.Quaternion();
   for(const [i,b] of list.entries()){const n=list.length,share=(n-i)/(n*(n+1)/2);b.quaternion.multiply(q.setFromAxisAngle(v,angle*rad*share)).normalize();}
 }
 pose(sample,t){
   if(!this.mp||!this.mp.caps().clips[sample])return false;
   this.mp.set(sample,{playing:false});this.mp.render(t,false);this.s.model.updateMatrixWorld(true);return true;
 }
 render(kind,p,t){
   this.reset();let message='';if(this.guide)this.guide.visible=false;const neutral={};for(const k of ['A','B','C']){try{neutral[k]=this.vertex(this.marks[k]);}catch{}}
   if(kind==='attachment'){
     message=this.attachment(p);
     if(p.sample!=='idle'&&!this.pose(p.sample,t))message+=' Selected body sample is unavailable.';
   }else if(kind==='breath'){
     const b=this.nodes.get(String(this.mp?.human?.upperChest??this.mp?.human?.chest));const cur=effortAt(t),share=p.enabled?cur.share:.65*(.5-.5*Math.cos(t*2*Math.PI/4.4));
     if(!b||!this.bind.has(b))message='No mapped chest bone. Breath test stays unchanged.';
     else {const s=this.bind.get(b).scale;b.scale.copy(s).multiplyScalar(1+.009*share);message='Illustrative source chest expansion; '+(cur.effort*100).toFixed(0)+'% scripted exertion. '+(p.enabled?'Effort-modulated':'Regular')+' phase. Not an in-game stamina sample.';}
   }else if(kind==='ear'){
     const c=this.chain(p,'ears');if(c&&p.enabled)this.turn(c,p.angle,p.axis);
     message=c?'Explicit '+p.axis.toUpperCase()+' local-axis ear cue '+p.angle+'°; manual glance input, not game gaze.':'Pick a mapped non-humanoid ear chain and explicitly choose its axis.';
   }else if(kind==='wet'){
     const c=this.chain(p,'hair'),wet=p.enabled?p.wet:0,angle=wetAngle(t,wet,p.angle);
     if(c)this.turn(c,angle,p.axis);
     message=c?'Scripted free hair impulse: '+angle.toFixed(2)+'°; damping '+wet.toFixed(2)+'. No hardware/wing or visual-weather changes.':'No selected compatible free hair chain. Source unchanged.';
   }else if(kind==='seat'){
     const c=this.chain(p,'tail');const u=clamp(t,0,1),gain=u*u*(3-2*u);if(c&&p.enabled)this.turn(c,p.angle*gain,p.axis);
     if(c&&p.guide&&this.mp?.body?.forward?.lengthSq()>0.5){
       const h=this.s.height||1.7,at=c[0].getWorldPosition(vec()),forward=this.mp.body.forward.clone().normalize();
       this.guide.position.copy(at).addScaledVector(forward,-h*.16);this.guide.position.y+=h*.16;
       this.guide.scale.set(h*.42,h*.54,h*.07);this.guide.rotation.y=Math.atan2(forward.x,forward.z);this.guide.visible=true;
     }
     message=c?'Authored tail curl '+(p.angle*gain).toFixed(1)+'°. Hypothetical seat preview, not measured cabin clearance.':'No explicit compatible tail selected.';
   }else if(kind==='paw'){
     const ok=this.pose(p.sample,t);message=ok?'Generated source pose. Pick pad, toe & heel. Contact reference is the selected neutral markers, NOT world terrain.':'This source has no supported walking pose. Neutral landmarks still work.';
   }else if(kind==='lip'){
     const morphs=this.exp?.morphs||[],smile=morphs.some(r=>r.valid.happy?.length),mouth=morphs.some(r=>r.valid.VisOpen?.length);
     for(const {o,valid} of morphs){for(const [k,amt] of [['happy',p.enabled?p.face:0],['VisOpen',p.open]])for(const [i,w] of valid[k]||[])o.morphTargetInfluences[i]=clamp(o.morphTargetInfluences[i]+w*amt,-1.5,1.5);}
     message='Authored smile '+(smile?'available':'missing')+'; open viseme '+(mouth?'available':'missing')+'. Pick opposing lip landmarks to measure gap. No inferred phoneme or forced shut mouth.';
   }
   this.s.model.updateMatrixWorld(true);for(const [i,k] of ['A','B','C'].entries()){const o=this.markers[i];if(!o)continue;try{o.position.copy(this.vertex(this.marks[k]));o.visible=true;}catch{o.visible=false;}}
   try{if(this.marks.A&&this.marks.B){const a=this.vertex(this.marks.A),b=this.vertex(this.marks.B);message+=' A–B separation '+(a.distanceTo(b)*1000).toFixed(2)+' preview mm; signed height '+((b.y-a.y)*1000).toFixed(2)+' mm.';if(neutral.A&&neutral.B)message+=' Change from neutral '+((a.distanceTo(b)-neutral.A.distanceTo(neutral.B))*1000).toFixed(2)+' mm.';
      if(kind==='paw'&&neutral.A)message+=' Pad vertical change '+((a.y-neutral.A.y)*1000).toFixed(2)+' preview mm, not world displacement.';
      if(this.marks.C)message+=' B–C ' +(b.distanceTo(this.vertex(this.marks.C))*1000).toFixed(2)+' mm.';}}catch{}
   this.s.draw();return message;
 }
}
