// Alur "pasang model" ala Steam: unduh → verifikasi → (pasang mesin) → siapkan → muat → siap, lalu lanjutkan perintah tertunda.
import fs from 'node:fs';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { DIRS, loadSettings, saveSettings, atomicWrite, readJson, uid, modelsRoot, toStored } from '../config.js';
import { downloadFile, copyFileProgress, Speedo, PausedError, sha256File, isGguf } from './downloader.js';
import { addModel, listModels, slug, removeModel } from './registry.js';
import { hfBase } from './hf.js';
import { installRuntime } from '../engine/runtime.js';
import { installOllama } from '../engine/ollama.js';
import { findBinary, prepare, engineKind } from '../engine/index.js';
const VIA = ['llama.cpp', 'ollama'];
const pickVia = (v) => (VIA.includes(v) ? v : null);

export const events = new EventEmitter();
const jobs = new Map();
const running = new Map(); // id -> { ctl, speedo }
const jobsFile = () => path.join(DIRS.partial, 'jobs.json');

const STAGES_MODEL = ['unduh', 'verifikasi', 'siapkan', 'muat', 'siap'];
export const STAGE_LABEL = { salin: 'Menyalin', unduh: 'Mengunduh', verifikasi: 'Memverifikasi', mesin: 'Memasang mesin', siapkan: 'Menyiapkan model', muat: 'Memuat ke memori', siap: 'Siap' };

function persist() {
  try {
    const list = [...jobs.values()].filter((j) => !['ready', 'canceled'].includes(j.state)).map(strip);
    atomicWrite(jobsFile(), JSON.stringify(list));
  } catch {}
}
const strip = (j) => { const { _tmp, ...rest } = j; return rest; };
export const listJobs = () => [...jobs.values()].map(strip).sort((a, b) => b.createdAt - a.createdAt);
export const getJob = (id) => (jobs.has(id) ? strip(jobs.get(id)) : null);

let lastEmit = 0;
function emit(job, force = false) {
  const now = Date.now();
  if (!force && now - lastEmit < 200) return;
  lastEmit = now;
  events.emit('update', strip(job));
}

export function resetJobs() { jobs.clear(); }
export function restoreJobs() {
  for (const j of readJson(jobsFile(), [])) {
    if (['downloading', 'verifying', 'preparing', 'loading', 'queued'].includes(j.state)) { j.state = 'paused'; j.speed = 0; j.eta = null; j.note = 'Dilanjutkan dari sesi sebelumnya — tekan Lanjut.'; }
    jobs.set(j.id, j);
  }
}

export function diskFree(dir = modelsRoot()) {
  try {
    fs.mkdirSync(dir, { recursive: true }); const s = fs.statfsSync(dir); return Number(s.bavail) * Number(s.bsize); } catch { return null; }
}

/**
 * plan = hasil planFromInput().chosen  ({name, quant, size, files:[{path,size,sha256,url}]})
 * options: { name, repo, ctx, gpuLayers, makeActive, continuation, mmproj }
 */
export function createModelJob(plan, options = {}) {
  const name = (options.name || plan.name).trim();
  const id = uid('j_');
  const dirName = slug(name);
  const total = plan.files.reduce((s, f) => s + (f.size || 0), 0);
  const need = total - (options.alreadyHave || 0);
  const via = pickVia(options.via);
  // llama.cpp: unduh ke folder model NeVa. Ollama: unduh ke folder GGUF khusus (Ollama menyalin ke penyimpanannya sendiri; berkas ini boleh dihapus atau dibiarkan).
  const root = via === 'ollama' ? DIRS.ollamaGguf : modelsRoot();
  const free = diskFree(root);
  if (free != null && total && free < need * 1.02 + 256 * 1024 * 1024) {
    throw new Error(`Ruang disk kurang: butuh ± ${(need / 1e9).toFixed(1)} GB, tersisa ${(free / 1e9).toFixed(1)} GB di ${root}.`);
  }
  const job = {
    id, kind: 'model', name, repo: options.repo || null, quant: plan.quant || null,
    files: plan.files.map((f) => ({ name: path.basename(f.path), url: f.url, size: f.size || 0, sha256: f.sha256 || null, done: 0 })),
    mmproj: options.mmproj ? { name: path.basename(options.mmproj.path), url: options.mmproj.url, size: options.mmproj.size || 0, sha256: options.mmproj.sha256 || null, done: 0 } : null,
    dir: dirName, root, total, done: 0, speed: 0, eta: null,
    stages: STAGES_MODEL.slice(), stage: 'unduh', state: 'queued', error: null, note: null,
    opts: { ctx: options.ctx || 8192, gpuLayers: options.gpuLayers ?? null, makeActive: options.makeActive !== false, via },
    continuation: options.continuation || null, modelId: null, createdAt: Date.now(),
  };
  jobs.set(id, job);
  persist();
  emit(job, true);
  setImmediate(() => run(id));
  return strip(job);
}

/**
 * Impor berkas GGUF yang sudah ada di disk. info = hasil inspectLocal(); options: { name, mode: 'link'|'copy'|'move', ctx, gpuLayers, makeActive, continuation }
 * link = dipakai di lokasi aslinya (tanpa menyalin 10+ GB); copy = salin ke penyimpanan NeVa; move = pindahkan.
 */
export function createLocalJob(info, options = {}) {
  // Tanpa mode eksplisit: Ollama → berkas tetap di lokasi asal (link); llama.cpp → disalin ke folder model NeVa (copy).
  const mode = ['link', 'copy', 'move'].includes(options.mode) ? options.mode : (pickVia(options.via) === 'ollama' ? 'link' : 'copy');
  const name = (options.name || info.name).trim();
  const total = info.parts.reduce((s, f) => s + f.size, 0);
  if (mode === 'copy') {
    const free = diskFree();
    if (free != null && free < total * 1.02 + 256 * 1024 * 1024) throw new Error(`Ruang disk kurang untuk menyalin: butuh ± ${(total / 1e9).toFixed(1)} GB, tersisa ${(free / 1e9).toFixed(1)} GB. Pilih "Pakai di tempat".`);
  }
  const job = {
    id: uid('j_'), kind: 'model', name, repo: null, quant: info.quant || null,
    files: info.parts.map((f) => ({ name: path.basename(f.path), src: f.path, size: f.size, sha256: null, done: 0 })), mmproj: null,
    local: { mode }, dir: mode === 'link' ? null : slug(name), root: modelsRoot(), total, done: 0, speed: 0, eta: null,
    stages: mode === 'link' ? ['verifikasi', 'siapkan', 'muat', 'siap'] : ['salin', 'verifikasi', 'siapkan', 'muat', 'siap'],
    stage: mode === 'link' ? 'verifikasi' : 'salin', state: 'queued', error: null, note: null,
    opts: { ctx: options.ctx || 8192, gpuLayers: options.gpuLayers ?? null, makeActive: options.makeActive !== false, via: pickVia(options.via) },
    continuation: options.continuation || null, modelId: null, createdAt: Date.now(),
  };
  jobs.set(job.id, job); persist(); emit(job, true);
  setImmediate(() => run(job.id));
  return strip(job);
}

export function createEngineJob(which = 'llama') {
  const job = { id: uid('j_'), kind: 'engine', engine: which === 'ollama' ? 'ollama' : 'llama', name: which === 'ollama' ? 'Ollama' : 'Mesin llama.cpp', stages: ['mesin', 'siap'], stage: 'mesin', state: 'queued', total: 0, done: 0, speed: 0, eta: null, files: [], error: null, createdAt: Date.now(), continuation: null };
  jobs.set(job.id, job);
  emit(job, true);
  setImmediate(() => run(job.id));
  return strip(job);
}

const hfHeaders = (url) => {
  const t = loadSettings().hfToken;
  try { const h = new URL(url).hostname; if (t && (h.endsWith('huggingface.co') || h === 'hf.co' || h === new URL(hfBase()).hostname)) return { Authorization: `Bearer ${t}` }; } catch {}
  return {};
};

async function ensureEngine(job, signal) {
  const via = job.opts.via || (engineKind() === 'ollama' ? 'ollama' : 'llama.cpp');
  if (via !== 'llama.cpp' || findBinary()) return;
  if (!job.stages.includes('mesin')) job.stages.splice(job.stages.indexOf('siapkan'), 0, 'mesin');
  job.stage = 'mesin'; job.state = 'preparing'; job.note = 'Mesin llama.cpp belum ada — memasangnya dulu.';
  const speedo = new Speedo();
  const base = { total: job.total, done: job.done };
  emit(job, true);
  await installRuntime({
    signal,
    progress: (p) => {
      if (p.delta) speedo.add(p.delta);
      job.note = p.label; job.engineDone = p.done; job.engineTotal = p.total; job.speed = speedo.bps;
      job.eta = p.total && job.speed ? (p.total - p.done) / job.speed : null;
      emit(job);
    },
  });
  job.engineDone = job.engineTotal = 0; job.speed = 0; job.eta = null; job.note = null;
  void base;
}

async function run(id) {
  const job = jobs.get(id);
  if (!job || running.has(id)) return;
  const ctl = new AbortController();
  const speedo = new Speedo();
  running.set(id, { ctl, speedo });
  try {
    if (job.kind === 'engine') {
      job.state = 'preparing';
      await ensureEngineForce(job, ctl.signal);
      job.stage = 'siap'; job.state = 'ready'; job.note = null;
      emit(job, true); persist();
      return;
    }
    await runModel(job, ctl, speedo);
  } catch (e) {
    if (e instanceof PausedError || ctl.signal.aborted) {
      if (job.state !== 'canceled') { job.state = 'paused'; job.speed = 0; job.eta = null; }
    } else {
      job.state = 'error'; job.error = e.message || String(e); job.speed = 0; job.eta = null;
    }
    emit(job, true);
  } finally {
    running.delete(id);
    persist();
  }
}

async function ensureEngineForce(job, signal) {
  const speedo = new Speedo();
  const install = job.engine === 'ollama' ? installOllama : installRuntime;
  await install({
    signal,
    progress: (p) => { if (p.delta) speedo.add(p.delta); job.note = p.label; job.done = p.done || 0; job.total = p.total || 0; job.speed = speedo.bps; job.eta = job.speed && p.total ? (p.total - p.done) / job.speed : null; emit(job); },
  });
}

async function runModel(job, ctl, speedo) {
  const local = job.local;
  const dir = job.dir ? path.join(job.root || DIRS.models, job.dir) : null;
  if (dir && !(local?.mode === 'move' && false)) fs.mkdirSync(dir, { recursive: true });
  const all = [...job.files, ...(job.mmproj ? [job.mmproj] : [])];
  job.total = all.reduce((s, f) => s + (f.size || 0), 0);
  const loc = (f) => (local?.mode === 'link' ? f.src : path.join(dir, f.name));
  const onB = (f) => (n, meta) => {
    if (meta?.initial) { f.done = n; if (meta.size && !f.size) { f.size = meta.size; job.total = all.reduce((s, x) => s + (x.size || 0), 0); } }
    else { f.done += n; speedo.add(n); }
    job.done = all.reduce((s, x) => s + x.done, 0);
    job.speed = speedo.bps;
    job.eta = job.speed > 0 && job.total ? Math.max(0, (job.total - job.done) / job.speed) : null;
    emit(job);
  };

  if (local?.mode === 'link') {
    for (const f of all) { if (!fs.existsSync(f.src)) throw new Error(`Berkas tidak ditemukan: ${f.src} (hardisk terlepas?)`); f.done = f.size; }
    job.done = job.total;
  } else if (local) {
    // 1) Salin / pindahkan dari disk lain
    job.state = 'downloading'; job.stage = 'salin'; job.error = null; job.note = local.mode === 'move' ? 'Memindahkan…' : 'Menyalin ke penyimpanan NeVa…';
    emit(job, true);
    for (const f of all) {
      const dest = path.join(dir, f.name);
      if (!fs.existsSync(f.src) && fs.existsSync(dest)) { f.done = f.size; continue; }
      if (!fs.existsSync(f.src)) throw new Error(`Berkas tidak ditemukan: ${f.src} (hardisk terlepas?)`);
      if (local.mode === 'move') { try { fs.renameSync(f.src, dest); f.done = f.size; job.done = all.reduce((s, x) => s + x.done, 0); emit(job); continue; } catch (e) { if (e.code !== 'EXDEV') throw e; } }
      await copyFileProgress(f.src, dest, { signal: ctl.signal, onBytes: onB(f) });
      f.done = fs.statSync(dest).size;
      if (local.mode === 'move') { try { fs.rmSync(f.src, { force: true }); } catch {} }
    }
    job.done = job.total; job.speed = 0; job.eta = null; job.note = null;
  } else {
    // 1) Unduh
    job.state = 'downloading'; job.stage = 'unduh'; job.error = null; job.note = null;
    emit(job, true);
    for (const f of all) {
      const dest = path.join(dir, f.name);
      if (fs.existsSync(dest) && (!f.size || fs.statSync(dest).size === f.size)) { f.done = f.size || fs.statSync(dest).size; continue; }
      await downloadFile({ url: f.url, dest, size: f.size, signal: ctl.signal, headers: hfHeaders(f.url), onBytes: onB(f) });
      f.done = fs.statSync(dest).size;
    }
    job.done = job.total; job.speed = 0; job.eta = null;
  }

  // 2) Verifikasi (GGUF magic selalu; sha256 bila diketahui)
  job.state = 'verifying'; job.stage = 'verifikasi'; job.verified = 0;
  emit(job, true);
  const vTotal = all.filter((f) => f.sha256).reduce((s, f) => s + f.done, 0);
  job.verifyTotal = vTotal;
  for (const f of all) {
    const p = loc(f);
    if (!(await isGguf(p))) throw new Error(`${f.name} bukan berkas GGUF yang valid (mungkin halaman error/HTML terunduh).`);
    if (f.sha256) {
      const got = await sha256File(p, ctl.signal, (n) => { job.verified += n; emit(job); });
      if (got !== f.sha256) { try { fs.rmSync(p, { force: true }); } catch {} throw new Error(`Checksum ${f.name} tidak cocok — berkas rusak, dihapus. Coba unduh ulang.`); }
    }
  }

  // 3) Pasang mesin bila perlu
  job.state = 'preparing';
  await ensureEngine(job, ctl.signal);

  // 4) Daftarkan model
  job.stage = 'siapkan'; job.note = 'Mendaftarkan model…'; emit(job, true);
  let model = job.modelId ? listModels().find((m) => m.id === job.modelId) : null;
  if (!model) {
    model = addModel({
      name: job.name, source: 'local', repo: job.repo, quant: job.quant,
      files: job.files.map((f) => (local?.mode === 'link' ? f.src : toStored(path.join(job.root || DIRS.models, job.dir, f.name)))),
      mmproj: job.mmproj ? toStored(path.join(job.root || DIRS.models, job.dir, job.mmproj.name)) : null, linked: local?.mode === 'link' || undefined, localSource: !!local || undefined,
      size: job.files.reduce((s, f) => s + f.done, 0), via: job.opts.via || undefined, ctx: job.opts.ctx, gpuLayers: job.opts.gpuLayers,
    });
    job.modelId = model.id;
  }

  // 5) Muat (uji)
  job.state = 'loading'; job.stage = 'muat'; job.note = 'Memuat model ke memori — model besar bisa butuh beberapa menit…';
  emit(job, true);
  try {
    await prepare(model, { onStage: (s) => { job.note = s; emit(job); } });
  } catch (e) {
    job.state = 'error'; job.installed = true;
    job.error = `Model terpasang, tapi gagal dimuat: ${e.message}`;
    emit(job, true);
    return;
  }

  // 6) Siap
  if (job.opts.makeActive) saveSettings({ activeModel: model.id });
  job.stage = 'siap'; job.state = 'ready'; job.note = null; job.error = null;
  emit(job, true);
  persist();
  events.emit('ready', strip(job), model);
}

export function pause(id) {
  const r = running.get(id);
  const j = jobs.get(id);
  if (!j) return false;
  if (r) r.ctl.abort();
  else if (['queued', 'downloading'].includes(j.state)) { j.state = 'paused'; emit(j, true); }
  return true;
}

export function resume(id) {
  const j = jobs.get(id);
  if (!j || running.has(id)) return false;
  if (!['paused', 'error'].includes(j.state)) return false;
  j.state = 'queued'; j.error = null; emit(j, true);
  setImmediate(() => run(id));
  return true;
}

export function cancel(id, { removeFiles = true } = {}) {
  const j = jobs.get(id);
  if (!j) return false;
  j.state = 'canceled';
  const r = running.get(id);
  if (r) r.ctl.abort();
  if (removeFiles && j.dir && !j.modelId && j.local?.mode !== 'move') { try { fs.rmSync(path.join(j.root || DIRS.models, j.dir), { recursive: true, force: true }); } catch {} }
  emit(j, true);
  setTimeout(() => { jobs.delete(id); persist(); }, 1500);
  persist();
  return true;
}

export function dismiss(id) { const j = jobs.get(id); if (!j || running.has(id)) return false; jobs.delete(id); persist(); return true; }

export { removeModel };
