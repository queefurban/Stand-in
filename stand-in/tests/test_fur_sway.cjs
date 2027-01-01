// The movement of the fur in the 3D view: calm, wind, water, a pause of the picture, and the limits.
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const load=()=>import('data:text/javascript;base64,'+Buffer.from(fs.readFileSync(path.join(__dirname,'../ui/fur-sway.js'),'utf8')).toString('base64'));
const UP=[1,0,0],LAY=[0,-1,0];
async function run(set,{fps=60,s=8,move=0}={}){const {Sway}=await load(),w=new Sway();Object.assign(w,set);w.fill([{len:.02,high:.009},{len:.012,high:.004}]);let mean=0,n=0,most=0,jump=0,last=[0,0,0];
  for(let f=0;f<s*fps;f++){w.begin(1/fps,[w.wind*.8,0,w.wind*.6]);const p=[move*Math.sin(f/fps*6),1,0];w.patch(1,p,LAY,UP);const o=[...w.patch(0,p,LAY,UP)],l=Math.hypot(...o);most=Math.max(most,l);if(f)jump=Math.max(jump,Math.hypot(...o.map((x,k)=>x-last[k]))*fps);last=o;if(f>s*fps/2){mean+=l;n++;}assert.ok(o.every(Number.isFinite));}
  return {mean:mean/n,most,jump,last,w};}
test('still air: still fur; more wind, more movement; the same at every frame rate',async()=>{
  assert.equal((await run({})).most,0);const a=await run({wind:.3}),b=await run({wind:1.5}),slow=await run({wind:1.5},{fps:30}),fast=await run({wind:1.5},{fps:144});
  assert.ok(a.mean>.0005&&b.mean>a.mean*1.3,`${a.mean} ${b.mean}`);assert.ok(Math.abs(slow.mean/fast.mean-1)<.15);assert.ok(b.most<.0205&&b.jump<.4);
});
test('the sliders: strength from nothing to more, softness slower',async()=>{
  assert.equal((await run({wind:1.5,sway:0})).most,0);assert.ok((await run({wind:1.5,sway:1.5})).mean>(await run({wind:1.5})).mean*1.2);
  assert.ok((await run({wind:1.5,soft:2})).jump<(await run({wind:1.5,soft:.5})).jump*.7);
});
test('the body alone moves it too; soaked fur lies flat, moves less and dries again',async()=>{
  assert.ok((await run({},{move:.1})).most>.0005);const wet=await run({wet:3});assert.ok(wet.last[0]<-.002&&wet.jump<.02);assert.ok(wet.last[0]>-.009);
  assert.ok((await run({wet:3},{move:.1})).w.now===1);wet.w.wet=0;for(let f=0;f<300;f++){wet.w.begin(1/60,[0,0,0]);wet.w.patch(0,[0,1,0],LAY,UP);}assert.ok(Math.hypot(...wet.w.patches[0].out)<1e-6);
});
