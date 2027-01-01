// Body sliders in the 3D view: the same sums the converter does, skin point = saved point + how far the slider is moved.
import * as THREE from 'three';

export function readDelta(b) {
  const n = new DataView(b).getUint32(0, true), head = JSON.parse(new TextDecoder().decode(new Uint8Array(b, 4, n)));
  let o = 4 + n;
  const take = (T, k) => { const a = new T(b, o, k); o += k * 4; return a; };
  return head.map((h) => ({ part: h.part, saved: h.saved, at: take(Uint32Array, h.points), go: take(Float32Array, h.points * 3), turn: h.normals ? take(Float32Array, h.points * 3) : null }));
}

export class ShapePreview {
  constructor() { this.clear(); }
  clear() { this.base = new Map(); this.deltas = new Map(); this.values = {}; this.revision = 0; this.meshes = []; }
  load(meshes) { this.clear(); this.meshes = meshes; }
  has(name) { return this.deltas.has(name); }
  learn(name, buffer) { this.deltas.set(name, readDelta(buffer)); }
  // Several parts can share one list of points; it is moved once.
  plain(g, name) {
    let a = g.attributes[name];
    if (!a) return null;
    if (a.isInterleavedBufferAttribute || !(a.array instanceof Float32Array)) {
      const f = new Float32Array(a.count * 3);
      for (let i = 0; i < a.count; i++) { f[i * 3] = a.getX(i); f[i * 3 + 1] = a.getY(i); f[i * 3 + 2] = a.getZ(i); }
      g.setAttribute(name, a = new THREE.BufferAttribute(f, 3));
    }
    return a;
  }
  // values: {slider: 0..1}. A slider that isn't named stays as the avatar is saved. True = something moved.
  apply(values) {
    const todo = new Map(), want = JSON.stringify(Object.entries(values).sort());
    if (want === this.want) return false;
    for (const name of new Set([...Object.keys(values), ...Object.keys(this.values)])) for (const d of this.deltas.get(name) || []) for (const o of this.meshes) {
      if (o.userData.part !== d.part) continue;
      const pos = this.plain(o.geometry, 'position'), nor = this.plain(o.geometry, 'normal');
      for (const [a, way] of [[pos, d.go], [nor, d.turn]]) {
        if (!a) continue;
        if (!this.base.has(a)) this.base.set(a, a.array.slice());
        if (!todo.has(a)) todo.set(a, { nor: a === nor, list: new Map() });
        const by = name in values ? values[name] - d.saved : 0;
        if (way && by) todo.get(a).list.set(name, [d.at, way, by]);
      }
    }
    for (const [a, { nor, list }] of todo) {
      const out = a.array; out.set(this.base.get(a));
      for (const [at, way, by] of list.values()) for (let i = 0; i < at.length; i++) { const k = at[i] * 3, j = i * 3; out[k] += by * way[j]; out[k + 1] += by * way[j + 1]; out[k + 2] += by * way[j + 2]; }
      if (nor) for (const [at] of list.values()) for (let i = 0; i < at.length; i++) { const k = at[i] * 3, l = Math.hypot(out[k], out[k + 1], out[k + 2]) || 1; out[k] /= l; out[k + 1] /= l; out[k + 2] /= l; }
      a.needsUpdate = true;
    }
    this.values = { ...values }; this.want = want; this.revision++;
    return todo.size > 0;
  }
}
