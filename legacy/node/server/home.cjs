// Menentukan lokasi penyimpanan NeVa. Satu sumber untuk server (ESM) dan pembungkus desktop (CJS).
//
// Urutan: NEVA_HOME (dikunci) > berkas penunjuk `neva-lokasi.json` (pilihan pengguna) > folder `data/` lama di folder instalasi
//         > folder lama ~/NeVaAgents > BELUM DIPILIH (UI menanyakan di pembukaan pertama).
// Setiap jenis data (model, mesin, percakapan, vault, …) bisa punya folder sendiri; yang tidak dipilih ikut folder induk.
const os = require('node:os');
const path = require('node:path');
const fs = require('node:fs');

// key → [subfolder bawaan di dalam folder induk, label, keterangan]
const KINDS = {
  models:    ['models',    'Model AI',            'Berkas .gguf yang diunduh atau disalin NeVa. Biasanya yang paling besar.'],
  engine:    ['engine',    'Mesin & alat',        'llama.cpp, Python venv graphify, dan alat lain yang dipasang NeVa.'],
  vault:     ['vault',     'Vault Obsidian',      'Percakapan, memori, sumber, berkas, dan pengetahuan sebagai catatan Markdown. Folder ini bisa dibuka langsung di Obsidian.'],
  chats:     ['chats',     'Data percakapan',     'Salinan kerja tiap percakapan (JSON) yang dipakai aplikasi. Catatan Markdown-nya ada di vault.'],
  skills:    ['skills',    'Skill',               'Skill yang dipasang dari GitHub.'],
  mcp:       ['mcp',       'Pengaturan MCP',      'Daftar server MCP.'],
  voice:     ['suara',     'Suara',               'Mesin F5-TTS + distil-whisper (Python venv), suara rekamanmu, model Whisper, dan suara Piper.'],
  ollamaGguf:['ollama-gguf','GGUF untuk Ollama',  'GGUF hasil unduhan untuk model Ollama. Bukan folder terkelola, tidak pernah dihapus otomatis.'],
  workspace: ['workspace', 'Ruang kerja',         'Folder kerja bawaan agen dan berkas unggahan.'],
  shots:     ['tangkapan', 'Tangkapan layar',     'Gambar dari kamera/layar dan tangkapan layar agen.'],
  logs:      ['log',       'Log',                 'Keluaran proses latar belakang.'],
  cache:     ['cache',     'Cache',               'Cache npm, pip, Hugging Face.'],
  tmp:       ['tmp',       'Berkas sementara',    'TEMP untuk semua proses yang dijalankan NeVa.'],
};
const POINTER = 'neva-lokasi.json';

function appRoot() {
  if (process.env.NEVA_APP_ROOT) return path.resolve(process.env.NEVA_APP_ROOT);
  // Aplikasi desktop terpasang: data di samping berkasnya, bukan di dalam paket.
  if (process.versions.electron && !process.defaultApp && process.resourcesPath) return path.dirname(process.execPath);
  return path.resolve(__dirname, '..');
}

const pointerCandidates = () => [path.join(appRoot(), POINTER), path.join(os.homedir(), `.${POINTER}`)];

function readPointer() {
  for (const f of pointerCandidates()) {
    try {
      const d = JSON.parse(fs.readFileSync(f, 'utf8'));
      if (d && typeof d.root === 'string' && d.root.trim()) return { file: f, data: d };
    } catch {}
  }
  return null;
}

/** Tulis penunjuk. Folder instalasi dicoba dulu; bila tidak bisa ditulis (mis. Program Files) pakai folder rumah pengguna. */
function writePointer(data) {
  const body = JSON.stringify({ version: 1, ...data }, null, 2);
  let lastErr = null;
  for (const f of pointerCandidates()) {
    try { fs.writeFileSync(f, body); return f; } catch (e) { lastErr = e; }
  }
  throw new Error(`Tidak bisa menyimpan lokasi penyimpanan: ${lastErr?.code || lastErr?.message}`);
}

function removePointers() {
  for (const f of pointerCandidates()) { try { fs.rmSync(f, { force: true }); } catch {} }
}

/** root + pilihan per jenis → semua folder. `dirs` hanya berisi yang dipilih pengguna. */
function buildKinds(root, dirs = {}) {
  const out = {}; const custom = {};
  for (const [k, [sub]] of Object.entries(KINDS)) {
    const own = typeof dirs[k] === 'string' && dirs[k].trim() ? path.resolve(dirs[k]) : null;
    if (own) custom[k] = true;
    out[k] = own || path.join(root, sub);
  }
  out.graph = path.join(out.vault, '.neva', 'graphify');
  return { kinds: out, custom };
}

function build(root, dirs, meta) {
  const r = path.resolve(root);
  const { kinds, custom } = buildKinds(r, dirs);
  return { configured: true, root: r, kinds, custom, appRoot: appRoot(), ...meta };
}

function resolveLocations() {
  const ar = appRoot();
  if (process.env.NEVA_HOME) return build(process.env.NEVA_HOME, {}, { source: 'env', locked: true, suggested: path.join(ar, 'data') });
  const ptr = readPointer();
  if (ptr) return build(ptr.data.root, ptr.data.dirs || {}, { source: 'pointer', pointerFile: ptr.file, suggested: path.join(ar, 'data') });
  const next = path.join(ar, 'data');
  const old = path.join(os.homedir(), 'NeVaAgents');
  if (fs.existsSync(next)) return build(next, {}, { source: 'install', suggested: next });
  if (fs.existsSync(old)) return build(old, {}, { source: 'legacy', legacy: { from: old, to: next }, suggested: next });
  return { configured: false, root: null, kinds: null, custom: {}, appRoot: ar, source: 'none', suggested: next };
}

// Kompatibel dengan pemanggil lama.
function resolveHome() {
  const l = resolveLocations();
  return { dir: l.root, legacy: !!l.legacy, appRoot: l.appRoot, next: l.legacy?.to };
}

module.exports = { KINDS, POINTER, appRoot, resolveLocations, resolveHome, buildKinds, build, writePointer, removePointers, readPointer };
