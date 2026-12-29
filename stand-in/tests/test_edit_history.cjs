const {test}=require('node:test'), assert=require('node:assert/strict'), fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const ctx=vm.createContext({structuredClone,Date});
vm.runInContext(fs.readFileSync(path.join(__dirname,'../ui/edit-history.js'),'utf8').replace(/export (const|class)/g,'$1'),ctx);
const make=(limit=80,avatars=12)=>vm.runInContext('new EditHistory('+limit+','+avatars+')',ctx);
const plain=x=>JSON.parse(JSON.stringify(x));
test('one long pointer gesture is one step, even across debounce intervals; separate pointer drags remain separate',()=>{
 const h=make();h.rebase('a',{options:{normal_strength:1}});
 for(const [v,time] of [[.8,0],[.5,1000],[.3,2000]])h.record('a',{options:{normal_strength:v}},{group:'pointer:1',pointer:true,time,label:'normal'});
 h.record('a',{options:{normal_strength:.2}},{group:'pointer:2',pointer:true,time:2010,label:'normal'});
 assert.equal(h.move('a','undo').patch.options.normal_strength,.3);
 assert.equal(h.move('a','undo').patch.options.normal_strength,1);
 assert.equal(h.move('a','redo').patch.options.normal_strength,.3);
 assert.equal(h.move('a','redo').patch.options.normal_strength,.2);
});
test('keyboard burst coalesces only same slider; discrete/reset operation is one grouped transaction',()=>{
 const h=make();h.rebase('a',{options:{n:1,tail:0},hidden:[]});
 h.record('a',{options:{n:.9,tail:0}},{group:'keyboard:n',time:0});
 h.record('a',{options:{n:.8,tail:0}},{group:'keyboard:n',time:200});
 h.record('a',{options:{n:.7,tail:0}},{group:'keyboard:n',time:800});
 h.record('a',{options:{n:1,tail:0},hidden:['part']},{label:'reset'});
 assert.deepEqual(plain(h.move('a','undo').patch),{hidden:[],options:{n:.7,tail:0}});
 assert.equal(h.move('a','undo').patch.options.n,.8);
 assert.equal(h.move('a','undo').patch.options.n,1);
});
test('returning a slider to starting value within gesture removes no-op, and editing clears redo on that avatar',()=>{
 const h=make();h.rebase('a',{n:1});h.record('a',{n:0},{group:'pointer:1',pointer:true,time:0});h.record('a',{n:1},{group:'pointer:1',pointer:true,time:500});
 assert.equal(h.peek('a','undo'),null);h.record('a',{n:2});h.move('a','undo');h.record('a',{n:3});
 assert.equal(h.peek('a','redo'),null);
});
test('per-avatar isolation, selection keeps history if same authoritative snapshot, external change resets',()=>{
 const h=make();h.rebase('a',{options:{x:1,y:2}});h.record('a',{options:{x:3,y:2}});h.rebase('b',{options:{x:9,y:2}});h.record('b',{options:{x:8,y:2}});
 assert.equal(h.move('b','undo').patch.options.x,9);assert.equal(h.peek('a','undo').after.options.x,3);
 h.rebase('a',{options:{y:2,x:3}});assert.equal(h.move('a','undo').patch.options.x,1);
 h.rebase('a',{options:{x:4,y:2}});assert.equal(h.peek('a','redo'),null);h.forget('b');assert.equal(h.peek('b','undo'),null);
});
test('preview-only fields retain independent presets; canonical save reconciliation cannot leave divergent history',()=>{
 const h=make();h.rebase('a',{options:{n:1}});h.record('a',{'expression:happy':{ears:.5}},{label:'happy ears'},{'expression:happy':{ears:1}});
 h.record('a',{options:{n:.5}});assert.equal(h.reconcile('a',{options:{n:.5}}),false);
 assert.equal(h.move('a','undo').patch.options.n,1);assert.equal(h.move('a','undo').patch['expression:happy'].ears,1);
 h.record('a',{options:{n:.35}});assert.equal(h.reconcile('a',{options:{n:.4}}),true);assert.equal(h.peek('a','undo'),null);
});
test('bounded stack and avatar cap, clone patches rather than mutating callers',()=>{
 const h=make(2,2);h.rebase('a',{x:{n:0}});let p={x:{n:1}};h.record('a',p);p.x.n=99;
 assert.equal(h.peek('a','undo').after.x.n,1);
 h.record('a',{x:{n:2}});h.record('a',{x:{n:3}});assert.equal(h.move('a','undo').patch.x.n,2);assert.equal(h.move('a','undo').patch.x.n,1);assert.equal(h.peek('a','undo'),null);
 h.rebase('b',{x:1});h.rebase('c',{x:1});assert.equal(h.entry('a'),undefined);
});
