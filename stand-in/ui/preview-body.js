// Shoulders, hands, thumbs and wings of the original in the 3D view, and a short swing test for softness and weight.
// The same sums as engine/pose.py and engine/springs.py, on the pose the avatar has in its file.
import * as T from 'three';

const V = (x = 0, y = 0, z = 0) => new T.Vector3(x, y, z), RAD = Math.PI / 180, Y = V(0, 1, 0), Z = V(0, 0, 1);
const clamp = (x, a, b) => Math.min(b, Math.max(a, x)), num = (x, d) => (Number.isFinite(x) ? x : d);
// where the game's own joints are, [across, up, front] in metres: hips, spine, chest, neck, head, thigh, calf, upper arm, hand
const gl = (r) => r.map(([x, y, z]) => V(x, z, -y));
const GAME = {
  jason: gl([[0, .0121, .0561], [0, .0286, .1795], [0, .0688, .3223], [0, .0371, .5257], [0, -.0149, .6487], [.0929, -.0083, -.0377], [.1276, .0065, -.4824], [.1861, .0379, .4514], [.563, -.1388, .1056]]),
  lucia: gl([[0, 0, -.0317], [0, -.0054, .094], [0, .0308, .2275], [0, .0276, .4191], [0, -.0156, .5551], [.0916, -.004, -.0932], [.1212, .0094, -.5097], [.1572, .0151, .376], [.5161, -.1613, .0457]]),
};
const mirror = (v, s) => V(v.x * s, v.y, v.z);
const FAN = [[47, 15], [25, 60]];
const kindOf = (c, over) => over?.[c.id]?.as || ['tail', 'ears', 'hair', 'whiskers', 'wings'][c.kind];
const swings = (c, over, opts) => c.how !== 'none' && !(c.how === 'auto' && opts.auto_swing === false) || !!over?.[c.id]?.as && over[c.id].as !== 'still';

export class BodyPreview {
  constructor(g, nodes, root) {
    const ex = g?.parser?.json?.asset?.extras || {};
    this.nodes = nodes; this.root = root; this.moved = new Map(); this.rest = new Map(); this.sides = [];
    root.updateMatrixWorld(true);
    const at = (i) => nodes.get(String(i)), human = ex.standinHumanoid || {}, H = Object.fromEntries(Object.entries(human).map(([k, i]) => [k, at(i)]).filter(([, b]) => b));
    this.H = H; this.mapped = new Set(Object.values(H));
    root.traverse((b) => { if (!b.isMesh) this.rest.set(b, { w: b.getWorldPosition(V()), pq: b.parent ? b.parent.getWorldQuaternion(new T.Quaternion()) : new T.Quaternion(), ps: b.parent ? b.parent.getWorldScale(V()).x || 1 : 1, p: b.position.clone(), q: b.quaternion.clone(), s: b.scale.clone() }); });
    const legs = ['left', 'right'].map((s) => (ex.standinPreviewLegs?.[s] || []).map(at));
    this.fits = {};
    for (const [who, G] of Object.entries(GAME)) {
      const A = [], B = [], add = (b, v) => { if (b) { A.push(this.rest.get(b).w); B.push(v); } };
      ['hips', 'spine', 'chest', 'neck', 'head'].forEach((k, i) => add(H[k], G[i]));
      legs.forEach((l, i) => { add(l[0], mirror(G[5], i ? -1 : 1)); add(l[1], mirror(G[6], i ? -1 : 1)); });
      if (A.length < 4) continue;
      const mid = (l) => l.reduce((a, v) => a.add(v), V()).divideScalar(l.length), ma = mid(A), mb = mid(B);
      let n = 0, d = 0; A.forEach((a, i) => { const x = a.clone().sub(ma); n += x.dot(B[i].clone().sub(mb)); d += x.lengthSq(); });
      if (d > 0 && n > 0) this.fits[who] = { k: n / d, to: (v) => v.clone().sub(ma).multiplyScalar(n / d).add(mb) };
    }
    // Wings and clothes often bring a copy of the arm's joints. The converter hangs what is on them on the real arm.
    const tall = H.head ? Math.max(.3, this.rest.get(H.head).w.y - Math.min(...[...this.rest.values()].map((r) => r.w.y))) : 1.5;
    this.twins = new Set();
    const twins = (b) => { const out = []; for (const [x, r] of this.rest) if (b && x.isBone && !this.mapped.has(x) && x.children.length && !above(x, b) && r.w.distanceTo(this.rest.get(b).w) < .01 * tall) { out.push(x); this.twins.add(x); } return out; };
    for (const [side, s] of [['left', 1], ['right', -1]]) {
      const arm = H[side + 'UpperArm'], hand = H[side + 'Hand']; twins(H[side + 'Shoulder']); twins(H[side + 'LowerArm']);
      if (arm && hand) { const hands = [hand, ...twins(hand)]; this.sides.push({ side, s, arm, hand, hands, arms: [arm, ...twins(arm)], fans: hands.map((h) => this.fans(h, s)) }); }
    }
  }
  // wing fingers that grow from a hand, the front one first
  fans(hand, s) {
    const out = [], far = (b) => { let best = 0, end = b; for (const c of b.children) if (!c.isMesh) { const l = this.rest.get(c).w.distanceTo(this.rest.get(b).w), [m, e] = far(c); if (l + m > best) { best = l + m; end = e; } } return [best, end]; };
    hand.traverse((b) => {
      if (b === hand || b.isMesh || this.mapped.has(b) || (b.parent !== hand && !this.mapped.has(b.parent))) return;
      const [, end] = far(b), line = this.rest.get(end).w.clone().sub(this.rest.get(b).w);
      out.push({ b, line });
    });
    return out.sort((a, b) => Math.atan2(-a.line.z, a.line.x * s) - Math.atan2(-b.line.z, b.line.x * s));
  }
  keep(b, what) { const m = this.moved.get(b) || {}; m[what] = true; this.moved.set(b, m); return this.rest.get(b); }
  turn(b, R) { const r = this.keep(b, 'q'); b.quaternion.copy(r.pq).invert().multiply(R).multiply(r.pq).multiply(r.q).normalize(); }
  shift(b, d) { const r = this.keep(b, 'p'); b.position.copy(r.p).add(d.clone().applyQuaternion(r.pq.clone().invert()).divideScalar(r.ps)); }
  size(b, k) { const r = this.keep(b, 's'); b.scale.copy(r.s).multiplyScalar(k); }
  restore() {
    for (const [b, m] of this.moved) { const r = this.rest.get(b); if (m.p) b.position.copy(r.p); if (m.q) b.quaternion.copy(r.q); if (m.s) b.scale.copy(r.s); }
    this.moved.clear();
  }
  // What can be shown: {shoulders, palm, thumb, wings}
  apply({ target = 'jason', chains = [], overrides = {}, opts = {} } = {}) {
    this.restore();
    const G = GAME[target] || GAME.jason, fit = this.fits[target] || this.fits.jason, can = { shoulders: false, palm: false, thumb: false, wings: false };
    const more = num(+opts.wing_spread, 0), up = num(+opts.wing_back, 0), big = num(+opts.wing_size, 1) || 1, wrist = new Set();
    for (const x of this.sides) {
      const w = (b) => this.rest.get(b).w, { s } = x;
      // from the arm as it is in the file to the game's hanging arm
      const hang = new T.Quaternion().setFromUnitVectors(w(x.hand).clone().sub(w(x.arm)).normalize(), mirror(G[8], s).sub(mirror(G[7], s)).normalize()), back = hang.clone().invert();
      if (fit) {
        can.shoulders = true;
        const d = mirror(G[7], s).sub(fit.to(w(x.arm))), k = typeof opts.shoulders === 'number' ? opts.shoulders / 100 : Math.max(0, 1 - .06 / Math.max(d.length(), 1e-6));
        if (k > .02) { d.multiplyScalar(k / fit.k); for (const b of tops1(x.arms)) this.shift(b, d); }
      }
      const out = V(.97 * s, .03, -.25).normalize().applyQuaternion(back);  // out of the back of the hand
      if (opts.hand_fit !== false) { can.palm = true; if (typeof opts.palm === 'number' && opts.palm) for (const b of tops1(x.hands)) this.shift(b, out.clone().multiplyScalar(opts.palm / 100 / (fit?.k || 1))); }
      const th = ['ThumbMetacarpal', 'ThumbProximal', 'ThumbDistal'].map((k) => this.H[x.side + k]).filter(Boolean), deg = num(+opts.thumb, 0);
      if (th.length > 1) {
        can.thumb = true;
        const ax = w(th.at(-1)).clone().sub(w(th[0])).normalize().cross(out.clone().negate());
        if (deg && ax.length() > .1) { ax.normalize(); for (const b of th) this.turn(b, new T.Quaternion().setFromAxisAngle(ax, deg / th.length * RAD)); }
      }
      for (const all of x.fans) {
        const fans = all.filter((f) => f.line.length() * (fit?.k || 1) > .35);
        if (fans.length < 2) continue;
        can.wings = true;
        const way = (t, a, b) => { const [o, c] = FAN[0].map((p, i) => clamp(p + (FAN[1][i] - p) * t + [a, b][i], 0, 88) * RAD); return V(s * Math.sin(o) * Math.cos(c), -Math.cos(o) * Math.cos(c), -Math.sin(c)); };
        fans.forEach((f, i) => {
          wrist.add(f.b); const t = i / (fans.length - 1);
          if (more || up) this.turn(f.b, back.clone().multiply(new T.Quaternion().setFromUnitVectors(way(t, 0, 0), way(t, more, up))).multiply(hang));
          if (big !== 1) this.size(f.b, big);
        });
      }
    }
    const tops = new Set(), inside = (b, set) => { for (let a = b; a; a = a.parent) if (set.has(a)) return true; return false; };
    for (const c of chains) {
      let b = this.nodes.get(String(c.id));
      if (!b || kindOf(c, overrides) !== 'wings' || !swings(c, overrides, opts) || inside(b, wrist) || this.twins.has(b) || !this.rest.has(b)) continue;
      while (b.parent && this.rest.has(b.parent) && b.parent.isBone && !this.mapped.has(b.parent) && Math.abs(this.rest.get(b.parent).w.x) > .01) b = b.parent;
      tops.add(b);
    }
    for (const b of tops) {
      if (b.parent && inside(b.parent, tops)) continue;
      can.wings = true;
      const kid = b.children.find((c) => !c.isMesh), x = this.rest.get(b).w.x + (kid ? this.rest.get(kid).w.x : this.rest.get(b).w.x), s = x >= 0 ? 1 : -1;
      if (more || up) this.turn(b, new T.Quaternion().setFromAxisAngle(Z, s * up * RAD).multiply(new T.Quaternion().setFromAxisAngle(Y, -s * more * RAD)));
      if (big !== 1) this.size(b, big);
    }
    return can;
  }
}

// Softness and weight only show when something moves. The avatar is pushed from side to side (softness) or leans over
// (weight) for a few seconds and its parts swing by the numbers the converter writes. Not the game's own movement.
const TAIL = { g: .45, lim: 62, drag: .7 }, BACK = { g: [.35, .3, .3], lim: [45, 38, 34], drag: .45 }, WRIST = { g: [1.3, 1, .9], lim: [115, 42, 34], drag: .3, pull: [.1, .08, .07], own: [30, 28, 28], air: .28 };
const GROUP = { tail: 'tail', ears: 'ears', hair: 'hair', whiskers: 'hair', wings: 'wings' }, SHOW = 4.5;
export class SwingPreview {
  constructor(body, root) { this.body = body; this.root = root; this.list = []; this.left = 0; this.on = false; }
  // what: 'tail' | 'ears' | 'hair' | 'wings' or a set of chain ids; lean: weight instead of softness. Gives the number of joints.
  start(what, { chains = [], overrides = {}, opts = {} }, lean = false) {
    this.strip();
    const same = this.key === String(what instanceof Set ? [...what] : what) + lean && this.left > 0;
    this.key = String(what instanceof Set ? [...what] : what) + lean; this.lean = lean;
    const old = new Map(same ? this.list.map((j) => [j.b, j]) : []), used = new Set(), list = [];
    for (const c of opts.springs === false ? [] : chains) {
      const kind = kindOf(c, overrides), g = GROUP[kind];
      if (!g || !swings(c, overrides, opts) || (what instanceof Set ? !what.has(String(c.id)) : g !== what)) continue;
      const soft = (num(+opts[g + '_soft'], 1) || 1) * (overrides[c.id]?.soft || 1), feel = c.feel || [];
      const bones = (c.joint_nodes || []).map((i) => this.body.nodes.get(String(i)));
      const hand = this.body.sides.some((x) => { for (let b = bones[0]; b; b = b.parent) if (x.hands.includes(b)) return true; return false; }) && kind === 'wings';
      bones.forEach((b, i) => {
        if (!b || used.has(b) || this.body.mapped.has(b) || this.body.twins.has(b) || !this.body.rest.has(b) || list.length >= 200) return;
        const end = bones[i + 1] || this.body.nodes.get(String(c.joint_tails?.[i])) || b.children.find((x) => !x.isMesh);
        if (!end || end.parent !== b && !under(end, b)) return;
        const e = Math.min(i, 2); let [st, air, gp, lim] = feel[i] || [1, .4, 0, 0];
        if (hand) [st, air, gp, lim] = [WRIST.pull[e], WRIST.air, 0, WRIST.own[e] * RAD];
        st /= soft; air = Math.min(air * soft ** -.3, 1); lim = lim > 0 ? Math.min(lim * soft ** .5, 2.8) : 0;
        if (g === 'hair') lim = Math.min(lim || 9, [18, 28, 40][e] * RAD * soft ** .5);
        const heavy = kind === 'tail' ? num(+opts.tail_weight, 1) : kind === 'wings' ? num(+opts.wing_weight, 1) : 0;
        let w = 0;
        if (heavy > 0) {
          const K = kind === 'tail' ? TAIL : hand ? WRIST : BACK, a = (x) => (Array.isArray(x) ? x[e] : x);
          w = a(K.g) * st * heavy; air = K.drag; lim = Math.max(a(K.lim) * RAD, lim);
        }
        const o = old.get(b), len = end.getWorldPosition(V()).distanceTo(b.getWorldPosition(V()));
        if (len < 1e-4) return;
        used.add(b); list.push({ b, end, st, air, gp, lim, w, len, now: o?.now || null, was: o?.was || null, q: new T.Quaternion() });
      });
    }
    this.list = list; this.left = list.length ? SHOW : 0;
    if (!same) { this.t = 0; this.last = null; this.rest = 0; }
    return list.length;
  }
  stop() { this.strip(); this.left = 0; this.list = []; this.key = null; }
  strip() {
    if (!this.on) return;
    for (const j of this.list) j.b.quaternion.copy(j.q);
    if (this.pose) { this.root.position.copy(this.pose.p); this.root.quaternion.copy(this.pose.q); this.pose = null; }
    this.on = false;
  }
  // How far the avatar is pushed or leaned at a moment, 0..1 fading out at the end.
  swayAt(t) { return Math.sin(t * 2 * Math.PI * .8) * clamp(t * 3, 0, 1); }
  tick(ms) {
    if (!this.left) return false;
    const dt = this.last == null ? 1 / 60 : clamp((ms - this.last) / 1000, 0, .1); this.last = ms;
    this.strip(); this.left -= dt;
    if (this.left <= 0) { this.stop(); this.root.updateMatrixWorld(true); return true; }
    for (const j of this.list) j.q.copy(j.b.quaternion);
    this.on = true; this.rest += dt;
    const fade = clamp(this.left / 1.2, 0, 1), h = 1 / 60;
    let n = Math.floor(this.rest / h); this.rest -= n * h; n = Math.min(n, 6);
    for (let k = 0; k < Math.max(1, n); k++) { if (n) this.t += h; this.pass(fade, n > 0, h); }
    return true;
  }
  pass(fade, move, h) {
    for (const j of this.list) j.b.quaternion.copy(j.q);
    if (this.pose) { this.root.position.copy(this.pose.p); this.root.quaternion.copy(this.pose.q); } else this.pose = { p: this.root.position.clone(), q: this.root.quaternion.clone() };
    const a = this.swayAt(this.t) * fade;
    if (this.lean) {  // over the hips, to the front and back
      const hip = this.body.H.hips?.getWorldPosition(V()) || V(0, .9, 0), R = new T.Quaternion().setFromAxisAngle(V(1, 0, 0), (this.front ?? 1) * Math.sin(this.t * 2 * Math.PI * .28) * clamp(this.t * 2, 0, 1) * fade * 32 * RAD);
      this.root.position.sub(hip).applyQuaternion(R).add(hip); this.root.quaternion.premultiply(R);
    } else this.root.position.x += a * .09;
    this.root.updateMatrixWorld(true);
    const P = new T.Quaternion(), D = new T.Quaternion();
    for (const j of this.list) {
      const { b } = j; b.parent.updateWorldMatrix(false, false); b.updateMatrixWorld(true); b.parent.getWorldQuaternion(P);
      const at = b.getWorldPosition(V()), tip = j.end.getWorldPosition(V()), dir = tip.clone().sub(at).normalize();
      if (!j.now) { j.now = tip.clone(); j.was = tip.clone(); }
      if (move) {
        const next = j.now.clone().addScaledVector(j.now.clone().sub(j.was), 1 - j.air).addScaledVector(dir, j.st * h);
        next.y -= (j.gp + j.w) * h;
        if (j.w) next.addScaledVector(Y.clone().applyQuaternion(this.root.quaternion.clone().multiply(this.pose.q.clone().invert())), j.w * h);  // at rest it stays as it is
        j.was.copy(j.now); j.now.copy(next);
      }
      const go = j.now.clone().sub(at).normalize(), off = dir.angleTo(go);
      if (j.lim && off > j.lim) { const ax = dir.clone().cross(go); if (ax.lengthSq() > 1e-12) go.copy(dir).applyAxisAngle(ax.normalize(), j.lim); }
      j.now.copy(at).addScaledVector(go, j.len);
      D.setFromUnitVectors(dir, go);
      b.quaternion.premultiply(P.clone().invert().multiply(D).multiply(P)).normalize();
      b.updateMatrixWorld(true);
    }
  }
}
const above = (b, a) => { for (let n = a.parent; n; n = n.parent) if (n === b) return true; return false; };
const tops1 = (l) => l.filter((b) => !l.some((a) => a !== b && above(a, b)));  // without those that hang on another one of the list
function under(b, a) { for (let n = b.parent; n; n = n.parent) if (n === a) return true; return false; }
