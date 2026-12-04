// Klien SSE untuk /v1/chat/completions (kompatibel OpenAI; dipakai llama-server, Ollama, LM Studio, dan API online).
// Tahan banting untuk API online: batas waktu, ulang otomatis (429/5xx/jaringan) dengan jeda bertahap,
// cadangan tanpa stream_options bila penyedia menolaknya, dan pesan galat yang bisa dimengerti.

const RETRY_STATUS = new Set([408, 425, 429, 500, 502, 503, 504, 529]);
const noUsage = new Set(); // alamat dasar yang menolak stream_options → tidak dipakai lagi untuk alamat itu
const QUOTA = /quota|billing|credit|insufficient|balance|exceeded your current/i;
const sleepMs = (ms) => new Promise((r) => setTimeout(r, ms));

const hostOf = (u) => { try { return new URL(u).host; } catch { return String(u || ''); } };
const isLoopback = (u) => { try { const h = new URL(u).hostname.replace(/^\[|\]$/g, ''); return h === 'localhost' || h === '::1' || /^127\./.test(h); } catch { return false; } };
const abortError = () => Object.assign(new Error('Dibatalkan'), { name: 'AbortError' });

/** Pengawas waktu: membatalkan permintaan bila tak ada kabar dalam `ms`, dan ikut batal bila `signal` pengguna batal. */
function watchdog(signal) {
  const c = new AbortController();
  let t = null; let timedOut = false;
  const onAbort = () => c.abort();
  if (signal) { if (signal.aborted) c.abort(); else signal.addEventListener('abort', onAbort, { once: true }); }
  return {
    signal: c.signal,
    arm(ms) { clearTimeout(t); t = setTimeout(() => { timedOut = true; c.abort(); }, ms); t.unref?.(); },
    stop() { clearTimeout(t); signal?.removeEventListener('abort', onAbort); },
    abort() { c.abort(); },
    get timedOut() { return timedOut; },
  };
}

/** Tunggu `ms`, tapi putus segera bila pengguna membatalkan. */
async function waitAbortable(ms, signal) {
  if (signal?.aborted) throw abortError();
  await new Promise((res, rej) => {
    const t = setTimeout(() => { signal?.removeEventListener('abort', onAbort); res(); }, ms);
    const onAbort = () => { clearTimeout(t); rej(abortError()); };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

const backoff = (n) => Math.min(1000 * 2 ** (n - 1), 8000) + Math.floor(Math.random() * 300);
function retryAfterMs(headers) {
  const v = headers?.get?.('retry-after');
  if (!v) return null;
  const s = Number(v);
  if (Number.isFinite(s)) return Math.min(Math.max(s, 0) * 1000, 30_000);
  const d = Date.parse(v);
  return Number.isFinite(d) ? Math.min(Math.max(d - Date.now(), 0), 30_000) : null;
}

/** Ubah balasan galat HTTP menjadi pesan yang jelas (dengan petunjuk perbaikan). */
export function describeHttpError(status, text, host) {
  let detail = '';
  try { const j = JSON.parse(text); detail = j.error?.message || (typeof j.error === 'string' ? j.error : '') || j.message || ''; } catch { detail = text || ''; }
  detail = String(detail).replace(/\s+/g, ' ').trim().slice(0, 300);
  const lc = detail.toLowerCase();
  let msg;
  if (status === 401) msg = `Kunci API ditolak oleh ${host} (401). Periksa kunci di Model → Atur.`;
  else if (status === 402) msg = `Saldo atau kuota akun di ${host} habis (402).`;
  else if (status === 403) msg = `Akses ditolak oleh ${host} (403). Kunci tidak berhak memakai model ini, atau akun/wilayahmu dibatasi.`;
  else if (status === 404) msg = `Model atau alamat tidak ditemukan di ${host} (404). Periksa ID model dan alamat API di Model → Atur.`;
  else if (status === 429) msg = QUOTA.test(detail) ? `Kuota atau saldo di ${host} habis (429).` : `Terlalu banyak permintaan ke ${host} (429); sudah dicoba ulang beberapa kali. Tunggu sebentar lalu coba lagi.`;
  else if (status === 413 || (status === 400 && /context|too long|too many tokens|maximum|token limit|max_tokens/.test(lc))) msg = `Percakapan terlalu panjang untuk model ini (${status}). Mulai percakapan baru, atau kecilkan ukuran konteks di Model → Atur.`;
  else if (status === 400 && /tool|function/.test(lc)) msg = `Model ini tampaknya tidak mendukung pemanggilan alat / tool calling (${status}).`;
  else if (status >= 500) msg = `Server ${host} sedang bermasalah (${status}); sudah dicoba ulang beberapa kali.`;
  else msg = `Mesin model membalas ${status}.`;
  return detail ? `${msg} Detail: ${detail}` : msg;
}

export async function* chatStream({ baseUrl, apiModel, headers = {}, messages, tools, signal, temperature, maxTokens, extra = {}, retries, firstByteMs = 120_000, idleMs = 120_000 }) {
  const host = hostOf(baseUrl);
  const maxRetries = retries ?? (isLoopback(baseUrl) ? 0 : 3); // mesin lokal gagal = gagal; server online layak dicoba ulang
  const body = { model: apiModel, messages, stream: true, stream_options: { include_usage: true }, ...extra };
  if (noUsage.has(baseUrl)) delete body.stream_options;
  if (tools?.length) { body.tools = tools; body.tool_choice = 'auto'; }
  if (temperature != null) body.temperature = temperature;
  if (maxTokens) body.max_tokens = maxTokens;

  let attempt = 0; let r; let wd;
  for (;;) {
    if (signal?.aborted) throw abortError();
    wd = watchdog(signal); wd.arm(firstByteMs);
    try {
      r = await fetch(`${baseUrl}/chat/completions`, { method: 'POST', signal: wd.signal, headers: { 'Content-Type': 'application/json', ...headers }, body: JSON.stringify(body) });
    } catch (e) {
      const timedOut = wd.timedOut; wd.stop();
      if (signal?.aborted) throw e;
      if (attempt < maxRetries) { attempt++; const wait = backoff(attempt); yield { type: 'retry', attempt, waitMs: wait, reason: timedOut ? 'timeout' : 'network' }; await waitAbortable(wait, signal); continue; }
      throw new Error(timedOut ? `Server ${host} tidak menjawab dalam ${Math.round(firstByteMs / 1000)} detik.` : `Tidak bisa menghubungi ${host}: ${e.cause?.code || e.message}`);
    }
    if (r.ok) break;
    let text = ''; try { text = (await r.text()).slice(0, 1500); } catch {}
    wd.stop();
    // Sebagian penyedia menolak stream_options: ulangi tanpa itu (dan ingat untuk alamat ini).
    if (r.status === 400 && body.stream_options && /stream_options|include_usage|unknown (parameter|field|argument)|unrecognized|extra inputs|additional properties/i.test(text)) { delete body.stream_options; noUsage.add(baseUrl); continue; }
    if (RETRY_STATUS.has(r.status) && attempt < maxRetries && !(r.status === 429 && QUOTA.test(text))) {
      attempt++; const wait = retryAfterMs(r.headers) ?? backoff(attempt);
      yield { type: 'retry', attempt, waitMs: wait, status: r.status, reason: 'status' };
      await waitAbortable(wait, signal); continue;
    }
    throw new Error(describeHttpError(r.status, text, host));
  }

  const dec = new TextDecoder();
  let buf = '';
  const calls = [];
  let finish = null;
  let usage = null;
  const events = [];
  function handle(line) {
    line = line.trim();
    if (!line.startsWith('data:')) return;
    const data = line.slice(5).trim();
    if (!data || data === '[DONE]') return;
    let j; try { j = JSON.parse(data); } catch { return; }
    if (j.error) throw Object.assign(new Error(`${host}: ${j.error.message || JSON.stringify(j.error)}`), { streamError: true });
    if (j.usage) usage = j.usage;
    const ch = j.choices?.[0];
    if (!ch) return;
    const d = ch.delta || {};
    const reasoning = d.reasoning_content ?? d.reasoning;
    if (reasoning) events.push({ type: 'thinking', delta: reasoning });
    if (d.content) events.push({ type: 'text', delta: d.content });
    for (const tc of d.tool_calls || []) {
      const idx = tc.index ?? 0;
      const c = (calls[idx] ||= { id: tc.id || '', name: '', args: '' });
      if (tc.id) c.id = tc.id;
      if (tc.function?.name) c.name += tc.function.name;
      if (tc.function?.arguments) c.args += tc.function.arguments;
    }
    if (ch.finish_reason) finish = ch.finish_reason;
  }
  try {
    wd.arm(idleMs);
    for await (const chunk of r.body) {
      wd.arm(idleMs);
      buf += dec.decode(chunk, { stream: true });
      let i;
      while ((i = buf.indexOf('\n')) >= 0) { const line = buf.slice(0, i); buf = buf.slice(i + 1); handle(line); }
      while (events.length) yield events.shift();
    }
    if (buf.trim()) handle(buf); // baris terakhir tanpa newline
    while (events.length) yield events.shift();
  } catch (e) {
    if (signal?.aborted) throw e;
    if (wd.timedOut) throw new Error(`Server ${host} berhenti mengirim data selama ${Math.round(idleMs / 1000)} detik; sambungan diputus.`);
    if (e?.name === 'AbortError' || e?.name === 'TimeoutError') throw e;
    if (e?.streamError) throw e; // galat dari server di tengah aliran
    throw new Error(`Koneksi ke ${host} terputus di tengah jawaban: ${e.cause?.code || e.message}`);
  } finally { wd.stop(); wd.abort(); }
  const done = calls.filter(Boolean);
  if (done.length) yield { type: 'tool_calls', calls: done };
  yield { type: 'done', finish, usage };
}
