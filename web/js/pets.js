// Pet: karakter kecil bergaya pixel-art yang melayang di layar dan bereaksi pada status NeVa.
// Format aset = atlas "Codex pet": 1536x1872 px, 8 kolom x 9 baris, bingkai 192x208 (web/assets/pets/<id>/spritesheet.webp).
// Daftar pet ada di web/assets/pets/pets.json; menambah pet = taruh folder baru + satu entri di berkas itu.
// Baris atlas: 0 diam, 1 lari kanan, 2 lari kiri, 3 melambai, 4 melompat, 5 gagal, 6 menunggu, 7 bekerja, 8 meninjau.
import { h, icon } from './util.js';
import { chatBus } from './chat.js';

const KEY = 'neva.pet';
const FW = 192, FH = 208, COLS = 8, ROWS = 9;
const ST = {
  idle: { row: 0, n: 6, fps: 5 },
  right: { row: 1, n: 8, fps: 12 },
  left: { row: 2, n: 8, fps: 12 },
  wave: { row: 3, n: 4, fps: 6 },
  jump: { row: 4, n: 5, fps: 8 },
  failed: { row: 5, n: 8, fps: 7 },
  waiting: { row: 6, n: 6, fps: 5 },
  work: { row: 7, n: 6, fps: 9 },
  review: { row: 8, n: 6, fps: 6 },
};
export const PET_SIZES = [['s', 'Kecil', 0.4], ['m', 'Sedang', 0.55], ['l', 'Besar', 0.75]];
const DEF = { on: true, id: 'reazmon-wolf', size: 'm', wander: true, fx: 0.97, fy: 0.96 };
const reduce = matchMedia('(prefers-reduced-motion: reduce)');
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

let cfg = { ...DEF };
try { cfg = { ...DEF, ...JSON.parse(localStorage.getItem(KEY) || '{}') }; } catch { /* abaikan */ }
const save = () => { try { localStorage.setItem(KEY, JSON.stringify(cfg)); } catch { /* abaikan */ } };

export let PETS = [];
const sizeK = () => (PET_SIZES.find((s) => s[0] === cfg.size) || PET_SIZES[1])[2];
const petById = (id) => PETS.find((p) => p.id === id) || PETS[0];

// ---------------------------------------------------------------- hewan di layar
const sprite = h('div', { class: 'pet-sprite', role: 'img', 'aria-label': 'Pet NeVa', tabindex: '0' });
const bubble = h('div', { class: 'pet-bubble', hidden: true });
const box = h('div', { class: 'pet', hidden: true }, bubble, sprite);

let base = 'idle';            // dari status NeVa: idle | work | waiting | failed | review
let temp = null;              // aksi sesaat: { s, until, loops }
let walk = null;              // { to, dir }
let dragging = false;
let frame = 0, acc = 0, lastKey = '', last = 0;
let x = 0, y = 0;             // posisi kiri-atas (px)
let baseTimer = 0, bubbleTimer = 0, wanderTimer = 0;

const dims = () => { const k = sizeK(); return { w: Math.round(FW * k), hgt: Math.round(FH * k), k }; };
function place() {
  const { w, hgt } = dims();
  x = clamp(cfg.fx, 0, 1) * Math.max(0, innerWidth - w);
  y = clamp(cfg.fy, 0, 1) * Math.max(0, innerHeight - hgt);
  box.style.transform = `translate(${x}px,${y}px)`;
}
function move(nx, ny) {
  const { w, hgt } = dims();
  x = clamp(nx, 0, Math.max(0, innerWidth - w)); y = clamp(ny, 0, Math.max(0, innerHeight - hgt));
  box.style.transform = `translate(${x}px,${y}px)`;
  box.classList.toggle('low', y < 90); // gelembung pindah ke bawah bila pet di tepi atas
  cfg.fx = innerWidth - w > 0 ? x / (innerWidth - w) : 1;
  cfg.fy = innerHeight - hgt > 0 ? y / (innerHeight - hgt) : 1;
}
function skin() {
  const p = petById(cfg.id); if (!p) return;
  const { w, hgt, k } = dims();
  Object.assign(sprite.style, { width: `${w}px`, height: `${hgt}px`, backgroundImage: `url("${p.sheet}")`, backgroundSize: `${Math.round(COLS * FW * k)}px ${Math.round(ROWS * FH * k)}px` });
  sprite.setAttribute('aria-label', `Pet NeVa: ${p.name}`);
  lastKey = '';
}

function current() {
  if (dragging) return 'jump';
  if (temp) return temp.s;
  if (walk) return walk.dir;
  return base;
}
function paint(state, f) {
  const { w, hgt } = dims();
  const s = ST[state] || ST.idle;
  sprite.style.backgroundPosition = `${-(f % s.n) * w}px ${-s.row * hgt}px`;
}

function loop(t) {
  requestAnimationFrame(loop);
  const dt = Math.min(0.1, (t - (last || t)) / 1000); last = t;
  if (box.hidden) return;
  if (temp && t > temp.until) { temp = null; if (base === 'idle') scheduleWander(); }
  if (walk && base === 'idle' && !temp && !dragging) {
    const step = 90 * dt * (sizeK() / 0.55 > 1 ? 1.2 : 1);
    const nx = x + Math.sign(walk.to - x) * step;
    if (Math.abs(walk.to - x) <= step) { move(walk.to, y); walk = null; scheduleWander(); } else move(nx, y);
  } else if (walk) walk = null;
  const state = current();
  const s = ST[state] || ST.idle;
  if (state !== lastKey) { lastKey = state; frame = 0; acc = 0; }
  if (reduce.matches) { paint(state, 0); return; }
  acc += dt * s.fps;
  while (acc >= 1) { acc -= 1; frame = (frame + 1) % s.n; }
  paint(state, dragging ? 2 : frame);
}

// ---------------------------------------------------------------- gelembung & status
function say(text, ms = 0) {
  clearTimeout(bubbleTimer);
  if (!text) { bubble.hidden = true; return; }
  bubble.textContent = text; bubble.hidden = false;
  if (ms) bubbleTimer = setTimeout(() => { if (base === 'idle') bubble.hidden = true; else bubbleForBase(); }, ms);
}
function bubbleForBase() {
  const t = { work: 'Sedang bekerja…', waiting: 'Butuh izinmu', failed: 'Ada galat', review: 'Hasil siap ditinjau' }[base];
  say(t || '');
}
function setBase(s, expireMs = 0) {
  clearTimeout(baseTimer);
  base = s;
  if (s !== 'idle') { walk = null; clearTimeout(wanderTimer); }
  bubbleForBase();
  if (expireMs) baseTimer = setTimeout(() => setBase('idle'), expireMs);
  else if (s === 'idle') scheduleWander();
}
function act(s, loops = 1, text = '') {
  const d = ST[s]; temp = { s, until: performance.now() + (d.n / d.fps) * 1000 * loops }; walk = null; frame = 0; acc = 0;
  if (text) say(text, temp.until - performance.now() + 700);
}

chatBus.on((ev) => {
  if (!cfg.on) return;
  switch (ev.type) {
    case 'text': case 'tool': case 'thinking': case 'status':
      if (base !== 'waiting' || ev.type === 'tool') setBase('work', 25000); break;
    case 'approval': setBase('waiting', 0); break;
    case 'done':
      if (ev.error) setBase('failed', 7000);
      else { setBase('idle'); act('wave', 2, 'Selesai'); }
      break;
    default: break;
  }
});

// ---------------------------------------------------------------- berkeliaran
function scheduleWander() {
  clearTimeout(wanderTimer);
  if (!cfg.on || !cfg.wander || reduce.matches) return;
  wanderTimer = setTimeout(() => {
    if (box.hidden || base !== 'idle' || temp || dragging || document.hidden) return scheduleWander();
    if (Math.random() < 0.3) { act('jump'); return; }
    const { w } = dims(); const max = Math.max(0, innerWidth - w);
    let to = Math.random() * max;
    if (Math.abs(to - x) < 120) to = x < max / 2 ? Math.min(max, x + 200) : Math.max(0, x - 200);
    walk = { to, dir: to > x ? 'right' : 'left' };
  }, 6000 + Math.random() * 9000);
}

// ---------------------------------------------------------------- interaksi
let down = null;
sprite.addEventListener('pointerdown', (e) => {
  if (e.button !== 0) return;
  down = { px: e.clientX, py: e.clientY, ox: x, oy: y, moved: false };
  sprite.setPointerCapture(e.pointerId);
});
sprite.addEventListener('pointermove', (e) => {
  if (!down) return;
  const dx = e.clientX - down.px, dy = e.clientY - down.py;
  if (!down.moved && Math.hypot(dx, dy) > 5) { down.moved = true; dragging = true; walk = null; box.classList.add('drag'); }
  if (down.moved) move(down.ox + dx, down.oy + dy);
});
const end = () => {
  if (!down) return;
  const moved = down.moved; down = null; dragging = false; box.classList.remove('drag');
  if (moved) save();
  else if (base === 'idle') act('wave', 1, 'Halo!');
  else act('jump');
};
sprite.addEventListener('pointerup', end);
sprite.addEventListener('pointercancel', end);
sprite.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); act('wave', 1, 'Halo!'); } });
addEventListener('resize', () => { if (!box.hidden) place(); });

// ---------------------------------------------------------------- pengaturan (dipakai laci)
const subs = new Set();
const notify = () => subs.forEach((f) => f(cfg));
export const petConfig = () => ({ ...cfg });
export function setPet(patch) {
  const idChanged = patch.id && patch.id !== cfg.id;
  cfg = { ...cfg, ...patch }; save();
  box.hidden = !cfg.on || !PETS.length;
  if (!box.hidden) { skin(); place(); if (idChanged) act('wave', 1); if (patch.wander === false) { walk = null; clearTimeout(wanderTimer); } else scheduleWander(); }
  else { say(''); walk = null; }
  notify();
}
export const onPetChange = (f) => { subs.add(f); return () => subs.delete(f); };

export async function mountPet() {
  try {
    const r = await fetch('/assets/pets/pets.json');
    PETS = await r.json();
  } catch { PETS = []; }
  if (!PETS.length) return;
  if (!PETS.some((p) => p.id === cfg.id)) cfg.id = PETS[0].id;
  document.body.append(box);
  box.hidden = !cfg.on;
  skin(); place();
  requestAnimationFrame(loop);
  scheduleWander();
  notify();
}

// ---------------------------------------------------------------- tab "Pet" di laci
export function petPane() {
  const list = h('div', { class: 'sc-list pt-list' });
  const chkOn = h('input', { type: 'checkbox', onchange: (e) => setPet({ on: e.target.checked }) });
  const chkWander = h('input', { type: 'checkbox', onchange: (e) => setPet({ wander: e.target.checked }) });
  const sizes = h('div', { class: 'pt-seg', role: 'group', 'aria-label': 'Ukuran pet' },
    PET_SIZES.map(([id, label]) => h('button', { type: 'button', 'data-id': id, 'aria-pressed': 'false', onclick: () => setPet({ size: id }) }, label)));
  const pane = h('div', { class: 'sc-pane', id: 'sc-pane-pet', role: 'tabpanel' },
    h('p', { class: 'sc-sub' }, 'Pilih teman kecil yang menemani di layar. Ia bekerja saat NeVa bekerja, menunggu saat butuh izinmu, dan bisa kamu seret.'),
    list,
    h('div', { class: 'pt-opts' },
      h('label', { class: 'pt-row' }, h('span', {}, 'Tampilkan pet'), chkOn),
      h('label', { class: 'pt-row' }, h('span', {}, 'Berkeliaran sendiri'), chkWander),
      h('div', { class: 'pt-row' }, h('span', {}, 'Ukuran'), sizes)));

  const draw = () => {
    list.replaceChildren(...PETS.map((p) => {
      const k = 0.5, w = FW * k, hh = FH * k;
      const thumb = h('div', { class: 'pt-thumb' }, h('i', { style: `width:${w}px;height:${hh}px;background-image:url("${p.sheet}");background-size:${COLS * w}px ${ROWS * hh}px;--end:${-6 * w}px` }));
      return h('button', { class: 'sc-card pt-card', type: 'button', 'data-id': p.id, 'aria-pressed': 'false', title: p.description, onclick: () => setPet({ id: p.id, on: true }) },
        thumb, h('div', { class: 'sc-meta' }, h('div', {}, h('b', {}, p.name)), h('span', { class: 'sc-check' }, icon('check'))));
    }));
    sync(cfg);
  };
  const sync = (c) => {
    chkOn.checked = !!c.on; chkWander.checked = !!c.wander;
    list.querySelectorAll('.pt-card').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === c.id && c.on)));
    sizes.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === c.size)));
  };
  onPetChange((c) => { if (!list.children.length && PETS.length) draw(); else sync(c); });
  if (PETS.length) draw();
  return pane;
}
