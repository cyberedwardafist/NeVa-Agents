// Fasad mesin: llama.cpp (bawaan), Ollama, atau server kompatibel OpenAI.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { loadSettings, DIRS } from '../config.js';
import { llama, EngineMissing, findBinary } from './llama.js';
import { chatStream } from './stream.js';
import { findOllama } from './ollama.js';
import { updateModel } from '../models/registry.js';

export { EngineMissing, findBinary };
export const engineKind = () => loadSettings().engine.kind;
/** Mesin untuk satu model: pilihan per model, kalau belum ada ikut pengaturan umum. */
export const viaOf = (model) => (model?.source === 'ollama' ? 'ollama' : model?.via || (loadSettings().engine.kind === 'ollama' ? 'ollama' : 'llama.cpp'));

export async function ollamaTags() {
  const url = loadSettings().engine.ollamaUrl.replace(/\/+$/, '');
  const r = await fetch(`${url}/api/tags`, { signal: AbortSignal.timeout(3000) });
  if (!r.ok) throw new Error(`Ollama membalas ${r.status}`);
  return (await r.json()).models || [];
}

// Model yang sedang dimuat di Ollama lewat NeVa — dilepas otomatis saat pindah ke model llama.cpp.
let ollamaLoaded = null; // { id, name }
let ollamaLastUsed = 0;
let localBusy = 0; // jumlah aliran jawaban yang sedang memakai model lokal (llama.cpp/Ollama)
export const ollamaLoadedId = () => ollamaLoaded?.id || null;
export const ollamaIdleMs = () => (ollamaLoaded ? Date.now() - ollamaLastUsed : 0);
export const localInUse = () => localBusy > 0;
export const releaseOllama = () => ollamaRelease();
async function ollamaRelease() {
  const cur = ollamaLoaded; ollamaLoaded = null;
  if (!cur) return;
  const url = loadSettings().engine.ollamaUrl.replace(/\/+$/, '');
  try { await fetch(`${url}/api/generate`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ model: cur.name, keep_alive: 0 }), signal: AbortSignal.timeout(5000) }); } catch {}
}

async function ollamaCreate(name, ggufPath, onStage) {
  const bin = findOllama()?.bin;
  if (!bin) throw new Error('Ollama belum terpasang. Pasang dari Pengaturan → Mesin & model.');
  const mf = path.join(DIRS.models, `.Modelfile-${name}`);
  fs.writeFileSync(mf, `FROM ${ggufPath}\n`);
  onStage('Mendaftarkan ke Ollama (ollama create)…');
  await new Promise((res, rej) => {
    const p = spawn(bin, ['create', name, '-f', mf], { windowsHide: true });
    let err = '';
    p.stderr.on('data', (d) => { err += d; });
    p.on('error', rej);
    p.on('exit', (c) => (c === 0 ? res() : rej(new Error(`ollama create gagal: ${err.slice(-300)}`))));
  });
  try { fs.rmSync(mf, { force: true }); } catch {}
}

function assertFiles(model) {
  const miss = (model.paths || []).filter((p) => !fs.existsSync(p));
  if (miss.length) throw new Error(`Berkas model tidak ditemukan: ${miss[0]}. Kalau dipindah atau hardisk terlepas, buka Model → “Cari berkas…” untuk menunjuk lokasi barunya.`);
}

/** Pastikan model siap dipakai → { baseUrl, apiModel, headers } */
export async function prepare(model, { onStage = () => {} } = {}) {
  const s = loadSettings().engine;
  if (model.source === 'openai') {
    // Model API membawa alamat & kunci sendiri; model lama (impor) memakai alamat/kunci global di Pengaturan.
    // API tidak memakai memori komputer → lepas model lokal (llama.cpp & Ollama), seperti saat berpindah antar mesin lokal.
    // Kecuali ada jawaban lain yang sedang berjalan di model lokal: jangan diputus di tengah jalan.
    if (!localBusy) { if (llama.proc || llama.modelId) await llama.stop(); await ollamaRelease(); }
    const baseUrl = String(model.baseUrl || s.openaiUrl || '').replace(/\/+$/, '');
    if (!baseUrl) throw new Error('Alamat API untuk model ini belum diisi. Buka Model → Atur.');
    const key = model.apiKey || s.openaiKey;
    return { baseUrl, apiModel: model.apiName || model.id, headers: key ? { Authorization: `Bearer ${key}` } : {} };
  }
  if (viaOf(model) === 'ollama') {
    const name = model.source === 'ollama' ? model.apiName : `neva-${model.id}`;
    const tags = await ollamaTags().catch(() => { throw new Error('Ollama tidak berjalan di ' + s.ollamaUrl); });
    if (!tags.some((t) => t.name === name || t.name === `${name}:latest`)) {
      if (model.source === 'ollama') throw new Error(`Model "${name}" tidak ada di Ollama.`);
      assertFiles(model);
      await ollamaCreate(name, model.paths[0], onStage);
    }
    if (model.source === 'local' && !model.inOllama) updateModel(model.id, { inOllama: true });
    if (llama.proc || llama.modelId) await llama.stop(); // pindah ke Ollama → lepas llama.cpp supaya memori/VRAM bebas
    ollamaLoaded = { id: model.id, name }; ollamaLastUsed = Date.now();
    return { baseUrl: `${s.ollamaUrl.replace(/\/+$/, '')}/v1`, apiModel: name, headers: {} };
  }
  assertFiles(model);
  await ollamaRelease(); // pindah ke llama.cpp → lepas model Ollama
  return llama.ensure(model, { onStage });
}

export async function unload() { await llama.stop(); await ollamaRelease(); }
export const status = () => ({ kind: engineKind(), ollamaModelId: ollamaLoadedId(), ...llama.status(), binary: findBinary() || null });

export async function* stream(model, args) {
  const target = await prepare(model);
  const local = model.source !== 'openai';
  if (local) localBusy++;
  try { yield* chatStream({ ...target, ...args }); } finally { if (local) { localBusy--; if (ollamaLoaded) ollamaLastUsed = Date.now(); } }
}

/** Jawaban sekali jadi (untuk judul chat dll.) */
export async function complete(model, messages, { signal, maxTokens = 40 } = {}) {
  let out = '';
  for await (const ev of stream(model, { messages, signal, maxTokens, temperature: 0.3 })) if (ev.type === 'text') out += ev.delta;
  return out.trim();
}
