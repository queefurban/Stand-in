// Offline, no server/game/GPU. Exercise the actual editor callbacks against a fake render surface.
const {test} = require('node:test');
const assert = require('node:assert/strict'), vm = require('node:vm'), fs = require('node:fs'), path = require('node:path');
const src = fs.readFileSync(path.join(__dirname,'../ui/app.js'),'utf8').replace(/^import .*;\s*$/gm,'');
function fixture() {
  class El { constructor(){this.attrs={}; this.dataset={}; this.classList={add(){},toggle(){}}; this.open=true;this.hidden=false;}
    addEventListener(){} setAttribute(k,v){this.attrs[k]=String(v);} getAttribute(k){return this.attrs[k]}; closest(){return this;} querySelector(){return null;} replaceChildren(){} }
  const nodes = new Map(), get = s=>nodes.get(s)||nodes.set(s,new El()).get(s);
  const document={querySelector:get,querySelectorAll:()=>[],body:new El(),createElement:()=>new El()};
  const frames=[], ops=[], calls=[];
  const run=vm.createContext({document,location:{search:''},URLSearchParams,sessionStorage:{no3d:'1'},EventSource:class {},
    fetch:()=>new Promise(()=>{}),setTimeout(){},clearTimeout(){},setInterval(){}, addEventListener(){}, requestAnimationFrame:f=>frames.push(f),
    structuredClone,console,ops,calls});
  const js=x=>vm.runInContext(x,run);
  js(fs.readFileSync(path.join(__dirname,'../ui/edit-history.js'),'utf8').replace(/export (const|class)/g,'$1'));
  js(src);
  js(`S={avatars:[],game:{targets:{}},job:{},advanced:true};
    A={id:'muspo',name:'Muspo',info:{chains:[],found:{}},textures:{},settings:{target:'jason',chains:{},options:{normal_strength:0.35,glow:true}},builds:{}};
    shownAvatar=A.id; webglAvailable=true;
    stage={set:(k,v)=>ops.push([k,v]),normalStrength:v=>ops.push(['normal',v]),hasNormalMaps:()=>true,mark(){},
    poseDraft:(chains)=>({tail:chains.length>0,ears:chains.length>0}),portraitFrame:()=>{ops.push(['portrait']);return true;}};
    call=(p,v)=>calls.push({p,v});`);
  return {js,get,frames,ops,calls};
}
test('source authored comparison does not save or mutate draft; slider cancels comparison',()=>{
  const {js,ops,calls,get}=fixture();
  js('compareNormals(true)'); assert.equal(get('#compareNormals').attrs['aria-pressed'],'true');
  assert.equal(js('A.settings.options.normal_strength'),.35);
  js('previewOption("normal_strength",.5)');
  assert.deepEqual(ops.map(x=>Array.from(x)),[['authoredNormals',true],['authoredNormals',false],['normal',.5]]);
  assert.deepEqual(calls,[]);
});
test('editing the converted view switches once for live settings, never mutates baked mesh or installs',()=>{
  const {js,ops,calls}=fixture();
  js("let reloaded=0; load=(keep)=>{if(keep) reloaded++}; show='build'; previewOption('smooth_skin',false); previewOption('detail_level','light');");
  assert.equal(js('show'),'build'); assert.equal(js('reloaded'),0);
  js("previewOption('glow',false)"); assert.equal(js('show'),'source'); assert.equal(js('reloaded'),1);
  assert.deepEqual(ops,[]); assert.deepEqual(calls,[]);
});
test('displayed pose capability follows actual rig and excludes borrowed chains',()=>{
  const {js}=fixture();
  js("A.info.chains=[{id:'3'}]; applyDraftPose()"); assert.equal(js("scopeOf('ear_angle')"),'live');
  js("A.swing_from='other.vrm'; applyDraftPose()"); assert.equal(js("scopeOf('ear_angle')"),'convert');
  for(const [k,mode] of [['glow','live'],['normal_strength','live'],['detail_level','convert'],['wing_back','convert'],['portrait_turn','portrait'],['packed','file'],['tail_soft','game'],['face_strength','face']])
    assert.equal(js(`scopeOf('${k}')`),mode);
  js("A.swing_from=null; stage.poseDraft=()=>({tail:true,ears:true,wings:true,shoulders:true,palm:true,thumb:false}); applyDraftPose()");
  for(const [k,mode] of [['wing_back','about'],['wing_size','about'],['shoulders','about'],['thumb','convert'],['tail_soft','swing'],['tail_angle','live']])
    assert.equal(js(`scopeOf('${k}')`),mode,k);
});
test('portrait drags coalesce on animation frame; closed inspector renders nothing',()=>{
  const {js,frames,ops,get,calls}=fixture();
  js('queuePortrait();queuePortrait()'); assert.equal(frames.length,1);frames.shift()();
  assert.equal(ops.length,1);assert.equal(get('#portraitLive').hidden,false);
  get('#advanced').hidden=true;js('queuePortrait()');frames.shift()(); assert.equal(ops.length,1);assert.deepEqual(calls,[]);
});
test('late texture callback cannot activate old character or leak its material into new one',async()=>{
  const {js,calls}=fixture();
  js("let done;call=(path,data)=>{calls.push(path);return new Promise(r=>done=r)}");
  const task=js("changeTexture('muspo',0,'normal','PNG')");
  await new Promise(r=>setImmediate(r));
  assert.deepEqual(calls,['/api/avatar/muspo/texture?material=0&slot=normal']);
  js("A={id:'vivid',textures:{},builds:{}};done({id:'muspo',textures:{0:{normal:'x'}},builds:{}})");
  assert.equal(await task,false); assert.equal(js('A.id'),'vivid');assert.equal(js('Object.keys(A.textures).length'),0);
});