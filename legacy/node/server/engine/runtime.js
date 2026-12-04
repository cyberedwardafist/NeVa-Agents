// Memasang mesin llama.cpp (llama-server) dari rilis GitHub — dipilih sesuai OS/GPU, seperti Steam memasang runtime.
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import AdmZip from 'adm-zip';
import * as tar from 'tar';
import { DIRS, IS_WIN, readJson, atomicWrite } from '../config.js';
import { downloadFile } from '../models/downloader.js';

export const BIN = IS_WIN ? 'llama-server.exe' : 'llama-server';
export const githubApi = () => process.env.NEVA_GH_API || 'https://api.github.com';

export function hasNvidia() {
  try { return spawnSync('nvidia-smi', ['-L'], { timeout: 4000 }).status === 0; } catch { return false; }
}

// Pilih berkas rilis yang cocok. `assets` = [{name, browser_download_url, size}]
export function pickAssets(assets, { platform = process.platform, arch = process.arch, nvidia = false } = {}) {
  if (arch !== 'x64' && arch !== 'arm64') return null;
  const os = platform === 'win32' ? 'win' : platform === 'darwin' ? 'macos' : 'ubuntu';
  const cpu = arch === 'arm64' ? 'arm64' : 'x64';
  const ok = (a) => /\.(zip|tar\.gz)$/i.test(a.name);
  const bad = /(hip|rocm|sycl|openvino|kleidiai|musa|cann|aclnn|xcframework|opencl-adreno|android|s390x|riscv|ppc64)/i;
  const main = assets.filter((a) => ok(a) && /^llama-/i.test(a.name) && !/^cudart/i.test(a.name) && new RegExp(`(^|[-_])${os}([-_]|$)`, 'i').test(a.name) && new RegExp(`${cpu}\\.(zip|tar\\.gz)$`, 'i').test(a.name) && !bad.test(a.name));
  const has = (a, w) => new RegExp(`[-_]${w}([-_.]|$)`, 'i').test(a.name);
  const cudaVer = (a) => { const m = a.name.match(/cuda-(\d+)\.(\d+)/i); return m ? Number(m[1]) * 100 + Number(m[2]) : 0; };

  let chosen = null; let variant = 'cpu';
  if (nvidia && os === 'win') {
    const cuda = main.filter((a) => has(a, 'cuda'));
    // 12.x lebih aman untuk driver lama; ambil 12.x tertinggi, kalau tak ada ambil yang ada.
    cuda.sort((a, b) => {
      const pa = cudaVer(a) >= 1200 && cudaVer(a) < 1300 ? 1 : 0; const pb = cudaVer(b) >= 1200 && cudaVer(b) < 1300 ? 1 : 0;
      return (pb - pa) || (cudaVer(b) - cudaVer(a));
    });
    if (cuda[0]) { chosen = cuda[0]; variant = 'cuda'; }
  }
  if (!chosen && os !== 'macos' && (nvidia || os === 'win')) {
    const vk = main.find((a) => has(a, 'vulkan'));
    if (vk) { chosen = vk; variant = 'vulkan'; }
  }
  if (!chosen) {
    const plain = main.filter((a) => !has(a, 'cuda') && !has(a, 'vulkan'));
    chosen = plain.find((a) => has(a, 'cpu')) || plain[0] || null;
    variant = os === 'macos' ? 'metal' : 'cpu';
  }
  if (!chosen) return null;
  const extra = [];
  if (variant === 'cuda') {
    const v = cudaVer(chosen);
    const rt = assets.find((a) => /^cudart/i.test(a.name) && ok(a) && cudaVer(a) === v && new RegExp(`${cpu}\\.`, 'i').test(a.name));
    if (rt) extra.push(rt);
  }
  return { main: chosen, extra, variant };
}

export function findInstalled() {
  const cur = readJson(path.join(DIRS.engine, 'current.json'), null);
  if (cur?.bin && fs.existsSync(cur.bin)) return cur;
  return null;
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
  if (/\.zip$/i.test(archive)) new AdmZip(archive).extractAllTo(dest, true);
  else await tar.x({ file: archive, cwd: dest });
}

/**
 * Unduh + pasang mesin. progress({stage, label, done, total, bps}) dipanggil berkala.
 */
export async function installRuntime({ progress = () => {}, signal, nvidia = hasNvidia(), headers = {} } = {}) {
  progress({ stage: 'mesin', label: 'Mencari rilis llama.cpp terbaru…' });
  const rel = await fetch(`${githubApi()}/repos/ggml-org/llama.cpp/releases/latest`, { headers: { 'User-Agent': 'NeVaAgents', Accept: 'application/vnd.github+json', ...headers }, signal });
  if (!rel.ok) throw new Error(`GitHub membalas ${rel.status}. Atur path llama-server manual di Pengaturan → Mesin.`);
  const j = await rel.json();
  const pick = pickAssets(j.assets || [], { nvidia });
  if (!pick) throw new Error('Tidak ada build llama.cpp yang cocok untuk sistem ini. Pasang llama-server manual lalu isi path-nya di Pengaturan → Mesin.');
  const dir = path.join(DIRS.engine, j.tag_name);
  const dl = path.join(DIRS.engine, '_unduh');
  fs.mkdirSync(dl, { recursive: true });
  const all = [pick.main, ...pick.extra];
  const total = all.reduce((s, a) => s + (a.size || 0), 0);
  let done = 0;
  for (const a of all) {
    const dest = path.join(dl, a.name);
    let last = 0;
    await downloadFile({
      url: a.browser_download_url, dest, size: a.size, signal, headers: { 'User-Agent': 'NeVaAgents' },
      onBytes: (n, meta) => { if (meta?.initial) { last = n; return; } done += n; last += n; progress({ stage: 'mesin', label: `Mengunduh ${a.name}`, done, total, delta: n }); },
    });
    progress({ stage: 'mesin', label: `Mengekstrak ${a.name}…`, done, total, extracting: true });
    await extract(dest, dir);
    fs.rmSync(dest, { force: true });
  }
  const bin = walkFind(dir, BIN);
  if (!bin) throw new Error(`${BIN} tidak ada di dalam paket yang diunduh.`);
  if (!IS_WIN) { try { fs.chmodSync(bin, 0o755); } catch {} }
  const info = { tag: j.tag_name, variant: pick.variant, bin, installedAt: Date.now() };
  atomicWrite(path.join(DIRS.engine, 'current.json'), JSON.stringify(info, null, 2));
  return info;
}

export function whichOnPath(name) {
  const exts = IS_WIN ? (process.env.PATHEXT || '.EXE').split(';') : [''];
  for (const p of (process.env.PATH || '').split(path.delimiter)) {
    for (const e of exts) {
      const f = path.join(p, name.replace(/\.exe$/i, '') + (IS_WIN ? e.toLowerCase() : ''));
      try { if (fs.statSync(f).isFile()) return f; } catch {}
    }
  }
  return null;
}
