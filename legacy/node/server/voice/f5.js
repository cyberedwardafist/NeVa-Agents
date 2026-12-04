// F5-TTS (suara balasan, kloning dari rekaman) + distil-whisper (pendengaran) lewat satu sidecar Python.
// Semua ada di dalam folder suara: venv, model (cache/huggingface), dan profil suara (referensi/<id>/).
//   pemasangan : python sistem -> venv -> torch -> f5-tts + faster-whisper -> cek -> unduh model (progres per langkah)
//   profil suara: unggah rekaman -> dibersihkan/dipotong -> ditranskrip -> model dimuat -> contoh suara dibuat (progres per langkah)
import fs from 'node:fs';
import path from 'node:path';
import net from 'node:net';
import { fileURLToPath } from 'node:url';
import { spawn, spawnSync } from 'node:child_process';
import { DIRS, IS_WIN, loadSettings, saveSettings, uid, atomicWrite, readJson } from '../config.js';

/** Folder jenis data “Suara” (dipilih pengguna di Pengaturan → Memori & penyimpanan; bisa berubah saat data dipindah). */
export const voiceRoot = () => DIRS.voice;
const here = path.dirname(fileURLToPath(import.meta.url));
const SRC_SCRIPT = () => process.env.NEVA_VOICE_SCRIPT || path.join(here, 'py', 'neva_voice.py');
const VENV = () => path.join(voiceRoot(), 'venv');
const RUN_SCRIPT = () => path.join(voiceRoot(), 'py', 'neva_voice.py');
const REF_DIR = () => path.join(voiceRoot(), 'referensi');
const CACHE = () => process.env.HF_HOME || path.join(DIRS.cache, 'huggingface');

export const STT_MODELS = [
  ['distil-large-v3', 'distil-large-v3 (paling akurat, ±1,5 GB, hanya Inggris)'],
  ['distil-medium.en', 'distil-medium.en (lebih ringan, hanya Inggris)'],
  ['distil-small.en', 'distil-small.en (paling ringan, hanya Inggris)'],
  ['large-v3-turbo', 'large-v3-turbo (bukan distil, tapi multibahasa termasuk Indonesia)'],
];
export const TTS_PRESETS = [
  ['indof5', 'IndoF5 — bahasa Indonesia (disarankan)'],
  ['f5v1', 'F5-TTS v1 — Inggris & Mandarin'],
  ['custom', 'Kustom — pilih berkas model sendiri'],
];
const ENGLISH_ONLY = (m) => /^distil-/.test(m);
export const sttIsEnglishOnly = ENGLISH_ONLY;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const freePort = () => new Promise((res, rej) => { const s = net.createServer(); s.once('error', rej); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => res(p)); }); });
const cfg = () => loadSettings().voice;

// ---------------------------------------------------------------- lokasi python
export function venvPython() {
  if (process.env.NEVA_VOICE_PYTHON) return process.env.NEVA_VOICE_PYTHON;
  return IS_WIN ? path.join(VENV(), 'Scripts', 'python.exe') : path.join(VENV(), 'bin', 'python');
}
const hasEngineFiles = () => { try { return fs.existsSync(venvPython()) && fs.existsSync(path.join(voiceRoot(), '.f5-ok')); } catch { return false; } };
export const engineInstalled = () => !!process.env.NEVA_VOICE_PYTHON || hasEngineFiles();

function tryRun(cmd, args, timeout = 6000) {
  try { const r = spawnSync(cmd, args, { encoding: 'utf8', timeout, windowsHide: true }); return r.status === 0 ? `${r.stdout || ''}${r.stderr || ''}`.trim() : null; } catch { return null; }
}
/** Python sistem 3.10–3.13 (utamakan 3.12/3.11/3.10). */
export function findSystemPython() {
  const cands = IS_WIN
    ? [['py', ['-3.12']], ['py', ['-3.11']], ['py', ['-3.10']], ['python', []], ['python3', []], ['py', ['-3']]]
    : [['python3.12', []], ['python3.11', []], ['python3.10', []], ['python3', []], ['python', []]];
  for (const [cmd, pre] of cands) {
    const out = tryRun(cmd, [...pre, '--version']); const m = out?.match(/Python (\d+)\.(\d+)/);
    if (m && +m[1] === 3 && +m[2] >= 10 && +m[2] <= 13) return { cmd, pre, version: `${m[1]}.${m[2]}` };
  }
  return null;
}
/** Pilih indeks PyTorch dari versi CUDA yang dilaporkan nvidia-smi (null = CPU). */
export function torchIndexFor(smiText) {
  const m = String(smiText || '').match(/CUDA Version:\s*(\d+)\.(\d+)/i); if (!m) return null;
  const v = +m[1] * 100 + +m[2];
  if (v >= 1206) return 'https://download.pytorch.org/whl/cu126';
  if (v >= 1204) return 'https://download.pytorch.org/whl/cu124';
  if (v >= 1201) return 'https://download.pytorch.org/whl/cu121';
  return null;
}
const detectTorchIndex = () => torchIndexFor(tryRun('nvidia-smi', []));
/** Ringkas baris keluaran pip jadi keterangan pendek. */
export function pipDetail(line) {
  const s = String(line || '').trim(); if (!s) return null;
  let m;
  if ((m = s.match(/^Collecting\s+([^\s=<>!~;\[]+)/i))) return `Mengambil ${m[1]}`;
  if ((m = s.match(/^Downloading\s+(\S+?)(?:-\d[^\s/]*)?\.(?:whl|tar\.gz)\s*(\(.*\))?/i))) return `Mengunduh ${m[1]} ${m[2] || ''}`.trim();
  if (/^Installing collected packages/i.test(s)) return 'Memasang paket…';
  if (/^Successfully installed/i.test(s)) return 'Paket terpasang';
  return null;
}

// ---------------------------------------------------------------- sidecar
let sc = null; // { proc, port, ready, prog, log }
const progOf = () => (sc?.prog && Date.now() - sc.prog.at < 120_000 ? sc.prog : null);

function syncScript() {
  fs.mkdirSync(path.dirname(RUN_SCRIPT()), { recursive: true });
  fs.copyFileSync(SRC_SCRIPT(), RUN_SCRIPT());
}
export async function ensureSidecar() {
  if (!engineInstalled()) throw Object.assign(new Error('F5-TTS / distil-whisper belum dipasang. Buka Pengaturan → Suara → Pasang mesin suara.'), { code: 'NO_F5' });
  if (sc && sc.proc.exitCode == null) return sc.ready;
  syncScript();
  const port = await freePort();
  const proc = spawn(venvPython(), [RUN_SCRIPT(), 'serve', '--port', String(port)], {
    stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true,
    env: { ...process.env, PYTHONUNBUFFERED: '1', PYTHONIOENCODING: 'utf-8', HF_HOME: CACHE(), HF_HUB_DISABLE_SYMLINKS_WARNING: '1', TOKENIZERS_PARALLELISM: 'false', ...(loadSettings().hfToken ? { HF_TOKEN: loadSettings().hfToken } : {}) },
  });
  let log = ''; const cur = { proc, port, prog: null, log: () => log };
  const onLine = (l) => { log = (log + l + '\n').slice(-4000); try { const j = JSON.parse(l); if (j.phase) cur.prog = { ...j, at: Date.now() }; } catch {} };
  for (const st of [proc.stdout, proc.stderr]) { let buf = ''; st.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { onLine(buf.slice(0, i).trim()); buf = buf.slice(i + 1); } }); }
  cur.ready = (async () => {
    const t0 = Date.now();
    while (Date.now() - t0 < 60_000) {
      if (proc.exitCode != null) throw new Error(`Sidecar suara berhenti: ${log.split('\n').filter(Boolean).slice(-2).join(' ') || 'tanpa keterangan'}`);
      try { const r = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(1500) }); if (r.ok) return cur; } catch {}
      await sleep(250);
    }
    throw new Error('Sidecar suara tidak siap dalam 1 menit.');
  })();
  sc = cur;
  proc.on('exit', () => { if (sc === cur) sc = null; });
  return cur.ready;
}
export function stopSidecar() {
  const p = sc?.proc; sc = null; if (!p) return;
  if (IS_WIN) { try { spawnSync('taskkill', ['/pid', String(p.pid), '/T', '/F']); } catch {} } else { try { p.kill('SIGTERM'); } catch {} setTimeout(() => { try { p.kill('SIGKILL'); } catch {} }, 3000).unref(); }
}
process.on('exit', () => { try { if (sc?.proc) IS_WIN ? spawnSync('taskkill', ['/pid', String(sc.proc.pid), '/T', '/F']) : sc.proc.kill('SIGKILL'); } catch {} });

async function call(pathname, { method = 'POST', body, headers = {}, timeout = 600_000 } = {}) {
  const s = await ensureSidecar();
  const r = await fetch(`http://127.0.0.1:${s.port}${pathname}`, { method, body, headers, signal: AbortSignal.timeout(timeout) });
  if (!r.ok) { let m = ''; try { m = (await r.json()).error; } catch {} throw new Error(m || `Sidecar suara galat ${r.status}`); }
  return r;
}
const sttQuery = (extra = {}) => {
  const s = cfg().stt, d = s.distil || {};
  return new URLSearchParams({ model: d.model || 'distil-large-v3', lang: s.lang || '', device: d.device || 'auto', compute: d.compute || 'auto', ...extra }).toString();
};

// ---------------------------------------------------------------- STT & TTS
export async function transcribe(buf, { wake = false } = {}) {
  const s = cfg().stt; const t0 = Date.now();
  const hint = [s.hint, wake ? `Hai ${cfg().wakeWord}. Hei ${cfg().wakeWord}.` : ''].filter(Boolean).join(' ').trim().slice(0, 200);
  const r = await call(`/stt?${sttQuery(hint ? { prompt: hint } : {})}`, { body: buf, headers: { 'Content-Type': 'application/octet-stream' }, timeout: 120_000 });
  const j = await r.json();
  const text = String(j.text ?? '').replace(/\s+/g, ' ').trim();
  return { text, ms: Date.now() - t0, engine: 'distil-whisper' };
}

export function activeVoice(id) {
  const f = cfg().tts.f5 || {}; const vid = id || f.voiceId;
  return vid ? getVoice(vid) : null;
}
const ttsParams = () => { const f = cfg().tts.f5 || {}; return { preset: f.preset || 'indof5', ckpt: f.ckpt || '', vocab: f.vocab || '', device: f.device || 'auto', nfe: f.nfe || 32 }; };

export async function synthesize(text, { voiceId, speed } = {}) {
  if (!engineInstalled()) throw Object.assign(new Error('F5-TTS belum dipasang. Buka Pengaturan → Suara → Pasang mesin suara.'), { code: 'NO_F5' });
  const v = activeVoice(voiceId);
  if (!v) throw new Error('Belum ada suara F5-TTS. Unggah rekaman suara di Pengaturan → Suara.');
  if (!v.refText) throw new Error('Teks rekaman referensi masih kosong. Isi teks yang diucapkan di rekaman itu (Pengaturan → Suara).');
  const f = cfg().tts.f5 || {};
  const r = await call('/tts', { body: JSON.stringify({ ...ttsParams(), text, ref_audio: path.join(REF_DIR(), v.id, 'ref.wav'), ref_text: v.refText, speed: speed ?? f.speed ?? 1 }), headers: { 'Content-Type': 'application/json' } });
  return { audio: Buffer.from(await r.arrayBuffer()), mime: 'audio/wav', ms: Number(r.headers.get('x-neva-ms')) || 0, audioSec: Number(r.headers.get('x-neva-audio-sec')) || 0 };
}

// ---------------------------------------------------------------- profil suara
const vdir = (id) => path.join(REF_DIR(), String(id).replace(/[^\w-]/g, ''));
const metaPath = (id) => path.join(vdir(id), 'meta.json');
export function getVoice(id) { const m = readJson(metaPath(id), null); return m ? { ...m, hasSample: fs.existsSync(path.join(vdir(id), 'contoh.wav')) } : null; }
export function listVoices() {
  try { return fs.readdirSync(REF_DIR()).map(getVoice).filter(Boolean).sort((a, b) => b.createdAt - a.createdAt); } catch { return []; }
}
export function updateVoice(id, patch) {
  const m = getVoice(id); if (!m) throw new Error('Suara tidak ditemukan.');
  const next = { ...m }; delete next.hasSample;
  if (typeof patch.name === 'string' && patch.name.trim()) next.name = patch.name.trim().slice(0, 60);
  if (typeof patch.refText === 'string') { next.refText = patch.refText.trim(); next.needsReview = false; }
  atomicWrite(metaPath(id), JSON.stringify(next, null, 2));
  if (patch.refText !== undefined) fs.rmSync(path.join(vdir(id), 'contoh.wav'), { force: true }); // contoh lama tak cocok lagi
  return getVoice(id);
}
export function deleteVoice(id) {
  fs.rmSync(vdir(id), { recursive: true, force: true });
  if ((cfg().tts.f5 || {}).voiceId === id) saveSettings({ voice: { tts: { f5: { voiceId: '' } } } });
}
export const voiceFile = (id, which) => { const p = path.join(vdir(id), which === 'ref' ? 'ref.wav' : 'contoh.wav'); return fs.existsSync(p) ? p : null; };

// ---------------------------------------------------------------- pekerjaan: proses rekaman jadi suara
const jobs = new Map();
const JOB_STEPS = [['simpan', 'Menyimpan rekaman'], ['baca', 'Membersihkan & memotong suara'], ['transkrip', 'Mentranskrip ucapan'], ['model', 'Memuat model F5-TTS'], ['contoh', 'Membuat contoh suara']];
const mkSteps = (list) => list.map(([key, label]) => ({ key, label, state: 'wait', detail: '', pct: null }));
export const SAMPLE_TEXT = 'Halo, aku NeVa. Ini contoh suara hasil rekamanmu, semoga terdengar mirip.';

export function startVoiceJob(buf, { name = '', text = '', filename = 'rekaman' } = {}) {
  if (!engineInstalled()) throw Object.assign(new Error('Pasang mesin suara dulu (tombol “Pasang mesin suara”).'), { code: 'NO_F5' });
  if ([...jobs.values()].some((j) => j.state === 'running')) throw new Error('Masih ada rekaman yang diproses. Tunggu sampai selesai.');
  const id = uid('v'); const job = { id, voiceId: id, state: 'running', steps: mkSteps(JOB_STEPS), error: null, startedAt: Date.now(), name: (name || path.parse(filename).name || 'Suaraku').slice(0, 60) };
  jobs.set(id, job);
  if (jobs.size > 12) jobs.delete(jobs.keys().next().value);
  run(job, buf, text, filename).catch((e) => { const cur = job.steps.find((s) => s.state === 'run') || job.steps.find((s) => s.state === 'wait'); if (cur) { cur.state = 'err'; cur.detail = e.message; } job.state = 'error'; job.error = e.message; job.endedAt = Date.now(); });
  return view(job);
}
const view = (j) => ({ id: j.id, voiceId: j.voiceId, state: j.state, error: j.error, steps: j.steps.map((s) => ({ ...s })), elapsed: (j.endedAt || Date.now()) - j.startedAt, prog: j.steps.some((s) => s.key === 'model' && s.state === 'run') ? progOf() : null });
export const getJob = (id) => (jobs.has(id) ? view(jobs.get(id)) : null);

async function step(job, key, fn) {
  const s = job.steps.find((x) => x.key === key); s.state = 'run'; const t0 = Date.now();
  try { const r = await fn(s); s.state = s.state === 'skip' ? 'skip' : 'ok'; s.ms = Date.now() - t0; return r; } catch (e) { s.state = 'err'; s.detail = e.message; throw e; }
}
async function run(job, buf, givenText, filename) {
  const dir = vdir(job.voiceId); fs.mkdirSync(dir, { recursive: true });
  const ext = (path.extname(filename).toLowerCase().match(/^\.[a-z0-9]{1,5}$/) || ['.bin'])[0];
  try {
    await step(job, 'simpan', async (s) => { fs.writeFileSync(path.join(dir, `asli${ext}`), buf); s.detail = `${(buf.length / 1048576).toFixed(1)} MB`; });
    const prep = await step(job, 'baca', async (s) => {
      const r = await call(`/prep?out=${encodeURIComponent(path.join(dir, 'ref.wav'))}`, { body: buf, headers: { 'Content-Type': 'application/octet-stream' }, timeout: 120_000 });
      const j = await r.json(); s.detail = `${j.seconds} dtk dipakai dari ${j.original_seconds} dtk`; return j;
    });
    let refText = String(givenText || '').trim(); let needsReview = false;
    await step(job, 'transkrip', async (s) => {
      if (refText) { s.state = 'skip'; s.detail = 'Memakai teks yang kamu isi'; return; }
      const wav = fs.readFileSync(path.join(dir, 'ref.wav'));
      const r = await call(`/stt?${sttQuery()}`, { body: wav, headers: { 'Content-Type': 'application/octet-stream' }, timeout: 180_000 });
      refText = String((await r.json()).text || '').trim();
      const model = (cfg().stt.distil || {}).model || 'distil-large-v3';
      needsReview = ENGLISH_ONLY(model) && (cfg().tts.f5?.preset || 'indof5') !== 'f5v1';
      s.detail = refText ? `“${refText.slice(0, 70)}${refText.length > 70 ? '…' : ''}”` : 'Tidak ada ucapan terdeteksi';
    });
    const meta = { id: job.voiceId, name: job.name, refText, needsReview: needsReview || !refText, seconds: prep.seconds, createdAt: Date.now(), source: `asli${ext}` };
    atomicWrite(metaPath(job.voiceId), JSON.stringify(meta, null, 2));
    await step(job, 'model', async (s) => {
      const p = ttsParams(); const r = await call('/warm', { body: JSON.stringify({ what: 'tts', preset: p.preset, ckpt: p.ckpt, vocab: p.vocab, device: p.device }), headers: { 'Content-Type': 'application/json' }, timeout: 3_600_000 });
      s.detail = `${((await r.json()).ms / 1000).toFixed(1)} dtk`;
    });
    await step(job, 'contoh', async (s) => {
      if (!refText) { s.state = 'skip'; s.detail = 'Lewati: isi dulu teks rekaman, lalu coba suara'; return; }
      const r = await synthesize(SAMPLE_TEXT, { voiceId: job.voiceId });
      fs.writeFileSync(path.join(dir, 'contoh.wav'), r.audio); s.detail = `${(r.ms / 1000).toFixed(1)} dtk untuk ${r.audioSec.toFixed(1)} dtk suara`;
    });
    if (!(cfg().tts.f5 || {}).voiceId) saveSettings({ voice: { tts: { f5: { voiceId: job.voiceId } } } });
    job.state = 'done'; job.endedAt = Date.now();
  } catch (e) {
    if (!fs.existsSync(metaPath(job.voiceId))) fs.rmSync(dir, { recursive: true, force: true }); // gagal sebelum jadi profil: jangan tinggalkan sisa
    throw e;
  }
}

// ---------------------------------------------------------------- pemasangan mesin
const INSTALL_STEPS = [['python', 'Mencari Python (3.10–3.13)'], ['venv', 'Membuat lingkungan Python'], ['torch', 'Memasang PyTorch'], ['paket', 'Memasang F5-TTS & faster-whisper'], ['cek', 'Memeriksa pemasangan'], ['model-stt', 'Mengunduh model pendengaran'], ['model-tts', 'Mengunduh model suara F5-TTS']];
const inst = { state: 'idle', steps: mkSteps(INSTALL_STEPS), error: null, log: [], startedAt: 0, endedAt: 0 };
let instProc = null; let instCancelled = false;

export function installStatus() {
  return { state: inst.state, steps: inst.steps.map((s) => ({ ...s })), error: inst.error, log: inst.log.slice(-8), elapsed: inst.startedAt ? (inst.endedAt || Date.now()) - inst.startedAt : 0 };
}
export function cancelInstall() { instCancelled = true; try { instProc?.kill(); } catch {} }

function exec(cmd, args, { onLine, env, cwd } = {}) {
  return new Promise((resolve, reject) => {
    const p = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true, cwd, env: { ...process.env, PYTHONUNBUFFERED: '1', PYTHONIOENCODING: 'utf-8', HF_HOME: CACHE(), PIP_DISABLE_PIP_VERSION_CHECK: '1', ...env } });
    instProc = p; let tail = '';
    for (const st of [p.stdout, p.stderr]) { let buf = ''; st.on('data', (d) => { buf += d.toString().replace(/\r/g, '\n'); let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (l) { tail = (tail + l + '\n').slice(-1500); onLine?.(l); } } }); }
    p.on('error', reject);
    p.on('exit', (c) => { instProc = null; c === 0 ? resolve() : reject(new Error(instCancelled ? 'Dibatalkan.' : `Perintah gagal (kode ${c}): ${tail.trim().split('\n').slice(-3).join(' | ')}`)); });
  });
}
const ist = (key) => inst.steps.find((s) => s.key === key);
async function istep(key, fn) {
  const s = ist(key); s.state = 'run'; s.detail = ''; s.pct = null;
  try { await fn(s); if (s.state === 'run') s.state = 'ok'; } catch (e) { s.state = 'err'; s.detail = e.message; throw e; }
}
const logLine = (l) => { inst.log.push(l.slice(0, 200)); if (inst.log.length > 40) inst.log.shift(); };

export function startInstall() {
  if (inst.state === 'running') throw new Error('Pemasangan sedang berjalan.');
  Object.assign(inst, { state: 'running', steps: mkSteps(INSTALL_STEPS), error: null, log: [], startedAt: Date.now(), endedAt: 0 }); instCancelled = false;
  runInstall().then(() => { inst.state = 'ready'; }).catch((e) => { inst.state = instCancelled ? 'idle' : 'error'; inst.error = instCancelled ? null : e.message; }).finally(() => { inst.endedAt = Date.now(); });
  return installStatus();
}
async function runInstall() {
  fs.mkdirSync(voiceRoot(), { recursive: true });
  const vpy = venvPython(); let ready = false;
  if (fs.existsSync(vpy)) ready = await exec(vpy, [syncAndGet(), 'check'], {}).then(() => true, () => false);
  if (!ready) {
    let sys;
    await istep('python', (s) => { sys = findSystemPython(); if (!sys) throw new Error('Python 3.10–3.13 tidak ditemukan. Pasang dari python.org (centang “Add to PATH”) lalu coba lagi.'); s.detail = `Python ${sys.version}`; });
    await istep('venv', async (s) => { if (fs.existsSync(vpy)) { s.state = 'skip'; s.detail = 'Sudah ada'; return; } await exec(sys.cmd, [...sys.pre, '-m', 'venv', VENV()], { onLine: logLine }); s.detail = 'Dibuat'; });
    const pip = (args, s) => exec(vpy, ['-m', 'pip', 'install', '--progress-bar', 'off', ...args], { onLine: (l) => { logLine(l); const d = pipDetail(l); if (d) s.detail = d; } });
    await istep('torch', async (s) => {
      const idx = detectTorchIndex(); s.detail = idx ? `Memakai GPU NVIDIA (${idx.split('/').pop()})` : 'Versi CPU (tidak ada GPU NVIDIA)';
      await pip(['torch', 'torchaudio', ...(idx ? ['--index-url', idx] : [])], s); s.detail = idx ? `GPU ${idx.split('/').pop()}` : 'CPU';
    });
    await istep('paket', (s) => pip(['f5-tts', 'faster-whisper', 'huggingface_hub', 'soundfile'], s));
    await istep('cek', async (s) => { const lines = []; await exec(vpy, [syncAndGet(), 'check'], { onLine: (l) => lines.push(l) }); s.detail = lines.some((l) => /"cuda": true/.test(l)) ? 'Siap · GPU CUDA aktif' : 'Siap · berjalan di CPU (lebih lambat)'; });
    fs.writeFileSync(path.join(voiceRoot(), '.f5-ok'), new Date().toISOString());
  } else for (const k of ['python', 'venv', 'torch', 'paket', 'cek']) { const s = ist(k); s.state = 'skip'; s.detail = 'Sudah terpasang'; }

  const dl = (s) => (l) => { logLine(l); try { const j = JSON.parse(l); if (j.phase === 'unduh') { s.pct = j.total ? Math.min(100, Math.round((j.done / j.total) * 100)) : null; s.detail = `${j.name} · ${(j.done / 1048576).toFixed(0)}${j.total ? ` / ${(j.total / 1048576).toFixed(0)}` : ''} MB`; } else if (j.phase === 'gagal') s.detail = j.error; } catch {} };
  const sttModel = (cfg().stt.distil || {}).model || 'distil-large-v3';
  await istep('model-stt', async (s) => { await exec(vpy, [syncAndGet(), 'prefetch', 'stt', '--model', sttModel], { onLine: dl(s) }); s.pct = 100; s.detail = `${sttModel} siap`; });
  const f = cfg().tts.f5 || {};
  await istep('model-tts', async (s) => {
    if (f.preset === 'custom') { s.state = 'skip'; s.detail = 'Model kustom: memakai berkas milikmu'; return; }
    await exec(vpy, [syncAndGet(), 'prefetch', 'tts', '--preset', f.preset || 'indof5'], { onLine: dl(s) }); s.pct = 100; s.detail = 'Model siap';
  });
}
function syncAndGet() { syncScript(); return RUN_SCRIPT(); }

// ---------------------------------------------------------------- status untuk UI
export function status() {
  const f = cfg().tts.f5 || {}; const d = cfg().stt.distil || {};
  const voices = listVoices(); const act = voices.find((v) => v.id === f.voiceId) || null;
  return {
    installed: engineInstalled(), running: !!sc, install: installStatus(), voices, activeVoice: act?.id || '',
    sttModels: STT_MODELS, ttsPresets: TTS_PRESETS, sttModel: d.model || 'distil-large-v3', preset: f.preset || 'indof5',
    englishOnlyWarning: ENGLISH_ONLY(d.model || 'distil-large-v3') && (cfg().stt.lang || 'id') !== 'en',
    jobActive: [...jobs.values()].some((j) => j.state === 'running'), prog: progOf(), sampleText: SAMPLE_TEXT,
  };
}
export async function warmStt() {
  const d = cfg().stt.distil || {};
  await call('/warm', { body: JSON.stringify({ what: 'stt', model: d.model || 'distil-large-v3', device: d.device || 'auto', compute: d.compute || 'auto' }), headers: { 'Content-Type': 'application/json' }, timeout: 3_600_000 });
}
export const f5Ready = () => engineInstalled() && !!activeVoice()?.refText;
