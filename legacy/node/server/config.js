// Lokasi penyimpanan NeVa. Dipilih pengguna (pertama kali dijalankan, atau kapan saja di Pengaturan → Memori & penyimpanan),
// dan bisa dipisah per jenis data (model di disk lain, vault di disk lain, dst). Lihat home.cjs untuk urutan penentuannya.
// Tidak ada data yang sengaja ditaruh di luar folder yang dipilih; berkas sementara dan cache proses anak diarahkan ke sana juga.
import os from 'node:os';
import path from 'node:path';
import fs from 'node:fs';
import crypto from 'node:crypto';
import { createRequire } from 'node:module';

const home = createRequire(import.meta.url)('./home.cjs');
export const KINDS = home.KINDS;

let LOC = home.resolveLocations();
export let HOME = LOC.root;
/** true bila data masih di lokasi lama (~/NeVaAgents) dan belum dipindah ke folder instalasi. */
export let LEGACY_HOME = LOC.legacy || null;

// Objek ini diubah di tempat, jadi semua modul yang meng-impor DIRS otomatis melihat lokasi terbaru.
export const DIRS = {};
function fillDirs(loc) {
  for (const k of Object.keys(DIRS)) delete DIRS[k];
  if (!loc.configured) return;
  Object.assign(DIRS, loc.kinds, {
    home: loc.root,
    partial: path.join(loc.kinds.models, '.unduhan'),
    memory: path.join(loc.kinds.vault, 'Memori'), // memori bersama hidup di dalam vault supaya ikut terlihat di Obsidian
    shots: loc.kinds.shots,
  });
}
fillDirs(LOC);

export const isConfigured = () => !!LOC.configured;
export const locations = () => LOC;
/** Ganti lokasi di dalam proses yang sedang berjalan (pembukaan pertama, atau setelah data dipindah). */
export function activateStorage(loc) {
  LOC = loc; HOME = loc.root; LEGACY_HOME = loc.legacy || null;
  fillDirs(loc);
  cache = null;
  if (loc.configured) { ensureDirs(); confineEnv(); }
}

// Semua proses yang dijalankan NeVa (llama-server, npm/npx untuk MCP, perintah agen) mewarisi lingkungan ini,
// jadi berkas sementara dan cache mereka ikut masuk ke folder yang dipilih, bukan ke disk sistem.
export function confineEnv() {
  if (!DIRS.cache) return;
  for (const d of [DIRS.cache, DIRS.tmp]) fs.mkdirSync(d, { recursive: true });
  const set = (k, v) => { process.env[k] = v; };
  set('NEVA_HOME', HOME);
  set('TMPDIR', DIRS.tmp); set('TMP', DIRS.tmp); set('TEMP', DIRS.tmp);
  set('npm_config_cache', path.join(DIRS.cache, 'npm'));
  set('HF_HOME', path.join(DIRS.cache, 'huggingface'));
  set('XDG_CACHE_HOME', DIRS.cache);
  set('PIP_CACHE_DIR', path.join(DIRS.cache, 'pip'));
}
if (LOC.configured) confineEnv();

export function ensureDirs() {
  for (const d of Object.values(DIRS)) fs.mkdirSync(d, { recursive: true });
}

export const defaultSettings = () => ({
  theme: 'auto',
  language: 'id',
  // Izin agen: 'tanya' (default) | 'auto-edit' | 'penuh'
  permissionMode: 'tanya',
  workspaces: [DIRS.workspace],
  alwaysAllow: [],               // nama tool yang diizinkan terus
  activeModel: null,             // id model terpasang
  engine: {
    kind: 'llama.cpp',           // 'llama.cpp' | 'ollama' | 'openai'
    llamaServerPath: '',         // kosong = pakai yang diunduh NeVa / yang ada di PATH
    ollamaUrl: 'http://127.0.0.1:11434',
    openaiUrl: '',               // server kompatibel OpenAI lain (LM Studio, dll.)
    openaiKey: '',
    extraArgs: '',               // argumen tambahan llama-server
    idleUnloadMinutes: 0,        // 0 = tidak dibongkar otomatis
  },
  voice: {
    wakeWord: 'neva',            // kata panggil untuk mode siaga (Standby / Voice)
    stt: { kind: 'auto', binary: '', model: '', url: '', apiKey: '', openaiModel: 'whisper-1', lang: 'id', hint: '',          // auto | distil-whisper | whisper.cpp | openai | browser
      distil: { model: 'distil-large-v3', device: 'auto', compute: 'auto' } },
    tts: { kind: 'browser', binary: '', model: '', url: '', apiKey: '', openaiModel: 'tts-1', voice: '', rate: 1,           // browser | f5tts | piper | openai
      f5: { voiceId: '', preset: 'indof5', ckpt: '', vocab: '', nfe: 32, speed: 1, device: 'auto' } },
  },
  hfToken: '',
  systemPrompt: '',              // instruksi tambahan dari pengguna
  connectors: {
    anythingllm: { enabled: false, url: 'http://127.0.0.1:3001', apiKey: '', workspace: '' },
    comfyui: { enabled: false, url: 'http://127.0.0.1:8188', workflowPath: '' },
    upscayl: { enabled: false, binary: '', models: '' },
    buzz: { enabled: false, binary: '' },
  },
  // Vault Obsidian + graphify
  vault: {
    autoGraphify: false,         // bangun ulang graf graphify setelah percakapan selesai (butuh graphify terpasang)
    graphifyMode: 'llm',         // 'llm' = ekstraksi semantik memakai model NeVa; 'kode' = hanya kode (tanpa LLM)
    graphifyPath: '',            // kosong = pakai yang dipasang NeVa / yang ada di PATH
  },
});

let cache = null;
const settingsFile = () => path.join(HOME, 'pengaturan.json');

function merge(base, over) {
  if (Array.isArray(base) || typeof base !== 'object' || base === null) return over === undefined ? base : over;
  const out = { ...base };
  for (const k of Object.keys(over || {})) {
    out[k] = k in base ? merge(base[k], over[k]) : over[k];
  }
  return out;
}

export function loadSettings() {
  if (cache) return cache;
  let saved = {};
  try { saved = JSON.parse(fs.readFileSync(settingsFile(), 'utf8')); } catch {}
  cache = merge(defaultSettings(), saved);
  return cache;
}

export function saveSettings(patch) {
  const next = merge(loadSettings(), patch);
  cache = next;
  atomicWrite(settingsFile(), JSON.stringify(next, null, 2));
  return next;
}

/** Folder tempat model diunduh/disalin: selalu di dalam folder data. */
export const modelsRoot = () => DIRS.models;
const under = (abs, root) => { const r = path.resolve(root) + path.sep; return (path.resolve(abs) + path.sep).startsWith(r) || path.resolve(abs).startsWith(r); };
/** Berkas di dalam folder yang dikelola NeVa (boleh dihapus NeVa)? */
export const isManaged = (abs) => under(abs, DIRS.models);
/** Simpan relatif bila di bawah <HOME>/models, selain itu absolut. */
export const toStored = (abs) => (under(abs, DIRS.models) ? path.relative(DIRS.models, abs) : path.resolve(abs));

export function resetSettingsCache() { cache = null; }

export function atomicWrite(file, data, mode) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.${Date.now()}.tmp`;
  fs.writeFileSync(tmp, data, mode ? { mode } : undefined);
  fs.renameSync(tmp, file);
}

export function readJson(file, fallback) {
  try { return JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return fallback; }
}

export function uid(prefix = '') {
  return prefix + crypto.randomBytes(6).toString('hex');
}

// Token akses lokal: mencegah situs web lain menyetir server (yang punya akses shell!).
// Sebelum lokasi dipilih token hanya ada di memori; begitu lokasi dipilih token yang sama ditulis ke sana (sesi peramban tetap sah).
let bootToken = null;
const newToken = () => crypto.randomBytes(24).toString('hex');
export function loadToken() {
  if (!HOME) return (bootToken ||= newToken());
  const f = path.join(HOME, '.token');
  try {
    const t = fs.readFileSync(f, 'utf8').trim();
    if (t.length >= 32) return t;
  } catch {}
  const t = bootToken || newToken();
  fs.mkdirSync(HOME, { recursive: true });
  fs.writeFileSync(f, t, { mode: 0o600 });
  return t;
}
export function persistToken(t) {
  fs.mkdirSync(HOME, { recursive: true });
  fs.writeFileSync(path.join(HOME, '.token'), t, { mode: 0o600 });
}

export const IS_WIN = process.platform === 'win32';
export const IS_MAC = process.platform === 'darwin';
