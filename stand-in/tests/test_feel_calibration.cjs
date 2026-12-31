const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const ui=path.join(__dirname,'../ui'),uri=s=>'data:text/javascript;base64,'+Buffer.from(s).toString('base64');
async function core(){const url=uri(fs.readFileSync(path.join(ui,'vendor/three.module.min.js'),'utf8')),T=await import(url),c=await import(uri(fs.readFileSync(path.join(ui,'feel-calibration.js'),'utf8').replace("from 'three'","from "+JSON.stringify(url))));return {T,c};}
test('indexed attachment island and untouched remote body weights, exact restoration',async()=>{
 const {T,c}=await core(),g=new T.BufferGeometry();
 g.setAttribute('position',new T.Float32BufferAttribute([0,0,0,1,0,0,0,1,0, 5,0,0,6,0,0,5,1,0],3));g.setIndex([0,1,2,3,4,5]);
 g.setAttribute('skinIndex',new T.Uint16BufferAttribute(new Array(6).fill([0,0,0,0]).flat(),4));
 g.setAttribute('skinWeight',new T.Float32BufferAttribute(new Array(6).fill([1,0,0,0]).flat(),4));
 const a=new T.Bone(),b=new T.Bone(),m=new T.SkinnedMesh(g,new T.MeshBasicMaterial()),s=new T.Group();a.name='chest';b.name='buckle';s.add(a,b,m);s.updateMatrixWorld(true);m.bind(new T.Skeleton([a,b]));
 const stage={model:s,scene:new T.Scene(),meshes:[m],height:1.7,draw(){},motionPreview:{nodes:new Map([['0',a],['1',b]]),human:{chest:0},wind:{strip(){}},set(){},restoreBody(){}}};
 const cal=new c.Calibration(stage,{info:{chains:[]},settings:{chains:{}}});const before=Array.from(g.attributes.skinIndex.array);
 cal.marks={A:{mesh:0,vertex:0},B:{mesh:0,vertex:1}};
 const msg=cal.attachment({mode:'rigid',anchor:1});assert.match(msg,/3 connected/);assert.equal(g.attributes.skinIndex.getX(0),1);assert.equal(g.attributes.skinIndex.getX(3),0);
 cal.reset();assert.deepEqual(Array.from(g.attributes.skinIndex.array),before);
 const flex=cal.attachment({mode:'flex',anchor:0,second:1});assert.match(flex,/two-anchor/);assert.equal(g.attributes.skinWeight.getX(0),1);assert.equal(g.attributes.skinWeight.getY(1),1);assert.equal(g.attributes.skinWeight.getX(3),1);
 cal.stop();assert.deepEqual(Array.from(g.attributes.skinIndex.array),before);
});
test('effort sample rises on sprint and eases; wet impulse dissipates; malformed island rejected',async()=>{
 const {c}=await core();assert.equal(c.effortAt(1).effort,0);assert.ok(c.effortAt(7).effort>.9);assert.ok(c.effortAt(20).effort<.1);
 assert.ok(Math.abs(c.wetAngle(.4,1,20))<Math.abs(c.wetAngle(.4,0,20))||Math.abs(c.wetAngle(.7,1,20))<Math.abs(c.wetAngle(.7,0,20)));
 assert.equal(c.island([0,1,20],3,0),null);assert.deepEqual(c.island([0,1,2,3,4,5],6,0),[0,1,2]);
});
test('ear/tail/hair selection rejects human nodes and ambiguous ancestry; disabled tail and ear exact rest',async()=>{
 const {T,c}=await core(),model=new T.Group(),root=new T.Bone(),child=new T.Bone();child.position.z=.2;root.add(child);model.add(root);model.updateMatrixWorld(true);
 const stage={model,scene:new T.Scene(),meshes:[],height:1.7,draw(){},motionPreview:{nodes:new Map([['4',root],['5',child]]),human:{},wind:{strip(){}},set(){},restoreBody(){}}};
 const av={info:{chains:[{id:'4',kind:0,how:'file',joint_nodes:[4,5]}]},settings:{chains:{}}};const cal=new c.Calibration(stage,av);
 cal.render('seat',{chain:'4',enabled:false,angle:45,axis:'x'},1);assert.equal(root.quaternion.x,0);
 cal.render('seat',{chain:'4',enabled:true,angle:45,axis:'x'},1);assert.ok(root.quaternion.x>0);assert.ok(child.quaternion.x>0);
 cal.reset();assert.equal(root.quaternion.x,0);assert.equal(child.quaternion.x,0);
 stage.motionPreview.human={hips:4};assert.equal(cal.chain({chain:'4'},'tail'),null);
 cal.stop();
});
test('lip trial applies only actual available authored targets and restores exact neutral',async()=>{
 const {T,c}=await core(),model=new T.Group(),m=new T.Mesh(new T.BufferGeometry());m.morphTargetInfluences=[.2,.1];model.add(m);
 const exp={morphs:[{o:m,valid:{happy:[[0,1]],VisOpen:[[1,1]]},rest:[.2,.1]}],restoreBones(){},restoreMorphs(){m.morphTargetInfluences=[.2,.1];}};
 const cal=new c.Calibration({model,scene:new T.Scene(),meshes:[m],height:1.7,draw(){},expressionPreview:exp},{info:{chains:[]},settings:{chains:{}}});
 cal.render('lip',{enabled:true,face:.6,open:.5},0);assert.deepEqual(m.morphTargetInfluences,[.8,.6]);cal.stop();assert.deepEqual(m.morphTargetInfluences,[.2,.1]);
});
