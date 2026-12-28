// The 3D view. Draws only when something changed, because the game may be using the graphics card.
import * as THREE from 'three';
import { GLTFLoader } from '/ui/vendor/loaders/GLTFLoader.js';
import { OrbitControls } from '/ui/vendor/controls/OrbitControls.js';

const X = new THREE.Vector3(1, 0, 0), Y = new THREE.Vector3(0, 1, 0), Z = new THREE.Vector3(0, 0, 1);
const ease = (k) => { k = Math.min(1, Math.max(0, k)); return k * k * (3 - 2 * k); };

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
    this.flags = { wire: false, night: false, walk: false };
    this.hidden = new Set();
    this.cut = {};
    this.loads = 0;
    new ResizeObserver(() => this.size()).observe(canvas.parentElement);
    let down = null;
    canvas.addEventListener('pointerdown', (e) => { down = [e.clientX, e.clientY]; });
    canvas.addEventListener('pointerup', (e) => {
      if (down && Math.hypot(e.clientX - down[0], e.clientY - down[1]) < 4) onPick(this.pick(e));
      down = null;
    });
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
      if (this.flags.walk && this.bones) { this.step(t / 1000); this.draw(); }
      this.r.render(this.scene, this.cam);
    });
  }

  clear() {
    this.loads++;
    if (!this.model) return;
    this.scene.remove(this.model);
    this.model.traverse((o) => {
      if (!o.isMesh) return;
      o.geometry.dispose();
      for (const k of ['map', 'normalMap', 'emissiveMap']) o.material[k]?.dispose();
      o.userData.glow0?.map?.dispose();
      o.material.dispose();
      o.skeleton?.dispose();
    });
    this.model = this.bones = this.tint = null;
    this.meshes = [];
    this.floor.visible = false;
    this.draw();
  }

  // kind "source": the VRM as it came, with parts that can be hidden. "build": the model the game gets.
  async show(url, { kind, sheets = {}, keepView = false }) {
    const mine = ++this.loads;
    const g = await new GLTFLoader().loadAsync(url);
    const extra = {};
    for (const [k, u] of Object.entries(sheets)) extra[k] = await this.texture(u, k !== 'normal');
    if (mine !== this.loads) return false;
    this.clear();
    const root = new THREE.Group();
    root.add(g.scene);
    this.kind = kind;
    this.meshes = [];
    g.scene.traverse((o) => {
      if (!o.isMesh) return;
      const m = o.material, link = g.parser.associations.get(m);
      o.material = new THREE.MeshStandardMaterial({
        map: m.map || null, color: m.color, roughness: 0.82, metalness: 0, side: THREE.DoubleSide, normalMap: extra.normal || m.normalMap || null,
        alphaTest: m.transparent ? 0.35 : m.alphaTest || 0,
        emissive: kind === 'build' ? (extra.glow ? 0xffffff : 0) : m.emissive || 0, emissiveMap: kind === 'build' ? extra.glow || null : m.emissiveMap || null,
        emissiveIntensity: 0,
      });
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
    const v = new THREE.Vector3();
    for (const o of this.meshes) {
      // a finished model can end with corner points: triangles without any size that give a long tail room in the game
      const p = o.geometry.attributes.position, same = (a, b) => p.getX(a) === p.getX(b) && p.getY(a) === p.getY(b) && p.getZ(a) === p.getZ(b);
      let n = p.count;
      if (kind === 'build') while (n > 3 && same(n - 1, n - 2) && same(n - 2, n - 3)) n -= 3;
      o.userData.points = n;
      const by = Math.max(1, Math.floor(n / 4000));
      for (let i = 0; i < n; i += by) box.expandByPoint(o.getVertexPosition(i, v).applyMatrix4(o.matrixWorld));
    }
    // the floor is under the feet, not under a wing tip or a long tail: look only near the middle
    const mid = (box.max.x + box.min.x) / 2, reach = (box.max.y - box.min.y) * 0.16;
    let low = Infinity;
    for (const o of this.meshes) for (let i = 0; i < o.userData.points; i += 3) {
      o.getVertexPosition(i, v).applyMatrix4(o.matrixWorld);
      if (Math.abs(v.x - mid) < reach && v.y < low) low = v.y;
    }
    if (!isFinite(low)) low = box.min.y;
    low = this.gait(low);
    root.position.y = this.ground = -low;
    const h = box.max.y - low;
    root.position.x -= mid;
    this.floor.visible = true;
    this.floor.scale.setScalar(h / 1.7);
    if (!keepView || !this.height) {
      const d = (h * 0.62) / Math.tan((this.cam.fov * Math.PI) / 360);
      this.ctl.target.set(0, h * 0.5, 0);
      this.cam.position.set(d * 0.3, h * 0.62, d * 0.96);
    } else {
      const k = h / this.height;
      this.ctl.target.multiplyScalar(k);
      this.cam.position.multiplyScalar(k);
    }
    this.height = h;
    this.ctl.update();
    this.apply();
    return true;
  }

  async texture(url, color) {
    const t = await new THREE.TextureLoader().loadAsync(url);
    t.flipY = false;
    t.wrapS = t.wrapT = THREE.RepeatWrapping;
    if (color) t.colorSpace = THREE.SRGBColorSpace;
    return t;
  }

  // the user's own picture on one material of the original
  async picture(mat, slot, url) {
    const now = this.loads, t = await this.texture(url, slot !== 'normal');
    if (now !== this.loads) return;
    for (const o of this.meshes) {
      if (o.userData.mat !== mat) continue;
      if (slot === 'color') { o.material.map = t; o.material.color.set(0xffffff); }
      if (slot === 'normal') o.material.normalMap = t;
      if (slot === 'glow') {
        o.material.emissiveMap = t; o.material.emissive.set(0xffffff);
        o.userData.glow0 = { map: t, color: new THREE.Color(1, 1, 1) };
      }
      o.material.needsUpdate = true;
    }
    this.apply();
  }

  set(flag, on) {
    this.flags[flag] = on;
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
      o.material.wireframe = this.flags.wire;
      o.material.emissiveIntensity = night ? 1.6 : 0.25;
      const lit = !!this.lit && this.lit === p;
      if (lit !== !!o.userData.lit) {
        o.userData.lit = lit;
        o.material.color.multiplyScalar(lit ? 1.9 : 1 / 1.9);
      }
      if (this.kind === 'source') this.trim(o, this.cut[p]);
    }
    this.draw();
  }

  // leaves out the triangles of hidden pieces
  trim(o, gone) {
    const key = gone ? gone.size : 0;
    if ((o.userData.trimmed || 0) === key) return;
    o.userData.trimmed = key;
    const all = o.userData.index, keep = [], at = [];
    for (let t = 0; t < all.length / 3; t++) if (!gone || !gone.has(t)) { keep.push(all[t * 3], all[t * 3 + 1], all[t * 3 + 2]); at.push(t); }
    o.geometry.setIndex(new THREE.BufferAttribute(new Uint32Array(keep), 1));
    o.userData.at = key ? at : null;
  }

  // tints one piece, so it's clear what "this piece" means
  mark(part, triangles) {
    if (this.tint) { this.tint.removeFromParent(); this.tint.geometry.dispose(); this.tint.material.dispose(); this.tint = null; }
    const o = part != null && this.kind === 'source' && this.meshes?.find((m) => m.userData.part === part);
    if (o) {
      const g = new THREE.BufferGeometry(), all = o.userData.index, idx = new Uint32Array(triangles.length * 3);
      for (const [k, a] of Object.entries(o.geometry.attributes)) g.setAttribute(k, a);
      triangles.forEach((t, i) => { for (let c = 0; c < 3; c++) idx[i * 3 + c] = all[t * 3 + c]; });
      g.setIndex(new THREE.BufferAttribute(idx, 1));
      const m = new THREE.MeshBasicMaterial({ color: 0xffb35c, transparent: true, opacity: 0.55, side: THREE.DoubleSide, depthFunc: THREE.LessEqualDepth, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2 });
      this.tint = o.isSkinnedMesh ? new THREE.SkinnedMesh(g, m) : new THREE.Mesh(g, m);
      if (o.isSkinnedMesh) this.tint.bind(o.skeleton, o.bindMatrix);
      this.tint.frustumCulled = false;
      o.add(this.tint);
    }
    this.draw();
  }

  // The colour picture of a material as pixels. At most 1024 wide, that is enough to look at.
  pixels(o) {
    const im = o.material.map?.image;
    if (!im) return null;
    if (o.userData.pix?.from !== im) {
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
    for (const o of this.kind === 'source' ? this.meshes : []) {
      if (o.userData.mat !== mat) continue;
      const m = o.material, u = o.userData;
      u.glow0 ||= { map: m.emissiveMap, color: m.emissive.clone() };
      if (u.glowMap) { u.glowMap.dispose(); u.glowMap = null; }
      m.emissiveMap = u.glow0.map; m.emissive.copy(u.glow0.color);
      if (s?.how === 'off') m.emissive.set(0);
      else if (s?.how === 'file' && m.emissiveMap && !m.emissive.getHex()) m.emissive.set(0xffffff);  // switched off in the file
      else if (s?.how === 'all') { m.emissiveMap = m.map; m.emissive.copy(m.map ? new THREE.Color(1, 1, 1) : m.color); }
      else if (s?.how === 'color') {
        const p = this.pixels(o);
        m.emissive.set(p ? 0xffffff : 0);
        if (p) {
          const c = document.createElement('canvas'), out = new ImageData(p.w, p.h), far = Math.max(0.02, 0.4 * s.range);
          const tone = (r, g, b) => [0.3 * (r * 0.299 + g * 0.587 + b * 0.114) / 255, (b - g) / 510, (r - g) / 510];
          const want = s.colors.map((x) => tone(...[1, 3, 5].map((k) => parseInt(x.slice(k, k + 2), 16))));
          for (let i = 0; i < p.d.length; i += 4) {
            const a = tone(p.d[i], p.d[i + 1], p.d[i + 2]);
            let w = 0;
            for (const b of want) w = Math.max(w, ease((far - Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2])) / (far * 0.35)));
            for (let k = 0; k < 3; k++) out.data[i + k] = p.d[i + k] * w ** 0.45;
            out.data[i + 3] = 255;
          }
          c.width = p.w; c.height = p.h;
          c.getContext('2d').putImageData(out, 0, 0);
          const t = new THREE.CanvasTexture(c);
          t.flipY = false; t.colorSpace = THREE.SRGBColorSpace;
          t.wrapS = m.map.wrapS; t.wrapT = m.map.wrapT; t.offset.copy(m.map.offset); t.repeat.copy(m.map.repeat); t.rotation = m.map.rotation; t.channel = m.map.channel;
          m.emissiveMap = u.glowMap = t;
        }
      }
      if (s?.power != null) m.emissive.multiplyScalar(s.power);
      m.needsUpdate = true;
    }
    this.apply();
  }

  light(part) { this.lit = part; if (this.kind === 'source') this.apply(); }

  pick(e) {
    if (this.kind !== 'source' || !this.model) return null;
    const b = this.canvas.getBoundingClientRect(), ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2(((e.clientX - b.left) / b.width) * 2 - 1, 1 - ((e.clientY - b.top) / b.height) * 2), this.cam);
    const hit = ray.intersectObjects(this.meshes.filter((o) => o.visible), false)[0];
    if (!hit) return null;
    const u = hit.object.userData;
    let color = null;
    const p = hit.uv && this.pixels(hit.object);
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
