// Manajer "run": agen berjalan di server (tetap jalan walau jendela ditutup); UI berlangganan lewat SSE dengan replay.
import fs from 'node:fs';
import path from 'node:path';
import { uid, loadSettings, saveSettings, DIRS } from '../config.js';
import * as store from '../store.js';
import { getModel, listModels } from '../models/registry.js';
import * as installer from '../models/installer.js';
import * as engine from '../engine/index.js';
import { runAgent } from './loop.js';

const runs = new Map(); // chatId -> run
/** Pengait: dipanggil (chat) setelah sebuah run selesai. Dipakai vault/graphify. */
export const hooks = { finish: [] };

export class RunError extends Error { constructor(code, msg) { super(msg); this.code = code; } }

export function getRun(chatId) { return runs.get(chatId) || null; }
export const activeRuns = () => [...runs.values()].filter((r) => r.state !== 'finished').map((r) => ({ chatId: r.chatId, state: r.state }));

function push(run, ev) {
  ev.seq = ++run.seq;
  run.events.push(ev);
  if (run.events.length > 4000) run.events.splice(0, run.events.length - 3000);
  for (const l of run.listeners) l(ev);
}

export function subscribe(chatId, lastSeq, listener) {
  const run = runs.get(chatId);
  if (!run) return null;
  for (const ev of run.events) if (ev.seq > lastSeq) listener(ev);
  run.listeners.add(listener);
  return () => run.listeners.delete(listener);
}

export function pickModel(chat, wantedId) {
  const s = loadSettings();
  return getModel(wantedId) || getModel(chat.modelId) || getModel(s.activeModel) || listModels()[0] || null;
}

const MODES = ['chat', 'voice', 'live', 'standby'];
function saveImages(list) {
  const out = [];
  for (const d of (Array.isArray(list) ? list : []).slice(0, 4)) {
    const m = /^data:image\/(png|jpeg|webp);base64,([A-Za-z0-9+/=]+)$/.exec(String(d || ''));
    if (!m) continue;
    const buf = Buffer.from(m[2], 'base64'); if (buf.length > 8_000_000) continue;
    fs.mkdirSync(DIRS.shots, { recursive: true });
    const f = path.join(DIRS.shots, `live-${Date.now()}-${out.length}.${m[1] === 'jpeg' ? 'jpg' : m[1]}`);
    fs.writeFileSync(f, buf); out.push(f);
  }
  return out;
}

export function startRun(chatId, { text, modelId, cwd, images, mode } = {}) {
  const chat = store.getChat(chatId);
  if (!chat) throw new RunError('NO_CHAT', 'Percakapan tidak ditemukan.');
  if (runs.get(chatId) && runs.get(chatId).state !== 'finished') throw new RunError('BUSY', 'Percakapan ini sedang dijawab.');
  const model = pickModel(chat, modelId);
  if (!model) throw new RunError('NO_MODEL', 'Belum ada model lokal terpasang.');
  if (cwd) chat.cwd = cwd;
  if (modelId) chat.modelId = model.id;
  const imgs = saveImages(images);
  mode = MODES.includes(mode) ? mode : 'chat';
  if ((text != null && String(text).trim()) || imgs.length) {
    chat.messages.push({ id: uid('m_'), role: 'user', content: String(text ?? ''), ...(imgs.length ? { images: imgs } : {}), ts: Date.now() });
    if (chat.title === 'Percakapan baru') chat.title = String(text).replace(/\s+/g, ' ').trim().slice(0, 56) || chat.title;
  }
  chat.pending = null;
  store.save(chat);

  const run = { mode, id: uid('r_'), chatId, state: 'running', seq: 0, events: [], listeners: new Set(), ctl: new AbortController(), approvals: new Map(), started: Date.now() };
  runs.set(chatId, run);
  push(run, { type: 'run_start', model: model.id });
  execute(run, chat, model).catch((e) => console.error('[run]', e));
  return { runId: run.id, modelId: model.id };
}

async function execute(run, chat, model) {
  const emit = (ev) => push(run, ev);
  const askApproval = (req) => new Promise((resolve) => {
    const id = uid('ap_');
    run.approvals.set(id, resolve);
    run.state = 'waiting_approval';
    emit({ type: 'approval', id, ...req });
    run.ctl.signal.addEventListener('abort', () => resolve('deny'), { once: true });
  }).then((a) => { run.state = 'running'; return a; });
  let outcome = 'done'; let error = null;
  try {
    emit({ type: 'status', text: 'Menyiapkan model…' });
    const target = await engine.prepare(model, { onStage: (t) => emit({ type: 'status', text: t }) });
    void target;
    emit({ type: 'status', text: null });
    outcome = await runAgent({ mode: run.mode, chat, model, signal: run.ctl.signal, emit, askApproval, save: () => store.save(chat) });
  } catch (e) {
    outcome = 'error'; error = e.message || String(e);
    if (e.code === 'ENGINE_MISSING') error = 'Mesin llama.cpp belum terpasang. Buka Model → Mesin → Pasang, atau pasang model lokal baru (mesin ikut terpasang otomatis).';
  } finally {
    store.save(chat);
    run.state = 'finished';
    push(run, { type: 'done', outcome, error });
    for (const f of hooks.finish) { try { f(chat, outcome); } catch (e) { console.error('[run-hook]', e.message); } }
    setTimeout(() => { if (runs.get(run.chatId) === run) runs.delete(run.chatId); }, 60_000).unref?.();
  }
}

export function answerApproval(chatId, approvalId, decision) {
  const run = runs.get(chatId);
  const r = run?.approvals.get(approvalId);
  if (!r) return false;
  run.approvals.delete(approvalId);
  r(decision);
  return true;
}

export function stopRun(chatId) {
  const run = runs.get(chatId);
  if (!run || run.state === 'finished') return false;
  run.ctl.abort();
  return true;
}

// Lanjutkan perintah tertunda begitu model selesai dipasang.
installer.events.on('ready', (job, model) => {
  const c = job.continuation;
  if (!c?.chatId || !store.getChat(c.chatId)) return;
  try { startRun(c.chatId, { text: c.text, modelId: model.id }); } catch (e) { console.error('[lanjut]', e.message); }
});
