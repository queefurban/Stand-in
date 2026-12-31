// Explicit, authenticated local actions. Shared diagnostics are an allowlisted report, not the internal library response.
export function mountTools221({current,call,flush,choose,confirmRestore}) {
 const $=id=>document.getElementById('tools221'+id),dlg=$(''),role=$('Role'),status=$('Status'),result=$('Results'),saved=$('Saved');
 let busy=false, seq=0, snapshot=null, report=null;
 const aid=()=>current()?.id, url=(id,r)=>'/api/avatar/'+encodeURIComponent(id)+'/recovery?target='+r;
 const line=(tag,t)=>Object.assign(document.createElement(tag),{textContent:t});
 const val=v=>v==null?'Not reported':String(v);
 const format=s=>({verified:'Verified source bytes',stale:'Different source bytes; convert again','legacy-unverified':'Older record; source identity not recorded','source-unavailable':'Source file unavailable','no-build':'Not converted','changed-outside-app':'Source changed outside Stand-In'}[s]||s);
 function enable(){
   $('Inspect').disabled=busy;$('Refresh').disabled=busy||!aid();$('Revision').disabled=busy||!aid();role.disabled=busy;
   $('Pin').disabled=busy||!snapshot?.has_build;$('Restore').disabled=saved.disabled=busy||!saved.value;$('Copy').disabled=busy||!report;
 }
 function draw(d,title){
   report=d;result.replaceChildren();if(!d){enable();return;}
   const c=d.checks,e=d.estimate,t=line('h4',title),pairs=document.createElement('dl');
   const add=(a,b)=>pairs.append(line('dt',a),line('dd',val(b)));
   if(d.source_status)add('Library source',format(d.source_status));
   if(d.build_status)add('Build for '+c.role,format(d.build_status));
   add('Source triangles / vertices',val(c.triangles)+' / '+val(c.vertices));add('Nodes / parts / materials',val(c.nodes)+' / '+c.parts+' / '+c.materials);
   add('Textures / spring chains / mouth channels',val(c.images)+' / '+c.spring_chains+' / '+c.mouth_channels);
   add('Conversion estimate',e.source_complexity+' source geometry; '+e.atlas_side_px+' px atlas ('+e.single_rgba_atlas_mib+' MiB per uncompressed RGBA sheet).');
   add('Prior conversion',e.last_elapsed_s!=null?e.last_elapsed_s+' s on the previous build':'No measured duration available.');
   if(e.last_output_triangles!=null)add('Previous output triangles',e.last_output_triangles);
   if(e.fur_amount!=null)add('Fur',e.fur_amount+' %');
   if(e.fur_last_hairs!=null)add('Hairs in the previous conversion',e.fur_last_hairs);
   const notes=document.createElement('ul');for(const f of d.findings)notes.append(line('li',f));
   result.append(t,pairs,line('small','Atlas memory describes a single sheet, not peak memory, disk usage or a speed guarantee.'),notes);enable();
 }
 function populate(a){saved.replaceChildren();for(const p of a){const o=line('option',(p.kind==='pinned'?'Pinned':'Before restore')+' · '+new Date(p.at*1000).toLocaleString());o.value=p.id;saved.append(o);}
   if(!a.length){const o=line('option','No saved builds');o.value='';saved.append(o);}
 }
 async function refresh(n=seq){
   const id=aid();snapshot=null;populate([]);draw(null);if(!id){status.textContent='Choose a library avatar for recovery, or check a VRM without importing it.';return;}
   const d=await call(url(id,role.value));if(n!==seq||!dlg.open)return;
   snapshot=d;populate(d.saved);draw(d.doctor,'Selected library avatar');enable();
 }
 async function task(fn){
   if(busy)return;const n=++seq;busy=true;status.textContent='Working…';enable();
   try{await fn(n);if(n===seq&&status.textContent==='Working…')status.textContent='Ready.';}
   catch(e){if(n===seq)status.textContent=e.message||'This operation did not finish.';}
   finally{if(n===seq){busy=false;enable();}}
 }
 document.getElementById('openTools221').onclick=()=>{if(dlg.open)return;role.value=current()?.settings?.target==='jason'?'jason':'lucia';dlg.showModal();void task(refresh);};
 $('Close').onclick=()=>dlg.close();dlg.addEventListener('close',()=>{seq++;busy=false;snapshot=report=null;populate([]);result.replaceChildren();});
 role.onchange=$('Refresh').onclick=()=>void task(refresh);
 $('Inspect').onclick=()=>$('Input').click();$('Input').onchange=()=>{const f=$('Input').files[0];$('Input').value='';if(f)void task(async n=>{
   const d=await call('/api/import-check?target='+role.value,f,true);if(n!==seq)return;draw(d,'Selected file (not imported)');status.textContent='File checked without creating a library entry.';
 });};
 $('Revision').onclick=()=>$('RevisionInput').click();$('RevisionInput').onchange=()=>{const f=$('RevisionInput').files[0];$('RevisionInput').value='';
   if(f&&aid())void task(async n=>{await flush();const d=await call('/api/avatar/'+aid()+'/revision?name='+encodeURIComponent(f.name),f,true);
      if(n!==seq)return;if(!d.changed){status.textContent='Same source bytes. Your existing avatar is unchanged.';return;}
      dlg.close();await choose(d.id);});
 };
 $('Pin').onclick=()=>void task(async n=>{const id=aid();await flush();await call(url(id,role.value),{action:'pin',target:role.value});await refresh(n);if(n===seq)status.textContent='Saved a verified copy of this local build.';});
 $('Restore').onclick=()=>void task(async n=>{const id=aid(),key=saved.value,r=role.value;if(!key)return;
   if(!await confirmRestore()){if(n===seq)status.textContent='Restore cancelled.';return;}if(n!==seq)return;
   await flush();const d=await call(url(id,r),{action:'restore',target:r,id:key});await refresh(n);
   if(n===seq){status.textContent=d.changed?'Local build restored. The installed game model was not changed.':'This exact build is already active.';if(d.changed)await choose(id);}
 });
 $('Copy').onclick=()=>void task(async n=>{if(!report)return;await navigator.clipboard.writeText(JSON.stringify(report,null,2));if(n===seq)status.textContent='Sanitized report copied.';});
 enable();
}
