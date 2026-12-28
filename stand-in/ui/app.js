import { Stage } from '/ui/stage.js';

const $ = (s) => document.querySelector(s);
const params = new URLSearchParams(location.search);
if (params.get('t')) { sessionStorage.token = params.get('t'); history.replaceState(null, '', '/'); }
const T = sessionStorage.token || '';
const NAME = { jason: 'Jason', lucia: 'Lucia' };
const num = (n) => n.toLocaleString('en-US');

let S = { avatars: [], job: {}, game: {} }; // everything the program knows
let A = null; // the avatar that is open
let show = 'source';
let picked = null;
let pieces = {}; // part -> [{ seed, triangles }] of the open avatar

// ---------------------------------------------------------------- talking to the local program
async function call(path, body, raw) {
  const r = await fetch(path, body === undefined ? { headers: { 'X-Token': T } } : { method: 'POST', headers: { 'X-Token': T }, body: raw ? body : JSON.stringify(body) }).catch(() => null);
  if (!r) throw new Error('Stand-In has stopped. Close this window and start it again.');
  const d = await r.json().catch(() => ({ error: 'Stand-In gave an answer that makes no sense.' }));
  if (!r.ok) throw new Error(d.error || 'That didn\'t work.');
  return d;
}
const file = (p) => `/files/${A.id}/${p}?t=${encodeURIComponent(T)}&v=${Date.now()}`;
const make = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids.filter((k) => k != null)); return e; };
let toastTimer;
function toast(text, bad = false) {
  const t = $('#toast');
  t.textContent = text;
  t.className = bad ? 'on bad' : 'on';
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.className = t.className.replace('on', ''); }, bad ? 9000 : 4500);
}
const guard = (f) => async (...a) => { try { await f(...a); } catch (e) { toast(e.message, true); busy(null); } };
function busy(text) { $('#busy').hidden = !text; $('#busy span').textContent = text || ''; }
function ask(title, text, yes) {
  const d = $('#ask');
  d.querySelector('h2').textContent = title;
  d.querySelector('p').textContent = text;
  d.querySelector('.main').textContent = yes;
  d.returnValue = 'no';
  d.showModal();
  return new Promise((ok) => d.addEventListener('close', () => ok(d.returnValue === 'yes'), { once: true }));
}

let stage;
try {
  if (sessionStorage.no3d) throw new Error('3D is switched off for this window'); // for tests while a game needs the graphics card
  stage = new Stage($('#view'), guard(onPick));
} catch {
  toast('This window can\'t draw 3D here. Converting and installing still work.', true);
  stage = { show: async () => true, clear() {}, set() {}, apply() {}, light() {}, mark() {}, picture: async () => {}, glow() {}, snapshot: async () => null, hidden: new Set(), cut: {} };
}

// ---------------------------------------------------------------- the library
function drawLibrary() {
  $('#library').replaceChildren(...S.avatars.map((a) => {
    const where = ['jason', 'lucia'].filter((t) => S.game.targets?.[t]?.avatar === a.id).map((t) => NAME[t]);
    const pic = a.thumb ? make('img', { src: `/files/${a.id}/thumb.png?t=${encodeURIComponent(T)}`, alt: '' }) : make('span', { className: 'blank' });
    const b = make('button', { title: a.name }, pic, make('span', {}, make('strong', { textContent: a.name }),
      make('small', { textContent: where.length ? `In the game as ${where.join(' and ')}` : a.built.length ? 'Converted' : 'Not converted yet' })));
    if (A && A.id === a.id) b.setAttribute('aria-current', 'true');
    b.onclick = guard(() => open(a.id));
    return make('li', {}, b);
  }));
}

// what a character is in the game: an avatar's file, or nobody's
const called = (f) => (f === 'none.glb' ? 'the original' : f.replace(/\.(glb|vrm)$/i, ''));
function drawGame() {
  const g = S.game, box = $('#game');
  if (!g.found) { box.replaceChildren(make('span', { textContent: 'No game with the avatar mod found. Install the mod first, or set the folder in Settings.' })); return; }
  box.replaceChildren(...['jason', 'lucia'].filter((t) => g.targets?.[t]).map((t) => {
    const s = g.targets[t], a = S.avatars.find((x) => x.id === s.avatar);
    const e = make('span', { className: t }, make('b', { textContent: NAME[t] }), ` is ${a ? a.name : called(s.file)}`);
    if (s.ours) {
      const back = called(s.back_to);
      const u = make('button', { textContent: 'Undo', title: `Back to ${back}` });
      u.onclick = guard(async () => {
        if (!await ask(`Put back ${back}?`, `${NAME[t]} goes back to how it was before this install. ${a ? a.name + ' stays in your library.' : ''}`, 'Put it back')) return;
        const r = await call('/api/undo', { target: t });
        take(r);
        toast(`${NAME[t]} is ${called(r.result.file)} again.` + (r.result.kept.length ? ` Kept because they were edited: ${r.result.kept.join(', ')}` : ''));
      });
      e.append(u);
    }
    return e;
  }));
}

function take(s) { S = s; drawLibrary(); drawGame(); drawMode(); if (A) drawFooter(); }
const refresh = async () => take(await call('/api/state'));

const add = guard(async (f) => {
  if (!f) return;
  if (!/\.vrm$/i.test(f.name)) throw new Error('That isn\'t a VRM file. Export your avatar as VRM first.');
  busy(`Reading ${f.name}`);
  const a = await call(`/api/import?name=${encodeURIComponent(f.name)}`, f, true);
  await refresh();
  await open(a.id);
});

// ---------------------------------------------------------------- one avatar
async function open(id) {
  waiting.clear();
  maps = [];
  pickGlow(false);
  busy('Opening');
  unpick();
  A = await call(`/api/avatar/${id}`);
  pieces = {};
  $('#empty').hidden = true;
  $('#panel').hidden = $('#tools').hidden = false;
  $('main').classList.remove('bare');
  show = 'source';
  drawPanel();
  drawLibrary();
  for (const [part, seeds] of Object.entries(A.settings.cut)) {
    for (const s of seeds) (pieces[part] ||= []).push({ seed: s, triangles: (await call(`/api/avatar/${id}/piece`, { part, triangle: s })).triangles });
  }
  await load();
}

async function load(keepView = false) {
  if (!A) return;
  try { await loadModel(keepView); } catch (e) {
    console.error(e);
    stage.clear();
    toast('This model can\'t be shown here, but it can still be converted.', true);
    busy(null);
  }
}

async function loadModel(keepView) {
  const id = A.id, t = A.settings.target, b = A.builds[t];
  if (show === 'build' && !b) show = 'source';
  busy('Loading the model');
  tools();
  stage.hidden = new Set(A.settings.hidden);
  stage.cut = cuts();
  if (show === 'source') {
    if (!await stage.show(file('preview.glb'), { kind: 'source', keepView })) return;
    for (const [m, slots] of Object.entries(A.textures)) for (const [slot, f] of Object.entries(slots)) await stage.picture(+m, slot, file(`textures/${f}`));
    for (const [m, g] of Object.entries(A.settings.glows)) stage.glow(+m, g);
    const entry = S.avatars.find((x) => x.id === id);
    if (entry && !entry.thumb) {
      const pic = await stage.snapshot();
      if (pic && A.id === id) { await call(`/api/avatar/${id}/thumb`, pic, true); entry.thumb = true; drawLibrary(); }
    }
  } else {
    const sheets = {};
    if (b.pictures.includes('sheet_n.png')) sheets.normal = file(`build/${t}/sheet_n.png`);
    if (b.pictures.includes('sheet_e.png')) sheets.glow = file(`build/${t}/sheet_e.png`);
    if (!await stage.show(file(`build/${t}/model.glb`), { kind: 'build', sheets, keepView })) return;
  }
  busy(null);
}

const cuts = () => Object.fromEntries(Object.entries(pieces).filter(([, l]) => l.length).map(([p, l]) => [p, new Set(l.flatMap((x) => x.triangles))]));

let saving = Promise.resolve();
function save(change) {
  // one after another, so a slow answer never overwrites a newer one
  saving = saving.then(async () => { const a = await call(`/api/avatar/${A.id}/settings`, change); if (A.id === a.id) { A = a; drawFooter(); } }).catch((e) => toast(e.message, true));
  return saving;
}
let slow;
const saveSoon = (change) => { clearTimeout(slow); slow = setTimeout(() => save(change()), 350); };

// The front page has what most people need. Everything else waits behind "Advanced settings".
function drawMode() {
  const adv = !!S.advanced;
  document.body.classList.toggle('advanced', adv);
  $('#advanced').hidden = !adv;
  $('#more').setAttribute('aria-expanded', adv);
  $('#more span').textContent = adv ? 'Hide advanced settings' : 'Advanced settings';
}
async function setAdvanced(v) {
  S.advanced = v;
  drawMode();
  if (A) { drawParts(); drawFooter(); }
  await call('/api/config', { advanced: v });
}
const list = (l) => (l.length > 1 ? `${l.slice(0, -1).join(', ')} and ${l.at(-1)}` : l[0] || '');

const LEGS = { standard: 'Standard bones', 'separate leg bones': 'Separate leg bones, handled' };
function drawPanel() {
  const i = A.info, f = i.found, s = A.settings;
  $('#name').value = A.name;
  const by = [i.license.author && `By ${i.license.author}`, `VRM ${i.version}`, `${num(i.tris)} triangles`].filter(Boolean).join(', ');
  $('#by').textContent = by + (i.license.modify === 'prohibited' ? '. Its license doesn\'t allow changes, so convert it only if it\'s yours or you have permission.' : i.license.redistribute ? '' : '. Not for passing on to others.');
  const swing = Object.entries(f.swing).map(([k, n]) => `${k} (${n})`).join(', ');
  const rows = { Legs: LEGS[f.legs] || f.legs, Swinging: swing || 'Nothing in the file. Made up from the bone names if possible.', Eyes: f.eyes === 2 ? 'Move' : 'No eye bones', Blinking: f.blink ? 'Yes' : 'No blink shape',
    Mouth: { bone: 'Opens with the jaw bone', shape: 'Opens with the "aa" shape', none: 'Stays closed' }[f.jaw], Glow: f.glow ? 'Emission maps in the file' : 'No emission map in use. Add one under Glow.', Normals: f.normals ? 'Normal maps in the file' : 'None in the file. Add your own below.' };
  $('#found').replaceChildren(...Object.entries(rows).flatMap(([k, v]) => [make('dt', { textContent: k }), make('dd', { textContent: v })]));
  const k = kinds(), o = s.options, moves = [o.springs && k.has('tail') && 'tail', o.springs && k.has('ears') && 'ears', o.springs && k.has('hair') && 'hair or cloth', o.springs && (f.wings || k.has('wings')) && 'wings',
    o.face && f.face?.length > 3 && 'face', o.eyes && f.eyes === 2 && 'eyes', o.jaw && f.jaw !== 'none' && 'mouth'].filter(Boolean);
  const not = [f.eyes !== 2 && 'moving eyes', !f.blink && 'blinking', f.jaw === 'none' && 'a moving mouth'].filter(Boolean);
  $('#moves').textContent = (moves.length ? `Will move: ${list(moves)}. ` : '') + (not.length ? `The file has nothing for ${list(not)}.` : '');
  $('#notes').replaceChildren(...i.notes.map((n) => make('p', { textContent: n })));
  drawParts();
  drawMats();
  drawOpts();
  const own = A.swing_from;
  $('#swing').hidden = !A.settings.options.springs;
  $('#swingText').textContent = own ? `${A.swing_chains} swinging chains come from the second VRM.` : 'If this file swings less than another copy of the same avatar, take the settings from that copy.';
  $('#swingDrop').hidden = !own;
  drawFooter();
}

function drawParts() {
  const s = A.settings;
  $('#parts').replaceChildren(...A.info.parts.map((p) => {
    const off = s.hidden.includes(p.id), li = make('li', { className: off ? 'off' : '' });
    const c = make('input', { type: 'checkbox', checked: !off });
    c.onchange = () => {
      s.hidden = c.checked ? s.hidden.filter((x) => x !== p.id) : [...s.hidden, p.id];
      if (s.hidden.length === A.info.parts.length) { s.hidden = s.hidden.filter((x) => x !== p.id); toast('At least one part has to stay.', true); }
      stage.hidden = new Set(s.hidden);
      stage.apply();
      drawParts();
      save({ hidden: s.hidden });
    };
    const title = p.material_name && p.material_name !== p.name ? `${p.name}, ${p.material_name}` : p.name;
    li.append(make('label', { title }, c, make('span', { className: 't', textContent: title }), make('span', { className: 'n', textContent: num(p.tris) })));
    if (A.info.clear?.[p.id]) li.append(make('p', { className: 'small', textContent: off || s.cut[p.id] ? 'Clear layer over the eyes. Left out, because the game would draw it solid.' : 'Clear layer over the eyes. The game draws it solid, so it hides them.' }));
    if (!off && S.advanced) {
      const v = s.detail[p.id] ?? 1, word = (x) => (Math.abs(x - 1) < 0.05 ? 'normal' : `${x < 1 ? x.toFixed(2) : x.toFixed(1)}×`);
      const out = make('span', { textContent: word(v) });
      const r = make('input', { type: 'range', min: -2, max: 2, step: 0.25, value: Math.log2(v) });
      r.setAttribute('aria-label', `Detail of ${title}`);
      r.oninput = () => { const x = 2 ** +r.value; out.textContent = word(x); s.detail[p.id] = x; saveSoon(() => ({ detail: s.detail })); };
      li.append(make('div', { className: 'd' }, 'Detail', r, out));
    }
    const n = (pieces[p.id] || []).length || (s.cut[p.id] || []).length;
    if (n && !off) {
      const b = make('button', { className: 'plain', textContent: 'Show again' });
      b.onclick = () => { delete pieces[p.id]; saveCut(); };
      li.append(make('div', { className: 'cut' }, `${n} ${n === 1 ? 'piece' : 'pieces'} hidden`, b));
    }
    li.onpointerenter = () => stage.light(p.id);
    li.onpointerleave = () => stage.light(null);
    return li;
  }));
}
function saveCut() {
  A.settings.cut = Object.fromEntries(Object.entries(pieces).filter(([, l]) => l.length).map(([p, l]) => [p, l.map((x) => x.seed)]));
  stage.cut = cuts();
  stage.apply();
  drawParts();
  save({ cut: A.settings.cut });
}

// ---------------------------------------------------------------- what glows
let glowPicking = false;
const matName = (i) => A.info.materials.find((m) => m.index === +i)?.name || 'Material';
const inInfo = (i) => A.info.materials.find((m) => m.index === +i) || {};
const glowsBySelf = (i) => !!(A.textures[i]?.glow || inInfo(i).glow), inFile = (i) => glowsBySelf(i) || !!inInfo(i).glow_map;
function setGlow(i, g, later) {
  if (g) A.settings.glows[i] = g; else delete A.settings.glows[i];
  if (show === 'source') stage.glow(+i, g || null);
  const send = () => ({ glows: A.settings.glows });
  if (later) saveSoon(send); else { clearTimeout(slow); save(send()); }
}
function setNight(on) { const b = document.querySelector('[data-tool="night"]'); if (on && b.getAttribute('aria-pressed') !== 'true') b.click(); }
function pickGlow(on) {
  glowPicking = on;
  $('#glowPick').setAttribute('aria-pressed', on);
  $('#glowPick').textContent = on ? 'Now click a marking on the avatar' : 'Click what should glow';
  $('#stage').classList.toggle('picking', on);
}
function drawGlow() {
  drawMaps();
  const g = A.settings.glows, ids = A.info.materials.map((m) => m.index).filter((i) => g[i] || inFile(i) || waiting.has(i));
  $('#glowText').textContent = ids.some((i) => inFile(i) && !glowsBySelf(i) && !g[i]) ? 'This VRM has an emission map that is switched off. To use it, choose "Emission map in the file".' : ids.some((i) => !waiting.has(i)) ? 'Night shows it best.' : 'This VRM has no emission map in it, exports often lose it. Add the map here, or click a marking on the avatar and everything in that colour glows.';
  $('#glows').replaceChildren(...ids.map((i) => {
    const s = g[i] || { how: glowsBySelf(i) ? 'file' : 'off', power: 1 }, words = [inFile(i) && ['file', A.textures[i]?.glow ? 'Your emission map' : inInfo(i).glow_map ? 'Emission map in the file' : 'As in the file'], s.colors && ['color', 'Only these colours'], ['off', inFile(i) || s.how !== 'off' ? 'No glow' : 'No map yet'], ['all', 'All of it']].filter(Boolean);
    const how = make('select', {}, ...words.map(([v, t]) => make('option', { value: v, textContent: t, selected: s.how === v })));
    how.setAttribute('aria-label', `How ${matName(i)} glows`);
    how.onchange = () => { if (how.value === 'all' && !(s.how === 'all')) s.power = Math.min(s.power, 0.4); setGlow(i, how.value === 'off' && !glowsBySelf(i) ? null : { ...s, how: how.value }); if (how.value !== 'off') setNight(true); drawGlow(); };
    const slider = (k, name, lo) => {
      const r = make('input', { type: 'range', min: lo, max: 1, step: 0.05, value: s[k] }), out = make('output', { textContent: pct(s[k]) });
      r.setAttribute('aria-label', `${name} of ${matName(i)}`);
      r.oninput = () => { s[k] = +r.value; out.textContent = pct(s[k]); setGlow(i, { ...s }, true); };
      return make('label', {}, make('span', { textContent: name }), r, out);
    };
    const dots = s.how === 'color' ? make('div', { className: 'dots' }, ...s.colors.map((c) => {
      const b = make('button', { title: 'Take this colour off again' });
      b.setAttribute('aria-label', `Take the colour ${c} off again`);
      b.style.background = c;
      b.onclick = () => { const left = s.colors.filter((x) => x !== c); setGlow(i, left.length ? { ...s, colors: left } : null); drawGlow(); };
      return b;
    })) : null;
    const own = !!A.textures[i]?.glow, pic = make('button', { className: 'plain', textContent: own ? 'Take my emission map off' : inInfo(i).glow_map ? 'Use another emission map' : 'Add emission map', title: 'Black, with only the glowing places painted in. In Unity it is the Emission Map, often called …_Emission.png.' });
    pic.onclick = guard(async () => { if (own) await dropPicture(i, 'glow'); else { slotFor = [i, 'glow']; $('#pickTex').click(); } });
    return make('li', {}, make('div', { className: 'm' }, make('span', { textContent: matName(i), title: matName(i) }), dots, how), pic, s.how === 'off' ? null : slider('power', 'Brightness', 0.05), s.how === 'color' ? slider('range', 'Similar colours', 0.05) : null);
  }));
  const rest = A.info.materials.filter((m) => !ids.includes(m.index));
  $('#glowAdd').hidden = !rest.length;
  $('#glowAdd').replaceChildren(make('option', { value: '', textContent: 'Or choose a material and its map' }), ...rest.map((m) => make('option', { value: m.index, textContent: m.name })));
}
// Emission maps from the PC: the material is guessed from the file's name, the person confirms.
let maps = [];
const waiting = new Set();  // chosen from the list, no emission map yet: nothing glows until there is one
const plain = (n) => n.toLowerCase().replace(/\.(png|jpe?g)$/, '').replace(/emission|emissive|emiss|emit|glow|material|texture|map|matt?(?![a-z])|vrc/g, '').replace(/[^\p{L}\p{N}]/gu, '');
function alike(a, b) { let best = 0; for (let i = 0; i < a.length; i++) for (let j = i + best + 1; j <= a.length && b.includes(a.slice(i, j)); j++) best = j - i; return best; }
function matFor(name) {
  const l = A.info.materials, f = plain(name), s = l.map((m) => { const n = plain(m.name), k = alike(f, n), raw = alike(name.toLowerCase(), m.name.toLowerCase()) / 1000; return k >= Math.min(3, n.length || 9) ? k / Math.max(f.length, n.length) + raw : 0; }), top = Math.max(...s);
  return l.length === 1 ? l[0].index : top > 0.3 && s.filter((x) => x === top).length === 1 ? l[s.indexOf(top)].index : '';
}
function drawMaps() {
  $('#glowFiles').replaceChildren(...maps.map((e) => {
    const to = make('select', {}, make('option', { value: '', textContent: 'For which material?' }), ...A.info.materials.map((m) => make('option', { value: m.index, textContent: m.name, selected: m.index === e.mat })));
    to.setAttribute('aria-label', `Material for ${e.file.name}`);
    const use = make('button', { textContent: 'Use', disabled: e.mat === '' }), no = make('button', { textContent: 'Cancel' });
    to.onchange = () => { e.mat = to.value === '' ? '' : +to.value; use.disabled = e.mat === ''; };
    use.onclick = guard(async () => { await usePicture(e.file, e.mat, 'glow'); maps = maps.filter((x) => x !== e); drawMaps(); });
    no.onclick = () => { maps = maps.filter((x) => x !== e); drawMaps(); };
    return make('li', {}, make('div', { className: 'm' }, make('span', { textContent: e.file.name, title: e.file.name })), make('div', { className: 'row' }, to, use, no));
  }));
}
$('#glowMap').onclick = () => $('#pickMap').click();
$('#pickMap').onchange = (e) => { maps.push(...[...e.target.files].map((file) => ({ file, mat: matFor(file.name) }))); e.target.value = ''; drawMaps(); };
$('#glowAdd').onchange = (e) => { if (!e.target.value) return; const i = +e.target.value; waiting.add(i); drawGlow(); slotFor = [i, 'glow']; $('#pickTex').click(); };
$('#glowPick').onclick = guard(async () => {
  if (!glowPicking && show !== 'source') { show = 'source'; unpick(); await load(true); }
  pickGlow(!glowPicking);
});
function glowAt(p) {
  if (!p) return;
  pickGlow(false);
  if (!p.color) { toast(`${matName(p.mat)} has no picture, so it can only glow as a whole.`); return; }
  const s = A.settings.glows[p.mat];
  setGlow(p.mat, { how: 'color', power: s?.how === 'color' ? s.power : 1, range: s?.range ?? 0.35, colors: [...(s?.how === 'color' ? s.colors : []).filter((c) => c !== p.color), p.color].slice(-6) });
  setNight(true);
  drawGlow();
}

const SHINE = [['matte', 'Matte'], ['normal', 'Normal shine'], ['satin', 'Satin'], ['shiny', 'Shiny'], ['wet', 'Wet']];
const SLOTS = { color: 'Colour', normal: 'Normal', glow: 'Glow' };
let slotFor = null;
async function dropPicture(m, slot) {
  A = await call(`/api/avatar/${A.id}/texture?material=${m}&slot=${slot}`, '', true);
  if (slot === 'glow' && A.settings.glows[m]?.how === 'file') setGlow(m, null);
  drawMats();
  drawGlow();
  drawFooter();
  await load(true);
}
function drawMats() {
  $('#mats').replaceChildren(...A.info.materials.map((m) => {
    const own = A.textures[m.index] || {};
    const shine = make('select', { title: 'How shiny this material is in the game' }, ...SHINE.map(([v, t]) => make('option', { value: v, textContent: t, selected: (A.settings.shine[m.index] || 'normal') === v })));
    shine.setAttribute('aria-label', `Shine of ${m.name}`);
    shine.onchange = () => { A.settings.shine[m.index] = shine.value; save({ shine: A.settings.shine }); };
    return make('li', {}, make('div', { className: 'm' }, make('span', { textContent: m.name, title: m.name }), shine), make('div', { className: 's' }, ...Object.entries(SLOTS).map(([k, label]) => {
      const b = make('button', { textContent: own[k] ? `${label}: yours` : m[k] ? `${label}: in file` : label, className: own[k] ? 'own' : m[k] ? 'file' : '' });
      b.title = own[k] ? 'Click to take your picture off again' : 'Click to choose a picture';
      b.onclick = guard(async () => {
        if (own[k]) return dropPicture(m.index, k);
        slotFor = [m.index, k];
        $('#pickTex').click();
      });
      return b;
    })));
  }));
}

// ---------------------------------------------------------------- the settings
// [option, name, what it does, extra]. A slider's ends come from the program; `show` writes its value.
const pct = (v) => `${Math.round(v * 100)}%`, deg = (v) => (v ? `${v > 0 ? '+' : ''}${v}°` : 'as is'), cm = (v) => (v ? `${v > 0 ? '+' : ''}${v} cm` : 'as is');
const times = (v) => (Math.abs(v - 1) < 0.02 ? 'normal' : `${v < 1 ? v.toFixed(2) : v.toFixed(1)}×`);
const on = (k, name, more) => ({ k, name, more });
const pickOne = (k, name, words, more) => ({ k, name, words, more });
const slide = (k, name, step, show, more, x = {}) => ({ k, name, step, show, more, ...x });
const soft = (k, name, more) => ({ k, name, step: 0.25, show: times, more, log: true }); // evenly to both sides of normal
const swings = () => A.settings.options.springs;
const kinds = () => new Set(A.info.chains.map((c) => A.settings.chains[c.id]?.as || KIND[c.kind]).filter(Boolean));
const KIND = { 0: 'tail', 1: 'ears', 2: 'hair', 3: 'whiskers', 4: 'wings' };
const GROUPS = [
  { name: 'Detail', rows: () => [
    pickOne('detail_level', 'Model', [['full', 'Full'], ['balanced', 'Balanced'], ['light', 'Light']], 'Full keeps up to 65,000 triangles per outfit part. Light runs best and works with older avatar mods.'),
    pickOne('sheet', 'Texture', [['4K', '4096 pixels'], ['8K', '8192 pixels']], 'The larger size needs four times the memory on the graphics card.'),
    on('packed', 'Pack the textures', 'Smaller files that load faster.'), on('hide_covered', 'Take out skin under clothes', 'Leaves more triangles for what you can see.')] },
  { name: 'Body and hands', rows: () => [
    on('arms', 'Arms as long as the game\'s', 'So hands meet wheels, guns and door handles.'),
    pickOne('legs', 'Knees and feet', [['auto', 'Fit to the game if needed'], ['on', 'Always fit'], ['off', 'Keep as they are']]),
    slide('shoulders', 'Shoulders', 5, (v) => `${v}%`, 'How far they move to the game\'s. Raise it if arms tear away from the body.', { auto: 50 }),
    on('hand_fit', 'Move the hands to where the game holds things'),
    A.settings.options.hand_fit && slide('palm', 'Palm room', 0.25, (v) => `${v} cm`, 'Raise it if a phone or gun sinks into the hand, lower it if there is a gap.', { auto: 2.5 }),
    slide('thumb', 'Thumb', 1, deg, 'Higher brings the thumb closer to what the hand holds.'),
    on('fingers', 'Fingers move', 'They follow the character\'s own fingers.'), on('joints', 'Smooth elbows, knees and waist', 'Turn it off if a bent joint looks worse than in your original.'), on('twist', 'Forearms turn with the hands')] },
  { name: 'Tail', when: () => kinds().has('tail'), rows: () => [
    slide('tail_angle', 'Raise or lower', 1, deg), swings() && soft('tail_soft', 'Softness', 'Higher swings further and slower.'),
    swings() && slide('tail_weight', 'Weight', 0.1, times, 'How strongly it hangs and lies on the ground. 0 leaves it floating behind.'), swings() && on('tail_mood', 'Wags when happy')] },
  { name: 'Ears', when: () => kinds().has('ears'), rows: () => [
    slide('ear_angle', 'Tilt', 1, deg, 'Higher tilts them forward, lower lays them back.'), swings() && soft('ears_soft', 'Softness'), swings() && on('ear_mood', 'Show the mood', 'Up when alert, back when angry, down when sad.')] },
  { name: 'Wings', when: () => A.info.found.wings || kinds().has('wings'), rows: () => {
    const back = A.info.found.wings !== 'wrist';
    return [slide('wing_spread', 'Open or fold', 1, deg, 'Higher spreads them, lower folds them in.'), slide('wing_back', back ? 'Raise or lower' : 'Turn back', 1, deg, back ? '' : 'Higher turns them behind the body.'),
      slide('wing_size', 'Size', 0.05, pct), swings() && soft('wings_soft', 'Softness'), swings() && slide('wing_weight', 'Weight', 0.1, times),
      !back && on('cloth', 'Skin between arm and back hangs like cloth', A.settings.options.detail_level === 'light' ? 'Needs Balanced or Full detail.' : 'Turn it off if the wing folds badly.')];
  } },
  { name: 'Hair and swinging parts', rows: () => [
    on('springs', 'Parts swing', 'Hair, ears, tail, wings and loose clothes.'), swings() && on('auto_swing', 'Make up swing where the file has none', 'Goes by the names of the bones.'), swings() && soft('hair_soft', 'Hair and cloth softness')],
  after: () => swings() && drawChains() },
  { name: 'Face', rows: () => [
    on('face', 'Face follows the character\'s', A.info.found.face?.length ? `This file has ${A.info.found.face.length} usable face shapes.` : 'This file has no usable face shapes.'),
    A.settings.options.face && slide('face_strength', 'Strength', 0.1, pct), on('jaw', 'Mouth moves while talking'), on('eyes', 'Eyes move')] },
  { name: 'Surface', rows: () => [
    on('glow', 'Glowing markings', 'Only marked areas glow, never the whole avatar.'), slide('normal_strength', 'Normal maps', 0.1, pct), on('smooth_skin', 'No skin grain on fur (Jason)', 'The game puts skin pores on everything Jason wears as skin.')] },
  { name: 'Picture at the character switch', rows: () => [
    slide('portrait_zoom', 'Zoom', 0.05, pct), slide('portrait_turn', 'Turn', 5, (v) => `${v}°`), slide('portrait_height', 'Up or down', 1, cm)], after: () => drawPortrait() },
];
const openGroups = new Set();

// The few settings on the front page, in plain words. The same ones are in their groups below.
const QUICK = [
  () => pickOne('detail_level', 'Quality', [['full', 'Full, looks best'], ['balanced', 'Balanced'], ['light', 'Light, runs best']]),
  () => kinds().has('tail') && slide('tail_angle', 'Tail height', 1, deg),
  () => kinds().has('ears') && slide('ear_angle', 'Ears forward', 1, deg),
  () => (A.info.found.wings || kinds().has('wings')) && slide('wing_spread', 'Wings open', 1, deg),
];
// What people see in the game -> where the setting for it is: [what, group, setting, only when].
const has = (k) => () => kinds().has(k), wings = () => A.info.found.wings || kinds().has('wings');
const LOOKS = [
  ['The avatar doesn\'t show up', null],
  ['The eyes are covered, empty or one flat colour', 'parts', null],
  ['The tail sticks up, drags or swings too much', 'Tail', 'tail_angle', has('tail')],
  ['The ears point the wrong way', 'Ears', 'ear_angle', has('ears')],
  ['The wings are too big or in the way', 'Wings', 'wing_spread', wings],
  ['The wing skin folds badly', 'Wings', 'cloth', () => wings() && A.info.found.wings === 'wrist'],
  ['A phone or gun sinks into the hand, or there is a gap', 'Body and hands', 'palm', () => A.settings.options.hand_fit],
  ['The arms tear away from the body', 'Body and hands', 'shoulders'],
  ['Elbows, knees or the waist bend badly', 'Body and hands', 'joints'],
  ['Something swings that shouldn\'t, or doesn\'t swing', 'Hair and swinging parts', 'springs'],
  ['Something should glow, but doesn\'t', 'glow', null],
  ['The face moves too much or too little', 'Face', 'face_strength', () => A.settings.options.face],
  ['It looks blocky', 'Detail', 'detail_level'],
  ['The game runs slower', 'Detail', 'detail_level'],
  ['The picture at the character switch is framed badly', 'Picture at the character switch', 'portrait_zoom'],
];
async function whatHappened() {
  const t = A.settings.target, who = NAME[t], on = S.game.targets?.[t], b = A.builds[t], old = b && !b.current ? 'Press Convert again, then Install.' : null;
  if (!on || on.avatar !== A.id) return b ? `${A.name} isn't installed as ${who} yet. Press Install.` : `Press Convert, then Install.`;
  const r = await call(`/api/said?target=${t}`), at = r.at ? new Date(r.at * 1000).toLocaleString([], { weekday: 'short', hour: 'numeric', minute: '2-digit' }) : '';
  return {
    none: 'The avatar mod hasn\'t run in this game folder yet. It needs its loader (VIper) and has to start together with the game.',
    old: `The game hasn't been started since you installed ${A.name}. If it is running, close it and start it again.`,
    other: `The last session (${at}) didn't use ${A.name}. Close the game and start it again.`,
    waiting: `The mod found ${A.name} in the last session (${at}) but didn't put it on. Play as ${who}, stand still and press F2. If nothing happens, change ${who} into the default outfit and press F2 again.`,
    refused: old ? `The game refused this version of ${A.name} and kept the original ${who}. ${old}` : `The game refused ${A.name} and kept the original ${who}. First try the default outfit and F2 again. If it is refused again, that is a fault in Stand-In: report it with the file ${r.log}.`,
    on: `${A.name} was put on in the last session (${at}). Play as ${who} and press F2: it switches between the avatar and the original.`,
  }[r.what];
}
const lookFor = guard(async (group, k) => {
  openGroups.add(group);
  if (!S.advanced) await setAdvanced(true);
  drawOpts();
  const r = document.querySelector(`#opts [data-k="${k}"]`) || document.querySelector(`#opts [data-group="${group}"]`);
  r?.scrollIntoView({ block: 'center', behavior: 'smooth' });
  r?.classList.add('here');
  setTimeout(() => r?.classList.remove('here'), 3500);
});

function drawOpts() {
  const o = A.settings.options;
  const changed = (k) => JSON.stringify(o[k]) !== JSON.stringify(S.defaults[k]);
  const set = (k, v, later) => { o[k] = v; if (later) saveSoon(() => ({ options: o })); else save({ options: o }); };
  const quick = QUICK.map((q) => q()).filter(Boolean);
  const pick = make('select', {}, make('option', { value: '', textContent: 'Choose what you see' }), ...LOOKS.filter((l) => !l[3] || l[3]()).map((l) => make('option', { value: LOOKS.indexOf(l), textContent: l[0] })));
  const answer = make('p', { className: 'answer', hidden: true });
  answer.setAttribute('role', 'status');
  pick.onchange = guard(async () => {
    const l = pick.value ? LOOKS[+pick.value] : null;
    answer.hidden = true;
    if (l?.[1] === 'parts') {
      const b = A.builds[A.settings.target], over = Object.keys(A.info.clear || {}).filter((k) => !A.settings.hidden.includes(k) && !A.settings.cut[k]?.length);
      answer.textContent = over.length ? 'A clear layer covers the eyes. Untick it in the list of parts, then press Convert and Install.'
        : b && !b.current ? 'What was in front of the eyes is left out now. Press Convert again, then Install.'
          : 'Click an eye on the model. If something other than the painted eye lights up, hide it, then press Convert and Install.';
      answer.hidden = false;
      $('#parts').scrollIntoView({ block: 'nearest', behavior: 'smooth' });
      return;
    }
    if (l?.[1] === 'glow') {
      answer.textContent = A.settings.options.glow ? 'Set it under Glow, right below. Then press Convert and Install.' : 'Glowing markings are turned off under Advanced settings, Textures.';
      answer.hidden = false;
      return;
    }
    if (l && l[1]) return lookFor(l[1], l[2]);
    if (l) { answer.textContent = await whatHappened(); answer.hidden = false; }
  });
  drawGlow();
  $('#quick').replaceChildren(...quick.map((r) => row(r, o, set)), make('label', { className: 'looks' }, make('span', { textContent: 'Something looks wrong in the game?' }), pick), answer);
  const front = new Set(quick.map((r) => r.k)), rest = Object.keys(S.defaults).filter((k) => changed(k) && !front.has(k)).length + Object.keys(A.settings.chains).length + Object.keys(A.settings.shine).length + Object.keys(A.textures).length;
  $('#more em').textContent = rest ? `${rest} changed` : '';
  $('#opts').replaceChildren(...GROUPS.filter((g) => !g.when || g.when()).map((g) => {
    const rows = g.rows().filter(Boolean), n = rows.filter((r) => changed(r.k)).length;
    const d = make('details', { open: openGroups.has(g.name) }, make('summary', {}, make('span', { textContent: g.name }), n ? make('em', { textContent: `${n} changed` }) : null));
    d.dataset.group = g.name;
    d.ontoggle = () => { if (d.open) openGroups.add(g.name); else openGroups.delete(g.name); };
    for (const r of rows) d.append(row(r, o, set));
    const extra = g.after?.();
    if (extra) d.append(extra);
    if (n) {
      const b = make('button', { className: 'plain', textContent: 'Back to start values' });
      b.onclick = () => { for (const r of rows) o[r.k] = S.defaults[r.k]; save({ options: o }); drawOpts(); };
      d.append(b);
    }
    return d;
  }));
}

function row(r, o, set) {
  const e = drawRow(r, o, set);
  e.dataset.k = r.k;
  return e;
}
function drawRow(r, o, set) {
  const note = r.more ? make('div', { className: 'small', textContent: r.more }) : null;
  if (r.words) {
    const s = make('select', {}, ...r.words.map(([v, t]) => make('option', { value: v, textContent: t, selected: o[r.k] === v })));
    s.onchange = () => { set(r.k, s.value); drawOpts(); };
    return make('div', { className: 'row' }, make('label', { className: 'line' }, make('span', { textContent: r.name }), s), note);
  }
  if (r.step) {
    const auto = o[r.k] === 'auto', [lo, hi] = S.ranges[r.k];
    const out = make('span', { className: 'v', textContent: auto ? 'auto' : r.show(o[r.k]) });
    const to = r.log ? Math.log2 : (x) => x, from = (x) => (r.log ? 2 ** x : x);
    const s = make('input', { type: 'range', min: to(lo), max: to(hi), step: r.step, value: to(auto ? r.auto : o[r.k]) });
    s.oninput = () => { const v = from(+s.value); out.textContent = r.show(v); set(r.k, v, true); };
    s.onchange = () => drawOpts();
    const line = make('label', { className: 'line' }, make('span', { textContent: r.name }), s, out);
    if ('auto' in r && !auto) {
      const b = make('button', { className: 'plain auto', textContent: 'Automatic' });
      b.onclick = () => { set(r.k, 'auto'); drawOpts(); };
      return make('div', { className: 'row' }, line, note, b);
    }
    return make('div', { className: 'row' }, line, note);
  }
  const c = make('input', { type: 'checkbox', checked: o[r.k] });
  c.onchange = () => { set(r.k, c.checked); drawOpts(); $('#swing').hidden = !o.springs; };
  return make('label', { className: 'check' }, c, make('span', {}, r.name, note));
}

// Every chain of bones that swings or could: what it is, and how soft. Left and right share a line.
const AS = [['', 'As found'], ['tail', 'Tail'], ['ears', 'Ear'], ['hair', 'Hair or cloth'], ['whiskers', 'Whisker'], ['wings', 'Wing'], ['still', 'Doesn\'t swing']];
let allChains = false;
function drawChains() {
  const s = A.settings.chains, by = new Map();
  for (const c of A.info.chains) {
    const k = c.name.replace(/(^|[^a-z])(left|right|l|r)(?=$|[^a-z])/gi, '$1*').replace(/\d+/g, '#') + `|${c.kind}|${c.joints}`;
    if (!by.has(k)) by.set(k, []);
    by.get(k).push(c);
  }
  const all = [...by.values()], main = all.filter((l) => l.some((c) => c.size > 0.08 || s[c.id])), show = allChains ? all : main;
  const box = make('div', { className: 'chains' }, make('p', { className: 'small', textContent: 'Each swinging piece on its own. Change what it counts as if the program guessed wrong.' }));
  box.append(...show.map((l) => {
    const c = l[0], now = s[c.id] || {}, word = c.how === 'none' ? 'doesn\'t swing' : { 0: 'tail', 1: 'ear', 2: 'hair or cloth', 3: 'whisker', 4: 'wing' }[c.kind] || 'swings';
    const put = (x, later) => {
      for (const q of l) { s[q.id] = { ...s[q.id], ...x }; for (const k of Object.keys(s[q.id])) if (!s[q.id][k] || (k === 'soft' && s[q.id][k] === 1)) delete s[q.id][k]; if (!Object.keys(s[q.id]).length) delete s[q.id]; }
      if (later) saveSoon(() => ({ chains: s, options: A.settings.options })); else save({ chains: s });
    };
    const kind = make('select', {}, ...AS.map(([v, t]) => make('option', { value: v, textContent: v ? t : `As found: ${word}`, selected: (now.as || '') === v })));
    kind.setAttribute('aria-label', `What ${c.name} is`);
    kind.onchange = () => { put({ as: kind.value }); drawOpts(); };
    const still = (now.as || (c.how === 'none' ? 'still' : '')) === 'still', v = now.soft ?? 1, out = make('span', { className: 'v', textContent: times(v) });
    const r = make('input', { type: 'range', min: -2, max: 2, step: 0.25, value: Math.log2(v), disabled: still });
    r.setAttribute('aria-label', `Softness of ${c.name}`);
    r.oninput = () => { out.textContent = times(2 ** +r.value); put({ soft: 2 ** +r.value }, true); };
    const e = make('div', { className: 'chain' }, make('strong', { textContent: c.name + (l.length > 1 ? ` and ${l.length - 1} more` : ''), title: l.map((x) => x.name).join(', ') }), kind, make('div', { className: 'line' }, make('span', { textContent: 'Softness' }), r, out));
    return e;
  }));
  if (all.length > main.length) {
    const b = make('button', { className: 'plain', textContent: allChains ? 'Show only the large ones' : `Show ${all.length - main.length} small ones` });
    b.onclick = () => { allChains = !allChains; drawOpts(); };
    box.append(b);
  }
  return all.length ? box : null;
}

function drawPortrait() {
  const t = A.settings.target, b = A.builds[t];
  if (!b?.pictures.includes('portrait.png')) return make('p', { className: 'small', textContent: 'The picture is taken when you convert.' });
  const again = make('button', { textContent: 'Take it again', disabled: !!S.job.on });
  again.onclick = guard(async () => {
    clearTimeout(slow);
    await save({ options: A.settings.options });
    busy('Taking the picture');
    A = await call(`/api/avatar/${A.id}/portrait`, { target: t });
    busy(null);
    drawOpts();
    drawFooter();
  });
  return make('div', { className: 'portrait' }, make('img', { src: file(`build/${t}/portrait.png`), alt: `${A.name} as shown at the character switch` }), again);
}

// ---------------------------------------------------------------- convert and install
function drawFooter() {
  const t = A.settings.target, b = A.builds[t], j = S.job, mine = j.on && j.avatar === A.id;
  $('#panel').className = t;
  document.querySelectorAll('[data-who]').forEach((x) => x.setAttribute('aria-pressed', x.dataset.who === t));
  $('#progress').hidden = !mine;
  if (mine) {
    $('#progress i').style.width = `${j.pct}%`;
    $('#progress .bar').setAttribute('aria-valuenow', j.pct);
    $('#progress span').textContent = j.text;
  }
  const box = $('#result');
  box.replaceChildren();
  if (b && !mine) {
    const meter = (l, x) => [make('span', { textContent: l }), make('meter', { min: 0, max: x.room, value: x.tris, title: `${x.tris} of ${x.room} triangles` }), make('span', { textContent: `${num(x.tris)} / ${num(x.room)}` })];
    if (S.advanced) box.append(make('div', { className: 'room' }, ...meter('Legs', b.legs), ...meter('Body', b.body)));
    if (b.features && S.advanced) {
      const f = b.features, has = [f.fingers && `${f.fingers} finger joints`, f.face && `${f.face} face movements`, f.weight && `${f.weight} joints with weight`, f.cloth && 'hanging wing skin'].filter(Boolean);
      box.append(make('p', { className: 'small', textContent: has.length ? `Moves with ${has.join(', ')}.` : 'Without moving fingers or face.' }));
    }
    box.append(...b.warnings.map((w) => make('p', { className: 'warn', textContent: w.text || w })));
  }
  const g = S.game, on = g.targets?.[t], same = b && on?.avatar === A.id && on.build === String(b.built);
  $('#convert').disabled = !!j.on;
  $('#convert').className = b?.current ? '' : 'main';
  $('#convert').textContent = b ? 'Convert again' : `Convert for ${NAME[t]}`;
  $('#install').disabled = !b || !!j.on || !g.found || !!g.blocked || same;
  $('#install').className = b?.current && !same ? 'main' : '';
  $('#install').textContent = same ? 'Installed' : `Install as ${NAME[t]}`;
  $('#why').textContent = j.on && !mine ? 'Another avatar is being converted.' : !S.blender ? 'Blender wasn\'t found. Set its location in Settings.' : !b ? 'Nothing in the game changes until you install.'
    : !b.current ? (b.engine_old ? 'This was made with an earlier version of Stand-In. Convert again for the new features.' : 'You changed something since this was made. Convert again to see it.') : !b.portrait_current ? 'The picture at the character switch has new settings. Take it again to see them.' : same ? `Start the game, play as ${NAME[t]} and press F2.` : !g.found ? 'Game folder not found. Set it in Settings.' : g.blocked || '';
  tools();
}

function tools() {
  const b = A?.builds[A.settings.target];
  document.querySelectorAll('[data-show]').forEach((x) => x.setAttribute('aria-pressed', x.dataset.show === show));
  $('[data-show="build"]').disabled = !b;
  $('[data-tool="walk"]').disabled = show !== 'build';
  $('#hint').textContent = show === 'source' ? 'Drag to turn, scroll to zoom, click a piece to hide it' : b && !S.advanced ? 'This is what the game gets. Press Walk to see it move.' : b ? `${num(b.tris_before)} triangles down to ${num(b.tris_after)}, shape off by ${b.shape_mm.mean} mm on average` : '';
}

async function onPick(p) {
  if (glowPicking) return glowAt(p);
  unpick();
  if (!p || !A || p.part == null) return;
  const id = A.id, r = await call(`/api/avatar/${id}/piece`, { part: p.part, triangle: p.triangle });
  if (A.id !== id || !r.triangles.length) return;
  const part = A.info.parts.find((x) => x.id === p.part);
  picked = { part: p.part, seed: p.triangle, triangles: r.triangles };
  $('#picked strong').textContent = part.material_name || part.name;
  $('#picked span').textContent = `This piece has ${num(r.triangles.length)} of its ${num(part.tris)} triangles.`;
  $('#hidePiece').hidden = r.triangles.length >= part.tris;
  $('#picked').hidden = false;
  stage.mark(p.part, r.triangles);
}
function unpick() { picked = null; $('#picked').hidden = true; stage.mark(null); }

// ---------------------------------------------------------------- buttons
$('#add').onclick = $('#addBig').onclick = () => $('#pickVrm').click();
$('#pickVrm').onchange = (e) => { add(e.target.files[0]); e.target.value = ''; };
$('#unpick').onclick = unpick;
$('#more').onclick = guard(() => setAdvanced(!S.advanced));
$('#hidePiece').onclick = () => { (pieces[picked.part] ||= []).push(picked); unpick(); saveCut(); };
$('#hidePart').onclick = () => {
  const s = A.settings;
  if (s.hidden.length + 1 >= A.info.parts.length) return toast('At least one part has to stay.', true);
  s.hidden = [...s.hidden, picked.part];
  unpick();
  stage.hidden = new Set(s.hidden);
  stage.apply();
  drawParts();
  save({ hidden: s.hidden });
};
$('#name').onchange = guard(async (e) => { await save({ name: e.target.value }); $('#name').value = A.name; await refresh(); });
document.querySelectorAll('[data-who]').forEach((b) => { b.onclick = guard(async () => { A.settings.target = b.dataset.who; drawFooter(); await save({ target: b.dataset.who }); if (show === 'build') await load(true); }); });
document.querySelectorAll('[data-show]').forEach((b) => { b.onclick = guard(async () => { if (show === b.dataset.show) return; show = b.dataset.show; unpick(); await load(true); }); });
document.querySelectorAll('[data-tool]').forEach((b) => {
  b.onclick = () => {
    const on = b.getAttribute('aria-pressed') !== 'true';
    b.setAttribute('aria-pressed', on);
    stage.set(b.dataset.tool, on);
    if (b.dataset.tool === 'night') $('#stage').classList.toggle('night', on);
  };
});
$('#pickTex').onchange = guard(async (e) => {
  const f = e.target.files[0], [m, slot] = slotFor || [];
  e.target.value = '';
  if (f) await usePicture(f, m, slot);
});
async function usePicture(f, m, slot) {
  busy('Adding the picture');
  A = await call(`/api/avatar/${A.id}/texture?material=${m}&slot=${slot}`, f, true);
  drawMats();
  if (show === 'source') await stage.picture(m, slot, file(`textures/${A.textures[m][slot]}`));
  if (slot === 'glow') { waiting.delete(+m); setGlow(m, null); setNight(true); drawGlow(); }
  drawFooter();
  busy(null);
}
$('#swingPick').onclick = () => $('#pickSwing').click();
$('#pickSwing').onchange = guard(async (e) => { const f = e.target.files[0]; e.target.value = ''; if (!f) return; busy('Reading the second VRM'); A = await call(`/api/avatar/${A.id}/swing`, f, true); drawPanel(); busy(null); });
$('#swingDrop').onclick = guard(async () => { A = await call(`/api/avatar/${A.id}/swing`, '', true); drawPanel(); });
$('#convert').onclick = guard(async () => { clearTimeout(slow); await save({ detail: A.settings.detail, options: A.settings.options, chains: A.settings.chains, shine: A.settings.shine, glows: A.settings.glows }); take(await call(`/api/avatar/${A.id}/convert`, { target: A.settings.target })); });
$('#stop').onclick = guard(() => call('/api/stop', {}));
$('#install').onclick = guard(async () => {
  const t = A.settings.target, now = called(S.game.targets[t].file), first = now === 'the original';
  if (!await ask(`Install ${A.name} as ${NAME[t]}?`, `${first ? `In the game, F2 switches between ${A.name} and the original. Undo takes it out again.` : `It replaces ${now}, which stays in the game folder so Undo can bring it back.`}\n\nSave your game before the first F2 with a new avatar. The mod can still freeze the graphics card at that moment.`, 'Install')) return;
  busy('Copying into the game');
  const r = await call(`/api/avatar/${A.id}/install`, { target: t });
  busy(null);
  take(r);
  const less = r.result.left_out;
  toast(`Installed. Start the game, play as ${NAME[t]} and press F2.` + (less.length ? ` Your avatar mod is older and leaves out: ${less.join(', ')}.` : ''), less.length > 0);
});
$('#remove').onclick = guard(async () => {
  if (!await ask(`Remove ${A.name}?`, 'The copy in this library and everything made from it go to the Recycle Bin. Your original VRM file isn\'t touched.', 'Remove')) return;
  const s = await call(`/api/avatar/${A.id}/remove`, {});
  A = null;
  stage.clear();
  unpick();
  $('#panel').hidden = $('#tools').hidden = true;
  $('main').classList.add('bare');
  $('#empty').hidden = false;
  take(s);
});
function drawMod() {
  const m = S.mod, box = $('#mod');
  const act = (what, text, title, question, yes) => {
    const b = make('button', { type: 'button', textContent: text });
    b.onclick = async () => {
      if (!await ask(title, question, yes)) return;
      try { take(await call(`/api/mod/${what}`, {})); drawMod(); toast(what === 'update' ? 'The avatar mod was updated.' : 'The earlier avatar mod is back.'); } catch (e) { $('#setError').textContent = e.message; }
    };
    return b;
  };
  const now = !m.found ? 'The avatar mod isn\'t installed. Run its installer first.' : m.version ? `Avatar mod ${m.version} is installed.` : 'The avatar mod is installed.';
  const old = m.found && !['detail', 'waist', 'fingers', 'face', 'weight', 'cloth', 'twist', 'portrait', 'hips', 'chest', 'first'].every((k) => m.can.includes(k)) ? ' It is older than this Stand-In and leaves some features out.' : '';
  box.replaceChildren(make('p', { textContent: now + old }), make('p', { className: 'small', textContent: `Stand-In ${S.version}. Your avatars and settings are kept in ${S.library}.` }));
  if (m.new) box.append(act('update', `Update to ${m.new}`, 'Update the avatar mod?', 'Close the game first. The installed mod file is backed up, so you can go back to it here.', 'Update'));
  if (m.undo) box.append(act('undo', 'Go back to the earlier mod', 'Go back to the earlier mod?', 'The mod file from before the last update is put back. Your avatars stay.', 'Go back'));
}
// ---------------------------------------------------------------- updates
const link = (text, url) => make('a', { textContent: text, href: /^https:\/\/github\.com\//.test(url) ? url : '#', target: '_blank', rel: 'noopener' });
function updateWords(u) {
  if (u.app) return `Stand-In ${u.app.version} is out${u.app.test ? ' (test version)' : ''}, you have ${S.version}. ${u.mod ? 'There is a newer avatar mod in it too.' : u.same_mod ? 'The avatar mod in it is the one you have.' : 'The avatar mod comes with it.'}`;
  if (u.mod) return `Your avatar mod is older than the one in Stand-In ${u.mod.version}. ${u.how ? '' : 'Close the game and start "1 Install the avatar mod" from that download.'}`;
  return '';
}
let updating = false;
async function runUpdate(u) {
  const r = u.app || u.mod, app = u.how === 'app';
  if (!await ask(app ? `Update to ${r.version}?` : 'Update the avatar mod?', `${u.mod ? 'Close the game and VIper first. ' : ''}${app ? 'Stand-In downloads the new version from GitHub, checks it, puts it in and starts again.' : 'The newer mod is already here and only has to be put in.'} ${u.mod ? 'The old mod is backed up, you can go back to it in Settings. ' : ''}Your avatars and settings stay.`, 'Update')) return;
  if ($('#settings').open) $('#settings').close();
  const box = $('#update'), say = make('span'), bar = make('progress', { max: 100, value: 1 });
  const stop = (text) => { updating = false; say.textContent = text; box.replaceChildren(say, updateButton(u, 'Try again'), link('Releases', u.page)); };
  updating = true;
  box.hidden = false;
  box.replaceChildren(say, bar);
  try { await call('/api/updates/install', {}); } catch (e) { stop(e.message); return; }
  // the program restarts in between, so no answer for a while is normal
  for (let quiet = 0; quiet < 180;) {
    let d = null;
    try { d = await call('/api/updates/state'); quiet = 0; } catch { quiet++; }
    if (d && d.error) { stop(d.error); return; }
    if (d && !d.on) {
      if (app) { location.reload(); return; }
      updating = false;
      box.hidden = true;
      await refresh();
      toast('The avatar mod was updated.');
      return;
    }
    if (d) { say.textContent = `${d.text}…`; bar.value = d.pct; } else say.textContent = 'Starting again…';
    await new Promise((ok) => setTimeout(ok, 500));
  }
  stop('Stand-In didn\'t come back. Close this window and start it again.');
}
function updateButton(u, text = 'Update') {
  const b = make('button', { type: 'button', className: 'main', textContent: text });
  b.onclick = guard(() => runUpdate(u));
  return b;
}
const updateWays = (u) => (u.how ? [updateButton(u), link('What\'s new', (u.app || u.mod).url)] : [link('Get it', (u.app || u.mod).url)]);
function drawUpdate(u) {
  if (updating) return;
  const box = $('#update'), r = u.app || u.mod;
  box.hidden = !r || u.skipped === r.version;
  if (box.hidden) return;
  const no = make('button', { className: 'plain', textContent: 'Not this one' });
  no.onclick = guard(async () => { await call('/api/config', { skip_update: r.version }); box.hidden = true; });
  box.replaceChildren(make('span', { textContent: `${updateWords(u)} ${(r.news || []).slice(0, 1).join('')}` }), ...updateWays(u), no);
}
$('#lookNow').onclick = async () => {
  const t = $('#updateText');
  t.textContent = 'Looking…';
  try {
    const u = await call('/api/updates', { now: true }), r = u.app || u.mod;
    if (u.error) t.replaceChildren(u.error + ' ', link('Releases', u.page));
    else if (r) t.replaceChildren(updateWords(u) + ' ', ...updateWays(u));
    else t.textContent = `Stand-In ${S.version} is the newest one. ${S.mod.found ? 'No newer avatar mod was found either.' : ''}`;
    if (!u.error) drawUpdate(u);
  } catch (e) { t.textContent = e.message; }
};
$('#openSettings').onclick = () => { drawMod(); $('#setUpdates').checked = S.check_updates; $('#updateText').textContent = ''; $('#setGame').value = S.game.folder || ''; $('#setBlender').value = S.blender || ''; $('#setError').textContent = ''; $('#settings').showModal(); };
$('#setSave').onclick = async () => {
  try { take(await call('/api/config', { game: $('#setGame').value, blender: $('#setBlender').value, check_updates: $('#setUpdates').checked })); $('#settings').close(); } catch (e) { $('#setError').textContent = e.message; }
};
let drag = 0;
addEventListener('dragenter', (e) => { e.preventDefault(); drag++; $('#stage').classList.add('drop'); });
addEventListener('dragleave', () => { if (--drag <= 0) { drag = 0; $('#stage').classList.remove('drop'); } });
addEventListener('dragover', (e) => e.preventDefault());
addEventListener('drop', (e) => { e.preventDefault(); drag = 0; $('#stage').classList.remove('drop'); add(e.dataTransfer.files[0]); });
addEventListener('focus', () => refresh().catch(() => {}));

// ---------------------------------------------------------------- live news
const news = new EventSource(`/api/events?t=${encodeURIComponent(T)}`);
let lost = false;
news.onmessage = guard(async (e) => {
  lost = false;
  const was = S.job, j = JSON.parse(e.data).job;
  S.job = j;
  if (!A) return;
  if (was.on && !j.on) {
    await refresh();
    if (j.avatar === A.id) {
      A = await call(`/api/avatar/${A.id}`);
      if (j.done) { show = 'build'; drawOpts(); toast('Converted. This is the model the game gets.'); await load(true); } else toast(j.error, true);
    }
  }
  drawFooter();
});
news.onerror = () => { if (updating) return; if (!lost) toast('Stand-In has stopped. Close this window and start it again.', true); lost = true; };
setInterval(() => { if (A && S.game.blocked && !document.hidden) refresh().catch(() => {}); }, 5000);

$('main').classList.add('bare');
guard(async () => { await refresh(); if (S.note && !sessionStorage[`said ${S.note}`]) { sessionStorage[`said ${S.note}`] = 1; toast(S.note, / wasn't|didn't/.test(S.note)); } if (S.check_updates) call('/api/updates', {}).then(drawUpdate).catch(() => {}); })();
