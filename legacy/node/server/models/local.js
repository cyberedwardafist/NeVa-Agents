// Memilih model dari berkas di disk (mis. hasil unduhan FDM yang disimpan di hardisk eksternal).
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { IS_WIN } from '../config.js';
import { isGgufSync } from './util-gguf.js';
import { detectQuant } from './hf.js';

const SHARD = /^(.*)-(\d{5})-of-(\d{5})\.gguf$/i;

export function roots() {
  const out = [];
  const home = os.homedir();
  out.push({ name: 'Folder rumah', path: home, kind: 'home' });
  for (const n of ['Downloads', 'Unduhan', 'Documents', 'Desktop']) { const p = path.join(home, n); if (fs.existsSync(p)) out.push({ name: n, path: p, kind: 'dir' }); }
  if (IS_WIN) {
    for (let c = 67; c <= 90; c++) { const d = `${String.fromCharCode(c)}:\\`; try { if (fs.existsSync(d)) out.push({ name: `Drive ${d}`, path: d, kind: 'drive' }); } catch {} }
  } else {
    out.push({ name: 'Sistem berkas (/)', path: '/', kind: 'drive' });
    for (const base of ['/media', '/mnt', '/Volumes', `/run/media/${os.userInfo().username}`]) {
      try { for (const e of fs.readdirSync(base, { withFileTypes: true })) if (e.isDirectory()) out.push({ name: e.name, path: path.join(base, e.name), kind: 'drive' }); } catch {}
    }
  }
  return out;
}

export function browse(dir) {
  if (!dir) return { path: '', parent: null, roots: roots(), entries: [] };
  const abs = path.resolve(dir);
  let ents;
  try { ents = fs.readdirSync(abs, { withFileTypes: true }); } catch (e) { throw new Error(`Tidak bisa membuka folder: ${e.code || e.message}`); }
  const entries = [];
  for (const e of ents) {
    if (e.name.startsWith('.') && !e.name.startsWith('..')) continue;
    const p = path.join(abs, e.name);
    if (e.isDirectory()) entries.push({ type: 'dir', name: e.name, path: p });
    else if (/\.gguf$/i.test(e.name)) { let size = 0; try { size = fs.statSync(p).size; } catch {} entries.push({ type: 'file', name: e.name, path: p, size }); }
  }
  entries.sort((a, b) => (a.type === b.type ? a.name.localeCompare(b.name, undefined, { numeric: true }) : a.type === 'dir' ? -1 : 1));
  const parent = path.dirname(abs);
  return { path: abs, parent: parent === abs ? '' : parent, roots: [], entries };
}

/** Periksa satu berkas .gguf; bila berpecahan (-00001-of-0000N) kumpulkan semua pecahannya. */
export function inspectLocal(input) {
  const p = path.resolve(String(input || '').trim().replace(/^["']|["']$/g, ''));
  if (!input) throw new Error('Pilih berkas .gguf dulu.');
  let st;
  try { st = fs.statSync(p); } catch { throw new Error(`Berkas tidak ditemukan: ${p}`); }
  if (st.isDirectory()) throw new Error('Itu sebuah folder. Pilih berkas .gguf di dalamnya.');
  if (!/\.gguf$/i.test(p)) throw new Error('Berkas harus berekstensi .gguf.');
  if (!isGgufSync(p)) throw new Error('Berkas ini bukan GGUF yang valid (header "GGUF" tidak ada). Mungkin unduhannya belum selesai atau rusak.');
  const base = path.basename(p);
  const sh = base.match(SHARD);
  let parts; let missing = [];
  if (sh) {
    const total = Number(sh[3]);
    parts = [];
    for (let i = 1; i <= total; i++) {
      const name = `${sh[1]}-${String(i).padStart(5, '0')}-of-${sh[3]}.gguf`;
      const f = path.join(path.dirname(p), name);
      if (fs.existsSync(f)) parts.push({ path: f, size: fs.statSync(f).size }); else missing.push(name);
    }
  } else parts = [{ path: p, size: st.size }];
  const name = (sh ? sh[1] : base.replace(/\.gguf$/i, ''));
  return { path: parts[0]?.path || p, name, quant: detectQuant(base), size: parts.reduce((s, x) => s + x.size, 0), parts, complete: missing.length === 0, missing, partial: /\.(part|crdownload)$/i.test(p) };
}
