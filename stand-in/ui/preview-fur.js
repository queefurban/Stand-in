// The fur in the 3D view. Original + edits: grown live by fur-worker.js. Last conversion: the converter's own hairs (coat_preview).
import * as THREE from 'three';
import { Sway } from '/ui/fur-sway.js';

const ARMS = { Shoulder: 'UpperArm', UpperArm: 'LowerArm', LowerArm: 'Hand' }, LEGS = { UpperLeg: 'LowerLeg', LowerLeg: 'Foot' };
const LEN = { head: .012, neck: .020, Shoulder: .020, UpperArm: .015, LowerArm: .014, Hand: .006, hips: .018, UpperLeg: .017, LowerLeg: .014, Foot: .006, Toes: .006, spine: .021, chest: .021, upperChest: .021 };
const SWING = [['tail', .030, 3], ['ears', .009, 1], ['hair', .015, 0], ['whiskers', .004, 1], ['wings', .006, 0]];

// one hair is one triangle, lit like the skin below it, a little darker at the root so single hairs can be told apart
export function furMaterial() {
  const m = new THREE.MeshStandardMaterial({ roughness: .82, metalness: 0, side: THREE.DoubleSide });
  m.userData.glow = { value: .25 }; m.userData.push = { value: null }; m.userData.wet = { value: 0 }; m.userData.shade = { value: 1 };
  m.onBeforeCompile = (s) => {
    s.uniforms.siGlow = m.userData.glow; s.uniforms.siPush = m.userData.push; s.uniforms.siWet = m.userData.wet; s.uniforms.siShade = m.userData.shade;
    s.vertexShader = 'uniform sampler2D siPush;\nattribute vec4 furColor;\nattribute vec4 furGlow;\nvarying vec4 siColor;\nvarying vec3 siShine;\n' + s.vertexShader.replace('#include <begin_vertex>', '#include <begin_vertex>\nsiColor = furColor; siShine = furGlow.rgb;')
      // only the tips are pushed, each by the bones its skin hangs on
      .replace('#include <project_vertex>', `vec4 mvPosition = modelViewMatrix * vec4(transformed, 1.0);
#ifdef USE_SKINNING
if (furColor.a > .5) { vec3 p = vec3(0.0); for (int k = 0; k < 4; k++) p += skinWeight[k] * texelFetch(siPush, ivec2(int(skinIndex[k]), 0), 0).xyz; mvPosition.xyz += mat3(viewMatrix) * p; }
#endif
gl_Position = projectionMatrix * mvPosition;`);
    s.fragmentShader = 'varying vec4 siColor;\nvarying vec3 siShine;\nuniform float siGlow;\nuniform float siWet;\nuniform float siShade;\n' + s.fragmentShader
      .replace('#include <color_fragment>', 'diffuseColor.rgb = pow(siColor.rgb, vec3(2.2)) * mix(1.0 - .38 * siShade, 1.0 + .1 * siShade, siColor.a) * mix(1.0, .36, siWet);')
      .replace('#include <roughnessmap_fragment>', 'float roughnessFactor = roughness * mix(1.0, .6, siWet);')
      .replace('#include <normal_fragment_begin>', 'vec3 normal = normalize(vNormal); vec3 nonPerturbedNormal = normal;')
      .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += min(pow(siShine, vec3(2.2)) * siGlow, vec3(siGlow));');
  };
  m.customProgramCacheKey = () => 'standin-fur-v3';
  return m;
}

function hairMesh(over, h, material) {
  const g = new THREE.BufferGeometry();
  g.setAttribute('position', new THREE.BufferAttribute(h.pos, 3)); g.setAttribute('normal', new THREE.BufferAttribute(h.nor, 3));
  g.setAttribute('furColor', new THREE.BufferAttribute(h.col, 4, true)); g.setAttribute('furGlow', new THREE.BufferAttribute(h.glow, 4, true));
  g.setAttribute('skinIndex', new THREE.BufferAttribute(h.joints, 4)); g.setAttribute('skinWeight', new THREE.BufferAttribute(h.weights, 4));
  const o = new THREE.SkinnedMesh(g, material);
  o.bindMode = over.bindMode; o.bind(over.skeleton, over.bindMatrix); o.bindMatrixInverse.copy(over.bindMatrixInverse);
  o.frustumCulled = false; o.userData.fur = true; o.raycast = () => {};
  return o;
}

// The state of the skeleton before any pose, taken once when a model is loaded.
export function remember(meshes, root) {
  root.updateMatrixWorld(true);
  const at = new Map(), all = [];
  for (const o of meshes) if (o.isSkinnedMesh) {
    const front = new THREE.Matrix4().multiplyMatrices(o.matrixWorld, o.bindMatrixInverse), M = o.skeleton.bones.map((b, i) => {
      if (!at.has(b)) at.set(b, b.getWorldPosition(new THREE.Vector3()));
      return front.clone().multiply(b.matrixWorld).multiply(o.skeleton.boneInverses[i]).multiply(o.bindMatrix);
    });
    all.push([o, M]);
  }
  root.traverse((o) => { if (!o.isMesh && !at.has(o)) at.set(o, o.getWorldPosition(new THREE.Vector3())); });
  return { at, all };
}

const srgb = (c) => [c.r, c.g, c.b].map((x) => Math.min(1, Math.pow(Math.max(0, x), 1 / 2.2)));

export function skinOf(rest, { nodes, humanoid, height, kinds, chains, pixels, pixelsOf }) {
  const bone = (n) => nodes.get(String(humanoid?.[n])), at = (n) => { const b = bone(n); return b && rest.at.get(b); }, sub = (a, b) => a.clone().sub(b), scale = 1.75 / height;
  const head = at('head'), hips = at('hips'), L = at('leftUpperArm') || at('leftUpperLeg'), R = at('rightUpperArm') || at('rightUpperLeg');
  if (!head || !hips || !L || !R || !(height > 0)) return null;
  const up = new THREE.Vector3(0, 1, 0), left = sub(L, R).setY(0).normalize(), ahead = new THREE.Vector3().crossVectors(left, up).normalize();
  if (!(ahead.lengthSq() > .5)) return null;
  const down = up.clone().negate().addScaledVector(ahead, -.1), name = new Map();
  for (const n of Object.keys(humanoid)) { const b = bone(n); if (b) name.set(b, n); }
  const swing = new Map(), next = new Map();
  for (const c of chains) {
    const k = SWING.findIndex((x) => x[0] === c.kind); if (k < 0) continue;
    (c.joints || []).forEach((id, i) => { const b = nodes.get(String(id)), t = nodes.get(String(c.tails?.[i])); if (b) { swing.set(b, k); if (t) next.set(b, t); } });
    const b = nodes.get(String(c.id)); if (b && !swing.has(b)) swing.set(b, k);
  }
  const facts = new Map(), one = (b) => {
    if (facts.has(b)) return facts.get(b);
    let r; const n = name.get(b), side = n?.startsWith('left') ? 'left' : 'right', part = n?.replace(/^(left|right)/, ''), up1 = b.parent && (b.parent.isBone || rest.at.has(b.parent)) && b !== bone('hips') ? b.parent : null;
    if (swing.has(b)) {
      const p = rest.at.get(b), t = next.get(b) || b.children.find((c) => c.isBone), above = up1 && facts.get(up1);
      let d = t ? sub(rest.at.get(t), p) : null; if (!d || d.length() * scale < .002) d = swing.has(b.parent) && above ? above.dir.clone() : sub(p, rest.at.get(b.parent) || p);
      const [kind, len, group] = SWING[swing.get(b)]; r = { dir: d.length() > 1e-6 ? d.normalize() : down, len, group, neck: up1 ? one(up1).neck || 0 : 0, swing: 1, bare: kind === 'wings' ? 1 : 0, whisk: kind === 'whiskers' ? 1 : 0 };
    } else if (n && !/Eye|jaw/.test(n)) {
      const to = ARMS[part] || LEGS[part], p = rest.at.get(b), end = to && at(side + to), group = n === 'head' ? 1 : /Arm|Leg|Hand|Foot|Toes|Thumb|Index|Middle|Ring|Little/.test(n) ? 2 : 0;
      let dir = end ? sub(end, p).normalize() : down;
      if (group === 2 && !end) dir = /Foot|Toes/.test(n) ? ahead.clone().addScaledVector(up, -.35).normalize() : (at(side + 'Hand') && at(side + 'LowerArm') ? sub(at(side + 'Hand'), at(side + 'LowerArm')).normalize() : down);
      r = { dir, len: LEN[n] ?? LEN[part] ?? .006, group, head: n === 'head' ? 1 : 0, neck: n === 'neck' ? 1 : 0, foot: /Foot|Toes/.test(n) ? 1 : 0, hand: /Hand|Thumb|Index|Middle|Ring|Little/.test(n) ? side : null };
    } else if (up1) { const p = one(up1); r = { ...p, eye: /Eye/.test(n || '') ? 1 : p.eye }; } else r = { dir: down, len: .018, group: 0 };
    facts.set(b, r); return r;
  };
  const list = rest.all.filter(([o]) => o.userData.part != null && o.geometry.attributes.skinIndex && o.geometry.attributes.normal);
  let n = 0, m = 0, j = 0;
  for (const [o] of list) { n += o.geometry.attributes.position.count; m += o.userData.index.length / 3; j += o.skeleton.bones.length; }
  if (!n || n > 1.5e6) return null;
  const s = { P: new Float32Array(n * 3), N: new Float32Array(n * 3), UV: new Float32Array(n * 2), J: new Uint32Array(n * 4), W: new Float32Array(n * 4), T: new Uint32Array(m * 3), part: new Uint16Array(m), mesh: new Uint16Array(m), meshAt: new Uint16Array(n), parts: [], meshes: [], scale };
  const J = s.joints = { dir: new Float32Array(j * 3), len: new Float32Array(j), group: new Uint8Array(j), head: new Uint8Array(j), neck: new Uint8Array(j), foot: new Uint8Array(j), eye: new Uint8Array(j), swing: new Uint8Array(j), bare: new Uint8Array(j), whisk: new Uint8Array(j) }, hands = { left: new Uint8Array(j), right: new Uint8Array(j) };
  const p = new THREE.Vector3(), q = new THREE.Vector3(), v = new THREE.Vector3(), w = new THREE.Vector3(), objects = [];
  let n0 = 0, m0 = 0, j0 = 0;
  for (const [o, M] of list) {
    const g = o.geometry.attributes, count = g.position.count, k = objects.length, inverse = new Float32Array(M.length * 16);
    o.skeleton.bones.forEach((b, i) => {
      const f = one(b), a = j0 + i; f.dir.toArray(J.dir, a * 3); J.len[a] = f.len; J.group[a] = f.group;
      for (const x of ['head', 'neck', 'foot', 'eye', 'swing', 'bare', 'whisk']) J[x][a] = f[x] || 0; if (f.hand) hands[f.hand][a] = 1;
      M[i].clone().invert().toArray(inverse, i * 16);
    });
    const map = o.material.map, uv = map?.channel ? g['uv' + map.channel] : g.uv;
    if (map) map.updateMatrix(); const at2 = new THREE.Vector2();
    for (let i = 0; i < count; i++) {
      p.fromBufferAttribute(g.position, i); q.fromBufferAttribute(g.normal, i); v.set(0, 0, 0); w.set(0, 0, 0);
      let tot = 0; for (let c = 0; c < 4; c++) tot += g.skinWeight.getComponent(i, c);
      for (let c = 0; c < 4; c++) {
        const x = tot > 0 ? g.skinWeight.getComponent(i, c) / tot : c ? 0 : 1, b = g.skinIndex.getComponent(i, c); if (!x) continue;
        const e = M[b].elements; s.J[(n0 + i) * 4 + c] = j0 + b; s.W[(n0 + i) * 4 + c] = x;
        v.x += x * (e[0] * p.x + e[4] * p.y + e[8] * p.z + e[12]); v.y += x * (e[1] * p.x + e[5] * p.y + e[9] * p.z + e[13]); v.z += x * (e[2] * p.x + e[6] * p.y + e[10] * p.z + e[14]);
        w.x += x * (e[0] * q.x + e[4] * q.y + e[8] * q.z); w.y += x * (e[1] * q.x + e[5] * q.y + e[9] * q.z); w.z += x * (e[2] * q.x + e[6] * q.y + e[10] * q.z);
      }
      if (!(Math.abs(v.x) + Math.abs(v.y) + Math.abs(v.z) < 1e4)) return null;
      v.multiplyScalar(scale).toArray(s.P, (n0 + i) * 3); w.normalize().toArray(s.N, (n0 + i) * 3); s.meshAt[n0 + i] = k;
      if (uv) { at2.fromBufferAttribute(uv, i); if (map) at2.applyMatrix3(map.matrix); s.UV[(n0 + i) * 2] = at2.x; s.UV[(n0 + i) * 2 + 1] = at2.y; }
    }
    let part = s.parts.findIndex((x) => x.id === o.userData.part); if (part < 0) { part = s.parts.length; s.parts.push({ id: o.userData.part, kind: kinds[o.userData.part] }); }
    const idx = o.userData.index; for (let t = 0; t < idx.length / 3; t++) { for (let c = 0; c < 3; c++) s.T[(m0 + t) * 3 + c] = n0 + idx[t * 3 + c]; s.part[m0 + t] = part; s.mesh[m0 + t] = k; }
    s.meshes.push({ inverse, firstJoint: j0, firstTriangle: m0, ...coloursOf(o, pixels, pixelsOf) }); objects.push(o);
    n0 += count; m0 += idx.length / 3; j0 += M.length;
  }
  const game = (x) => x.clone().multiplyScalar(scale).toArray(), eyes = [at('leftEye'), at('rightEye')].filter(Boolean), eye = eyes.length ? eyes.reduce((a, b) => a.clone().add(b)).multiplyScalar(1 / eyes.length) : null;
  Object.assign(s, { up: up.toArray(), ahead: ahead.toArray(), head: game(head), eye: eye && game(eye), palms: [] });
  // the tip of the snout: the foremost point of the head near its middle, at about the height of the eyes
  const h = s.head, y = eye ? s.eye[1] - .03 : h[1]; let best = 1e9; s.nose = [0, 1, 2].map((k) => h[k] + s.ahead[k] * .12 + (k === 1 ? .05 : 0));
  for (let i = 0; i < n; i++) {
    let x = 0; for (let c = 0; c < 4; c++) x += s.W[i * 4 + c] * J.head[s.J[i * 4 + c]]; if (x < .8) continue;
    const d = [0, 1, 2].map((k) => s.P[i * 3 + k] - h[k]); if (Math.abs(d[0] * left.x + d[2] * left.z) > .03) continue;
    const far = -(d[0] * s.ahead[0] + d[2] * s.ahead[2]) + .3 * Math.abs(s.P[i * 3 + 1] - y); if (far < best) { best = far; s.nose = [0, 1, 2].map((k) => s.P[i * 3 + k]); }
  }
  for (const side of ['left', 'right']) {
    const a = at(side + 'LowerArm'), b = at(side + 'Hand'); if (!a || !b) continue;
    const d = sub(b, a).normalize(), th = at(side + 'ThumbProximal') || at(side + 'ThumbMetacarpal'), t = th ? sub(th, b) : ahead.clone(); t.addScaledVector(d, -t.dot(d)); if (t.length() * scale < .001) t.copy(ahead);
    s.palms.push({ of: hands[side], way: new THREE.Vector3().crossVectors(d, t.normalize()).normalize().multiplyScalar(side === 'left' ? 1 : -1).toArray() });
  }
  return { skin: s, objects };
}

export function coloursOf(o, pixels, pixelsOf) {
  const u = o.userData, m = o.material, own = u.glowSetting, keys = own?.how === 'color' ? (own.colors || []).slice(0, 6) : [];
  const e = m.emissive, glows = Math.max(e.r, e.g, e.b) > .001, tone = (v) => { const [r, g, b] = [1, 3, 5].map((k) => parseInt(v.slice(k, k + 2), 16) / 255); return [.3 * (.299 * r + .587 * g + .114 * b), (b - g) / 2, (r - g) / 2]; };
  return { color: pixels(o), tint: srgb(u.baseColor || m.color), glow: glows && m.emissiveMap ? (m.emissiveMap === m.map ? pixels(o) : pixelsOf(m.emissiveMap)) : null, glowTint: glows ? srgb(e) : [0, 0, 0], keys: keys.map(tone), reach: own?.range ?? .35 };
}

export class FurPreview {
  constructor(changed, made = () => new Worker('/ui/fur-worker.js', { type: 'module' })) { this.changed = changed; this.made = made; this.material = null; this.id = 0; this.hairs = []; this.count = null; this.sway = new Sway(); this.unit = 1; }

  clear() { this.id++; this.name = this.colorName = this.cutKey = this.rest = this.objects = this.wait = null; this.busy = false; this.count = null; this.worker?.terminate(); this.worker = null; this.drop(); }
  drop() { for (const h of this.hairs) { h.removeFromParent(); h.geometry.dispose(); h.userData.push?.dispose(); } this.hairs = []; this.sway.fill([]); }
  put(list) { this.material ??= furMaterial(); this.drop(); for (const [over, h] of list) { const o = hairMesh(over, h, this.material); over.add(o); this.hairs.push(o); }
    this.where = patches(this.hairs, this.unit); this.sway.fill(this.where); this.last = null; }
  // One step of the moving fur, right before a picture. True: another one is wanted.
  step(ms) {
    if (!this.hairs.length || !this.hairs[0].visible) { this.last = null; return false; }
    const s = this.sway, dt = this.last == null ? 0 : (ms - this.last) * .001; this.last = ms; s.begin(dt, [s.wind * .8, 0, s.wind * .6]);
    const p = new THREE.Vector3(), lay = new THREE.Vector3(), up = new THREE.Vector3(), m = new THREE.Matrix4(); let most = 0;
    this.where.forEach((w, i) => {
      m.multiplyMatrices(w.bone.matrixWorld, w.inverse); p.copy(w.mid).applyMatrix4(m).divideScalar(this.unit); lay.copy(w.lay).transformDirection(m); up.copy(w.up).transformDirection(m);
      const o = s.patch(i, p.toArray(), lay.toArray(), up.toArray()), a = w.mesh.userData.push.image.data; for (let k = 0; k < 3; k++) { a[w.slot * 4 + k] = o[k] * this.unit; most = Math.max(most, Math.abs(o[k] - (w.was?.[k] ?? 0))); } w.was = [...o];
    });
    for (const h of this.hairs) h.userData.push.needsUpdate = true;
    this.material.userData.wet.value = s.now; this.material.userData.shade.value = s.shade ?? 1; this.most = most;
    return s.wind > 0 || most > 2e-6;
  }
  show(on) { for (const h of this.hairs) h.visible = on; }
  light(power, wire) { if (this.material) { this.material.userData.glow.value = power; this.material.wireframe = wire; } }

  // what: {fur, hidden, cut, build}. Only the newest wish counts; one is worked on at a time.
  want(stage, what) {
    if (!what.fur.amount) { this.id++; this.name = null; this.count = 0; this.wait = null; this.drop(); this.changed(); return; }
    const name = JSON.stringify([what.fur, what.hidden, what.cutName, stage.furColours, stage.shapes?.revision]);
    if (name === this.name) return;
    this.name = name; this.wait = { stage, what }; this.next();
  }
  next() {
    if (this.busy || !this.wait) return;
    const { stage, what } = this.wait; this.wait = null;
    if (this.worker && this.shapeOf !== stage.shapes?.revision) { this.worker.terminate(); this.worker = null; this.cutKey = null; }  // the skin has another form now
    this.shapeOf = stage.shapes?.revision;
    if (!this.worker) {
      const r = this.rest && skinOf(this.rest, { ...what, pixels: (o) => stage.pixels(o), pixelsOf: (t) => stage.pixelsOf(t) });
      if (!r) { this.count = -1; this.changed(); return; }
      this.unit = what.height / 1.75; this.objects = r.objects; this.first = r.skin.meshes.map((m) => m.firstTriangle); this.triangles = r.skin.T.length / 3; this.partIds = r.skin.parts.map((p) => p.id);
      this.worker = this.made(); this.worker.onmessage = ({ data }) => this.done(data); this.worker.onerror = () => { this.busy = false; this.count = -1; this.changed(); };
      this.worker.postMessage({ skin: r.skin }); this.colorName = stage.furColours;
    }
    const m = { fur: { ...what.fur, hidden: what.hidden.map((x) => this.partIds.indexOf(x)).filter((x) => x >= 0) }, id: ++this.id };
    if (this.colorName !== stage.furColours) { this.colorName = stage.furColours; m.colors = this.objects.map((o) => coloursOf(o, (x) => stage.pixels(x), (t) => stage.pixelsOf(t))); }
    if (what.cutName !== (this.cutKey || '')) {
      this.cutKey = m.cutName = what.cutName; m.cut = new Uint8Array(this.triangles);
      this.objects.forEach((o, i) => { const gone = what.cut[o.userData.part]; if (gone) for (const t of gone) if (t * 3 < o.userData.index.length) m.cut[this.first[i] + t] = 1; });
    }
    this.busy = true; this.changed(); this.worker.postMessage(m);
  }
  done(d) {
    if (!this.worker) return;
    this.busy = false;
    if (d.id === this.id) { // else fur was switched off meanwhile
      if (d.error) { console.warn('Fur preview', d.error); this.count = -1; this.drop(); }
      else { this.count = d.hairs; this.ms = d.ms; this.put(d.meshes.map((m) => [this.objects[m.mesh], m])); }
    }
    this.next(); this.changed();
  }

  // the hairs of a finished conversion, see engine/coat_grow.py preview()
  async built(url, over, alive) {
    const r = await fetch(url); if (!r.ok) return false;
    const b = await r.arrayBuffer(); if (!alive()) return false;
    const h = readBuilt(b, over.geometry.attributes); if (!h) return false;
    this.unit = 1; this.count = h.count; this.put([[over, h]]); this.changed(); return true;
  }
}

// The middle of the hair tips on each bone, and which way they lie, in the skin's own axes before any pose.
export function patches(hairs, unit) {
  const out = [];
  for (const h of hairs) {
    const g = h.geometry.attributes, B = h.skeleton.bones.length, sum = new Float64Array(B * 11), high = new Float64Array(B), P = g.position.array, N = g.normal.array, J = g.skinIndex.array, W = g.skinWeight.array, n = g.position.count / 3, by = Math.max(1, Math.floor(n / 60000));
    for (let i = 0; i < n; i += by) {
      const o = i * 9, w = i * 12; let best = 0; for (let k = 1; k < 4; k++) if (W[w + k] > W[w + best]) best = k;
      const b = J[w + best] * 11, d = [0, 1, 2].map((k) => P[o + 6 + k] - (P[o + k] + P[o + 3 + k]) / 2), hi = d[0] * N[o] + d[1] * N[o + 1] + d[2] * N[o + 2];
      for (let k = 0; k < 3; k++) { sum[b + k] += P[o + 6 + k]; sum[b + 3 + k] += d[k] - hi * N[o + k]; sum[b + 6 + k] += N[o + k]; } sum[b + 9] += Math.hypot(...d); sum[b + 10] += 1; high[b / 11] += hi;
    }
    const data = new Float32Array(B * 4), push = h.userData.push = new THREE.DataTexture(data, B, 1, THREE.RGBAFormat, THREE.FloatType); push.needsUpdate = true;
    h.onBeforeRender = () => { h.material.userData.push.value = push; h.material.uniformsNeedUpdate = true; };
    for (let b = 0; b < B; b++) {
      const s = sum.subarray(b * 11, b * 11 + 11), c = s[10]; if (!c) continue; const v = (k) => new THREE.Vector3(s[k], s[k + 1], s[k + 2]);
      const inverse = new THREE.Matrix4().multiplyMatrices(h.skeleton.boneInverses[b], h.bindMatrix);
      const size = new THREE.Vector3().setFromMatrixScale(new THREE.Matrix4().multiplyMatrices(h.skeleton.bones[b].matrixWorld, inverse)).x || 1;
      out.push({ mesh: h, slot: b, bone: h.skeleton.bones[b], inverse, mid: v(0).divideScalar(c), lay: v(3).normalize(), up: v(6).normalize(), len: s[9] / c * size / unit, high: Math.max(0, high[b] / c * size / unit) });
    }
  }
  return out;
}

export function readBuilt(b, skin) {
  const v = new DataView(b); if (b.byteLength < 40 || v.getUint32(0, true) !== 0x50464953 || v.getUint32(4, true) !== 1) return null;
  const n = v.getUint32(8, true), glows = v.getUint32(12, true), lo = [0, 1, 2].map((k) => v.getFloat32(16 + k * 4, true)), by = [0, 1, 2].map((k) => v.getFloat32(28 + k * 4, true));
  if (!n || n > 400000 || b.byteLength !== 40 + n * (28 + (glows ? 3 : 0))) return null;
  const at = new Uint32Array(b, 40, n), p = new Uint16Array(b, 40 + n * 4, n * 9), nn = new Int8Array(b, 40 + n * 22, n * 3), c = new Uint8Array(b, 40 + n * 25, n * 3), g = glows ? new Uint8Array(b, 40 + n * 28, n * 3) : null;
  const h = { count: n, pos: new Float32Array(n * 9), nor: new Float32Array(n * 9), col: new Uint8Array(n * 12), glow: new Uint8Array(n * 12), joints: new Uint16Array(n * 12), weights: new Float32Array(n * 12) };
  for (let i = 0; i < n; i++) {
    if (at[i] >= skin.position.count) return null;
    for (let q = 0; q < 3; q++) {
      const o = i * 9 + q * 3, w = i * 12 + q * 4;
      for (let k = 0; k < 3; k++) { h.pos[o + k] = lo[k] + p[o + k] * by[k]; h.nor[o + k] = nn[i * 3 + k] / 127; h.col[w + k] = c[i * 3 + k]; if (g) h.glow[w + k] = g[i * 3 + k]; }
      h.col[w + 3] = q === 2 ? 255 : 0;
      for (let k = 0; k < 4; k++) { h.joints[w + k] = skin.skinIndex.getComponent(at[i], k); h.weights[w + k] = skin.skinWeight.getComponent(at[i], k); }
    }
  }
  return h;
}
