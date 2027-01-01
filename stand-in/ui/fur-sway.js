// How fur moves: the same springs and the same limits as the drawing module's core/coat_tips.hpp, for the 3D view. No three.js here, so it can be tested alone.
// There every patch of hair tips has a bone; here every bone of the avatar has one patch, mixed by the skin's own weights.
export const FLAT = [0, .4, .72, 1];
const HZ = 3, DAMP = .34, AIR = .85, SWING = .45, GUST = .45, clamp = (x, a, b) => Math.min(b, Math.max(a, x));

export class Sway {
  constructor() { this.wind = 0; this.wet = 0; this.sway = 1; this.soft = 1; this.clock = 0; this.now = 0; this.patches = []; }
  // patches: {len, high} in metres of the game: how long the hairs are and how far their tips are off the skin
  fill(patches) { this.patches = patches.map((p) => ({ ...p, at: null, lean: [0, 0, 0], rate: [0, 0, 0], lift: 0, liftRate: 0, out: [0, 0, 0], ...room(p) })); this.now = FLAT[Math.round(this.wet)] || 0; }
  get on() { return this.patches.length > 0 && (this.wind > 0 || this.wet > 0 || this.sway > 0); }
  // air: where the wind goes, as in the game at most 1.5 long
  begin(dt, air) {
    this.dt = clamp(dt, 0, .1); this.clock += this.dt; this.air = air; this.power = Math.hypot(...air);
    const goal = this.wet > 0 ? FLAT[clamp(Math.round(this.wet), 0, 3)] : 0, step = this.dt * (goal > this.now ? .9 : .35);
    this.now = goal > this.now ? Math.min(goal, this.now + step) : Math.max(goal, this.now - step);
  }
  // p: where the patch is, lay and out: its two directions now, all in the world and in metres of the game
  patch(i, p, lay, up) {
    const t = this.patches[i], { dt, air, power } = this, v = [0, 0, 0];
    if (dt > 0) {
      if (t.at) { let gone = 0; for (let k = 0; k < 3; k++) { const d = p[k] - t.at[k]; gone += d * d; v[k] = d / dt; } if (gone > .25) v.fill(0); }
      const n0 = Math.max(power, 1e-4), blow = Math.min(1, power * 1.2), run = (p[0] * air[0] + p[1] * air[1] + p[2] * air[2]) / n0 * 6 - p[1] * 4 + i * .35;
      const flap = .62 * Math.sin(this.clock * 15.1 - run * 1.6) + .38 * Math.sin(this.clock * 24.3 - run * 2.7), swell = Math.sin(this.clock * 3.7 - run) * .6 + Math.sin(this.clock * 2.3 - run * .7 + 1) * .4, wave = 1 + GUST * flap + .25 * swell;
      const goal = [0, 1, 2].map((k) => air[k] * AIR * wave - v[k] * SWING), n = Math.hypot(...goal); if (n > 1) for (let k = 0; k < 3; k++) goal[k] /= n;
      let along = 0, vlay = 0, upwind = 0; for (let k = 0; k < 3; k++) { along += goal[k] * lay[k]; vlay += v[k] * lay[k]; upwind += air[k] * lay[k]; }
      for (let k = 0; k < 3; k++) goal[k] -= along * lay[k];
      const lift = clamp(blow * (-.42 - .3 * swell - .55 * flap) + .35 * upwind - .22 * vlay, -1, 1), om = 2 * Math.PI * HZ / this.soft, parts = Math.max(1, Math.ceil(dt / .006)), s = dt / parts;
      for (let q = 0; q < parts; q++) {
        for (let k = 0; k < 3; k++) { t.rate[k] += s * (om * om * (goal[k] - t.lean[k]) - 2 * DAMP * om * t.rate[k]); t.lean[k] += s * t.rate[k]; }
        t.liftRate += s * (om * om * (lift - t.lift) - 2 * DAMP * om * t.liftRate); t.lift += s * t.liftRate;
      }
      if (Math.abs(t.lift) > 1) { t.lift = Math.sign(t.lift); t.liftRate *= .5; }
      const m = Math.hypot(...t.lean); if (m > 1) for (let k = 0; k < 3; k++) { t.lean[k] /= m; t.rate[k] *= .5; }
      t.at = [...p];
    }
    const dry = (1 - .65 * this.now), side = t.lean[0] * lay[0] + t.lean[1] * lay[1] + t.lean[2] * lay[2], w = this.now, s = this.sway;
    for (let k = 0; k < 3; k++) t.out[k] = dry * ((t.lean[k] - side * lay[k]) * t.side * s + lay[k] * t.lift * (t.lift > 0 ? t.fwd * Math.min(1, s) : t.back * s)) + w * (lay[k] * t.flat - up[k] * t.down);
    return t.out;
  }
}
// About what the converter measures on the finished coat (engine/coat/tips.py).
export function room({ len, high }) {
  const now = Math.asin(clamp(high / Math.max(len, 1e-5), 0, 1)), wet = clamp(.6 * now, 9 * Math.PI / 180, 19 * Math.PI / 180), less = Math.min(now, wet);
  return { fwd: Math.min(.45 * high, .0145), back: Math.min(.45 * len, .0145), side: clamp(.22 * len, .0015, .0045), flat: len * (Math.cos(less) - Math.cos(now)), down: len * (Math.sin(now) - Math.sin(less)) };
}
