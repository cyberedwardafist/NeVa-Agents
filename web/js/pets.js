// Pet: teman kecil bergaya pixel-art yang melayang di layar. Bisa dikeluarkan lebih dari satu (maks 6) dan mereka saling berinteraksi:
// menyapa, berkunjung, bermain bersama, dan kejar-kejaran. Semuanya juga bereaksi pada status NeVa (bekerja / menunggu izin / gagal / selesai).
// Format aset = atlas "Codex pet": 1536x1872 px, 8 kolom x 9 baris, bingkai 192x208 (web/assets/pets/<id>/spritesheet.webp).
// Pet bawaan ada di web/assets/pets/pets.json. Pet buatan pengguna (zip / petdex) disimpan di <folder data>/pets dan
// dilayani lewat /api/pets; dikelola dari tombol "Kelola pet" (js/petmgr.js). Pet nonaktif disembunyikan dari layar dan pilihan.
// Baris atlas: 0 diam, 1 lari kanan, 2 lari kiri, 3 melambai, 4 melompat, 5 gagal, 6 menunggu, 7 bekerja, 8 meninjau.
import { h, icon } from './util.js';
import { chatBus } from './chat.js';
import { api } from './api.js';
import { buildManager } from './petmgr.js';

const KEY = 'neva.pet.v2';
const KEY_OLD = 'neva.pet'; // versi 2.2.6: satu pet
const FW = 192, FH = 208, COLS = 8, ROWS = 9, MAX = 6;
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
const reduce = matchMedia('(prefers-reduced-motion: reduce)');
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const rand = (a, b) => a + Math.random() * (b - a);
const pick = (a) => a[(Math.random() * a.length) | 0];
const shuffle = (a) => { for (let i = a.length - 1; i > 0; i--) { const j = (Math.random() * (i + 1)) | 0; [a[i], a[j]] = [a[j], a[i]]; } return a; };

// ---------------------------------------------------------------- pengaturan
let cfg = { on: true, size: 'm', wander: true, interact: true, list: [] };
(function load() {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || 'null');
    if (v && Array.isArray(v.list)) { cfg = { ...cfg, ...v }; return; }
    const o = JSON.parse(localStorage.getItem(KEY_OLD) || 'null');
    if (o && o.id) { cfg = { ...cfg, on: o.on !== false, size: o.size || 'm', wander: o.wander !== false, list: [{ uid: 1, id: o.id, fx: o.fx ?? 0.97, fy: o.fy ?? 0.96 }] }; return; }
  } catch { /* abaikan */ }
  cfg.list = [{ uid: 1, id: 'reazmon-wolf', fx: 0.97, fy: 0.96 }];
})();
const save = () => { try { localStorage.setItem(KEY, JSON.stringify(cfg)); } catch { /* abaikan */ } };

export let PETS = [];          // semua pet: bawaan + buatan pengguna
let BUILTIN = [];              // dari pets.json
let disabled = new Set();      // id pet yang dinonaktifkan pengguna
export const isPetDisabled = (id) => disabled.has(id);
const usable = () => PETS.filter((p) => !disabled.has(p.id));
const sizeK = () => (PET_SIZES.find((s) => s[0] === cfg.size) || PET_SIZES[1])[2];
const dims = () => { const k = sizeK(); return { w: Math.round(FW * k), hgt: Math.round(FH * k), k }; };
const petById = (id) => PETS.find((p) => p.id === id);
const pets = new Map(); // uid -> Pet (urutan = urutan dikeluarkan; yang pertama jadi "pemimpin" gelembung status)
let chatBase = 'idle';  // dari status NeVa: idle | work | waiting | failed
let baseTimer = 0;

// ---------------------------------------------------------------- satu pet
class Pet {
  constructor(rec) {
    this.rec = rec;
    this.base = 'idle'; this.temp = null; this.walk = null; this.drag = false; this.held = false; this.lock = false;
    this.frame = 0; this.acc = 0; this.key = ''; this.x = 0; this.y = 0; this.dir = 'right';
    this.sayText = ''; this.sayUntil = 0; this.sayTimer = 0;
    this.wanderAt = performance.now() + rand(4000, 9000);
    this.sprite = h('div', { class: 'pet-sprite', role: 'img', tabindex: '0' });
    this.bubble = h('div', { class: 'pet-bubble', hidden: true });
    this.el = h('div', { class: 'pet' }, this.bubble, this.sprite);
    this.el.hidden = !cfg.on;
    this.bind();
    document.body.append(this.el);
    this.skin(); this.place();
  }
  get meta() { return petById(this.rec.id) || PETS[0]; }
  get lead() { return pets.values().next().value === this; }

  skin() {
    const m = this.meta; if (!m) return;
    const { w, hgt, k } = dims();
    Object.assign(this.sprite.style, { width: `${w}px`, height: `${hgt}px`, backgroundImage: `url("${m.sheet}")`, backgroundSize: `${Math.round(COLS * FW * k)}px ${Math.round(ROWS * FH * k)}px` });
    this.sprite.setAttribute('aria-label', `Pet NeVa: ${m.name}`);
    this.key = '';
  }
  place() {
    const { w, hgt } = dims();
    this.put(clamp(this.rec.fx, 0, 1) * Math.max(0, innerWidth - w), clamp(this.rec.fy, 0, 1) * Math.max(0, innerHeight - hgt), false);
  }
  /** Pindahkan ke (nx, ny) px; remember = simpan sebagai posisi tersimpan. */
  put(nx, ny, remember = true) {
    const { w, hgt } = dims();
    this.x = clamp(nx, 0, Math.max(0, innerWidth - w)); this.y = clamp(ny, 0, Math.max(0, innerHeight - hgt));
    this.el.style.transform = `translate(${this.x}px,${this.y}px)`;
    this.el.classList.toggle('low', this.y < 90); // gelembung pindah ke bawah bila di tepi atas
    if (remember) { this.rec.fx = innerWidth - w > 0 ? this.x / (innerWidth - w) : 1; this.rec.fy = innerHeight - hgt > 0 ? this.y / (innerHeight - hgt) : 1; }
  }
  free() { return cfg.on && chatBase === 'idle' && this.base === 'idle' && !this.temp && !this.walk && !this.drag && !this.held && !this.lock; }
  state() { return this.drag ? 'jump' : this.temp ? this.temp.s : this.walk ? this.dir : this.base; }

  say(text, ms = 1800) {
    clearTimeout(this.sayTimer);
    this.sayText = text; this.sayUntil = performance.now() + ms;
    this.refreshBubble();
    this.sayTimer = setTimeout(() => this.refreshBubble(), ms + 60);
  }
  refreshBubble() {
    let t = '';
    if (this.sayText && performance.now() < this.sayUntil) t = this.sayText;
    else if (this.lead) t = { work: 'Sedang bekerja…', waiting: 'Butuh izinmu', failed: 'Ada galat' }[chatBase] || '';
    this.bubble.textContent = t; this.bubble.hidden = !t || !cfg.on;
  }
  act(s, loops = 1, text = '') {
    const d = ST[s]; this.temp = { s, until: performance.now() + (d.n / d.fps) * 1000 * loops }; this.walk = null; this.frame = 0; this.acc = 0;
    if (text) this.say(text, (d.n / d.fps) * 1000 * loops + 700);
  }
  goTo(tx, ty, speed = 90, done = null) { this.walk = { tx, ty, speed, done }; this.temp = null; }
  stop() { this.walk = null; this.temp = null; }

  setBase(s) {
    this.base = s; if (s !== 'idle') { this.walk = null; this.temp = null; }
    this.refreshBubble();
  }

  update(dt, now) {
    if (this.temp && now > this.temp.until) { this.temp = null; this.wanderAt = now + rand(6000, 14000); }
    if (this.walk && (this.base !== 'idle' || this.drag || this.held)) this.walk = null;
    if (this.walk) {
      const w = this.walk, dx = w.tx - this.x, dy = w.ty - this.y, dist = Math.hypot(dx, dy), step = w.speed * (sizeK() / 0.55) ** 0.5 * dt;
      if (Math.abs(dx) > 2) this.dir = dx > 0 ? 'right' : 'left';
      if (dist <= step) { this.put(w.tx, w.ty); this.walk = null; this.wanderAt = now + rand(6000, 14000); w.done?.(); }
      else this.put(this.x + (dx / dist) * step, this.y + (dy / dist) * step, false);
    } else if (cfg.wander && !reduce.matches && this.free() && now > this.wanderAt) {
      this.wanderAt = now + rand(6000, 14000);
      if (Math.random() < 0.3) this.act('jump');
      else { const { w, hgt } = dims(); this.goTo(rand(0, Math.max(0, innerWidth - w)), clamp(this.y + rand(-70, 70), Math.max(0, innerHeight * 0.4), Math.max(0, innerHeight - hgt))); }
    }
    const state = this.state(), s = ST[state] || ST.idle;
    if (state !== this.key) { this.key = state; this.frame = 0; this.acc = 0; }
    const { w, hgt } = dims();
    if (reduce.matches) this.frame = 0;
    else { this.acc += dt * s.fps; while (this.acc >= 1) { this.acc -= 1; this.frame = (this.frame + 1) % s.n; } }
    this.sprite.style.backgroundPosition = `${-(this.drag ? 2 : this.frame) % s.n * w}px ${-s.row * hgt}px`;
  }

  bind() {
    // Seret yang stabil:
    //  - pet langsung berhenti dan "dipegang" sejak pointerdown (tidak lagi jalan/diajak interaksi sebelum ambang 5 px),
    //    jadi titik awal seret = posisi saat diangkat, tidak meloncat balik;
    //  - elemen dinaikkan ke paling depan SEBELUM setPointerCapture (memindah node di DOM saat seret melepas capture,
    //    itu yang membuat pet tertinggal / tersangkut di pet lain);
    //  - posisi digambar sekali per frame (rAF) dari posisi pointer terakhir, bukan per event.
    let down = null, raf = 0;
    const sp = this.sprite;
    const paint = () => { raf = 0; if (down?.moved) this.put(down.ox + down.cx - down.px, down.oy + down.cy - down.py, false); };
    sp.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || !e.isPrimary || down) return;
      e.preventDefault();
      if (this.el.nextElementSibling) document.body.append(this.el); // ke depan dulu, baru tangkap pointer
      this.held = true; this.walk = null; abortInter(this);
      down = { id: e.pointerId, px: e.clientX, py: e.clientY, cx: e.clientX, cy: e.clientY, ox: this.x, oy: this.y, moved: false };
      try { sp.setPointerCapture(e.pointerId); } catch { /* abaikan */ }
    });
    sp.addEventListener('pointermove', (e) => {
      if (!down || e.pointerId !== down.id) return;
      down.cx = e.clientX; down.cy = e.clientY;
      if (!down.moved && Math.hypot(down.cx - down.px, down.cy - down.py) > 5) {
        down.moved = true; this.drag = true; this.temp = null; this.el.classList.add('drag');
        // mulai dari posisi pointer sekarang supaya tidak meloncat sejauh ambang
        down.ox = this.x; down.oy = this.y; down.px = down.cx; down.py = down.cy;
      }
      if (down.moved && !raf) raf = requestAnimationFrame(paint);
    });
    const end = (e) => {
      if (!down || (e && e.pointerId !== down.id)) return;
      cancelAnimationFrame(raf); raf = 0;
      if (down.moved) paint(); // posisi terakhir pointer
      const moved = down.moved; down = null; this.drag = false; this.held = false; this.el.classList.remove('drag');
      if (moved) { this.put(this.x, this.y); save(); this.wanderAt = performance.now() + 8000; neighbourGreet(this); }
      else if (this.base === 'idle') this.act('wave', 1, pick(['Halo!', 'Hai!', 'Hmm?']));
      else this.act('jump');
    };
    sp.addEventListener('pointerup', end);
    sp.addEventListener('pointercancel', end);
    sp.addEventListener('lostpointercapture', end);
    sp.addEventListener('dragstart', (e) => e.preventDefault());
    sp.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); this.act('wave', 1, 'Halo!'); } });
  }
  destroy() { clearTimeout(this.sayTimer); abortInter(this); this.el.remove(); }
}

// ---------------------------------------------------------------- interaksi antar pet
let inter = null;            // satu interaksi pada satu waktu: { type, a, b, phase, at, t0 }
let nextInter = performance.now() + rand(9000, 16000);
const pairCool = new Map();  // "uidA-uidB" -> waktu boleh menyapa lagi
const gap = () => dims().w * 0.78;

function freePets() { return [...pets.values()].filter((p) => p.free()); }
function finishInter(now = performance.now()) {
  if (!inter) return;
  for (const p of [inter.a, inter.b]) { p.lock = false; p.walk = null; p.wanderAt = now + rand(5000, 12000); }
  inter = null; nextInter = now + rand(12000, 25000);
}
function abortInter(p = null) { if (inter && (!p || inter.a === p || inter.b === p)) finishInter(); }

function startInter(type, a, b) {
  const now = performance.now();
  a.lock = b.lock = true; a.stop(); b.stop();
  inter = { type, a, b, phase: 'go', at: 0, t0: now, flee: 0 };
  pairCool.set(`${Math.min(a.rec.uid, b.rec.uid)}-${Math.max(a.rec.uid, b.rec.uid)}`, now + 25000);
  const side = a.x < b.x ? -1 : 1;
  if (type === 'visit') {
    a.say('Ke sana ah…', 1500);
    a.goTo(b.x + side * gap(), b.y, 95, () => { inter && (inter.phase = 'meet'); });
  } else if (type === 'play') {
    const mx = (a.x + b.x) / 2, my = (a.y + b.y) / 2, g = gap() / 2;
    inter.arrived = 0;
    const arrive = () => { if (inter && ++inter.arrived === 2) inter.phase = 'meet'; };
    a.goTo(mx + side * g, my, 95, arrive); b.goTo(mx - side * g, my, 95, arrive);
    a.say('Main yuk!', 1500);
  } else if (type === 'chase') {
    a.say('Kejar!', 1400); b.say('Eh!', 1000); inter.phase = 'run';
  } else { inter.phase = 'meet'; } // greet langsung
}

function stepInter(now) {
  if (!inter) return;
  const { a, b } = inter;
  if (chatBase !== 'idle' || !pets.has(a.rec.uid) || !pets.has(b.rec.uid) || a.drag || b.drag || a.held || b.held) return finishInter(now);
  if (inter.type === 'chase' && inter.phase === 'run') {
    const dist = Math.hypot(a.x - b.x, a.y - b.y), { w, hgt } = dims();
    if (dist < w * 0.6) { a.stop(); b.stop(); a.act('jump', 1, 'Kena!'); b.act('jump', 1, 'Aduh!'); inter.phase = 'end'; inter.at = now + 1700; return; }
    if (now - inter.t0 > 6500) { a.stop(); b.stop(); a.say('Capek…', 1500); b.say('Hehe', 1500); inter.phase = 'end'; inter.at = now + 1500; return; }
    if (now > inter.flee) { // arahkan ulang tiap 0,35 dtk
      inter.flee = now + 350;
      a.goTo(b.x, b.y, 118);
      let dx = b.x - a.x, dy = b.y - a.y; const d = Math.hypot(dx, dy) || 1; dx /= d; dy /= d;
      let tx = b.x + dx * 260, ty = b.y + dy * 160;
      const maxX = Math.max(0, innerWidth - w), maxY = Math.max(0, innerHeight - hgt);
      if (tx < 0 || tx > maxX || ty < innerHeight * 0.35 || ty > maxY) { tx = rand(0, maxX); ty = rand(innerHeight * 0.45, maxY); } // terpojok: lari ke arah lain
      b.goTo(clamp(tx, 0, maxX), clamp(ty, 0, maxY), 112);
    }
  } else if (inter.phase === 'meet') {
    if (inter.type === 'play') { a.act('jump', 2, 'Yey!'); b.act('jump', 2, 'Ayo!'); inter.phase = 'end'; inter.at = now + 2400; }
    else { a.act('wave', 1, pick(['Hai!', 'Apa kabar?', 'Halo!'])); inter.phase = 'reply'; inter.at = now + 450; }
  } else if (inter.phase === 'reply' && now > inter.at) {
    b.act('wave', 1, pick(['Halo juga!', 'Baik!', 'Hai!'])); inter.phase = 'end'; inter.at = now + 2000;
  } else if (inter.phase === 'end' && now > inter.at) finishInter(now);
}

function scheduleInter(now) {
  if (!cfg.on || !cfg.interact || inter || reduce.matches || pets.size < 2) return;
  const f = freePets(); if (f.length < 2) return;
  // bersebelahan tanpa disengaja -> menyapa
  for (let i = 0; i < f.length; i++) for (let j = i + 1; j < f.length; j++) {
    const a = f[i], b = f[j], key = `${Math.min(a.rec.uid, b.rec.uid)}-${Math.max(a.rec.uid, b.rec.uid)}`;
    if (Math.hypot(a.x - b.x, a.y - b.y) < dims().w * 1.1 && now > (pairCool.get(key) || 0)) return startInter('greet', a, b);
  }
  if (now < nextInter) return;
  const [a, b] = shuffle(f); startInter(pick(['visit', 'visit', 'play', 'chase']), a, b);
}
function neighbourGreet(p) {
  if (!cfg.interact || inter || chatBase !== 'idle') return;
  const near = freePets().find((q) => q !== p && Math.hypot(q.x - p.x, q.y - p.y) < dims().w * 1.2);
  if (near && p.free()) startInter('greet', p, near);
}

// ---------------------------------------------------------------- putaran utama
let last = 0, scanAt = 0;
function loop(t) {
  requestAnimationFrame(loop);
  const dt = Math.min(0.1, (t - (last || t)) / 1000); last = t;
  if (!pets.size || !cfg.on || document.hidden || document.documentElement.classList.contains('standby-native')) return;
  for (const p of pets.values()) p.update(dt, t);
  stepInter(t);
  if (t > scanAt) { scanAt = t + 900; scheduleInter(t); }
}

// ---------------------------------------------------------------- status NeVa
function setChat(s, expireMs = 0) {
  clearTimeout(baseTimer);
  chatBase = s;
  if (s !== 'idle') abortInter();
  pets.forEach((p) => p.setBase(s));
  if (expireMs) baseTimer = setTimeout(() => setChat('idle'), expireMs);
}
chatBus.on((ev) => {
  if (!cfg.on || !pets.size) return;
  switch (ev.type) {
    case 'text': case 'tool': case 'thinking': case 'status':
      if (chatBase !== 'waiting' || ev.type === 'tool') setChat('work', 25000); break;
    case 'approval': setChat('waiting'); break;
    case 'done':
      if (ev.error) setChat('failed', 7000);
      else { setChat('idle'); pets.forEach((p, i) => p.act('wave', 2, i === 0 ? 'Selesai' : '')); }
      break;
    default: break;
  }
});
addEventListener('resize', () => pets.forEach((p) => p.place()));

// ---------------------------------------------------------------- kelola daftar pet
const subs = new Set();
const notify = () => subs.forEach((f) => f(cfg));
export const onPetChange = (f) => { subs.add(f); return () => subs.delete(f); };
export const petConfig = () => ({ ...cfg, list: cfg.list.map((r) => ({ ...r })) });

function spawn(rec) { const p = new Pet(rec); pets.set(rec.uid, p); return p; }
function addPet(id) {
  if (cfg.list.length >= MAX || !petById(id) || disabled.has(id)) return;
  const n = cfg.list.length;
  const rec = { uid: Math.max(0, ...cfg.list.map((r) => r.uid)) + 1, id, fx: clamp(0.97 - n * 0.13 - rand(0, 0.04), 0.05, 1), fy: clamp(0.96 - rand(0, 0.14), 0, 1) };
  cfg.list.push(rec);
  const p = spawn(rec); p.act('wave', 1, 'Halo!');
}
function removePet(id) {
  const rec = cfg.list.find((r) => r.id === id); if (!rec) return;
  cfg.list = cfg.list.filter((r) => r !== rec);
  pets.get(rec.uid)?.destroy(); pets.delete(rec.uid);
}
/** Keluarkan / simpan satu jenis pet (tombol kartu). */
export function togglePet(id) {
  if (!cfg.on) { cfg.on = true; pets.forEach((p) => { p.el.hidden = false; }); }
  if (cfg.list.some((r) => r.id === id)) removePet(id); else addPet(id);
  save(); notify();
}
export function setPet(patch) {
  const sizeChanged = patch.size && patch.size !== cfg.size;
  cfg = { ...cfg, ...patch }; save();
  pets.forEach((p) => { p.el.hidden = !cfg.on; if (sizeChanged) { p.skin(); p.place(); } p.refreshBubble(); });
  if (!cfg.on) abortInter();
  if (patch.interact === false) abortInter();
  notify();
}

// ---------------------------------------------------------------- perpustakaan (bawaan + kustom)
const libSubs = new Set();
const onLib = (f) => { libSubs.add(f); return () => libSubs.delete(f); };
/** Baca ulang daftar pet kustom + status nonaktif dari server, lalu sinkronkan pet yang tampil di layar. */
export async function reloadLibrary() {
  let custom = [];
  try { const r = await api('GET', '/api/pets'); custom = r.pets || []; disabled = new Set(r.disabled || []); } catch { /* server lama / belum ada: pakai bawaan saja */ }
  const ids = new Set(BUILTIN.map((p) => p.id));
  PETS = [...BUILTIN, ...custom.filter((p) => !ids.has(p.id))];
  // pet yang dihapus / dinonaktifkan keluar dari layar
  for (const r of [...cfg.list]) if (!petById(r.id) || disabled.has(r.id)) { cfg.list = cfg.list.filter((x) => x !== r); pets.get(r.uid)?.destroy(); pets.delete(r.uid); }
  // pet yang sheet-nya berubah (ditimpa) dimuat ulang
  pets.forEach((p) => p.skin());
  save(); libSubs.forEach((f) => f()); notify();
}
/** Aktifkan / nonaktifkan satu pet. Menonaktifkan = pet hilang dari layar dan dari pilihan. */
export async function setPetEnabled(id, enabled) {
  await api('POST', '/api/pets/toggle', { id, enabled });
  await reloadLibrary();
}
/** Keluarkan pet bila belum ada di layar (dipakai setelah pet baru ditambahkan). */
function activatePet(id) {
  if (!cfg.list.some((r) => r.id === id)) togglePet(id);
}

export async function mountPet() {
  try { BUILTIN = await (await fetch('/assets/pets/pets.json')).json(); } catch { BUILTIN = []; }
  PETS = [...BUILTIN];
  try { const r = await api('GET', '/api/pets'); disabled = new Set(r.disabled || []); const ids = new Set(BUILTIN.map((p) => p.id)); PETS = [...BUILTIN, ...(r.pets || []).filter((p) => !ids.has(p.id))]; } catch { /* abaikan */ }
  if (!PETS.length) return;
  cfg.list = cfg.list.filter((r) => petById(r.id) && !disabled.has(r.id)).slice(0, MAX);
  cfg.list.forEach(spawn);
  requestAnimationFrame(loop);
  libSubs.forEach((f) => f());
  notify();
}

// ---------------------------------------------------------------- tab "Pet" di laci
export function petPane() {
  const list = h('div', { class: 'sc-list pt-list' });
  const count = h('span', { class: 'pt-count' });
  const chk = (key) => h('input', { type: 'checkbox', onchange: (e) => setPet({ [key]: e.target.checked }) });
  const chkOn = chk('on'), chkWander = chk('wander'), chkInter = chk('interact');
  const sizes = h('div', { class: 'pt-seg', role: 'group', 'aria-label': 'Ukuran pet' },
    PET_SIZES.map(([id, label]) => h('button', { type: 'button', 'data-id': id, 'aria-pressed': 'false', onclick: () => setPet({ size: id }) }, label)));
  const main = h('div', { class: 'pt-main' },
    h('p', { class: 'sc-sub' }, 'Keluarkan satu atau lebih teman kecil (maks ', String(MAX), '). Mereka bekerja saat NeVa bekerja, saling menyapa, bermain, dan kejar-kejaran. ', count),
    list,
    h('div', { class: 'pt-opts' },
      h('label', { class: 'pt-row' }, h('span', {}, 'Tampilkan pet'), chkOn),
      h('label', { class: 'pt-row' }, h('span', {}, 'Berkeliaran sendiri'), chkWander),
      h('label', { class: 'pt-row' }, h('span', {}, 'Saling berinteraksi'), chkInter),
      h('div', { class: 'pt-row' }, h('span', {}, 'Ukuran'), sizes)),
    h('div', { class: 'pt-foot' },
      h('button', { class: 'pt-manage', type: 'button', onclick: () => openMgr('add') }, icon('upload'), h('span', {}, 'Kelola pet'), icon('chev'))));
  // Halaman Kelola pet menggantikan isi tab (bukan jendela baru); tombol "Pet" di kepalanya kembali ke sini.
  const mgr = buildManager({
    back: () => { mgr.hidden = true; main.hidden = false; },
    all: () => PETS, isDisabled: isPetDisabled, setEnabled: setPetEnabled, reload: reloadLibrary, onLib, activate: activatePet,
  });
  mgr.hidden = true;
  const openMgr = (t) => { main.hidden = true; mgr.hidden = false; mgr.open(t); };
  const pane = h('div', { class: 'sc-pane', id: 'sc-pane-pet', role: 'tabpanel' }, main, mgr);

  const draw = () => {
    list.replaceChildren(...usable().map((p) => {
      const k = 0.5, w = FW * k, hh = FH * k;
      const thumb = h('div', { class: 'pt-thumb' }, h('i', { style: `width:${w}px;height:${hh}px;background-image:url("${p.sheet}");background-size:${COLS * w}px ${ROWS * hh}px;--end:${-6 * w}px` }));
      return h('button', { class: 'sc-card pt-card', type: 'button', 'data-id': p.id, 'aria-pressed': 'false', title: p.description, onclick: () => togglePet(p.id) },
        thumb, h('div', { class: 'sc-meta' }, h('div', {}, h('b', {}, p.name)), h('span', { class: 'sc-check' }, icon('check'))));
    }));
    sync(cfg);
  };
  const sync = (c) => {
    chkOn.checked = !!c.on; chkWander.checked = !!c.wander; chkInter.checked = !!c.interact;
    const act = new Set(c.list.map((r) => r.id));
    list.querySelectorAll('.pt-card').forEach((b) => b.setAttribute('aria-pressed', String(c.on && act.has(b.dataset.id))));
    sizes.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === c.size)));
    count.textContent = `Aktif: ${c.list.length}/${MAX}`;
  };
  onPetChange((c) => { if (!list.children.length && PETS.length) draw(); else sync(c); });
  onLib(draw); // daftar berubah (pet ditambah / dihapus / dinonaktifkan)
  if (PETS.length) draw();
  return pane;
}
