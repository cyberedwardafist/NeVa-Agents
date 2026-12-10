// Efek interaktif tema latar:
//  - galaxy: cahaya di tepi luar box yang sedang disentuh kursor, titik terangnya mengikuti kursor.
//  - natal : salju turun, menumpuk di tepi atas box, bisa disapu dengan kursor, lalu menumpuk lagi.
// Semua digambar di lapisan terpisah (pointer-events:none), jadi tata letak dan klik tidak terpengaruh.
import { h } from './util.js';

const BOXES = '#sidebar,#main,.composer,.bt,.card,.appcard,.tile,.tk-stat,.filecard,.tasks,.apv,.modal,.menu,.mdl-tile,.mcard,.mx-hero,.mx-rt,.mx-store,.sg,.rt-empty,.addform,.apibox,.st-card,.st-step,.st-opt,.mm-card,.sv-voice,.sv-choice,.sv-job,.sv-status,.setup-card,.variant,.kn-card,.job,.skrow,.empty,.review-card,.toast,.callout,.skmode,.sug>*,.msg.user .bubble';
const reduced = matchMedia('(prefers-reduced-motion:reduce)');
let scene = '';
let moving = true;
let raf = 0;
let last = 0;

// ---------------------------------------------------------------- cahaya (galaxy)
const glow = h('div', { class: 'fx-glow', 'aria-hidden': 'true' });
let lit = null;
const mouse = { x: -999, y: -999 };

function boxAt(target) {
  const el = target instanceof Element ? target.closest(BOXES) : null;
  return el && el.id !== 'main' ? el : null;
}
function light(el) {
  lit = el;
  glow.classList.toggle('on', !!el);
  if (el) { placeGlow(); run(); }
}
function placeGlow() {
  if (!lit) return;
  if (!lit.isConnected) { light(null); return; }
  const r = lit.getBoundingClientRect();
  Object.assign(glow.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px`, borderRadius: getComputedStyle(lit).borderRadius });
  glow.style.setProperty('--mx', `${mouse.x - r.left}px`);
  glow.style.setProperty('--my', `${mouse.y - r.top}px`);
}

// ---------------------------------------------------------------- salju (natal)
const back = h('canvas', { class: 'fx-snow back', 'aria-hidden': 'true' });
const front = h('canvas', { class: 'fx-snow front', 'aria-hidden': 'true' });
const bg = back.getContext('2d');
const fg = front.getContext('2d');
const COL = 4;
const piles = new WeakMap();
let boxes = [];
let scanAt = 0;
let flakes = [];
let puffs = [];

function size() {
  const dpr = Math.min(devicePixelRatio || 1, 2);
  for (const [c, g] of [[back, bg], [front, fg]]) {
    c.width = innerWidth * dpr; c.height = innerHeight * dpr;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
  }
}
const newFlake = (anywhere) => {
  const z = Math.random();
  return { x: Math.random() * innerWidth, y: anywhere ? Math.random() * innerHeight : -6, r: .7 + z * z * 2.6, v: 18 + z * 46, p: Math.random() * 6.3, a: .45 + z * .5 };
};

/** Box yang benar-benar terlihat: tidak tergulung keluar wadahnya dan tidak tertutup lapisan lain. */
function visible(el, r) {
  if (r.width < 60 || r.height < 24 || r.top < 2 || r.top > innerHeight - 4) return false;
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
    const o = getComputedStyle(p).overflowY;
    if (o !== 'visible') {
      const c = p.getBoundingClientRect();
      if (r.top < c.top - 1 || r.top > c.bottom - 6) return false;
    }
  }
  let hits = 0;
  for (const f of [.2, .5, .8]) {
    const hit = document.elementFromPoint(Math.min(innerWidth - 1, Math.max(0, r.left + r.width * f)), r.top + 3);
    if (hit && el.contains(hit)) hits++;
  }
  return hits >= 2;
}

function scan() {
  boxes = [];
  for (const el of document.querySelectorAll(BOXES)) {
    // box di dalam box lain tidak perlu salju sendiri (kecuali di dalam panel utama / sidebar)
    const outer = el.parentElement?.closest(BOXES);
    if (outer && outer.id !== 'main' && outer.id !== 'sidebar') continue;
    const r = el.getBoundingClientRect();
    if (visible(el, r)) boxes.push(el);
  }
}

function pileFor(el, r) {
  let p = piles.get(el);
  const n = Math.max(2, Math.ceil(r.width / COL));
  if (p && p.n === n) return p;
  const max = r.height < 56 ? 8 : 15;
  const cap = new Float32Array(n);
  const hs = new Float32Array(n);
  const a = Math.random() * 9, b = Math.random() * 9;
  for (let i = 0; i < n; i++) {
    const wave = .74 + .16 * Math.sin(i * .21 + a) + .1 * Math.sin(i * .57 + b);
    const edge = Math.min(1, (Math.min(i, n - 1 - i) + .6) / 4);
    cap[i] = max * wave * edge;
    hs[i] = cap[i] * (p ? .5 : .55);
  }
  p = { n, cap, h: hs, owed: 0 };
  piles.set(el, p);
  return p;
}

function grow(p, dt) {
  p.owed += dt * p.n * .2;
  while (p.owed >= 1) {
    p.owed--;
    const c = (Math.random() * p.n) | 0;
    for (let k = -3; k <= 3; k++) {
      const i = c + k;
      if (i >= 0 && i < p.n) p.h[i] = Math.min(p.cap[i], p.h[i] + 1.5 * (1 - Math.abs(k) / 4));
    }
  }
}

/** Turunnya permukaan box di dekat sudut membulat, supaya salju menempel pada lengkungnya. */
function drop(x, w, rad) {
  const d = Math.min(x, w - x);
  return d >= rad ? 0 : rad - Math.sqrt(Math.max(0, rad * rad - (rad - d) * (rad - d)));
}

function drawPile(el, r, p) {
  const rad = Math.min(parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0, r.width / 2, r.height / 2);
  const at = (i) => { const x = Math.min(r.width, i * COL + COL / 2); return [r.left + x, r.top + drop(x, r.width, rad), p.h[i]]; };
  let run = [];
  const flush = () => {
    if (run.length > 1) {
      fg.beginPath();
      fg.moveTo(run[0][0], run[0][1] + 1);
      for (const [x, y, t] of run) fg.lineTo(x, y - t);
      for (let k = run.length - 1; k >= 0; k--) fg.lineTo(run[k][0], run[k][1] + Math.min(2.5, run[k][2] * .35));
      fg.closePath();
      const top = r.top - 15;
      const grad = fg.createLinearGradient(0, top, 0, r.top + 3);
      grad.addColorStop(0, '#ffffff'); grad.addColorStop(1, '#b9cdea');
      fg.fillStyle = grad;
      fg.fill();
    }
    run = [];
  };
  for (let i = 0; i < p.n; i++) {
    if (p.h[i] > .6) run.push(at(i)); else flush();
  }
  flush();
}

/** Kursor lewat di atas tumpukan: kikis salju di sekitarnya dan lempar serpihan ke arah gerakan. */
function sweep(x, y, dx) {
  const R = 24;
  for (const el of boxes) {
    const p = piles.get(el);
    if (!p) continue;
    const r = el.getBoundingClientRect();
    if (y < r.top - 30 || y > r.top + 18 || x < r.left - R || x > r.right + R) continue;
    const from = Math.max(0, Math.floor((x - R - r.left) / COL));
    const to = Math.min(p.n - 1, Math.ceil((x + R - r.left) / COL));
    for (let i = from; i <= to; i++) {
      const d = Math.abs(r.left + i * COL - x);
      if (d > R || p.h[i] <= 0) continue;
      const cut = Math.min(p.h[i], 9 * (1 - d / R) + 1);
      p.h[i] -= cut;
      if (moving && !reduced.matches && puffs.length < 220 && Math.random() < cut / 14) {
        puffs.push({ x: r.left + i * COL, y: r.top - p.h[i], vx: dx * 4 + (Math.random() - .5) * 70, vy: -30 - Math.random() * 60, r: 1 + Math.random() * 2.2, life: 1 });
      }
    }
  }
}

function snow(dt, now) {
  const anim = moving && !reduced.matches;
  if (now - scanAt > 400) { scanAt = now; scan(); }
  bg.clearRect(0, 0, innerWidth, innerHeight);
  fg.clearRect(0, 0, innerWidth, innerHeight);
  if (anim) {
    const want = Math.min(260, Math.round(innerWidth * innerHeight / 5200));
    while (flakes.length < want) flakes.push(newFlake(true));
    flakes.length = want;
    bg.fillStyle = '#fff';
    for (let i = 0; i < flakes.length; i++) {
      const f = flakes[i];
      f.y += f.v * dt; f.p += dt; f.x += Math.sin(f.p) * 12 * dt;
      if (f.y > innerHeight + 6) flakes[i] = newFlake(false);
      bg.globalAlpha = f.a;
      bg.beginPath(); bg.arc(f.x, f.y, f.r, 0, 6.3); bg.fill();
    }
    bg.globalAlpha = 1;
  }
  for (const el of boxes) {
    if (!el.isConnected) continue;
    const r = el.getBoundingClientRect();
    const p = pileFor(el, r);
    if (anim) grow(p, dt);
    drawPile(el, r, p);
  }
  puffs = puffs.filter((s) => s.life > 0);
  fg.fillStyle = '#eef5ff';
  for (const s of puffs) {
    s.vy += 260 * dt; s.x += s.vx * dt; s.y += s.vy * dt; s.life -= dt * 1.4;
    fg.globalAlpha = Math.max(0, s.life);
    fg.beginPath(); fg.arc(s.x, s.y, s.r, 0, 6.3); fg.fill();
  }
  fg.globalAlpha = 1;
}

// ---------------------------------------------------------------- putaran
function tick(now) {
  const dt = Math.min(.05, (now - last) / 1000 || 0);
  last = now;
  if (scene === 'natal') snow(dt, now);
  else if (scene === 'galaxy' && lit) placeGlow();
  raf = scene === 'natal' || (scene === 'galaxy' && lit) ? requestAnimationFrame(tick) : 0;
}
function run() {
  if (!raf) { last = performance.now(); raf = requestAnimationFrame(tick); }
}

document.addEventListener('pointermove', (e) => {
  const dx = e.clientX - mouse.x;
  mouse.x = e.clientX; mouse.y = e.clientY;
  if (scene === 'natal') sweep(e.clientX, e.clientY, Math.max(-30, Math.min(30, dx)));
}, { passive: true });
document.addEventListener('pointerover', (e) => { if (scene === 'galaxy') light(boxAt(e.target)); }, { passive: true });
document.addEventListener('focusin', (e) => { if (scene === 'galaxy' && e.target.matches?.(':focus-visible')) { const el = boxAt(e.target); if (el) { const r = el.getBoundingClientRect(); mouse.x = r.left + r.width / 2; mouse.y = r.top; light(el); } } });
document.documentElement.addEventListener('pointerleave', () => { if (lit) light(null); });
addEventListener('resize', () => { if (scene === 'natal') size(); });

export function mountFx(layer) {
  layer.after(back);
  document.body.append(front, glow);
}

export function setFx(id, anim) {
  scene = id;
  moving = anim;
  if (id !== 'galaxy') light(null);
  back.hidden = front.hidden = id !== 'natal';
  if (id === 'natal') { size(); scanAt = 0; run(); } else { puffs = []; flakes = []; }
}
