// Halaman Pengetahuan: peta graf vault Obsidian (+ graphify), dua tampilan: Graf 3D dan Daftar.
// Tanpa pustaka. Kanvas mengikuti tema glass (terang/gelap/aksen), simpul tegas dengan halo tipis,
// label kaca anti-tabrakan, kamera orbit berinersia, dan impuls yang merambat di sepanjang tautan.
import { h, icon, toast, bytes, ago } from './util.js';
import { get, post, put } from './api.js';
import { toggleSidebar } from './sidebar.js';
import { isDark } from './look.js';

const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const narrow = () => matchMedia('(max-width: 820px)').matches;
const hexRgb = (c) => [parseInt(c.slice(1, 3), 16), parseInt(c.slice(3, 5), 16), parseInt(c.slice(5, 7), 16)];
const hash = (s) => { let x = 2166136261; for (let i = 0; i < s.length; i++) { x ^= s.charCodeAt(i); x = Math.imul(x, 16777619); } return (x >>> 0) / 4294967295; };
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const INK = [32, 58, 54];

export function mountNeuron(main) {
  let types = {}; let data = null; let alive = true; let raf = 0; let ro = null; let es = null;
  let view = 'graf'; let dark = isDark(); let accent = [46, 107, 106];
  let query = ''; let matches = 0;
  let layout = 'surya'; try { if (localStorage.getItem('nv.kn.layout') === 'galaksi') layout = 'galaksi'; } catch {}

  // ---------- kerangka ----------
  const canvas = h('canvas', { role: 'img', 'aria-label': 'Graf pengetahuan 3D' });
  const stage = h('div', { class: 'kn-stage' });
  const listEl = h('div', { class: 'kn-list', hidden: true });
  const side = h('aside', { class: 'kn-side', hidden: true, 'aria-label': 'Detail simpul' });
  const legend = h('div', { class: 'kn-legend' });
  const hint = h('div', { class: 'kn-hint' }, 'seret putar · gulir zoom · klik detail · klik ganda fokus');
  const gfy = h('section', { class: 'kn-gfy', 'aria-label': 'graphify' });
  const body = h('div', { class: 'kn-body' }, stage, listEl, side);

  const stats = h('div', { class: 'kn-stats' });
  const count = h('span', { class: 'kn-count' });
  const search = h('input', { type: 'search', placeholder: 'Cari simpul…', 'aria-label': 'Cari simpul', onkeydown: (e) => { if (e.key === 'Enter') focusMatch(); if (e.key === 'Escape') { search.value = ''; setQuery(''); search.blur(); } }, oninput: () => setQuery(search.value) });
  const viewBtn = (k, ic, l) => h('button', { 'data-v': k, class: view === k ? 'on' : '', 'aria-pressed': String(view === k), onclick: () => setView(k) }, icon(ic), h('span', {}, l));
  const seg = h('div', { class: 'kn-seg', role: 'group', 'aria-label': 'Tampilan' }, viewBtn('graf', 'graph', 'Graf'), viewBtn('daftar', 'list', 'Daftar'));
  const act = (ic, label, run) => h('button', { class: 'kn-ib', title: label, 'aria-label': label, onclick: run }, icon(ic));
  const head = h('header', { class: 'kn-head' },
    h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar' }, icon('menu')),
    h('div', { class: 'kn-title' }, h('span', { class: 'kn-eyebrow' }, 'Basis pengetahuan'), h('h1', {}, 'Pengetahuan')),
    stats, h('span', { class: 'kn-grow' }),
    h('label', { class: 'kn-search' }, icon('search'), search, count),
    seg,
    h('div', { class: 'kn-acts' },
      act('refresh', 'Muat ulang graf', () => load(true)),
      act('folder', 'Buka folder vault', () => post('/api/open-dir', { kind: 'vault' }).catch((e) => toast(e.message, 'err'))),
      act('ext', 'Buka di Obsidian', () => post('/api/vault/open-obsidian', {}).then(() => toast('Perintah dikirim ke Obsidian. Pertama kali: di Obsidian pilih “Open folder as vault” lalu arahkan ke folder vault.', 'ok')).catch((e) => toast(e.message, 'err')))));
  main.replaceChildren(h('div', { class: 'kn' }, head, gfy, body));

  // dok alat melayang
  const opt = { rotate: !reduce, pulses: !reduce, labels: true };
  const tog = (k, ic, label) => { const b = h('button', { class: `kn-ib ${opt[k] ? 'on' : ''}`, title: label, 'aria-label': label, 'aria-pressed': String(opt[k]), onclick: () => { opt[k] = !opt[k]; b.classList.toggle('on', opt[k]); b.setAttribute('aria-pressed', String(opt[k])); } }, icon(ic)); return b; };
  const zoom = (f) => { cam.dist = clamp(cam.dist * f, 120, 4000); autofit = false; cam.goal = null; };
  const layBtns = [['surya', 'Tata surya'], ['galaksi', 'Galaksi']].map(([k, l]) => h('button', { 'data-l': k, onclick: () => setLayout(k) }, l));
  const laySeg = h('div', { class: 'kn-seg sm', role: 'group', 'aria-label': 'Susunan graf' }, layBtns);
  const dock = h('div', { class: 'kn-dock', role: 'toolbar', 'aria-label': 'Alat graf' },
    laySeg, h('i', { class: 'kn-sep' }),
    h('button', { class: 'kn-ib', title: 'Perkecil', 'aria-label': 'Perkecil', onclick: () => zoom(1.25) }, icon('minus')),
    h('button', { class: 'kn-ib', title: 'Perbesar', 'aria-label': 'Perbesar', onclick: () => zoom(0.8) }, icon('plus')),
    h('i', { class: 'kn-sep' }),
    tog('rotate', 'flip', 'Putar otomatis'), tog('pulses', 'bolt', 'Impuls sinaps'), tog('labels', 'tag', 'Label'),
    h('i', { class: 'kn-sep' }),
    h('button', { class: 'kn-ib', title: 'Pas ke layar', 'aria-label': 'Pas ke layar', onclick: () => { cam.tx = cam.ty = cam.tz = 0; cam.yaw = 0.6; cam.pitch = 0.82; cam.goal = null; autofit = true; heat(0.6); } }, icon('target')));
  layBtns.forEach((b) => { const on = b.dataset.l === layout; b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
  stage.append(canvas, legend, dock, hint);

  // ---------- model graf ----------
  let N = 0; let nodes = []; let edges = []; let adj = []; let pos, goal, rad, col; let vis = []; let hidden = new Set();
  let hover = -1; let sel = -1; let alpha = 1; const pulses = []; let autofit = true; let legendOpen = !narrow();
  const cam = { yaw: 0.6, pitch: 0.82, dist: 900, tx: 0, ty: 0, tz: 0, goal: null, idle: 0, vy: 0, vp: 0 };
  let groups = []; let outer = 300;
  const stars = Array.from({ length: 260 }, (_, i) => { const a = hash(`a${i}`) * 6.283, b = Math.acos(2 * hash(`b${i}`) - 1), r = 700 + hash(`c${i}`) * 700; return [Math.sin(b) * Math.cos(a) * r, Math.cos(b) * r * 0.6, Math.sin(b) * Math.sin(a) * r, 0.5 + hash(`d${i}`)]; });
  const halos = new Map();
  const colorOf = (n) => (types[n.type]?.color) || '#9AA5B1';
  // di mode terang warna pastel diredam agar terbaca di atas krem; putih (konsep) jadi tinta
  const tone = (hex) => {
    const c = hexRgb(hex); if (dark) return c;
    const lum = (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) / 255; const k = lum > 0.82 ? 0.62 : 0.2;
    return c.map((v, i) => Math.round(v * (1 - k) + INK[i] * k));
  };
  const rgba = (c, a) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;
  const halo = (c) => {
    const key = c.join(','); let s = halos.get(key); if (s) return s;
    s = document.createElement('canvas'); s.width = s.height = 64; const g = s.getContext('2d');
    const grd = g.createRadialGradient(32, 32, 0, 32, 32, 32);
    grd.addColorStop(0, rgba(c, 0.5)); grd.addColorStop(0.4, rgba(c, 0.16)); grd.addColorStop(1, rgba(c, 0));
    g.fillStyle = grd; g.fillRect(0, 0, 64, 64); halos.set(key, s); return s;
  };
  const readTheme = () => {
    dark = isDark(); halos.clear();
    const a = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim();
    if (/^#[0-9a-f]{6}$/i.test(a)) accent = hexRgb(a);
    if (nodes.length) col = nodes.map((n) => tone(colorOf(n)));
    drawLegend();
  };
  const themeObs = new MutationObserver(readTheme); themeObs.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-accent'] });
  const mq = matchMedia('(prefers-color-scheme: dark)'); mq.addEventListener('change', readTheme);

  function build(d) {
    data = d; types = d.types || {};
    nodes = d.nodes; N = nodes.length;
    const idx = new Map(nodes.map((n, i) => [n.id, i]));
    edges = d.links.map((l) => ({ a: idx.get(l.source), b: idx.get(l.target), kind: l.kind, label: l.label, seed: hash(`${l.source}>${l.target}`) })).filter((e) => e.a != null && e.b != null);
    adj = nodes.map(() => []); edges.forEach((e, i) => { adj[e.a].push([e.b, i]); adj[e.b].push([e.a, i]); });
    pos = new Float32Array(N * 3); goal = new Float32Array(N * 3); rad = new Float32Array(N);
    nodes.forEach((n, i) => { rad[i] = n.id === 'hub:neva' ? 19 : n.hub ? 10 : n.tag ? 3 : 3.6 + Math.min(4.4, Math.sqrt(n.degree || 0)); });
    col = nodes.map((n) => tone(colorOf(n)));
    vis = nodes.map(() => true); hidden = new Set(); hover = sel = -1; pulses.length = 0; autofit = true;
    arrange();
    closeSide(); drawLegend(); drawStats(); setQuery(query, true); if (view === 'daftar') renderList();
  }

  const noteNodes = () => nodes.map((n, i) => i).filter((i) => !nodes[i].hub && !nodes[i].tag);
  const heat = (a) => { alpha = Math.max(alpha, a); };

  // ---------- tata letak ----------
  // Tiap jenis = satu lintasan: cincin (tata surya) atau lengan spiral (galaksi). NeVa di pusat.
  const at = (g, u) => {
    if (layout === 'surya') return [Math.cos(u) * g.r, 0, Math.sin(u) * g.r];
    const a = g.phase + u * 0.0085; return [Math.cos(a) * u, 0, Math.sin(a) * u];
  };
  function arrange() {
    const by = new Map();
    nodes.forEach((n, i) => { if (n.id === 'hub:neva' || !vis[i]) return; let g = by.get(n.type); if (!g) by.set(n.type, (g = { type: n.type, hubs: [], items: [] })); (n.hub ? g.hubs : g.items).push(i); });
    // kelompok kecil di dalam, yang ramai di luar
    const list = [...by.values()].sort((a, b) => a.items.length - b.items.length || a.type.localeCompare(b.type));
    const ang = new Float32Array(N).fill(NaN);
    const put3 = (i, p) => { goal[i * 3] = p[0]; goal[i * 3 + 1] = p[1]; goal[i * 3 + 2] = p[2]; };
    nodes.forEach((n, i) => { if (n.id === 'hub:neva') put3(i, [0, 0, 0]); });
    groups = []; outer = 120;
    if (layout === 'surya') {
      let r = 72;
      // cincin teramai disusun dulu (urut waktu); cincin lain mengikuti arah tetangganya agar tautan pendek
      const rings = list.map((g) => {
        const items = g.items.slice(); const out = [];
        do { const cap = Math.max(6, Math.floor((6.283 * r) / 30) - g.hubs.length * 2); out.push({ type: g.type, r, hubs: out.length ? [] : g.hubs, items: items.splice(0, cap) }); r += items.length ? 24 : 46; } while (items.length);
        return out;
      }).flat();
      rings.map((g, k) => [g, k]).sort((a, b) => b[0].items.length - a[0].items.length).forEach(([g, k]) => {
        const want = (i) => { let x = 0, y = 0; for (const [j] of adj[i]) if (!Number.isNaN(ang[j])) { x += Math.cos(ang[j]); y += Math.sin(ang[j]); } return x || y ? (Math.atan2(y, x) + 6.283) % 6.283 : 7 + i / 1e5; };
        const items = g.items.map((i) => [want(i), i]).sort((a, b) => a[0] - b[0] || (nodes[b[1]].mtime || 0) - (nodes[a[1]].mtime || 0));
        const slots = items.length + g.hubs.length * 2; const step = 6.283 / Math.max(1, slots);
        const planet = k * 2.4; // sudut emas: planet tidak segaris
        let off = planet + step * 1.5;
        if (items.length && items[0][0] < 7) off = items[0][0];
        g.hubs.forEach((i) => { const u = g.items.length ? off - step * 1.5 : planet; put3(i, at(g, u)); ang[i] = (u + 6.283) % 6.283; });
        items.forEach(([, i], t) => { const u = off + t * step; put3(i, at(g, u)); ang[i] = u % 6.283; });
        groups.push(g); outer = Math.max(outer, g.r);
      });
    } else {
      list.forEach((g, k) => {
        g.phase = (k / list.length) * 6.283; g.end = 420; // semua lengan sama panjang agar simetris
        const space = 300 / Math.max(1, g.items.length);
        g.items.sort((a, b) => (nodes[b].mtime || 0) - (nodes[a].mtime || 0));
        g.items.forEach((i, t) => { const p = at(g, 85 + (t + 0.5) * space); const side = (t % 2 ? 1 : -1) * (space < 22 ? 11 : 0); p[0] += Math.cos(g.phase + 1.57) * side; p[2] += Math.sin(g.phase + 1.57) * side; put3(i, p); });
        g.hubs.forEach((i) => put3(i, at(g, g.end)));
        groups.push(g); outer = Math.max(outer, g.end);
      });
    }
    alpha = 1;
  }
  function setLayout(k) {
    layout = k; try { localStorage.setItem('nv.kn.layout', k); } catch {}
    layBtns.forEach((b) => { const on = b.dataset.l === k; b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
    arrange(); autofit = true; cam.goal = null; cam.tx = cam.ty = cam.tz = 0;
  }

  // ---------- header, legenda, daftar ----------
  function drawStats() {
    const s = data?.stats; const items = s ? [[s.notes, 'catatan'], [s.links, 'tautan'], [s.graphify?.nodes ?? 0, 'konsep']] : [];
    stats.replaceChildren(...items.map(([n, l]) => h('span', { class: 'kn-stat' }, h('b', {}, n.toLocaleString('id-ID')), l)));
  }
  function drawLegend() {
    const cnt = new Map(); nodes.forEach((n) => { if (!n.hub && !n.tag) cnt.set(n.type, (cnt.get(n.type) || 0) + 1); });
    const rows = [...cnt].map(([t, c]) => {
      const off = hidden.has(t); const cc = tone(types[t]?.color || '#9AA5B1');
      const el = h('button', { class: `kn-type ${off ? 'off' : ''}`, 'aria-pressed': String(!off), style: { '--c': rgba(cc, 1) }, onclick: () => { hidden.has(t) ? hidden.delete(t) : hidden.add(t); applyHidden(); drawLegend(); } }, h('i'), h('span', {}, types[t]?.label || t), h('b', {}, c));
      return el;
    });
    legend.classList.toggle('shut', !legendOpen);
    legend.replaceChildren(h('button', { class: 'kn-legend-h', 'aria-expanded': String(legendOpen), onclick: () => { legendOpen = !legendOpen; drawLegend(); } }, h('span', {}, 'Jenis'), icon(legendOpen ? 'chevd' : 'chev')), legendOpen && rows.length ? h('div', { class: 'kn-legend-b' }, rows) : null);
    legend.hidden = !rows.length;
  }
  function applyHidden() { vis = nodes.map((n) => n.hub || n.tag || !hidden.has(n.type)); arrange(); if (sel >= 0 && !vis[sel]) closeSide(); heat(0.5); if (view === 'daftar') renderList(); setQuery(query, true); }

  function setQuery(v, quiet) {
    query = (v || '').trim().toLowerCase();
    matches = query ? nodes.reduce((a, n, i) => a + (!n.hub && vis[i] && n.label.toLowerCase().includes(query) ? 1 : 0), 0) : 0;
    count.textContent = query ? `${matches} cocok` : '';
    count.classList.toggle('none', !!query && !matches);
    if (!quiet && view === 'daftar') renderList();
  }
  function setView(k) {
    view = k; stage.hidden = k !== 'graf'; listEl.hidden = k !== 'daftar';
    seg.querySelectorAll('button').forEach((b) => { const on = b.dataset.v === k; b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
    if (k === 'daftar') renderList();
  }
  function renderList() {
    const items = noteNodes().filter((i) => vis[i] && (!query || nodes[i].label.toLowerCase().includes(query))).sort((a, b) => (nodes[b].mtime || 0) - (nodes[a].mtime || 0) || (nodes[b].degree || 0) - (nodes[a].degree || 0));
    if (!items.length) { listEl.replaceChildren(h('div', { class: 'kn-none' }, icon('search'), h('b', {}, query ? 'Tidak ada simpul yang cocok' : 'Belum ada catatan'), h('span', {}, query ? 'Coba kata kunci lain atau aktifkan kembali jenis yang disembunyikan.' : 'Catatan dari percakapan dan alat note_save muncul di sini.'))); return; }
    listEl.replaceChildren(...items.map((i) => {
      const n = nodes[i]; const c = tone(colorOf(n));
      return h('button', { class: `kn-card ${i === sel ? 'sel' : ''}`, 'data-i': i, style: { '--c': rgba(c, 1) }, onclick: () => select(i) },
        h('span', { class: 'kn-card-t' }, h('i'), types[n.type]?.label || n.type, n.mtime ? h('time', {}, ago(n.mtime)) : null),
        h('b', {}, n.label), n.snippet ? h('p', {}, n.snippet) : null,
        h('span', { class: 'kn-card-f' }, icon('link'), `${n.degree || 0} tautan`, ...(n.tags || []).slice(0, 2).map((t) => h('em', {}, `#${t}`))));
    }));
  }

  // ---------- animasi menuju posisi ----------
  function step() {
    if (alpha < 0.01 || !N) return;
    const k = reduce ? 1 : 0.11;
    for (let i = 0; i < N * 3; i++) pos[i] += (goal[i] - pos[i]) * k;
    alpha = reduce ? 0 : alpha * 0.95;
  }
  // tautan melengkung ke arah pusat (bundel rapi)
  const ctrl = (e) => {
    const mx = (P.x[e.a] + P.x[e.b]) / 2, my = (P.y[e.a] + P.y[e.b]) / 2;
    const c = { x: new Float32Array(1), y: new Float32Array(1), z: new Float32Array(1), s: new Float32Array(1) }; project(0, 0, 0, c, 0);
    const k = e.kind === 'folder' ? 0 : 0.34; return [mx + (c.x[0] - mx) * k, my + (c.y[0] - my) * k];
  };
  const tmp = { x: new Float32Array(1), y: new Float32Array(1), z: new Float32Array(1), s: new Float32Array(1) };
  function drawOrbits(ctx, focus) {
    ctx.fillStyle = dark ? '#cfe6df' : '#2e6b6a';
    for (const [x, y, z, r] of stars) { project(x, y, z, tmp, 0); if (!tmp.s[0]) continue; ctx.globalAlpha = dark ? 0.16 * r : 0.1 * r; ctx.fillRect(tmp.x[0], tmp.y[0], r, r); }
    ctx.globalAlpha = 1;
    project(0, 0, 0, tmp, 0);
    if (tmp.s[0]) { const g = 95 * tmp.s[0]; ctx.globalAlpha = dark ? 0.55 : 0.35; ctx.drawImage(halo(dark ? [214, 240, 230] : accent), tmp.x[0] - g, tmp.y[0] - g, g * 2, g * 2); ctx.globalAlpha = 1; }
    for (const g of groups) {
      const hi = focus >= 0 && nodes[focus].type === g.type;
      ctx.strokeStyle = rgba(tone(types[g.type]?.color || '#9AA5B1'), hi ? 0.75 : dark ? 0.26 : 0.34);
      ctx.lineWidth = hi ? 1.6 : 1; ctx.beginPath();
      const from = layout === 'surya' ? 0 : 40, to = layout === 'surya' ? 6.2832 : g.end; let pen = false;
      for (let t = 0; t <= 120; t++) { const p = at(g, from + ((to - from) * t) / 120); project(p[0], p[1], p[2], tmp, 0); if (!tmp.s[0]) { pen = false; continue; } if (pen) ctx.lineTo(tmp.x[0], tmp.y[0]); else ctx.moveTo(tmp.x[0], tmp.y[0]); pen = true; }
      ctx.stroke();
    }
  }

  // ---------- proyeksi & gambar ----------
  let W = 0, H = 0, dpr = 1; let P = { x: new Float32Array(0), y: new Float32Array(0), z: new Float32Array(0), s: new Float32Array(0) };
  const project = (x, y, z, out, i) => {
    x -= cam.tx; y -= cam.ty; z -= cam.tz;
    const cy = Math.cos(cam.yaw), sy = Math.sin(cam.yaw), cp = Math.cos(cam.pitch), sp = Math.sin(cam.pitch);
    const x1 = x * cy - z * sy, z1 = x * sy + z * cy; const y2 = y * cp - z1 * sp, z2 = y * sp + z1 * cp;
    const zc = z2 + cam.dist; const s = zc > 20 ? 880 / zc : 0;
    out.x[i] = W / 2 + x1 * s; out.y[i] = H * 0.47 + y2 * s; out.z[i] = zc; out.s[i] = s;
  };
  let order = []; let fc = 0;
  const fitDist = () => {
    const sp = Math.max(0.35, Math.abs(Math.sin(cam.pitch))); const R = outer + 24;
    const s = Math.min((W * 0.45) / R, (H * 0.39) / (R * sp));
    return clamp(880 / s + R * Math.cos(cam.pitch) * 0.55, 240, 4000);
  };

  function frame(now) {
    if (!alive) return; raf = requestAnimationFrame(frame);
    if (view !== 'graf' || !W) return; const ctx = canvas.getContext('2d');
    if (!N) { ctx.clearRect(0, 0, canvas.width, canvas.height); return; }
    step(); fc++;
    if (!drag) {
      if (Math.abs(cam.vy) > 1e-4 || Math.abs(cam.vp) > 1e-4) { cam.yaw += cam.vy; cam.pitch = clamp(cam.pitch + cam.vp, -1.45, 1.45); cam.vy *= 0.93; cam.vp *= 0.93; }
      else if (opt.rotate && cam.idle <= 0 && !cam.goal) cam.yaw += 0.0009;
    }
    if (cam.idle > 0) cam.idle -= 1;
    if (autofit && fc % 6 === 0) cam.dist += (fitDist() - cam.dist) * 0.12;
    if (cam.goal) { const g = cam.goal; cam.tx += (g.x - cam.tx) * 0.12; cam.ty += (g.y - cam.ty) * 0.12; cam.tz += (g.z - cam.tz) * 0.12; cam.dist += (g.d - cam.dist) * 0.12; if (Math.abs(g.x - cam.tx) + Math.abs(g.y - cam.ty) + Math.abs(g.z - cam.tz) < 0.6) cam.goal = null; }
    if (P.x.length !== N) P = { x: new Float32Array(N), y: new Float32Array(N), z: new Float32Array(N), s: new Float32Array(N) };
    for (let i = 0; i < N; i++) project(pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2], P, i);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0); ctx.clearRect(0, 0, W, H);
    const focus = sel >= 0 ? sel : hover; const near = new Set(); if (focus >= 0) { near.add(focus); for (const [j] of adj[focus]) near.add(j); }
    const q = query; const match = (i) => q && !nodes[i].hub && nodes[i].label.toLowerCase().includes(q);
    const edgeC = dark ? [170, 204, 197] : [46, 107, 106];
    const zfade = (z) => clamp(1.25 - z / (cam.dist * 2.2), 0.14, 1);

    drawOrbits(ctx, focus);

    // dendrit
    ctx.lineCap = 'round';
    for (let ei = 0; ei < edges.length; ei++) {
      const e = edges[ei]; if (!vis[e.a] || !vis[e.b] || P.s[e.a] === 0 || P.s[e.b] === 0) continue;
      const hi = focus >= 0 && (e.a === focus || e.b === focus); const dim = focus >= 0 && !hi;
      if (e.kind === 'folder' && !(hi && !nodes[focus].hub)) continue; // keanggotaan sudah terbaca dari lintasan
      const base = layout === 'galaksi' ? 0.09 : e.kind === 'tag' ? 0.1 : e.kind === 'graphify' ? 0.18 : 0.22;
      const a = (hi ? 0.9 : dim ? base * 0.22 : base) * zfade((P.z[e.a] + P.z[e.b]) / 2);
      const [cx, cy] = ctrl(e);
      const c = hi ? col[e.a === focus ? e.b : e.a] : edgeC;
      ctx.strokeStyle = rgba(c, a); ctx.lineWidth = (hi ? 1.8 : e.kind === 'folder' ? 0.7 : 1) * Math.min(1.8, (P.s[e.a] + P.s[e.b]) / 2 * 0.7 + 0.3);
      ctx.beginPath(); ctx.moveTo(P.x[e.a], P.y[e.a]); ctx.quadraticCurveTo(cx, cy, P.x[e.b], P.y[e.b]); ctx.stroke();
    }

    // impuls sinaps
    if (opt.pulses && edges.length) {
      while (pulses.length < Math.min(18, edges.length)) {
        let ei = -1; if (focus >= 0 && adj[focus].length && Math.random() < 0.7) ei = adj[focus][(Math.random() * adj[focus].length) | 0][1]; else ei = (Math.random() * edges.length) | 0;
        const e = edges[ei]; if (!vis[e.a] || !vis[e.b] || e.kind === 'folder') { if (Math.random() < 0.5) break; continue; }
        pulses.push({ ei, t: 0, v: 0.006 + Math.random() * 0.011, dir: Math.random() < 0.5 ? 1 : -1 });
      }
      ctx.globalCompositeOperation = dark ? 'lighter' : 'source-over';
      for (let k = pulses.length - 1; k >= 0; k--) {
        const p = pulses[k]; p.t += p.v; const e = edges[p.ei];
        if (p.t >= 1 || !vis[e.a] || !vis[e.b]) { pulses.splice(k, 1); continue; }
        const t = p.dir > 0 ? p.t : 1 - p.t; const ax = P.x[e.a], ay = P.y[e.a], bx = P.x[e.b], by = P.y[e.b];
        const [cx, cy] = ctrl(e); const u = 1 - t;
        const x = u * u * ax + 2 * u * t * cx + t * t * bx, y = u * u * ay + 2 * u * t * cy + t * t * by;
        const c = col[p.dir > 0 ? e.a : e.b]; const s = 8 * Math.min(1.5, (P.s[e.a] + P.s[e.b]) / 2 * 0.9 + 0.3);
        ctx.globalAlpha = Math.sin(Math.PI * p.t) * (dark ? 0.95 : 0.85); ctx.drawImage(halo(c), x - s, y - s, s * 2, s * 2);
        ctx.globalAlpha = Math.sin(Math.PI * p.t); ctx.fillStyle = rgba(c, 1); ctx.beginPath(); ctx.arc(x, y, Math.max(1.3, s * 0.2), 0, 6.283); ctx.fill();
      }
      ctx.globalAlpha = 1; ctx.globalCompositeOperation = 'source-over';
    }

    // simpul: halo dulu, lalu badan
    order = []; for (let i = 0; i < N; i++) if (vis[i] && P.s[i] > 0) order.push(i);
    order.sort((a, b) => P.z[b] - P.z[a]);
    const R = (i) => Math.max(2.4, rad[i] * P.s[i] * 0.8);
    const isDim = (i) => (focus >= 0 && !near.has(i)) || (q && !match(i) && focus < 0 && !nodes[i].hub);
    ctx.globalCompositeOperation = dark ? 'lighter' : 'source-over';
    for (const i of order) {
      const n = nodes[i]; if (n.tag) continue; const g = R(i) * (n.hub ? 3 : 2.4);
      ctx.globalAlpha = (isDim(i) ? 0.1 : n.ghost ? 0.4 : dark ? 0.85 : 0.6) * zfade(P.z[i]);
      ctx.drawImage(halo(col[i]), P.x[i] - g, P.y[i] - g, g * 2, g * 2);
    }
    ctx.globalCompositeOperation = 'source-over';
    const ring = dark ? 'rgba(20,26,25,.92)' : 'rgba(255,255,255,.95)';
    for (const i of order) {
      const n = nodes[i]; const r = R(i); const c = col[i]; const x = P.x[i], y = P.y[i];
      ctx.globalAlpha = (isDim(i) ? 0.2 : n.ghost ? 0.6 : 1) * Math.max(0.4, zfade(P.z[i]));
      if (n.hub) {
        ctx.fillStyle = rgba(c, dark ? 0.2 : 0.16); ctx.strokeStyle = rgba(c, 1); ctx.lineWidth = 1.7;
        ctx.beginPath(); ctx.arc(x, y, r, 0, 6.283); ctx.fill(); ctx.stroke();
        ctx.fillStyle = rgba(c, 1); ctx.beginPath(); ctx.arc(x, y, Math.max(1.8, r * 0.34), 0, 6.283); ctx.fill();
        if (n.id === 'hub:neva') { ctx.strokeStyle = rgba(c, 0.45); ctx.lineWidth = 1; ctx.setLineDash([3, 5]); ctx.lineDashOffset = reduce ? 0 : -now / 90; ctx.beginPath(); ctx.arc(x, y, r * 1.6, 0, 6.283); ctx.stroke(); ctx.setLineDash([]); }
      } else if (n.tag) {
        const d = Math.max(2.6, r * 1.05); ctx.fillStyle = rgba(c, 0.9); ctx.beginPath(); ctx.moveTo(x, y - d); ctx.lineTo(x + d, y); ctx.lineTo(x, y + d); ctx.lineTo(x - d, y); ctx.closePath(); ctx.fill();
      } else if (n.ghost) {
        ctx.strokeStyle = rgba(c, 1); ctx.lineWidth = 1.2; ctx.setLineDash([2.5, 2.5]); ctx.beginPath(); ctx.arc(x, y, r, 0, 6.283); ctx.stroke(); ctx.setLineDash([]);
      } else {
        ctx.fillStyle = rgba(c, 1); ctx.strokeStyle = ring; ctx.lineWidth = 1.6;
        ctx.beginPath(); ctx.arc(x, y, r, 0, 6.283); ctx.fill(); ctx.stroke();
      }
      if (match(i) || i === sel || i === hover) {
        ctx.globalAlpha = 1; ctx.strokeStyle = rgba(accent, 1); ctx.lineWidth = 1.8;
        ctx.beginPath(); ctx.arc(x, y, r + 4 + (i === sel && !reduce ? 1.5 + Math.sin(now / 240) * 1.5 : 0), 0, 6.283); ctx.stroke();
      }
    }
    ctx.globalAlpha = 1;

    // label kaca, tanpa tabrakan
    if (opt.labels) {
      ctx.font = '12px ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif'; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
      const cand = [];
      for (const i of order) { const n = nodes[i]; const pr = i === sel ? 0 : i === hover ? 1 : match(i) ? 2 : n.hub ? 3 : focus >= 0 && near.has(i) ? 4 : cam.dist < 520 && n.degree > 3 ? 5 : 9; if (pr < 9 && !(n.tag && pr > 4)) cand.push([pr, i]); }
      cand.sort((a, b) => a[0] - b[0] || P.z[a[1]] - P.z[b[1]]);
      const rects = []; const free = (x, y, w, hh) => { for (const r of rects) if (x < r[0] + r[2] && x + w > r[0] && y < r[1] + r[3] && y + hh > r[1]) return false; return true; };
      let shown = 0;
      for (const [pr, i] of cand) {
        if (shown >= 52) break; const n = nodes[i]; const r = R(i); const hubby = n.hub;
        ctx.font = `${hubby || pr === 0 ? 600 : 400} 12px ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif`;
        const tw = ctx.measureText(n.label).width; const dotW = hubby ? 0 : 12; const w = tw + 16 + dotW; const hh = 22;
        const x = P.x[i] - w / 2, y = P.y[i] - r - hh - 6;
        if (pr > 1 && !free(x, y, w, hh)) continue; rects.push([x, y, w, hh]); shown++;
        const selNode = i === sel;
        ctx.globalAlpha = pr >= 3 && focus >= 0 && !near.has(i) ? 0.5 : 1;
        ctx.fillStyle = selNode ? rgba(accent, 1) : dark ? 'rgba(24,31,30,.86)' : 'rgba(255,255,255,.9)';
        ctx.strokeStyle = selNode ? rgba(accent, 1) : dark ? 'rgba(255,255,255,.16)' : 'rgba(46,107,106,.24)'; ctx.lineWidth = 1;
        ctx.beginPath(); if (ctx.roundRect) ctx.roundRect(x, y, w, hh, 11); else ctx.rect(x, y, w, hh); ctx.fill(); ctx.stroke();
        if (!hubby) { ctx.fillStyle = selNode ? '#fff' : rgba(col[i], 1); ctx.beginPath(); ctx.arc(x + 11, y + hh / 2, 3, 0, 6.283); ctx.fill(); }
        ctx.fillStyle = selNode ? (dark ? '#10201d' : '#fff') : dark ? '#ECE9E1' : '#26332F'; ctx.fillText(n.label, x + 8 + dotW, y + hh / 2 + 0.5);
      }
      ctx.globalAlpha = 1;
    }
  }

  // ---------- interaksi ----------
  let drag = false; let moved = 0; let last = null; const ptrs = new Map(); let pinch = 0;
  const hit = (mx, my) => { let best = -1, bd = 1e9; for (const i of order) { const r = Math.max(8, rad[i] * P.s[i] * 0.8 + 4); const d = Math.hypot(P.x[i] - mx, P.y[i] - my); if (d < r + 3 && P.z[i] < bd) { bd = P.z[i]; best = i; } } return best; };
  const local = (e) => { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  const touch = () => { cam.idle = 240; autofit = false; };
  canvas.addEventListener('pointerdown', (e) => { canvas.setPointerCapture(e.pointerId); ptrs.set(e.pointerId, local(e)); drag = true; moved = 0; last = local(e); canvas.classList.add('drag'); touch(); cam.vy = cam.vp = 0; if (ptrs.size === 2) { const [a, b] = [...ptrs.values()]; pinch = Math.hypot(a[0] - b[0], a[1] - b[1]); } });
  canvas.addEventListener('pointermove', (e) => {
    const p = local(e);
    if (ptrs.has(e.pointerId)) ptrs.set(e.pointerId, p);
    if (ptrs.size === 2) { const [a, b] = [...ptrs.values()]; const d = Math.hypot(a[0] - b[0], a[1] - b[1]); if (pinch) cam.dist = clamp(cam.dist * pinch / d, 120, 4000); pinch = d; moved = 99; return; }
    if (drag && last) {
      const dx = p[0] - last[0], dy = p[1] - last[1]; moved += Math.abs(dx) + Math.abs(dy); last = p; touch(); cam.goal = null;
      if (e.shiftKey || e.buttons === 2) { const k = cam.dist / 880; const cy = Math.cos(cam.yaw), sy = Math.sin(cam.yaw); cam.tx -= (dx * cy) * k; cam.tz -= (dx * sy) * k; cam.ty -= dy * k; }
      else { cam.yaw += dx * 0.006; cam.pitch = clamp(cam.pitch + dy * 0.006, -1.45, 1.45); cam.vy = dx * 0.006; cam.vp = dy * 0.006; }
    } else { const i = hit(p[0], p[1]); if (i !== hover) { hover = i; canvas.style.cursor = i >= 0 ? 'pointer' : ''; } }
  });
  const up = (e) => { ptrs.delete(e.pointerId); if (!ptrs.size) pinch = 0; if (drag && moved < 5 && ptrs.size === 0 && e.type === 'pointerup') { const [x, y] = local(e); const i = hit(x, y); if (i >= 0) select(i); else if (sel >= 0) closeSide(); cam.vy = cam.vp = 0; } if (!ptrs.size) { drag = false; canvas.classList.remove('drag'); } };
  canvas.addEventListener('pointerup', up); canvas.addEventListener('pointercancel', up);
  canvas.addEventListener('pointerleave', () => { if (!drag) hover = -1; });
  canvas.addEventListener('contextmenu', (e) => e.preventDefault());
  canvas.addEventListener('dblclick', (e) => { const [x, y] = local(e); const i = hit(x, y); if (i >= 0) { select(i); flyTo(i); } });
  canvas.addEventListener('wheel', (e) => { e.preventDefault(); cam.dist = clamp(cam.dist * Math.exp(e.deltaY * 0.0012), 120, 4000); touch(); cam.goal = null; }, { passive: false });
  const flyTo = (i) => { autofit = false; cam.goal = { x: pos[i * 3], y: pos[i * 3 + 1], z: pos[i * 3 + 2], d: Math.min(cam.dist, 340) }; };
  function focusMatch() {
    if (!query) return; const i = nodes.findIndex((n, k) => !n.hub && vis[k] && n.label.toLowerCase().includes(query));
    if (i >= 0) { select(i); if (view === 'graf') flyTo(i); } else toast('Tidak ada simpul yang cocok.');
  }
  const onKey = (e) => {
    const t = e.target; const typing = t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable);
    if (e.key === '/' && !typing && !e.ctrlKey && !e.metaKey) { e.preventDefault(); search.focus(); search.select(); }
    else if (e.key === 'Escape' && !typing && sel >= 0) closeSide();
  };
  document.addEventListener('keydown', onKey);

  // ---------- panel detail ----------
  function closeSide() { sel = -1; side.hidden = true; side.replaceChildren(); hint.classList.remove('hide'); listEl.querySelectorAll('.kn-card.sel').forEach((el) => el.classList.remove('sel')); }
  async function select(i) {
    sel = i; const n = nodes[i]; const c = tone(colorOf(n)); heat(0.15); hint.classList.add('hide');
    listEl.querySelectorAll('.kn-card').forEach((el) => el.classList.toggle('sel', Number(el.dataset.i) === i));
    const nb = adj[i].filter(([j, ei]) => (vis[j] && edges[ei].kind !== 'folder') || (n.hub && vis[j])).slice(0, 40);
    const snip = h('p', { class: 'kn-snip' }, n.snippet || (n.hub ? 'Simpul pusat: mengelompokkan semua catatan pada jenis ini.' : ''));
    const list = nb.length ? h('div', { class: 'kn-nbs' }, nb.map(([j, ei]) => h('button', { class: 'kn-nb', style: { '--c': rgba(tone(colorOf(nodes[j])), 1) }, onclick: () => { select(j); if (view === 'graf') flyTo(j); } }, h('i'), h('span', {}, nodes[j].label), edges[ei].label ? h('em', {}, edges[ei].label) : null))) : h('p', { class: 'kn-muted' }, 'Belum ada tautan. Tulis [[nama catatan]] di dalam catatan agar terhubung.');
    const btn = (ic, label, run, pri) => h('button', { class: `btn sm ${pri ? 'pri' : ''}`, onclick: run }, icon(ic), label);
    const acts = h('div', { class: 'kn-actions' });
    if (n.chatId) acts.append(btn('chat', 'Buka percakapan', () => { location.hash = `#/c/${n.chatId}`; }, true));
    if (n.rel) acts.append(btn('ext', 'Obsidian', () => post('/api/vault/open-obsidian', { rel: n.rel }).catch((e) => toast(e.message, 'err')), !n.chatId), btn('copy', 'Salin [[tautan]]', () => navigator.clipboard?.writeText(`[[${n.rel.replace(/\.md$/, '')}]]`).then(() => toast('Tautan disalin', 'ok'))));
    if (view === 'graf') acts.append(btn('target', 'Fokus', () => flyTo(i)));
    const meta = [n.mtime ? new Date(n.mtime).toLocaleString('id-ID', { dateStyle: 'medium', timeStyle: 'short' }) : null, n.size ? bytes(n.size) : null].filter(Boolean).join(' · ');
    side.replaceChildren(
      h('div', { class: 'kn-side-top', style: { '--c': rgba(c, 1) } }, h('span', { class: 'kn-chip' }, h('i'), types[n.type]?.label || n.type), h('button', { class: 'kn-ib', 'aria-label': 'Tutup detail', title: 'Tutup (Esc)', onclick: closeSide }, icon('x'))),
      h('h2', {}, n.label), meta ? h('div', { class: 'kn-meta' }, meta) : null, n.rel ? h('div', { class: 'kn-path' }, n.rel) : null, n.file ? h('div', { class: 'kn-path' }, `sumber: ${n.file}`) : null,
      n.tags?.length ? h('div', { class: 'kn-tags' }, n.tags.map((t) => h('span', {}, `#${t}`))) : null,
      snip, acts, h('h4', {}, `Terhubung`, h('b', {}, nb.length)), list);
    side.hidden = false; side.scrollTop = 0;
    if (n.rel && !n.hub) { try { const r = await get(`/api/vault/note?rel=${encodeURIComponent(n.rel)}`); if (sel === i) snip.textContent = r.text.replace(/^---[\s\S]*?---\s*/, '').replace(/[>*_`]/g, '').slice(0, 1200); } catch {} }
  }

  // ---------- data ----------
  async function load(force) {
    try { const d = await get('/api/vault/graph'); build(d); if (!d.nodes.length || d.stats.notes === 0) empty(); else clearEmpty(); } catch (e) { toast(e.message, 'err'); }
    if (force) toast('Graf dimuat ulang', 'ok');
  }
  let emptyEl = null;
  const empty = () => { clearEmpty(); emptyEl = h('div', { class: 'kn-empty' }, h('div', { class: 'kn-empty-c' }, icon('graph'), h('b', {}, 'Vault masih kosong'), h('span', {}, 'Mulai percakapan atau simpan catatan; simpul pertama akan tumbuh di sini.'), h('button', { class: 'btn pri sm', onclick: () => { location.hash = '#/baru'; } }, icon('plus'), 'Percakapan baru'))); body.append(emptyEl); };
  const clearEmpty = () => { emptyEl?.remove(); emptyEl = null; };

  // ---------- graphify ----------
  let gstate = null;
  async function drawGfy() {
    let v; try { v = await get('/api/vault/status'); } catch { return; }
    const g = v.graphify; gstate = g; const busy = g.phase === 'installing' || g.phase === 'building';
    const state = busy ? 'busy' : g.error ? 'err' : g.built ? 'ok' : 'idle';
    const modeBtn = (k, l, t) => h('button', { class: v.mode === k ? 'on' : '', title: t, 'aria-pressed': String(v.mode === k), onclick: async () => { try { await put('/api/vault/settings', { graphifyMode: k }); } catch (e) { toast(e.message, 'err'); } drawGfy(); } }, l);
    const auto = h('label', { class: 'kn-switch', title: 'Bangun graf otomatis setelah percakapan selesai' }, h('input', { type: 'checkbox', checked: v.auto, onchange: (e) => put('/api/vault/settings', { autoGraphify: e.target.checked }).catch((er) => toast(er.message, 'err')) }), h('i'), h('span', {}, 'Otomatis'));
    const built = g.built ? `Dibangun ${ago(new Date(g.built.at).getTime())} · ${g.built.nodes} simpul, ${g.built.links} hubungan` : 'Belum pernah dibangun';
    const where = g.installed ? (g.source === 'neva' ? 'dipasang NeVa' : g.source === 'custom' ? 'path khusus' : 'dari PATH') : 'belum terpasang';
    gfy.className = `kn-gfy ${state}`;
    gfy.replaceChildren(
      h('div', { class: 'kn-gfy-row' },
        h('span', { class: 'kn-gfy-ic' }, icon('spark')),
        h('div', { class: 'kn-gfy-t' }, h('b', {}, 'graphify', h('span', { class: 'tag' }, where)), h('span', {}, busy ? `${g.what || 'Bekerja'}…` : g.error ? `Gagal: ${g.error}` : built)),
        h('span', { class: 'kn-grow' }),
        !g.installed
          ? h('button', { class: 'btn sm pri', disabled: busy || !g.canInstall, title: g.canInstall ? '' : 'Python 3.10+ tidak ditemukan', onclick: () => post('/api/graphify/install').catch((e) => toast(e.message, 'err')) }, icon('download'), g.canInstall ? 'Pasang graphify' : 'Butuh Python 3.10+')
          : [h('div', { class: 'kn-seg sm', role: 'group', 'aria-label': 'Mode graphify' }, modeBtn('llm', 'Semantik', 'Model NeVa membaca catatan'), modeBtn('kode', 'Kode', 'Hanya kode, tanpa LLM')), auto,
            h('button', { class: 'btn sm pri', disabled: busy, onclick: () => post('/api/graphify/build', {}).catch((e) => toast(e.message, 'err')) }, icon('graph'), 'Bangun graf')],
        busy ? h('button', { class: 'btn sm', onclick: () => post('/api/graphify/cancel') }, 'Batal') : null),
      busy ? h('div', { class: 'kn-bar' }, h('i')) : null,
      (busy || g.error) && g.tail?.length ? h('pre', {}, g.tail.join('\n')) : null);
  }
  drawGfy();
  es = new EventSource('/api/events');
  es.addEventListener('graphify', (e) => { const j = JSON.parse(e.data); const was = gstate?.phase; drawGfy(); if (was && was !== 'idle' && j.phase === 'idle') load(); });

  // ---------- ukuran & mulai ----------
  const resize = () => { const r = stage.getBoundingClientRect(); dpr = Math.min(2, window.devicePixelRatio || 1); W = Math.max(1, r.width); H = Math.max(1, r.height); canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr); };
  ro = new ResizeObserver(() => { if (!stage.hidden) resize(); }); ro.observe(stage); resize(); readTheme();
  load(false); raf = requestAnimationFrame(frame);
  // untuk uji otomatis
  canvas.__nv = { get nodes() { return nodes; }, select, get cam() { return cam; }, setView };
  return () => { alive = false; cancelAnimationFrame(raf); ro?.disconnect(); es?.close(); themeObs.disconnect(); mq.removeEventListener('change', readTheme); document.removeEventListener('keydown', onKey); };
}
