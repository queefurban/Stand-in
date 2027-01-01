// Grows the live fur preview, beside the window so sliders never stick. The rules, measures and constants are those of
// engine/coat_grow.py and engine/fur.py; left out are the few that need the finished conversion (colours of nose, pads and claws).
// In: {skin} once per avatar, then {fur, id}. Out: per mesh the hairs' points, three each: two at the root, one tip.
const LONG = [0.0045, 0.0107], WIDE = 0.0014, SINK = 0.0002, LIFT = 41.1 * Math.PI / 180, THICK = 15.95e4, MOST = 296000, CELL = 0.012;
const st = (x) => { x = Math.min(1, Math.max(0, x)); return x * x * (3 - 2 * x); };
const clamp = (x, a, b) => Math.min(b, Math.max(a, x));
let S = null;

export function random(seed) { // mulberry32: the same hairs every time, so nothing jumps while a slider moves
  let a = seed >>> 0;
  return () => { a = (a + 0x6D2B79F5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}

// Triangles in a grid, for short looks around a hair.
class Grid {
  constructor(P, T, use) {
    this.P = P; this.T = T;
    const n = T.length / 3, lo = [1e9, 1e9, 1e9], hi = [-1e9, -1e9, -1e9];
    for (let t = 0; t < n; t++) if (use(t)) for (let c = 0; c < 3; c++) for (let k = 0; k < 3; k++) { const x = P[T[t * 3 + c] * 3 + k]; if (x < lo[k]) lo[k] = x; if (x > hi[k]) hi[k] = x; }
    this.lo = lo.map((x) => x - CELL); this.dim = [0, 1, 2].map((k) => Math.max(1, Math.ceil((hi[k] - lo[k]) / CELL) + 3));
    if (!(this.dim[0] * this.dim[1] * this.dim[2] < 6e7)) this.dim = [1, 1, 1];
    const [a, b] = this.dim, count = new Uint32Array(this.dim[0] * this.dim[1] * this.dim[2] + 1), q = new Int32Array(6);
    const each = (t, f) => {
      for (let k = 0; k < 3; k++) {
        const x = P[T[t * 3] * 3 + k], y = P[T[t * 3 + 1] * 3 + k], z = P[T[t * 3 + 2] * 3 + k];
        q[k] = clamp(Math.floor((Math.min(x, y, z) - this.lo[k]) / CELL), 0, this.dim[k] - 1); q[k + 3] = clamp(Math.floor((Math.max(x, y, z) - this.lo[k]) / CELL), 0, this.dim[k] - 1);
      }
      for (let z = q[2]; z <= q[5]; z++) for (let y = q[1]; y <= q[4]; y++) for (let x = q[0]; x <= q[3]; x++) f((z * b + y) * a + x);
    };
    for (let t = 0; t < n; t++) if (use(t)) each(t, (c) => count[c + 1]++);
    for (let c = 1; c < count.length; c++) count[c] += count[c - 1];
    this.at = count; this.list = new Uint32Array(count[count.length - 1]);
    const fill = count.slice();
    for (let t = 0; t < n; t++) if (use(t)) each(t, (c) => { this.list[fill[c]++] = t; });
  }

  // how far it is free from o along the unit direction d, at most `far`
  free(ox, oy, oz, dx, dy, dz, far) {
    const { P, T, lo, dim, at, list } = this, o = [ox, oy, oz], d = [dx, dy, dz], c = [0, 0, 0], step = [0, 0, 0], next = [0, 0, 0], by = [0, 0, 0];
    for (let k = 0; k < 3; k++) {
      const x = (o[k] - lo[k]) / CELL; c[k] = Math.floor(x);
      if (c[k] < 0 || c[k] >= dim[k]) return far;
      step[k] = d[k] > 0 ? 1 : -1; by[k] = Math.abs(d[k]) > 1e-9 ? CELL / Math.abs(d[k]) : 1e9;
      next[k] = Math.abs(d[k]) > 1e-9 ? (d[k] > 0 ? c[k] + 1 - x : x - c[k]) * by[k] : 1e9;
    }
    let best = far;
    for (;;) {
      const cell = (c[2] * dim[1] + c[1]) * dim[0] + c[0];
      for (let i = at[cell]; i < at[cell + 1]; i++) {
        const t = list[i] * 3, A = T[t] * 3, B = T[t + 1] * 3, C = T[t + 2] * 3;
        const ax = P[A], ay = P[A + 1], az = P[A + 2], ux = P[B] - ax, uy = P[B + 1] - ay, uz = P[B + 2] - az, vx = P[C] - ax, vy = P[C + 1] - ay, vz = P[C + 2] - az;
        const px = dy * vz - dz * vy, py = dz * vx - dx * vz, pz = dx * vy - dy * vx, det = ux * px + uy * py + uz * pz;
        if (Math.abs(det) < 1e-16) continue;
        const f = 1 / det, sx = ox - ax, sy = oy - ay, sz = oz - az, u = f * (sx * px + sy * py + sz * pz);
        if (u < 0 || u > 1) continue;
        const qx = sy * uz - sz * uy, qy = sz * ux - sx * uz, qz = sx * uy - sy * ux, v = f * (dx * qx + dy * qy + dz * qz);
        if (v < 0 || u + v > 1) continue;
        const r = f * (vx * qx + vy * qy + vz * qz);
        if (r > 0 && r < best) best = r;
      }
      const k = next[0] < next[1] ? (next[0] < next[2] ? 0 : 2) : (next[1] < next[2] ? 1 : 2);
      if (next[k] >= best) return best;
      next[k] += by[k]; c[k] += step[k];
      if (c[k] < 0 || c[k] >= dim[k]) return best;
    }
  }
}

// skin: P N (game size, metres), T, part (per triangle), mesh (per triangle), J W (4 per point), joints: {dir,len,group,kind,head,hand,foot,eye} flat arrays,
// parts: [{id, kind}], nose/head/eye/up/ahead/palms, meshes: [{first point, inverse matrices per joint, colour picture}]
const RUFF = 0.005;   // as in engine/coat_grow.py
export function prepare(s) {
  const n = s.P.length / 3, m = s.T.length / 3, P = s.P, N = s.N, T = s.T, J = s.joints;
  // points at the same place are one point
  const key = new Uint32Array(n), first = new Map();
  let keys = 0;
  for (let i = 0; i < n; i++) {
    const a = Math.round(P[i * 3] * 20000) + 1e5, b = Math.round(P[i * 3 + 1] * 20000) + 1e5, c = Math.round(P[i * 3 + 2] * 20000) + 1e5;
    const k2 = a + ',' + b + ',' + c, at = first.get(k2);
    if (at === undefined) { first.set(k2, keys); key[i] = keys++; } else key[i] = at;
  }
  const deg = new Uint32Array(keys + 1);
  for (let i = 0; i < T.length; i++) deg[key[T[i]] + 1] += 2;
  for (let i = 1; i <= keys; i++) deg[i] += deg[i - 1];
  const near = new Uint32Array(deg[keys]), fill = deg.slice();
  for (let t = 0; t < m; t++) for (let c = 0; c < 3; c++) { const a = key[T[t * 3 + c]]; near[fill[a]++] = key[T[t * 3 + (c + 1) % 3]]; near[fill[a]++] = key[T[t * 3 + (c + 2) % 3]]; }
  const smooth = (x, w, turns) => {
    let q = new Float32Array(keys * w); const c = new Uint32Array(keys);
    for (let i = 0; i < n; i++) { c[key[i]]++; for (let k = 0; k < w; k++) q[key[i] * w + k] += x[i * w + k]; }
    for (let i = 0; i < keys; i++) for (let k = 0; k < w; k++) q[i * w + k] /= c[i];
    for (let r = 0; r < turns; r++) {
      const s2 = new Float32Array(q.length);
      for (let i = 0; i < keys; i++) { const e = deg[i + 1], b = deg[i]; for (let k = 0; k < w; k++) { let v = 0; for (let j = b; j < e; j++) v += q[near[j] * w + k]; s2[i * w + k] = e > b ? 0.4 * q[i * w + k] + 0.6 * v / (e - b) : q[i * w + k]; } }
      q = s2;
    }
    for (let i = 0; i < n; i++) for (let k = 0; k < w; k++) x[i * w + k] = q[key[i] * w + k];
  };
  // loose pieces
  const lab = new Uint32Array(keys); for (let i = 0; i < keys; i++) lab[i] = i;
  const root = (i) => { while (lab[i] !== i) { lab[i] = lab[lab[i]]; i = lab[i]; } return i; };
  for (let t = 0; t < m; t++) { const a = root(key[T[t * 3]]), b = root(key[T[t * 3 + 1]]), c = root(key[T[t * 3 + 2]]), l = Math.min(a, b, c); lab[a] = lab[b] = lab[c] = l; }
  const share = (i, x) => { let v = 0; for (let k = 0; k < 4; k++) v += s.W[i * 4 + k] * x[s.J[i * 4 + k]]; return v; };
  // which way the fur lies, how long it is
  const lay = new Float32Array(n * 3), len = new Float32Array(n), region = new Float32Array(n * 4), { up, ahead } = s, U = [0, 1, 2].map((k) => -up[k] - 0.1 * ahead[k]);
  const headShare = new Float32Array(n), longer = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    let x = 0, y = 0, z = 0, l = 0, h = 0;
    for (let k = 0; k < 4; k++) {
      const w = s.W[i * 4 + k], j = s.J[i * 4 + k]; if (!w) continue;
      region[i * 4 + J.group[j]] += w; l += w * J.len[j];
      if (J.head[j]) h += w; else { x += w * J.dir[j * 3]; y += w * J.dir[j * 3 + 1]; z += w * J.dir[j * 3 + 2]; }
    }
    headShare[i] = h;
    if (h > 0) {
      const d = [0, 1, 2].map((k) => P[i * 3 + k] - s.nose[k]), r = Math.hypot(...d) || 1, back = st(-((P[i * 3] - s.head[0]) * ahead[0] + (P[i * 3 + 1] - s.head[1]) * ahead[1] + (P[i * 3 + 2] - s.head[2]) * ahead[2]) / 0.10);
      const v = [0, 1, 2].map((k) => d[k] / r * (1 - 0.6 * back) + (-up[k] - 0.15 * ahead[k]) * back * 0.8), q = Math.hypot(...v) || 1;
      x += h * v[0] / q; y += h * v[1] / q; z += h * v[2] / q; l += h * (0.0035 + 0.0125 * st((r - 0.02) / 0.20)); longer[i] = h * 0.0025 * st((r - 0.03) / 0.05);
    }
    lay[i * 3] = x; lay[i * 3 + 1] = y; lay[i * 3 + 2] = z; len[i] = l;
  }
  for (let r = 0; r < 3; r++) {
    smooth(lay, 3, 4);
    for (let i = 0; i < n; i++) {
      const a = i * 3, d = lay[a] * N[a] + lay[a + 1] * N[a + 1] + lay[a + 2] * N[a + 2], x = lay[a] - N[a] * d, y = lay[a + 1] - N[a + 1] * d, z = lay[a + 2] - N[a + 2] * d, q = Math.hypot(x, y, z) || 1;
      lay[a] = x / q; lay[a + 1] = y / q; lay[a + 2] = z / q;
    }
  }
  smooth(len, 1, 3);
  const area = new Float32Array(m), fn = new Float32Array(m * 3), mid = new Float32Array(m * 3);
  for (let t = 0; t < m; t++) {
    const a = T[t * 3] * 3, b = T[t * 3 + 1] * 3, c = T[t * 3 + 2] * 3, ux = P[b] - P[a], uy = P[b + 1] - P[a + 1], uz = P[b + 2] - P[a + 2], vx = P[c] - P[a], vy = P[c + 1] - P[a + 1], vz = P[c + 2] - P[a + 2];
    let x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx; const l = Math.hypot(x, y, z);
    area[t] = l / 2; if (l > 0) { x /= l; y /= l; z /= l; }
    if (x * (N[a] + N[b] + N[c]) + y * (N[a + 1] + N[b + 1] + N[c + 1]) + z * (N[a + 2] + N[b + 2] + N[c + 2]) < 0) { x = -x; y = -y; z = -z; }
    fn[t * 3] = x; fn[t * 3 + 1] = y; fn[t * 3 + 2] = z;
    for (let k = 0; k < 3; k++) mid[t * 3 + k] = (P[a + k] + P[b + k] + P[c + k]) / 3;
  }
  const box = new Map();
  for (let i = 0; i < n; i++) {
    const r = root(key[i]); let b = box.get(r); if (!b) box.set(r, b = { lo: [9, 9, 9], hi: [-9, -9, -9], area: 0, head: 0, swing: 0, whisk: 0, n: 0 });
    for (let k = 0; k < 3; k++) { const x = P[i * 3 + k]; if (x < b.lo[k]) b.lo[k] = x; if (x > b.hi[k]) b.hi[k] = x; }
    b.head += headShare[i]; b.swing += share(i, J.swing); if (share(i, J.whisk) > 0.3) b.whisk++; b.n++;
  }
  let body = null, all = 0;
  const piece = new Array(m);
  for (let t = 0; t < m; t++) { const b = piece[t] = box.get(root(key[T[t * 3]])); b.area += area[t]; all += area[t]; }
  for (const b of box.values()) { b.size = Math.max(...b.hi.map((x, k) => x - b.lo[k])); if (!body || b.area > body.area) body = b; }
  // what can never have fur, whatever is ticked. 1 = free
  const mask = new Float32Array(m).fill(1), eyes = [];
  const tri = (t, x) => (share(T[t * 3], x) + share(T[t * 3 + 1], x) + share(T[t * 3 + 2], x)) / 3;
  for (let t = 0; t < m; t++) {
    const kind = s.parts[s.part[t]].kind, a = t * 3, h = (headShare[T[a]] + headShare[T[a + 1]] + headShare[T[a + 2]]) / 3, b = piece[t];
    if (kind !== 'tufts' && (b.size < 0.045 || (b !== body && b.swing / b.n < 0.2 && b.head / b.n > 0.9 && b.size < 0.6 && b.area < 0.03 * all))) mask[t] = 0;
    const eye = kind === 'eyes' || tri(t, J.eye) > 0.3;
    if (eye) { mask[t] = 0; for (let c = 0; c < 3; c++) { const i = T[a + c] * 3; if (!s.eye || Math.hypot(P[i] - s.eye[0], P[i + 1] - s.eye[1], P[i + 2] - s.eye[2]) < 0.16) eyes.push(P[i], P[i + 1], P[i + 2]); } }
    if (h > 0.5 && Math.hypot(mid[a] - s.nose[0], mid[a + 1] - s.nose[1], mid[a + 2] - s.nose[2]) < 0.012) mask[t] = 0;
    for (const p of s.palms) if (tri(t, p.of) > 0.5 && fn[a] * p.way[0] + fn[a + 1] * p.way[1] + fn[a + 2] * p.way[2] > 0.45) mask[t] = 0;
    if (tri(t, J.foot) > 0.4 && fn[a] * up[0] + fn[a + 1] * up[1] + fn[a + 2] * up[2] < -0.45) mask[t] = 0;
    if (tri(t, J.bare) > 0.3 || (tri(t, J.whisk) > 0.3 && b.whisk / b.n > 0.5)) mask[t] = 0;   // the skin around a whisker keeps its fur
  }
  const eyeFar = new Float32Array(m).fill(1);
  if (eyes.length) {
    const cells = new Map(), c = (x) => Math.floor(x / 0.08), name = (x, y, z) => (x + 500) * 1e6 + (y + 500) * 1e3 + z + 500;
    for (let i = 0; i < eyes.length; i += 3) { const k = name(c(eyes[i]), c(eyes[i + 1]), c(eyes[i + 2])); let l = cells.get(k); if (!l) cells.set(k, l = []); l.push(i); }
    for (let t = 0; t < m; t++) if (mask[t] && headShare[T[t * 3]] > 0.3) {
      const x = mid[t * 3], y = mid[t * 3 + 1], z = mid[t * 3 + 2]; let d = 1;
      for (let i = -1; i < 2; i++) for (let j = -1; j < 2; j++) for (let k = -1; k < 2; k++) for (const e of cells.get(name(c(x) + i, c(y) + j, c(z) + k)) || []) d = Math.min(d, Math.hypot(x - eyes[e], y - eyes[e + 1], z - eyes[e + 2]));
      eyeFar[t] = d; if (d < 0.0025) mask[t] = 0;
    }
  }
  const neck = new Float32Array(n); if (J.neck) for (let i = 0; i < n; i++) neck[i] = share(i, J.neck);
  smooth(neck, 1, 2);
  return { ...s, n, m, lay, len, longer, neck, headShare, eyeFar, region, area, fn, mid, mask, open: null, openFor: '' };
}

// inside the mouth, in folds, under clothes: one straight look and four tilted ones, as in fur.py
function openings(s, gone, furry) {
  const name = [...gone].sort().join() + '|' + s.cutName;
  if (s.openFor !== name) { s.openFor = name; s.open = new Int8Array(s.m).fill(-1); s.grid = new Grid(s.P, s.T, (t) => !gone.has(s.part[t]) && !s.cut[t]); }
  for (let i = 0; i < s.m; i++) if (furry[i] && s.open[i] < 0) {
    const a = i * 3, n = [s.fn[a], s.fn[a + 1], s.fn[a + 2]], ref = [0.3, 0.5, 0.8];
    let x = [n[1] * ref[2] - n[2] * ref[1], n[2] * ref[0] - n[0] * ref[2], n[0] * ref[1] - n[1] * ref[0]]; const l = Math.hypot(...x) || 1; x = x.map((v) => v / l);
    const y = [n[1] * x[2] - n[2] * x[1], n[2] * x[0] - n[0] * x[2], n[0] * x[1] - n[1] * x[0]], o = [0, 1, 2].map((k) => s.mid[a + k] + n[k] * 0.0006);
    const d = s.grid.free(...o, ...n, 0.05);
    let hit = d < 0.05 ? 1 : 0;
    if (d >= 0.012) for (const [p, q] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) { const v = [0, 1, 2].map((k) => n[k] * 0.6 + x[k] * p + y[k] * q), r = Math.hypot(...v); if (s.grid.free(...o, v[0] / r, v[1] / r, v[2] / r, 0.03) < 0.03) hit++; }
    s.open[i] = d < 0.012 || hit >= 4 ? 0 : 1;
  }
}

// skin that a coat, skirt or hood hides from every side gets no hairs, as in coat_grow.py
function covered(s, furry, gone, dens) {
  const cloths = new Uint8Array(s.m); let h = 7;
  for (let i = 0; i < s.m; i++) { const p = s.part[i]; cloths[i] = !gone.has(p) && !s.cut[i] && !dens[p] && s.area[i] > 1e-10 ? 1 : 0; h = (h * 31 + furry[i] + 2 * cloths[i]) | 0; }
  if (s.coverFor === h) return;
  s.coverFor = h; s.cover = new Uint8Array(s.m);
  if (!cloths.includes(1)) return;
  const cloth = new Grid(s.P, s.T, (t) => cloths[t]), ring = [[0, 0], ...[0, 1, 2, 3, 4, 5].map((k) => [Math.cos(k * Math.PI / 3), Math.sin(k * Math.PI / 3)])];
  for (let i = 0; i < s.m; i++) if (furry[i] && s.open[i]) {
    const a = i * 3, nx = s.fn[a], ny = s.fn[a + 1], nz = s.fn[a + 2]; let x = ny * 0.8 - nz * 0.5, y = nz * 0.3 - nx * 0.8, z = nx * 0.5 - ny * 0.3; const l = Math.hypot(x, y, z) || 1; x /= l; y /= l; z /= l;
    const ux = ny * z - nz * y, uy = nz * x - nx * z, uz = nx * y - ny * x;
    s.cover[i] = ring.every(([p, q]) => { const vx = nx * 0.7 + x * p + ux * q, vy = ny * 0.7 + y * p + uy * q, vz = nz * 0.7 + z * p + uz * q, r = Math.hypot(vx, vy, vz); return cloth.free(s.mid[a] + nx * 0.001, s.mid[a + 1] + ny * 0.001, s.mid[a + 2] + nz * 0.001, vx / r, vy / r, vz / r, 0.30) < 0.30; }) ? 1 : 0;
  }
}

export function grow(s, f) {
  const { P, N, T, m } = s, gone = new Set(f.hidden), dens = s.parts.map((p, i) => gone.has(i) ? 0 : f.parts[p.id] || 0), furry = new Uint8Array(m);
  for (let t = 0; t < m; t++) furry[t] = s.mask[t] > 0 && dens[s.part[t]] > 0 && !s.cut[t] && s.area[t] > 1e-10 ? 1 : 0;
  openings(s, gone, furry); covered(s, furry, gone, dens);
  const opt = [f.body, f.face, f.limbs, f.tail], L = new Float32Array(s.n), G = new Float32Array(s.n), amount = Math.min(1, f.amount / 100);
  for (let i = 0; i < s.n; i++) { let g = 0; for (let k = 0; k < 4; k++) g += s.region[i * 4 + k] * opt[k]; G[i] = g; L[i] = clamp(s.len[i] * 0.5 * clamp(g, 0.25, 2), ...LONG) * f.length + (s.longer[i] + RUFF * (f.ruff ?? 1) * s.neck[i]) * clamp(g, 0, 2) * f.length; }
  const sum = new Float64Array(m); let tot = 0, all = 0;   // the face gets more hairs, most around the eyes
  for (let t = 0; t < m; t++) {
    if (furry[t] && s.open[t] && !s.cover[t] && (G[T[t * 3]] + G[T[t * 3 + 1]] + G[T[t * 3 + 2]]) / 3 >= 0.05) {
      const w = dens[s.part[t]] * s.area[t], h = (s.headShare[T[t * 3]] + s.headShare[T[t * 3 + 1]] + s.headShare[T[t * 3 + 2]]) / 3;
      tot += w; all += w * (1 + 0.5 * h + 0.9 * (1 - st((s.eyeFar[t] - 0.02) / 0.06)));
    }
    sum[t] = all;
  }
  const want = Math.min(Math.floor(MOST * amount), Math.floor(18e4 * tot)), big = want ? clamp(Math.sqrt(THICK * tot * amount / want), 1, 1.6) : 1;
  if (!want) return { hairs: 0, meshes: [] };
  const lift = clamp(LIFT * f.lift, 0.07, 1.4), cl = Math.cos(lift), sl = Math.sin(lift), rng = random(58), normal = () => Math.sqrt(-2 * Math.log(1 - rng())) * Math.cos(6.283185307 * rng());
  const hair = new Float32Array(want * 9), nor = new Float32Array(want * 3), corner = new Uint32Array(want), color = new Uint8Array(want * 6), per = new Uint32Array(s.meshes.length);
  let done = 0, t = 0;
  for (let round = 0; round < 3 && done < want; round++) {
    const tries = round ? Math.ceil((want - done) * 1.12) + 200 : want; t = 0;
    for (let q = 0; q < tries && done < want; q++) {
      const at = (q + rng()) / tries * all; while (t < m - 1 && sum[t] <= at) t++;
      const u = Math.sqrt(rng()), v = rng(), b0 = 1 - u, b1 = u * (1 - v), b2 = u * v, A = T[t * 3], B = T[t * 3 + 1], C = T[t * 3 + 2];
      const mix = (X, k) => X[A * 3 + k] * b0 + X[B * 3 + k] * b1 + X[C * 3 + k] * b2;
      let nx = mix(N, 0), ny = mix(N, 1), nz = mix(N, 2), l = Math.hypot(nx, ny, nz) || 1; nx /= l; ny /= l; nz /= l;
      const fx = s.fn[t * 3], fy = s.fn[t * 3 + 1], fz = s.fn[t * 3 + 2];
      if (nx * fx + ny * fy + nz * fz < 0.3) { nx = fx; ny = fy; nz = fz; }
      const mess = 0.10 * f.messy; let dx = mix(s.lay, 0) + normal() * mess, dy = mix(s.lay, 1) + normal() * mess, dz = mix(s.lay, 2) + normal() * mess;
      l = dx * nx + dy * ny + dz * nz; dx -= nx * l; dy -= ny * l; dz -= nz * l; l = Math.hypot(dx, dy, dz) || 1; dx /= l; dy /= l; dz /= l;
      let ln = (L[A] * b0 + L[B] * b1 + L[C] * b2) * big * (0.85 + 0.27 * rng()) * (0.65 + 0.35 * st((s.eyeFar[t] - 0.0025) / 0.015));
      const px = mix(P, 0), py = mix(P, 1), pz = mix(P, 2), hx = dx * cl + nx * sl, hy = dy * cl + ny * sl, hz = dz * cl + nz * sl;
      const wd = Math.min(WIDE * big * f.width, 0.16 * ln) / 2, free = s.grid.free(px + nx * 0.0004, py + ny * 0.0004, pz + nz * 0.0004, hx, hy, hz, ln * 1.05);
      if (free < ln * 1.05) ln = 0.85 * free;
      if (ln <= 0.0025) continue;
      const sx = (ny * dz - nz * dy) * wd, sy = (nz * dx - nx * dz) * wd, sz = (nx * dy - ny * dx) * wd, rx = px - nx * SINK, ry = py - ny * SINK, rz = pz - nz * SINK, o = done * 9;
      hair[o] = rx - sx; hair[o + 1] = ry - sy; hair[o + 2] = rz - sz; hair[o + 3] = rx + sx; hair[o + 4] = ry + sy; hair[o + 5] = rz + sz; hair[o + 6] = rx + hx * ln; hair[o + 7] = ry + hy * ln; hair[o + 8] = rz + hz * ln;
      nor[done * 3] = nx; nor[done * 3 + 1] = ny; nor[done * 3 + 2] = nz; corner[done] = b0 >= b1 && b0 >= b2 ? A : b1 >= b2 ? B : C;
      const M = s.meshes[s.mesh[t]], k = done * 6;
      const uu = s.UV[A * 2] * b0 + s.UV[B * 2] * b1 + s.UV[C * 2] * b2, vv = s.UV[A * 2 + 1] * b0 + s.UV[B * 2 + 1] * b1 + s.UV[C * 2 + 1] * b2;
      for (const [pic, tint, to] of [[M.color, M.tint, k], [M.glow, M.glowTint, k + 3]]) {
        let r = 255, g = 255, b = 255;
        if (pic) { const x = Math.min(pic.w - 1, Math.floor((uu - Math.floor(uu)) * pic.w)), y = Math.min(pic.h - 1, Math.floor((vv - Math.floor(vv)) * pic.h)), i = (y * pic.w + x) * 4; r = pic.d[i]; g = pic.d[i + 1]; b = pic.d[i + 2]; }
        color[to] = r * tint[0]; color[to + 1] = g * tint[1]; color[to + 2] = b * tint[2];
      }
      if (M.keys?.length) { // only the picked colours glow, by the same sum as engine/atlas.py
        const r = color[k + 3] / 255, g = color[k + 4] / 255, b = color[k + 5] / 255, tone = [0.3 * (0.299 * r + 0.587 * g + 0.114 * b), (b - g) / 2, (r - g) / 2], e = Math.max(0.02, 0.4 * M.reach); let w = 0;
        for (const c of M.keys) w = Math.max(w, st((e - Math.hypot(tone[0] - c[0], tone[1] - c[1], tone[2] - c[2])) / (e * 0.35)));
        for (let i = 3; i < 6; i++) color[k + i] *= w;
      }
      per[s.mesh[t]]++; done++;
    }
  }
  // back into each mesh's own space, with the bones of the nearest corner
  const start = [], order = new Uint32Array(done), at = []; let sumUp = 0;
  for (const c of per) { start.push(sumUp); at.push(sumUp); sumUp += c; }
  const meshOf = (i) => s.meshAt[corner[i]];
  for (let i = 0; i < done; i++) order[at[meshOf(i)]++] = i;
  const out = [];
  s.meshes.forEach((M, k) => {
    const c = per[k]; if (!c) return;
    const pos = new Float32Array(c * 9), nn = new Float32Array(c * 9), col = new Uint8Array(c * 12), glow = new Uint8Array(c * 12), ji = new Uint16Array(c * 12), wi = new Float32Array(c * 12);
    for (let i = 0; i < c; i++) {
      const h = order[start[k] + i], v = corner[h]; let j = 0; for (let q = 1; q < 4; q++) if (s.W[v * 4 + q] > s.W[v * 4 + j]) j = q;
      const e = M.inverse, a = (s.J[v * 4 + j] - M.firstJoint) * 16, x = nor[h * 3], y = nor[h * 3 + 1], z = nor[h * 3 + 2]; let ax = e[a] * x + e[a + 4] * y + e[a + 8] * z, ay = e[a + 1] * x + e[a + 5] * y + e[a + 9] * z, az = e[a + 2] * x + e[a + 6] * y + e[a + 10] * z; const l = Math.hypot(ax, ay, az) || 1; ax /= l; ay /= l; az /= l;
      for (let q = 0; q < 3; q++) {
        const o = i * 9 + q * 3, r = h * 9 + q * 3, X = hair[r] / s.scale, Y = hair[r + 1] / s.scale, Z = hair[r + 2] / s.scale;
        pos[o] = e[a] * X + e[a + 4] * Y + e[a + 8] * Z + e[a + 12]; pos[o + 1] = e[a + 1] * X + e[a + 5] * Y + e[a + 9] * Z + e[a + 13]; pos[o + 2] = e[a + 2] * X + e[a + 6] * Y + e[a + 10] * Z + e[a + 14];
        nn[o] = ax; nn[o + 1] = ay; nn[o + 2] = az;
        const w = i * 12 + q * 4; for (let g = 0; g < 4; g++) { ji[w + g] = s.J[v * 4 + g] - M.firstJoint; wi[w + g] = s.W[v * 4 + g]; }
        for (let g = 0; g < 3; g++) { col[w + g] = color[h * 6 + g]; glow[w + g] = color[h * 6 + 3 + g]; } col[w + 3] = q === 2 ? 255 : 0;
      }
    }
    out.push({ mesh: k, hairs: c, pos, nor: nn, col, glow, joints: ji, weights: wi });
  });
  return { hairs: done, want, area: tot, big, meshes: out };
}

if (typeof self !== 'undefined' && typeof self.postMessage === 'function' && typeof window === 'undefined') self.onmessage = ({ data: d }) => {
  try {
    if (d.skin) { S = prepare(d.skin); S.cut = new Uint8Array(S.m); S.cutName = ''; }
    if (d.colors) d.colors.forEach((c, i) => Object.assign(S.meshes[i], c));
    if (!d.fur) return;
    if (d.cut) { S.cut = d.cut; S.cutName = d.cutName; }
    const t = performance.now(), r = grow(S, d.fur);
    self.postMessage({ id: d.id, ms: performance.now() - t, ...r }, r.meshes.flatMap((m) => [m.pos.buffer, m.nor.buffer, m.col.buffer, m.glow.buffer, m.joints.buffer, m.weights.buffer]));
  } catch (e) { self.postMessage({ id: d.id, error: String(e?.message || e) }); }
};
