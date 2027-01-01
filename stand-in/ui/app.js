import { Stage } from '/ui/stage.js';
import { EditHistory, equalEdit } from '/ui/edit-history.js';

const $ = (s) => document.querySelector(s);
const inspectorTabs = [...document.querySelectorAll('[data-inspector]')];
function showInspector(name, focus = false) {
  for(const b of document.querySelectorAll('[data-step]')){
    const selected=b.dataset.step===name;
    b.classList.toggle('here',selected);if(selected)b.setAttribute('aria-current','step');else b.removeAttribute('aria-current');
  }
  const active = inspectorTabs.find(tab => tab.dataset.inspector === name);
  if (!active) return;
  for (const tab of inspectorTabs) {
    const selected = tab === active;
    tab.setAttribute('aria-selected', String(selected));
    tab.tabIndex = selected ? 0 : -1;
    document.getElementById(tab.getAttribute('aria-controls')).hidden = !selected;
  }
  $('#panel .scroll').scrollTop = 0;
  if (focus) active.focus();
}
inspectorTabs.forEach((tab, index) => {
  tab.addEventListener('click', () => showInspector(tab.dataset.inspector));
  tab.addEventListener('keydown', event => {
    const last = inspectorTabs.length - 1;
    const next = {Home: 0, End: last, ArrowLeft: (index + last) % (last + 1), ArrowRight: (index + 1) % (last + 1)}[event.key];
    if (next === undefined) return;
    event.preventDefault();
    showInspector(inspectorTabs[next].dataset.inspector, true);
  });
});
function filterParts() {
  const query = $('#partSearch').value.trim().toLowerCase();
  let matches = 0;
  for (const part of $('#parts').children) {
    part.hidden = !part.querySelector('label').textContent.toLowerCase().includes(query);
    if (!part.hidden) matches++;
  }
  $('#partMatches').hidden = !query || matches > 0;
}
$('#partSearch').addEventListener('input', filterParts);


const params = new URLSearchParams(location.search);
if (params.get('t')) { sessionStorage.token = params.get('t'); history.replaceState(null, '', '/'); }
const T = sessionStorage.token || '';
const NAME = { jason: 'Jason', lucia: 'Lucia' };
const num = (n) => n.toLocaleString('en-US');

let S = { avatars: [], job: {}, game: {} }; // everything the program knows
let A = null; // the avatar that is open
// Optional panels attach after the base editor is ready; a failed viewer must not prevent editing.
globalThis[Symbol.for('standin.localtools221')] = Object.freeze({current:()=>A,token:T,call,flush:()=>flushEdits(),refresh:async()=>{await refresh();},
  choose:async id=>{await refresh();await open(id);},
  confirmRestore:()=>ask('Restore this saved conversion?','The current local build will be saved first. The game install and avatar options will not change.','Restore build')});
let show = 'source';
let openNumber = 0, loadNumber = 0, shownAvatar = null, authoredNormals = false;
let frameQueued = false, dirtySaveId = null, webglAvailable = true;
const onAvatar = (id) => A?.id === id;
let poseAvailable = { tail: false, ears: false };
let picked = null,pickSerial=0,pickCache=new Map(),pickCacheSize=0;
let pieces = {}; // part -> [{ seed, triangles }] of the open avatar

// Editor undo is scoped to one avatar and this open session. It cannot undo installs,
// conversions, game settings, binary source changes, or camera/playback navigation.
const editHistory = new EditHistory();
let historyBusy=false,rangeGesture=null,rangeSerial=0;
const historyFields=['name','target','hidden','cut','detail','shine','glows','chains','options','shapes','fur'];

function historyPatch(changed) {
  const p={};
  const clamp=(v,a,b)=>Math.max(a,Math.min(b,+v));
  for(const k of historyFields) if(Object.prototype.hasOwnProperty.call(changed,k)) {
    const v=changed[k];if(v===undefined)continue;
    switch(k) {
      case 'name': if(typeof v==='string'&&v.trim())p.name=v.trim().slice(0,80);break;
      case 'hidden':p.hidden=[...new Set(v)].sort();break;
      case 'cut':p.cut=Object.fromEntries(Object.entries(v).filter(([,x])=>x?.length)
        .map(([id,x])=>[id,[...new Set(x.map(Number))].sort((a,b)=>a-b).slice(0,500)]));break;
      case 'detail':p.detail=Object.fromEntries(Object.entries(v).map(([i,x])=>[i,clamp(x,.25,4)]).filter(([,x])=>Math.abs(x-1)>1e-3));break;
      case 'shine':p.shine=Object.fromEntries(Object.entries(v).filter(([,x])=>x!=='normal'));break;
      case 'chains':p.chains=Object.fromEntries(Object.entries(v).map(([i,x])=>{
        const y={};if(x.as)y.as=x.as;if(x.soft&&Math.abs(x.soft-1)>1e-3)y.soft=clamp(x.soft,.25,4);
        return [i,y];
      }).filter(([,x])=>Object.keys(x).length));break;
      case 'glows':p.glows=Object.fromEntries(Object.entries(v).flatMap(([i,x])=>{
        if(!x||!['file','off','all','color'].includes(x.how))return [];
        const y={how:x.how,power:Number.isFinite(x.power)?clamp(x.power,.05,1):1};
        if(x.how==='color') {
          y.colors=(x.colors||[]).filter(c=>typeof c==='string'&&/^#[0-9a-f]{6}$/i.test(c)).map(c=>c.toLowerCase()).slice(0,6);
          if(!y.colors.length)return [];
          y.range=Number.isFinite(x.range)?clamp(x.range,.05,1):.35;
        }
        return [[i,y]];
      }));break;
      case 'options':p.options=Object.fromEntries(Object.entries(v).map(([i,x])=>[i,typeof x==='number'&&S.ranges?.[i]?clamp(x,...S.ranges[i]):x]));break;
      default:p[k]=structuredClone(v);
    }
  }
  return p;
}
function historySnapshot(a=A) { return a?historyPatch({name:a.name,...a.settings}):{}; }
function historyRebase(force=false) {
  if(A)editHistory.rebase(A.id,historySnapshot(),force);
  drawHistoryButtons();
}
function historyUsable() {
  return !!A&&!historyBusy&&$('#busy')?.hidden!==false&&!S.job?.on&&!Array.from(document.querySelectorAll('dialog[open]')).length;
}
function drawHistoryButtons() {
  const ok=historyUsable();
  for(const kind of ['undo','redo']) {
    const b=$('#'+kind+'Edit');if(!b)continue;
    const entry=ok&&editHistory.peek(A.id,kind);
    const shortcut=kind==='undo'?'Ctrl+Z':'Ctrl+Y / Ctrl+Shift+Z';
    b.disabled=!entry;
    b.title=entry?(kind==='undo'?'Undo ':'Redo ')+entry.label+' ('+shortcut+')':kind==='undo'?'Undo editor edits only ('+shortcut+')':'Redo editor edits only ('+shortcut+')';
  }
}
function recordEdit(change,meta={}) {
  if(!A||meta.noHistory)return;
  editHistory.record(A.id,historyPatch(change),meta,historySnapshot());
  drawHistoryButtons();
}
function pointerRange(key) { if(A)rangeGesture={id:A.id,key,token:++rangeSerial}; }
function finishRange() { rangeGesture=null; }
function rangeMeta(key,label) {
  const g=rangeGesture;
  return g&&g.id===A?.id&&g.key===key?{group:'pointer:'+g.token,pointer:true,label}:{group:'keyboard:'+key,label};
}
function bindRangeHistory(input,key) {
  input.onpointerdown=()=>pointerRange(typeof key==='function'?key():key);
  input.onpointerup=()=>{const g=rangeGesture;setTimeout(()=>{if(rangeGesture===g)finishRange();},0);};
  input.onpointercancel=finishRange;
  return input;
}
addEventListener('pointerup',()=>{const g=rangeGesture;setTimeout(()=>{if(rangeGesture===g)finishRange();},0);},true);
addEventListener('pointercancel',finishRange,true);
function recordExpressionLevel(preset,before,after,meta) {
  const key='expression:'+preset;
  const seed={...historySnapshot(),[key]:before};
  editHistory.record(A.id,{[key]:after},meta,seed);drawHistoryButtons();
}
function historyTextField(el) {
  return !!(el?.isContentEditable||el?.closest?.('[contenteditable]:not([contenteditable="false"])')||
    el?.tagName==='TEXTAREA'||(el?.tagName==='INPUT'&&['text','search','password','email','number','tel','url'].includes(el.type)));
}
function historyShortcut(e) {
  if(e.defaultPrevented||e.isComposing||e.altKey||!(e.ctrlKey||e.metaKey)||historyTextField(e.target))return;
  const key=e.key.toLowerCase(),direction=key==='z'?(e.shiftKey?'redo':'undo'):key==='y'&&!e.shiftKey?'redo':null;
  if(!direction||!historyUsable()||!editHistory.peek(A.id,direction))return;
  e.preventDefault();void performHistory(direction);
}
addEventListener('keydown',historyShortcut,true);
for(const kind of ['undo','redo']) { const b=$('#'+kind+'Edit');if(b)b.onclick=()=>void performHistory(kind); }

async function historyPieces(id,cut,revision,opening) {
  const result={};
  for(const [part,seeds] of Object.entries(cut))for(const seed of seeds) {
    const r=await call('/api/avatar/'+id+'/piece',{part,triangle:seed});
    if(!onAvatar(id)||openNumber!==opening||editHistory.revision(id)!==revision)return null;
    (result[part] ||= []).push({seed,triangles:r.triangles});
  }
  return result;
}
function replaceLocalField(k,v) {
  if(k==='name'){A.name=v;return;}
  const current=A.settings[k];
  if(current&&v&&typeof current==='object'&&!Array.isArray(current)&&!Array.isArray(v)) {
    for(const old of Object.keys(current))delete current[old];Object.assign(current,structuredClone(v));
  } else A.settings[k]=structuredClone(v);
}
async function performHistory(direction) {
  if(!historyUsable())return;
  const id=A.id,entry=editHistory.peek(id,direction);if(!entry)return;
  const patch=structuredClone(entry[direction==='undo'?'before':'after']);
  const revision=editHistory.revision(id),opening=openNumber;
  let revived=null;
  historyBusy=true;finishRange();drawHistoryButtons();
  try {
    if(patch.cut!==undefined) {
      revived=await historyPieces(id,patch.cut,revision,opening);
      if(!revived||!onAvatar(id)||openNumber!==opening||editHistory.revision(id)!==revision)return;
    }
    if(!onAvatar(id)||openNumber!==opening||editHistory.revision(id)!==revision)return;
    const action=editHistory.move(id,direction);if(!action)return;
    const old=historySnapshot(), persisted=historyPatch(action.patch), focus=document.activeElement;
    const focusKey=focus?.closest?.('[data-k]')?.dataset?.k;
    for(const [k,v] of Object.entries(persisted))replaceLocalField(k,v);
    if(revived)pieces=revived;
    let expressionChanged=false;
    for(const [k,v] of Object.entries(action.patch))if(k.startsWith('expression:')){
      const preset=k.slice('expression:'.length);expressionLevels.set(id+'/'+preset,structuredClone(v));
      lab?.stopMotion();stopExpressionPlayback();expressionPreset=preset;expressionAvatar=id;
      const panel=$('#expressionStudio');if(panel)panel.open=true;
      expressionChanged=true;
    }
    if(action.patch['lab:environment'])lab?.restoreEnvironment(action.patch['lab:environment']);
    for(const [k,v] of Object.entries(action.patch))if(k.startsWith('lab:gameplay:'))lab?.restoreGameplay(k.split(':')[2],v);
    const keys=Object.keys(persisted), opts=keys.includes('options')?Object.keys(A.settings.options).filter(k=>!equalEdit(old.options?.[k],A.settings.options[k])):[];
    const sourceChange=expressionChanged||keys.some(k=>['hidden','cut','shine','glows'].includes(k))||
      opts.some(k=>k==='normal_strength'||k==='glow'||(k==='tail_angle'&&poseAvailable.tail)||(k==='ear_angle'&&poseAvailable.ears));
    if(Object.keys(persisted).length)void save(persisted,{noHistory:true});
    if(show==='build'&&sourceChange){show='source';unpick();void load(true);}
    else if(show==='build'&&keys.includes('target'))void load(true);
    else if(show==='source') {
      if(keys.includes('hidden')||keys.includes('cut')) {stage.hidden=new Set(A.settings.hidden);stage.cut=cuts();stage.apply();furView();unpick();}
      if(keys.includes('shine'))for(const m of new Set([...Object.keys(old.shine||{}),...Object.keys(A.settings.shine)]))stage.shine(+m,A.settings.shine[m]||'normal');
      if(keys.includes('glows'))for(const m of new Set([...Object.keys(old.glows||{}),...Object.keys(A.settings.glows)]))stage.glow(+m,A.settings.glows[m]||null);
      for(const k of opts)previewOption(k,A.settings.options[k]);
      if(keys.includes('shapes'))void shapeView();
      if(keys.includes('chains'))applyDraftPose();
      if(expressionChanged||keys.includes('hidden')||keys.includes('cut'))syncExpressions(true);
    }
    drawPanel();
    if(keys.includes('name'))drawLibrary();
    if(focusKey)document.querySelector('[data-k="'+focusKey+'"] input[type="range"]')?.focus({preventScroll:true});
    queuePortrait();
    toast((direction==='undo'?'Undid ':'Redid ')+action.label+'.');
  } catch(e){toast(e.message||'Could not update edit history.',true);}
  finally{historyBusy=false;drawHistoryButtons();}
}


// ---------------------------------------------------------------- talking to the local program
async function call(path, body, raw) {
  const r = await fetch(path, body === undefined ? { headers: { 'X-Token': T } } : { method: 'POST', headers: { 'X-Token': T }, body: raw ? body : JSON.stringify(body) }).catch(() => null);
  if (!r) throw new Error('Stand-In has stopped. Close this window and start it again.');
  const d = await r.json().catch(() => ({ error: 'Stand-In gave an answer that makes no sense.' }));
  if (!r.ok) throw new Error(d.error || 'That didn\'t work.');
  return d;
}
const file = (p, version = Date.now()) => `/files/${A.id}/${p}?t=${encodeURIComponent(T)}&v=${encodeURIComponent(version)}`;
const make = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids.filter((k) => k != null)); return e; };
let toastTimer;
function toast(text, bad = false) {
  const t = $('#toast');
  t.textContent = text;
  t.className = bad ? 'on bad' : 'on';
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.className = t.className.replace('on', ''); }, bad ? 9000 : 4500);
}
const guard = (f) => async (...a) => { try { await f(...a); } catch (e) { toast(e.message, true); busy(null); } };
function busy(text) { $('#busy').hidden = !text; $('#busy span').textContent = text || ''; drawHistoryButtons(); }
function ask(title, text, yes) {
  const d = $('#ask');
  d.querySelector('h2').textContent = title;
  d.querySelector('p').textContent = text;
  d.querySelector('.main').textContent = yes;
  d.returnValue = 'no';
  d.showModal();
  return new Promise((ok) => d.addEventListener('close', () => ok(d.returnValue === 'yes'), { once: true }));
}

let stage;
try {
  if (sessionStorage.no3d) throw new Error('3D is switched off for this window'); // for tests while a game needs the graphics card
  stage = new Stage($('#view'), guard(onPick));
  stage.onFur = furSaid;
} catch {
  toast('This window can\'t draw 3D here. Converting and installing still work.', true);
  webglAvailable = false;
  stage = { poseDraft: () => ({ tail: false, ears: false }), shine() {}, portraitFrame: () => false, hasNormalMaps: () => false, show: async () => true, clear() {}, set() {}, apply() {}, light() {}, mark() {}, picture: async () => {}, normalStrength() {}, glow() {}, snapshot: async () => null, hidden: new Set(), cut: {} };
}

// Expression audition is temporary and isolated by avatar + sample. No library/game writes.
const expressionLevels = new Map();
const expressionChannels = ['face','mouth','ears','tail','wings'];
let expressionAvatar = null, expressionPreset = 'neutral', expressionPlaying = false;
function stopExpressionPlayback() { expressionPlaying = false; stage.setExpressionPlaying?.(false); }
function expressionInfo() { return A.swing_from ? {...A.info, chains:[]} : A.info; }
function expressionValues() {
  const key = A.id + '/' + expressionPreset;
  if (!expressionLevels.has(key)) expressionLevels.set(key, {face:1,mouth:1,ears:1,tail:1,wings:1});
  return expressionLevels.get(key);
}
function faceSampleLabel(cap, preset) {
  if (!cap?.byPreset?.[preset]?.face) return 'No mapped face shape for this sample.';
  return ({
    mapped: 'Uses your selected source shapes.',
    clip: 'Uses the matching authored Unity face gesture.',
    components: 'Combines the avatar’s authored face shapes for this sample.',
    authored: 'Uses the authored face pose.'
  })[cap.faceKinds?.[preset]] || 'Uses mapped source face shapes.';
}
function syncExpressions(apply = false) {
  const panel = $('#expressionStudio');
  if (!panel?.querySelectorAll || !A) return;
  if (expressionAvatar !== A.id) { stopExpressionPlayback(); expressionPreset='neutral'; expressionAvatar=A.id; }
  const source = show==='source', ready = webglAvailable && shownAvatar===A.id && source;
  const cap = ready && stage.expressionCapabilities?.(expressionInfo(), A.settings.chains, A.settings.options);
  if (cap && !cap.presets?.[expressionPreset]) { stopExpressionPlayback(); expressionPreset='neutral'; }
  const chosen=panel.open ? expressionPreset : 'neutral';
  if (chosen==='neutral' || !ready) stopExpressionPlayback();
  if (ready && apply && !lab?.motionActive()) {
    stage.expressionDraft?.(chosen,faceLevels(expressionValues()),expressionInfo(),A.settings.chains,A.settings.options);
    stage.setExpressionPlaying?.(expressionPlaying);
  }
  const by = cap?.byPreset?.[chosen] || {};
  const choices=Array.from(panel.querySelectorAll('[data-expression]'));
  for (const b of choices) {
    const key=b.dataset.expression;
    b.disabled=!ready || !cap?.presets?.[key];
    b.setAttribute('aria-pressed', String(key===chosen));
    b.title=b.disabled ? 'No mapped source pose for this sample' : ['neutral','talk'].includes(key) ? '' : faceSampleLabel(cap,key);
  }
  const active = expressionChannels.filter(k=>by[k] && cap?.channels?.[k]);
  for (const row of panel.querySelectorAll('[data-expression-row]')) {
    const k=row.dataset.expressionRow, input=row.querySelector('input'), output=row.querySelector('output');
    const n=Math.round(100*expressionValues()[k]);
    row.hidden=!active.includes(k); input.disabled=row.hidden;
    input.value=String(n); input.setAttribute('aria-valuetext',n+' percent'); output.value=n+'%';
  }
  $('#expressionLevels').hidden=!active.length;
  $('#expressionReset').disabled=!active.length || active.every(k=>expressionValues()[k]===1);
  $('#expressionSource').hidden=source || !webglAvailable;
  $('#expressionFullView').disabled=!ready || typeof stage.fullAvatarView!=='function';
  const play=$('#expressionPlayback');
  const canPlay=ready && active.some(k=>expressionValues()[k]>0) && chosen!=='neutral' && typeof stage.setExpressionPlaying==='function';
  const playing=canPlay && !!stage.isExpressionPlaying?.();
  play.disabled=!canPlay;
  play.textContent=playing ? 'Pause motion' : 'Play motion';
  play.title=playing ? 'Pause the expression at the current pose' : 'Loop the selected expression in the source preview';
  const nodes=Number.isInteger(cap?.tailJoints) && active.includes('tail') ? cap.tailJoints : 0;
  const tailLabel=nodes>1 ? ' Mapped '+nodes+'-joint tail preview.' : nodes===1 ? ' Mapped one-joint tail preview.' : '';
  const text=!webglAvailable ? '3D preview is unavailable in this window.' : !source ? 'Last conversion is a frozen model. Expression samples use the original rig.' : !ready ? 'Loading the avatar…' :
    !cap?.available ? 'No supported expression shapes or movable emotion chains were found on this source.' :
    chosen==='neutral' ? 'At rest. Choose an available sample; 100% is its original strength.' :
    chosen==='talk' ? (playing ? 'Looping' : 'Paused on') + ' the mouth shapes available on this avatar. This is a silent sample, not game dialogue.' :
    faceSampleLabel(cap,chosen) + ' ' + (active.some(k=>['ears','tail','wings'].includes(k)) ? 'Appendage motion is a sample on mapped bones, not game physics.' : 'Tune its strength below.') + tailLabel + (playing ? ' Playing.' : ' Paused.');
  if ($('#expressionStatus').textContent!==text) $('#expressionStatus').textContent=text;
  const missing=ready && cap?.available && !cap.channels?.wings ? 'Wings: no independently mapped emotion motion on this rig.' : '';
  $('#expressionMissing').textContent=missing; $('#expressionMissing').hidden=!missing;
}
function bindExpressions() {
  const panel=$('#expressionStudio'); if (!panel?.querySelectorAll) return;
  panel.ontoggle=()=>{if(!panel.open) stopExpressionPlayback(); syncExpressions(true);queuePortrait();};
  for (const b of panel.querySelectorAll('[data-expression]')) b.onclick=()=>{
    if (b.disabled || !A || shownAvatar!==A.id || show!=='source') return;
    lab?.stopMotion(); editHistory.barrier(A.id); finishRange(); expressionPreset=b.dataset.expression; expressionPlaying=expressionPreset!=='neutral'; syncExpressions(true); queuePortrait();
  };
  for (const input of panel.querySelectorAll('[data-expression-level]')) {
    bindRangeHistory(input,()=> 'expression:'+expressionPreset+':'+input.dataset.expressionLevel);
    input.oninput=()=>{
    if (input.disabled || !A || shownAvatar!==A.id || show!=='source') return;
    const n=Number(input.value); if(!Number.isFinite(n)) return;
    const before=structuredClone(expressionValues()),k=input.dataset.expressionLevel;
    expressionValues()[k]=Math.max(0,Math.min(1.5,n/100));
    recordExpressionLevel(expressionPreset,before,structuredClone(expressionValues()),rangeMeta('expression:'+expressionPreset+':'+k,expressionPreset+' '+k+' intensity'));
    syncExpressions(true); queuePortrait();
  };}
  $('#expressionReset').onclick=()=>{ if (!A || shownAvatar!==A.id || show!=='source') return;
    const before=structuredClone(expressionValues());stopExpressionPlayback(); expressionLevels.delete(A.id+'/'+expressionPreset);
    recordExpressionLevel(expressionPreset,before,structuredClone(expressionValues()),{label:expressionPreset+' expression levels reset'});
    syncExpressions(true); queuePortrait(); };
  $('#expressionFullView').onclick=()=>{
    if(!A || shownAvatar!==A.id || show!=='source' || !webglAvailable) return;
    if(!stage.fullAvatarView?.()) toast('The full avatar view could not be fitted. Try Reset view.');
    queuePortrait();
  };
  $('#expressionPlayback').onclick=()=>{
    if(!A || shownAvatar!==A.id || show!=='source' || $('#expressionPlayback').disabled) return;
    expressionPlaying=!stage.isExpressionPlaying?.();
    stage.setExpressionPlaying?.(expressionPlaying);
    syncExpressions();queuePortrait();
  };
  $('#expressionSource').onclick=guard(async()=>{if (!A || show==='source' || !webglAvailable) return; show='source'; unpick(); await load(true);});
}
bindExpressions();
const lab = globalThis.StandInLabs?.mount({
  get:()=>({a:A,source:show==='source',ready:!!A&&webglAvailable&&shownAvatar===A.id&&show==='source',webgl:webglAvailable,stage,blocked:!!S.job?.on}),
  call,ask,toast,
  neutral:()=>{stopExpressionPlayback();expressionPreset='neutral';syncExpressions(true);},
  info:()=>A ? expressionInfo() : null,
  showGameplay,
  bindRangeHistory,rangeMeta,
  record:(before,after,meta)=>{if(!A||equalEdit(before,after))return;editHistory.record(A.id,{'lab:environment':after},meta,{...historySnapshot(),'lab:environment':before});drawHistoryButtons();},
  recordGameplay:(role,before,after,meta)=>{if(!A||equalEdit(before,after))return;const k='lab:gameplay:'+role;editHistory.record(A.id,{[k]:after},meta,{...historySnapshot(),[k]:before});drawHistoryButtons();},
  async onRigSaved(id){
    await flushEdits(); if(!onAvatar(id))return;
    const next=await call('/api/avatar/'+encodeURIComponent(id));
    if(!onAvatar(id))return;A.info=next.info;A.builds=next.builds;
    drawPanel(); await load(true);
  }
});

// ---------------------------------------------------------------- the library
function drawLibrary() {
  $('#library').replaceChildren(...S.avatars.map((a) => {
    const where = ['jason', 'lucia'].filter((t) => S.game.targets?.[t]?.avatar === a.id).map((t) => NAME[t]);
    const pic = a.thumb ? make('img', { src: `/files/${a.id}/thumb.png?t=${encodeURIComponent(T)}`, alt: '' }) : make('span', { className: 'blank' });
    const b = make('button', { title: a.name }, pic, make('span', {}, make('strong', { textContent: a.name }),
      make('small', { textContent: where.length ? `In the game as ${where.join(' and ')}` : a.built.length ? 'Converted' : 'Not converted yet' })));
    if (A && A.id === a.id) b.setAttribute('aria-current', 'true');
    b.onclick = guard(() => open(a.id));
    return make('li', {}, b);
  }));
}

// what a character is in the game: an avatar's file, or nobody's
const called = (f) => (f === 'none.glb' ? 'the original' : f.replace(/\.(glb|vrm)$/i, ''));
function drawGame() {
  const g = S.game, box = $('#game');
  if (!g.found) { box.replaceChildren(make('span', { textContent: 'No game with the avatar mod found. Install the mod first, or set the folder in Settings.' })); return; }
  box.replaceChildren(...['jason', 'lucia'].filter((t) => g.targets?.[t]).map((t) => {
    const s = g.targets[t], a = S.avatars.find((x) => x.id === s.avatar);
    const e = make('span', { className: t }, make('b', { textContent: NAME[t] }), ` is ${a ? a.name : called(s.file)}`);
    if (s.ours) {
      const back = called(s.back_to);
      const u = make('button', { textContent: 'Undo', title: `Back to ${back}` });
      u.onclick = guard(async () => {
        if (!await ask(`Put back ${back}?`, `${NAME[t]} goes back to how it was before this install. ${a ? a.name + ' stays in your library.' : ''}`, 'Put it back')) return;
        const r = await call('/api/undo', { target: t });
        take(r);
        toast(`${NAME[t]} is ${called(r.result.file)} again.` + (r.result.kept.length ? ` Kept because they were edited: ${r.result.kept.join(', ')}` : ''));
      });
      e.append(u);
    }
    return e;
  }));
}

function take(s) { S = s; const label=$('#buildLabel');if(label)label.textContent=s.build_label||s.version||''; drawLibrary(); drawGame(); drawMode(); if (A) drawFooter(); }
const refresh = async () => take(await call('/api/state'));

const add = guard(async (f) => {
  if (!f) return;
  if (!/\.vrm$/i.test(f.name)) throw new Error('That isn\'t a VRM file. Export your avatar as VRM first.');
  busy(`Reading ${f.name}`);
  const a = await call(`/api/import?name=${encodeURIComponent(f.name)}`, f, true);
  await refresh();
  await open(a.id);
});

// ---------------------------------------------------------------- one avatar
async function open(id) {
  lab?.leave(); stopExpressionPlayback();
  const mine = ++openNumber;
  finishRange(); busy('Opening');
  await flushEdits();
  if (mine !== openNumber) return;
  waiting.clear();
  slotFor = null; maps = [];
  pickGlow(false);
  busy('Opening');
  unpick();
  const next = await call(`/api/avatar/${id}`);
  if (mine !== openNumber) return;
  ++loadNumber;
  A = next;
  historyRebase();
  shownAvatar = null; poseAvailable = { tail: false, ears: false };
  authoredNormals = false;
  stage.set('authoredNormals', false);
  pieces = {};
  $('#empty').hidden = true;
  $('#panel').hidden = $('#tools').hidden = false;
  $('main').classList.remove('bare');
  show = 'source';
  drawPanel();
  drawLibrary();
  for (const [part, seeds] of Object.entries(A.settings.cut)) {
    for (const s of seeds) {
      const result = await call(`/api/avatar/${id}/piece`, { part, triangle: s });
      if (mine !== openNumber) return;
      (pieces[part] ||= []).push({ seed: s, triangles: result.triangles });
    }
  }
  await load();
}

async function load(keepView = false) {
  if (!A) return;
  const mine = ++loadNumber;
  unpick();pickCache=new Map();pickCacheSize=0;
  lab?.leavePreview(); stopExpressionPlayback();
  shownAvatar = null;
  syncExpressions();
  try { await loadModel(keepView, mine); } catch (e) {
    if (mine !== loadNumber) return;
    console.error(e);
    stage.clear();
    syncExpressions(); lab?.sync(); tools();
    toast('This model can\'t be shown here, but it can still be converted.', true);
    busy(null);
  }
}

async function loadModel(keepView, mine) {
  peek = null; clearTimeout(moodTimer); moodTimer = 0;
  const id = A.id, t = A.settings.target, b = A.builds[t];
  if (show === 'build' && !b) show = 'source';
  busy('Loading the model');
  tools();
  stage.hidden = new Set(A.settings.hidden);
  stage.cut = cuts();
  if (show === 'source') {
    if (!await stage.show(file('preview.glb'), { kind: 'source', normalStrength: A.settings.options.normal_strength, keepView })) return;
    if (!onAvatar(id) || mine !== loadNumber) return;
    for (const [m, slots] of Object.entries(A.textures)) for (const [slot, f] of Object.entries(slots)) {
      if (!onAvatar(id) || mine !== loadNumber) return;
      await stage.picture(+m, slot, file(`textures/${f}`));
    }
    if (!onAvatar(id) || mine !== loadNumber) return;
    stage.hidden = new Set(A.settings.hidden); stage.cut = cuts(); stage.apply();
    stage.normalStrength(A.settings.options.normal_strength);
    await shapeView();
    if (!onAvatar(id) || mine !== loadNumber) return;
    applyDraftPose();
    stage.set('authoredNormals', authoredNormals);
    stage.set('glow', A.settings.options.glow !== false);
    for (const [m, v] of Object.entries(A.settings.shine)) stage.shine(+m, v);
    for (const [m, g] of Object.entries(A.settings.glows)) stage.glow(+m, g);
    const entry = S.avatars.find((x) => x.id === id);
    if (entry && !entry.thumb) {
      const pic = await stage.snapshot();
      if (pic && onAvatar(id) && mine === loadNumber) { await call(`/api/avatar/${id}/thumb`, pic, true); entry.thumb = true; drawLibrary(); }
    }
  } else {
    const sheets = {};
    if (b.pictures.includes('model_s.tex')) sheets.surface = file(`build/${t}/model_s.tex`);
    if (b.pictures.includes('sheet_n.png')) sheets.normal = file(`build/${t}/sheet_n.png`);
    if (b.pictures.includes('sheet_e.png')) sheets.glow = file(`build/${t}/sheet_e.png`);
    if (!await stage.show(file(`build/${t}/model.glb`), { kind: 'build', sheets, keepView })) return;
    if (b.pictures.includes('model_coatpreview.bin')) await stage.builtFur?.(file(`build/${t}/model_coatpreview.bin`));
  }
  if (!onAvatar(id) || mine !== loadNumber) return;
  shownAvatar = id;
  furStatus();
  syncExpressions(true); lab?.sync(true);
  tools(); queuePortrait();
  busy(null);
}

// A drag is an edit to the source, never to the frozen converted mesh.
// Switch views only on an actual supported edit, preserving the comparison camera.
function liveEdit(apply) {
  if (show !== 'source') { show = 'source'; unpick(); void load(true); }
  else apply();
  queuePortrait();
}
function applyDraftPose() {
  // A borrowed spring map can have a different node layout. The converter owns that case.
  const v = V();
  poseAvailable = stage.poseDraft?.(A.swing_from ? [] : A.info.chains, v.chains, v.options, v.target) || { tail: false, ears: false };
  if (shownAvatar === A.id) syncExpressions(true);
  for (const k of Object.keys(POSE)) for (const row of document.querySelectorAll(`[data-k="${k}"]`)) {
    const mode = scopeOf(k); row.dataset.preview = mode;
    const label = row.querySelector('.preview-scope'); if (label) label.textContent = scopeText[mode];
  }
}
// ---------------------------------------------------------------- showing what a slider does
// `peek` puts other values in front of the settings for as long as a Before button is held. Nothing is saved.
let peek = null;
const V = () => (peek ? { ...A.settings, ...peek, options: { ...A.settings.options, ...peek.options } } : A.settings);
function setPeek(what) {
  if (!A || (peek === null && !what)) return;
  if (what && (show !== 'source' || shownAvatar !== A.id)) { if (show === 'build' && !what.all) { show = 'source'; unpick(); void load(true); } return; }
  const last = peek; peek = what;
  const v = V(), has = (k) => what?.[k] || last?.[k];
  void shapeView(); applyDraftPose();
  stage.normalStrength(v.options.normal_strength); stage.set('glow', v.options.glow !== false);
  if (has('hidden')) { stage.hidden = new Set(v.hidden); stage.cut = what ? {} : cuts(); stage.apply(); }
  if (has('shine')) for (const m of new Set([...Object.keys(A.settings.shine), ...Object.keys(v.shine)])) stage.shine(+m, v.shine[m] || 'normal');
  if (has('glows')) for (const m of new Set([...Object.keys(A.settings.glows), ...Object.keys(v.glows)])) stage.glow(+m, v.glows[m] || null);
  if (has('fur')) { if (!what?.all && !last?.all) furView(); furSway(); }
  if (has('all')) stage.fur?.show?.(!what && stage.flags?.fur !== false);
  $('#compareAll').classList.toggle('on', !!what); $('#stage').classList.toggle('before', !!what);
  queuePortrait();
}
const started = () => ({ all: true, shapes: {}, chains: {}, shine: {}, glows: {}, hidden: [], fur: { ...FUR_DEFAULT }, options: structuredClone(S.defaults) });
// Held with the mouse, a finger, Space or Enter. Lets go by itself when the window loses the focus.
function bindHold(b, what) {
  let held = false;
  const down = () => { if (!held && A) { held = true; b.setAttribute('aria-pressed', 'true'); setPeek(what()); } }, up = () => { if (held) { held = false; b.setAttribute('aria-pressed', 'false'); setPeek(null); } };
  b.setAttribute('aria-pressed', 'false');
  b.onpointerdown = (e) => { if (e.button) return; e.preventDefault(); b.focus(); b.setPointerCapture?.(e.pointerId); down(); };
  b.onpointerup = b.onpointercancel = b.onlostpointercapture = b.onblur = up;
  b.onkeydown = (e) => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); down(); } };
  b.onkeyup = up;
  b.onclick = (e) => { e.preventDefault(); e.stopPropagation(); };
  return b;
}
function beforeButton(what, name) {
  const b = make('button', { type: 'button', className: 'plain shape-back', textContent: 'Before', title: 'Hold to see it without this change' });
  b.setAttribute('aria-label', `Hold to see the avatar without the change to ${name}`);
  return bindHold(b, what);
}
// Parts swing for a few seconds, so softness and weight can be seen. what: a group or the ids of some chains.
let moodTimer = 0;
function showSwing(what, lean = false) {
  if (shownAvatar !== A.id || A.swing_from) return;
  endMood();
  stage.swingDraft?.(what, { chains: A.info.chains, overrides: A.settings.chains, opts: A.settings.options }, lean);
}
const faceLevels = (l) => ({ ...l, face: l.face * (A.settings.options.face === false ? 0 : V().options.face_strength ?? 1) });
// An expression for a few seconds. levels: what of it is shown, the rest stays still.
function showMood(levels, want) {
  if (shownAvatar !== A.id || !stage.expressionCapabilities) return;
  const cap = stage.expressionCapabilities(expressionInfo(), A.settings.chains, A.settings.options), k = Object.keys(levels)[0];
  const now = expressionPreset !== 'neutral' && $('#expressionStudio').open ? expressionPreset : null;
  const mood = [want, now, 'happy', 'angry', 'surprised', 'sad'].find((m) => m && cap.byPreset?.[m]?.[k]);
  if (!mood) return;
  lab?.stopMotion?.();
  stage.expressionDraft(mood, { face: 0, mouth: 0, ears: 0, tail: 0, wings: 0, ...levels }, expressionInfo(), A.settings.chains, A.settings.options);
  stage.setExpressionPlaying?.(k !== 'face' && k !== 'mouth' || mood === 'talk');
  clearTimeout(moodTimer); moodTimer = setTimeout(endMood, 4000);
}
function endMood() { if (!moodTimer) return; clearTimeout(moodTimer); moodTimer = 0; if (A && shownAvatar === A.id && show === 'source') { stage.expressionDraft?.('neutral', {}, expressionInfo(), A.settings.chains, A.settings.options); syncExpressions(true); } }
// Gameplay sliders are settings of the game. What they do is shown on the original for a few seconds.
let weatherTimer = 0;
function showGameplay(k, v) {
  if (!A || show !== 'source' || shownAvatar !== A.id) return;
  const mood = { native_mood_ear_gain: [{ ears: v }, 'happy'], native_mood_tail_gain: [{ tail: v }, 'happy'], native_face_gain: [{ face: v }], native_face_mouth: [{ mouth: v }, 'talk'], native_viseme_mix: [{ mouth: v }, 'talk'] }[k];
  if (mood) return showMood(...mood);
  if (k !== 'wind_strength' && k !== 'wetness_strength') return;
  const say = (e) => stage.environmentDraft?.(e, expressionInfo(), A.settings.chains, A.settings.options);
  say(k === 'wind_strength' ? { wind: Math.min(v, 1.5) } : { wetness: Math.min(v, 1) });
  clearTimeout(weatherTimer); weatherTimer = setTimeout(() => { if (A && show === 'source') { say({}); lab?.sync?.(true); } }, 4000);
}
bindHold($('#compareAll'), started);
addEventListener('blur', () => setPeek(null));

function compareNormals(on) {
  authoredNormals = !!on;
  stage.set('authoredNormals', authoredNormals);
  updateCompare();
  queuePortrait();
}
function updateCompare() {
  const b = $('#compareNormals');
  if (!b || !A) return;
  const enabled = show === 'source' && webglAvailable && shownAvatar === A.id && stage.hasNormalMaps?.();
  if (!enabled && authoredNormals) { authoredNormals = false; stage.set('authoredNormals', false); }
  b.disabled = !enabled;
  const row = document.querySelector('[data-k="normal_strength"]'), label = row?.querySelector('.preview-scope');
  if (row && label && A.info?.found) {
    const mapped = show === 'source' && webglAvailable && shownAvatar === A.id ? enabled : !!(A.info.found.normals || Object.values(A.textures).some(t => t.normal));
    row.dataset.preview = mapped ? 'live' : 'no-map';
    label.textContent = mapped ? scopeText.live : 'No visible source normal map to preview';
  }
  b.setAttribute('aria-pressed', authoredNormals);
  b.textContent = authoredNormals ? 'Showing 100% · return to my strength' : 'Compare with 100% normals';
}
function queuePortrait() {
  if (frameQueued || !webglAvailable || typeof requestAnimationFrame !== 'function') return;
  frameQueued = true;
  requestAnimationFrame(() => {
    frameQueued = false;
    const c = $('#portraitLive'), msg = $('#portraitLiveNote');
    if (!A || !c || !c.closest('details')?.open || $('#advanced').hidden) return;
    const ok = shownAvatar === A.id && stage.portraitFrame(c, A.settings.options);
    c.hidden = !ok;
    if (msg) msg.textContent = ok ? 'Live framing estimate. The saved picture uses the converted mesh.' : 'Live framing needs a loaded 3D model.';
  });
}

const cuts = () => Object.fromEntries(Object.entries(pieces).filter(([, l]) => l.length).map(([p, l]) => [p, new Set(l.flatMap((x) => x.triangles))]));

let saving = Promise.resolve(), pending = null, slow, editNumber = 0;
function enqueue(edit) {
  saving = saving.then(async () => {
    const a = await call(`/api/avatar/${edit.id}/settings`, edit.value);
    if (onAvatar(a.id) && edit.seq === editNumber) {
      // Update only fields this save owns; slider callbacks keep their objects, and
      // an older settings response cannot overwrite a just-uploaded picture.
      for (const k of Object.keys(edit.value)) {
        if (k === 'name') { A.name = a.name; continue; }
        if (!(k in a.settings)) continue;
        const local = A.settings[k], value = a.settings[k];
        if (local && value && typeof local === 'object' && !Array.isArray(local)) {
          for (const old of Object.keys(local)) delete local[old];
          Object.assign(local, value);
        } else A.settings[k] = value;
      }
      A.builds = a.builds;
      editHistory.reconcile(a.id,historyPatch(Object.fromEntries(Object.keys(edit.value).map(k=>[k,k==='name'?a.name:a.settings[k]]))));
      dirtySaveId = null; drawFooter();
    }
    return true;
  }).catch((e) => { toast(e.message, true); return false; });
  return saving;
}
function flushEdits() {
  clearTimeout(slow);
  if (pending) { const edit = pending; pending = null; enqueue(edit); }
  return saving;
}
function save(change,meta={}) {
  recordEdit(change,meta);
  markEdit();
  flushEdits();
  return enqueue({ id: A.id, value: structuredClone(change), seq: ++editNumber });
}
function markEdit() {
  if (dirtySaveId !== A.id) { dirtySaveId = A.id; drawFooter(); }
}
function saveSoon(change,meta={}) {
  markEdit();
  // Snapshot the ID and values while this avatar is open, not when the timer fires.
  if (pending && pending.id !== A.id) flushEdits();
  const patch = structuredClone(change());
  recordEdit(patch,meta);
  pending = { id: A.id, value: { ...pending?.value, ...patch }, seq: ++editNumber };
  clearTimeout(slow);
  slow = setTimeout(flushEdits, 350);
}

// The front page has what most people need. Everything else waits behind "Advanced settings".
function drawMode() {
  const adv = !!S.advanced;
  document.body.classList.toggle('advanced', adv);
  $('#advanced').hidden = !adv;
  $('#more').setAttribute('aria-expanded', adv);
  $('#more span').textContent = adv ? 'Hide advanced settings' : 'Advanced settings';
}
async function setAdvanced(v) {
  S.advanced = v;
  drawMode();
  if (A) { drawParts(); drawFooter(); queuePortrait(); }
  await call('/api/config', { advanced: v });
}
const list = (l) => (l.length > 1 ? `${l.slice(0, -1).join(', ')} and ${l.at(-1)}` : l[0] || '');

const LEGS = { standard: 'Standard bones', 'separate leg bones': 'Separate leg bones, handled' };

// ---------------------------------------------------------------- body sliders (blendshapes)
const shapeLists=new Map(); // avatar -> what its file has, asked once
let shapeTurn=0,shapeFind='',shapeFaces=false,shapeMost=40;
const shapeDelta=id=>async name=>{
 const r=await fetch(`/api/avatar/${id}/shapes?name=${encodeURIComponent(name)}`,{headers:{'X-Token':T}});
 if(!r.ok)throw new Error('This slider couldn\'t be read from the VRM.');
 return r.arrayBuffer();
};
async function shapeView(){
 if(!A||!stage.shapeDraft)return;
 const id=A.id,turn=++shapeTurn;
 try{if(await stage.shapeDraft({...V().shapes},shapeDelta(id))&&onAvatar(id)&&turn===shapeTurn){clearTimeout(shapeView.fur);shapeView.fur=setTimeout(()=>{if(onAvatar(id)){furView();queuePortrait();}},250);}}
 catch(e){if(onAvatar(id))toast(e.message,true);}
}
function setShape(s,v,meta={}){
 const all={...A.settings.shapes};
 if(Math.abs(v-s.saved)<1e-4)delete all[s.name];else all[s.name]=v;
 A.settings.shapes=all;
 if(meta.soon)saveSoon(()=>({shapes:A.settings.shapes}),meta);else save({shapes:A.settings.shapes},meta);
 $('#shapeState').textContent=shapeCount();
 if(show==='source')void shapeView();
}
const shapeCount=()=>{const n=Object.keys(A?.settings.shapes||{}).length;return n?`${n} changed`:'';};
async function drawShapes(){
 const box=$('#shapeEditor');if(!box||!A)return;
 const id=A.id;$('#shapeState').textContent=shapeCount();
 if(!shapeLists.has(id)){
   try{const list=await call(`/api/avatar/${id}/shapes`);shapeLists.set(id,list);}catch{shapeLists.set(id,[]);}
   if(!onAvatar(id))return;
 }
 const list=shapeLists.get(id);box.hidden=!list.length;if(!list.length)return;
 const root=$('#shapeControls'),rows=make('div',{className:'shape-list'}),said=make('p',{className:'small',role:'status'});
 const now=s=>A.settings.shapes?.[s.name]??s.saved,pct=x=>Math.round(x*100)+' %';
 const row=s=>{
   const r=make('input',{type:'range',min:0,max:1,step:.01,value:now(s)}),o=make('output',{textContent:pct(now(s))});
   r.setAttribute('aria-label',s.name);r.setAttribute('aria-valuetext',pct(now(s)));bindRangeHistory(r,'shape:'+s.name);
   r.oninput=()=>{if(!onAvatar(id))return;if(show!=='source'){show='source';void load(true);}const v=+r.value;o.textContent=pct(v);r.setAttribute('aria-valuetext',pct(v));setShape(s,v,{...rangeMeta('shape:'+s.name,s.name),soon:true});back.hidden=was.hidden=!(s.name in A.settings.shapes);};
   r.onchange=()=>flushEdits();
   const back=make('button',{className:'plain shape-back',textContent:'Reset',title:'Back to '+pct(s.saved),hidden:!(s.name in (A.settings.shapes||{}))});
   back.onclick=()=>{if(!onAvatar(id))return;setShape(s,s.saved,{label:s.name});fill();};
   const was=beforeButton(()=>{const shapes={...A.settings.shapes};delete shapes[s.name];return {shapes};},s.name);was.hidden=back.hidden;
   return make('label',{className:'fur-slider shape-row'},make('span',{textContent:s.name.replace(/_/g,' '),title:s.name}),make('span',{className:'shape-value'},was,back,o),r);
 };
 const fill=()=>{
   const find=shapeFind.toLowerCase().split(/[\s_]+/).filter(Boolean),set=s=>s.name in (A.settings.shapes||{});
   const hit=list.filter(s=>find.length?find.every(w=>s.name.toLowerCase().includes(w)):set(s)||s.saved>0||shapeFaces||!s.face);
   hit.sort((a,b)=>set(b)-set(a)||(b.saved>0)-(a.saved>0)||a.face-b.face);
   rows.replaceChildren(...hit.slice(0,shapeMost).map(row));
   said.textContent=!hit.length?'No slider has that name.':hit.length>shapeMost?`The first ${shapeMost} of ${num(hit.length)}. Type a name to find others.`:'';
   more.hidden=hit.length<=shapeMost;
 };
 const search=make('input',{type:'search',placeholder:'For example: belly, ears, tail',value:shapeFind});search.setAttribute('aria-label','Find a body slider');
 search.oninput=()=>{shapeFind=search.value;shapeMost=40;fill();};
 const faces=make('input',{type:'checkbox',checked:shapeFaces});faces.onchange=()=>{shapeFaces=faces.checked;fill();};
 const more=make('button',{className:'plain',textContent:'Show more'});more.onclick=()=>{shapeMost+=80;fill();};
 const reset=make('button',{className:'plain',textContent:'Reset all body sliders'});
 reset.onclick=()=>{if(!onAvatar(id)||!Object.keys(A.settings.shapes||{}).length)return;A.settings.shapes={};save({shapes:{}},{label:'reset body sliders'});$('#shapeState').textContent='';void shapeView();fill();};
 root.replaceChildren(make('p',{className:'small',textContent:'The blendshapes in your VRM, the ones you know from Unity and VRChat. They change the avatar for good, they can\'t be moved in the game. Unity often forgets their values when it exports a VRM, so set yours here again.'}),
   search,rows,said,more,make('label',{className:'shape-faces'},faces,'Also show faces and expressions'),reset);
 fill();
}

// ---------------------------------------------------------------- detailed fur
const FUR_DEFAULT=Object.freeze({amount:0,mode:'auto',parts:{},length:1,width:1,lift:1,messy:1,face:1,body:1,limbs:1,tail:1,ruff:1,shade:1,sway:1,soft:1});
const FUR_KIND={eyes:'eyes',mouth:'mouth or teeth',nose:'nose',claws:'claws or hooves',horns:'horns',pads:'paw pads',clothes:'clothes',gear:'accessory',private:'left out',clear:'see-through',hair:'already hair',wings:'wing or feathers',fur:'fur',tufts:'modelled fluff',body:'most of the body',unsure:'not sure',loose:'no bones'};
const COAT_MOST=296000,COAT_PER_CM2=16; // a coat of its own: as dense as the best one made by hand
function furConfig(){return {...structuredClone(FUR_DEFAULT),...A?.settings?.fur};}
function furParts(){return A.info.parts.filter(p=>p.skinned&&!A.settings.hidden.includes(p.id));}
function furGuess(id){return A.info.fur?.[id]||[false,'unsure',0];}
function furOn(f,id){return f.parts[id]??(f.mode==='auto'&&furGuess(id)[0]?1:0);}
function furEstimate(f){
 const n=furParts().reduce((n,p)=>n+furGuess(p.id)[2]*furOn(f,p.id),0)*COAT_PER_CM2;
 return Math.round(Math.min(COAT_MOST*f.amount/100,n)/1000)*1000;
}
// the fur in the 3D view: grown here for the original, the converter's own hairs for the last conversion
function furView(){
 if(!A||shownAvatar!==A.id||!stage.growFur)return;
 const f={...furConfig(),...peek?.fur},b=$('[data-tool="fur"]');
 if(b)b.hidden=show==='source'?!f.amount:!A.builds[A.settings.target]?.fur?.coat;
 if(show!=='source')return;
 const parts={},kinds={};
 for(const p of A.info.parts){kinds[p.id]=furGuess(p.id)[1];if(p.skinned&&furOn(f,p.id)>0)parts[p.id]=furOn(f,p.id);}
 const chains=A.swing_from?[]:A.info.chains.map(c=>({id:c.id,joints:c.joint_nodes,tails:c.joint_tails,kind:A.settings.chains[c.id]?.as||['tail','ears','hair','whiskers','wings'][c.kind]}));
 stage.growFur({fur:{...f,parts,mode:undefined,shade:undefined},kinds,chains,height:A.info.height});
}
const furTry={wind:0,wet:0};
function furSway(){const f={...furConfig(),...peek?.fur};stage.swayFur?.({sway:f.sway,soft:f.soft,shade:f.shade,...furTry,...(furBreeze?{wind:Math.max(furTry.wind,.7)}:{})});}
// Movement sliders show nothing on a still coat, so a breeze blows while they are dragged.
let furBreeze=0;
function showFurMove(){clearTimeout(furBreeze);furBreeze=setTimeout(()=>{furBreeze=0;furSway();},4000);furSway();}
function furSaid(p){
 if(p===null)return furView();
 furStatus(false);
}
function setFur(patch,meta={}){
 A.settings.fur={...furConfig(),...patch};
 if(meta.soon)saveSoon(()=>({fur:A.settings.fur}),meta);else save({fur:A.settings.fur},meta);
 furStatus();
}
function setFurPart(id,v,label='fur on a part'){
 const f=furConfig(),parts={...f.parts};
 if(v===(f.mode==='auto'&&furGuess(id)[0]?1:0))delete parts[id];else parts[id]=v;
 setFur({parts},{label});
}
function furStatus(draw=true){
 if(draw)furView();
 if(A&&stage)furSway();
 if(!$('#furEditor')||!A)return;
 const f=furConfig(),b=A.builds?.[A.settings.target],est=$('#furEstimate'),actual=$('#furActual');
 $('#furState').textContent=f.amount?f.amount+' %':'Off';
 if(est){
   const live=show==='source'&&shownAvatar===A.id&&webglAvailable&&f.amount?stage.fur:null,n=live?.count>0?Math.round(live.count/1000)*1000:furEstimate(f);
   est.textContent=!f.amount?'No hairs.':n?`About ${num(n)} hairs.${n>=COAT_MOST*.97?' That is all the game has room for.':''}`:'No part has fur yet. Tick one below.';
   if(f.amount&&live?.busy)est.textContent+=' Drawing…';
   if(f.amount&&live?.count===-1)est.textContent+=' It can\'t be shown on this model here. Convert, then choose Last conversion.';
 }
 if(actual){
   const r=b?.fur;
   actual.hidden=!r&&!f.amount;
   actual.textContent=r?`${b.current&&dirtySaveId!==A.id?'Last conversion':'Previous conversion'}: ${num(r.hairs)} hairs.${r.limit?' The limit was reached, so it is less than you asked for. Hide parts you don\'t need, or pick fewer parts, for thicker fur.':''}`:'The model shows the fur as you change it. The light in the game is different, and Convert finds nose, eyelids, pads and claws more exactly.';
 }
}
function drawFur(){
 if(!A||!$('#furControls'))return;
 const id=A.id,f=furConfig(),root=$('#furControls');
 const slider=(k,label,min,max,step,format,redraw)=>{
   const r=make('input',{type:'range',min,max,step,value:f[k]}),o=make('output',{textContent:format(f[k])});
   r.setAttribute('aria-label',label);bindRangeHistory(r,'fur:'+k);
   r.oninput=()=>{if(!onAvatar(id))return;const v=+r.value;o.textContent=format(v);r.setAttribute('aria-valuetext',format(v));setFur({[k]:v},{...rangeMeta('fur:'+k,label),soon:true});if(k==='sway'||k==='soft')showFurMove();back.hidden=v===FUR_DEFAULT[k];};
   r.onchange=()=>{flushEdits();if(redraw&&onAvatar(id))drawFur();};
   const back=beforeButton(()=>({fur:{[k]:FUR_DEFAULT[k]}}),label);back.hidden=f[k]===FUR_DEFAULT[k]||k==='amount';
   return make('label',{className:'fur-slider'},make('span',{textContent:label}),make('span',{className:'shape-value'},back,o),r);
 };
 const pct=x=>Math.round(x*100)+' %';
 const body=[make('p',{className:'small',textContent:'A dense coat of real hairs in the colours of your avatar. It moves with everything the body does. Jason and Lucia can each have one. What it needs in the launcher folder is put there when you press Install, and Undo takes it out again.'}),
   slider('amount','Fur',0,100,5,x=>x?x+' %':'Off',true),make('p',{id:'furEstimate',className:'small',role:'status'})];
 if(f.amount){
   const mode=make('div',{className:'fur-mode'});mode.setAttribute('role','radiogroup');mode.setAttribute('aria-label','Where the fur grows');
   for(const [v,t] of [['auto','Automatic'],['pick','Pick parts']]){
     const c=make('input',{type:'radio',name:'furMode',checked:f.mode===v});
     c.onchange=()=>{if(!onAvatar(id))return;setFur({mode:v,parts:{}},{label:'where the fur grows'});drawFur();};
     mode.append(make('label',{},c,t));
   }
   body.push(mode,make('p',{className:'small',textContent:f.mode==='auto'?'Furry parts are ticked. Eyes, nose, mouth, pads, claws and skin under clothes stay bare. Change a tick if it guessed wrong.':'Tick the parts that should get fur, or click one on the model and choose Fur here.'}));
   const list=make('div',{className:'fur-surfaces'}),order=furParts().sort((x,y)=>(furGuess(y.id)[0]-furGuess(x.id)[0])||(furGuess(y.id)[2]-furGuess(x.id)[2]));
   for(const p of order){
     const c=make('input',{type:'checkbox',checked:furOn(f,p.id)>0}),name=p.material_name&&p.material_name!==p.name?p.name+' · '+p.material_name:p.name;
     c.onchange=()=>{if(!onAvatar(id))return;setFurPart(p.id,c.checked?1:0);drawFur();};
     list.append(make('label',{},c,make('span',{textContent:name,title:name}),make('small',{textContent:FUR_KIND[furGuess(p.id)[1]]||''})));
   }
   const all=order.reduce((n,p)=>n+furGuess(p.id)[2],0),open_=f.mode==='auto'?order.filter(p=>furGuess(p.id)[1]==='unsure'&&f.parts[p.id]===undefined&&furGuess(p.id)[2]>.03*all).slice(0,4):[];
   if(open_.length)body.push(make('p',{id:'furUnsure',className:'small',textContent:`Not sure about ${open_.map(p=>p.material_name&&p.material_name!==p.name?p.name+' · '+p.material_name:p.name).join(', ')}: no fur there for now. Tick it below if it should have some.`}));
   // the last two only try it out in the 3D view, they aren't settings of the avatar
   const test=(k,label,max,step,format)=>{
     const r=make('input',{type:'range',min:0,max,step,value:furTry[k]}),o=make('output',{textContent:format(furTry[k])});r.setAttribute('aria-label',label);
     r.oninput=()=>{furTry[k]=+r.value;o.textContent=format(furTry[k]);r.setAttribute('aria-valuetext',format(furTry[k]));furSway();};
     return make('label',{className:'fur-slider'},make('span',{textContent:label}),o,r);
   };
   const moving=make('details',{className:'fur-advanced',open:drawFur.moving!==false},make('summary',{textContent:'Movement'}),
     slider('sway','How strongly it moves',0,1.5,.05,x=>x?pct(x):'Off'),slider('soft','Softness',.5,2,.05,pct),
     make('h4',{textContent:'Try it on the model'}),test('wind','Wind',1.5,.05,x=>x?pct(x/1.5):'Off'),test('wet','Water',3,1,x=>['Dry','Damp','Wet','Soaked'][x]),
     make('p',{className:'small',textContent:'In the game the weather, water and the body itself move the fur. Pick a movement under Preview samples, below the model, to see it swing.'}));
   moving.ontoggle=()=>{if(moving.isConnected)drawFur.moving=moving.open;};
   const more=make('details',{className:'fur-advanced',open:drawFur.open===true},make('summary',{textContent:'Advanced settings'}),
     slider('length','Length',.4,2,.05,pct),slider('width','Thickness of a hair',.5,2,.05,pct),slider('lift','Stands off the body',0,2,.05,pct),slider('messy','Messiness',0,2,.05,pct),slider('shade','Darker roots',0,2,.05,x=>x?pct(x):'Off'),
     make('h4',{textContent:'Length by region'}),slider('face','Face',0,2,.05,pct),slider('body','Chest, back and belly',0,2,.05,pct),slider('limbs','Arms and legs',0,2,.05,pct),slider('ruff','Neck ruff',0,2,.05,x=>x?pct(x):'Off'),slider('tail','Tail',0,2,.05,pct));
   const on=order.filter(p=>furOn(f,p.id)>0);
   if(on.length>1){
     more.append(make('h4',{textContent:'Density by part'}));
     for(const p of on){
       const r=make('input',{type:'range',min:.1,max:2,step:.1,value:furOn(f,p.id)}),o=make('output',{textContent:pct(furOn(f,p.id))}),name=p.material_name||p.name;
       r.setAttribute('aria-label','Density of '+name);bindRangeHistory(r,'furpart:'+p.id);
       r.oninput=()=>{if(!onAvatar(id))return;const v=+r.value;o.textContent=pct(v);setFur({parts:{...furConfig().parts,[p.id]:v}},{...rangeMeta('furpart:'+p.id,'fur density'),soon:true});};
       r.onchange=()=>flushEdits();
       more.append(make('label',{className:'fur-slider'},make('span',{textContent:name,title:name}),o,r));
     }
   }
   more.ontoggle=()=>{if(more.isConnected)drawFur.open=more.open;};
   const reset=make('button',{className:'plain',textContent:'Reset fur'});
   reset.onclick=()=>{if(!onAvatar(id))return;setFur(structuredClone(FUR_DEFAULT),{label:'reset fur'});drawFur();};
   body.push(list,moving,more,reset);
 }
 root.replaceChildren(...body,make('p',{id:'furActual',className:'small'}));
 furStatus();
}

function drawPanel() {
  lab?.sync();
  drawFur();
  void drawShapes();
  const i = A.info, f = i.found, s = A.settings;
  $('#name').value = A.name;
  const by = [i.license.author && `By ${i.license.author}`, `VRM ${i.version}`, `${num(i.tris)} triangles`].filter(Boolean).join(', ');
  $('#by').textContent = by + (i.license.modify === 'prohibited' ? '. Its license doesn\'t allow changes, so convert it only if it\'s yours or you have permission.' : i.license.redistribute ? '' : '. Not for passing on to others.');
  const swing = Object.entries(f.swing).map(([k, n]) => `${k} (${n})`).join(', ');
  const rows = { Legs: LEGS[f.legs] || f.legs, Swinging: swing || 'Nothing in the file. Made up from the bone names if possible.', Eyes: f.eyes === 2 ? 'Move' : 'No eye bones', Blinking: f.blink ? 'Yes' : 'No blink shape',
    Mouth: { bone: 'Opens with the jaw bone', shape: 'Opens with the "aa" shape', none: 'Stays closed' }[f.jaw], Glow: f.glow ? 'Emission maps in the file' : 'No emission map in use. Add one under Glow.', Normals: f.normals ? 'Normal maps in the file' : 'None in the file. Add your own below.' };
  $('#found').replaceChildren(...Object.entries(rows).flatMap(([k, v]) => [make('dt', { textContent: k }), make('dd', { textContent: v })]));
  const k = kinds(), o = s.options, moves = [o.springs && k.has('tail') && 'tail', o.springs && k.has('ears') && 'ears', o.springs && k.has('hair') && 'hair or cloth', o.springs && (f.wings || k.has('wings')) && 'wings',
    o.face && f.face?.length > 3 && 'face', o.eyes && f.eyes === 2 && 'eyes', o.jaw && f.jaw !== 'none' && 'mouth'].filter(Boolean);
  const not = [f.eyes !== 2 && 'moving eyes', !f.blink && 'blinking', f.jaw === 'none' && 'a moving mouth'].filter(Boolean);
  $('#moves').textContent = (moves.length ? `Will move: ${list(moves)}. ` : '') + (not.length ? `The file has nothing for ${list(not)}.` : '');
  const pf = i.preflight, warnings = Array.isArray(pf?.warnings) ? pf.warnings : null;
  const notes = [...new Set([...(i.notes || []), ...(warnings || [])])];
  const title = warnings ? make('strong', { textContent: 'VRM preflight: ' + (warnings.length ? warnings.length + ' warning(s)' : 'No input warnings') }) : null;
  const details = pf?.info;
  const stats = details && [details.vertices, details.images, details.binary_bytes].every(Number.isSafeInteger)
    ? make('p', { textContent: details.vertices.toLocaleString() + ' vertices across mesh parts, ' + details.images + ' image(s), ' + (details.binary_bytes / 1048576).toFixed(1) + ' MiB of binary data.' }) : null;
  $('#notes').replaceChildren(...[title, stats, ...notes.map((n) => make('p', { textContent: n }))].filter(Boolean));
  drawParts();
  drawMats();
  drawOpts();
  const own = A.swing_from;
  $('#swing').hidden = !A.settings.options.springs;
  $('#swingText').textContent = own ? `${A.swing_chains} swinging chains come from the second VRM.` : 'If this file swings less than another copy of the same avatar, take the settings from that copy.';
  $('#swingDrop').hidden = !own;
  drawFooter();
}

function drawParts() {
  const s = A.settings,id=A.id;
  drawFur();
  $('#parts').replaceChildren(...A.info.parts.map((p) => {
    const off = s.hidden.includes(p.id), li = make('li', { className: off ? 'off' : '' });
    const c = make('input', { type: 'checkbox', checked: !off });
    c.onchange = () => {
      if(!onAvatar(id))return;
      unpick();
      s.hidden = c.checked ? s.hidden.filter((x) => x !== p.id) : [...s.hidden, p.id];
      if (s.hidden.length === A.info.parts.length) { s.hidden = s.hidden.filter((x) => x !== p.id); toast('At least one part has to stay.', true); }
      liveEdit(() => { stage.hidden = new Set(s.hidden); stage.apply(); syncExpressions(true); });
      drawParts();
      save({ hidden: s.hidden },{label:'part visibility'});
    };
    const title = p.material_name && p.material_name !== p.name ? `${p.name}, ${p.material_name}` : p.name;
    li.append(make('label', { title }, c, make('span', { className: 't', textContent: title }), make('span', { className: 'n', textContent: num(p.tris) })));
    if (A.info.clear?.[p.id]) li.append(make('p', { className: 'small', textContent: off || s.cut[p.id] ? 'Clear layer over the eyes. Left out, because the game would draw it solid.' : 'Clear layer over the eyes. The game draws it solid, so it hides them.' }));
    if (!off && S.advanced) {
      const v = s.detail[p.id] ?? 1, word = (x) => (Math.abs(x - 1) < 0.05 ? 'normal' : `${x < 1 ? x.toFixed(2) : x.toFixed(1)}×`);
      const out = make('span', { textContent: word(v) });
      const r = make('input', { type: 'range', min: -2, max: 2, step: 0.25, value: Math.log2(v) });
      r.setAttribute('aria-label', `Detail of ${title}`);
      bindRangeHistory(r,'detail:'+p.id);
      r.oninput = () => { if(!onAvatar(id))return;const x = 2 ** +r.value; out.textContent = word(x); s.detail[p.id] = x; saveSoon(() => ({ detail: s.detail }),rangeMeta('detail:'+p.id,'part detail')); };
      r.onchange=()=>flushEdits();
      li.append(make('div', { className: 'd' }, 'Detail', r, out), scopeLabel('convert'));
    }
    const n = (pieces[p.id] || []).length || (s.cut[p.id] || []).length;
    if (n && !off) {
      const b = make('button', { className: 'plain', textContent: 'Show again' });
      b.onclick = () => { if(!onAvatar(id))return;delete pieces[p.id]; saveCut(); };
      li.append(make('div', { className: 'cut' }, `${n} ${n === 1 ? 'piece' : 'pieces'} hidden`, b));
    }
    li.onpointerenter = () => stage.light(p.id);
    li.onpointerleave = () => stage.light(null);
    return li;
  }));
  filterParts();
}
function saveCut() {
  unpick();
  A.settings.cut = Object.fromEntries(Object.entries(pieces).filter(([, l]) => l.length).map(([p, l]) => [p, l.map((x) => x.seed)]));
  liveEdit(() => { stage.cut = cuts(); stage.apply(); furView(); });
  drawParts();
  save({ cut: A.settings.cut },{label:'hidden mesh pieces'});
}

// ---------------------------------------------------------------- what glows
let glowPicking = false;
const matName = (i) => A.info.materials.find((m) => m.index === +i)?.name || 'Material';
const inInfo = (i) => A.info.materials.find((m) => m.index === +i) || {};
const glowsBySelf = (i) => !!(A.textures[i]?.glow || inInfo(i).glow), inFile = (i) => glowsBySelf(i) || !!inInfo(i).glow_map;
function setGlow(i, g, later,meta={label:'material glow'}) {
  if (g) A.settings.glows[i] = g; else delete A.settings.glows[i];
  liveEdit(() => stage.glow(+i, g || null));
  const send = () => ({ glows: A.settings.glows });
  if (later) saveSoon(send,meta); else save(send(),meta);
}
function setNight(on) { const b = document.querySelector('[data-tool="night"]'); if (on && b.getAttribute('aria-pressed') !== 'true') b.click(); }
function pickGlow(on) {
  if(glowPicking!==on)unpick();
  glowPicking = on;
  stage.colorPicking=on;stage.pendingPick=null;
  $('#glowPick').setAttribute('aria-pressed', on);
  $('#glowPick').textContent = on ? 'Now click a marking on the avatar' : 'Click what should glow';
  $('#stage').classList.toggle('picking', on);
}
function drawGlow() {
  drawMaps();
  const avatarId=A.id,g = A.settings.glows, ids = A.info.materials.map((m) => m.index).filter((i) => g[i] || inFile(i) || waiting.has(i));
  $('#glowText').textContent = ids.some((i) => inFile(i) && !glowsBySelf(i) && !g[i]) ? 'This VRM has an emission map that is switched off. To use it, choose "Emission map in the file".' : ids.some((i) => !waiting.has(i)) ? 'Night shows it best.' : 'This VRM has no emission map in it, exports often lose it. Add the map here, or click a marking on the avatar and everything in that colour glows.';
  $('#glows').replaceChildren(...ids.map((i) => {
    const s = g[i] || { how: glowsBySelf(i) ? 'file' : 'off', power: 1 }, words = [inFile(i) && ['file', A.textures[i]?.glow ? 'Your emission map' : inInfo(i).glow_map ? 'Emission map in the file' : 'As in the file'], s.colors && ['color', 'Only these colours'], ['off', inFile(i) || s.how !== 'off' ? 'No glow' : 'No map yet'], ['all', 'All of it']].filter(Boolean);
    const how = make('select', {}, ...words.map(([v, t]) => make('option', { value: v, textContent: t, selected: s.how === v })));
    how.setAttribute('aria-label', `How ${matName(i)} glows`);
    how.onchange = () => { if(!onAvatar(avatarId))return;if (how.value === 'all' && !(s.how === 'all')) s.power = Math.min(s.power, 0.4); setGlow(i, how.value === 'off' && !glowsBySelf(i) ? null : { ...s, how: how.value }); if (how.value !== 'off') setNight(true); drawGlow(); };
    const slider = (k, name, lo) => {
      const r = make('input', { type: 'range', min: lo, max: 1, step: 0.05, value: s[k] }), out = make('output', { textContent: pct(s[k]) });
      r.setAttribute('aria-label', `${name} of ${matName(i)}`);
      bindRangeHistory(r,'glow:'+i+':'+k);
      r.oninput = () => { if(!onAvatar(avatarId))return;s[k] = +r.value; out.textContent = pct(s[k]); setGlow(i, { ...s }, true,rangeMeta('glow:'+i+':'+k,'glow '+name)); };
      r.onchange=()=>flushEdits();
      return make('label', {}, make('span', { textContent: name }), r, out);
    };
    const dots = s.how === 'color' ? make('div', { className: 'dots' }, ...s.colors.map((c) => {
      const b = make('button', { title: 'Take this colour off again' });
      b.setAttribute('aria-label', `Take the colour ${c} off again`);
      b.style.background = c;
      b.onclick = () => { if(!onAvatar(avatarId))return;const left = s.colors.filter((x) => x !== c); setGlow(i, left.length ? { ...s, colors: left } : null); drawGlow(); };
      return b;
    })) : null;
    const own = !!A.textures[i]?.glow, pic = make('button', { className: 'plain', textContent: own ? 'Take my emission map off' : inInfo(i).glow_map ? 'Use another emission map' : 'Add emission map', title: 'Black, with only the glowing places painted in. In Unity it is the Emission Map, often called …_Emission.png.' });
    pic.onclick = guard(async () => { if (own) await dropPicture(i, 'glow'); else { slotFor = [A.id, i, 'glow']; $('#pickTex').click(); } });
    return make('li', {}, make('div', { className: 'm' }, make('span', { textContent: matName(i), title: matName(i) }), dots, how), pic, s.how === 'off' ? null : slider('power', 'Brightness', 0.05), s.how === 'color' ? slider('range', 'Similar colours', 0.05) : null);
  }));
  const rest = A.info.materials.filter((m) => !ids.includes(m.index));
  $('#glowAdd').hidden = !rest.length;
  $('#glowAdd').replaceChildren(make('option', { value: '', textContent: 'Or choose a material and its map' }), ...rest.map((m) => make('option', { value: m.index, textContent: m.name })));
}
// Emission maps from the PC: the material is guessed from the file's name, the person confirms.
let maps = [];
const waiting = new Set();  // chosen from the list, no emission map yet: nothing glows until there is one
const plain = (n) => n.toLowerCase().replace(/\.(png|jpe?g)$/, '').replace(/emission|emissive|emiss|emit|glow|material|texture|map|matt?(?![a-z])|vrc/g, '').replace(/[^\p{L}\p{N}]/gu, '');
function alike(a, b) { let best = 0; for (let i = 0; i < a.length; i++) for (let j = i + best + 1; j <= a.length && b.includes(a.slice(i, j)); j++) best = j - i; return best; }
function matFor(name) {
  const l = A.info.materials, f = plain(name), s = l.map((m) => { const n = plain(m.name), k = alike(f, n), raw = alike(name.toLowerCase(), m.name.toLowerCase()) / 1000; return k >= Math.min(3, n.length || 9) ? k / Math.max(f.length, n.length) + raw : 0; }), top = Math.max(...s);
  return l.length === 1 ? l[0].index : top > 0.3 && s.filter((x) => x === top).length === 1 ? l[s.indexOf(top)].index : '';
}
function drawMaps() {
  $('#glowFiles').replaceChildren(...maps.map((e) => {
    const to = make('select', {}, make('option', { value: '', textContent: 'For which material?' }), ...A.info.materials.map((m) => make('option', { value: m.index, textContent: m.name, selected: m.index === e.mat })));
    to.setAttribute('aria-label', `Material for ${e.file.name}`);
    const use = make('button', { textContent: 'Use', disabled: e.mat === '' }), no = make('button', { textContent: 'Cancel' });
    to.onchange = () => { e.mat = to.value === '' ? '' : +to.value; use.disabled = e.mat === ''; };
    use.onclick = guard(async () => { await usePicture(e.file, e.mat, 'glow'); maps = maps.filter((x) => x !== e); drawMaps(); });
    no.onclick = () => { maps = maps.filter((x) => x !== e); drawMaps(); };
    return make('li', {}, make('div', { className: 'm' }, make('span', { textContent: e.file.name, title: e.file.name })), make('div', { className: 'row' }, to, use, no));
  }));
}
$('#glowMap').onclick = () => $('#pickMap').click();
$('#pickMap').onchange = (e) => { maps.push(...[...e.target.files].map((file) => ({ file, mat: matFor(file.name) }))); e.target.value = ''; drawMaps(); };
$('#glowAdd').onchange = (e) => { if (!e.target.value) return; const i = +e.target.value; waiting.add(i); drawGlow(); slotFor = [A.id, i, 'glow']; $('#pickTex').click(); };
$('#glowPick').onclick = guard(async () => {
  if (!glowPicking && show !== 'source') { show = 'source'; unpick(); await load(true); }
  pickGlow(!glowPicking);
});
function glowAt(p) {
  if (!p) return;
  pickGlow(false);
  if (!p.color) { toast(`${matName(p.mat)} has no picture, so it can only glow as a whole.`); return; }
  const s = A.settings.glows[p.mat];
  setGlow(p.mat, { how: 'color', power: s?.how === 'color' ? s.power : 1, range: s?.range ?? 0.35, colors: [...(s?.how === 'color' ? s.colors : []).filter((c) => c !== p.color), p.color].slice(-6) });
  setNight(true);
  drawGlow();
}

const SHINE = [['matte', 'Matte'], ['normal', 'Normal shine'], ['satin', 'Satin'], ['shiny', 'Shiny'], ['wet', 'Wet']];
const SLOTS = { color: 'Colour', normal: 'Normal', glow: 'Glow' };
const scopeText = {
  live: 'Live on the original mesh',
  about: 'Live. Close to what Convert makes, not exact to the millimetre',
  swing: 'Live: the parts swing for a moment while you drag',
  face: 'Live: shows an expression for a moment while you drag',
  portrait: 'Live portrait framing',
  convert: 'See after Convert',
  game: 'Only shows in the game',
  file: 'File size and loading, not a visual change'
};
const conversionOptions = new Set('detail_level sheet hide_covered arms legs shoulders hand_fit palm thumb tail_angle ear_angle wing_spread wing_back wing_size'.split(' '));
const POSE = { tail_angle: 'tail', ear_angle: 'ears', shoulders: 'shoulders', palm: 'palm', thumb: 'thumb', wing_spread: 'wings', wing_back: 'wings', wing_size: 'wings' };
const SWING = { tail_soft: ['tail'], ears_soft: ['ears'], hair_soft: ['hair'], wings_soft: ['wings'], tail_weight: ['tail', true], wing_weight: ['wings', true] };
function scopeOf(k) {
  if (POSE[k] && poseAvailable[POSE[k]]) return ['tail_angle', 'ear_angle'].includes(k) ? 'live' : 'about';
  if (webglAvailable && SWING[k] && !A?.swing_from) return 'swing';
  if (webglAvailable && ['face_strength', 'tail_mood', 'ear_mood'].includes(k)) return 'face';
  if (k === 'normal_strength' || k === 'glow' || (k === 'tail_angle' && poseAvailable.tail) || (k === 'ear_angle' && poseAvailable.ears)) return 'live';
  if (k.startsWith('portrait_')) return 'portrait';
  if (k === 'packed') return 'file';
  return conversionOptions.has(k) ? 'convert' : 'game';
}
function scopeLabel(mode) { return make('small', { className: 'preview-scope', textContent: scopeText[mode] }); }
let slotFor = null;
// Texture changes share the settings write queue. A picker opened for one avatar
// cannot submit to another, nor can a late response swap the selected avatar.
async function changeTexture(id, m, slot, data) {
  await flushEdits();
  if (!onAvatar(id)) return false;
  const task = saving.then(() => call(`/api/avatar/${id}/texture?material=${m}&slot=${slot}`, data, true));
  saving = task.then(() => true, () => false);
  const result = await task;
  editHistory.forget(id);
  if (!onAvatar(id)) return false;
  A.textures = result.textures; A.builds = result.builds;
  historyRebase(true);
  return true;
}
async function dropPicture(m, slot) {
  const id = A.id;
  if (!await changeTexture(id, m, slot, '')) return;
  if (show !== 'source') { show = 'source'; unpick(); }
  if (slot === 'glow' && A.settings.glows[m]?.how === 'file') setGlow(m, null,false,{noHistory:true});
  drawMats();
  if (slot === 'normal') drawOpts();
  drawGlow();
  drawFooter();
  await load(true);
}
function drawMats() {
  const id=A.id;
  $('#mats').replaceChildren(...A.info.materials.map((m) => {
    const own = A.textures[m.index] || {};
    const shine = make('select', { title: 'How shiny this material is in the game' }, ...SHINE.map(([v, t]) => make('option', { value: v, textContent: t, selected: (A.settings.shine[m.index] || 'normal') === v })));
    shine.setAttribute('aria-label', `Shine of ${m.name}`);
    shine.onchange = () => { if(!onAvatar(id))return;A.settings.shine[m.index] = shine.value; liveEdit(() => stage.shine(m.index, shine.value)); save({ shine: A.settings.shine },{label:'material shine'}); };
    return make('li', { title:m.name }, make('div', { className: 'm' }, make('span', { textContent: m.name, title: m.name }), shine), make('div', { className: 's' }, ...Object.entries(SLOTS).map(([k, label]) => {
      const b = make('button', { textContent: own[k] ? `${label}: yours` : m[k] ? `${label}: in file` : label, className: own[k] ? 'own' : m[k] ? 'file' : '' });
      b.title = own[k] ? 'Click to take your picture off again' : 'Click to choose a picture';
      b.onclick = guard(async () => {
        if (own[k]) return dropPicture(m.index, k);
        slotFor = [A.id, m.index, k];
        $('#pickTex').click();
      });
      return b;
    })));
  }));
}

// ---------------------------------------------------------------- the settings
// [option, name, what it does, extra]. A slider's ends come from the program; `show` writes its value.
const pct = (v) => `${Math.round(v * 100)}%`, deg = (v) => (v ? `${v > 0 ? '+' : ''}${v}°` : 'as is'), cm = (v) => (v ? `${v > 0 ? '+' : ''}${v} cm` : 'as is');
const times = (v) => (Math.abs(v - 1) < 0.02 ? 'normal' : `${v < 1 ? v.toFixed(2) : v.toFixed(1)}×`);
const on = (k, name, more) => ({ k, name, more });
const pickOne = (k, name, words, more) => ({ k, name, words, more });
const slide = (k, name, step, show, more, x = {}) => ({ k, name, step, show, more, ...x });
const soft = (k, name, more) => ({ k, name, step: 0.25, show: times, more, log: true }); // evenly to both sides of normal
const swings = () => A.settings.options.springs;
const kinds = () => new Set(A.info.chains.map((c) => A.settings.chains[c.id]?.as || KIND[c.kind]).filter(Boolean));
const KIND = { 0: 'tail', 1: 'ears', 2: 'hair', 3: 'whiskers', 4: 'wings' };
const GROUPS = [
  { name: 'Detail', rows: () => [
    pickOne('detail_level', 'Model', [['full', 'Full'], ['balanced', 'Balanced'], ['light', 'Light']], 'Full keeps up to 65,000 triangles per outfit part. Light runs best and works with older avatar mods.'),
    pickOne('sheet', 'Texture', [['4K', '4096 pixels'], ['8K', '8192 pixels']], 'The larger size needs four times the memory on the graphics card.'),
    on('packed', 'Pack the textures', 'Smaller files that load faster.'), on('hide_covered', 'Take out skin under clothes', 'Leaves more triangles for what you can see.')] },
  { name: 'Body and hands', rows: () => [
    on('arms', 'Arms as long as the game\'s', 'So hands meet wheels, guns and door handles.'),
    pickOne('legs', 'Knees and feet', [['auto', 'Fit to the game if needed'], ['on', 'Always fit'], ['off', 'Keep as they are']]),
    slide('shoulders', 'Shoulders', 5, (v) => `${v}%`, 'How far they move to the game\'s. Raise it if arms tear away from the body.', { auto: 50 }),
    on('hand_fit', 'Move the hands to where the game holds things'),
    A.settings.options.hand_fit && slide('palm', 'Palm room', 0.25, (v) => `${v} cm`, 'Raise it if a phone or gun sinks into the hand, lower it if there is a gap.', { auto: 2.5 }),
    slide('thumb', 'Thumb', 1, deg, 'Higher brings the thumb closer to what the hand holds.'),
    on('fingers', 'Fingers move', 'They follow the character\'s own fingers.'), on('joints', 'Smooth elbows, knees and waist', 'Turn it off if a bent joint looks worse than in your original.'), on('twist', 'Forearms turn with the hands')] },
  { name: 'Tail', when: () => kinds().has('tail'), rows: () => [
    slide('tail_angle', 'Raise or lower', 1, deg), swings() && soft('tail_soft', 'Softness', 'Higher swings further and slower.'),
    swings() && slide('tail_weight', 'Weight', 0.1, times, 'How strongly it hangs and lies on the ground. 0 leaves it floating behind.'), swings() && on('tail_mood', 'Wags when happy')] },
  { name: 'Ears', when: () => kinds().has('ears'), rows: () => [
    slide('ear_angle', 'Tilt', 1, deg, 'Higher tilts them forward, lower lays them back.'), swings() && soft('ears_soft', 'Softness'), swings() && on('ear_mood', 'Show the mood', 'Up when alert, back when angry, down when sad.')] },
  { name: 'Wings', when: () => A.info.found.wings || kinds().has('wings'), rows: () => {
    const back = A.info.found.wings !== 'wrist';
    return [slide('wing_spread', 'Open or fold', 1, deg, 'Higher spreads them, lower folds them in.'), slide('wing_back', back ? 'Raise or lower' : 'Turn back', 1, deg, back ? '' : 'Higher turns them behind the body.'),
      slide('wing_size', 'Size', 0.05, pct), swings() && soft('wings_soft', 'Softness'), swings() && slide('wing_weight', 'Weight', 0.1, times),
      !back && on('cloth', 'Skin between arm and back hangs like cloth', A.settings.options.detail_level === 'light' ? 'Needs Balanced or Full detail.' : 'Turn it off if the wing folds badly.')];
  } },
  { name: 'Hair and swinging parts', rows: () => [
    on('springs', 'Parts swing', 'Hair, ears, tail, wings and loose clothes.'), swings() && on('auto_swing', 'Make up swing where the file has none', 'Goes by the names of the bones.'), swings() && soft('hair_soft', 'Hair and cloth softness')],
  after: () => swings() && drawChains() },
  { name: 'Face', rows: () => [
    on('face', 'Face follows the character\'s', A.info.found.face?.length ? `This file has ${A.info.found.face.length} usable face shapes.` : 'This file has no usable face shapes.'),
    A.settings.options.face && slide('face_strength', 'Strength', 0.1, pct), on('jaw', 'Mouth moves while talking'), on('eyes', 'Eyes move')] },
  { name: 'Surface', rows: () => [
    on('glow', 'Glowing markings', 'Only marked areas glow, never the whole avatar.'), on('smooth_skin', 'No skin grain on fur (Jason)', 'The game puts skin pores on everything Jason wears as skin.')] },
  { name: 'Picture at the character switch', rows: () => [
    slide('portrait_zoom', 'Zoom', 0.05, pct), slide('portrait_turn', 'Turn', 5, (v) => `${v}°`), slide('portrait_height', 'Up or down', 1, cm)], after: () => drawPortrait() },
];
const openGroups = new Set();

// The few settings on the front page, in plain words. The same ones are in their groups below.
const QUICK = [
  () => slide('normal_strength', 'Normal map strength', 0.05, pct,
    (A.info.found.normals || Object.values(A.textures).some((m) => m.normal)
      ? 'Preview in Original. 0% is flat; 100% keeps the authored detail.'
      : 'No source normal map. Add one under Advanced settings > Pictures to tune it. This slider does not change a separately painted or installed game texture.') +
    ' Convert and Install with the game closed to use the change.'),
  () => pickOne('detail_level', 'Quality', [['full', 'Full, looks best'], ['balanced', 'Balanced'], ['light', 'Light, runs best']]),
  () => kinds().has('tail') && slide('tail_angle', 'Tail height', 1, deg),
  () => kinds().has('ears') && slide('ear_angle', 'Ears forward', 1, deg),
  () => (A.info.found.wings || kinds().has('wings')) && slide('wing_spread', 'Wings open', 1, deg),
];
// What people see in the game -> where the setting for it is: [what, group, setting, only when].
const has = (k) => () => kinds().has(k), wings = () => A.info.found.wings || kinds().has('wings');
const LOOKS = [
  ['The avatar doesn\'t show up', null],
  ['The eyes are covered, empty or one flat colour', 'parts', null],
  ['The tail sticks up, drags or swings too much', 'Tail', 'tail_angle', has('tail')],
  ['The ears point the wrong way', 'Ears', 'ear_angle', has('ears')],
  ['The wings are too big or in the way', 'Wings', 'wing_spread', wings],
  ['The wing skin folds badly', 'Wings', 'cloth', () => wings() && A.info.found.wings === 'wrist'],
  ['A phone or gun sinks into the hand, or there is a gap', 'Body and hands', 'palm', () => A.settings.options.hand_fit],
  ['The arms tear away from the body', 'Body and hands', 'shoulders'],
  ['Elbows, knees or the waist bend badly', 'Body and hands', 'joints'],
  ['Something swings that shouldn\'t, or doesn\'t swing', 'Hair and swinging parts', 'springs'],
  ['Something should glow, but doesn\'t', 'glow', null],
  ['The face moves too much or too little', 'Face', 'face_strength', () => A.settings.options.face],
  ['It looks blocky', 'Detail', 'detail_level'],
  ['The game runs slower', 'Detail', 'detail_level'],
  ['The picture at the character switch is framed badly', 'Picture at the character switch', 'portrait_zoom'],
];
const DIAG_WORDS = {
  unseen: 'No matching swap seen in the log.',
  unknown: 'The log is incomplete or the result is uncertain.',
  no_log: 'No game log was found.',
  stale: 'The assignment changed after the last log. Start the game to check it.',
  attempt: 'A swap started; no final result was recorded.',
  waiting: 'The swap was not ready yet. It may retry.',
  on: 'A successful native swap was recorded.',
  refused: 'A native swap was refused.',
  fallback: 'The native swap failed and the overlay fallback was attempted.',
  missing: 'The avatar file was not found.',
  restored: 'The swap was removed or dropped.'
};
const DIAG_REASONS = {
  outfit_not_ready: 'Outfit parts were not ready. Try the default outfit if the issue persists.',
  outfit_changed: 'The outfit layout changed. Try the default outfit if the issue persists.',
  native_refused: 'The native engine refused the swap. More detail requires reviewing the log.',
  scene_retry: 'The mod was waiting for the scene to finish or retry.',
  streaming_drop: 'The old skin was dropped during streaming.',
  restore: 'The mod restored the original character.'
};
function diagObservation(o) {
  return (DIAG_WORDS[o?.status] || DIAG_WORDS.unknown) + (DIAG_REASONS[o?.reason] ? ' ' + DIAG_REASONS[o.reason] : '');
}
async function whatHappened() {
  const t = A.settings.target, who = NAME[t], on = S.game.targets?.[t], b = A.builds[t];
  if (!on || on.avatar !== A.id) return b ? `${A.name} isn't installed by Stand-In as ${who}. Check Diagnostics for manually assigned avatars.` : 'Press Convert, then Install.';
  const d = await call('/api/diagnostics'), r = d.characters[t];
  return (r.required_missing ? 'Some required avatar files are missing. Install again. ' : '') +
    (r.changed ? 'Installed files differ from the installation record. ' : '') + diagObservation(r.observation);
}
let diagnosticReport = null;
const checkDiagnostics = guard(async () => {
  diagnosticReport = null;
  $('#diagExport').disabled = true;
  $('#diagResult').textContent = 'Checking…';
  try {
    const d = await call('/api/diagnostics');
    diagnosticReport = d;
    const p = (text) => make('p', { textContent: text });
    const parts = [p(`Stand-In ${d.app || 'unknown'} · Engine ${d.engine} · Avatar mod ${d.mod.found ? d.mod.version || 'version unknown' : 'not found'}`),
      p(d.mod.compatible === true ? 'Installed mod has the expected feature markers.' : d.mod.compatible === false ? 'Some expected mod features were not found. Update or check compatibility.' : 'Mod compatibility is unknown.'),
      p(d.game_found ? 'Game folder detected.' : 'Game folder not found. Set it in Settings.')];
    if (d.configuration_error) parts.push(p('The game assignment or installation record could not be read.'));
    for (const t of ['jason','lucia']) {
      const c = d.characters[t], name = S.avatars.find((a) => a.id === S.game.targets?.[t]?.avatar)?.name;
      const rows = [make('h3', { textContent: NAME[t] }), p(c.assignment === 'standin' ? (name ? `Assigned: ${name}` : 'Assigned through Stand-In') : c.assignment === 'manual' ? 'Manually assigned' : c.assignment === 'original' ? 'Original character configured' : 'Assignment unknown'),
        p(diagObservation(c.observation))];
      if (c.observation?.last_success != null) rows.push(p(`Last recorded success: ${c.observation.last_success.toFixed(1)} seconds into the log session.`));
      if (c.required_missing != null) rows.push(p(c.required_missing ? `${c.required_missing} required file(s) missing.` : 'Required file(s) found.'));
      if (c.assignment === 'standin' && c.changed == null) rows.push(p('Installed hashes could not be verified against a complete record.'));
      if (c.changed != null) rows.push(p(`${c.changed} installed file(s) differ from the recorded hashes; ${c.missing_optional} additional recorded file(s) missing.`));
      if (c.build_engine != null) rows.push(p(`Converted with engine ${c.build_engine}.` + (!c.build_current_engine ? ' Convert again to use this engine.' : '') + (c.build_record_matches === false ? ' The library build differs from the installed build.' : '')));
      parts.push(make('section', { className:'diagcard' }, ...rows));
    }
    if (d.session) {
      const s = d.session, v = s.versions, t = s.timing;
      parts.push(make('section',{className:'diagcard'},make('h3',{textContent:'Last log session'}),
        p(`VIper ${v.viper || 'unknown'} · Runtime mod ${v.runtime_mod || 'unknown'} · Game build timestamp ${v.game_timestamp || 'unknown'}`),
        p(s.incomplete ? 'Log incomplete or changing while read; these are partial observations.' : s.stale_config ? 'The assignment changed after this log.' : 'Recorded observations, not a live game state.'),
        p(`${t.long_ticks} logged long ticks${t.long_ticks ? `, median ${t.median_ms} ms, maximum ${t.max_ms} ms` : ''}. This is not average frame time or FPS.`),
        p(`Memory checks: ${t.memory_queries} queries, ${t.memory_ms} ms total across these long ticks. Logging: ${t.logging_ms} ms.`),
        p(`${s.unattributed_refusals} unattributed refusal line(s) without a provable character. Neither character is blamed for these.`)));
    }
    parts.push(p('The saved report includes technical status and counts, but no avatar names, file paths, account details, or raw logs.'));
    $('#diagResult').replaceChildren(...parts);
    $('#diagExport').disabled = false;
  } catch (e) { $('#diagResult').textContent = 'Diagnostics could not check this installation. Try again.'; }
});
$('#openDiagnostics').onclick = () => { $('#diagnostics').showModal(); checkDiagnostics(); };
$('#diagRefresh').onclick = checkDiagnostics;
$('#diagClose').onclick = () => $('#diagnostics').close();
$('#diagExport').onclick = () => {
  if (!diagnosticReport) return;
  const url = URL.createObjectURL(new Blob([JSON.stringify(diagnosticReport, null, 2)], { type:'application/json' }));
  const a = make('a',{href:url,download:'stand-in-diagnostics.json'});
  document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url),1000);
};
const lookFor = guard(async (group, k) => {
  openGroups.add(group);
  if (!S.advanced) await setAdvanced(true);
  drawOpts();
  const r = document.querySelector(`:is(#quick,#surfaceControls) [data-k="${k}"]`) || document.querySelector(`#opts [data-k="${k}"]`) || document.querySelector(`#opts [data-group="${group}"]`);
  const pane = r?.closest('.inspector-pane');
  if (pane) showInspector(pane.id.slice('pane-'.length));
  r?.scrollIntoView({ block: 'center', behavior: 'smooth' });
  r?.classList.add('here');
  setTimeout(() => r?.classList.remove('here'), 3500);
});

function previewOption(k, v) {
  if (k === 'normal_strength') {
    if (authoredNormals) compareNormals(false);
    liveEdit(() => stage.normalStrength(v));
  } else if (k === 'glow') liveEdit(() => stage.set('glow', !!v));
  else if (POSE[k] && (poseAvailable[POSE[k]] || show !== 'source')) liveEdit(applyDraftPose);
  else if (k === 'hand_fit') liveEdit(applyDraftPose);
  else if (SWING[k]) liveEdit(() => showSwing(...SWING[k]));
  else if (k === 'face_strength') liveEdit(() => showMood({ face: v }));
  else if ((k === 'tail_mood' || k === 'ear_mood') && v) liveEdit(() => showMood({ [k === 'tail_mood' ? 'tail' : 'ears']: 1 }, 'happy'));
  else if (show === 'source' && ['auto_swing','springs','ear_angle','tail_angle','ear_mood','tail_mood'].includes(k)) { applyDraftPose(); queuePortrait(); }
  else if (scopeOf(k) === 'portrait') queuePortrait();
}
function drawOpts() {
  const o = A.settings.options,id=A.id;
  const changed = (k) => JSON.stringify(o[k]) !== JSON.stringify(S.defaults[k]);
  const set = (k, v, later,meta={label:k.replaceAll('_',' ')}) => {
    if(!onAvatar(id))return;
    A.settings.options[k] = o[k] = v; // callbacks can outlive the last save response
    previewOption(k, v);
    if (later) saveSoon(() => ({ options: o }),meta); else save({ options: o },meta); };
  const quick = QUICK.map((q) => q()).filter(Boolean);
  const pick = make('select', {}, make('option', { value: '', textContent: 'Choose what you see' }), ...LOOKS.filter((l) => !l[3] || l[3]()).map((l) => make('option', { value: LOOKS.indexOf(l), textContent: l[0] })));
  const answer = make('p', { className: 'answer', hidden: true });
  answer.setAttribute('role', 'status');
  pick.onchange = guard(async () => {
    const l = pick.value ? LOOKS[+pick.value] : null;
    answer.hidden = true;
    if (l?.[1] === 'parts') {
      const b = A.builds[A.settings.target], over = Object.keys(A.info.clear || {}).filter((k) => !A.settings.hidden.includes(k) && !A.settings.cut[k]?.length);
      answer.textContent = over.length ? 'A clear layer covers the eyes. Untick it in the list of parts, then press Convert and Install.'
        : b && !b.current ? 'What was in front of the eyes is left out now. Press Convert again, then Install.'
          : 'Click an eye on the model. If something other than the painted eye lights up, hide it, then press Convert and Install.';
      answer.hidden = false;
      showInspector('parts');
      $('#partSearch').value = '';
      filterParts();
      $('#parts').scrollIntoView({ block: 'nearest', behavior: 'smooth' });
      return;
    }
    if (l?.[1] === 'glow') {
      answer.textContent = A.settings.options.glow ? 'Open Materials and adjust Glow, then convert and install.' : 'Glowing markings are turned off under Advanced settings, Textures.';
      answer.hidden = false;
      return;
    }
    if (l && l[1]) return lookFor(l[1], l[2]);
    if (l) { answer.textContent = await whatHappened(); answer.hidden = false; }
  });
  drawGlow();
  const surface = quick.filter(r => r.k === 'normal_strength');
  $('#surfaceControls').replaceChildren(...surface.map(r => row(r, o, set)));
  const quality=quick.find(r=>r.k==='detail_level'||r.key==='detail_level'||r[0]==='detail_level');
  const lookQuality=quick.filter(r=>r===quality);
  if($('#qualityControls'))$('#qualityControls').replaceChildren(...lookQuality.map(r=>row(r,o,set)));
  $('#quick').replaceChildren(...quick.filter(r => !surface.includes(r)&&r!==quality).map(r => row(r, o, set)), make('label', { className: 'looks' }, make('span', { textContent: 'Something looks wrong in the game?' }), pick), answer);
  const front = new Set(quick.map((r) => r.k)), rest = Object.keys(S.defaults).filter((k) => changed(k) && !front.has(k)).length + Object.keys(A.settings.chains).length + Object.keys(A.settings.shine).length + Object.keys(A.textures).length;
  $('#more em').textContent = rest ? `${rest} changed` : '';
  $('#opts').replaceChildren(...GROUPS.filter((g) => !g.when || g.when()).map((g) => {
    const rows = g.rows().filter(r => r && !front.has(r.k)), n = rows.filter((r) => changed(r.k)).length;
    const d = make('details', { open: openGroups.has(g.name) }, make('summary', {}, make('span', { textContent: g.name }), n ? make('em', { textContent: `${n} changed` }) : null));
    d.dataset.group = g.name;
    d.ontoggle = () => { if (!d.isConnected) return; if (d.open) { openGroups.add(g.name); queuePortrait(); } else openGroups.delete(g.name); };
    for (const r of rows) d.append(row(r, o, set));
    const extra = g.after?.();
    if (extra) d.append(extra);
    if (n) {
      const b = make('button', { className: 'plain', textContent: 'Back to start values' });
      b.onclick = () => { if(!onAvatar(id))return;for (const r of rows) { A.settings.options[r.k] = o[r.k] = S.defaults[r.k]; previewOption(r.k, o[r.k]); } save({ options: o },{label:g.name+' reset'}); drawOpts(); };
      d.append(b);
    }
    return d;
  }));
  updateCompare(); queuePortrait();
}

function row(r, o, set) {
  const e = drawRow(r, o, set);
  e.dataset.k = r.k;
  e.dataset.preview = scopeOf(r.k);
  e.append(scopeLabel(e.dataset.preview));
  if (r.k === 'normal_strength') {
    const b = make('button', { type: 'button', id: 'compareNormals', className: 'plain' });
    b.title = 'Temporarily view the same mesh and lighting at 100%. Your slider setting is not changed.';
    b.onclick = () => compareNormals(!authoredNormals);
    e.append(b);
  }
  return e;
}
function drawRow(r, o, set) {
  const note = r.more ? make('div', { className: 'small', textContent: r.more }) : null;
  if (r.words) {
    const s = make('select', {}, ...r.words.map(([v, t]) => make('option', { value: v, textContent: t, selected: o[r.k] === v })));
    s.onchange = () => { set(r.k, s.value,false,{label:r.name}); drawOpts(); };
    return make('div', { className: 'row' }, make('label', { className: 'line' }, make('span', { textContent: r.name }), s), note);
  }
  if (r.step) {
    const auto = o[r.k] === 'auto', [lo, hi] = S.ranges[r.k];
    const out = make('span', { className: 'v', textContent: auto ? 'auto' : r.show(o[r.k]) });
    const to = r.log ? Math.log2 : (x) => x, from = (x) => (r.log ? 2 ** x : x);
    const s = make('input', { type: 'range', min: to(lo), max: to(hi), step: r.step, value: to(auto ? r.auto : o[r.k]) });
    s.setAttribute('aria-valuetext', out.textContent);
    bindRangeHistory(s,'option:'+r.k);
    s.oninput = () => { const v = from(+s.value); out.textContent = r.show(v); s.setAttribute('aria-valuetext', out.textContent); set(r.k, v, true,rangeMeta('option:'+r.k,r.name)); };
    s.onchange = () => {
      const focused = document.activeElement === s;
      flushEdits(); drawOpts();
      if (focused) document.querySelector(`[data-k="${r.k}"] input[type="range"]`)?.focus({ preventScroll: true });
    };
    const before = beforeButton(() => ({ options: { [r.k]: S.defaults[r.k] } }), r.name), can = () => ['live', 'about'].includes(scopeOf(r.k)) && r.k !== 'normal_strength';
    before.hidden = !can() || JSON.stringify(o[r.k]) === JSON.stringify(S.defaults[r.k]);
    s.addEventListener('input', () => { before.hidden = !can() || o[r.k] === S.defaults[r.k]; });
    const line = make('label', { className: 'line' }, make('span', { textContent: r.name }), s, out, before);
    if ('auto' in r && !auto) {
      const b = make('button', { className: 'plain auto', textContent: 'Automatic' });
      b.onclick = () => { set(r.k, 'auto',false,{label:r.name}); drawOpts(); };
      return make('div', { className: 'row' }, line, note, b);
    }
    return make('div', { className: 'row' }, line, note);
  }
  const c = make('input', { type: 'checkbox', checked: o[r.k] });
  c.onchange = () => { set(r.k, c.checked,false,{label:r.name}); drawOpts(); $('#swing').hidden = !A.settings.options.springs; };
  return make('label', { className: 'check' }, c, make('span', {}, r.name, note));
}

// Every chain of bones that swings or could: what it is, and how soft. Left and right share a line.
const AS = [['', 'As found'], ['tail', 'Tail'], ['ears', 'Ear'], ['hair', 'Hair or cloth'], ['whiskers', 'Whisker'], ['wings', 'Wing'], ['still', 'Doesn\'t swing']];
let allChains = false;
function drawChains() {
  const id=A.id,s = A.settings.chains, by = new Map();
  for (const c of A.info.chains) {
    const k = c.name.replace(/(^|[^a-z])(left|right|l|r)(?=$|[^a-z])/gi, '$1*').replace(/\d+/g, '#') + `|${c.kind}|${c.joints}`;
    if (!by.has(k)) by.set(k, []);
    by.get(k).push(c);
  }
  const all = [...by.values()], main = all.filter((l) => l.some((c) => c.size > 0.08 || s[c.id])), show = allChains ? all : main;
  const box = make('div', { className: 'chains' }, make('p', { className: 'small', textContent: 'Change what each piece counts as. Dragging Softness lets that piece swing on the model for a moment. The game\'s own movement can differ a little.' }));
  box.append(...show.map((l) => {
    const c = l[0], now = s[c.id] || {}, word = c.how === 'none' ? 'doesn\'t swing' : { 0: 'tail', 1: 'ear', 2: 'hair or cloth', 3: 'whisker', 4: 'wing' }[c.kind] || 'swings';
    const put = (x, later,meta={label:'chain kind'}) => {
      if(!onAvatar(id))return;
      for (const q of l) { s[q.id] = { ...s[q.id], ...x }; for (const k of Object.keys(s[q.id])) if (!s[q.id][k] || (k === 'soft' && s[q.id][k] === 1)) delete s[q.id][k]; if (!Object.keys(s[q.id]).length) delete s[q.id]; }
      if ('as' in x && show === 'source') { applyDraftPose(); queuePortrait(); }
      if (later) saveSoon(() => ({ chains: s, options: A.settings.options }),meta); else save({ chains: s },meta);
    };
    const kind = make('select', {}, ...AS.map(([v, t]) => make('option', { value: v, textContent: v ? t : `As found: ${word}`, selected: (now.as || '') === v })));
    kind.setAttribute('aria-label', `What ${c.name} is`);
    kind.onchange = () => { put({ as: kind.value }); drawOpts(); };
    const still = (now.as || (c.how === 'none' ? 'still' : '')) === 'still', v = now.soft ?? 1, out = make('span', { className: 'v', textContent: times(v) });
    const r = make('input', { type: 'range', min: -2, max: 2, step: 0.25, value: Math.log2(v), disabled: still });
    r.setAttribute('aria-label', `Softness of ${c.name}`);
    bindRangeHistory(r,'chain:'+c.id);
    r.oninput = () => { out.textContent = times(2 ** +r.value); put({ soft: 2 ** +r.value }, true,rangeMeta('chain:'+c.id,'chain softness')); liveEdit(() => showSwing(new Set(l.map((q) => String(q.id))))); };
    r.onchange=()=>flushEdits();
    const e = make('div', { className: 'chain' }, make('strong', { textContent: c.name + (l.length > 1 ? ` and ${l.length - 1} more` : ''), title: l.map((x) => x.name).join(', ') }), kind, make('div', { className: 'line' }, make('span', { textContent: 'Softness' }), r, out));
    return e;
  }));
  if (all.length > main.length) {
    const b = make('button', { className: 'plain', textContent: allChains ? 'Show only the large ones' : `Show ${all.length - main.length} small ones` });
    b.onclick = () => { allChains = !allChains; drawOpts(); };
    box.append(b);
  }
  return all.length ? box : null;
}

function drawPortrait() {
  const t = A.settings.target, b = A.builds[t];
  const canvas = make('canvas', { id: 'portraitLive', width: 160, height: 160, hidden: true });
  canvas.setAttribute('aria-label', 'Estimated character-switch portrait with the current framing');
  const live = make('figure', { className: 'portrait-preview' }, canvas,
    make('figcaption', { id: 'portraitLiveNote', className: 'small', textContent: webglAvailable ? 'Live framing needs a loaded 3D model.' : '3D preview is unavailable in this window.' }));
  if (!b?.pictures.includes('portrait.png')) return make('div', {}, live, make('p', { className: 'small', textContent: 'Convert to save the first portrait.' }));
  const again = make('button', { textContent: 'Retake saved portrait', disabled: !!S.job.on });
  again.onclick = guard(async () => {
    const id = A.id;
    if (!await save({ options: A.settings.options },{noHistory:true})) return;
    if (!onAvatar(id) || A.settings.target !== t) return;
    busy('Taking the picture');
    const updated = await call(`/api/avatar/${id}/portrait`, { target: t });
    if (!onAvatar(id) || A.settings.target !== t) return;
    A.builds[t] = updated.builds[t];
    busy(null);
    drawOpts();
    drawFooter();
  });
  return make('div', {}, live, make('div', { className: 'portrait' }, make('img', { src: file(`build/${t}/portrait.png`, b.built), alt: `Last saved portrait of ${A.name}` }), again));
}

// ---------------------------------------------------------------- convert and install
function drawFooter() {
  lab?.syncActions();
  drawHistoryButtons();
  furStatus();
  const t = A.settings.target, b = A.builds[t], j = S.job, mine = j.on && j.avatar === A.id;
  const label = $('#studioSelection');
  if (label) label.textContent = label.title = A.name;
  if($('#guidedTarget'))$('#guidedTarget').textContent='Replaces '+NAME[t];
  $('#panel').className = t;
  document.querySelectorAll('[data-who]').forEach((x) => x.setAttribute('aria-pressed', x.dataset.who === t));
  $('#progress').hidden = !mine;
  if (mine) {
    $('#progress i').style.width = `${j.pct}%`;
    $('#progress .bar').setAttribute('aria-valuenow', j.pct);
    $('#progress span').textContent = j.text;
  }
  const box = $('#result');
  box.replaceChildren();
  if (b && !mine) {
    const meter = (l, x) => [make('span', { textContent: l }), make('meter', { min: 0, max: x.room, value: x.tris, title: `${x.tris} of ${x.room} triangles` }), make('span', { textContent: `${num(x.tris)} / ${num(x.room)}` })];
    if (S.advanced) box.append(make('div', { className: 'room' }, ...meter('Legs', b.legs), ...meter('Body', b.body)));
    if (b.features && S.advanced) {
      const f = b.features, has = [f.fingers && `${f.fingers} finger joints`, f.face && `${f.face} face movements`, f.weight && `${f.weight} joints with weight`, f.cloth && 'hanging wing skin'].filter(Boolean);
      box.append(make('p', { className: 'small', textContent: has.length ? `Moves with ${has.join(', ')}.` : 'Without moving fingers or face.' }));
    }
    box.append(...b.warnings.map((w) => make('p', { className: 'warn', textContent: w.text || w })));
  }
  $('#buildDetails').hidden = !box.childElementCount;
  if (b?.warnings?.length && !mine) $('#buildDetails').open = true;
  const g = S.game, on = g.targets?.[t], same = b && on?.avatar === A.id && on.build === String(b.built);
  $('#convert').disabled = !!j.on;
  $('#convert').className = b?.current ? '' : 'main';
  $('#convert').textContent = b ? 'Convert again' : `Convert for ${NAME[t]}`;
  $('#convert').title = 'Build and show this avatar in your library. Does not install or change the game.';
  $('#install').disabled = !b?.current || dirtySaveId === A.id || !!j.on || !g.found || !!g.blocked || same;
  $('#install').className = b?.current && !same ? 'main' : '';
  $('#install').textContent = same ? (b.current && dirtySaveId !== A.id ? 'Installed' : 'Earlier build installed') : `Install as ${NAME[t]}`;
  $('#why').textContent = j.on && !mine ? 'Another avatar is being converted.' : !S.blender ? 'Blender wasn\'t found. Set its location in Settings.' : !b ? 'Nothing in the game changes until you install.'
    : !b.current ? (b.engine_old ? 'This was made with an earlier version of Stand-In. Convert again for the new features.' : 'You changed something since this was made. Convert again to see it.') : !b.portrait_current ? 'The picture at the character switch has new settings. Take it again to see them.' : same ? `Start the game, play as ${NAME[t]} and press F2.` : !g.found ? 'Game folder not found. Set it in Settings.' : g.blocked || '';
  tools();
}

function tools() {
  const b = A?.builds[A.settings.target];
  document.querySelectorAll('[data-show]').forEach((x) => x.setAttribute('aria-pressed', x.dataset.show === show));
  $('[data-show="build"]').disabled = !b;
  $('[data-tool="walk"]').disabled = show !== 'build';
  const edit = show === 'source', id = A?.id, t = A?.settings.target;
  const installed = S.game.targets?.[t], same = b && installed?.avatar === id && installed.build === String(b.built);
  $('#hint').textContent = !webglAvailable ? '3D preview is unavailable in this window.' : edit ? 'Drag to turn · scroll to zoom · click a piece to hide it or give it fur' : 'Frozen conversion · Walk is a sample animation, not game physics.';
  $('#previewStatus').textContent = (!webglAvailable ? 'No live 3D preview. ' : edit ? 'Original + edits: controls marked Live update this view. ' : 'Last conversion: editing a live control returns to Original + edits. ') +
    (!b ? 'Not converted yet.' : dirtySaveId === id ? 'Saving library edits…' : !b.current ? 'Changed since conversion. Convert to preview the new build.' : 'Conversion is up to date.') +
    (!b ? ' Nothing is installed by editing.' : same ? ' The last conversion is installed.' : ' This conversion is not installed.') + (!edit && stage.surfaceIssue ? ' ' + stage.surfaceIssue : '') + (!edit && b?.fur?.coat && !b.pictures.includes('model_coatpreview.bin') ? ' Made before the fur preview: convert again to see its fur here.' : '');
  const reset = $('#resetStudioView');
  if (reset) reset.disabled = !webglAvailable || !A || shownAvatar !== A.id;
  updateCompare();
}

const resetViewButton = $('#resetStudioView');
if (resetViewButton) resetViewButton.onclick = guard(async () => {
  if (!A || shownAvatar !== A.id || !webglAvailable) return;
  stopExpressionPlayback(); syncExpressions();
  if (typeof stage.resetView === 'function') stage.resetView();
  else await load(false);
});

async function onPick(p) {
  if(!A||show!=='source'||shownAvatar!==A.id||!$('#busy').hidden)return;
  if (glowPicking) return glowAt(p);
  unpick();
  if (!p || p.part == null) return;
  const id=A.id,opening=openNumber,loading=loadNumber,serial=pickSerial,source=A.fur_source_sha256||A.source_sha256;
  const part=A.info.parts.find(x=>x.id===p.part);
  if(!part||!Number.isInteger(p.triangle)||p.triangle<0||p.triangle>=part.tris||A.settings.hidden.includes(p.part))return;
  const active=()=>A?.id===id&&shownAvatar===id&&show==='source'&&openNumber===opening&&loadNumber===loading&&pickSerial===serial&&!glowPicking;
  const status=$('#pickStatus');
  let triangles=pickCache.get(p.part)?.get(p.triangle);
  if(!triangles){
    status.textContent='Selecting mesh piece…';status.hidden=false;
    // Do not expose destructive buttons until the exact source component arrives.
    // Tiny immediate highlight on the actual triangle. The overlay doesn't block clicks.
    stage.mark(p.part,[p.triangle]);
    try{
      const r=await call('/api/avatar/'+id+'/piece',{part:p.part,triangle:p.triangle,source_sha256:source});
      if(!active())return;
      if(!Array.isArray(r.triangles)||!r.triangles.length){unpick();if(r.reason)toast(r.reason);return;}
      triangles=r.triangles;
      if(!triangles.includes(p.triangle)||triangles.some(t=>!Number.isInteger(t)||t<0||t>=part.tris)){unpick();toast('The mesh piece no longer matches this preview. Reopen the avatar.',true);return;}
      if(pickCacheSize+triangles.length>500000){pickCache.clear();pickCacheSize=0;}
      if(triangles.length<=500000){
        if(!pickCache.has(p.part))pickCache.set(p.part,new Map());
        const m=pickCache.get(p.part);
        for(const t of triangles)if(!m.has(t)){m.set(t,triangles);pickCacheSize++;}
      }
    }catch(e){if(active()){unpick();toast(e.message,true);}return;}
  }
  if(!active())return;
  status.hidden=true;
  picked = { part: p.part, seed: p.triangle, triangles };
  $('#picked strong').textContent = part.material_name || part.name;
  $('#picked span').textContent = 'This piece has '+num(triangles.length)+' of its '+num(part.tris)+' triangles.';
  $('#hidePiece').hidden = triangles.length >= part.tris;
  $('#picked').hidden = false;
  $('#furPiece').textContent = furConfig().amount&&furOn(furConfig(),p.part)>0 ? 'No fur here' : 'Fur here';
  $('#furPiece').disabled = !part.skinned;
  stage.mark(p.part, triangles);
}
function unpick() {
  ++pickSerial;picked=null;$('#picked').hidden=true;
  const status=$('#pickStatus');if(status)status.hidden=true;
  stage.pendingPick=null;stage.mark(null);
}

// ---------------------------------------------------------------- buttons
$('#add').onclick = $('#addBig').onclick = () => $('#pickVrm').click();
$('#pickVrm').onchange = (e) => { add(e.target.files[0]); e.target.value = ''; };
$('#unpick').onclick = unpick;
$('#more').onclick = guard(() => setAdvanced(!S.advanced));
$('#furPiece').onclick = () => {
  if(!picked)return;
  const f=furConfig(),id=picked.part,on=f.amount&&furOn(f,id)>0;
  if(!f.amount)setFur({amount:60,mode:'pick',parts:{}},{label:'fur'});
  setFurPart(id,on?0:1);unpick();$('#furEditor').open=true;drawFur();
  toast(on?'No fur on this part.':'Fur on this part.');
};
$('#hidePiece').onclick = () => { if(!picked)return;(pieces[picked.part] ||= []).push(picked); unpick(); saveCut(); };
$('#hidePart').onclick = () => {
  if(!picked)return;
  const s = A.settings;
  if (s.hidden.length + 1 >= A.info.parts.length) return toast('At least one part has to stay.', true);
  s.hidden = [...s.hidden, picked.part];
  unpick();
  liveEdit(() => { stage.hidden = new Set(s.hidden); stage.apply(); syncExpressions(true); });
  drawParts();
  save({ hidden: s.hidden },{label:'part visibility'});
};
$('#name').onchange = guard(async (e) => { const id=A.id,name=e.target.value.trim().slice(0,80);if(!name){e.target.value=A.name;return;}A.name=name;await save({ name },{label:'avatar name'});if(!onAvatar(id))return;$('#name').value=A.name;await refresh(); });
document.querySelectorAll('[data-who]').forEach((b) => { b.onclick = guard(async () => { const id=A.id; if(A.settings.target===b.dataset.who)return; A.settings.target = b.dataset.who; lab?.sync(); drawFooter(); await save({ target: b.dataset.who },{label:'replacement character'}); if(onAvatar(id)&&show === 'build') await load(true); }); });
document.querySelectorAll('[data-show]').forEach((b) => { b.onclick = guard(async () => { if (show === b.dataset.show) return; if (authoredNormals) compareNormals(false); show = b.dataset.show; pickGlow(false); unpick(); await load(true); }); });
document.querySelectorAll('[data-tool]').forEach((b) => {
  b.onclick = () => {
    const on = b.getAttribute('aria-pressed') !== 'true';
    b.setAttribute('aria-pressed', on);
    stage.set(b.dataset.tool, on); queuePortrait();
    if (b.dataset.tool === 'night') $('#stage').classList.toggle('night', on);
  };
});
$('#pickTex').onchange = guard(async (e) => {
  const f = e.target.files[0], [id, m, slot] = slotFor || [];
  e.target.value = ''; slotFor = null;
  if (f && onAvatar(id)) await usePicture(f, m, slot);
});
async function usePicture(f, m, slot) {
  const id = A.id;
  busy('Adding the picture');
  if (!await changeTexture(id, m, slot, f)) return;
  drawMats();
  if (show !== 'source') { show = 'source'; unpick(); await load(true); }
  else await stage.picture(m, slot, file(`textures/${A.textures[m][slot]}`));
  if (!onAvatar(id)) return;
  updateCompare(); queuePortrait();
  if (slot === 'normal') drawOpts();
  if (slot === 'glow') { waiting.delete(+m); setGlow(m, null,false,{noHistory:true}); setNight(true); drawGlow(); }
  drawFooter();
  busy(null);
}
$('#swingPick').onclick = () => $('#pickSwing').click();
async function changeSwing(data) {
  const id = A.id;
  await flushEdits();
  if (!onAvatar(id)) return;
  busy(data ? 'Reading the second VRM' : 'Removing borrowed swing');
  const task = saving.then(() => call(`/api/avatar/${id}/swing`, data, true));
  saving = task.then(() => true, () => false);
  const result = await task;
  editHistory.forget(id);
  if (!onAvatar(id)) return;
  A.swing_from = result.swing_from; A.swing_chains = result.swing_chains; A.builds = result.builds;
  historyRebase(true);
  if (show === 'source') applyDraftPose();
  drawPanel(); queuePortrait(); busy(null);
}
$('#pickSwing').onchange = guard(async (e) => { const f = e.target.files[0]; e.target.value = ''; if (f) await changeSwing(f); });
$('#swingDrop').onclick = guard(() => changeSwing(''));
$('#convert').onclick = guard(async () => {
  const id = A.id, target = A.settings.target;
  if (!await save({ detail: A.settings.detail, options: A.settings.options, chains: A.settings.chains, shine: A.settings.shine, glows: A.settings.glows },{noHistory:true})) return;
  if (!onAvatar(id) || A.settings.target !== target) return;
  take(await call(`/api/avatar/${id}/convert`, { target }));
});
$('#stop').onclick = guard(() => call('/api/stop', {}));
$('#install').onclick = guard(async () => {
  const id = A.id, t = A.settings.target, expectedBuild = A.builds[t]?.built, now = called(S.game.targets[t].file), first = now === 'the original';
  if (!await ask(`Install ${A.name} as ${NAME[t]}?`, `${first ? `In the game, F2 switches between ${A.name} and the original. Undo takes it out again.` : `It replaces ${now}, which stays in the game folder so Undo can bring it back.`}\n\nSave your game before the first F2 with a new avatar. The mod can still freeze the graphics card at that moment.`, 'Install')) return;
  if (!onAvatar(id) || A.settings.target !== t || dirtySaveId === id || !A.builds[t]?.current || A.builds[t].built !== expectedBuild) return;
  busy('Copying into the game');
  const r = await call(`/api/avatar/${id}/install`, { target: t });
  busy(null);
  take(r);lab?.reloadGameplay();
  const less = r.result.left_out;
  toast(`Installed. Start the game, play as ${NAME[t]} and press F2.` + (r.result.added_vise ? ' VISE, which the fur needs, was added to your launcher.' : '') + (less.length ? ` Your avatar mod is older and leaves out: ${less.join(', ')}.` : '') + (r.result.no_effects ? ` Wind and wetness are not on: ${r.result.no_effects}` : ''), less.length > 0 || !!r.result.no_effects);
});
$('#remove').onclick = guard(async () => {
  if (!await ask(`Remove ${A.name}?`, 'The copy in this library and everything made from it go to the Recycle Bin. Your original VRM file isn\'t touched.', 'Remove')) return;
  const id=A.id; const s = await call(`/api/avatar/${id}/remove`, {});
  editHistory.forget(id);for(const key of expressionLevels.keys())if(key.startsWith(id+'/'))expressionLevels.delete(key);
  const label = $('#studioSelection'); if (label) label.textContent = label.title = '';
  if($('#guidedTarget'))$('#guidedTarget').textContent='';
  lab?.leave(); A = null; shownAvatar = null; ++openNumber; ++loadNumber; drawHistoryButtons();
  stage.clear();
  unpick();
  $('#panel').hidden = $('#tools').hidden = true;
  $('main').classList.add('bare');
  $('#empty').hidden = false;
  take(s);
});
function drawMod() {
  const m = S.mod, box = $('#mod');
  const act = (what, text, title, question, yes) => {
    const b = make('button', { type: 'button', textContent: text });
    b.onclick = async () => {
      if (!await ask(title, question, yes)) return;
      try { take(await call(`/api/mod/${what}`, {})); drawMod(); toast(what === 'update' ? 'The avatar mod was updated.' : 'The earlier avatar mod is back.'); } catch (e) { $('#setError').textContent = e.message; }
    };
    return b;
  };
  const now = !m.found ? 'The avatar mod isn\'t installed. Run its installer first.' : m.version ? `Avatar mod ${m.version} is installed.` : 'The avatar mod is installed.';
  const old = m.found && !['detail', 'waist', 'fingers', 'face', 'weight', 'cloth', 'twist', 'portrait', 'hips', 'chest', 'first'].every((k) => m.can.includes(k)) ? ' It is older than this Stand-In and leaves some features out.' : '';
  box.replaceChildren(make('p', { textContent: now + old }), make('p', { className: 'small', textContent: `Stand-In ${S.version}. Your avatars and settings are kept in ${S.library}.` }));
  if (m.new) box.append(act('update', `Update to ${m.new}`, 'Update the avatar mod?', 'Close the game first. The installed mod file is backed up, so you can go back to it here.', 'Update'));
  if (m.undo) box.append(act('undo', 'Go back to the earlier mod', 'Go back to the earlier mod?', 'The mod file from before the last update is put back. Your avatars stay.', 'Go back'));
}
// ---------------------------------------------------------------- updates
const link = (text, url) => make('a', { textContent: text, href: /^https:\/\/github\.com\//.test(url) ? url : '#', target: '_blank', rel: 'noopener' });
function updateWords(u) {
  if (u.app) return `Stand-In ${u.app.version} is out${u.app.test ? ' (test version)' : ''}, you have ${S.version}. ${u.willUpdateMod || u.mod ? 'Update installs the matching avatar mod too.' : u.same_mod ? 'The avatar mod in it is the one you have.' : 'The avatar mod comes with it.'}`;
  if (u.mod) return `Your avatar mod is older than the one in Stand-In ${u.mod.version}. ${u.how ? '' : 'A verified matching runtime is required for automatic updating.'}`;
  return '';
}
let updating = false;
async function runUpdate(u) {
  const r = u.app || u.mod, app = u.how === 'app', both = !!(u.willUpdateMod || u.mod);
  if (!await ask(app ? `Update Stand-In${both?' and avatar mod':''} to ${r.version}?` : 'Update the avatar mod?', `${S.mod?.found?'Close the game, launcher and VIper first. ':''}${app?'Stand-In downloads and verifies the new release, installs it and restarts. ':'The matching mod is already bundled. '}${both?'Both previous files are backed up and restored if update/restart fails. ':''}Your avatars and settings stay.`, 'Update')) return;
  if ($('#settings').open) $('#settings').close();
  const box = $('#update'), say = make('span'), bar = make('progress', { max: 100, value: 1 });
  const stop = (text) => { updating = false; say.textContent = text; box.replaceChildren(say, updateButton(u, 'Try again'), link('Releases', u.page)); };
  updating = true;
  box.hidden = false;
  box.replaceChildren(say, bar);
  try { await call('/api/updates/install', {}); } catch (e) { stop(e.message); return; }
  // the program restarts in between, so no answer for a while is normal
  for (let quiet = 0; quiet < 180;) {
    let d = null;
    try { d = await call('/api/updates/state'); quiet = 0; } catch { quiet++; }
    if (d && d.error) { stop(d.error); return; }
    if (d && !d.on) {
      if (app) { location.reload(); return; }
      updating = false;
      box.hidden = true;
      await refresh();
      toast('The avatar mod was updated.');
      return;
    }
    if (d) { say.textContent = `${d.text}…`; bar.value = d.pct; } else say.textContent = 'Starting again…';
    await new Promise((ok) => setTimeout(ok, 500));
  }
  stop('Stand-In didn\'t come back. Close this window and start it again.');
}
function updateButton(u, text = 'Update') {
  const b = make('button', { type: 'button', className: 'main', textContent: text });
  b.onclick = guard(() => runUpdate(u));
  return b;
}
const updateWays = (u) => (u.how ? [updateButton(u,u.how==='app'&&u.willUpdateMod?'Update app + mod':'Update'), link('What\'s new', (u.app || u.mod).url)] : [make('span',{className:'small',textContent:u.howReason||'No verified automatic update is available.'}),link('Release notes',(u.app||u.mod).url)]);
function drawUpdate(u) {
  if (updating) return;
  const box = $('#update'), r = u.app || u.mod;
  box.hidden = !r || u.skipped === r.version;
  if (box.hidden) return;
  const no = make('button', { className: 'plain', textContent: 'Not this one' });
  no.onclick = guard(async () => { await call('/api/config', { skip_update: r.version }); box.hidden = true; });
  box.replaceChildren(make('span', { textContent: `${updateWords(u)} ${(r.news || []).slice(0, 1).join('')}` }), ...updateWays(u), no);
}
$('#lookNow').onclick = async () => {
  const t = $('#updateText');
  t.textContent = 'Looking…';
  try {
    const u = await call('/api/updates', { now: true }), r = u.app || u.mod;
    if (u.error) t.replaceChildren(u.error + ' ', link('Releases', u.page));
    else if (r) t.replaceChildren(updateWords(u) + ' ', ...updateWays(u));
    else t.textContent = `Stand-In ${S.version} is the newest one. ${S.mod.found ? 'No newer avatar mod was found either.' : ''}`;
    if (!u.error) drawUpdate(u);
  } catch (e) { t.textContent = e.message; }
};
// Settings edits affect every avatar; loading/dragging never writes the mod configuration.
let gameExpr=null, gameExprLoad=0, gameExprBusy=false, gameExprDraft={};
const gameExprChanged=()=> Object.fromEntries((gameExpr?.controls||[]).filter(c=>gameExprDraft[c.key]!==c.value).map(c=>[c.key,gameExprDraft[c.key]]));
function drawGameExpressions(s) {
  gameExpr=s; gameExprDraft={};
  const box=$('#gameExpressionControls'), saveBtn=$('#saveGameExpressions');
  box.replaceChildren(); saveBtn.disabled=true;
  $('#gameExpressionStatus').textContent=!s?.available ? s?.reason || 'Unavailable.' : s.blocked || 'Changes here are not applied until you save.';
  for(const c of s?.controls||[]) {
    gameExprDraft[c.key]=c.value;
    const input=make('input',{type:'range',min:'0',max:String(c.max*100),step:'any',value:String(c.value*100),disabled:!!s.blocked});
    const out=make('output',{value:Math.round(c.value*100)+'%'});
    input.id='global-'+c.key; out.htmlFor?.add?.(input.id);
    const title=make('span',{textContent:c.label}); title.id=input.id+'-label';
    const hint=make('small',{textContent:c.hint,className:'small'}); hint.id=input.id+'-hint';
    input.setAttribute('aria-labelledby',title.id); input.setAttribute('aria-describedby',hint.id); input.setAttribute('aria-valuetext',out.value);
    const label=make('label',{},title,out,input,hint); label.htmlFor=input.id;
    input.oninput=()=>{
      if(input.disabled || gameExprBusy) return;
      const n=Math.round(Number(input.value)); if(!Number.isFinite(n)) return;
      gameExprDraft[c.key]=Math.max(0,Math.min(n/100,c.max)); out.value=Math.round(gameExprDraft[c.key]*100)+'%';
      input.setAttribute('aria-valuetext',out.value); saveBtn.disabled=!!s.blocked || !Object.keys(gameExprChanged()).length;
    };
    box.append(label);
  }
}
async function reloadGameExpressions(){
  if (gameExprBusy) return;
  const n=++gameExprLoad; drawGameExpressions({reason:'Reading game-wide settings…'});
  try {
    const s=await call('/api/game-expressions');
    if(n===gameExprLoad && $('#settings').open && $('#gameExpressions').open) drawGameExpressions(s);
  } catch(e){if(n===gameExprLoad) drawGameExpressions({reason:e.message});}
}
$('#gameExpressions').ontoggle=()=>{if($('#gameExpressions').open) void reloadGameExpressions(); else {++gameExprLoad; gameExpr=null;}};
$('#reloadGameExpressions').onclick=reloadGameExpressions;
$('#saveGameExpressions').onclick=guard(async()=>{
  if(gameExprBusy || !gameExpr?.available || gameExpr.blocked || !$('#settings').open) return;
  if($('#setGame').value.trim()!==(S.game.folder || '').trim()){ $('#gameExpressionStatus').textContent='Save the game-folder change and reopen Settings first.'; return; }
  const changes=gameExprChanged(); if(!Object.keys(changes).length) return;
  const revision=gameExpr.revision;
  gameExprBusy=true; $('#saveGameExpressions').disabled=true;
  if(!await ask('Save gameplay expressions for every avatar?', 'This changes the configured game, not your preview. Stand-In keeps a backup next to the mod settings. Restart the game to test.', 'Save for all avatars')) {gameExprBusy=false; $('#saveGameExpressions').disabled=!Object.keys(gameExprChanged()).length; return;}
  if(!$('#settings').open || revision!==gameExpr?.revision) { gameExprBusy=false; return; }
  $('#reloadGameExpressions').disabled=true;
  for(const input of $('#gameExpressionControls').querySelectorAll('input')) input.disabled=true;
  try {
    const r=await call('/api/game-expressions',{scope:'all-avatars',revision,values:changes});
    drawGameExpressions(r.settings);
    $('#gameExpressionStatus').textContent=r.changed ? 'Saved for every avatar. Use the next game launch to test. Backup: '+r.backup : 'Already saved; nothing changed.';
  } catch(e){drawGameExpressions({reason:e.message+' Reload values before trying again.'});}
  finally{gameExprBusy=false;$('#reloadGameExpressions').disabled=false;}
});
$('#openSettings').onclick = () => { $('#gameExpressions').open=false; ++gameExprLoad; gameExpr=null; drawMod(); $('#setUpdates').checked = S.check_updates; $('#updateText').textContent = ''; $('#setGame').value = S.game.folder || ''; $('#setBlender').value = S.blender || ''; $('#setLauncher').value = S.launcher || ''; $('#setError').textContent = ''; $('#settings').showModal(); };
$('#setSave').onclick = async () => {
  try { take(await call('/api/config', { game: $('#setGame').value, blender: $('#setBlender').value, launcher: $('#setLauncher').value, check_updates: $('#setUpdates').checked })); $('#settings').close(); } catch (e) { $('#setError').textContent = e.message; }
};
let drag = 0;
addEventListener('dragenter', (e) => { e.preventDefault(); drag++; $('#stage').classList.add('drop'); });
addEventListener('dragleave', () => { if (--drag <= 0) { drag = 0; $('#stage').classList.remove('drop'); } });
addEventListener('dragover', (e) => e.preventDefault());
addEventListener('drop', (e) => { e.preventDefault(); drag = 0; $('#stage').classList.remove('drop'); add(e.dataTransfer.files[0]); });
addEventListener('focus', () => refresh().catch(() => {}));

// ---------------------------------------------------------------- live news
const news = new EventSource(`/api/events?t=${encodeURIComponent(T)}`);
let lost = false;
news.onmessage = guard(async (e) => {
  lost = false;
  const was = S.job, j = JSON.parse(e.data).job;
  S.job = j;
  if (!A) return;
  if (was.on && !j.on) {
    await refresh();
    if (onAvatar(j.avatar)) {
      const result = await call(`/api/avatar/${j.avatar}`);
      if (!onAvatar(j.avatar)) return;
      A.builds = result.builds;
      if (j.done && (!j.target || j.target === A.settings.target)) {
        show = 'build'; compareNormals(false); pickGlow(false); drawOpts();
        toast('Conversion ready to preview. Nothing was installed.'); await load(true);
      } else if (!j.done) toast(j.error, true);
    }
  }
  drawFooter();
});
news.onerror = () => { if (updating) return; if (!lost) toast('Stand-In has stopped. Close this window and start it again.', true); lost = true; };
setInterval(() => { if (A && S.game.blocked && !document.hidden) refresh().catch(() => {}); }, 5000);

$('main').classList.add('bare');
guard(async () => { await refresh(); if (S.note && !sessionStorage[`said ${S.note}`]) { sessionStorage[`said ${S.note}`] = 1; toast(S.note, / wasn't|didn't/.test(S.note)); } if (S.check_updates) call('/api/updates', {}).then(drawUpdate).catch(() => {}); })();
