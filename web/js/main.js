import { h, icon, markSvg, brandLockup, toast, groupLabel, debounce, bytes, eta, confirmBox } from './util.js';
import { get, post, del } from './api.js';
import { S, on, emit, activeModel } from './store.js';
import { mountChat, teardown as teardownChat } from './chat.js';
import { mountModels, jobProgress, refresh } from './models.js';
import { mountExt } from './ext.js';
import { mountSettings } from './settings.js';
import { mountDashboard } from './dashboard.js';
import { mountNeuron } from './neuron.js';
import { mountToken } from './token.js';
import { runSetup } from './setup.js';
import { runEngineSetup } from './detect-setup.js';
import { runProvision } from './provision.js';
import { applyLook, toggleTheme, isDark } from './look.js';
import { toggleSidebar } from './sidebar.js';
import { startLanGuard } from './lan-screen.js';
import './scenes.js';
import './controls.js';
applyLook();

const main = document.getElementById('main');
const side = document.getElementById('sidebar');
let cleanup = null;
let searchQ = '';

// ---------- animasi pembuka ----------
const splash = document.getElementById('splash');
const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const splashStart = performance.now();
const MIN_SPLASH = reduce ? 900 : 3000;
let splashDone = false;
async function endSplash() {
  if (splashDone) return; splashDone = true;
  const wait = Math.max(0, MIN_SPLASH - (performance.now() - splashStart));
  await new Promise((r) => setTimeout(r, wait));
  document.getElementById('app').hidden = false;
  splash.classList.add('out');
  setTimeout(() => splash.remove(), 700);
}
splash.addEventListener('click', () => { if (performance.now() - splashStart > 1200) { splash.classList.add('out'); document.getElementById('app').hidden = false; splashDone = true; setTimeout(() => splash.remove(), 700); } });

// ---------- boot ----------
async function boot() {
  try {
    S.state = await get('/api/state');
    if (S.state.needsSetup) { splash.classList.add('out'); document.getElementById('app').hidden = false; await runSetup(S.state); S.state = await get('/api/state'); }
    if (S.state.needsProvision) { splash.classList.add('out'); document.getElementById('app').hidden = false; await runProvision(S.state); S.state = await get('/api/state'); }
    splash.classList.add('out'); document.getElementById('app').hidden = false; await runEngineSetup();
  } catch (e) {
    splash.querySelector('.splash-bar').replaceWith(h('p', { style: { color: '#B4452F', textAlign: 'center', maxWidth: '30rem', margin: '20px 0 0', font: '14px system-ui' } }, e.status === 401 ? 'Akses ditolak. Buka NeVa lewat aplikasi atau tautan lengkap dari terminal.' : `Tidak bisa terhubung ke server NeVa: ${e.message}`));
    return;
  }
  S.chats = await get('/api/chats');
  listenGlobal();
  startLanGuard();
  on('chats', async () => { S.chats = await get('/api/chats'); drawSidebar(); emit('chatlist'); });
  on('state', () => drawSidebar());
  on('runmark', () => drawList());
  on('job', (j) => {
    const i = S.state.jobs.findIndex((x) => x.id === j.id);
    if (i >= 0) S.state.jobs[i] = j; else S.state.jobs.unshift(j);
    if (j.state === 'ready' && !j._toasted) { if (j.kind === 'uninstall') toast(j.locked?.length ? j.note : j.savedTo ? `${j.name} dihapus; GGUF disimpan` : `${j.name} dihapus`, j.locked?.length ? 'err' : 'ok'); else if (j.kind === 'extract') toast(`${j.name} diekstrak menjadi .gguf`, 'ok'); else toast(`${j.name} siap dipakai`, 'ok'); refresh(); }
    if (j.state === 'canceled' && !j.modelId) refresh(); // batal = dianggap tak pernah ada: daftar model ikut diperbarui
    if (j.state === 'error' && !j.installed) toast(`${j.name}: ${j.error}`, 'err');
    drawSidebar(true);
  });
  window.addEventListener('hashchange', route);
  drawSidebar();
  route();
  await endSplash();
  const up = S.state.upgrade;
  if (up && !sessionStorage.getItem('neva-rombak')) {
    sessionStorage.setItem('neva-rombak', '1');
    toast(`NeVa ${up.to}: ${up.done.length} hal dirapikan, ${bytes(up.freed)} dibebaskan. Rinciannya di folder log (rombak-versi.log).`, 'ok');
  }
}

function listenGlobal() {
  const es = new EventSource('/api/events');
  es.addEventListener('job', (e) => emit('job', JSON.parse(e.data)));
  es.addEventListener('engine', (e) => { const d = JSON.parse(e.data); Object.assign(S.state.engine, d); emit('engine', d); emit('state'); });
  es.addEventListener('resources', (e) => { const d = JSON.parse(e.data); toast(d.message, d.level === 'err' ? 'err' : d.level === 'warn' ? 'warn' : ''); });
  es.addEventListener('mcp', (e) => { S.state.mcp = JSON.parse(e.data); });
}

// ---------- router ----------
function route() {
  const hash = location.hash.replace(/^#\/?/, '');
  const [a, b] = hash.split('/');
  window.dispatchEvent(new Event('neva-route'));
  cleanup?.(); cleanup = null; teardownChat();
  document.body.classList.remove('sb-open');
  if (a === 'model') { S.route = { page: 'model', sub: b || 'terpasang' }; cleanup = mountModels(main, S.route.sub); }
  else if (a === 'token') { S.route = { page: 'token' }; cleanup = mountToken(main); }
  else if (a === 'pengetahuan') { S.route = { page: 'pengetahuan' }; cleanup = mountNeuron(main); }
  else if (a === 'ekstensi') { S.route = { page: 'ekstensi', sub: b || 'skill' }; cleanup = mountExt(main, S.route.sub); }
  else if (a === 'pengaturan') { S.route = { page: 'pengaturan', sub: b || 'umum' }; cleanup = mountSettings(main, S.route.sub); }
  else if (a === 'c' && b) { S.route = { page: 'chat', id: b }; cleanup = mountChat(main, b); }
  else if (a === 'baru') { S.route = { page: 'chat', id: null }; cleanup = mountChat(main, null); }
  else { S.route = { page: 'beranda' }; cleanup = mountDashboard(main); }
  document.documentElement.dataset.page = S.route.page; // dipakai CSS untuk menyembunyikan elemen global di halaman tertentu
  drawSidebar();
}

// ---------- sidebar ----------
let listEl = null;
const SB_KEY = 'neva.sb2';
const closedSecs = () => { try { const v = localStorage.getItem(SB_KEY); return new Set(v == null ? [] : JSON.parse(v)); } catch { return new Set(); } };
const toggleSec = (k) => { const c = closedSecs(); c.has(k) ? c.delete(k) : c.add(k); try { localStorage.setItem(SB_KEY, JSON.stringify([...c])); } catch {} };
const activeJobStates = ['queued', 'downloading', 'verifying', 'preparing', 'loading'];

function drawSidebar(onlyFoot) {
  if (onlyFoot && listEl) { drawFoot(); return; }
  const keep = side.querySelector('.sb-scroll')?.scrollTop || 0;
  const r = S.route;
  const st = S.state; const skills = st.skills || []; const mcp = st.mcp || [];
  const jobs = st.jobs.filter((j) => activeJobStates.includes(j.state)).length;
  const go = (hash) => () => { location.hash = hash; };
  // Sidebar hanya memuat intinya. Sub-halaman (Skill/MCP/Konektor, tab Pengaturan) ada di tab halamannya sendiri.
  const NAV = [
    ['beranda', 'home', 'Beranda', go('#/')],
    ['model', 'box', 'Model', go('#/model'), jobs ? `${jobs} unduh` : st.models.length],
    ['token', 'coin', 'Token', go('#/token')],
    ['pengetahuan', 'graph', 'Pengetahuan', go('#/pengetahuan')],
    ['ekstensi', 'bolt', 'Ekstensi', go('#/ekstensi/skill')],
    ['pengaturan', 'gear', 'Pengaturan', go('#/pengaturan/umum')],
  ];
  const curKey = r.page;
  const closed = closedSecs();
  const sec = (key, label, body, right) => {
    const shut = closed.has(key);
    const wrap = h('section', { class: `sec ${shut ? 'shut' : ''}` });
    wrap.append(h('button', { class: 'sec-h', 'aria-expanded': !shut, onclick: () => { toggleSec(key); wrap.classList.toggle('shut'); wrap.querySelector('.sec-h').setAttribute('aria-expanded', !wrap.classList.contains('shut')); } }, icon('chevd'), h('span', {}, label), right ? h('em', {}, right) : null), h('div', { class: 'sec-b' }, body));
    return wrap;
  };
  const item = ([k, ic, label, run, n]) => h('button', { class: `item ${curKey === k ? 'on' : ''}`, 'aria-current': curKey === k ? 'page' : null, onclick: run }, icon(ic), h('span', { class: 'lb' }, label), n != null && n !== '' ? h('span', { class: 'cnt' }, n) : null);
  const q = h('input', { placeholder: 'Cari percakapan', id: 'sb-search', value: searchQ, oninput: debounce(async (e) => { searchQ = e.target.value; await drawList(); }, 200) });
  listEl = h('div', { class: 'chatlist' });
  side.replaceChildren(
    h('div', { class: 'sb-top' },
      h('div', { class: 'brand' }, brandLockup(), h('button', { class: 'ic-btn sb-toggle', title: 'Tutup sidebar (Ctrl B)', 'aria-label': 'Tutup sidebar', 'aria-expanded': 'true', onclick: toggleSidebar }, icon('panel'))),
      h('button', { class: 'newchat', onclick: () => { if (location.hash === '#/baru') route(); else location.hash = '#/baru'; } }, icon('plus'), 'Percakapan baru'),
      h('div', { class: 'sb-search' }, icon('search'), q, h('kbd', {}, 'Ctrl K'))),
    h('div', { class: 'sb-scroll' },
      h('nav', { class: 'sb-nav' }, ...NAV.map(item)),
      sec('chat', 'Percakapan', listEl, S.chats.length || null)),
    h('div', { class: 'sb-foot', id: 'sb-foot' }));
  side.querySelector('.sb-scroll').scrollTop = keep;
  drawList(); drawFoot();
}

async function drawList() {
  if (!listEl) return;
  let items = S.chats.map((c) => ({ ...c, snippet: null }));
  if (searchQ.trim()) { try { items = (await get(`/api/search?q=${encodeURIComponent(searchQ)}`)).map((c) => ({ ...c, id: c.id })); } catch {} }
  listEl.replaceChildren();
  if (!items.length) { listEl.append(h('div', { class: 'muted small', style: { padding: '14px 12px' } }, searchQ ? 'Tidak ada hasil.' : 'Belum ada percakapan.')); return; }
  let last = '';
  const runIds = S.running;
  for (const c of items) {
    const g = c.pinned ? 'Disematkan' : groupLabel(c.updatedAt);
    if (g !== last && !searchQ) { listEl.append(h('div', { class: 'grp' }, g)); last = g; }
    listEl.append(h('div', { class: `chat-item ${S.route.id === c.id ? 'active' : ''}`, title: c.snippet || c.title, onclick: () => { location.hash = `#/c/${c.id}`; } },
      c.pending || runIds.has(c.id) ? h('span', { class: 'dot' }) : null, h('span', { class: 't' }, c.title),
      h('button', { class: 'x', title: 'Hapus', onclick: async (e) => { e.stopPropagation(); if (!(await confirmBox(`Hapus “${c.title}”?`, 'Percakapan dihapus permanen.'))) return; await del(`/api/chats/${c.id}`); S.chats = await get('/api/chats'); if (S.route.id === c.id) location.hash = '#/'; else drawList(); } }, icon('x'))));
  }
}

function drawFoot() {
  const foot = document.getElementById('sb-foot'); if (!foot) return;
  const jobs = S.state.jobs.filter((j) => activeJobStates.includes(j.state));
  foot.replaceChildren();
  const j = jobs[0];
  if (j) {
    const p = jobProgress(j);
    foot.append(h('div', { class: 'dl-mini', onclick: () => { location.hash = '#/model'; } }, h('b', {}, `${j.name}`), h('div', { class: `bar ${p == null ? 'indet' : ''}` }, h('i', { style: { width: `${Math.round((p || 0) * 100)}%` } })),
      h('span', { class: 'muted' }, j.state === 'downloading' ? `${bytes(j.speed)}/dtk · ${eta(j.eta)}` : j.note || j.state)));
  }
  const m = activeModel();
  const themeBtn = h('button', { class: 'ic-btn', title: 'Ganti tema', 'aria-label': 'Ganti tema', onclick: () => { toggleTheme(); drawFoot(); } }, icon(isDark() ? 'sun' : 'moon'));
  foot.append(h('div', { class: 'foot-row' }, h('i', { class: `led ${m?.loaded ? 'on' : ''}` }), h('span', { class: 'fm', title: m?.name || '' }, m ? m.name : 'Belum ada model'), themeBtn));
}

document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'b') { e.preventDefault(); toggleSidebar(); }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); if (document.documentElement.classList.contains('sb-collapsed')) toggleSidebar(); document.getElementById('sb-search')?.focus(); }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'o') { e.preventDefault(); location.hash = '#/baru'; }
});

boot();
