// The live view of shoulders, hands, thumbs, wings and swing, on a small made-up skeleton. Uses the bundled Three, nothing else.
const { test, before } = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), path = require('node:path');
const ui = path.join(__dirname, '..', 'ui'), read = (f) => fs.readFileSync(path.join(ui, f), 'utf8'), uri = (s) => 'data:text/javascript;base64,' + Buffer.from(s).toString('base64');
let T, M;
before(async () => { const tu = uri(read('vendor/three.module.min.js')); T = await import(tu); M = await import(uri(read('preview-body.js').replace("from 'three'", 'from ' + JSON.stringify(tu)))); });
function rig(wings) {
  const root = new T.Group(), nodes = new Map(), by = {}; let id = 0;
  const add = (name, parent, x, y, z) => { const b = new T.Bone(); b.name = name; (by[parent] || root).add(b); (by[parent] || root).updateWorldMatrix(true, false); b.position.copy((by[parent] || root).worldToLocal(new T.Vector3(x, y, z))); by[name] = b; nodes.set(String(id), b); b.nr = id++; return b; };
  const human = {}, H = (role, ...a) => { human[role] = add(role, ...a).nr; };
  H('hips', null, 0, .95, 0); H('spine', 'hips', 0, 1.1, 0); H('chest', 'spine', 0, 1.25, 0); H('neck', 'chest', 0, 1.45, 0); H('head', 'neck', 0, 1.58, 0);
  const legs = {};
  for (const [s, k] of [['left', 1], ['right', -1]]) {
    legs[s] = [add(s + 'Leg', 'hips', .1 * k, .9, 0).nr, add(s + 'Knee', s + 'Leg', .12 * k, .45, 0).nr]; add(s + 'Foot', s + 'Knee', .12 * k, .05, 0);
    H(s + 'UpperArm', 'chest', .2 * k, 1.4, 0); H(s + 'LowerArm', s + 'UpperArm', .45 * k, 1.4, 0); H(s + 'Hand', s + 'LowerArm', .7 * k, 1.4, 0);
    H(s + 'ThumbMetacarpal', s + 'Hand', .73 * k, 1.39, .03); H(s + 'ThumbProximal', s + 'ThumbMetacarpal', .76 * k, 1.38, .05); H(s + 'ThumbDistal', s + 'ThumbProximal', .78 * k, 1.37, .07);
    let hand = s + 'Hand';
    if (wings === 'copy') { add(s + 'WArm', 'chest', .2 * k, 1.4, 0); add(s + 'WElbow', s + 'WArm', .45 * k, 1.4, 0); hand = add(s + 'WHand', s + 'WElbow', .7 * k, 1.4, 0).name; }
    if (wings === 'copy' || wings === 'wrist') for (const [n, x, z] of [['A', .5, .2], ['B', .4, -.5]]) { add(s + n + '1', hand, .75 * k, 1.4, 0); add(s + n + '2', s + n + '1', (.75 + x) * k, 1.4, z); }
    if (wings === 'back') { add(s + 'Back1', 'chest', .08 * k, 1.35, -.1); add(s + 'Back2', s + 'Back1', .7 * k, 1.5, -.3); }
  }
  add('tail1', 'hips', 0, .9, -.1); add('tail2', 'tail1', 0, .8, -.3); add('tail3', 'tail2', 0, .7, -.5); add('tail4', 'tail3', 0, .6, -.7);
  const body = new M.BodyPreview({ parser: { json: { asset: { extras: { standinHumanoid: human, standinPreviewLegs: legs } } } } }, nodes, root);
  const chains = [{ id: String(by.tail1.nr), kind: 0, how: 'auto', joint_nodes: [by.tail1.nr, by.tail2.nr, by.tail3.nr], joint_tails: [by.tail2.nr, by.tail3.nr, by.tail4.nr], feel: [[.5, .3, 0, 0], [.5, .3, 0, 0], [.5, .3, 0, 0]] }];
  if (wings === 'back') for (const s of ['left', 'right']) chains.push({ id: String(by[s + 'Back1'].nr), kind: 4, how: 'auto', joint_nodes: [by[s + 'Back1'].nr], joint_tails: [by[s + 'Back2'].nr], feel: [[1, .3, 0, 0]] });
  const at = (n) => { root.updateMatrixWorld(true); return by[n].getWorldPosition(new T.Vector3()); };
  return { root, body, by, at, chains, all: () => Object.keys(by).map((n) => at(n)), show: (opts) => body.apply({ target: 'jason', chains, opts }) };
}
const far = (a, b) => Math.max(...a.map((v, i) => v.distanceTo(b[i])));
for (const kind of ['wrist', 'copy', 'back']) test(`wings (${kind}): size, opening and turning move them, and nothing stays behind`, () => {
  const r = rig(kind), tip = kind === 'back' ? 'leftBack2' : 'leftB2', foot = kind === 'back' ? 'leftBack1' : 'leftB1', plain = { shoulders: 0 };
  assert.equal(r.show(plain).wings, true); const rest = r.all(), len = r.at(tip).distanceTo(r.at(foot));
  r.show({ ...plain, wing_size: .6 }); assert.ok(Math.abs(r.at(tip).distanceTo(r.at(foot)) / len - .6) < 1e-3);
  for (const o of [{ wing_spread: 20 }, { wing_back: 20 }]) {
    r.show({ ...plain, ...o }); const a = r.at(tip).sub(r.at(foot)), m = r.at(tip.replace('left', 'right')).sub(r.at(foot.replace('left', 'right')));
    assert.ok(far(rest, r.all()) > .1); assert.ok(Math.hypot(a.x + m.x, a.y - m.y, a.z - m.z) < 1e-3, 'both sides the same');
    assert.ok(Math.abs(a.length() - len) < 1e-3, 'turned, not stretched');
    assert.ok(r.at('leftHand').distanceTo(rest[Object.keys(r.by).indexOf('leftHand')]) < 1e-6, 'the hand stays');
  }
  r.show(plain); assert.ok(far(rest, r.all()) < 1e-6);
});
test('a wing on a copy of the arm shows the same as one on the hand itself', () => {
  const a = rig('wrist'), b = rig('copy'), o = { shoulders: 100, palm: 3, wing_spread: 15, wing_back: -10, wing_size: 1.2 }; a.show(o); b.show(o);
  for (const n of ['leftA2', 'leftB2', 'rightB2', 'leftHand']) assert.ok(a.at(n).distanceTo(b.at(n)) < 1e-3, n);
});
test('shoulders at 100 % sit on the game\'s joint; thumb turns only the thumb', () => {
  const r = rig('none'); assert.equal(r.show({ shoulders: 100 }).wings, false);
  assert.ok(r.body.fits.jason.to(r.at('leftUpperArm')).distanceTo(new T.Vector3(.1861, .4514, -.0379)) < 1e-3);
  r.show({ shoulders: 0 }); const a = r.all(), names = Object.keys(r.by); r.show({ shoulders: 0, thumb: 30 }); const moved = r.all().map((v, i) => [names[i], v.distanceTo(a[i])]).filter(([, d]) => d > 1e-6).map(([n]) => n);
  assert.ok(moved.length && moved.every((n) => n.includes('Thumb')), moved.join());
});
test('the swing test moves the tail, more when softer, and puts everything back', () => {
  const run = (soft) => { const r = rig('none'); r.show({ shoulders: 0 }); const rest = r.all(), s = new M.SwingPreview(r.body, r.root); let most = 0;
    assert.equal(s.start('tail', { chains: r.chains, opts: { tail_soft: soft, tail_weight: 0 } }), 3);
    const line = () => { const a = r.at('tail1'), b = r.at('tail4'); return b.sub(a); }, was = line();
    for (let i = 0; i < 600 && s.left; i++) { s.tick(i * 16.7); most = Math.max(most, line().distanceTo(was)); }
    assert.equal(s.left, 0, 'ends by itself'); assert.ok(far(rest, r.all()) < 1e-6); return most; };
  const stiff = run(.5), soft = run(2); assert.ok(stiff > .001 && soft > stiff, `${stiff} ${soft}`);
});
