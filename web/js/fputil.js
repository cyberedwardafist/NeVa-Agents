// Fungsi murni untuk panel berkas (tanpa DOM, bisa diuji di Node).

export const extOf = (name) => { const i = String(name || '').lastIndexOf('.'); return i >= 0 ? name.slice(i + 1).toLowerCase() : ''; };

const IMG = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'avif', 'ico', 'apng', 'jfif']);
const AUD = new Set(['mp3', 'wav', 'ogg', 'm4a', 'flac', 'aac', 'opus']);
const VID = new Set(['mp4', 'webm', 'm4v', 'mov', 'mkv', 'ogv']);
const TEXT = new Set(['txt', 'log', 'js', 'mjs', 'cjs', 'ts', 'tsx', 'jsx', 'py', 'rs', 'toml', 'yaml', 'yml', 'html', 'htm', 'css', 'xml', 'sh', 'ps1', 'bat', 'sql', 'ini', 'cfg', 'env', 'c', 'h', 'cpp', 'java', 'go', 'php', 'rb', 'vue', 'svelte', 'gitignore', 'lock', 'kt', 'kts', 'swift', 'cs', 'hpp', 'cc', 'dart', 'lua', 'r', 'pl', 'scala', 'scss', 'less', 'jsonl', 'dockerfile', 'conf', 'properties', 'gradle', 'asm', 'ino', 'tex', 'srt', 'vtt', 'gcode', 'scad', 'step', 'stp', 'iges', 'igs', 'dxf', 'dae']);

/** Berkas yang punya dua tampilan di panel: 'hasil' (render) dan 'kode'. Mengembalikan tampilan bawaan, atau null bila hanya satu tampilan. */
const DUAL = { html: 'hasil', htm: 'hasil', svg: 'hasil', md: 'hasil', markdown: 'hasil', csv: 'hasil', tsv: 'hasil' };
export const defaultView = (name) => DUAL[extOf(name)] || null;

export function kindOf(name) {
  const e = extOf(name);
  if (/^(docm|dotx|dotm)$/.test(e)) return 'docx';
  if (/^(xlsm|xltx|xltm)$/.test(e)) return 'xlsx';
  if (/^(pptm|ppsx|ppsm|potx)$/.test(e)) return 'pptx';
  if (e === 'docx' || e === 'xlsx' || e === 'pptx' || e === 'zip' || e === 'pdf') return e;
  if (/^(stl|obj|off|ply|glb|gltf|3mf)$/.test(e)) return 'model';
  if (/^(odt|ods|odp)$/.test(e)) return 'odf';
  if (e === 'ipynb') return 'notebook';
  if (IMG.has(e)) return 'image';
  if (AUD.has(e)) return 'audio';
  if (VID.has(e)) return 'video';
  if (e === 'md' || e === 'markdown') return 'md';
  if (e === 'csv' || e === 'tsv') return 'csv';
  if (e === 'json') return 'json';
  if (TEXT.has(e)) return 'text';
  return 'other';
}

/** Daftar datar [{name, dir, size}] -> pohon {name, path, dir, size, kids[]}; folder perantara dibuat otomatis, folder dulu lalu berkas. */
export function buildTree(entries) {
  const root = { name: '', path: '', dir: true, size: 0, kids: [] };
  const index = new Map([['', root]]);
  const ensureDir = (path) => {
    if (index.has(path)) return index.get(path);
    const i = path.lastIndexOf('/');
    const parent = ensureDir(i < 0 ? '' : path.slice(0, i));
    const node = { name: path.slice(i + 1), path, dir: true, size: 0, kids: [] };
    parent.kids.push(node); index.set(path, node);
    return node;
  };
  for (const e of entries || []) {
    const clean = String(e.name || '').replace(/\\/g, '/').replace(/\/+$/, '');
    if (!clean) continue;
    if (e.dir) { ensureDir(clean); continue; }
    const i = clean.lastIndexOf('/');
    const parent = ensureDir(i < 0 ? '' : clean.slice(0, i));
    parent.kids.push({ name: clean.slice(i + 1), path: clean, dir: false, size: e.size || 0, kids: [] });
  }
  const sort = (n) => { n.kids.sort((a, b) => (a.dir === b.dir ? a.name.localeCompare(b.name) : a.dir ? -1 : 1)); n.kids.forEach(sort); };
  sort(root);
  return root;
}

export function countFiles(node) { return node.dir ? node.kids.reduce((n, k) => n + countFiles(k), 0) : 1; }

/** "AB12" -> 27 (indeks kolom berbasis 0). */
export function colIndex(ref) {
  const m = /^([A-Za-z]+)/.exec(ref || '');
  if (!m) return 0;
  let n = 0;
  for (const ch of m[1].toUpperCase()) n = n * 26 + (ch.charCodeAt(0) - 64);
  return n - 1;
}

/** 0 -> "A", 27 -> "AB". */
export function colName(i) {
  let s = ''; i += 1;
  while (i > 0) { const r = (i - 1) % 26; s = String.fromCharCode(65 + r) + s; i = Math.floor((i - 1) / 26); }
  return s;
}

/** Target relasi OOXML (relatif ke base, mis. 'xl') -> nama entri di zip. */
export function normZipPath(base, target) {
  if (!target) return '';
  if (target.startsWith('/')) return target.slice(1);
  const out = [];
  for (const p of `${base}/${target}`.split('/')) { if (p === '..') out.pop(); else if (p && p !== '.') out.push(p); }
  return out.join('/');
}

export function parseCsv(text, delim = ',', maxRows = 300) {
  const rows = []; let row = []; let cur = ''; let q = false;
  for (let i = 0; i < text.length && rows.length < maxRows; i++) {
    const c = text[i];
    if (q) {
      if (c === '"') { if (text[i + 1] === '"') { cur += '"'; i++; } else q = false; } else cur += c;
    } else if (c === '"' && cur === '') q = true;
    else if (c === delim) { row.push(cur); cur = ''; }
    else if (c === '\n' || c === '\r') { if (c === '\r' && text[i + 1] === '\n') i++; row.push(cur); cur = ''; rows.push(row); row = []; }
    else cur += c;
  }
  if (rows.length < maxRows && (cur !== '' || row.length)) { row.push(cur); rows.push(row); }
  return rows;
}

export const fmtBytes = (n) => (n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`);
