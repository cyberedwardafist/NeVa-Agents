// Lampiran ala Claude: kartu di kotak tulis (gambar = miniatur, berkas = kartu tipe), popup pratinjau saat diklik,
// dan kartu yang bisa diklik di pesan terkirim (bukan teks "[Lampiran: path]").
import { h, icon, modal, bytes } from './util.js';
import { get } from './api.js';
import { extOf, fmtBytes } from './fputil.js';

const IMG = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg']);
const TEXT = new Set(['txt', 'md', 'json', 'csv', 'log']);
export const isImage = (name) => IMG.has(extOf(name));
const baseName = (p) => String(p || '').split(/[\\/]/).filter(Boolean).pop() || '';
// Unggahan yang bentrok nama diberi awalan waktu "1796950433744-": jangan tampilkan awalan itu.
const shownName = (n) => String(n || '').replace(/^\d{12,}-/, '');
const fileSrc = (path) => `/api/file?path=${encodeURIComponent(path)}`;
const dlUrl = (path) => `/api/download?path=${encodeURIComponent(path)}`;
const kindLabel = (name) => (extOf(name) || 'berkas').toUpperCase();

/** Pisahkan baris "[Lampiran: path]" dari teks pesan. */
export function parseAttachments(text) {
  const files = [];
  const clean = String(text || '').replace(/\n*\[Lampiran: ([^\]\n]+)\]/g, (_, p) => { const path = p.trim(); files.push({ path, name: baseName(path) }); return ''; }).trim();
  return { text: clean, files };
}
/** Kebalikannya: sambungkan lagi penanda lampiran ke teks (dipakai saat edit pesan). */
export const withMarkers = (text, files) => (files.length ? `${text}\n\n${files.map((f) => `[Lampiran: ${f.path}]`).join('\n')}` : text).trim();

/** Kartu satu lampiran. onRemove ada = mode kotak tulis (tombol ×). onOpen dipanggil untuk "Buka di panel". */
export function attachCard(f, { onRemove, onOpen } = {}) {
  const name = shownName(f.name || baseName(f.path));
  const open = () => previewAttachment({ ...f, name }, { onOpen });
  const kids = [];
  if (isImage(name)) {
    kids.push(h('img', { class: 'ac-thumb', src: fileSrc(f.path), alt: name, loading: 'lazy', draggable: 'false' }));
  } else {
    kids.push(h('span', { class: 'ac-ico' }, icon('file')),
      h('span', { class: 'ac-meta' }, h('b', { title: name }, name), h('small', {}, [kindLabel(name), f.size ? fmtBytes(f.size) : ''].filter(Boolean).join(' · '))));
  }
  const card = h('div', { class: `acard ${isImage(name) ? 'img' : 'file'}`, role: 'button', tabindex: 0, title: name, onclick: open, onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(); } } }, ...kids);
  if (onRemove) card.append(h('button', { class: 'ac-x', type: 'button', title: `Hapus ${name}`, 'aria-label': `Hapus ${name}`, onclick: (e) => { e.stopPropagation(); onRemove(); } }, icon('x')));
  return card;
}

/** Isi baris lampiran (kotak tulis). files = [{path,name,size}]. */
export function paintAttachRow(row, files, onChange, opts = {}) {
  row.hidden = !files.length;
  row.replaceChildren(...files.map((f, i) => attachCard(f, { ...opts, onRemove: () => { files.splice(i, 1); paintAttachRow(row, files, onChange, opts); onChange?.(); } })));
}

/** Deretan kartu di pesan terkirim. */
export const sentRow = (files, opts) => (files.length ? h('div', { class: 'arow' }, ...files.map((f) => attachCard(f, opts))) : null);

/** Popup pratinjau: gambar besar, isi zip, atau cuplikan teks; plus Unduh dan Buka di panel. */
export function previewAttachment(f, { onOpen } = {}) {
  const name = shownName(f.name || baseName(f.path));
  const body = h('div', { class: 'ap-body' });
  let m;
  const foot = h('div', { class: 'ap-foot' },
    onOpen ? h('button', { class: 'btn', onclick: () => { m.close(); onOpen(f); } }, 'Buka di panel') : null,
    h('a', { class: 'btn pri', href: dlUrl(f.path), download: name }, 'Unduh'));
  m = modal(h('div', { class: 'apop' },
    h('div', { class: 'ap-head' }, h('div', { class: 'grow' }, h('b', {}, name), h('small', {}, [kindLabel(name), f.size ? fmtBytes(f.size) : ''].filter(Boolean).join(' · '))),
      h('button', { class: 'ic-btn', title: 'Tutup', 'aria-label': 'Tutup', onclick: () => m.close() }, icon('x'))),
    body, foot));
  m.el.classList.add('ap-scrim');
  const ext = extOf(name);
  const note = (t) => body.replaceChildren(h('p', { class: 'ap-note' }, t));
  if (isImage(name)) {
    body.replaceChildren(h('img', { class: 'ap-img', src: fileSrc(f.path), alt: name, onerror: () => note('Gambar tidak bisa ditampilkan.') }));
  } else if (ext === 'zip') {
    note('Memuat isi arsip…');
    get(`/api/preview/list?path=${encodeURIComponent(f.path)}`).then((r) => {
      const es = (r.entries || []).filter((e) => !e.dir);
      if (!es.length) return note('Arsip kosong.');
      body.replaceChildren(h('div', { class: 'ap-sum' }, `${es.length}${r.truncated ? '+' : ''} berkas`),
        h('ul', { class: 'ap-list' }, ...es.slice(0, 300).map((e) => h('li', {}, h('span', { class: 'n' }, e.name), h('span', { class: 'faint' }, bytes(e.size))))));
    }).catch(() => note('Isi arsip tidak bisa dibaca.'));
  } else if (TEXT.has(ext)) {
    note('Memuat…');
    fetch(fileSrc(f.path)).then((r) => (r.ok ? r.text() : Promise.reject())).then((t) => body.replaceChildren(h('pre', { class: 'ap-text' }, t.slice(0, 20000) + (t.length > 20000 ? '\n…' : '')))).catch(() => note('Tidak ada pratinjau untuk berkas ini.'));
  } else {
    note('Tidak ada pratinjau untuk jenis berkas ini. Gunakan Unduh untuk membukanya.');
  }
  return m;
}
