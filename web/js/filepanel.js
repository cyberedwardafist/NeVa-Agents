// Panel samping untuk melihat berkas hasil kerja: Office (docx/xlsx/pptx), zip, folder, gambar, PDF, teks.
import { h, icon } from './util.js';
import { renderMd } from './md.js';
import { officeView } from './office.js';
import { modelView, odfView, notebookView, hexView } from './viewers.js';
import { extOf, kindOf, defaultView, buildTree, countFiles, normZipPath, parseCsv, fmtBytes } from './fputil.js';

const TEXT_CAP = 300000;
let P = null; // { host, el, bar, head, body, tabs, tab, cur, stack, tok }

const fsUrl = (path, extra = '') => `/api/download?path=${encodeURIComponent(path)}${extra}`;
const zipUrl = (zip, entry, cap = 5000000) => `/api/preview/zipentry?path=${encodeURIComponent(zip)}&entry=${encodeURIComponent(entry)}&cap=${cap}`;
const listUrl = (path) => `/api/preview/list?path=${encodeURIComponent(path)}`;
const srcUrl = (t) => (t.zip ? zipUrl(t.zip, t.entry) : fsUrl(t.path));
const errMsg = async (r) => (await r.json().catch(() => ({}))).error || `Gagal (${r.status})`;

async function fetchText(t, cap = TEXT_CAP) {
  const r = t.zip ? await fetch(zipUrl(t.zip, t.entry, cap)) : await fetch(fsUrl(t.path), { headers: { Range: `bytes=0-${cap - 1}` } });
  if (!r.ok) throw new Error(await errMsg(r));
  const buf = await r.arrayBuffer();
  return { text: new TextDecoder('utf-8').decode(buf), truncated: buf.byteLength >= cap, bin: new Uint8Array(buf.slice(0, 4000)).includes(0) };
}

async function fetchXml(zip, entry) {
  const r = await fetch(zipUrl(zip, entry, 8000000));
  if (!r.ok) return null;
  const doc = new DOMParser().parseFromString(await r.text(), 'application/xml');
  return doc.getElementsByTagName('parsererror').length ? null : doc;
}

const attr = (el, local) => Array.from(el.attributes).find((a) => a.localName === local)?.value;
const all = (el, ln) => Array.from(el.getElementsByTagNameNS('*', ln));
const kidsOf = (el, ln) => Array.from(el.children).filter((c) => c.localName === ln);

const FPW_KEY = 'neva.fp.w';
const rootEl = document.documentElement;

/** Lebar panel dipakai CSS (--fp-w) agar tombol tema/pet ikut bergeser ke kiri seperti ikon sampah, tidak menutupi tombol panel. */
function syncVar() {
  if (!P) { rootEl.classList.remove('fp-open'); rootEl.style.removeProperty('--fp-w'); return; }
  const solo = P.host.classList.contains('wide') || matchMedia('(max-width:900px)').matches; // panel menutupi seluruh area
  rootEl.classList.add('fp-open');
  rootEl.style.setProperty('--fp-w', solo ? '0px' : `${P.el.offsetWidth}px`);
}

export function closePanel() {
  if (!P) return;
  P.ro?.disconnect();
  P.el.remove(); P.host.classList.remove('has-panel', 'wide'); P = null;
  rootEl.classList.remove('fp-resizing');
  syncVar();
}

/** Pegangan di tepi kiri panel: seret untuk melebarkan/menyempitkan, klik dua kali = ukuran awal, panah kiri/kanan = geser 24 px. */
function addGrip(el, host) {
  const MIN = 300, CHAT_MIN = 320;
  const maxW = () => Math.max(MIN, host.clientWidth - CHAT_MIN);
  const setW = (w) => el.style.setProperty('--fpw', `${Math.round(Math.min(maxW(), Math.max(MIN, w)))}px`);
  const save = () => { try { localStorage.setItem(FPW_KEY, String(el.offsetWidth)); } catch { /* abaikan */ } };
  const grip = h('div', { class: 'fp-grip', role: 'separator', 'aria-orientation': 'vertical', tabindex: '0', title: 'Seret untuk melebarkan / menyempitkan · klik dua kali: ukuran awal' });
  let drag = false;
  grip.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || host.classList.contains('wide')) return;
    drag = true; grip.setPointerCapture(e.pointerId); rootEl.classList.add('fp-resizing'); e.preventDefault();
  });
  grip.addEventListener('pointermove', (e) => { if (drag) setW(host.getBoundingClientRect().right - e.clientX); });
  const end = () => { if (!drag) return; drag = false; rootEl.classList.remove('fp-resizing'); save(); };
  grip.addEventListener('pointerup', end); grip.addEventListener('pointercancel', end);
  grip.addEventListener('dblclick', () => { el.style.removeProperty('--fpw'); try { localStorage.removeItem(FPW_KEY); } catch { /* abaikan */ } });
  grip.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault(); setW(el.offsetWidth + (e.key === 'ArrowLeft' ? 24 : -24)); save();
  });
  el.append(grip);
  let w = 0; try { w = parseInt(localStorage.getItem(FPW_KEY) || '', 10); } catch { /* abaikan */ }
  if (w > 0) setW(w);
}

// ---------------------------------------------------------------- tab
const MAX_TABS = 8;
const keyOf = (t) => (t.zip ? `z:${t.zip}|${t.entry}` : `p:${t.path}`);
let HOME = null; // () => folder kerja percakapan; dipakai tombol "+"
export function setPanelHome(fn) { HOME = fn; }

/** t: { path, name, dir? }. Membuka berkas di tab (tab baru, atau tab yang sudah ada dimuat ulang dari disk). */
export function openTarget(host, t) {
  if (!host) return;
  if (!P || P.host !== host) { closePanel(); build(host); }
  addTab(t);
}

function addTab(t) {
  const key = keyOf(t);
  let tab = P.tabs.find((x) => x.key === key);
  if (tab) { tab.cache.clear(); tab.view = null; tab.stack.length = 0; tab.cur = tab.root; }
  else {
    if (P.tabs.length >= MAX_TABS) { const old = P.tabs.find((x) => x !== P.tab); if (old) P.tabs.splice(P.tabs.indexOf(old), 1); }
    tab = { key, root: t, cur: t, stack: [], view: null, cache: new Map() };
    P.tabs.push(tab);
  }
  activate(tab);
}

function activate(tab) {
  P.tab = tab; P.stack = tab.stack; P.tok++;
  render(tab.cur);
}

function dropTab(tab) {
  const i = P.tabs.indexOf(tab);
  if (i < 0) return;
  P.tabs.splice(i, 1);
  if (!P.tabs.length) return closePanel();
  if (P.tab === tab) activate(P.tabs[Math.min(i, P.tabs.length - 1)]); else renderBar();
}

function openHome() {
  const dir = HOME && HOME();
  if (!dir) return;
  addTab({ path: dir, name: dir.split(/[\\/]/).filter(Boolean).pop() || dir, dir: true });
}

function build(host) {
  const bar = h('div', { class: 'fp-bar' });
  const head = h('div', { class: 'fp-head' });
  const body = h('div', { class: 'fp-body' });
  const el = h('aside', { class: 'fpanel' }, bar, head, body);
  host.append(el); host.classList.add('has-panel');
  P = { host, el, bar, head, body, cur: null, stack: [], tok: 0, ro: null, tabs: [], tab: null };
  addGrip(el, host);
  P.ro = new ResizeObserver(syncVar); P.ro.observe(el);
  syncVar();
}

/** Baris tab: [tab berkas ...] [+] ........ [perbesar] [tutup panel] */
function renderBar() {
  const tabs = P.tabs.map((tab) => {
    const on = tab === P.tab, cur = tab.cur;
    return h('div', { class: `fp-tb${on ? ' on' : ''}`, role: 'tab', 'aria-selected': String(on), title: cur.name },
      h('button', { class: 'fp-tb-main', type: 'button', onclick: () => { if (tab !== P.tab) activate(tab); } }, icon(cur.dir ? 'folder' : 'file'), h('span', {}, cur.name)),
      h('button', { class: 'fp-tb-x', type: 'button', title: 'Tutup tab', 'aria-label': `Tutup ${cur.name}`, onclick: (e) => { e.stopPropagation(); dropTab(tab); } }, icon('x')));
  });
  const plus = HOME && HOME() ? h('button', { class: 'ic-btn fp-plus', type: 'button', title: 'Buka folder kerja di tab baru', 'aria-label': 'Tab baru', onclick: openHome }, icon('plus')) : null;
  P.bar.replaceChildren(
    h('div', { class: 'fp-tbs', role: 'tablist' }, ...tabs), plus, h('span', { class: 'sp' }),
    h('button', { class: 'ic-btn', title: 'Perbesar / kecilkan', onclick: () => { P.host.classList.toggle('wide'); syncVar(); } }, icon('expand')),
    h('button', { class: 'ic-btn', title: 'Tutup panel', onclick: closePanel }, icon('x')));
  P.bar.querySelector('.fp-tb.on')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

function setHead(t, sub) {
  const back = P.stack.length ? h('button', { class: 'ic-btn', title: 'Kembali', onclick: () => { const prev = P.stack.pop(); P.tab.view = null; P.tok++; render(prev); } }, icon('back')) : null;
  const dl = t.path && !t.dir ? h('a', { class: 'ic-btn', href: fsUrl(t.path), download: t.name, title: 'Unduh' }, icon('download')) : null;
  const reload = h('button', { class: 'ic-btn', title: 'Muat ulang', onclick: () => { P.tab.cache.clear(); P.tok++; render(P.cur); } }, icon('refresh'));
  const ext = extOf(t.name).toUpperCase();
  const def = t.dir ? null : defaultView(t.name);
  const view = def ? (P.tab.view || def) : null;
  const seg = def ? h('div', { class: 'fp-seg', role: 'tablist', 'aria-label': 'Tampilan berkas' },
    ...[['hasil', 'Hasil'], ['kode', 'Kode']].map(([id, label]) => h('button', { type: 'button', role: 'tab', class: view === id ? 'on' : '', 'aria-selected': String(view === id), onclick: () => { if (view !== id) { P.tab.view = id; P.tok++; render(P.cur); } } }, label))) : null;
  P.head.replaceChildren(...[
    back,
    h('div', { class: 't' }, h('span', {}, t.name), h('span', { class: 'faint' }, ` · ${sub || (t.dir ? 'Folder' : ext || 'Berkas')}`)),
    seg, reload, dl].filter(Boolean));
}

const note = (txt) => h('div', { class: 'fp-note' }, txt);

/** Teks berkas, disimpan per tab agar pindah Hasil/Kode/tab tidak mengunduh ulang. */
function getText(t, cap = TEXT_CAP) {
  const c = P.tab.cache, k = `${keyOf(t)}|${cap}`;
  if (!c.has(k)) c.set(k, fetchText(t, cap).catch((e) => { c.delete(k); throw e; }));
  return c.get(k);
}

function render(t) {
  P.cur = t; P.tab.cur = t;
  const tok = P.tok;
  const kind = t.dir ? 'dir' : kindOf(t.name);
  const def = t.dir ? null : defaultView(t.name);
  const view = def ? (P.tab.view || def) : null;
  renderBar();
  setHead(t);
  P.body.classList.toggle('live', view === 'hasil' && /^html?$/.test(extOf(t.name)));
  P.body.replaceChildren(note('Memuat…'));
  const done = (node) => { if (P && P.tok === tok) P.body.replaceChildren(node); };
  const fail = (e) => done(h('div', { class: 'fp-note' }, `Tidak bisa menampilkan: ${e.message || e}`));
  const inZip = !!t.zip;
  const run = async () => {
    if (kind === 'dir' || (kind === 'zip' && !inZip)) return renderList(t, kind, done);
    if (!inZip && (kind === 'docx' || kind === 'xlsx' || kind === 'pptx')) return done(await officeView(t.path, kind));
    if (def) return renderDual(t, view, done);
    if (kind === 'model') {
      const sibling = (uri) => (t.zip ? zipUrl(t.zip, normZipPath(t.entry.split('/').slice(0, -1).join('/') || '.', uri), 8000000) : fsUrl(`${t.path.replace(/[^\\/]*$/, '')}${uri}`));
      return done(await modelView(t, t.zip ? zipUrl(t.zip, t.entry, 64000000) : srcUrl(t), sibling));
    }
    if (kind === 'odf' && !inZip) {
      const r = await fetch(zipUrl(t.path, 'content.xml', 8000000));
      if (!r.ok) throw new Error(await errMsg(r));
      return done(await odfView(await r.text()));
    }
    if (kind === 'notebook') {
      const { text, truncated } = await getText(t, 5000000);
      return done(truncated ? renderText(t, 'text', text, true) : notebookView(text, codeNode));
    }
    if (kind === 'image') return done(h('img', { class: 'fp-img', src: srcUrl(t), alt: t.name }));
    if (kind === 'audio') return done(h('audio', { controls: true, src: srcUrl(t), style: { width: '100%' } }));
    if (kind === 'video') return done(h('video', { controls: true, src: srcUrl(t), class: 'fp-img' }));
    if (kind === 'pdf' && !inZip) return done(h('iframe', { class: 'fp-frame', src: fsUrl(t.path, '&inline=1') }));
    if (kind === 'pdf' || kind === 'docx' || kind === 'xlsx' || kind === 'pptx' || kind === 'zip' || kind === 'odf') return done(noPreview(t));
    const { text, truncated, bin } = await getText(t, kind === 'other' ? 40000 : TEXT_CAP);
    if (kind === 'other' && bin) return done(await hexView(srcUrl(t)));
    done(renderText(t, kind, text, truncated));
  };
  run().catch(fail);
}

const noPreview = (t) => h('div', { class: 'fp-note' }, 'Tidak ada pratinjau untuk jenis berkas ini.',
  t.path ? h('div', { style: { marginTop: '10px' } }, h('a', { class: 'btn', href: fsUrl(t.path), download: t.name }, icon('download'), 'Unduh')) : null);

// Bahasa highlight.js untuk ekstensi yang namanya berbeda.
const HL = { html: 'xml', htm: 'xml', svg: 'xml', vue: 'xml', svelte: 'xml', md: 'markdown', mjs: 'javascript', cjs: 'javascript', js: 'javascript', jsx: 'javascript', ts: 'typescript', tsx: 'typescript', py: 'python', rs: 'rust', sh: 'bash', yml: 'yaml', ps1: 'powershell', bat: 'dos', rb: 'ruby', h: 'c', env: 'ini', cfg: 'ini', toml: 'ini', gitignore: 'plaintext' };

/** Kode dengan warna sintaks (bila highlight.js tersedia dan berkasnya tidak terlalu besar). */
function codeNode(text, ext) {
  const pre = h('pre', { class: 'fp-text fp-code' });
  const code = document.createElement('code');
  let html = null;
  try {
    const hl = window.NV?.hljs, lang = HL[ext] || ext;
    if (hl && text.length <= 150000 && hl.getLanguage(lang)) html = hl.highlight(text, { language: lang, ignoreIllegals: true }).value;
  } catch { html = null; }
  if (html != null) code.innerHTML = html; else code.textContent = text;
  pre.append(code);
  return pre;
}

/** Berkas dengan dua tampilan: Hasil (render) dan Kode. */
async function renderDual(t, view, done) {
  const ext = extOf(t.name);
  const { text, truncated } = await getText(t, TEXT_CAP);
  const trunc = truncated ? note(`Hanya ${fmtBytes(TEXT_CAP)} pertama yang ditampilkan. Unduh untuk isi lengkap.`) : null;
  if (view === 'kode' || (truncated && /^html?$/.test(ext))) return done(h('div', {}, codeNode(text, ext), trunc));
  if (/^html?$/.test(ext)) {
    // Tanpa allow-same-origin: halaman buatan agen berjalan terisolasi dan tidak bisa menyentuh API/penyimpanan NeVa.
    const frame = h('iframe', { class: 'fp-frame', sandbox: 'allow-scripts allow-forms allow-modals allow-popups', referrerpolicy: 'no-referrer', title: t.name });
    frame.srcdoc = text;
    return done(frame);
  }
  if (ext === 'svg') return done(h('img', { class: 'fp-img', src: srcUrl(t), alt: t.name }));
  return done(renderText(t, kindOf(t.name), text, truncated));
}

function renderText(t, kind, text, truncated) {
  const wrap = h('div');
  if (kind === 'md') { const d = h('div', { class: 'md' }); renderMd(d, text); wrap.append(d); }
  else if (kind === 'csv') {
    const rows = parseCsv(text, extOf(t.name) === 'tsv' ? '\t' : ',');
    wrap.append(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, ...rows.map((r, i) => h('tr', {}, ...r.map((c) => h(i === 0 ? 'th' : 'td', {}, c))))))));
  } else {
    let out = text;
    if (kind === 'json' && !truncated) { try { out = JSON.stringify(JSON.parse(text), null, 2); } catch { /* tampilkan apa adanya */ } }
    wrap.append(codeNode(out, extOf(t.name)));
  }
  if (truncated) wrap.append(note(`Hanya ${fmtBytes(TEXT_CAP)} pertama yang ditampilkan. Unduh untuk isi lengkap.`));
  return wrap;
}

// ---------------------------------------------------------------- zip dan folder

async function renderList(t, kind, done) {
  const r = await fetch(listUrl(t.path));
  if (!r.ok) throw new Error(await errMsg(r));
  const data = await r.json();
  const tree = buildTree(data.entries);
  if (!P || P.cur !== t) return; // panel sudah pindah ke berkas lain
  const total = countFiles(tree);
  const sizeSum = (data.entries || []).reduce((n, e) => n + (e.dir ? 0 : e.size || 0), 0);
  setHead(t, kind === 'zip' ? `ZIP · ${total} berkas` : `Folder · ${total} berkas`);
  const pick = (k, ev) => {
    const next = kind === 'zip' ? { zip: t.path, entry: k.path, name: k.name } : { path: `${t.path}/${k.path}`, name: k.name };
    if (ev && (ev.ctrlKey || ev.metaKey)) return addTab(next); // Ctrl/Cmd + klik = buka di tab baru
    P.stack.push(t); P.tab.view = null; P.tok++; render(next);
  };
  const open = total <= 40;
  const ul = (node, depth) => h('ul', { class: 'ftree' }, ...node.kids.map((k) => (k.dir
    ? h('li', {}, h('details', { open: open || depth < 1 }, h('summary', {}, icon('folder'), h('span', { class: 'fn' }, k.name), h('span', { class: 'faint small' }, `${countFiles(k)}`)), ul(k, depth + 1)))
    : h('li', {}, h('button', { class: 'frow', onclick: (e) => pick(k, e), title: `${k.path} · Ctrl+klik: tab baru` }, icon('file'), h('span', { class: 'fn' }, k.name), h('span', { class: 'faint small' }, fmtBytes(k.size)))))));
  done(h('div', {}, h('div', { class: 'fp-note' }, `${total} berkas · ${fmtBytes(sizeSum)}${kind === 'dir' ? ' · node_modules, .git, target disembunyikan' : ''}`),
    total ? ul(tree, 0) : note('Kosong.'), data.truncated ? note('Daftar dipotong karena terlalu banyak entri.') : null));
}

