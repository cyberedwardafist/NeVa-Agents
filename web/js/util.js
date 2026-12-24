// Helper kecil: pembuat DOM, ikon, format.
const SVGNS = 'http://www.w3.org/2000/svg';
// append/replaceChildren bawaan mengubah null menjadi teks "null" — saring dulu.
for (const m of ['append', 'prepend', 'replaceChildren']) {
  const orig = Element.prototype[m];
  Element.prototype[m] = function (...a) { return orig.apply(this, a.filter((x) => x != null && x !== false)); };
}
export function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'html') el.innerHTML = v;
    else if (k === 'style' && typeof v === 'object') { for (const [sk, sv] of Object.entries(v)) { if (sk.startsWith('--')) el.style.setProperty(sk, sv); else el.style[sk] = sv; } }
    else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
    else if (k === 'value') el.value = v;
    else if (k in el && k !== 'list' && typeof v !== 'string') el[k] = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid == null || kid === false) continue;
    el.append(kid.nodeType ? kid : document.createTextNode(String(kid)));
  }
  return el;
}

const P = {
  expand: 'M4 9V4h5M20 15v5h-5M4 4l6 6M20 20l-6-6', back: 'M15 6l-6 6 6 6',
  plus: 'M12 5v14M5 12h14', send: 'M12 19V5M5 12l7-7 7 7', stop: 'M7 7h10v10H7z', chat: 'M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z',
  box: 'M21 8l-9-5-9 5v8l9 5 9-5zM3 8l9 5 9-5M12 13v8', puzzle: 'M10 4a2 2 0 1 1 4 0v1h4v4h1a2 2 0 1 1 0 4h-1v4h-4v-1a2 2 0 1 0-4 0v1H6v-4H5a2 2 0 1 1 0-4h1V5h4z',
  gear: 'M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h0a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5h0a1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v0a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z',
  folder: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z', clip: 'M21 11l-9 9a6 6 0 0 1-8.5-8.5l9-9a4 4 0 0 1 5.7 5.7l-9 9a2 2 0 0 1-2.8-2.8l8.5-8.5',
  trash: 'M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3', pause: 'M8 5v14M16 5v14', play: 'M7 4l13 8-13 8z', x: 'M6 6l12 12M18 6L6 18', check: 'M5 12l5 5 9-10',
  chev: 'M9 6l6 6-6 6', chevd: 'M6 9l6 6 6-6', copy: 'M9 9h10v10H9zM5 15V5h10', term: 'M4 5h16v14H4zM8 10l3 2-3 2M13 15h3', file: 'M6 3h8l5 5v13H6zM14 3v5h5',
  search: 'M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM21 21l-5-5', globe: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18', download: 'M12 4v11M7 11l5 5 5-5M5 20h14',
  refresh: 'M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7', shield: 'M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z', eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z',
  brain: 'M9 18h6M10 21h4M12 3a6 6 0 0 0-4 10.5c.7.7 1 1.5 1 2.5h6c0-1 .3-1.8 1-2.5A6 6 0 0 0 12 3z',
  menu: 'M4 7h16M4 12h16M4 17h16', panel: 'M4 5h16v14H4zM9 5v14', cursor: 'M5 3l14 8-6 2-2 6z', image: 'M4 5h16v14H4zM8 10a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4 17l5-5 4 4 3-3 4 4', bolt: 'M13 3L5 14h6l-1 7 8-11h-6z',
  warn: 'M12 4l9 16H3zM12 10v4M12 17v.5', edit: 'M4 20h4L19 9l-4-4L4 16zM14 6l4 4', retry: 'M4 4v6h6M4.5 10A8 8 0 1 1 6 17', dl: 'M12 3v12M7 11l5 5 5-5M4 21h16', link: 'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3A4 4 0 0 0 10 18.7l1-1',
  nvtalk: 'M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4',
  nvmicoff: 'M3 3l18 18M9 9v2a3 3 0 0 0 4.500 2.600M15 9.500V6a3 3 0 0 0-5.700-1.300M6 11a6 6 0 0 0 9.500 4.900M18 11a6 6 0 0 1-.300 1.900M12 17v4M9 21h6',
  mic: 'M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3zM6 11a6 6 0 0 0 12 0M12 17v4M9 21h6',
  micoff: 'M3 3l18 18M9 9v2a3 3 0 0 0 5 2.2M15 9.3V6a3 3 0 0 0-5.7-1.3M6 11a6 6 0 0 0 9.5 4.9M12 17v4M9 21h6',
  cam: 'M3 7h11a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H3zM16 11l5-3v8l-5-3',
  camoff: 'M3 3l18 18M7 7H3v10h11M16 12v-3a2 2 0 0 0-2-2h-1M16 11l5-3v8l-3-1.8',
  screen: 'M3 5h18v11H3zM8 20h8M12 16v4',
  flip: 'M4 12a8 8 0 0 1 13.7-5.6L20 8.6M20 4v4.6h-4.6M20 12a8 8 0 0 1-13.7 5.6L4 15.4M4 20v-4.6h4.6',
  scan: 'M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3M8 12h8',
  voice: 'M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4',
  live: 'M3 7h11a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H3zM16 11l5-3v8l-5-3M6 11h.01',
  island: 'M4 9h16a3 3 0 0 1 0 6H4a3 3 0 0 1 0-6zM9 12h6',
  api: 'M7.5 18a4.5 4.5 0 0 1-.7-8.95A6 6 0 0 1 18.2 10 4 4 0 0 1 17.5 18zM9.5 14.5l1.7-1.7-1.7-1.7M13.5 14.5h2',
  cpp: 'M8.5 4C6.5 4 5.5 5 5.5 7v2c0 1.5-.8 3-2.5 3 1.7 0 2.5 1.5 2.5 3v2c0 2 1 3 3 3M15.5 4c2 0 3 1 3 3v2c0 1.5.8 3 2.5 3-1.7 0-2.5 1.5-2.5 3v2c0 2-1 3-3 3M12 9.5v5M9.5 12h5',
  ollama: 'M8 9V4.8a1.4 1.4 0 0 1 2.8 0V8M13.2 8V4.8a1.4 1.4 0 0 1 2.8 0V9M6 13a6 6 0 0 1 12 0v3a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4zM9.5 12.5h.01M14.5 12.5h.01M10.5 16.2c.9.6 2.1.6 3 0',
  chip: 'M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4',
  stack: 'M12 3l9 5-9 5-9-5zM3 13l9 5 9-5M3 17.5l9 5 9-5',
  home: 'M4 11l8-7 8 7v9H4zM10 20v-6h4v6', sliders: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4',
  moon: 'M20 14A8 8 0 1 1 10 4a6.5 6.5 0 0 0 10 10z', palette: 'M12 3a9 9 0 1 0 0 18c1.3 0 2-.9 2-1.9 0-.5-.2-.9-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1 .8-1.8 1.8-1.8H17a4 4 0 0 0 4-4c0-4.3-4-7.7-9-7.7zM7.5 11h.01M10 7.5h.01M14.5 7.5h.01',
  speaker: 'M4 9v6h4l5 4V5L8 9zM16.5 9a4 4 0 0 1 0 6M19 6.5a8 8 0 0 1 0 11',
  thumbup: 'M7 10v12M15 5.88 14 10h5.83a2 2 0 0 1 1.92 2.56l-2.33 8A2 2 0 0 1 17.5 22H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h2.76a2 2 0 0 0 1.79-1.11L12 2a3.13 3.13 0 0 1 3 3.88Z',
  thumbdn: 'M17 14V2M9 18.12 10 14H4.17a2 2 0 0 1-1.92-2.56l2.33-8A2 2 0 0 1 6.5 2H20a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2.76a2 2 0 0 0-1.79 1.11L12 22a3.13 3.13 0 0 1-3-3.88Z',
  ear: 'M7 9a5 5 0 0 1 10 0c0 3-3 3.5-3 6.5a2.5 2.5 0 0 1-5 0M10 9a2 2 0 0 1 4 0',
  upload: 'M12 16V5M7 9l5-5 5 5M5 20h14',
  graph: 'M7 6m-2 0a2 2 0 1 0 4 0a2 2 0 1 0-4 0M18 8m-2 0a2 2 0 1 0 4 0a2 2 0 1 0-4 0M9 18m-2 0a2 2 0 1 0 4 0a2 2 0 1 0-4 0M16.3 8.6l-6 8M8.7 7.3l7.4.4M7 8v8',
  hdd: 'M3 14h18v5H3zM3 14l3-8h12l3 8M7 16.5h.01M11 16.5h.01',
  sun: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5',
  minus: 'M5 12h14', target: 'M12 3v3M12 18v3M3 12h3M18 12h3M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z',
  list: 'M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01', tag: 'M3 12V4h8l9 9-8 8zM7.5 8h.01',
  ext: 'M14 4h6v6M20 4l-9 9M18 14v5H5V6h5', spark: 'M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM19 16v4M17 18h4',
  coin: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM8.5 12h7M12 8.5v7',
  lock: 'M7 11V8a5 5 0 0 1 10 0v3M5 11h14v9H5zM12 15v2',
  orbit: 'M12 12m-2 0a2 2 0 1 0 4 0a2 2 0 1 0-4 0M4 12c0-3 3.6-5.5 8-5.5s8 2.5 8 5.5-3.6 5.5-8 5.5S4 15 4 12z',
};
export function icon(name, cls = '') {
  const s = document.createElementNS(SVGNS, 'svg');
  s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('class', `i ${cls}`.trim());
  const p = document.createElementNS(SVGNS, 'path'); p.setAttribute('d', P[name] || P.box); s.append(p);
  return s;
}
/** Lockup merek: logo infinity NeVa + tulisan "NeVa" (ikut warna tema) dan "AGENTS" di sampingnya. */
export function brandLockup(cls = '') {
  const w = document.createElement('span'); w.className = `lockup ${cls}`.trim();
  w.setAttribute('role', 'img'); w.setAttribute('aria-label', 'NeVa Agents');
  w.innerHTML = '<img class="lk-mark" src="/assets/mark.png" alt="" draggable="false"><span class="lk-txt"><i class="lk-name"></i><span class="lk-sub">AGENTS</span></span>';
  return w;
}

export function markSvg(cls = '') {
  const i = document.createElement('img');
  i.src = '/assets/mark.png'; i.alt = ''; i.draggable = false; i.className = cls;
  return i;
}

export function bytes(n) {
  if (!Number.isFinite(n) || n <= 0) return '0 B';
  const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(n >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
}
export function eta(sec) {
  if (sec == null || !Number.isFinite(sec)) return '—';
  sec = Math.round(sec);
  if (sec < 60) return `${sec} dtk`;
  if (sec < 3600) return `${Math.floor(sec / 60)} mnt ${sec % 60} dtk`;
  return `${Math.floor(sec / 3600)} j ${Math.floor((sec % 3600) / 60)} mnt`;
}
export function ago(ts) {
  const d = (Date.now() - ts) / 1000;
  if (d < 60) return 'baru saja'; if (d < 3600) return `${Math.floor(d / 60)} mnt lalu`; if (d < 86400) return `${Math.floor(d / 3600)} jam lalu`;
  return new Date(ts).toLocaleDateString('id-ID', { day: 'numeric', month: 'short' });
}
export function groupLabel(ts) {
  const d = new Date(ts); const now = new Date();
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86400000);
  return diff <= 0 ? 'Hari ini' : diff === 1 ? 'Kemarin' : diff < 8 ? '7 hari terakhir' : diff < 31 ? '30 hari terakhir' : 'Lebih lama';
}
export const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };

export function toast(msg, kind = '') {
  const t = h('div', { class: `toast ${kind}` }, msg);
  document.getElementById('toasts').append(t);
  setTimeout(() => t.remove(), kind === 'err' || kind === 'warn' ? 8000 : 3800);
}

export function menu(anchor, items, { align = 'left', up = false } = {}) {
  document.querySelectorAll('.menu').forEach((m) => m.remove());
  const m = h('div', { class: 'menu' }), scrolls = [];
  const btn = (it) => h('button', { class: `it ${it.sel ? 'sel' : ''}`, onclick: () => { m.remove(); it.run?.(); } },
    it.icon ? icon(it.icon) : null, h('div', { style: { flex: 1, minWidth: 0 } }, h('div', {}, it.label), it.sub ? h('div', { class: 'sub' }, it.sub) : null), it.sel ? icon('check') : null);
  for (const it of items) {
    if (it === '-') { m.append(h('hr')); continue; }
    if (it.head) { m.append(h('div', { class: 'mh' }, it.head)); continue; }
    if (it.list) { const box = h('div', { class: 'mscroll' }, it.list.map(btn)); box._rows = it.rows || 6; scrolls.push(box); m.append(box); continue; }   // { list, rows }: daftar panjang, tampil `rows` baris lalu bisa digulir
    m.append(btn(it));
  }
  document.body.append(m);
  if (scrolls.length) {                                          // menu dengan daftar panjang: menu luar tidak ikut menggulir, hanya daftarnya
    m.style.maxHeight = `${window.innerHeight - 16}px`; m.style.overflow = 'visible';
    for (const box of scrolls) {
      const first = box.querySelector('.it'); if (!first || box.children.length <= box._rows) continue;
      let rows = box._rows; const fit = () => { box.style.maxHeight = `${Math.round(first.offsetHeight * (rows + 0.4))}px`; };   // +0,4 baris: tanda masih ada yang di bawah
      fit(); while (rows > 3 && m.offsetHeight > window.innerHeight - 16) { rows--; fit(); }          // layar pendek: kurangi baris tampil
      const sel = box.querySelector('.sel'); if (sel) box.scrollTop = Math.max(0, sel.offsetTop - box.clientHeight / 2 + sel.offsetHeight / 2);   // model aktif terlihat
    }
  }
  const r = anchor.getBoundingClientRect();
  const w = Math.min(340, window.innerWidth - 20);
  m.style.minWidth = `${Math.max(240, Math.min(w, r.width))}px`;
  const mh = m.offsetHeight;
  let top = up ? r.top - mh - 6 : r.bottom + 6;
  if (top < 8) top = r.bottom + 6; if (top + mh > window.innerHeight - 8) top = Math.max(8, r.top - mh - 6);
  m.style.top = `${top}px`;
  m.style[align === 'right' ? 'right' : 'left'] = align === 'right' ? `${window.innerWidth - r.right}px` : `${Math.min(r.left, window.innerWidth - m.offsetWidth - 8)}px`;
  const off = (e) => { if (!m.contains(e.target)) { m.remove(); document.removeEventListener('mousedown', off, true); document.removeEventListener('keydown', esc, true); } };
  const esc = (e) => { if (e.key === 'Escape') { e.stopPropagation(); m.remove(); document.removeEventListener('mousedown', off, true); document.removeEventListener('keydown', esc, true); anchor.focus?.(); } };
  setTimeout(() => { document.addEventListener('mousedown', off, true); document.addEventListener('keydown', esc, true); }, 0);
  m.querySelector('.it.sel, .it')?.focus();
  return m;
}

// modal() membuka layar yang menggantikan isi halaman (#main) untuk alur/form; pertanyaan singkat memakai { popup: true }, dengan panah kembali di kiri atas.
// Judul (h2) dan teks pengantar diangkat ke atas, tombol di .foot menjadi bilah tindakan di bawah. Esc / panah = tutup.
const modalStack = [];
// Pertanyaan singkat (konfirmasi, pilih tindakan) = pop-up kecil di tengah, TANPA pindah layar.
// Layar penuh hanya untuk alur panjang (pemasangan, form). Dipakai lewat modal(content, { popup: true }).
function popupModal(content, onClose) {
  const box = h('div', { class: 'modal pop', role: 'dialog', 'aria-modal': 'true' }, content);
  const scrim = h('div', { class: 'scrim', onmousedown: (e) => { if (e.target === scrim) close(); } }, box);
  let closed = false;
  const api = {};
  const close = () => {
    if (closed) return; closed = true;
    document.removeEventListener('keydown', key, true);
    const i = modalStack.indexOf(api); if (i >= 0) modalStack.splice(i, 1);
    scrim.remove();
    onClose?.();
  };
  const key = (e) => {
    if (e.key === 'Escape' && modalStack[modalStack.length - 1] === api) { e.preventDefault(); e.stopPropagation(); close(); }
  };
  document.addEventListener('keydown', key, true);
  Object.assign(api, { close, el: scrim });
  modalStack.push(api);
  document.body.append(scrim);
  box.querySelector('.foot .btn')?.focus(); // fokus awal di tombol paling aman (Batal)
  return api;
}

export function modal(content, { onClose, popup } = {}) {
  if (popup) return popupModal(content, onClose);
  const main = document.getElementById('main') || document.body;
  const hidden = [...main.children].map((c) => [c, c.style.display]); hidden.forEach(([c]) => { c.style.display = 'none'; });
  const back = h('button', { class: 'flow-back', type: 'button', title: 'Kembali', 'aria-label': 'Kembali', onclick: () => close() }, icon('back'));
  const top = h('div', { class: 'flow-top' }, back);
  const own = content.querySelector?.(':scope > h2');
  if (own) top.append(own);
  const lead = content.querySelector?.(':scope > .lead, :scope > * > .lead');
  const leadEl = own && lead && lead.parentElement === content ? lead : null;
  const foot = [...(content.querySelectorAll?.(':scope > .foot, :scope > * > .foot') || [])].pop();
  const card = h('div', { class: 'flow-card flow-modal-card' }, content);
  const view = h('div', { class: 'flow flow-takeover', role: 'dialog', 'aria-modal': 'true' }, top);
  if (leadEl) { leadEl.classList.add('flow-lead'); view.append(leadEl); }
  view.append(card);
  if (foot) { foot.classList.remove('foot'); foot.classList.add('flow-bar'); view.append(foot); }
  let closed = false;
  const api = {};
  const close = () => {
    if (closed) return; closed = true;
    document.removeEventListener('keydown', key, true);
    const i = modalStack.indexOf(api); if (i >= 0) modalStack.splice(i, 1);
    view.remove(); hidden.forEach(([c, d]) => { c.style.display = d; });
    onClose?.();
  };
  const key = (e) => {
    if (!view.isConnected) { close(); return; } // halaman diganti dari luar
    if (e.key === 'Escape' && modalStack[modalStack.length - 1] === api && !document.querySelector('.selmenu')) { e.preventDefault(); e.stopPropagation(); close(); }
  };
  document.addEventListener('keydown', key, true);
  Object.assign(api, { close, el: view });
  modalStack.push(api);
  main.append(view);
  view.scrollTop = 0;
  return api;
}

export function confirmBox(title, text, okLabel = 'Hapus', danger = true) {
  return new Promise((res) => {
    const m = modal(h('div', {}, h('h2', {}, title), h('p', { class: 'lead' }, text),
      h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => { res(false); m.close(); } }, 'Batal'), h('button', { class: `btn ${danger ? 'danger' : 'pri'}`, onclick: () => { res(true); m.close(); } }, okLabel))), { popup: true, onClose: () => res(false) });
  });
}
