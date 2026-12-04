// Loop agen: model → (tool-call → izin → eksekusi → hasil)* → jawaban.
import fs from 'node:fs';
import { uid, loadSettings, saveSettings } from '../config.js';
import * as engine from '../engine/index.js';
import { viaOf } from '../engine/index.js';
import { allTools, toolSpecs } from '../tools/index.js';
import { decide } from './permissions.js';
import { buildSystemPrompt } from './prompt.js';
import { Splitter, parseToolText } from './splitter.js';

const MAX_STEPS = 40;
const MODEL_RESULT_CAP = 12_000;
export const estTokens = (s) => Math.ceil(String(s).length / 3.2);
/** Konteks efektif. Model API biasanya 128k+; nilai kosong/8192 lama (bawaan lama) dianggap belum diatur. */
export const API_DEFAULT_CTX = 128000;
export const ctxOf = (m) => (m?.source === 'openai' ? (m.ctxSet || (m.ctx && m.ctx !== 8192) ? m.ctx : API_DEFAULT_CTX) : m?.ctx || 8192);

/** Pesan tersimpan → format OpenAI. */
const contentTokens = (c) => (Array.isArray(c) ? c.reduce((a, p) => a + (p.type === 'image_url' ? 700 : estTokens(p.text || '')), 0) : estTokens(c || ''));
const mimeOf = (f) => (/\.png$/i.test(f) ? 'image/png' : /\.webp$/i.test(f) ? 'image/webp' : 'image/jpeg');
export function toOpenAI(messages, opts = {}) {
  const out = [];
  let lastUser = -1; messages.forEach((m, i) => { if (m.role === 'user') lastUser = i; });
  for (const [i, m] of messages.entries()) {
    if (m.role === 'user') {
      const imgs = (m.images || []).filter((f) => fs.existsSync(f));
      if (imgs.length && i === lastUser && opts.vision !== false) { // hanya gambar terbaru dikirim ke model; yang lama cukup catatan teks
        out.push({ role: 'user', content: [{ type: 'text', text: m.content || 'Lihat gambar ini.' }, ...imgs.map((f) => ({ type: 'image_url', image_url: { url: `data:${mimeOf(f)};base64,${fs.readFileSync(f).toString('base64')}` } }))] });
      } else out.push({ role: 'user', content: imgs.length ? `${m.content}\n\n[${imgs.length} gambar dibagikan pengguna di giliran ini]` : m.content });
      continue;
    }
    if (m.role !== 'assistant') continue;
    const calls = (m.toolCalls || []);
    const msg = { role: 'assistant', content: m.content || (calls.length ? null : '') };
    if (calls.length) msg.tool_calls = calls.map((c) => ({ id: c.id, type: 'function', function: { name: c.name, arguments: typeof c.args === 'string' ? c.args : JSON.stringify(c.args || {}) } }));
    out.push(msg);
    for (const c of calls) out.push({ role: 'tool', tool_call_id: c.id, content: c.result ? String(c.result.text).slice(0, MODEL_RESULT_CAP) : '(dibatalkan sebelum selesai)' });
  }
  return out;
}

/** Pangkas riwayat agar muat konteks: potong keluaran tool lama dulu, lalu buang giliran tertua. */
export function fitContext(msgs, budgetTokens) {
  const total = () => msgs.reduce((a, m) => a + contentTokens(m.content) + (m.tool_calls ? estTokens(JSON.stringify(m.tool_calls)) : 0) + 4, 0);
  if (total() <= budgetTokens) return msgs;
  const out = msgs.map((m) => ({ ...m }));
  const sys = out[0]?.role === 'system' ? 1 : 0;
  const tot = () => out.reduce((a, m) => a + contentTokens(m.content) + (m.tool_calls ? estTokens(JSON.stringify(m.tool_calls)) : 0) + 4, 0);
  for (let i = sys; i < out.length - 6 && tot() > budgetTokens; i++) {
    if (out[i].role === 'tool' && out[i].content.length > 500) out[i].content = out[i].content.slice(0, 400) + '\n… (keluaran lama dipotong untuk menghemat konteks)';
  }
  while (tot() > budgetTokens && out.length - sys > 3) {
    out.splice(sys, 1);
    while (out[sys] && (out[sys].role === 'tool' || (out[sys].role === 'assistant' && out[sys].tool_calls))) out.splice(sys, 1); // jangan tinggalkan tool tanpa pasangan
  }
  if (out[sys] && out[sys].role !== 'user') out.splice(sys, 0, { role: 'user', content: '(riwayat awal dipangkas agar muat konteks)' });
  return out;
}

function safeParse(s) {
  if (!s || !String(s).trim()) return { ok: true, value: {} };
  try { const v = JSON.parse(s); return { ok: typeof v === 'object' && v !== null, value: v }; } catch {}
  // perbaikan ringan: kutip tunggal / koma menggantung
  try { const v = JSON.parse(String(s).replace(/,\s*([}\]])/g, '$1')); return { ok: true, value: v }; } catch {}
  return { ok: false, value: null };
}

/**
 * ctx: { chat, model, signal, emit(ev), askApproval(req)→'allow'|'always'|'deny', save() }
 */
export async function runAgent(ctx) {
  const { chat, model, signal, emit, askApproval, save } = ctx;
  const cwd = chat.cwd || loadSettings().workspaces[0];
  const seen = new Map();

  for (let step = 0; step < MAX_STEPS; step++) {
    if (signal.aborted) return 'aborted';
    const tools = allTools();
    const sys = { role: 'system', content: buildSystemPrompt({ cwd, toolNames: tools.map((t) => t.name), mode: ctx.mode }) };
    const specs = toolSpecs(tools);
    const budget = Math.floor(ctxOf(model) * 0.8) - estTokens(JSON.stringify(specs)) - 600;
    const messages = fitContext([sys, ...toOpenAI(chat.messages, { vision: !!(model.mmprojPath || model.source === 'openai' || viaOf(model) === 'ollama') })], Math.max(1500, budget));

    const msg = { id: uid('m_'), role: 'assistant', content: '', thinking: '', toolCalls: [], ts: Date.now(), model: model.id };
    chat.messages.push(msg);
    emit({ type: 'assistant_start', id: msg.id });
    const split = new Splitter();
    let native = null; let usage = null; let finish = null;
    const t0 = Date.now();
    try {
      for await (const ev of engine.stream(model, { messages, tools: specs, signal, temperature: 0.6 })) {
        if (ev.type === 'text') for (const o of split.push(ev.delta)) apply(o);
        else if (ev.type === 'thinking') apply(ev);
        else if (ev.type === 'tool_calls') native = ev.calls;
        else if (ev.type === 'done') { usage = ev.usage; finish = ev.finish; }
      }
      for (const o of split.flush()) apply(o);
    } catch (e) {
      if (signal.aborted) { finalize(); return 'aborted'; }
      msg.error = e.message;
      finalize();
      throw e;
    }
    function apply(o) {
      if (o.type === 'text') { msg.content += o.delta; emit({ type: 'text', id: msg.id, delta: o.delta }); }
      else { msg.thinking += o.delta; emit({ type: 'thinking', id: msg.id, delta: o.delta }); }
    }
    function finalize() {
      msg.stats = { ms: Date.now() - t0, tokens: usage?.completion_tokens ?? estTokens(msg.content + msg.thinking), promptTokens: usage?.prompt_tokens ?? null, finish };
      emit({ type: 'assistant_end', id: msg.id, stats: msg.stats });
      save();
    }

    let calls = (native || []).map((c) => ({ id: c.id || uid('t_'), name: c.name, args: c.args }));
    if (!calls.length && split.toolTexts.length) calls = split.toolTexts.flatMap(parseToolText).map((c) => ({ id: uid('t_'), ...c }));
    msg.content = msg.content.replace(/\n{3,}/g, '\n\n').trimEnd();
    if (!calls.length) { finalize(); return finish === 'length' ? 'length' : 'done'; }

    msg.toolCalls = calls.map((c) => ({ id: c.id, name: c.name, args: c.args, status: 'pending', result: null }));
    finalize();
    for (const call of msg.toolCalls) {
      if (signal.aborted) return 'aborted';
      await execCall(call);
    }
    save();
  }
  return 'max_steps';

  async function execCall(call) {
    const tool = allTools().find((t) => t.name === call.name);
    const parsed = safeParse(call.args);
    const started = Date.now();
    const finish = (res, status) => {
      call.status = status;
      call.result = { text: String(res.text ?? ''), isError: !!res.isError || status !== 'done', images: res.images || [], ms: Date.now() - started };
      emit({ type: 'tool_result', callId: call.id, status, result: { ...call.result, text: call.result.text.slice(0, 20_000) } });
    };
    const argsObj = parsed.value || {};
    call.desc = tool?.describe ? safe(() => tool.describe(argsObj)) : null;
    emit({ type: 'tool_call', callId: call.id, name: call.name, args: argsObj, desc: call.desc, risk: tool?.risk });

    if (!tool) {
      const near = allTools().map((t) => t.name).filter((n) => n.includes(call.name.slice(0, 5))).slice(0, 5);
      return finish({ text: `Tool "${call.name}" tidak ada.${near.length ? ` Mungkin maksudmu: ${near.join(', ')}` : ''}`, isError: true }, 'error');
    }
    if (!parsed.ok) return finish({ text: `Argumen bukan JSON valid: ${String(call.args).slice(0, 200)}. Kirim ulang dengan JSON yang benar.`, isError: true }, 'error');

    const key = `${call.name}:${JSON.stringify(argsObj)}`;
    const n = (seen.get(key) || 0) + 1; seen.set(key, n);
    if (n >= 3 && tool.risk !== 'meta') return finish({ text: 'Panggilan identik sudah diulang 3 kali tanpa kemajuan. Ubah pendekatan atau tanyakan pengguna.', isError: true }, 'error');

    const tctx = { cwd, signal, chat, emit, stream: (d) => emit({ type: 'tool_output', callId: call.id, delta: d.slice(-2000) }) };
    let verdict = safe(() => decide(tool, argsObj, tctx)) || { decision: 'ask' };
    if (verdict.decision === 'deny') return finish({ text: `Ditolak oleh kebijakan keamanan: ${verdict.reason}`, isError: true }, 'denied');
    if (verdict.decision === 'ask') {
      call.status = 'waiting';
      emit({ type: 'tool_waiting', callId: call.id });
      const ans = await askApproval({ callId: call.id, name: call.name, args: argsObj, desc: call.desc, reason: verdict.reason, danger: !!verdict.danger, risk: tool.risk });
      if (signal.aborted) return finish({ text: 'Dibatalkan.', isError: true }, 'denied');
      if (ans === 'deny') return finish({ text: 'Pengguna menolak tindakan ini. Jangan ulangi; tanyakan apa yang diinginkan.', isError: true }, 'denied');
      if (ans === 'always' && !verdict.danger && call.name !== 'run_command') {
        const cur = loadSettings().alwaysAllow;
        if (!cur.includes(call.name)) saveSettings({ alwaysAllow: [...cur, call.name] });
      }
    }
    call.status = 'running';
    emit({ type: 'tool_running', callId: call.id });
    try {
      const res = await tool.run(argsObj, tctx);
      finish(res, res.isError ? 'error' : 'done');
    } catch (e) {
      finish({ text: `Galat: ${e.message || e}`, isError: true }, signal.aborted ? 'denied' : 'error');
    }
  }
}

function safe(fn) { try { return fn(); } catch { return null; } }
