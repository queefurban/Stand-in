import '/ui/app.js';
const bridge=globalThis[Symbol.for('standin.localtools221')], $=id=>document.getElementById(id);
function clickTab(name){document.querySelector('[data-inspector="'+name+'"]')?.click();}
for(const b of document.querySelectorAll('[data-step]'))b.onclick=()=>{
 if(!bridge.current())return;
 if(b.dataset.step==='ready'){
   const f=document.querySelector('#panel footer');f?.scrollIntoView({block:'nearest'});
   const install=$('install'),convert=$('convert');(install?.disabled?convert:install)?.focus({preventScroll:true});
   for(const x of document.querySelectorAll('[data-step]')){x.classList.toggle('here',x===b);if(x===b)x.setAttribute('aria-current','step');else x.removeAttribute('aria-current');}
 }else clickTab(b.dataset.step);
};
$('openAvatarStudio').onclick=()=>{if(bridge.current())clickTab('avatar');else $('add')?.focus();};
const panel=$('panel');new MutationObserver(()=>{$('guidedSteps').hidden=panel.hidden;}).observe(panel,{attributes:true,attributeFilter:['hidden']});$('guidedSteps').hidden=panel.hidden;
const drawer=$('guidedPreview'),samples=['expressionStudio','motionLab','environmentLab'].map($);
for(const s of samples)s.addEventListener('toggle',()=>{if(s.open&&!drawer.open)drawer.open=true;});
drawer.addEventListener('toggle',()=>{if(!drawer.open)for(const s of samples)s.open=false;});
const search=$('materialSearch'),mats=$('mats');
function searchMaterials(){const q=search.value.trim().toLocaleLowerCase();for(const li of mats.children)li.hidden=!!q&&!String(li.title||li.querySelector('.m span')?.textContent||'').toLocaleLowerCase().includes(q);}
search.oninput=searchMaterials;new MutationObserver(searchMaterials).observe(mats,{childList:true});
const dialog=$('libraryCopy'),list=$('libraryCopyList'),status=$('libraryCopyStatus'),apply=$('libraryCopyApply');let seq=0,records=[],busy=false;
const txt=(el,s)=>el.textContent=s;const node=(tag,text)=>Object.assign(document.createElement(tag),{textContent:text});
const selected=()=>[...list.querySelectorAll('input[type=checkbox]:checked')].map(x=>x.value);
function syncCopy(){apply.disabled=busy||!selected().length;for(const input of list.querySelectorAll('input'))input.disabled=busy||input.dataset.refused==='1'||(input.dataset.conflict==='1'&&!$('libraryCopySeparate').checked);}
async function available(){
 try{const r=await bridge.call('/api/library-copy');$('copyLibraryNote').hidden=!r.available||!r.items?.length;}catch{$('copyLibraryNote').hidden=true;}
}
async function plan(){
 const n=++seq;busy=true;list.replaceChildren();txt(status,'Checking the existing library…');
 try{const p=await bridge.call('/api/library-copy');if(n!==seq||!dialog.open)return;
   records=p.items||[];$('libraryCopySeparate').checked=false;
   if(!p.available){txt(status,p.reason);return;}
   for(const a of records){const label=node('label','');label.className='copy-row';
     const check=document.createElement('input');check.type='checkbox';check.value=a.id;check.checked=!!a.ready&&!a.conflict;check.dataset.conflict=a.conflict?'1':'0';check.dataset.refused=a.ready?'0':'1';check.onchange=syncCopy;
     const name=node('span',a.name),state=node('small',!a.ready?'Cannot safely copy':a.conflict?'Existing destination — skipped unless separate copy chosen':(a.bytes/1048576).toFixed(1)+' MB'+(a.skipped?' · unrelated files skipped':''));name.append(state);label.append(check,name);list.append(label);}
   txt(status,records.length?'Choose the avatars to copy. Original files stay untouched.':'No source avatars were found.');
 }catch(e){if(n===seq)txt(status,e.message);}finally{if(n===seq){busy=false;syncCopy();}}
}
$('openLibraryCopy').onclick=()=>{if(!dialog.open){dialog.showModal();void plan();}};
$('libraryCopyClose').onclick=()=>dialog.close();dialog.addEventListener('close',()=>{seq++;busy=false;});$('libraryCopySeparate').onchange=()=>{if(!$('libraryCopySeparate').checked)for(const c of list.querySelectorAll('[data-conflict="1"]'))c.checked=false;syncCopy();};
apply.onclick=async()=>{const ids=selected();if(!ids.length||busy)return;const n=seq;busy=true;syncCopy();txt(status,'Copying and checking every selected file. Leave the original library unchanged.');
 try{const r=await bridge.call('/api/library-copy',{ids,separate:$('libraryCopySeparate').checked,confirm:true});await bridge.refresh();if(n!==seq)return;
  list.replaceChildren();for(const item of r.results||[])list.append(node('p',item.name+' — '+({copied:'Copied',already:'Already copied',conflict:'Conflict skipped',refused:item.reason||'Not copied'}[item.status]||item.status)));
  txt(status,'Complete. Original avatars and the game were not altered.');
 }catch(e){if(n===seq)txt(status,e.message);}finally{if(n===seq){busy=false;syncCopy();}}
};
void available();

const theme=$('guidedTheme'),setting=$('themeMode');
if(theme&&setting){
 const syncTheme=()=>{theme.value=setting.value||'dark';};
 syncTheme();theme.onchange=()=>{setting.value=theme.value;setting.dispatchEvent(new Event('change'));};
 setting.addEventListener('change',syncTheme);
 new MutationObserver(syncTheme).observe(document.documentElement,{attributes:true,attributeFilter:['data-theme']});
}
