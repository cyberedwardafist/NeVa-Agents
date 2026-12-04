// Mengelola proses llama-server: satu model aktif; ganti model = bongkar yang lama.
import net from 'node:net';
import fs from 'node:fs';
import { spawn, spawnSync } from 'node:child_process';
import { EventEmitter } from 'node:events';
import { loadSettings, IS_WIN } from '../config.js';
import { findInstalled, whichOnPath, BIN } from './runtime.js';

export class EngineMissing extends Error { constructor(msg = 'Mesin llama.cpp belum terpasang.') { super(msg); this.code = 'ENGINE_MISSING'; } }

export function findBinary() {
  const s = loadSettings().engine;
  if (s.llamaServerPath && fs.existsSync(s.llamaServerPath)) return s.llamaServerPath;
  const inst = findInstalled();
  if (inst) return inst.bin;
  return whichOnPath(BIN);
}

const freePort = () => new Promise((res, rej) => {
  const srv = net.createServer();
  srv.listen(0, '127.0.0.1', () => { const p = srv.address().port; srv.close(() => res(p)); });
  srv.on('error', rej);
});

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export function explainFailure(log) {
  const t = log.join('\n');
  if (/unknown model architecture|unsupported model architecture|unknown architecture/i.test(t)) return 'Mesin llama.cpp terlalu lama untuk arsitektur model ini. Perbarui mesin (Pengaturan → Mesin → Perbarui).';
  if (/out of memory|failed to allocate|cudaMalloc failed|ErrorOutOfDeviceMemory|insufficient memory/i.test(t)) return 'Memori tidak cukup. Kecilkan ukuran konteks, kurangi layer GPU, atau pilih kuantisasi lebih kecil (mis. Q3/Q4).';
  if (/failed to load model|error loading model/i.test(t)) return 'Berkas model gagal dimuat — mungkin rusak atau bukan GGUF yang didukung.';
  if (/address already in use/i.test(t)) return 'Port bentrok, coba lagi.';
  return null;
}

class LlamaManager extends EventEmitter {
  constructor() { super(); this.proc = null; this.port = 0; this.modelId = null; this.state = 'idle'; this.log = []; this.loading = null; this.helpCache = null; this.lastUsed = 0; }

  status() { return { state: this.state, modelId: this.modelId, port: this.port, pid: this.proc?.pid || null }; }

  #setState(s, extra = {}) { this.state = s; this.emit('state', { state: s, modelId: this.modelId, ...extra }); }

  supportsFit(bin) {
    if (this.helpCache != null) return this.helpCache;
    try {
      const r = spawnSync(bin, ['--help'], { timeout: 8000, encoding: 'utf8' });
      this.helpCache = /--fit\b/.test((r.stdout || '') + (r.stderr || ''));
    } catch { this.helpCache = false; }
    return this.helpCache;
  }

  buildArgs(model, bin, port) {
    const s = loadSettings().engine;
    const args = ['-m', model.paths[0], '--host', '127.0.0.1', '--port', String(port), '-c', String(model.ctx || 8192), '--jinja', '--alias', model.id];
    if (model.mmprojPath) args.push('--mmproj', model.mmprojPath);
    if (Number.isInteger(model.gpuLayers) && model.gpuLayers >= 0) args.push('-ngl', String(model.gpuLayers));
    else if (!this.supportsFit(bin)) args.push('-ngl', '99');
    const extra = `${s.extraArgs || ''} ${model.extraArgs || ''}`.trim();
    if (extra) args.push(...extra.match(/(?:[^\s"]+|"[^"]*")+/g).map((x) => x.replace(/^"|"$/g, '')));
    return args;
  }

  async ensure(model, { onStage = () => {}, timeoutMs = 15 * 60 * 1000 } = {}) {
    this.lastUsed = Date.now();
    if (this.modelId === model.id && this.state === 'ready' && this.proc && this.proc.exitCode === null) return this.base();
    if (this.loading && this.loading.id === model.id) return this.loading.promise;
    const p = this.#load(model, onStage, timeoutMs);
    this.loading = { id: model.id, promise: p };
    try { return await p; } finally { this.loading = null; }
  }

  base() { return { baseUrl: `http://127.0.0.1:${this.port}/v1`, apiModel: this.modelId, headers: {} }; }

  async #load(model, onStage, timeoutMs) {
    const bin = findBinary();
    if (!bin) throw new EngineMissing();
    for (const f of model.paths) if (!fs.existsSync(f)) throw new Error(`Berkas model hilang: ${f}`);
    await this.stop();
    this.modelId = model.id;
    this.log = [];
    this.port = await freePort();
    const args = this.buildArgs(model, bin, this.port);
    this.#setState('loading');
    onStage('Memuat model ke memori…');
    const proc = spawn(bin, args, { cwd: undefined, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    this.proc = proc;
    const push = (d) => { for (const l of d.toString().split(/\r?\n/)) if (l.trim()) { this.log.push(l); if (this.log.length > 200) this.log.shift(); } };
    proc.stdout.on('data', push); proc.stderr.on('data', push);
    let exited = null;
    proc.on('exit', (code) => { exited = code ?? -1; if (this.proc === proc) { this.proc = null; this.#setState('idle', { exited: code }); } });
    proc.on('error', (e) => { exited = -1; this.log.push(String(e)); });
    const t0 = Date.now();
    while (Date.now() - t0 < timeoutMs) {
      if (exited !== null) {
        const hint = explainFailure(this.log);
        this.#setState('error');
        throw new Error(hint || `llama-server berhenti (kode ${exited}). ${this.log.slice(-4).join(' | ')}`);
      }
      try {
        const r = await fetch(`http://127.0.0.1:${this.port}/health`, { signal: AbortSignal.timeout(1500) });
        if (r.ok) { this.#setState('ready'); return this.base(); }
      } catch {}
      await sleep(600);
    }
    await this.stop();
    throw new Error('Memuat model terlalu lama (lebih dari 15 menit).');
  }

  async stop() {
    const p = this.proc;
    if (!p) { this.modelId = null; this.state = 'idle'; return; }
    this.proc = null;
    const done = new Promise((res) => p.once('exit', res));
    if (IS_WIN) { try { spawnSync('taskkill', ['/pid', String(p.pid), '/T', '/F']); } catch {} } else { try { p.kill('SIGTERM'); } catch {} setTimeout(() => { try { p.kill('SIGKILL'); } catch {} }, 4000).unref(); }
    await Promise.race([done, sleep(5000)]);
    this.modelId = null;
    this.#setState('idle');
  }
}

export const llama = new LlamaManager();
process.on('exit', () => { try { if (llama.proc) { IS_WIN ? spawnSync('taskkill', ['/pid', String(llama.proc.pid), '/T', '/F']) : llama.proc.kill('SIGKILL'); } } catch {} });
