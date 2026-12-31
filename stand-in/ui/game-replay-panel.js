import {Stage} from '/ui/stage.js';
import {BodyReplay,decodeClip,sampleIndex} from '/ui/game-replay.js';
const $=id=>document.getElementById(id), names={jason:'Jason',lucia:'Lucia'}, fileLimit=12*1024*1024;
export function mountReplay({getAvatar,token}){
 const dlg=$('gameReplay'),role=$('replayRole'),source=$('replayModel'),file=$('replayInput'),time=$('replayFrame'),play=$('replayPlay'),label=$('replayStatus'),out=$('replayTime');
 let stage=null,r=null,clip=null,revision=0,clipRevision=0,anim=0,model=false,title='',tag='',frame=0,playing=false;
 const alive=n=>dlg.open&&n===revision;
 const say=s=>{label.textContent=s;};
 const state=()=>{
   const has=!!r&&!!clip;for(const id of ['replayPlay','replayPrev','replayNext','replayFrame','replayRest','replayFit'])$(id).disabled=!has;
   $('replayOpenFile').disabled=!model;
   play.textContent=playing?'Pause':'Play';
   if(!has){out.value='No recording';return;}
   $('replayPrev').disabled=frame<=0;$('replayNext').disabled=frame>=clip.times.length-1;
   out.value=!r.active?'Rest pose':(frame+1)+' / '+clip.times.length+' · '+clip.times[frame].toFixed(3)+' s';
 };
 function pause(){playing=false;if(anim)cancelAnimationFrame(anim);anim=0;state();}
 function cleanup(){clipRevision++;pause();r?.restore();r=null;clip=null;model=false;frame=0;stage?.clear();time.value='0';$('replayInfo').textContent='';state();}
 function drawAt(n){
   if(!clip||!model)return;
   if(!r?.active)r=new BodyReplay(stage,clip);
   n=Math.min(clip.times.length-1,Math.max(0,n));r.setFrame(n);frame=n;time.value=String(frame);state();
 }
 function report(){if(!r)return;
   $('replayInfo').textContent=tag+' · '+title+' · '+clip.label+' · '+r.coverage.weighted+' weighted joints ('+r.coverage.derived+' derived twist) · source '+clip.sourceSha256.slice(0,12)+'.';
   say('Recorded primary body, centered on the actor. Each displayed frame uses its recorded timestamp; separate game normal, glow and surface maps, lighting, cloth, springs, facial shapes and camera are not replayed.');
 }
 function useClip(o,provenance){
   const parsed=decodeClip(o,role.value);
   pause();r?.restore();r=null;clip=null;state();
   const trial=new BodyReplay(stage,parsed);r=trial;clip=parsed;tag=provenance;
   time.max=String(clip.times.length-1);drawAt(0);stage.fullAvatarView();report();
 }
 async function request(path,asJson=false){
   const res=await fetch(path,{headers:{'X-Token':token},cache:'no-store'});
   if(!res.ok){const d=await res.json().catch(()=>({}));throw Error(d.error||'Could not load that local file.');}
   return asJson?res.json():res;
 }
 async function load(){
   const n=++revision;cleanup();say('Loading the selected converted model…');
   const a=getAvatar(), lib=source.value==='library';
   if(lib&&!a){say('Open an avatar in your library first, or choose the assigned game model.');return;}
   if(lib&&!a.builds?.[role.value]){say('No saved conversion for '+names[role.value]+' on this library avatar. You can choose the assigned game model without reconverting.');return;}
   try{
     if(!stage)stage=new Stage($('replayCanvas'),()=>{});
     const res=await request('/api/captured/model/'+role.value+(lib?'?avatar='+encodeURIComponent(a.id):''));
     if(!alive(n))return;
     const len=Number(res.headers.get('content-length'));
     if(!Number.isSafeInteger(len)||len<28||len>96*1024*1024)throw Error('Converted model exceeds preview limits.');
     const filename=decodeURIComponent(res.headers.get('x-standin-model')||''),hash=res.headers.get('x-standin-sha256')||'';
     const buf=await res.blob();if(!alive(n))return;
     const url=URL.createObjectURL(buf);let ok;
     try{ok=await stage.show(url,{kind:'build'});}finally{URL.revokeObjectURL(url);}
     if(!alive(n)||!ok)return;
     model=true;title=(lib?'Library conversion: '+a.name:'Assigned: '+filename)+' ['+hash.slice(0,12)+']';
     state();say('Model ready. Open a local .standpose.json recording for this character. No motion is bundled or simulated.');
   }catch(e){if(alive(n)){model=false;say(e.message||'This converted model cannot be shown.');state();}}
 }
 function open(){
   if(dlg.open)return;
   role.value=getAvatar()?.settings?.target==='lucia'?'lucia':'jason';source.value=getAvatar()?.builds?.[role.value]?'library':'assigned';
   dlg.showModal();void load();
 }
 for(const b of document.querySelectorAll('[data-open-replay]'))b.addEventListener('click',open);
 $('replayClose').onclick=()=>dlg.close();
 dlg.addEventListener('close',()=>{revision++;cleanup();});
 role.onchange=source.onchange=()=>void load();
 $('replayOpenFile').onclick=()=>file.click();
 file.onchange=async()=>{
   const f=file.files?.[0];file.value='';if(!f||!model)return;const n=revision,k=++clipRevision;
   try{if(f.size<=0||f.size>fileLimit)throw Error('Use a local .standpose.json file under 12 MiB.');
     const o=JSON.parse(await f.text());if(alive(n)&&k===clipRevision)useClip(o,'Local file (origin declared by file)');}
   catch(e){if(alive(n)&&k===clipRevision){pause();say('Recording not applied: '+e.message);}}
 };
 time.oninput=()=>{pause();drawAt(Number(time.value));};
 $('replayPrev').onclick=()=>{pause();drawAt(frame-1);};$('replayNext').onclick=()=>{pause();drawAt(frame+1);};
 $('replayRest').onclick=()=>{pause();r?.restore();frame=0;time.value='0';state();};
 $('replayFit').onclick=()=>stage?.fullAvatarView();
 play.onclick=()=>{
   if(playing){pause();return;}if(!clip||!model)return;
   if(!r.active||frame===clip.times.length-1)drawAt(0);
   const origin=performance.now(),start=clip.times[frame],n=revision;playing=true;state();
   const run=ts=>{
     if(!playing||!alive(n))return;
     const next=sampleIndex(clip.times,start+(ts-origin)/1000);if(next!==frame)drawAt(next);
     if(next===clip.times.length-1){pause();return;}anim=requestAnimationFrame(run);
   };anim=requestAnimationFrame(run);
 };
 dlg.addEventListener('keydown',e=>{
   if((e.key!=='ArrowLeft'&&e.key!=='ArrowRight')||!clip||e.target.matches('select,input,textarea'))return;
   e.preventDefault();pause();drawAt(frame+(e.key==='ArrowLeft'?-1:1));
 });
 document.addEventListener('visibilitychange',()=>{if(document.hidden&&playing)pause();});
 state();
}
