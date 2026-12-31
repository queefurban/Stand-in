// Real-browser appearance regression, isolated from the game, library and user's browser profile.
// node --test tests/test_theme_browser.cjs    (set STANDIN_TEST_BROWSER if Edge isn't in its default location)
const { test } = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
const http = require('node:http'), {spawn} = require('node:child_process');
const { setTimeout: sleep } = require('node:timers/promises');
const ui = path.join(__dirname, '..', 'ui');
const bin = process.env.STANDIN_TEST_BROWSER || [process.env['ProgramFiles(x86)'], process.env.ProgramFiles]
  .filter(Boolean).map(p => path.join(p, 'Microsoft', 'Edge', 'Application', 'msedge.exe')).find(p => fs.existsSync(p));

function origin() {
  // Same HTML, CSS and theme script as the app; isolate from the API, GPU and game.
  const server = http.createServer((req, res) => {
    const f = {'/':'index.html', '/ui/style.css':'style.css', '/ui/studio.css':'studio.css', '/ui/theme.js':'theme.js'}[req.url];
    const mime = {'html':'text/html',css:'text/css',js:'text/javascript'};
    if (f) { res.setHeader('Content-Type', mime[f.split('.').at(-1)]); res.end(fs.readFileSync(path.join(ui,f))); }
    else { res.setHeader('Content-Type', 'text/javascript'); res.end(''); }
  });
  return new Promise(resolve => server.listen(0,'127.0.0.1',()=>resolve({url:'http://127.0.0.1:'+server.address().port+'/', server})));
}
async function eventually(check) {
  const end = Date.now() + 10000;
  while (true) { try { return await check(); } catch(e) { if (Date.now()>=end) throw e; await sleep(80); } }
}
function cdpc(ws) {
  let n=0; const pending = new Map();
  ws.addEventListener('message', ({data}) => {
    const msg=JSON.parse(data), pair=pending.get(msg.id);
    if (pair) { pending.delete(msg.id); msg.error ? pair.reject(Error(msg.error.message)) : pair.resolve(msg.result); }
  });
  return (method, params={}) => new Promise((resolve,reject) => {
    pending.set(++n,{resolve,reject}); ws.send(JSON.stringify({id:n,method,params}));
  });
}
function luma(rgb) {
  const a = rgb.match(/[0-9.]+/g).slice(0,3).map(n=>{const x=n/255;return x<=.04045 ? x/12.92 : ((x+.055)/1.055)**2.4;});
  return .2126*a[0]+.7152*a[1]+.0722*a[2];
}
function ratio(a,b) { const x=luma(a),y=luma(b); return (Math.max(x,y)+.05)/(Math.min(x,y)+.05); }
test('System / Light / Dark; keyboard, canvas, dialog contrast and new-port persistence', {skip: !bin || !fs.existsSync(bin), timeout:60000}, async t => {
  const a=await origin(), b=await origin();
  t.after(()=>{a.server.closeAllConnections(); a.server.close(); b.server.closeAllConnections(); b.server.close();});
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'StandInThemeTest-'));
  const proc=spawn(bin,['--headless=new','--no-first-run','--disable-sync','--disable-background-networking','--disable-extensions','--disable-gpu','--remote-debugging-port=0','--user-data-dir='+dir,'about:blank'],{windowsHide:true,stdio:'ignore'});
  t.after(async()=>{ if(proc.exitCode===null && !proc.killed) proc.kill(); try {fs.rmSync(dir,{force:true,recursive:true,maxRetries:3,retryDelay:250});} catch {} });
  const target=await eventually(async()=>{
    const port=fs.readFileSync(path.join(dir,'DevToolsActivePort'),'utf8').split('\n')[0].trim();
    const listing=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
    const page=listing.find(x=>x.type==='page'); assert.ok(page); return page;
  });
  const ws=new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res,rej)=>{ws.onopen=res; ws.onerror=rej;});
  const call=cdpc(ws);
  t.after(async()=>{ if(ws.readyState===1) { try {ws.send(JSON.stringify({id:9876,method:'Browser.close'}));} finally {ws.close();} } });
  const run=async expression=>{
    const result=await call('Runtime.evaluate',{expression,returnByValue:true});
    assert.ok(!result.exceptionDetails,result.exceptionDetails?.exception?.description); return result.result.value;
  };
  const visit=async url=>{
    await call('Page.navigate',{url});
    await eventually(async()=>assert.equal(await run("location.href === '"+url+"' && document.readyState==='complete' && !!document.querySelector('#themeMode') && !!document.documentElement.dataset.theme"),true));
  };
  const osMode=value=>call('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value}]});
  const set=mode=>run("themeMode.value='"+mode+"';themeMode.dispatchEvent(new Event('change'));");
  const is=(val)=>eventually(async()=>assert.equal(await run('document.documentElement.dataset.theme'),val));
  await osMode('dark'); await visit(a.url); await is('dark');
  assert.equal(await run('themeMode.value'),'dark');await set('system');
  assert.equal(await run('themeMode.labels.length > 0 && themeMode.tagName === "SELECT"'),true);
  await osMode('light'); await is('light');
  await run("document.querySelector('#settings').showModal();themeMode.focus();");
  await call('Input.dispatchKeyEvent',{type:'keyDown',key:'End',code:'End',windowsVirtualKeyCode:35});
  await call('Input.dispatchKeyEvent',{type:'keyUp',key:'End',code:'End',windowsVirtualKeyCode:35});
  await is('dark');
  assert.equal(await run("themeMode === document.activeElement && getComputedStyle(themeMode).outlineStyle !== 'none'"),true);
  const skies={};
  for(const mode of ['dark','light']) {
    await set(mode); await is(mode);
    const c=await run("(()=>{const s=x=>getComputedStyle(document.querySelector(x)); return {body:[s('body').color,s('body').backgroundColor],hint:[s('#themeHint').color,s('#settings').backgroundColor],select:[s('#themeMode').color,s('#themeMode').backgroundColor],cta:[s('#setSave').color,s('#setSave').backgroundColor],sky:s('#stage').backgroundImage};})()");
    for(const k of ['body','hint','select','cta']) assert.ok(ratio(...c[k])>=4.5,k+' '+mode+' must be readable');
    skies[mode]=c.sky;
    const screen=process.env.STANDIN_THEME_SCREEN_DIR;
    if(screen) {
      fs.mkdirSync(screen,{recursive:true});
      const {data}=await call('Page.captureScreenshot',{format:'png'}); fs.writeFileSync(path.join(screen,mode+'.png'),Buffer.from(data,'base64'));
    }
  }
  assert.notEqual(skies.dark,skies.light);
  await osMode('dark'); await is('light'); // explicit override must not follow Windows
  await visit(b.url); await is('light'); assert.equal(await run('themeMode.value'),'light');
  await set('system'); await is('dark'); await osMode('light'); await is('light');
});
