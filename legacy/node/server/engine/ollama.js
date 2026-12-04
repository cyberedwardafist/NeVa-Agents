// Ollama yang dipasang dan dijalankan NeVa sendiri: rilis resmi ollama/ollama dari GitHub dibongkar ke folder data
// (tanpa installer, tanpa hak admin), lalu `ollama serve` dijalankan saat dibutuhkan dan dihentikan saat NeVa ditutup.
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import AdmZip from 'adm-zip';
import * as tar from 'tar';
import { DIRS, IS_WIN, loadSettings, readJson, atomicWrite } from '../config.js';
import { downloadFile } from '../models/downloader.js';
import { githubApi, whichOnPath } from './runtime.js';

export const OLLAMA_BIN = IS_WIN ? 'ollama.exe' : 'ollama';
const infoFile = () => path.join(DIRS.engine, 'ollama.json');

// Pilih berkas rilis Ollama untuk OS/arsitektur ini. assets = [{name, browser_download_url, size}]
export function pickOllamaAsset(assets, { platform = process.platform, arch = process.arch } = {}) {
  const cpu = arch === 'arm64' ? 'arm64' : arch === 'x64' ? 'amd64' : null;
  if (!cpu) return null;
  const pack = /\.(zip|tgz|tar\.gz|tar\.zst)$/i;
  const plain = (a) => pack.test(a.name) && !/(rocm|jetpack|sha256|\.sig)/i.test(a.name);
  let want;
  if (platform === 'win32') want = (a) => new RegExp(`^ollama-windows-${cpu}\\.zip$`, 'i').test(a.name);
  else if (platform === 'darwin') want = (a) => /^ollama-darwin\.(tgz|tar\.gz)$/i.test(a.name);
  else want = (a) => new RegExp(`^ollama-linux-${cpu}\\.(tgz|tar\\.gz|tar\\.zst)$`, 'i').test(a.name);
  const hits = assets.filter((a) => plain(a) && want(a));
  // tgz dulu (bisa dibuka tanpa alat tambahan), tar.zst terakhir
  hits.sort((a, b) => /zst$/i.test(a.name) - /zst$/i.test(b.name));
  return hits[0] || null;
}

export function findOllama() {
  const cur = readJson(infoFile(), null);
  if (cur?.bin && fs.existsSync(cur.bin)) return { bin: cur.bin, managed: true, tag: cur.tag };
  const p = whichOnPath('ollama.exe') || whichOnPath('ollama');
  return p ? { bin: p, managed: false, tag: null } : null;
}

function walkFind(dir, name, depth = 0) {
  if (depth > 5) return null;
  let ents = [];
  try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return null; }
  for (const e of ents) if (e.isFile() && e.name === name) return path.join(dir, e.name);
  for (const e of ents) if (e.isDirectory()) { const r = walkFind(path.join(dir, e.name), name, depth + 1); if (r) return r; }
  return null;
}

async function extract(archive, dest) {
  fs.mkdirSync(dest, { recursive: true });
  if (/\.zip$/i.test(archive)) { new AdmZip(archive).extractAllTo(dest, true); return; }
  if (/\.zst$/i.test(archive)) {
    const r = spawnSync('zstd', ['-d', '-f', archive, '-o', `${archive}.tar`], { timeout: 120000 });
    if (r.status !== 0) throw new Error('Rilis Ollama untuk Linux berformat .tar.zst dan perintah `zstd` tidak ada. Pasang zstd (mis. sudo apt install zstd) lalu coba lagi, atau pasang Ollama dari ollama.com.');
    await tar.x({ file: `${archive}.tar`, cwd: dest });
    fs.rmSync(`${archive}.tar`, { force: true });
    return;
  }
  await tar.x({ file: archive, cwd: dest });
}

export async function installOllama({ progress = () => {}, signal } = {}) {
  progress({ stage: 'mesin', label: 'Mencari rilis Ollama terbaru…' });
  const rel = await fetch(`${githubApi()}/repos/ollama/ollama/releases/latest`, { headers: { 'User-Agent': 'NeVaAgents', Accept: 'application/vnd.github+json' }, signal });
  if (!rel.ok) throw new Error(`GitHub membalas ${rel.status}. Coba lagi sebentar, atau pasang Ollama dari ollama.com.`);
  const j = await rel.json();
  const asset = pickOllamaAsset(j.assets || []);
  if (!asset) throw new Error('Tidak ada build Ollama yang cocok untuk sistem ini. Pasang dari ollama.com.');
  const dir = path.join(DIRS.engine, 'ollama', j.tag_name);
  const dl = path.join(DIRS.engine, '_unduh');
  fs.mkdirSync(dl, { recursive: true });
  const dest = path.join(dl, asset.name);
  let done = 0;
  await downloadFile({
    url: asset.browser_download_url, dest, size: asset.size, signal, headers: { 'User-Agent': 'NeVaAgents' },
    onBytes: (n, meta) => { if (meta?.initial) return; done += n; progress({ stage: 'mesin', label: `Mengunduh ${asset.name}`, done, total: asset.size || 0, delta: n }); },
  });
  progress({ stage: 'mesin', label: `Mengekstrak ${asset.name}…`, done, total: asset.size || 0, extracting: true });
  fs.rmSync(dir, { recursive: true, force: true });
  await extract(dest, dir);
  fs.rmSync(dest, { force: true });
  const bin = walkFind(dir, OLLAMA_BIN);
  if (!bin) throw new Error(`${OLLAMA_BIN} tidak ada di dalam paket yang diunduh.`);
  if (!IS_WIN) { try { fs.chmodSync(bin, 0o755); } catch {} }
  const info = { tag: j.tag_name, bin, installedAt: Date.now() };
  atomicWrite(infoFile(), JSON.stringify(info, null, 2));
  return info;
}

// ---------- menjalankan `ollama serve` ----------
let child = null;
export const ollamaManaged = () => !!(child && child.exitCode === null);

const urlOf = () => loadSettings().engine.ollamaUrl.replace(/\/+$/, '');
export async function ollamaUp(timeoutMs = 1500) {
  try { return (await fetch(`${urlOf()}/api/tags`, { signal: AbortSignal.timeout(timeoutMs) })).ok; } catch { return false; }
}

/** Pastikan Ollama berjalan; kalau belum, jalankan dari yang terpasang. */
export async function startOllama() {
  if (await ollamaUp()) return { started: false };
  const f = findOllama();
  if (!f) throw new Error('Ollama belum terpasang. Pasang dulu dari Pengaturan → Mesin & model.');
  if (!ollamaManaged()) {
    let host = '127.0.0.1:11434';
    try { const u = new URL(urlOf()); host = `${u.hostname}:${u.port || 11434}`; } catch {}
    child = spawn(f.bin, ['serve'], { windowsHide: true, stdio: 'ignore', env: { ...process.env, OLLAMA_HOST: host } });
    child.on('error', () => { child = null; });
    child.on('exit', () => { child = null; });
  }
  for (let i = 0; i < 40; i++) {
    if (await ollamaUp()) return { started: true };
    if (!ollamaManaged()) break;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`Ollama tidak berjalan di ${urlOf()} dan gagal dijalankan otomatis. Cek apakah port-nya dipakai program lain, atau jalankan Ollama sendiri.`);
}

/** Hanya menghentikan proses yang NeVa jalankan sendiri; Ollama milik pengguna dibiarkan. */
export function stopOllama() {
  if (!ollamaManaged()) return false;
  try { child.kill(); } catch {}
  child = null;
  return true;
}
