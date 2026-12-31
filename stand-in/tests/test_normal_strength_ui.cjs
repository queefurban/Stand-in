// Offline regression for the real Quick settings widget, save queue, and source/converted preview.
// Run from any directory: node --test <path-to-this-file>
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm'), fs = require('node:fs'), path = require('node:path');
const source = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8').replace(/^import .*;\s*$/gm, '');
class El {
  constructor(tag) { this.tag=tag; this.dataset={}; this.kids=[]; this.attrs={}; this.classList={ add(){}, toggle(){} }; }
  append(...a) { this.kids.push(...a); }
  replaceChildren(...a) { this.kids=a; }
  setAttribute(k,v) { this.attrs[k]=String(v); }
  addEventListener() {}
  querySelector() { return new El('child'); }
  find(fn) { if (fn(this)) return this; for (const x of this.kids) { const out=x?.find?.(fn); if (out) return out; } }
}
function fixture() {
  const nodes=new Map(), el=s=>nodes.get(s)||nodes.set(s,new El(s)).get(s);
  const document={createElement:s=>new El(s),querySelector:el,querySelectorAll:()=>[],body:new El('body')};
  const calls=[], ctx=vm.createContext({document,location:{search:''},URLSearchParams,sessionStorage:{no3d:'1'},EventSource:class {}, addEventListener(){},
    fetch:()=>new Promise(()=>{}),console,structuredClone,setInterval(){},setTimeout(){},clearTimeout(){},calls});
  const run=s=>vm.runInContext(s,ctx);
  run(source('edit-history.js').replace(/export (const|class)/g,'$1'));
  run(source('app.js'));
  run(`drawGlow=()=>{}; drawFooter=()=>{}; drawPortrait=()=>null;
    function avatar(id, maps=true) { return {id, info:{found:{normals:maps}, materials:[],chains:[]},settings:{target:'jason',options:{normal_strength:1},chains:{},shine:{}}, textures:{},builds:{}}; }
    A=avatar('avatar_a'); S.defaults={normal_strength:1}; S.ranges=new Proxy({}, {get:()=>[0,2]});
    const records={avatar_a:A, avatar_b:avatar('avatar_b')}; const visual=[];
    stage.normalStrength=v=>visual.push(v);
    call=async (p,v)=>{const id=p.split('/')[3]; calls.push({id, value:structuredClone(v)}); Object.assign(records[id].settings.options,v.options); return structuredClone(records[id]); };
    drawOpts();`);
  return {run,el,calls};
}
test('Quick slider previews and persists 0/50/100/200%; no duplicate under Advanced', async()=>{
  const {run,el,calls}=fixture();
  for (const v of [0,0.5,1,2]) {
    const row=el('#surfaceControls').find(e=>e.dataset.k==='normal_strength');
    assert.ok(row.find(e=>e.textContent==='Normal map strength'));
    const slider=row.find(e=>e.type==='range'); assert.equal(+slider.min,0); assert.equal(+slider.max,2);
    slider.value=v; slider.oninput(); assert.equal(slider.attrs['aria-valuetext'],(v*100)+'%');
    slider.onchange(); await run('saving'); assert.equal(calls.at(-1).value.options.normal_strength,v);
    assert.equal(run('visual.at(-1)'),v);
    assert.ok(!el('#opts').find(e=>e.dataset.k==='normal_strength'));
  }
});
test('a delayed edit retains its avatar; stale responses cannot overwrite the newly opened one', async()=>{
  const {run,el,calls}=fixture(), range=el('#surfaceControls').find(e=>e.dataset.k==='normal_strength').find(e=>e.type==='range');
  range.value=0.5; range.oninput(); run("A=records.avatar_b; flushEdits()"); await run('saving');
  assert.equal(calls.length,1); assert.equal(calls[0].id,'avatar_a'); assert.equal(calls[0].value.options.normal_strength,0.5);
  assert.equal(run('A.id'),'avatar_b'); assert.equal(run('A.settings.options.normal_strength'),1);
});
test('no-map hint names the actual control and replacement maps enable the source preview hint',()=>{
  const {run,el}=fixture(); const help=()=>el('#surfaceControls').find(e=>e.dataset.k==='normal_strength').find(e=>e.className==='small').textContent;
  run("A.info.found.normals=false; drawOpts()"); assert.match(help(),/Advanced settings.*Pictures/);
  run("A.textures={1:{normal:'test.png'}}; drawOpts()"); assert.match(help(),/Preview in Original/);
});
test('source scale preserves authored XY including handedness, never compounds, never rescales a baked sheet',()=>{
  const ctx=vm.createContext({THREE:{Vector3:class {}}}); vm.runInContext(source('stage.js').replace('export class Stage','class Stage'),ctx);
  const result=vm.runInContext(`(() => {
    const normalScale={copy(v){this.x=v.x;this.y=v.y;return this;},multiplyScalar(s){this.x*=s;this.y*=s;return this;}};
    const mesh={userData:{part:'fur',normalBase:{x:.8,y:-.8}},material:{normalScale}};
    const s=Object.assign(Object.create(Stage.prototype),{kind:'source',meshes:[mesh],hidden:new Set(),cut:{},flags:{},sky:{},sun:{},back:{},draw(){}});
    const steps=[]; for (const n of [1,.5,.5,0,2]) { s.normalStrength(n); steps.push([normalScale.x || 0,normalScale.y || 0]); }
    s.kind='build'; mesh.material.normalScale.x=1; s.normalStrength(.5); steps.push([normalScale.x]);
    return JSON.stringify(steps);
  })()`,ctx);
  assert.deepEqual(JSON.parse(result),[[.8,-.8],[.4,-.4],[.4,-.4],[0,0],[1.6,-1.6],[1]]);
});

test('Undo during an in-flight debounced slider save wins in the serial save queue',async()=>{
  const {run,el,calls}=fixture();
  run(`drawPanel=()=>drawOpts();historyRebase(true);let resolveFirst,serverStrength=1,first=true;
    call=async (p,v)=>{
      calls.push({p,v:structuredClone(v)});serverStrength=v.options.normal_strength;
      const answer=structuredClone(A);answer.settings.options.normal_strength=serverStrength;
      if(first){first=false;return new Promise(r=>resolveFirst=()=>r(answer));}return answer;
    };`);
  const r=el('#surfaceControls').find(e=>e.dataset.k==='normal_strength').find(e=>e.type==='range');
  r.value=.35;r.oninput();r.onchange();
  await new Promise(r=>setImmediate(r));
  assert.equal(calls.length,1);assert.equal(calls[0].v.options.normal_strength,.35);
  await run("performHistory('undo')");
  assert.equal(run('A.settings.options.normal_strength'),1);
  run('resolveFirst()');
  await run('saving');
  assert.deepEqual(calls.map(x=>x.v.options.normal_strength),[.35,1]);
  assert.equal(run('A.settings.options.normal_strength'),1);assert.equal(run('serverStrength'),1);
  assert.equal(run("editHistory.peek(A.id,'redo').after.options.normal_strength"),.35);
});
