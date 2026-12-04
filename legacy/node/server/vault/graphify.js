// graphify (https://pypi.org/project/graphifyy/): mengubah folder catatan menjadi graf pengetahuan (graph.json) lewat
// ekstraksi semantik dengan LLM. NeVa memasangnya ke venv di folder "Mesin & alat" (bukan ke Python sistem), lalu
// menjalankannya pada vault Obsidian memakai model lokal NeVa sendiri lewat endpoint kompatibel OpenAI.
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { EventEmitter } from 'node:events';
import { DIRS, IS_WIN, loadSettings, atomicWrite, readJson } from '../config.js';
import { whichOnPath } from '../engine/runtime.js';
import * as engine from '../engine/index.js';
import { getModel, listModels } from '../models/registry.js';

export const events = new EventEmitter();
const state = { phase: 'idle', started: 0, finished: 0, error: null, log: [], mode: null, what: null };
const say = (t) => { for (const line of String(t).split(/\r?\n/)) { if (!line.trim()) continue; state.log.push(line.slice(0, 400)); } if (state.log.length > 300) state.log.splice(0, state.log.length - 300); events.emit('update', publicState()); };
const publicState = () => ({ phase: state.phase, started: state.started, finished: state.finished, error: state.error, mode: state.mode, what: state.what, tail: state.log.slice(-8) });
export const status = () => ({ ...publicState(), ...detect(), built: builtInfo() });
export const logLines = () => state.log.slice();

const venvDir = () => path.join(DIRS.engine, 'graphify-venv');
const venvBin = (n) => path.join(venvDir(), IS_WIN ? 'Scripts' : 'bin', IS_WIN ? `${n}.exe` : n);
const builtFile = () => path.join(DIRS.graph, 'neva-graphify.json');
export const graphJsonPath = () => path.join(DIRS.graph, 'graphify-out', 'graph.json');
export const builtInfo = () => readJson(builtFile(), null);

let pyCache = { at: 0, v: undefined };
function findPython() {
  if (Date.now() - pyCache.at < 60_000 && pyCache.v !== undefined) return pyCache.v;
  const v = scanPython(); pyCache = { at: Date.now(), v }; return v;
}
function scanPython() {
  for (const c of IS_WIN ? ['python', 'py', 'python3'] : ['python3', 'python']) {
    try {
      const r = spawnSync(c, ['-c', 'import sys;print("%d.%d"%sys.version_info[:2])'], { encoding: 'utf8', timeout: 8000, windowsHide: true });
      const v = (r.stdout || '').trim();
      if (r.status === 0 && /^\d+\.\d+$/.test(v)) { const [a, b] = v.split('.').map(Number); if (a > 3 || (a === 3 && b >= 10)) return { cmd: c, version: v }; }
    } catch {}
  }
  return null;
}

export function detect() {
  const custom = loadSettings().vault?.graphifyPath;
  let cmd = null; let source = null;
  if (custom && fs.existsSync(custom)) { cmd = custom; source = 'custom'; }
  else if (fs.existsSync(venvBin('graphify'))) { cmd = venvBin('graphify'); source = 'neva'; }
  else { const w = whichOnPath(IS_WIN ? 'graphify.exe' : 'graphify') || whichOnPath('graphify'); if (w) { cmd = w; source = 'path'; } }
  const py = cmd ? null : findPython();
  return { installed: !!cmd, cmd, source, python: py?.version || null, canInstall: !!py };
}

function run(cmd, args, { env = {}, cwd } = {}) {
  return new Promise((resolve, reject) => {
    say(`$ ${path.basename(cmd)} ${args.join(' ')}`);
    const p = spawn(cmd, args, { cwd, env: { ...process.env, PYTHONIOENCODING: 'utf-8', PYTHONUTF8: '1', ...env }, windowsHide: true });
    state.proc = p;
    p.stdout.on('data', (d) => say(d)); p.stderr.on('data', (d) => say(d));
    p.on('error', reject);
    p.on('exit', (c, sig) => { state.proc = null; c === 0 ? resolve() : reject(new Error(sig ? `dihentikan (${sig})` : `keluar dengan kode ${c}`)); });
  });
}

const busy = () => state.phase === 'installing' || state.phase === 'building';
export function cancel() { if (state.proc) { try { state.proc.kill(); } catch {} return true; } return false; }

export async function install() {
  if (busy()) throw new Error('graphify sedang bekerja.');
  const d = detect();
  if (d.installed && d.source !== 'path') throw new Error('graphify sudah terpasang.');
  const py = findPython();
  if (!py) throw new Error('Python 3.10+ tidak ditemukan. Pasang Python dari python.org (centang “Add to PATH”), lalu coba lagi.');
  Object.assign(state, { phase: 'installing', started: Date.now(), finished: 0, error: null, log: [], what: 'Memasang graphify', mode: null }); events.emit('update', publicState());
  (async () => {
    try {
      fs.mkdirSync(DIRS.engine, { recursive: true });
      say(`Python ${py.version} ditemukan. Membuat lingkungan terisolasi di ${venvDir()}`);
      if (!fs.existsSync(venvBin('python'))) await run(py.cmd, ['-m', 'venv', venvDir()]);
      const pip = path.join(venvDir(), IS_WIN ? 'Scripts' : 'bin', IS_WIN ? 'python.exe' : 'python');
      await run(pip, ['-m', 'pip', 'install', '--upgrade', 'graphifyy']);
      if (!fs.existsSync(venvBin('graphify'))) throw new Error('Pemasangan selesai tetapi perintah graphify tidak ditemukan.');
      state.phase = 'idle'; state.finished = Date.now(); say('graphify siap dipakai.');
    } catch (e) { state.phase = 'error'; state.error = e.message; state.finished = Date.now(); say(`Gagal: ${e.message}`); }
  })();
  return publicState();
}

/**
 * Bangun graf dari vault. mode 'llm' = ekstraksi semantik memakai model NeVa (catatan Markdown butuh LLM);
 * mode 'kode' = hanya berkas kode di vault (tanpa LLM).
 */
export async function build({ mode, modelId } = {}) {
  if (busy()) throw new Error('graphify sedang bekerja.');
  const d = detect(); if (!d.installed) throw new Error('graphify belum terpasang. Tekan “Pasang graphify” dulu.');
  mode = mode || loadSettings().vault?.graphifyMode || 'llm';
  const env = {}; const args = ['extract', DIRS.vault, '--out', DIRS.graph];
  let model = null;
  if (mode === 'llm') {
    model = getModel(modelId) || getModel(loadSettings().activeModel) || listModels()[0];
    if (!model) throw new Error('Butuh model lokal untuk ekstraksi semantik. Pasang/aktifkan model di halaman Model, atau pilih mode “hanya kode”.');
  } else args.push('--code-only');
  Object.assign(state, { phase: 'building', started: Date.now(), finished: 0, error: null, log: [], what: 'Membangun graf pengetahuan', mode }); events.emit('update', publicState());
  (async () => {
    try {
      fs.mkdirSync(DIRS.graph, { recursive: true });
      if (mode === 'llm') {
        say(`Menyiapkan model ${model.name}…`);
        const t = await engine.prepare(model, { onStage: (s) => say(s) });
        Object.assign(env, { OPENAI_BASE_URL: t.baseUrl, OPENAI_MODEL: t.apiModel, OPENAI_API_KEY: t.headers?.Authorization?.replace(/^Bearer\s+/i, '') || 'neva-lokal' });
        const budget = Math.max(1500, Math.min(60000, Math.floor((model.ctx || 8192) * 0.4)));
        args.push('--backend', 'openai', '--max-concurrency', '1', '--api-timeout', '1800', '--token-budget', String(budget));
        say(`Model lokal dipakai lewat ${t.baseUrl} (anggaran ${budget} token per potongan).`);
      }
      await run(d.cmd, args, { env, cwd: DIRS.graph });
      // laporan teks (GRAPH_REPORT.md) ikut masuk ke vault supaya terbaca di Obsidian
      try {
        await run(d.cmd, ['cluster-only', DIRS.graph, '--no-viz', '--no-label'], { env, cwd: DIRS.graph });
        const rep = path.join(DIRS.graph, 'graphify-out', 'GRAPH_REPORT.md');
        if (fs.existsSync(rep)) { fs.mkdirSync(path.join(DIRS.vault, 'Pengetahuan'), { recursive: true }); atomicWrite(path.join(DIRS.vault, 'Pengetahuan', 'GRAPH_REPORT.md'), `---\ntags: ["neva", "pengetahuan", "graphify"]\n---\n${fs.readFileSync(rep, 'utf8')}`); }
      } catch (e) { say(`(laporan dilewati: ${e.message})`); }
      const g = readJson(graphJsonPath(), null);
      if (!g) throw new Error('graphify selesai tetapi graph.json tidak ditemukan.');
      atomicWrite(builtFile(), JSON.stringify({ at: Date.now(), mode, nodes: g.nodes?.length || 0, links: (g.links || g.edges || []).length, ms: Date.now() - state.started, model: model?.name || null }));
      state.phase = 'idle'; state.finished = Date.now(); say(`Selesai: ${g.nodes?.length || 0} simpul, ${(g.links || []).length} hubungan.`);
    } catch (e) { state.phase = 'error'; state.error = e.message; state.finished = Date.now(); say(`Gagal: ${e.message}`); }
  })();
  return publicState();
}

/** Graf graphify untuk digabung ke tampilan neuron (null bila belum pernah dibangun). */
export function loadGraph() {
  const f = graphJsonPath();
  try {
    const st = fs.statSync(f); const g = JSON.parse(fs.readFileSync(f, 'utf8'));
    return { graph: { nodes: g.nodes || [], links: g.links || g.edges || [] }, builtAt: st.mtimeMs, sig: `${st.mtimeMs}:${st.size}` };
  } catch { return null; }
}

/** `graphify query` pada graf yang sudah dibangun (untuk alat graph_query). */
export function query(question, { budget = 1800, timeoutMs = 60000 } = {}) {
  const d = detect(); const f = graphJsonPath();
  if (!d.installed || !fs.existsSync(f)) return Promise.resolve(null);
  return new Promise((resolve) => {
    const p = spawn(d.cmd, ['query', question, '--graph', f, '--budget', String(budget)], { windowsHide: true, env: { ...process.env, PYTHONIOENCODING: 'utf-8', PYTHONUTF8: '1' } });
    let out = ''; const t = setTimeout(() => p.kill(), timeoutMs);
    p.stdout.on('data', (x) => { out += x; }); p.stderr.on('data', (x) => { out += x; });
    p.on('error', () => resolve(null)); p.on('exit', () => { clearTimeout(t); resolve(out.trim() || null); });
  });
}
