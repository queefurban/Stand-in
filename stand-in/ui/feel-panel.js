import { Stage } from '/ui/stage.js';
import { Calibration,VIEWS } from '/ui/feel-calibration.js';
const $=id=>document.getElementById('feel'+id), defaults=()=>({enabled:false,mode:'inspect',detached:false,guide:false,angle:20,axis:'z',wet:1,face:.8,open:0,anchor:0,second:1,chain:'',sample:'idle',t:0});
const info={
 attachment:'Pick a hardware/strap/fur island. Inspect mean actual skin weights, spring-associated joints, model the chosen hard/flexible ownership without editing the source, and measure A–B under a source pose. Indexed seams may split an island. Verify no nearby body belongs to it before enabling a full-primitive trial.',
 breath:'Play a scripted sprint (2–7 s) then rest. Continuous effort and recovery drive a bounded illustrative chest scale, not game telemetry or authored breathing morph conversion.',
 ear:'Select a confirmed ear chain and explicit local rotation axis. Try negative and positive cue angles; each ear needs its own axis check. No recorded gaze is assumed.',
 wet:'Select an independent hair chain; observe its response to a scripted angular impulse at dry and drenched settings. This mechanical example does not sample game water or change actual spring damping.',
 seat:'Select a confirmed tail chain, choose local axis and tuck angle. 0–1 second blends into the authored pose. Optional arbitrary guide on mapped forward axis is not an actual seat. No cabin, seat occupancy, or geometry collision is inferred.',
 paw:'Pick A pad, B toe, C heel on the SAME paw, select a generated source pose, step and measure relative positions. No floor or world-space slip is known.',
 lip:'Pick A upper lip and B corresponding lower lip, optionally C tooth. Sweep the actual available smile and mouth-open shapes. Separation is distance, not mesh penetration or world phoneme detection.'
};
export function mountFeel(bridge){
 const dialog=$('230'),button=document.getElementById('openFeel230'),kind=$('Kind'),fields=$('Controls'),clock=$('Time');
 let stage,cal,a,source,views={},epoch=0,marker=null,timer=0,started=0,playing=false,runtimeState=null,runtimeSerial=0;
 const say=t=>$('Status').textContent=t;
 const active=()=>views[kind.value]||(views[kind.value]={p:defaults(),marks:{}});
 const withEl=(tag,text)=>Object.assign(document.createElement(tag),{textContent:text});
 const guard=(fn)=>{try{fn();}catch(e){say(e.message||'Calibration could not be shown.');}};
 function stop(){playing=false;cancelAnimationFrame(timer);$('Play').textContent='Play sample';}
 function redraw(){if(!cal)return;guard(()=>{const d=active();d.p.t=Number(clock.value);cal.marks=d.marks;
   $('Clock').value=d.p.t.toFixed(2)+' s';$('Metric').textContent=cal.render(kind.value,d.p,d.p.t);});}
 function controls(){
   if(!cal)return;const d=active(),p=d.p,k=kind.value;fields.replaceChildren();$('Hint').textContent=info[k];clock.value=p.t||0;
   function field(name,label,type,config={}){
     const row=withEl('label',label+' '),el=document.createElement(type==='select'?'select':'input');el.dataset.param=name;
     if(type==='select'){for(const [v,t] of config.options){const o=withEl('option',t);o.value=v;el.append(o);}el.value=String(p[name]);}
     else {el.type=type;Object.assign(el,config);if(type==='checkbox')el.checked=!!p[name];else el.value=String(p[name]);}
     const out=withEl('output',type==='range'?String(p[name]):'');
     el.addEventListener('input',()=>{const v=type==='checkbox'?el.checked:type==='range'||type==='number'||name==='anchor'||name==='second'?Number(el.value):el.value;p[name]=v;out.value=String(v);redraw();$('Saved').textContent='Unsaved preview recipe.';});
     row.append(el,out);fields.append(row);
   }
   if(['breath','ear','wet','seat','lip'].includes(k))field('enabled','Enable trial effect','checkbox');
   if(k==='attachment'){
     field('mode','Ownership trial','select',{options:[['inspect','Inspect only'],['rigid','Rigid hardware'],['flex','Flexible two-anchor strap'],['free','Free fur (preserve authored weights)']]});
     field('detached','I confirmed selected whole primitive is separate from body','checkbox');
     let palette=cal.s.meshes[d.marks.A?.mesh]?.skeleton?.bones;
     if(palette?.length){const opts=palette.map((b,i)=>[i,b.name+' ['+i+']']);field('anchor','Anchor A','select',{options:opts});field('second','Anchor B','select',{options:opts});}
   }
   if(k==='attachment'||k==='paw'){const caps=cal.mp?.caps().clips||{};field('sample','Source pose sample','select',{options:['idle','walk','run','sit','crouch'].filter(c=>caps[c]).map(c=>[c,c])});}
   if(['ear','wet','seat'].includes(k)){
      const wanted={ear:'ears',wet:'hair',seat:'tail'}[k],types=['tail','ears','hair','whiskers','wings'];
      field('chain','Explicit chain','select',{options:[['','Choose chain'],...(a.info.chains||[]).filter(c=>(a.settings.chains?.[c.id]?.as||types[c.kind])===wanted&&c.how!=='none').map(c=>[String(c.id),c.name+' ['+c.id+']'])]});
      field('axis','Local axis','select',{options:['x','y','z'].map(c=>[c,c.toUpperCase()])});
      field('angle','Angle °','range',{min:-60,max:60,step:1});
   }
   if(k==='seat')field('guide','Show hypothetical seat backrest','checkbox');
   if(k==='wet')field('wet','Wetness (sample)','range',{min:0,max:1,step:.01});
   if(k==='lip'){field('face','Smile strength','range',{min:0,max:1,step:.01});field('open','Open mouth viseme','range',{min:0,max:1,step:.01});}
   redraw();
 }
 async function runtime(){
   const serial=++runtimeSerial;
   $('RuntimeSave').disabled=true;$('RuntimeOptions').replaceChildren();runtimeState=null;$('NativeInstall').disabled=true;
   try{const n=epoch,d=await bridge.call('/api/native-feel');if(n!==epoch||serial!==runtimeSerial||!dialog.open)return;
     $('RuntimeOptions').replaceChildren();runtimeState=d;const ex=d.experiment||{};$('NativeInstall').disabled=!ex.available||!!ex.blocked;
     $('NativeInstall').textContent=ex.installed?'Restore exact published 2.2.0 DLL':'Install optional experimental DLL';
     $('NativeNote').textContent=ex.available?(ex.blocked||'Requires explicit closed-game action. Original DLL backed up, no model or assignment changes.'):ex.reason||'Native experiment not bundled.';
     $('RuntimeStatus').textContent=d.available?(d.blocked||'Matching native experiment; manual in-game acceptance still needed.'):d.reason;
     for(const c of d.controls||[]){const row=withEl('label',c.label+' · '+c.hint),input=document.createElement('input');input.type='checkbox';input.checked=c.value;input.dataset.nativeKey=c.key;input.disabled=!!d.blocked;row.prepend(input);$('RuntimeOptions').append(row);}
     $('RuntimeSave').disabled=!d.available||!!d.blocked;
   }catch(e){if(serial===runtimeSerial)$('RuntimeStatus').textContent=e.message;}
 }
 $('Runtime').addEventListener('toggle',()=>{if($('Runtime').open)void runtime();});
 $('NativeInstall').onclick=async()=>{
   const e=runtimeState?.experiment;if(!e?.available||e.blocked)return;const action=e.installed?'restore':'install';
   if(!confirm(action==='install'?'Install the compiled experimental native DLL? Game must be closed. All three experiments are off by default unless previously saved in game settings.':'Restore the exact published 2.2.0 native DLL? Existing model assignments and settings remain unchanged.'))return;
   try{$('NativeInstall').disabled=true;await bridge.call('/api/native-feel/mod',{action,sha:e.sha,confirm:true});await runtime();}
   catch(err){await runtime();$('NativeNote').textContent=err.message;}
 };
 $('RuntimeSave').onclick=async()=>{
   const d=runtimeState;if(!d?.available||d.blocked)return;
   const values=Object.fromEntries([...$('RuntimeOptions').querySelectorAll('input')].map(x=>[x.dataset.nativeKey,x.checked]));
   if(!confirm('Change these three experimental settings for ALL avatars? The current game settings will be backed up.'))return;
   try{$('RuntimeSave').disabled=true;const r=await bridge.call('/api/native-feel',{scope:'all-avatars',revision:d.revision,values});await runtime();$('RuntimeStatus').textContent=r.changed?'Saved with exact previous settings backup. Restart the game when ready.':'No changes.';}
   catch(e){$('RuntimeStatus').textContent=e.message;await runtime();}
 };
 async function open(){
   a=bridge.current();$('Saved').textContent='';if(!a){dialog.showModal();say('Open a library avatar first, close this panel and try again.');return;}
   const n=++epoch;dialog.showModal();say('Loading local source rig…');$('Save').disabled=true;
   try{const profile=await bridge.call('/api/avatar/'+a.id+'/feelcalibration');if(n!==epoch||!dialog.open)return;
     source=profile.source;views=profile.views;stage??=new Stage($('Canvas'),()=>{});
     const ok=await stage.show('/files/'+a.id+'/preview.glb?t='+encodeURIComponent(bridge.token)+'&v='+Date.now(),{kind:'source'});
     if(!ok||n!==epoch||!dialog.open)return;
     cal=new Calibration(stage,a);controls();$('Save').disabled=false;$('Saved').textContent=profile.state==='stale'?'Old-source recipe is stale; no marks reapplied.':profile.state==='saved'?'Saved recipe loaded.':'No saved recipe yet.';say('Loaded actual source rig. All trials are local preview only.');if($('Runtime').open)void runtime();
   }catch(e){if(n===epoch)say(e.message||'Source could not load.');}
 }
 function release(){epoch++;stop();cal?.stop();cal=null;stage?.clear();marker=null;runtimeState=null;fields.replaceChildren();$('Metric').textContent='';}
 button.onclick=()=>{if(!dialog.open)void open();};$('Close').onclick=()=>{release();dialog.close();};
 dialog.addEventListener('close',()=>{if(!dialog.open)release();});
 kind.onchange=()=>{stop();controls();};clock.oninput=()=>{stop();redraw();};$('Fit').onclick=()=>stage?.fullAvatarView();$('Play').onclick=()=>{if(!cal)return;if(playing){stop();return;}playing=true;started=performance.now()-1000*Number(clock.value);$('Play').textContent='Pause sample';const loop=ts=>{if(!playing)return;clock.value=String(Math.min(20,(ts-started)/1000));redraw();if(Number(clock.value)>=20){stop();return;}timer=requestAnimationFrame(loop);};timer=requestAnimationFrame(loop);};
 $('Reset').onclick=()=>{stop();if(!cal)return;clock.value='0';const d=active();d.p.enabled=false;d.p.mode='inspect';d.p.sample='idle';d.p.open=0;d.p.t=0;controls();};
 for(const key of ['A','B','C'])$('Mark'+key).onclick=()=>{marker=key;stop();say('Click a source vertex for '+key+'.');};
 $('Clear').onclick=()=>{if(!cal)return;active().marks={};controls();};
 let xy=null;$('Canvas').addEventListener('pointerdown',e=>{xy=[e.clientX,e.clientY];});
 $('Canvas').addEventListener('pointerup',e=>{if(!cal||!marker||!xy||Math.hypot(e.clientX-xy[0],e.clientY-xy[1])>4)return;guard(()=>{const mark=cal.capture(e);if(mark){active().marks[marker]=mark;marker=null;controls();say('Source vertex selected.');}else say('No visible surface selected.');});});
 $('Save').onclick=async()=>{if(!cal)return;const n=epoch;try{await bridge.flush();const r=await bridge.call('/api/avatar/'+a.id+'/feelcalibration',{source,views});if(n===epoch)$('Saved').textContent='Saved for exact source bytes. Preview only; conversion and game unchanged.';}catch(e){if(n===epoch)$('Saved').textContent=e.message;}};
}
