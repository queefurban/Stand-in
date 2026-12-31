// Real Edge DOM/keyboard + app callbacks with synthetic stage capabilities, mock local API.
// No real game, avatar, process list, external traffic or installed settings are accessed.
const {test}=require('node:test'), assert=require('node:assert/strict');
const http=require('node:http'), fs=require('node:fs'), os=require('node:os'), path=require('node:path');
const {spawn}=require('node:child_process'), sleep=require('node:timers/promises').setTimeout;
const ui=path.resolve(__dirname,'../ui'), bin=process.env.STANDIN_TEST_BROWSER || [process.env['ProgramFiles(x86)'],process.env.ProgramFiles].filter(Boolean).map(p=>path.join(p,'Microsoft','Edge','Application','msedge.exe')).find(fs.existsSync);
const injected=`
  const fixtureRig={available:true,presets:{neutral:true,happy:true,sad:true,surprised:true,relaxed:true,talk:true},channels:{face:true,ears:true,tail:true,mouth:true},byPreset:{neutral:{},happy:{face:true,ears:true,tail:true},sad:{face:true,ears:true},surprised:{face:true},relaxed:{ears:true},talk:{mouth:true}},faceKinds:{happy:'clip',sad:'components',surprised:'authored'},tailJoints:4};
  const fixtureLog=[];let playing=false,viewFits=0;stage={expressionCapabilities:()=>fixtureRig,expressionDraft:(p,l)=>fixtureLog.push([p,{...l}]),mark(){},fullAvatarView:()=>{viewFits++;return true;},isExpressionPlaying:()=>playing,setExpressionPlaying:b=>playing=!!b,resetView(){}};
  window.fitCount=()=>viewFits;window.isPlaying=()=>playing;
  webglAvailable=true; S={avatars:[],mod:{found:false},game:{},job:{},defaults:{},ranges:{}};
  window.fixtureAvatar=(id,mode='source')=>{A={id,info:{chains:[]},settings:{chains:{},options:{}}};shownAvatar=id;show=mode;syncExpressions(true)};
  window.fixtureLast=()=>fixtureLog.at(-1); window.fixtureAvatar('fixture_a');
  document.querySelector('main').classList.remove('bare');document.querySelector('#panel').hidden=false;document.querySelector('#tools').hidden=false;document.querySelector('#guidedPreview').open=true;
  window.fixtureReady=true;
`;
test('Expression inspector: keyboard, per-avatar samples, unsupported rows, frozen source, explicit global save', {skip:!bin,timeout:60000},async t=>{
  const posts=[];
  const document=fs.readFileSync(path.join(ui,'index.html'));
  const app=fs.readFileSync(path.join(ui,'app.js'),'utf8').replace("import { Stage } from '/ui/stage.js';","class Stage { constructor(){ throw Error('synthetic stage'); }}")+"\n"+injected;
  const s={available:true,revision:'first',controls:[{key:'native_face_gain',label:'Face expressions',value:1,default:1,max:2,hint:'Mapped face strength.'}]};
  const server=http.createServer((req,res)=>{
    const url=new URL(req.url,'http://localhost').pathname;
    if(url==='/api/game-expressions'){
      if(req.method==='POST'){let raw='';req.on('data',b=>raw+=b);req.on('end',()=>{const body=JSON.parse(raw);posts.push(body);s.controls[0].value=body.values.native_face_gain;res.end(JSON.stringify({changed:true,backup:'fixture.bak',settings:s}));});return;}
      return res.end(JSON.stringify(s));
    }
    if(url==='/api/state')return res.end(JSON.stringify({avatars:[],game:{},mod:{found:false},job:{},defaults:{},ranges:{}}));
    if(url==='/api/events'){res.writeHead(200,{'Content-Type':'text/event-stream'});return res.write(': fixture\n\n');}
    if(url==='/ui/app.js'){res.setHeader('Content-Type','text/javascript');return res.end(app);}
    if(url==='/ui/edit-history.js'){res.setHeader('Content-Type','text/javascript');return res.end(fs.readFileSync(path.join(ui,'edit-history.js')));}
    if(url==='/'){res.setHeader('Content-Type','text/html');return res.end(document);}
    const name=url.replace('/ui/','');
    if(['theme.js','style.css','studio.css','icon.svg'].includes(name)){res.setHeader('Content-Type',name.endsWith('js')?'text/javascript':name.endsWith('css')?'text/css':'image/svg+xml');return res.end(fs.readFileSync(path.join(ui,name)));}
    res.writeHead(404);res.end();
  });
  await new Promise(r=>server.listen(0,'127.0.0.1',r));t.after(()=>{server.closeAllConnections();server.close();});
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'StandInExpressionBrowser-'));
  const proc=spawn(bin,['--headless=new','--disable-extensions','--no-first-run','--disable-sync','--disable-background-networking','--disable-gpu','--remote-debugging-port=0','--user-data-dir='+dir,'about:blank'],{windowsHide:true,stdio:'ignore'});
  t.after(()=>{if(proc.exitCode===null)proc.kill();try{fs.rmSync(dir,{recursive:true,force:true,maxRetries:4,retryDelay:100});}catch{}});
  const until=async(fn)=>{let end=Date.now()+7000;for(;;){try{return await fn();}catch(e){if(Date.now()>end)throw e;await sleep(50);}}};
  const tab=await until(async()=>{const p=fs.readFileSync(path.join(dir,'DevToolsActivePort'),'utf8').split('\n')[0].trim();return (await(await fetch('http://127.0.0.1:'+p+'/json/list')).json()).find(x=>x.type==='page');});
  const ws=new WebSocket(tab.webSocketDebuggerUrl);await new Promise((r,j)=>{ws.onopen=r;ws.onerror=j;});let seq=0;const pending=new Map();
  ws.onmessage=({data})=>{const m=JSON.parse(data),p=pending.get(m.id);if(p){pending.delete(m.id);m.error?p[1](Error(m.error.message)):p[0](m.result)}};
  function c(method,params={}){return new Promise((r,j)=>{pending.set(++seq,[r,j]);ws.send(JSON.stringify({id:seq,method,params}));});}
  t.after(()=>{if(ws.readyState===1){ws.send(JSON.stringify({id:99999,method:'Browser.close'}));ws.close();}});
  const run=async(expression)=>{const r=await c('Runtime.evaluate',{expression,returnByValue:true});assert.ok(!r.exceptionDetails,r.exceptionDetails?.exception?.description);return r.result.value;};
  const is=async(expr,val)=>until(async()=>assert.deepEqual(await run(expr),val));
  await c('Page.navigate',{url:'http://127.0.0.1:'+server.address().port+'/'});
  await is('window.fixtureReady',true);
  await run("document.querySelector('#tab-motion').click();document.querySelector('#guidedPreview').open=true;expressionStudio.open=true");await is("document.querySelector('[data-expression=happy]').disabled",false);
  await run("document.querySelector('[data-expression=happy]').click()");await is('fixtureLast()[0]','happy');
  await is('expressionPlayback.textContent','Pause motion');
  await is('expressionStatus.textContent.includes("matching authored Unity face gesture")',true);
  await is('expressionStatus.textContent.includes("4-joint tail preview")',true);
  for(const [key,phrase] of [['sad','Combines the avatar'],['surprised','Uses the authored face pose'],['relaxed','No mapped face shape']]) {
    await run("document.querySelector('[data-expression="+key+"]').click()");await is("expressionStatus.textContent.includes("+JSON.stringify(phrase)+")",true);
  }
  await run("document.querySelector('[data-expression=happy]').click()");
  await run('expressionPlayback.focus()');await is('document.activeElement===expressionPlayback',true);for(const type of ['keyDown','keyUp']) await c('Input.dispatchKeyEvent',{type,key:' ',code:'Space',windowsVirtualKeyCode:32,nativeVirtualKeyCode:32,...(type==='keyDown'?{text:' '}:{})});
  await is('isPlaying()',false);await is('expressionPlayback.textContent','Play motion');
  await run('expressionFullView.focus()');await is('document.activeElement===expressionFullView',true);for(const type of ['keyDown','keyUp']) await c('Input.dispatchKeyEvent',{type,key:' ',code:'Space',windowsVirtualKeyCode:32,nativeVirtualKeyCode:32,...(type==='keyDown'?{text:' '}:{})});
  await is('fitCount()',1);await is('isPlaying()',false);
  await run('expressionPlayback.click()');await is('isPlaying()',true);
  await is("document.querySelector('[data-expression=angry]').disabled",true);await is("document.querySelector('[data-expression-row=wings]').hidden",true);
  await is("document.getElementById('ex-ears').disabled",false); await is("document.getElementById('ex-mouth').disabled",true);
  await run("document.getElementById('ex-ears').focus()");for(const type of ['keyDown','keyUp'])await c('Input.dispatchKeyEvent',{type,key:'ArrowRight',code:'ArrowRight',windowsVirtualKeyCode:39});
  await is('fixtureLast()[1].ears',1.05);await is('isPlaying()',true);await is('fitCount()',1);
  await run('expressionReset.click()');await is('fixtureLast()[1].ears',1);await is('isPlaying()',false);
  await run('expressionPlayback.click();document.getElementById("ex-ears").value="105";document.getElementById("ex-ears").dispatchEvent(new Event("input"));');await is('fixtureLast()[1].ears',1.05);
  await run("document.querySelector('[data-expression=talk]').click()");await is("document.getElementById('ex-mouth').disabled",false);
  await is('expressionStatus.textContent.includes("silent")',true);
  await run("document.querySelector('[data-expression=happy]').click();expressionStudio.open=false");await is('fixtureLast()[0]','neutral');await is('isPlaying()',false);
  await run("document.querySelector('#tab-motion').click();document.querySelector('#guidedPreview').open=true;expressionStudio.open=true");await is('fixtureLast()[1].ears',1.05);await is('isPlaying()',false);
  await run("fixtureAvatar('fixture_b')");await is('isPlaying()',false);await is('expressionPlayback.disabled',true);await run("document.querySelector('[data-expression=happy]').click()");await is('fixtureLast()[1].ears',1);
  await run("fixtureAvatar('fixture_a'); document.querySelector('[data-expression=happy]').click()");await is('fixtureLast()[1].ears',1.05);
  await run("fixtureAvatar('fixture_a','build')");await is('expressionSource.hidden',false);await is("document.querySelector('[data-expression=happy]').disabled",true);await is('expressionFullView.disabled',true);await is('isPlaying()',false);
  await run("openSettings.click();gameExpressions.open=true");await is("!!document.getElementById('global-native_face_gain')",true);
  await run("let g=document.getElementById('global-native_face_gain');g.value=65;g.dispatchEvent(new Event('input'));");assert.equal(posts.length,0);
  await run("saveGameExpressions.click()");await is('ask.open',true);await run("ask.querySelector('[value=no]').click()");await is('ask.open',false); await is('saveGameExpressions.disabled',false); assert.equal(posts.length,0);
  await run("saveGameExpressions.click();ask.querySelector('[value=yes]').click()");await is('gameExpressionStatus.textContent.includes("fixture.bak")',true);
  assert.deepEqual(posts,[{scope:'all-avatars',revision:'first',values:{native_face_gain:.65}}]);
});