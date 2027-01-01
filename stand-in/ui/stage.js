// The 3D view. Draws only when something changed, because the game may be using the graphics card.
import * as THREE from 'three';
import { GLTFLoader } from '/ui/vendor/loaders/GLTFLoader.js';
import { OrbitControls } from '/ui/vendor/controls/OrbitControls.js';
import { roughness, tuneMaterial, setGlowMask, readSurface } from '/ui/preview-material.js';
import { ExpressionPreview, emptyExpressionCapabilities } from '/ui/preview-expression.js';
import { FurPreview, remember } from '/ui/preview-fur.js';
import { ShapePreview } from '/ui/preview-shape.js';
import { BodyPreview, SwingPreview } from '/ui/preview-body.js';
import { MotionPreview, emptyMotionCapabilities, wetRoughness } from '/ui/preview-motion.js';

const X = new THREE.Vector3(1, 0, 0), Y = new THREE.Vector3(0, 1, 0), Z = new THREE.Vector3(0, 0, 1);
const ease = (k) => { k = Math.min(1, Math.max(0, k)); return k * k * (3 - 2 * k); };

// In one pose a bone's skin matrix is identical for every vertex. Three's
// exact CPU vertex accessor rebuilds it per influence; the fit/load passes
// can share the same double-precision result without sampling fewer points.
// Cache lifetime follows the skeleton. A new epoch revalidates after *any*
// pose change. We still use Three's morph and bind-space math, unchanged.
let boundsEpoch=0;
const palettes=new WeakMap();
function worldPointReader(o,epoch) {
  const fallback=(i,v)=>o.getVertexPosition(i,v).applyMatrix4(o.matrixWorld);
  if(!o.isSkinnedMesh||o.getVertexPosition!==THREE.SkinnedMesh.prototype.getVertexPosition)return fallback;
  const sk=o.skeleton,at=o.geometry.attributes,si=at.skinIndex,sw=at.skinWeight;
  if(!sk||!si||!sw||si.itemSize!==4||sw.itemSize!==4)return fallback;
  let palette=palettes.get(sk);
  if(!palette||palette.tags.length!==sk.bones.length) {
    palette={tags:new Float64Array(sk.bones.length),mats:new Array(sk.bones.length)};
    palettes.set(sk,palette);
  }
  const {tags,mats}=palette,base=new THREE.Vector3(),mix=new THREE.Vector3();
  const morph=o.morphTargetInfluences?.some(w=>w!==0);
  return (i,v)=>{
    if(morph)THREE.Mesh.prototype.getVertexPosition.call(o,i,base);
    else base.fromBufferAttribute(at.position,i);
    base.applyMatrix4(o.bindMatrix);
    v.set(0,0,0);
    for(let k=0;k<4;k++) {
      const w=sw.getComponent(i,k);if(!w)continue;
      const j=si.getComponent(i,k);
      if(tags[j]!==epoch){
        (mats[j]??=new THREE.Matrix4()).multiplyMatrices(sk.bones[j].matrixWorld,sk.boneInverses[j]);
        tags[j]=epoch;
      }
      v.addScaledVector(mix.copy(base).applyMatrix4(mats[j]),w);
    }
    return v.applyMatrix4(o.bindMatrixInverse).applyMatrix4(o.matrixWorld);
  };
}

// Cache only exact posed vertex positions, never a guessed/static skinned bounding sphere.
const pickCaches=new WeakMap();let pickTmp=null;
function signature(o){
  const g=o.geometry;
  return [...o.matrixWorld.elements, g.attributes.position.version,
    ...Object.values(g.morphAttributes.position||[]).map(x=>x.version), ...(o.morphTargetInfluences||[]),
    ...(o.isSkinnedMesh?[...o.bindMatrix.elements,...o.bindMatrixInverse.elements,
      ...o.skeleton.bones.flatMap(b=>b.matrixWorld.elements),...o.skeleton.boneInverses.flatMap(b=>b.elements)]:[])];
}
function exactPositions(o,epoch){
  const sig=signature(o),old=pickCaches.get(o);
  if(old&&sig.length===old.sig.length&&sig.every((v,i)=>v===old.sig[i]))return old;
  const count=o.geometry.attributes.position.count,xyz=new Float64Array(count*3),v=new THREE.Vector3(),read=worldPointReader(o,epoch);
  const box=new THREE.Box3();
  for(let i=0;i<count;i++){
    read(i,v);
    if(!Number.isFinite(v.x+v.y+v.z))return null;
    xyz[i*3]=v.x;xyz[i*3+1]=v.y;xyz[i*3+2]=v.z;box.expandByPoint(v);
  }
  const data={sig,xyz,box,index:null,blocks:null};pickCaches.set(o,data);return data;
}
function blockBounds(o,data){
  const g=o.geometry,idx=g.index,arr=idx?.array||o.userData.index;
  const start=Math.max(0,Math.floor(g.drawRange.start/3)*3),end=Math.min(arr.length,start+g.drawRange.count);
  if(data.index===arr&&data.version===idx?.version&&data.start===start&&data.end===end)return data.blocks;
  const blocks=[],P=data.xyz;
  // Source face order is preserved; this is a conservative exact AABB for each block.
  for(let l=start;l+2<end;l+=384){
    const r=Math.min(end,l+384),lo=[Infinity,Infinity,Infinity],hi=[-Infinity,-Infinity,-Infinity];
    for(let t=l;t<r;t++){const j=arr[t]*3;for(let k=0;k<3;k++){const x=P[j+k];if(x<lo[k])lo[k]=x;if(x>hi[k])hi[k]=x;}}
    blocks.push({l,r,box:new THREE.Box3(new THREE.Vector3(...lo),new THREE.Vector3(...hi))});
  }
  Object.assign(data,{index:arr,version:idx?.version,start,end,blocks});return blocks;
}
function exactHit(raycaster, meshes){
  const {ray}=raycaster,{a,b,c,point,bary}=pickTmp??={a:new THREE.Vector3(),b:new THREE.Vector3(),c:new THREE.Vector3(),point:new THREE.Vector3(),bary:new THREE.Vector3()},epoch=++boundsEpoch;
  let best=null,bestDistance=raycaster.far;
  for(const o of meshes){
    if(!o.visible||!o.geometry.attributes.position)continue;
    const data=exactPositions(o,epoch);if(!data||!ray.intersectsBox(data.box))continue;
    const arr=o.geometry.index?.array||o.userData.index,P=data.xyz;
    for(const block of blockBounds(o,data)){
      if(!ray.intersectsBox(block.box))continue;
      for(let i=block.l;i+2<block.r;i+=3){
        const ia=arr[i],ib=arr[i+1],ic=arr[i+2];
        a.fromArray(P,ia*3);b.fromArray(P,ib*3);c.fromArray(P,ic*3);
        if(!ray.intersectTriangle(a,b,c,false,point))continue;
        const distance=ray.origin.distanceTo(point);
        if(distance<raycaster.near||distance>=bestDistance)continue;
        let uv=null;const attr=o.geometry.attributes.uv;
        if(attr&&THREE.Triangle.getBarycoord(point,a,b,c,bary))
          uv=new THREE.Vector2(attr.getX(ia)*bary.x+attr.getX(ib)*bary.y+attr.getX(ic)*bary.z,attr.getY(ia)*bary.x+attr.getY(ib)*bary.y+attr.getY(ic)*bary.z);
        bestDistance=distance;best={object:o,faceIndex:Math.floor(i/3),uv,distance};
      }
    }
  }
  return best;
}

// Texture.dispose releases the GL texture, not GLTFLoader's decoded native
// ImageBitmap. Only lease this uncached loader payload's actual bitmaps.
const bitmapOwners=new WeakMap(), borrowedBitmaps=new WeakSet();
function claimDecoded(owned) {
  const lease=new Set();
  if(typeof ImageBitmap==='undefined')return lease;
  for(const t of owned) {
    if(!t?.isTexture)continue;
    const image=t.source?.data;
    if(!(image instanceof ImageBitmap))continue;
    if(THREE.Cache.enabled)borrowedBitmaps.add(image);
    if(!lease.has(image)&&!borrowedBitmaps.has(image)) {
      lease.add(image);bitmapOwners.set(image,(bitmapOwners.get(image)||0)+1);
    }
  }
  return lease;
}
function releaseDecoded(lease) {
  if(!lease)return;
  for(const img of lease) {
    const count=bitmapOwners.get(img)||0;
    if(count>1)bitmapOwners.set(img,count-1);
    else if(count===1){bitmapOwners.delete(img);if(!THREE.Cache.enabled&&!borrowedBitmaps.has(img))img.close();}
  }
  lease.clear();
}

export class Stage {
  constructor(canvas, onPick) {
    this.canvas = canvas;
    this.r = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'low-power' });
    this.r.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.scene = new THREE.Scene();
    this.cam = new THREE.PerspectiveCamera(30, 1, 0.01, 100);
    this.ctl = new OrbitControls(this.cam, canvas);
    this.ctl.enableDamping = false;
    this.ctl.addEventListener('change', () => this.draw());
    this.sky = new THREE.HemisphereLight(0xe4edf6, 0x5a4a44, 1.9);
    this.sun = new THREE.DirectionalLight(0xffe2c4, 2.1);
    this.sun.position.set(1.4, 2.2, 2.4);
    this.back = new THREE.DirectionalLight(0x9cc4ff, 0.9);
    this.back.position.set(-1.6, 1.4, -2.2);
    this.scene.add(this.sky, this.sun, this.back, this.shadow());
    this.flags = { wire: false, night: false, walk: false, fur: true };
    this.hidden = new Set();
    this.cut = {};
    this.loads = 0;
    this.shapes = new ShapePreview();
    this.fur = new FurPreview(() => { this.fur.show(this.flags.fur); this.apply(); this.onFur?.(this.fur); });
    this.furColours = 0;
    new ResizeObserver(() => this.size()).observe(canvas.parentElement);
    window.addEventListener("resize",()=>this.size());
    let down = null;
    this.onPick=onPick;this.pendingPick=null;
    const cancel=()=>{down=null;};
    canvas.addEventListener('pointerdown',e=>{
      if(down||!e.isPrimary||e.button!==0){cancel();return;}
      down={id:e.pointerId,x:e.clientX,y:e.clientY,drag:false};
    });
    canvas.addEventListener('pointermove',e=>{
      if(down&&e.pointerId===down.id&&Math.hypot(e.clientX-down.x,e.clientY-down.y)>5)down.drag=true;
    });
    canvas.addEventListener('pointerup',e=>{
      const hit=down;cancel();
      if(!hit||hit.drag||e.pointerId!==hit.id||e.button!==0||Math.hypot(e.clientX-hit.x,e.clientY-hit.y)>5||this.kind!=='source')return;
      this.pendingPick={clientX:e.clientX,clientY:e.clientY,loads:this.loads,color:this.colorPicking};
      this.draw();
    });
    for(const name of ['pointercancel','lostpointercapture','wheel'])canvas.addEventListener(name,cancel);
    window.addEventListener('blur',cancel);
    this.size();
  }

  shadow() {
    const c = document.createElement('canvas');
    c.width = c.height = 128;
    const g = c.getContext('2d'), s = g.createRadialGradient(64, 64, 4, 64, 64, 64);
    s.addColorStop(0, 'rgba(0,0,0,.55)');
    s.addColorStop(1, 'rgba(0,0,0,0)');
    g.fillStyle = s;
    g.fillRect(0, 0, 128, 128);
    this.floor = new THREE.Mesh(new THREE.PlaneGeometry(1.5, 1.5), new THREE.MeshBasicMaterial({ map: new THREE.CanvasTexture(c), transparent: true, depthWrite: false }));
    this.floor.rotation.x = -Math.PI / 2;
    this.floor.visible = false;
    return this.floor;
  }

  size() {
    const b = this.canvas.parentElement.getBoundingClientRect();
    if (!b.width || !b.height) return;
    const ratio=Math.min(devicePixelRatio,2);
    if(this.r.getPixelRatio()!==ratio)this.r.setPixelRatio(ratio);
    this.r.setSize(b.width, b.height, false);
    this.cam.aspect = b.width / b.height;
    this.cam.updateProjectionMatrix();
    this.draw();
  }

  draw() {
    if (this.queued) return;
    this.queued = true;
    requestAnimationFrame((t) => {
      this.queued = false;
      // Wind is layered last on the current source pose, and removed before
      // evaluating the next one. A paused sample holds wind and body exactly.
      const mp=this.motionPreview, wind=mp?.wind;
      wind?.strip();this.swing?.strip();
      if (this.flags.walk && this.bones) { this.step(t / 1000); this.draw(); }
      if (mp?.step(t)) this.draw();
      if (this.expressionPreview?.step(t)) this.draw();
      const advance=mp?.clip && mp.clip!=='idle' ? mp.playing : this.expressionPreview?.state ? this.expressionPreview.isPlaying() : true;
      if (this.swing?.tick(t)) this.draw();
      if(wind?.tick(t,advance)) this.draw();
      if (this.portraitDirty) this.paintFrame();
      if (this.fur.hairs.length) { this.model?.updateMatrixWorld(true); if (this.fur.step(t)) this.draw(); }
      this.r.render(this.scene, this.cam);
      // Intersect exactly the pose/camera that was just rendered, not stale skin bounds.
      const pending=this.pendingPick;this.pendingPick=null;
      if(pending&&pending.loads===this.loads&&this.kind==='source')this.onPick(this.pick(pending,pending.color));
    });
  }

  // A failed or superseded load must release its unsurfaced GPU resources, too.
  resources(root) {
    const owned = new Set();
    root?.traverse(o => {
      if (!o.isMesh) return;
      owned.add(o.geometry);
      if (o.skeleton) owned.add(o.skeleton);
      for (const m of [].concat(o.material || [])) {
        owned.add(m);
        for (const v of Object.values(m)) if (v?.isTexture) owned.add(v);
      }
    });
    return owned;
  }

  clear() {
    this.loads++;
    this.pendingPick=null;
    if (!this.model&&!this.owned) return;
    if(this.model) {
      this.scene.remove(this.model);
      for(const item of this.resources(this.model))this.owned?.add(item);
    }
    try {this.owned?.forEach(item=>item.dispose());}
    finally {releaseDecoded(this.bitmapLease);}
    this.owned=this.bitmapLease=null;
    this.pictureJobs=this.pictureSlots=this.pictureOwned=null;
    this.fur.clear();
    this.expressionPreview = this.motionPreview = this.bodyPreview = this.swing = null;
    this.weatherWetness = 0;
    this.frameBounds = this.fitBounds = this.previewNodes = this.posed = null;
    this.portraitDirty = false;
    this.model = this.bones = this.tint = null;
    this.tints=new Map();
    this.meshes = [];
    this.floor.visible = false;
    this.draw();
  }

  // kind "source": the VRM as it came, with parts that can be hidden. "build": the model the game gets.
  async show(url, { kind, sheets = {}, keepView = false, normalStrength = 1 }) {
    const mine = ++this.loads;
    const loader = new GLTFLoader();
    // The converter uses these normal/emission slots even on VRM/toon materials
    // marked unlit. MeshBasicMaterial would silently throw them away.
    if (kind === 'source') loader.register(parser => ({
      name: 'StandInDraftMaterials',
      beforeRoot() {
        for (const m of parser.json.materials || []) if (m.extensions) delete m.extensions.KHR_materials_unlit;
      },
    }));
    const g = await loader.loadAsync(url);
    const owned=this.resources(g.scene), lease=claimDecoded(owned), extra={};
    const discard=()=>{try{owned.forEach(x=>x.dispose());}finally{releaseDecoded(lease);}};
    let surfaceIssue = null;
    try {
      for (const [k,u] of Object.entries(sheets)) {
        if (mine !== this.loads) break;
        if (k === 'surface') {
          try { extra[k]=await readSurface(u); }
          catch(e) { surfaceIssue='The converted surface sheet could not be read; shine is not shown.'; console.warn(surfaceIssue,e); }
        } else extra[k]=await this.texture(u,k!=='normal');
        if(extra[k]) owned.add(extra[k]);
      }
      if (mine !== this.loads) { discard(); return false; }
    } catch(e) {
      discard();
      if (mine !== this.loads) return false;
      throw e;
    }
    this.clear();
    this.owned=owned;this.bitmapLease=lease;
    this.surfaceIssue=surfaceIssue;
    this.pictureJobs=new Map();this.pictureSlots=new Map();this.pictureOwned=new WeakSet();
    const root = new THREE.Group();
    root.add(g.scene);
    this.kind = kind;
    this.sourceNormalStrength = normalStrength;
    this.previewNodes = new Map();
    this.posed = new Map();
    if (kind==='source') g.scene.traverse(o=>{
      const idx=g.parser.associations.get(o)?.nodes;
      if (o.isBone && Number.isInteger(idx)) this.previewNodes.set(String(idx),o);
    });
    this.meshes = [];
    g.scene.traverse((o) => {
      if (!o.isMesh) return;
      const m = o.material, link = g.parser.associations.get(m);
      o.material = new THREE.MeshStandardMaterial({
        map: m.map || null, color: m.color, roughness: extra.surface ? 1 : roughness('normal'), roughnessMap: extra.surface || null, metalness: 0, side: THREE.DoubleSide, normalMap: extra.normal || m.normalMap || null,
        alphaTest: m.transparent ? 0.35 : m.alphaTest || 0,
        emissive: kind === 'build' ? (extra.glow ? 0xffffff : 0) : m.emissive || 0, emissiveMap: kind === 'build' ? extra.glow || null : m.emissiveMap || null,
        emissiveIntensity: 0,
      });
      owned.add(o.material);
      o.userData.baseColor = o.material.color.clone();
      o.userData.dryRoughness = o.material.roughness;
      if (kind === 'source') {
        o.userData.preview = tuneMaterial(o.material);
        o.material.emissive.multiplyScalar(m.emissiveIntensity ?? 1);
        o.userData.glow0 = { map:o.material.emissiveMap, color:o.material.emissive.clone() };
      } else {
        // The baked normal no longer has a glTF normalTexture entry, so the
        // loader could not apply its derivative-tangent handedness correction.
        o.material.normalScale.set(1,o.geometry.attributes.tangent ? 1 : -1);
      }
      // Preserve the authored strength and GLTFLoader's handedness on meshes without tangents.
      if (kind === 'source') o.userData.normalBase = m.normalScale?.clone() ||
        new THREE.Vector2(1, o.geometry.attributes.tangent ? 1 : -1);
      o.frustumCulled = false;
      o.userData.mat = link ? link.materials : -1;
      const part = o.geometry.userData.part ?? o.userData.part ?? null;
      o.userData.part = part;
      o.userData.index = o.geometry.index ? o.geometry.index.array.slice() : Uint32Array.from({ length: o.geometry.attributes.position.count }, (_, i) => i);
      this.meshes.push(o);
    });
    this.model = root;
    this.scene.add(root);
    root.updateMatrixWorld(true);
    this.findBones(g.scene);
    const box = new THREE.Box3();
    const v = new THREE.Vector3(), epoch=++boundsEpoch;
    const readers=new Map(this.meshes.map(o=>[o,worldPointReader(o,epoch)]));
    for (const o of this.meshes) {
      // a finished model can end with corner points: triangles without any size that give a long tail room in the game
      const p = o.geometry.attributes.position, same = (a, b) => p.getX(a) === p.getX(b) && p.getY(a) === p.getY(b) && p.getZ(a) === p.getZ(b);
      let n = p.count;
      if (kind === 'build') while (n > 3 && same(n - 1, n - 2) && same(n - 2, n - 3)) n -= 3;
      o.userData.points = n;
      const by = Math.max(1, Math.floor(n / 4000));
      const read=readers.get(o);
      for (let i = 0; i < n; i += by) box.expandByPoint(read(i,v));
    }
    // the floor is under the feet, not under a wing tip or a long tail: look only near the middle
    const mid = (box.max.x + box.min.x) / 2, reach = (box.max.y - box.min.y) * 0.16;
    let low = Infinity;
    for (const o of this.meshes) {
      const read=readers.get(o);
      for (let i=0;i<o.userData.points;i+=3) {
        read(i,v);if(Math.abs(v.x-mid)<reach&&v.y<low)low=v.y;
      }
    }
    if (!isFinite(low)) low = box.min.y;
    low = this.gait(low);
    root.position.y = this.ground = -low;
    const h = box.max.y - low;
    root.position.x -= mid;
    this.floor.visible = true;
    this.floor.scale.setScalar(h / 1.7);
    this.fitBounds=box.translate(root.position);
    const oldH=this.height; this.height=h;
    if (!keepView || !oldH) this.resetView(this.fitBounds);
    else {
      const k = h / oldH;
      this.ctl.target.multiplyScalar(k);
      this.cam.position.multiplyScalar(k);
    }
    this.shapes.load(kind==='source' ? this.meshes : []);
    this.expressionPreview=kind==='source' ? new ExpressionPreview(g,this.meshes,this.previewNodes,root,h) : null;
    // glTF may omit an unweighted humanoid parent from its skin palette.
    // If that indexed transform is the actual ancestor of a weighted limb,
    // rotating it is effective; the movement sampler independently proves
    // that relationship. Keep the expression/attachment bone map unchanged.
    const motionNodes=new Map(this.previewNodes);
    if(kind==='source')g.scene.traverse(o=>{
      const i=g.parser.associations.get(o)?.nodes;
      if(Number.isInteger(i)&&!o.isMesh&&!motionNodes.has(String(i)))motionNodes.set(String(i),o);
    });
    if(kind==='source'){this.fur.rest=remember(this.meshes,root);this.humanoid=g.parser.json.asset?.extras?.standinHumanoid;}
    this.bodyPreview=kind==='source' ? new BodyPreview(g,motionNodes,root) : null;
    this.swing=this.bodyPreview ? new SwingPreview(this.bodyPreview,root) : null;
    this.motionPreview=kind==='source' ? new MotionPreview(g,this.meshes,motionNodes,root,this.expressionPreview) : null;
    this.weatherWetness=0;
    this.ctl.update();
    this.apply();
    return true;
  }

  measureVisibleBounds(limit=4000) {
    this.model.updateMatrixWorld(true);
    const box=new THREE.Box3(), v=new THREE.Vector3(), epoch=++boundsEpoch;
    for(const o of this.meshes) {
      if(!o.visible) continue;
      const n=o.userData.points, step=Math.max(1,Math.floor(n/limit));
      const read=worldPointReader(o,epoch);
      for(let i=0;i<n;i+=step)box.expandByPoint(read(i,v));
    }
    return box;
  }

  fullAvatarView() {
    if(!this.model || !(this.height>0)) return false;
    // A deliberate one-shot fit, not a camera follow mode. Include the
    // source's actual deformed geometry at the currently selected emotion,
    // neutral and both animated wag directions; restore the exact pose.
    const bounds=this.measureVisibleBounds();
    const wind=this.motionPreview?.wind;
    wind?.strip();this.swing?.stop();
    try {
      if(this.kind==='source'&&this.expressionPreview?.state)
        this.expressionPreview.sampleMotion(()=>bounds.union(this.measureVisibleBounds(1200)));
      this.motionPreview?.sample(()=>bounds.union(this.measureVisibleBounds(1200)));
      // Include both extremes of the small additive breeze as well as the
      // currently held frame. Never advance the user's actual preview clock.
      if(wind?.amount && wind.joints.length)for(const sec of [0,.9,2.7,4.8]) {
        wind.paint(sec);bounds.union(this.measureVisibleBounds(1200));wind.strip();
      }
    } finally {wind?.strip();wind?.paint();}
    const usable=bounds.isEmpty()?this.fitBounds:bounds;
    // More sideways than the standard Reset: a rear tail is not hidden
    // behind the torso. Users can orbit/zoom out further as usual.
    return this.resetView(usable,{full:true});
  }

  resetView(bounds, options={}) {
    const h=this.height;
    if (!this.model || !(h>0)) return false;
    // Re-measure on an explicit Reset, so wide wings and a newly tilted
    // tail fit without changing the user's orbit or zoom on slider moves.
    if (!bounds) {
      const box=this.measureVisibleBounds();
      bounds=box.isEmpty() ? this.fitBounds : box;
    }
    const center=bounds?.getCenter(new THREE.Vector3()) || new THREE.Vector3(0,h*.5,0);
    const aspect=Math.max(.05,this.cam.aspect || 1);
    const tanY=Math.tan(this.cam.fov*Math.PI/360), tanX=tanY*aspect;
    // Keep the familiar slight three-quarter angle, but solve for the
    // distance that fits the complete bounds in both viewport dimensions.
    // Projecting the eight corners accounts for wings/tails extending in Z.
    const dir=(options.full ? new THREE.Vector3(.83,.075,.55) : new THREE.Vector3(.3,.052,.96)).normalize();
    const right=new THREE.Vector3().crossVectors(Y,dir).normalize();
    const up=new THREE.Vector3().crossVectors(dir,right).normalize();
    let distance=Math.max(.05,h*.62/tanY);
    const marginX=options.full ? .76 : .85, marginY=options.full ? .70 : .78;
    if (bounds && !bounds.isEmpty()) {
      for(const x of [bounds.min.x,bounds.max.x])
      for(const y of [bounds.min.y,bounds.max.y])
      for(const z of [bounds.min.z,bounds.max.z]) {
        const v=new THREE.Vector3(x,y,z).sub(center), depth=v.dot(dir);
        distance=Math.max(distance,depth+Math.abs(v.dot(right))/(tanX*marginX),
          depth+Math.abs(v.dot(up))/(tanY*marginY),depth+.025);
      }
    }
    this.cam.zoom=1; this.cam.updateProjectionMatrix();
    this.ctl.target.copy(center);
    this.cam.position.copy(center).addScaledVector(dir,distance);
    this.ctl.update(); this.draw();
    return true;
  }

  async texture(url, color) {
    const t = await new THREE.TextureLoader().loadAsync(url);
    t.flipY = false;
    t.wrapS = t.wrapT = THREE.RepeatWrapping;
    if (color) t.colorSpace = THREE.SRGBColorSpace;
    return t;
  }

  // Local source pose only. Converter pose.tilt rotates the outer root(s) in
  // armature world X. Blender Z-up <-> glTF Y-up is itself an X rotation.
  // Chain IDs are source node indices (never guess bones from their names).
  poseDraft(chains=[], overrides={}, opts={}, target='jason') {
    const support = {tail:false, ears:false, shoulders:false, palm:false, thumb:false, wings:false};
    if (this.kind!=='source' || !this.previewNodes) return support;
    this.motionPreview?.wind.strip();this.swing?.strip();
    this.expressionPreview?.restoreBones();
    for (const [b,q] of this.posed) b.quaternion.copy(q);
    this.posed.clear();
    if (this.bodyPreview) {
      Object.assign(support,this.bodyPreview.apply({target,chains,overrides,opts}));
      // a movement sample starts from where the shoulders are now
      for (const [b,r] of this.motionPreview?.body?.rest || []) if (this.bodyPreview.rest.has(b)&&b!==this.motionPreview.body.h) r.p.copy(b.position);
    }
    this.model.updateMatrixWorld(true);
    const wanted={tail:new Set(), ears:new Set()};
    for (const c of chains) {
      const as=overrides[c.id]?.as, kind=as || ['tail','ears','hair','whiskers','wings'][c.kind];
      if (!wanted[kind] || (c.how==='auto' && opts.auto_swing===false) || c.how==='none') continue;
      const b=this.previewNodes.get(String(c.id));
      if (b) wanted[kind].add(b);
    }
    for (const [kind, roots] of Object.entries(wanted)) {
      const angle=Number((kind==='tail' ? opts.tail_angle : opts.ear_angle) || 0)*Math.PI/180;
      for (const b of roots) {
        let nested=false; for(let a=b.parent;a;a=a.parent) if(roots.has(a)) {nested=true;break;}
        if (nested) continue;
        support[kind]=true;
        if (!angle || !Number.isFinite(angle)) continue;
        this.posed.set(b,b.quaternion.clone());
        const parent=b.parent.getWorldQuaternion(new THREE.Quaternion());
        const delta=new THREE.Quaternion().setFromAxisAngle(X,angle);
        b.quaternion.premultiply(parent.clone().invert().multiply(delta).multiply(parent));
        b.updateMatrixWorld(true);
      }
    }
    this.expressionPreview?.reapply();
    this.draw();
    return support;
  }

  // Softness or weight: the parts swing for a few seconds. Gives the number of moving joints.
  swingDraft(what, settings, lean=false) {
    if (this.kind!=='source' || !this.swing) return 0;
    this.motionPreview?.wind.strip();
    const n=this.swing.start(what,settings,lean);this.draw();return n;
  }

  expressionCapabilities(info, overrides={}, opts={}) {
    return this.kind==='source' && this.expressionPreview ?
      this.expressionPreview.caps(info,overrides,opts) : emptyExpressionCapabilities();
  }

  expressionDraft(preset, levels, info, overrides={}, opts={}) {
    if(this.kind!=='source' || !this.expressionPreview) return emptyExpressionCapabilities();
    this.motionPreview?.wind.strip();this.swing?.strip();
    if(preset!=='neutral' && this.motionPreview?.clip!=='idle')this.motionPreview?.set('idle');
    const caps=this.expressionPreview.set(preset,levels,info,overrides,opts);
    // Merely refreshing the closed Expressions inspector may request
    // neutral. Do not clear the other studio's explicitly chosen Talk.
    if(preset==='neutral' && this.motionPreview?.clip==='talk')this.motionPreview.render();
    this.draw();
    return caps;
  }

  motionCapabilities() { return this.motionPreview?.caps() || emptyMotionCapabilities(); }

  motionDraft(clip='idle', opts={}) {
    const mp=this.motionPreview;
    if(this.kind!=='source' || !mp || !Object.hasOwn(mp.caps().clips,clip) || !mp.caps().clips[clip])return false;
    mp.wind.strip();this.swing?.strip();
    if(clip!=='idle' && this.expressionPreview?.state)this.expressionPreview.set('neutral',{});
    if(clip!=='idle' && this.flags.walk && this.bones){this.flags.walk=false;this.stand();}
    const ok=mp.set(clip,opts);this.draw();return ok;
  }
  isMotionPlaying() {return !!this.motionPreview?.playing;}
  setMotionPlaying(on) {const v=!!this.motionPreview?.setPlaying(on);this.draw();return v;}
  setMotionSpeed(speed) {return this.motionPreview?.setSpeed(speed) ?? 1;}

  environmentDraft({wetness=0,wind=0}={},info={},overrides={},opts={}) {
    if(this.kind!=='source'||!this.motionPreview)return {wet:false,wind:false,joints:0};
    this.weatherWetness=Number.isFinite(wetness)?Math.max(0,Math.min(1,wetness)):0;
    for(const o of this.meshes) o.material.roughness=wetRoughness(o.userData.dryRoughness,this.weatherWetness);
    const joints=this.motionPreview.wind.configure(wind,info,overrides,opts);
    this.draw();return {wet:true,wind:joints>0,joints};
  }

  isExpressionPlaying() { return !!this.expressionPreview?.isPlaying(); }
  setExpressionPlaying(on) {
    const playing=!!this.expressionPreview?.setPlaying(on);
    if(playing) this.draw();
    return playing;
  }

  // UI can request a small live view without creating a second WebGL context
  // or disturbing the user's main orbit. Values match the portrait converter;
  // the upper-head sample is approximate until the final PNG is generated.
  portraitFrame(canvas, opts={}) {
    if (!canvas || !this.model) return false;
    this.portrait={canvas,zoom:Number(opts.portrait_zoom)||1,turn:Number(opts.portrait_turn ?? 20),
      height:Number(opts.portrait_height)||0};
    this.portraitDirty=true;
    this.draw();
    return true;
  }

  paintFrame() {
    this.portraitDirty=false;
    const f=this.portrait;
    if(!f || !this.model || !f.canvas.isConnected || !f.canvas.getClientRects().length) return;
    const g=f.canvas.getContext('2d');
    if(!g) return;
    if(!this.frameBounds) {
      const H=this.height, v=new THREE.Vector3(), head=[], upper=[];
      for (const o of this.meshes) {
        if (!o.visible) continue;
        const a=o.geometry.attributes, bones=o.skeleton?.bones;
        const which=bones ? bones.map(b=>/(?:^|[_. :])head(?:$|[_. :][0-9]+$)/i.test(b.name)) : null;
        const step=Math.max(1,Math.ceil(o.userData.points/2200));
        for (let i=0;i<o.userData.points;i+=step) {
          o.getVertexPosition(i,v).applyMatrix4(o.matrixWorld);
          if(v.y>H-.35) upper.push([v.x,v.y,v.z]);
          if (which && a.skinIndex && a.skinWeight) {
            let w=0; for(let j=0;j<4;j++) if(which[a.skinIndex.getComponent(i,j)]) w+=a.skinWeight.getComponent(i,j);
            if(w>.6) head.push([v.x,v.y,v.z]);
          }
        }
      }
      const pts=head.length>=30 ? head : upper;
      if(!pts.length) this.frameBounds={x:0,y:H*.84,z:0,half:H*.16};
      else {
        const sorted=(k,abs=false)=>pts.map(p=>abs?Math.abs(p[k]):p[k]).sort((a,b)=>a-b);
        const pct=(a,k)=>a[Math.min(a.length-1,Math.round((a.length-1)*k))];
        const ys=sorted(1), lo=pct(ys,.03), hi=pct(ys,.995);
        const half=Math.min(.42,Math.max(.16,(hi-lo)*.74,pct(sorted(0,true),.97)*1.15));
        this.frameBounds={x:pct(sorted(0),.5),y:(hi+lo)/2-.05*half,z:pct(sorted(2),.5)*.5,half};
      }
    }
    const b=this.frameBounds, D=2.6, rad=Math.PI/180;
    const cam=new THREE.PerspectiveCamera(2*Math.atan(b.half/Math.max(.01,f.zoom)/D)/rad,1,.01,100);
    const center=new THREE.Vector3(b.x,b.y+f.height/100,b.z);
    const dir=new THREE.Vector3(0,0,1).applyAxisAngle(X,3*rad).applyAxisAngle(Y,-f.turn*rad);
    cam.position.copy(center).addScaledVector(dir,D); cam.lookAt(center);
    const size=this.r.getSize(new THREE.Vector2()), d=Math.floor(Math.min(size.x,size.y, Math.max(96,f.canvas.width)));
    if(d<1) return;
    const prev=this.r.getViewport(new THREE.Vector4()), sc=this.r.getScissor(new THREE.Vector4()), st=this.r.getScissorTest();
    try {
      this.r.setViewport(0,0,d,d); this.r.setScissor(0,0,d,d); this.r.setScissorTest(true);
      this.r.render(this.scene,cam);
      const px=Math.round(d*this.r.getPixelRatio());
      g.clearRect(0,0,f.canvas.width,f.canvas.height);
      g.drawImage(this.canvas,0,this.canvas.height-px,px,px,0,0,f.canvas.width,f.canvas.height);
    } finally { this.r.setViewport(prev); this.r.setScissor(sc); this.r.setScissorTest(st); }
  }

  // the user's own picture on one material of the original
  async picture(mat, slot, url) {
    if (this.kind !== 'source' || !this.model || !['color','normal','glow'].includes(slot)) return;
    const now = this.loads, jobs=this.pictureJobs, key=mat + ':' + slot, n=(jobs.get(key)||0)+1;
    jobs.set(key,n);
    const t = await this.texture(url, slot !== 'normal');
    if (now !== this.loads || jobs.get(key)!==n) {
      if(!this.owned?.has(t))t.dispose();
      return;
    }
    const matched = this.meshes.filter(o=>o.userData.mat === mat);
    if (!matched.length) { if(!this.owned?.has(t))t.dispose(); return; }
    const replaced=this.pictureSlots.get(key);
    if(!this.owned.has(t))this.pictureOwned.add(t);
    this.pictureSlots.set(key,t);this.owned.add(t);
    // atlas.Pictures.material makes every replacement inherit the base
    // texture's mapping (not the prior normal or emission texture's UV).
    const like = matched[0].material.map;
    if (like) {
      t.channel=like.channel; t.wrapS=like.wrapS; t.wrapT=like.wrapT;
      t.offset.copy(like.offset); t.repeat.copy(like.repeat); t.center.copy(like.center); t.rotation=like.rotation;
    }
    for (const o of matched) {
      if (slot === 'color') { delete o.userData.pix; o.material.map=t; o.userData.baseColor.set(0xffffff); o.material.color.copy(o.userData.baseColor); }
      if (slot === 'normal') {
        o.material.normalMap=t;
        o.userData.normalBase = new THREE.Vector2(1, o.geometry.attributes.tangent ? 1 : -1);
      }
      if (slot === 'glow') o.userData.glow0 = { map:t, color:new THREE.Color(1,1,1) };
      if (slot === 'glow' || slot === 'color') this.applyGlow(o);
      o.material.needsUpdate=true;
    }
    // Source images stay available for restoration. Superseded *user*
    // pictures are staging assets, not undo snapshots (undo reloads a file).
    // Release only the old texture we created for this exact slot, and
    // only when no other active material or glow source still references it.
    if(replaced && replaced!==t && this.pictureOwned.has(replaced) && ![...this.pictureSlots.values()].includes(replaced) && !this.meshes.some(o=>
      o.userData.glow0?.map===replaced||Object.values(o.material).includes(replaced))) {
      if(this.owned.delete(replaced)){this.pictureOwned.delete(replaced);replaced.dispose();}
    }
    if (slot !== 'normal') this.furColours++;
    this.apply();
    this.onFur?.(null);
  }

  // Body sliders. values: {slider: 0..1}; fetchDelta(name) gets what a slider does, once.
  async shapeDraft(values, fetchDelta) {
    if (this.kind !== 'source' || !this.model) return false;
    const mine = this.loads, s = this.shapes;
    const miss = Object.keys(values).filter((n) => !s.has(n));
    if (miss.length) {
      const got = await Promise.all(miss.map(fetchDelta));
      if (mine !== this.loads) return false;
      miss.forEach((n, i) => s.learn(n, got[i]));
    }
    if (!s.apply(values)) return false;
    this.draw();
    return true;
  }
  // The live fur of the original. what: {fur, kinds, chains, height}; null = nothing to show.
  growFur(what) {
    if (this.kind !== 'source' || !this.model) return;
    const cutName = Object.entries(this.cut).map(([p, l]) => p + ':' + l.size + ':' + [...l].reduce((a, t) => (a * 31 + t) | 0, 7)).join();
    this.fur.want(this, { ...what, nodes: this.previewNodes, humanoid: this.humanoid, hidden: [...this.hidden], cut: this.cut, cutName });
  }
  // Moving fur: sway and soft are the avatar's settings, wind and wet only try it out here.
  swayFur(what) { Object.assign(this.fur.sway, what); this.draw(); }
  async builtFur(url) {
    const mine = this.loads;
    return this.kind === 'build' && this.meshes.length === 1 && this.fur.built(url, this.meshes[0], () => mine === this.loads);
  }

  hasNormalMaps() {
    return !!this.meshes?.some(o => {
      const t=o.material.normalMap;
      return o.visible && t && !!o.geometry.attributes[t.channel ? 'uv'+t.channel : 'uv'];
    });
  }

  shine(mat, preset) {
    if (this.kind !== 'source') return;
    for (const o of this.meshes || []) if(o.userData.mat===mat) {
      o.userData.dryRoughness=roughness(preset);
      o.material.roughness=wetRoughness(o.userData.dryRoughness,this.weatherWetness);
    }
    this.draw();
  }

  normalStrength(value) {
    if (this.kind !== 'source') return; // the built sheet already contains its strength
    const n=Number(value);
    this.sourceNormalStrength=Number.isFinite(n) ? Math.min(2,Math.max(0,n)) : 1;
    this.apply();
  }

  set(flag, on) {
    if(flag==='walk' && on && this.motionPreview?.clip!=='idle')this.motionPreview?.set('idle');
    this.flags[flag] = on;
    if (flag === 'fur') { this.fur.show(on); this.onFur?.(null); }
    if (flag === 'walk' && !on && this.bones) this.stand();
    this.apply();
  }

  apply() {
    const night = this.flags.night;
    this.sky.intensity = night ? 0.16 : 2.2;
    this.sun.intensity = night ? 0.12 : 2.3;
    this.back.intensity = night ? 0.3 : 0.9;
    for (const o of this.meshes || []) {
      const p = o.userData.part;
      o.visible = this.kind !== 'source' || !this.hidden.has(p);
      if (this.kind === 'source' && o.userData.normalBase) {
        const strength=this.flags.authoredNormals ? 1 : this.sourceNormalStrength;
        o.material.normalScale.copy(o.userData.normalBase).multiplyScalar(strength);
        const u=o.userData.preview;
        if(u) { u.siBase.value.copy(o.userData.normalBase); u.siStrength.value=strength; }
      }
      o.material.wireframe = this.flags.wire;
      o.material.emissiveIntensity = this.kind === 'source' && this.flags.glow === false ? 0 : night ? 1.6 : 0.25;
      if (o.userData.preview) o.userData.preview.siExposure.value=o.material.emissiveIntensity;
      this.fur?.light(o.material.emissiveIntensity, this.flags.wire);
      const lit = this.kind === 'source' && this.lit!=null && this.lit === p;
      if (o.userData.baseColor) o.material.color.copy(o.userData.baseColor).multiplyScalar(lit ? 1.9 : 1);
      if (this.kind === 'source') this.trim(o, this.cut[p]);
    }
    this.draw();
  }

  // leaves out the triangles of hidden pieces
  trim(o, gone) {
    const key = gone ? gone.size : 0;
    if ((o.userData.trimmed || 0) === key && (!key || o.userData.cutSource === gone)) return;
    o.userData.trimmed = key;
    o.userData.cutSource = gone;
    const all = o.userData.index, keep = [], at = [];
    for (let t = 0; t < all.length / 3; t++) if (!gone || !gone.has(t)) { keep.push(all[t * 3], all[t * 3 + 1], all[t * 3 + 2]); at.push(t); }
    o.geometry.setIndex(new THREE.BufferAttribute(new Uint32Array(keep), 1));
    o.userData.at = key ? at : null;
  }

  // tints one piece, so it's clear what "this piece" means
  mark(part, triangles) {
    this.tints??=new Map();
    for(const tint of this.tints.values())tint.visible=false;
    if(part!=null&&this.kind==='source'&&triangles?.length){
      for(const o of this.meshes||[]){
        if(!o.visible||o.userData.part!==part)continue;
        let tint=this.tints.get(o),g=tint?.geometry;
        const all=o.userData.index;
        if(!tint){
          g=new THREE.BufferGeometry();
          for(const [k,a] of Object.entries(o.geometry.attributes))g.setAttribute(k,a);
          g.morphAttributes=o.geometry.morphAttributes;g.morphTargetsRelative=o.geometry.morphTargetsRelative;
          g.setIndex(new THREE.BufferAttribute(new Uint32Array(all.length),1).setUsage(THREE.DynamicDrawUsage));
          const m=new THREE.MeshBasicMaterial({color:0xffb35c,transparent:true,opacity:.55,side:THREE.DoubleSide,depthFunc:THREE.LessEqualDepth,polygonOffset:true,polygonOffsetFactor:-2,polygonOffsetUnits:-2,depthWrite:false});
          tint=o.isSkinnedMesh?new THREE.SkinnedMesh(g,m):new THREE.Mesh(g,m);
          if(o.isSkinnedMesh){tint.bindMode=o.bindMode;tint.bind(o.skeleton,o.bindMatrix);}
          if(o.morphTargetInfluences)tint.morphTargetInfluences=o.morphTargetInfluences;
          tint.frustumCulled=false;o.add(tint);this.tints.set(o,tint);
        }
        const idx=g.index.array,gone=this.cut[part];let n=0;
        for(const t of triangles)if(Number.isInteger(t)&&t>=0&&3*t+2<all.length&&!gone?.has(t)){
          idx[n++]=all[t*3];idx[n++]=all[t*3+1];idx[n++]=all[t*3+2];
        }
        g.setDrawRange(0,n);g.index.clearUpdateRanges();g.index.addUpdateRange(0,n);g.index.needsUpdate=true;
        tint.visible=n>0;
      }
    }
    this.draw();
  }

  // The colour picture of a material as pixels. At most 1024 wide, that is enough to look at.
  // the same for any other picture, for the glow of the fur
  pixelsOf(t) {
    this.otherPixels ??= new WeakMap();
    const im = t?.image; if (!im) return null;
    if (!this.otherPixels.has(im)) {
      const k = Math.min(1, 1024 / Math.max(im.width, im.height)), c = document.createElement('canvas');
      c.width = Math.max(1, Math.round(im.width * k)); c.height = Math.max(1, Math.round(im.height * k));
      const g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(im, 0, 0, c.width, c.height);
      this.otherPixels.set(im, { w: c.width, h: c.height, d: g.getImageData(0, 0, c.width, c.height).data });
    }
    return this.otherPixels.get(im);
  }

  pixels(o) {
    const im = o.material.map?.image;
    if (!im) return null;
    if (o.userData.pix?.from !== im) {
      const shared=this.meshes.find(x=>x.userData.pix?.from===im);
      if(shared){o.userData.pix=shared.userData.pix;return o.userData.pix;}
      const k = Math.min(1, 1024 / Math.max(im.width, im.height)), c = document.createElement('canvas');
      c.width = Math.max(1, Math.round(im.width * k)); c.height = Math.max(1, Math.round(im.height * k));
      const g = c.getContext('2d', { willReadFrequently: true });
      g.drawImage(im, 0, 0, c.width, c.height);
      const same = this.meshes.find((x) => x.userData.pix?.from === im);
      o.userData.pix = same ? same.userData.pix : { from: im, w: c.width, h: c.height, d: g.getImageData(0, 0, c.width, c.height).data };
    }
    return o.userData.pix;
  }

  // Shows how a material glows: { how, power, colors, range }, or null for the way it is in the file. engine/atlas.py has the same sum.
  glow(mat, s) {
    if (this.kind !== 'source') return;
    for (const o of this.meshes || []) if(o.userData.mat===mat) {
      o.userData.glowSetting=s;
      this.applyGlow(o);
    }
    this.furColours++; this.onFur?.(null);
    this.draw();
  }

  applyGlow(o) {
    const u=o.userData, m=o.material, s=u.glowSetting, previous=m.emissiveMap;
    m.emissiveMap=u.glow0.map; m.emissive.copy(u.glow0.color);
    if (s?.how==='off') m.emissive.set(0);
    else if(s?.how==='file' && m.emissiveMap && Math.max(m.emissive.r,m.emissive.g,m.emissive.b)<=.001) m.emissive.set(0xffffff);
    else if(s?.how==='all' || s?.how==='color') {
      m.emissiveMap=m.map; m.emissive.copy(u.baseColor);
      if (s.how==='color' && (!m.map || !s.colors?.length)) m.emissive.set(0);
    }
    m.emissive.multiplyScalar(s?.power ?? 1);
    setGlowMask(u.preview,s);
    // Changing mask width, selected colours or power changes small uniforms
    // only. Never repaint/upload the whole source image or recompile on drag.
    if (!!previous!==!!m.emissiveMap || previous?.channel!==m.emissiveMap?.channel) m.needsUpdate=true;
  }

  light(part) { this.lit = part; if (this.kind === 'source') this.apply(); }

  pick(e,wantColor=this.colorPicking) {
    if (this.kind !== 'source' || !this.model) return null;
    const b = this.canvas.getBoundingClientRect(), ray = new THREE.Raycaster();
    if(!b.width||!b.height||e.clientX<b.left||e.clientX>b.right||e.clientY<b.top||e.clientY>b.bottom)return null;
    this.scene.updateMatrixWorld(true);this.cam.updateMatrixWorld(true);
    ray.setFromCamera(new THREE.Vector2(((e.clientX - b.left) / b.width) * 2 - 1, 1 - ((e.clientY - b.top) / b.height) * 2), this.cam);
    const hit=exactHit(ray,this.meshes);
    if (!hit) return null;
    const u = hit.object.userData;
    let color = null;
    let p=null;
    if(wantColor&&hit.uv)try{p=this.pixels(hit.object);}catch(e){console.warn("Source colour unavailable",e);}
    if (p) {
      const at = hit.object.material.map.transformUv(hit.uv.clone()), sum = [0, 0, 0];
      const x = Math.min(p.w - 1, Math.floor(at.x * p.w)), y = Math.min(p.h - 1, Math.floor(at.y * p.h));
      for (let i = -1; i < 2; i++) for (let j = -1; j < 2; j++) {
        const q = 4 * (Math.min(p.h - 1, Math.max(0, y + j)) * p.w + Math.min(p.w - 1, Math.max(0, x + i)));
        for (let k = 0; k < 3; k++) sum[k] += p.d[q + k] / 9;
      }
      color = '#' + sum.map((c) => Math.round(c).toString(16).padStart(2, '0')).join('');
    }
    return { part: u.part, mat: u.mat, color, triangle: u.at ? u.at[hit.faceIndex] : hit.faceIndex };
  }

  // A plain walk, to see whether knees, hips and shoulders bend cleanly. The feet are placed first and the legs follow.
  findBones(scene) {
    const by = {};
    scene.traverse((o) => { if (o.isBone) by[o.name] = o; });
    this.bones = null;
    if (!['L_', 'R_'].every((s) => ['Thigh', 'Calf', 'Foot', 'UpperArm', 'Forearm', 'Hand'].every((n) => by[s + n]))) return;
    const list = [];
    scene.traverse((o) => {  // parents come before their children
      if (!o.isBone) return;
      const world = o.getWorldQuaternion(new THREE.Quaternion());
      list.push({ bone: o, rest: o.quaternion.clone(), world, up: list.find((b) => b.bone === o.parent), turn: new THREE.Quaternion(), own: false,
        above: o.parent.getWorldQuaternion(new THREE.Quaternion()).invert(), at: o.getWorldPosition(new THREE.Vector3()) });
    });
    this.bones = { list, by: Object.fromEntries(list.map((b) => [b.bone.name, b])) };
  }

  // Measures legs, soles and arms once. Returns the height of the soles.
  gait(low) {
    if (!this.bones) return low;
    const { by } = this.bones, v = new THREE.Vector3(), sole = { L: [], R: [] };
    for (const o of this.meshes) {
      const g = o.geometry.attributes;
      if (!o.isSkinnedMesh) continue;
      const names = o.skeleton.bones.map((b) => b.name);
      for (let i = 0; i < g.position.count; i++) for (let c = 0; c < 4; c++) {
        const n = names[g.skinIndex.getComponent(i, c)];
        if ((n === 'L_Foot' || n === 'R_Foot') && g.skinWeight.getComponent(i, c) > 0.6) sole[n[0]].push(o.getVertexPosition(i, v).applyMatrix4(o.matrixWorld).clone());
      }
    }
    const all = [...sole.L, ...sole.R];
    if (all.length) low = Math.min(...all.map((p) => p.y));
    const angle = (y, z) => Math.atan2(-z, -y);  // of a leg bone seen from the side: 0 hangs straight down, more is further back
    this.bones.leg = ['L', 'R'].map((side) => {
      const H = by[side + '_Thigh'].at, K = by[side + '_Calf'].at, A = by[side + '_Foot'].at;
      const under = sole[side].filter((p) => p.y < low + 0.03).map((p) => p.z - A.z);
      const heel = under.length ? Math.min(...under) : -0.05, toe = under.length ? Math.max(...under) : 0.15;
      return { side, H, A, l1: Math.hypot(K.y - H.y, K.z - H.z), l2: Math.hypot(A.y - K.y, A.z - K.z),
        a1: angle(K.y - H.y, K.z - H.z), a2: angle(A.y - K.y, A.z - K.z), sole: under.length ? sole[side].filter((p) => p.y < low + 0.12).map((p) => [p.y - A.y, p.z - A.z]) : [[low - A.y, 0]],
        drop: low - A.y, heel: heel * 0.8, ball: toe * 0.65,
        lean: Math.atan2(A.x - H.x, H.y - A.y) * 0.5 };
    });
    const l = this.bones.leg[0];
    this.bones.stride = (l.l1 + l.l2) * 0.29;
    this.bones.low = low;
    // how far the hips have to come down so that both feet reach the floor at the longest step
    let base = 0, when = 0;
    for (let i = 0; i < 64; i++) for (const [n, leg] of this.bones.leg.entries()) {
      const f = this.foot(leg, i / 64 + n / 2), reach = (leg.l1 + leg.l2) * 0.985;
      const y = f.y + Math.sqrt(Math.max(0, reach * reach - (f.z - leg.H.z) ** 2)) - leg.H.y;
      if (y < base) { base = y; when = i / 64; }
    }
    Object.assign(this.bones, { base, when, bob: Math.min(-base, (l.l1 + l.l2) * 0.022) });
    // the arms hang the way they do in the game, not the way the model is built
    const dir = (a, b) => by[b].at.clone().sub(by[a].at).normalize();
    this.bones.arm = ['L', 'R'].map((side) => {
      const x = Math.sign(by[side + '_UpperArm'].at.x) || 1;
      return { side, upper: new THREE.Quaternion().setFromUnitVectors(dir(side + '_UpperArm', side + '_Forearm'), new THREE.Vector3(0.27 * x, -0.96, 0.07).normalize()),
        fore: new THREE.Quaternion().setFromUnitVectors(dir(side + '_Forearm', side + '_Hand'), new THREE.Vector3(0.25 * x, -0.94, 0.2).normalize()) };
    });
    return low;
  }

  // Where one ankle is at u of its step (0 = heel comes down, 0.62 = toes leave the floor), and how far the foot tips.
  foot(leg, u) {
    u -= Math.floor(u);
    const S = this.bones.stride, stand = 0.62;
    let z, lift = 0, tip;
    if (u < stand) {
      const k = u / stand;
      z = S * (1 - 2 * k);
      tip = k < 0.18 ? -0.3 * (1 - ease(k / 0.18)) : 0.62 * ease((k - 0.55) / 0.45);
    } else {
      const k = (u - stand) / (1 - stand);
      z = S * (2 * ease(k) - 1);
      lift = (leg.l1 + leg.l2) * 0.055 * Math.sin(Math.PI * k) ** 2;
      tip = 0.62 - 0.92 * ease(k / 0.85);
    }
    // it rolls over the ball of the foot when the heel is up, and over the heel when the toes are up
    const p = tip > 0 ? leg.ball : leg.heel, c = Math.cos(tip), s = Math.sin(tip);
    let under = Infinity;  // the lowest point of the tipped foot touches the floor
    for (const [y, d] of leg.sole) under = Math.min(under, y * c - d * s);
    return { y: this.bones.low + lift - under, z: leg.A.z + z + p - (leg.drop * s + p * c), tip };
  }

  stand() {
    for (const b of this.bones.list) b.bone.quaternion.copy(b.rest);
    this.model.position.y = this.ground;
  }

  step(t) { this.pose(t / 1.15); }

  pose(u) {
    const B = this.bones, q = new THREE.Quaternion(), turn = (name, ...parts) => {
      const b = B.by[name];
      if (!b) return;
      b.own = true;
      b.turn.identity();
      for (const [axis, a] of parts) b.turn.multiply(axis.isQuaternion ? axis : q.setFromAxisAngle(axis, a));
    };
    for (const b of B.list) b.own = false;
    const hips = B.base + B.bob * (1 - Math.cos(4 * Math.PI * (u - B.when))) / 2;
    this.model.position.y = this.ground + hips;
    for (const [n, leg] of B.leg.entries()) {
      const f = this.foot(leg, u + n / 2), y = f.y - (leg.H.y + hips), z = f.z - leg.H.z;
      const d = Math.min(Math.hypot(y, z), (leg.l1 + leg.l2) * 0.998), a = Math.atan2(-z, -y);
      const bend = Math.acos(Math.min(1, Math.max(-1, (leg.l1 ** 2 + d * d - leg.l2 ** 2) / (2 * leg.l1 * d))));
      const t1 = a - bend, ky = -leg.l1 * Math.cos(t1), kz = -leg.l1 * Math.sin(t1), ey = -d * Math.cos(a) - ky, ez = -d * Math.sin(a) - kz;
      const t2 = Math.atan2(-ez, -ey);
      turn(leg.side + '_Thigh', [Z, -leg.lean], [X, t1 - leg.a1]);
      turn(leg.side + '_Calf', [Z, -leg.lean], [X, t2 - leg.a2]);
      turn(leg.side + '_Foot', [X, f.tip]);
    }
    const c = Math.cos(2 * Math.PI * (u - 0.03)), twist = 0.07 * c;
    turn('Spine3', [Y, twist * 0.5]);
    turn('Spine5', [Y, twist]);
    turn('Neck0', [Y, twist * 0.4]);
    turn('Head', [Y, 0]);
    for (const arm of B.arm) {
      const w = arm.side === 'L' ? c : -c;
      turn(arm.side + '_UpperArm', [Y, twist], [X, 0.3 * w + 0.02], [arm.upper]);
      turn(arm.side + '_Forearm', [Y, twist], [X, 0.3 * w - 0.2 + 0.12 * w], [arm.fore]);
    }
    for (const b of B.list) {
      if (!b.own) { if (b.up) b.turn.copy(b.up.turn); else b.turn.identity(); }
      b.bone.quaternion.copy(b.above);
      if (b.up) b.bone.quaternion.multiply(q.copy(b.up.turn).invert());
      b.bone.quaternion.multiply(b.turn).multiply(b.world);
    }
  }

  // a small picture for the library
  snapshot() {
    return new Promise((ok) => {
      const c = document.createElement('canvas');
      c.width = c.height = 192;
      const cam = new THREE.PerspectiveCamera(24, 1, 0.01, 100), h = this.height;
      cam.position.set(h * 0.18, h * 0.93, h * 1.02);
      cam.lookAt(0, h * 0.84, 0);
      this.r.render(this.scene, cam);
      const s = Math.min(this.canvas.width, this.canvas.height);
      const g = c.getContext('2d');
      g.fillStyle = '#3a4754';
      g.fillRect(0, 0, 192, 192);
      const keep = this.canvas.width / this.canvas.height;
      cam.aspect = keep;
      cam.updateProjectionMatrix();
      this.r.render(this.scene, cam);
      g.drawImage(this.canvas, (this.canvas.width - s) / 2, (this.canvas.height - s) / 2, s, s, 0, 0, 192, 192);
      this.draw();
      c.toBlob(ok, 'image/png');
    });
  }
}
