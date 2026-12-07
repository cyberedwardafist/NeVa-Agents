// Panel samping untuk melihat berkas hasil kerja: Office (docx/xlsx/pptx), zip, folder, gambar, PDF, teks.
import { h, icon } from './util.js';
import { renderMd } from './md.js';
import { extOf, kindOf, buildTree, countFiles, colIndex, colName, normZipPath, parseCsv, fmtBytes } from './fputil.js';

const TEXT_CAP = 300000;
let P = null; // { host, el, head, body, cur, stack, tok }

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

export function closePanel() {
  if (!P) return;
  P.el.remove(); P.host.classList.remove('has-panel', 'wide'); P = null;
}

/** t: { path, name, dir? }. Membuka (atau mengganti isi) panel di dalam elemen host. */
export function openTarget(host, t) {
  if (!host) return;
  if (!P || P.host !== host) { closePanel(); build(host); }
  P.stack = []; P.tok = (P.tok || 0) + 1;
  render(t);
}

function build(host) {
  const head = h('div', { class: 'fp-head' });
  const body = h('div', { class: 'fp-body' });
  const el = h('aside', { class: 'fpanel' }, head, body);
  host.append(el); host.classList.add('has-panel');
  P = { host, el, head, body, cur: null, stack: [], tok: 0 };
}

function setHead(t, sub) {
  const back = P.stack.length ? h('button', { class: 'ic-btn', title: 'Kembali', onclick: () => { const prev = P.stack.pop(); P.tok++; render(prev); } }, icon('back')) : null;
  const dl = t.path && !t.dir ? h('a', { class: 'ic-btn', href: fsUrl(t.path), download: t.name, title: 'Unduh' }, icon('download')) : null;
  const ext = extOf(t.name).toUpperCase();
  P.head.replaceChildren(...[
    back,
    h('div', { class: 't' }, h('span', {}, t.name), h('span', { class: 'faint' }, ` · ${sub || (t.dir ? 'Folder' : ext || 'Berkas')}`)),
    dl,
    h('button', { class: 'ic-btn', title: 'Perbesar / kecilkan', onclick: () => P.host.classList.toggle('wide') }, icon('expand')),
    h('button', { class: 'ic-btn', title: 'Tutup', onclick: closePanel }, icon('x'))].filter(Boolean));
}

const note = (txt) => h('div', { class: 'fp-note' }, txt);

function render(t) {
  P.cur = t;
  const tok = P.tok;
  const kind = t.dir ? 'dir' : kindOf(t.name);
  setHead(t);
  P.body.replaceChildren(note('Memuat…'));
  const done = (node) => { if (P && P.tok === tok) P.body.replaceChildren(node); };
  const fail = (e) => done(h('div', { class: 'fp-note' }, `Tidak bisa menampilkan: ${e.message || e}`));
  const inZip = !!t.zip;
  const run = async () => {
    if (kind === 'dir' || (kind === 'zip' && !inZip)) return renderList(t, kind, done);
    if (!inZip && (kind === 'docx' || kind === 'xlsx' || kind === 'pptx')) return renderOffice(t, kind, done, () => P && P.tok === tok);
    if (kind === 'image') return done(h('img', { class: 'fp-img', src: srcUrl(t), alt: t.name }));
    if (kind === 'audio') return done(h('audio', { controls: true, src: srcUrl(t), style: { width: '100%' } }));
    if (kind === 'video') return done(h('video', { controls: true, src: srcUrl(t), class: 'fp-img' }));
    if (kind === 'pdf' && !inZip) return done(h('iframe', { class: 'fp-frame', src: fsUrl(t.path, '&inline=1') }));
    if (kind === 'pdf' || kind === 'docx' || kind === 'xlsx' || kind === 'pptx' || kind === 'zip') return done(noPreview(t));
    const { text, truncated, bin } = await fetchText(t, kind === 'other' ? 40000 : TEXT_CAP);
    if (kind === 'other' && bin) return done(noPreview(t));
    done(renderText(t, kind, text, truncated));
  };
  run().catch(fail);
}

const noPreview = (t) => h('div', { class: 'fp-note' }, 'Tidak ada pratinjau untuk jenis berkas ini.',
  t.path ? h('div', { style: { marginTop: '10px' } }, h('a', { class: 'btn', href: fsUrl(t.path), download: t.name }, icon('download'), 'Unduh')) : null);

function renderText(t, kind, text, truncated) {
  const wrap = h('div');
  if (kind === 'md') { const d = h('div', { class: 'md' }); renderMd(d, text); wrap.append(d); }
  else if (kind === 'csv') {
    const rows = parseCsv(text, extOf(t.name) === 'tsv' ? '\t' : ',');
    wrap.append(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, ...rows.map((r, i) => h('tr', {}, ...r.map((c) => h(i === 0 ? 'th' : 'td', {}, c))))))));
  } else {
    let out = text;
    if (kind === 'json' && !truncated) { try { out = JSON.stringify(JSON.parse(text), null, 2); } catch { /* tampilkan apa adanya */ } }
    wrap.append(h('pre', { class: 'fp-text' }, out));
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
  const pick = (k) => {
    const next = kind === 'zip' ? { zip: t.path, entry: k.path, name: k.name } : { path: `${t.path}/${k.path}`, name: k.name };
    P.stack.push(t); P.tok++; render(next);
  };
  const open = total <= 40;
  const ul = (node, depth) => h('ul', { class: 'ftree' }, ...node.kids.map((k) => (k.dir
    ? h('li', {}, h('details', { open: open || depth < 1 }, h('summary', {}, icon('folder'), h('span', { class: 'fn' }, k.name), h('span', { class: 'faint small' }, `${countFiles(k)}`)), ul(k, depth + 1)))
    : h('li', {}, h('button', { class: 'frow', onclick: () => pick(k), title: k.path }, icon('file'), h('span', { class: 'fn' }, k.name), h('span', { class: 'faint small' }, fmtBytes(k.size)))))));
  done(h('div', {}, h('div', { class: 'fp-note' }, `${total} berkas · ${fmtBytes(sizeSum)}${kind === 'dir' ? ' · node_modules, .git, target disembunyikan' : ''}`),
    total ? ul(tree, 0) : note('Kosong.'), data.truncated ? note('Daftar dipotong karena terlalu banyak entri.') : null));
}

// ---------------------------------------------------------------- Office (pratinjau teks)

async function renderOffice(t, kind, done, alive) {
  const info = note('Pratinjau teks: tata letak, gambar, dan grafik tidak ditampilkan. Unduh untuk membuka penuh.');
  let node;
  if (kind === 'docx') node = await docxView(t.path);
  else if (kind === 'xlsx') node = await xlsxView(t.path, alive);
  else node = await pptxView(t.path);
  done(h('div', {}, info, node));
}

const runText = (p) => {
  let s = '';
  const walk = (n) => { for (const c of n.childNodes) { if (c.nodeType !== 1) continue; if (c.localName === 't') s += c.textContent; else if (c.localName === 'tab') s += '\t'; else if (c.localName === 'br') s += '\n'; else walk(c); } };
  walk(p);
  return s;
};

async function docxView(path) {
  const doc = await fetchXml(path, 'word/document.xml');
  if (!doc) throw new Error('Bukan berkas Word yang valid.');
  const body = all(doc, 'body')[0];
  const out = h('div', { class: 'fp-doc' });
  let budget = 4000;
  const para = (p) => {
    const text = runText(p);
    if (!text.trim()) return null;
    const style = attr(all(p, 'pStyle')[0] || p, 'val') || '';
    const m = /^(?:Heading|heading|Judul)\s?(\d)/.exec(style);
    if (/^Title$|^Judul$/i.test(style)) return h('h2', {}, text);
    if (m) return h(Number(m[1]) <= 1 ? 'h3' : 'h4', {}, text);
    return h('p', {}, all(p, 'numPr').length ? `• ${text}` : text);
  };
  for (const n of Array.from(body ? body.children : [])) {
    if (budget-- <= 0) { out.append(note('Dokumen dipotong karena panjang.')); break; }
    if (n.localName === 'p') { const e = para(n); if (e) out.append(e); }
    else if (n.localName === 'tbl') {
      out.append(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, ...kidsOf(n, 'tr').map((tr) => h('tr', {}, ...kidsOf(tr, 'tc').map((tc) => h('td', {}, kidsOf(tc, 'p').map(runText).filter(Boolean).join('\n')))))))));
    }
  }
  if (!out.children.length) out.append(note('Dokumen kosong.'));
  return out;
}

async function xlsxView(path, alive) {
  const [wb, rels, sst] = await Promise.all([fetchXml(path, 'xl/workbook.xml'), fetchXml(path, 'xl/_rels/workbook.xml.rels'), fetchXml(path, 'xl/sharedStrings.xml')]);
  if (!wb) throw new Error('Bukan berkas Excel yang valid.');
  const shared = sst ? all(sst, 'si').map((si) => all(si, 't').map((x) => x.textContent).join('')) : [];
  const relMap = new Map(rels ? all(rels, 'Relationship').map((r) => [r.getAttribute('Id'), r.getAttribute('Target')]) : []);
  const sheets = all(wb, 'sheet').map((s, i) => ({ name: s.getAttribute('name') || `Sheet${i + 1}`, target: normZipPath('xl', relMap.get(attr(s, 'id')) || `worksheets/sheet${i + 1}.xml`) }));
  if (!sheets.length) throw new Error('Tidak ada lembar kerja.');
  const view = h('div');
  const tabs = h('div', { class: 'fp-tabs' });
  const show = async (i) => {
    tabs.querySelectorAll('button').forEach((b, j) => b.classList.toggle('on', j === i));
    view.replaceChildren(note('Memuat lembar…'));
    const sx = await fetchXml(path, sheets[i].target);
    if (!alive()) return;
    if (!sx) { view.replaceChildren(note('Lembar tidak bisa dibaca.')); return; }
    const rows = []; let maxC = 0;
    for (const row of all(sx, 'row').slice(0, 300)) {
      const cells = [];
      for (const c of kidsOf(row, 'c')) {
        const ci = colIndex(c.getAttribute('r'));
        if (ci >= 40) continue;
        const ty = c.getAttribute('t');
        const v = kidsOf(c, 'v')[0];
        let val;
        if (ty === 's') val = shared[Number(v?.textContent)] ?? '';
        else if (ty === 'inlineStr') val = all(c, 't').map((x) => x.textContent).join('');
        else if (ty === 'b') val = v?.textContent === '1' ? 'TRUE' : 'FALSE';
        else val = v?.textContent ?? '';
        cells[ci] = val; maxC = Math.max(maxC, ci + 1);
      }
      rows.push({ rn: Number(row.getAttribute('r')) || rows.length + 1, cells });
    }
    if (!rows.length) { view.replaceChildren(note('Lembar kosong.')); return; }
    const head = h('tr', {}, h('th', {}, ''), ...Array.from({ length: maxC }, (_, c) => h('th', {}, colName(c))));
    const body = rows.map((r) => h('tr', {}, h('th', {}, r.rn), ...Array.from({ length: maxC }, (_, c) => h('td', {}, r.cells[c] ?? ''))));
    view.replaceChildren(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, head, ...body))),
      ...(rows.length >= 300 ? [note('Hanya 300 baris pertama yang ditampilkan.')] : []),
      note('Angka dan tanggal tampil sebagai nilai mentah (tanggal berupa nomor seri).'));
  };
  sheets.forEach((s, i) => tabs.append(h('button', { class: 'fp-tab', onclick: () => show(i).catch((e) => view.replaceChildren(note(e.message))) }, s.name)));
  await show(0);
  return h('div', {}, sheets.length > 1 ? tabs : null, view);
}

async function pptxView(path) {
  const r = await fetch(listUrl(path));
  if (!r.ok) throw new Error(await errMsg(r));
  const num = (n) => Number(/slide(\d+)\.xml$/.exec(n)[1]);
  const names = (await r.json()).entries.map((e) => e.name).filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n)).sort((a, b) => num(a) - num(b)).slice(0, 80);
  if (!names.length) throw new Error('Tidak ada slide.');
  const docs = await Promise.all(names.map((n) => fetchXml(path, n)));
  const out = h('div', { class: 'fp-slides' });
  docs.forEach((d, i) => {
    const lines = d ? all(d, 'p').map((p) => all(p, 't').map((x) => x.textContent).join('')).filter((s) => s.trim()) : [];
    out.append(h('div', { class: 'fp-slide' }, h('div', { class: 'faint small' }, `Slide ${i + 1}`),
      lines.length ? h('div', { class: 'st' }, lines[0]) : h('div', { class: 'faint' }, '(tanpa teks)'),
      ...lines.slice(1).map((l) => h('p', {}, l))));
  });
  return out;
}

