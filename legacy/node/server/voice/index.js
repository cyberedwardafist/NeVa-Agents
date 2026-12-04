// Suara: pengenalan ucapan (STT) dan suara balasan (TTS). Semua opsional dan lokal.
//  STT: distil-whisper (sidecar Python, faster-whisper) · whisper.cpp (whisper-server, dikelola NeVa) · server kompatibel OpenAI (/v1/audio/transcriptions) · browser (cadangan)
//  TTS: F5-TTS (sidecar Python, kloning dari rekaman suara) · browser (bawaan, tanpa pemasangan) · Piper (biner lokal) · server kompatibel OpenAI (/v1/audio/speech)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn, spawnSync } from 'node:child_process';
import { DIRS, IS_WIN, loadSettings } from '../config.js';
import { whichOnPath } from '../engine/runtime.js';
import { downloadFile } from '../models/downloader.js';
import * as f5 from './f5.js';

export const voiceDir = () => DIRS.voice;
const exe = (n) => (IS_WIN ? `${n}.exe` : n);
const cfg = () => loadSettings().voice;

const freePort = () => new Promise((res, rej) => {
  const s = net.createServer(); s.once('error', rej);
  s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => res(p)); });
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function findIn(dir, names, depth = 3) {
  try {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isFile() && names.includes(e.name.toLowerCase())) return p;
      if (e.isDirectory() && depth > 0) { const r = findIn(p, names, depth - 1); if (r) return r; }
    }
  } catch {}
  return null;
}
function findBin(custom, name) {
  if (custom && fs.existsSync(custom)) return custom;
  return findIn(path.join(DIRS.engine, name), [exe(name)]) || findIn(voiceDir(), [exe(name)]) || whichOnPath(exe(name)) || whichOnPath(name) || null;
}
export function findWhisperModel(custom) {
  if (custom && fs.existsSync(custom)) return custom;
  try {
    const f = fs.readdirSync(voiceDir()).filter((n) => /^ggml-.*\.bin$/i.test(n)).sort();
    const pref = f.find((n) => /small/i.test(n)) || f[0];
    return pref ? path.join(voiceDir(), pref) : null;
  } catch { return null; }
}
export function findPiperVoice(custom) {
  if (custom && fs.existsSync(custom)) return custom;
  try { const f = fs.readdirSync(voiceDir()).filter((n) => /\.onnx$/i.test(n)); return f[0] ? path.join(voiceDir(), f[0]) : null; } catch { return null; }
}

// ---------------- STT ----------------
function sttKind() {
  const s = cfg().stt;
  if (s.kind !== 'auto') return s.kind;
  if (f5.engineInstalled()) return 'distil-whisper';
  if (findBin(s.binary, 'whisper-server') && findWhisperModel(s.model)) return 'whisper.cpp';
  if (s.url) return 'openai';
  return 'browser';
}

let ws = null; // { proc, port, model, ready }
async function ensureWhisper() {
  const s = cfg().stt;
  const bin = findBin(s.binary, 'whisper-server'); const model = findWhisperModel(s.model);
  if (!bin) throw new Error('whisper-server tidak ditemukan. Pasang whisper.cpp lalu isi lokasinya di Pengaturan → Suara.');
  if (!model) throw new Error('Model suara (ggml-*.bin) belum ada. Pasang lewat Pengaturan → Suara.');
  if (ws && ws.proc.exitCode == null && ws.model === model && ws.bin === bin) return ws.ready;
  stopWhisper();
  const port = await freePort();
  const args = ['-m', model, '--host', '127.0.0.1', '--port', String(port), '-l', s.lang || 'id', '-nt'];
  const proc = spawn(bin, args, { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
  let log = ''; const keep = (d) => { log = (log + d).slice(-4000); };
  proc.stdout.on('data', keep); proc.stderr.on('data', keep);
  const cur = { proc, port, model, bin, log: () => log };
  cur.ready = (async () => {
    const t0 = Date.now();
    while (Date.now() - t0 < 120_000) {
      if (proc.exitCode != null) throw new Error(`whisper-server berhenti: ${log.split('\n').filter(Boolean).slice(-2).join(' ')}`);
      try { const r = await fetch(`http://127.0.0.1:${port}/`, { signal: AbortSignal.timeout(1500) }); if (r.status < 500) return cur; } catch {}
      await sleep(250);
    }
    throw new Error('whisper-server tidak siap dalam 2 menit.');
  })();
  ws = cur;
  proc.on('exit', () => { if (ws === cur) ws = null; });
  return cur.ready;
}
export const warmSTT = () => (sttKind() === 'distil-whisper' ? f5.warmStt() : ensureWhisper());
export function stopAll() { stopWhisper(); f5.stopSidecar(); }
export function stopWhisper() { try { ws?.proc.kill(); } catch {} ws = null; }

export async function transcribe(buf, { mime = 'audio/wav', wake = false, engine = '' } = {}) {
  const s = cfg().stt; const kind = engine === 'distil' ? 'distil-whisper' : sttKind(); const t0 = Date.now();
  if (kind === 'browser') { const e = new Error('Pengenalan suara lokal belum disiapkan (whisper.cpp atau server OpenAI-kompatibel).'); e.code = 'NO_STT'; throw e; }
  if (kind === 'distil-whisper') return f5.transcribe(buf, { wake });
  const form = new FormData();
  form.append('file', new Blob([buf], { type: mime }), mime.includes('wav') ? 'rekaman.wav' : 'rekaman.webm');
  form.append('language', s.lang || 'id'); form.append('response_format', 'json'); form.append('temperature', '0');
  const hint = [s.hint, wake ? `Hai ${cfg().wakeWord}. Hei ${cfg().wakeWord}.` : ''].filter(Boolean).join(' ').trim();
  if (hint) form.append('prompt', hint);
  let r;
  if (kind === 'whisper.cpp') {
    const w = await ensureWhisper();
    r = await fetch(`http://127.0.0.1:${w.port}/inference`, { method: 'POST', body: form, signal: AbortSignal.timeout(120_000) });
  } else {
    form.append('model', s.openaiModel || 'whisper-1');
    r = await fetch(`${s.url.replace(/\/+$/, '')}/v1/audio/transcriptions`, { method: 'POST', body: form, headers: s.apiKey ? { Authorization: `Bearer ${s.apiKey}` } : {}, signal: AbortSignal.timeout(120_000) });
  }
  if (!r.ok) throw new Error(`STT gagal (${r.status}): ${(await r.text()).slice(0, 160)}`);
  const j = await r.json();
  const text = String(j.text ?? '').replace(/\[[A-Z_ ]+\]|\(.*?(musik|suara|tepuk).*?\)/gi, ' ').replace(/\s+/g, ' ').trim();
  return { text, ms: Date.now() - t0, engine: kind };
}

// ---------------- TTS ----------------
export const ttsKind = () => cfg().tts.kind;

export async function synthesize(text, opts = {}) {
  const t = cfg().tts; const clean = String(text || '').trim();
  if (!clean) throw new Error('Teks kosong.');
  if ((opts.engine || t.kind) === 'f5tts') return f5.synthesize(clean, opts);
  if (t.kind === 'openai') {
    if (!t.url) throw new Error('Alamat server suara belum diisi.');
    const r = await fetch(`${t.url.replace(/\/+$/, '')}/v1/audio/speech`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', ...(t.apiKey ? { Authorization: `Bearer ${t.apiKey}` } : {}) },
      body: JSON.stringify({ model: t.openaiModel || 'tts-1', input: clean, voice: t.voice || 'alloy', response_format: 'wav', speed: t.rate || 1 }), signal: AbortSignal.timeout(120_000),
    });
    if (!r.ok) throw new Error(`TTS gagal (${r.status}): ${(await r.text()).slice(0, 160)}`);
    return { audio: Buffer.from(await r.arrayBuffer()), mime: r.headers.get('content-type') || 'audio/wav' };
  }
  if (t.kind === 'piper') {
    const bin = findBin(t.binary, 'piper'); const voice = findPiperVoice(t.model);
    if (!bin) throw new Error('Perintah piper tidak ditemukan. Isi lokasinya di Pengaturan → Suara.');
    if (!voice) throw new Error('Suara Piper (.onnx) belum ada di folder suara.');
    const out = path.join(os.tmpdir(), `neva-tts-${process.pid}-${Date.now()}.wav`);
    await new Promise((res, rej) => {
      const p = spawn(bin, ['--model', voice, '--output_file', out], { stdio: ['pipe', 'ignore', 'pipe'], windowsHide: true });
      let err = ''; p.stderr.on('data', (d) => { err = (err + d).slice(-600); });
      p.on('error', rej); p.on('exit', (c) => (c === 0 ? res() : rej(new Error(`piper gagal: ${err.trim().split('\n').pop()}`))));
      p.stdin.end(clean + '\n');
    });
    try { return { audio: fs.readFileSync(out), mime: 'audio/wav' }; } finally { fs.rmSync(out, { force: true }); }
  }
  const e = new Error('Suara browser dipakai (tanpa server).'); e.code = 'BROWSER_TTS'; throw e;
}

// ---------------- status & pemasangan model suara ----------------
const WH_SIZES = { tiny: 78, base: 148, small: 488, 'small-q5_1': 190, medium: 1530, 'large-v3-turbo-q5_0': 574 };
const install = { state: 'idle', size: null, done: 0, total: 0, error: null };
let installCtl = null;

export function status() {
  const s = cfg();
  const sk = sttKind(); const bin = findBin(s.stt.binary, 'whisper-server'); const model = findWhisperModel(s.stt.model);
  return {
    stt: { kind: sk, configured: s.stt.kind, ready: sk === 'distil-whisper' ? f5.engineInstalled() : sk === 'whisper.cpp' ? !!(bin && model) : sk === 'openai' ? !!s.stt.url : false, binary: bin, model, running: !!ws, lang: s.stt.lang },
    tts: { kind: s.tts.kind, ready: s.tts.kind === 'browser' ? true : s.tts.kind === 'f5tts' ? f5.f5Ready() : s.tts.kind === 'piper' ? !!(findBin(s.tts.binary, 'piper') && findPiperVoice(s.tts.model)) : !!s.tts.url, voice: findPiperVoice(s.tts.model) },
    wakeWord: s.wakeWord, dir: voiceDir(), sizes: WH_SIZES, install: { ...install }, f5: f5.status(),
  };
}

export function startWhisperModelInstall(size) {
  if (!WH_SIZES[size]) throw new Error('Ukuran model tidak dikenal.');
  if (install.state === 'downloading') throw new Error('Unduhan model suara sedang berjalan.');
  const base = (process.env.NEVA_HF_BASE || 'https://huggingface.co').replace(/\/+$/, '');
  const url = `${base}/ggerganov/whisper.cpp/resolve/main/ggml-${size}.bin`;
  const dest = path.join(voiceDir(), `ggml-${size}.bin`);
  fs.mkdirSync(voiceDir(), { recursive: true });
  installCtl = new AbortController();
  Object.assign(install, { state: 'downloading', size, done: 0, total: 0, error: null });
  let last = 0;
  downloadFile({ url, dest, signal: installCtl.signal, headers: loadSettings().hfToken ? { Authorization: `Bearer ${loadSettings().hfToken}` } : {}, onBytes: (n, m) => { last += n; install.done = last; if (m?.size) install.total = m.size; } })
    .then(() => { install.state = 'ready'; install.done = install.total = fs.statSync(dest).size; })
    .catch((e) => { install.state = installCtl.signal.aborted ? 'idle' : 'error'; install.error = e.message; });
  return { ...install };
}
export function cancelWhisperModelInstall() { installCtl?.abort(); }
export const probeBinary = (p) => { try { return spawnSync(p, ['--help'], { timeout: 4000 }).status != null; } catch { return false; } };
