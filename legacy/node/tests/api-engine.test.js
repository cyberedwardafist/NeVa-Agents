// Jalur model API (kompatibel OpenAI): klien stream yang tahan banting, pemeriksaan keamanan alamat, prepare(), konteks.
// Tanpa Express/Electron: hanya server HTTP palsu bawaan Node.
import test, { before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const home = fs.mkdtempSync(path.join(os.tmpdir(), 'neva-apitest-'));
process.env.NEVA_HOME = home;
const { chatStream, describeHttpError } = await import('../server/engine/stream.js');
const { scanApiReport } = await import('../server/safety.js');

// ---------- server palsu ----------
const servers = [];
async function fake(handler) {
  const reqs = [];
  const srv = http.createServer(async (req, res) => {
    let body = ''; for await (const c of req) body += c;
    const rec = { url: req.url, headers: req.headers, body: body ? JSON.parse(body) : null };
    reqs.push(rec);
    handler(rec, res, reqs.length);
  });
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  servers.push(srv);
  return { url: `http://127.0.0.1:${srv.address().port}/v1`, reqs, close: () => { srv.closeAllConnections?.(); srv.close(); } };
}
const sse = (res, ...datas) => { res.writeHead(200, { 'Content-Type': 'text/event-stream' }); for (const d of datas) res.write(`data: ${typeof d === 'string' ? d : JSON.stringify(d)}\n\n`); };
const delta = (content) => ({ choices: [{ delta: { content } }] });
const okStream = (res) => { sse(res, delta('Ha'), delta('lo'), { choices: [{ delta: {}, finish_reason: 'stop' }], usage: { prompt_tokens: 5, completion_tokens: 2 } }, '[DONE]'); res.end(); };
const json = (res, status, obj, headers = {}) => { res.writeHead(status, { 'Content-Type': 'application/json', ...headers }); res.end(JSON.stringify(obj)); };
const collect = async (it) => { const out = []; for await (const e of it) out.push(e); return out; };
const args = (url, extra = {}) => ({ baseUrl: url, apiModel: 'm', headers: { Authorization: 'Bearer k' }, messages: [{ role: 'user', content: 'hai' }], ...extra });
after(() => { for (const s of servers) { s.closeAllConnections?.(); s.close(); } fs.rmSync(home, { recursive: true, force: true }); });

test('stream: teks, penggunaan token, header kunci', async () => {
  const s = await fake((rq, res) => okStream(res));
  const ev = await collect(chatStream(args(s.url)));
  assert.equal(ev.filter((e) => e.type === 'text').map((e) => e.delta).join(''), 'Halo');
  assert.deepEqual(ev.at(-1).usage, { prompt_tokens: 5, completion_tokens: 2 });
  assert.equal(ev.at(-1).finish, 'stop');
  assert.equal(s.reqs[0].headers.authorization, 'Bearer k');
});

test('stream: tool call terakit dan baris terakhir tanpa newline tetap terbaca', async () => {
  const s = await fake((rq, res) => {
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    res.write(`data: ${JSON.stringify({ choices: [{ delta: { tool_calls: [{ index: 0, id: 'c1', function: { name: 'read_file', arguments: '{"pa' } }] } }] })}\n\n`);
    res.write(`data: ${JSON.stringify({ choices: [{ delta: { tool_calls: [{ index: 0, function: { arguments: 'th":"a"}' } }] }, finish_reason: 'tool_calls' }] })}`); // tanpa newline
    res.end();
  });
  const ev = await collect(chatStream(args(s.url)));
  const tc = ev.find((e) => e.type === 'tool_calls');
  assert.equal(tc.calls[0].name, 'read_file'); assert.equal(tc.calls[0].args, '{"path":"a"}');
  assert.equal(ev.at(-1).finish, 'tool_calls');
});

test('401: pesan jelas, tidak diulang', async () => {
  const s = await fake((rq, res) => json(res, 401, { error: { message: 'Incorrect API key provided' } }));
  await assert.rejects(collect(chatStream(args(s.url, { retries: 3 }))), (e) => /Kunci API ditolak/.test(e.message) && /127\.0\.0\.1/.test(e.message) && /Incorrect API key/.test(e.message));
  assert.equal(s.reqs.length, 1);
});

test('429: diulang otomatis (hormati Retry-After) lalu berhasil', async () => {
  const s = await fake((rq, res, n) => (n === 1 ? json(res, 429, { error: { message: 'rate limit' } }, { 'Retry-After': '0' }) : okStream(res)));
  const ev = await collect(chatStream(args(s.url, { retries: 2 })));
  assert.equal(s.reqs.length, 2);
  assert.ok(ev.some((e) => e.type === 'retry' && e.status === 429));
  assert.equal(ev.filter((e) => e.type === 'text').map((e) => e.delta).join(''), 'Halo');
});

test('429 karena kuota habis: tidak diulang, pesan kuota', async () => {
  const s = await fake((rq, res) => json(res, 429, { error: { message: 'You exceeded your current quota, please check your plan and billing details' } }));
  await assert.rejects(collect(chatStream(args(s.url, { retries: 3 }))), /Kuota atau saldo/);
  assert.equal(s.reqs.length, 1);
});

test('503 terus-menerus: diulang sebanyak batas lalu gagal dengan pesan server bermasalah', async () => {
  const s = await fake((rq, res) => json(res, 503, { error: { message: 'overloaded' } }, { 'Retry-After': '0' }));
  await assert.rejects(collect(chatStream(args(s.url, { retries: 2 }))), /sedang bermasalah \(503\)/);
  assert.equal(s.reqs.length, 3);
});

test('mesin lokal (127.0.0.1) tidak diulang secara bawaan', async () => {
  const s = await fake((rq, res) => json(res, 503, { error: { message: 'loading model' } }));
  await assert.rejects(collect(chatStream(args(s.url))), /503/);
  assert.equal(s.reqs.length, 1);
});

test('stream_options ditolak penyedia: diulang tanpa itu dan diingat', async () => {
  const s = await fake((rq, res) => (rq.body.stream_options ? json(res, 400, { error: { message: "Unrecognized request argument supplied: stream_options" } }) : okStream(res)));
  const ev = await collect(chatStream(args(s.url)));
  assert.equal(s.reqs.length, 2); assert.ok(s.reqs[0].body.stream_options); assert.equal(s.reqs[1].body.stream_options, undefined);
  assert.equal(ev.filter((e) => e.type === 'text').length, 2);
  await collect(chatStream(args(s.url))); // panggilan berikutnya langsung tanpa stream_options
  assert.equal(s.reqs.length, 3); assert.equal(s.reqs[2].body.stream_options, undefined);
});

test('batas waktu menunggu jawaban pertama', async () => {
  const s = await fake(() => {}); // tidak pernah menjawab
  await assert.rejects(collect(chatStream(args(s.url, { firstByteMs: 200, retries: 0 }))), /tidak menjawab/);
});

test('aliran macet di tengah jawaban diputus, teks yang sudah datang tetap sampai', async () => {
  const s = await fake((rq, res) => { sse(res, delta('Sebagian')); }); // tidak ditutup
  const got = [];
  await assert.rejects((async () => { for await (const e of chatStream(args(s.url, { idleMs: 250 }))) got.push(e); })(), /berhenti mengirim data/);
  assert.equal(got[0].delta, 'Sebagian');
});

test('pengguna membatalkan saat menunggu ulang: berhenti cepat sebagai AbortError', async () => {
  const s = await fake((rq, res) => json(res, 429, { error: { message: 'rate limit' } }, { 'Retry-After': '30' }));
  const ctl = new AbortController(); setTimeout(() => ctl.abort(), 150);
  const t0 = Date.now();
  await assert.rejects(collect(chatStream(args(s.url, { retries: 3, signal: ctl.signal }))), (e) => e.name === 'AbortError');
  assert.ok(Date.now() - t0 < 3000);
});

test('galat dari server di tengah aliran diteruskan', async () => {
  const s = await fake((rq, res) => { sse(res, delta('x'), { error: { message: 'upstream died' } }); res.end(); });
  await assert.rejects(collect(chatStream(args(s.url))), /upstream died/);
});

test('describeHttpError: konteks terlalu panjang & tool tak didukung', () => {
  assert.match(describeHttpError(400, JSON.stringify({ error: { message: "This model's maximum context length is 8192 tokens" } }), 'h'), /terlalu panjang/);
  assert.match(describeHttpError(400, JSON.stringify({ error: { message: 'tools is not supported' } }), 'h'), /tool calling/);
  assert.match(describeHttpError(404, '', 'h'), /tidak ditemukan/);
});

// ---------- keamanan alamat API ----------
test('keamanan API: alamat wajar lolos, kunci lewat http:// ke luar dicegat', () => {
  const lvl = (u, hasKey) => scanApiReport(u, { hasKey }).items.flatMap((i) => i.findings).map((f) => f.level);
  assert.equal(scanApiReport('https://api.openai.com/v1', { hasKey: true }).verdict, 'safe');
  assert.equal(scanApiReport('https://openrouter.ai/api/v1', { hasKey: true }).verdict, 'safe');
  assert.equal(scanApiReport('http://127.0.0.1:1234/v1', { hasKey: false }).verdict, 'safe');
  assert.equal(scanApiReport('http://localhost:11434/v1', { hasKey: true }).verdict, 'safe');
  assert.ok(lvl('http://api.contoh.com/v1', true).includes('danger'));
  assert.deepEqual(lvl('http://api.contoh.com/v1', false), ['warn']);
  assert.ok(lvl('http://192.168.1.5:8000/v1', true).includes('warn'));
  assert.ok(lvl('https://user:pw@api.contoh.com/v1', true).includes('warn'));
  assert.equal(scanApiReport('http://api.contoh.com/v1', { hasKey: true }).kind, 'api');
});

// ---------- prepare() & konteks ----------
test('prepare(): model API memakai alamat+kunci miliknya; tanpa alamat gagal jelas', async () => {
  const { prepare } = await import('../server/engine/index.js');
  const t = await prepare({ id: 'a', source: 'openai', apiName: 'gpt-x', baseUrl: 'https://api.contoh.com/v1/', apiKey: 'sk-1' });
  assert.deepEqual(t, { baseUrl: 'https://api.contoh.com/v1', apiModel: 'gpt-x', headers: { Authorization: 'Bearer sk-1' } });
  const noKey = await prepare({ id: 'b', source: 'openai', apiName: 'm', baseUrl: 'http://127.0.0.1:1234/v1' });
  assert.deepEqual(noKey.headers, {});
  await assert.rejects(prepare({ id: 'c', source: 'openai', apiName: 'm' }), /Alamat API/);
});

test('prepare(): pindah ke model API melepas llama.cpp', async () => {
  const { prepare } = await import('../server/engine/index.js');
  const { llama } = await import('../server/engine/llama.js');
  llama.modelId = 'lokal-x'; llama.state = 'ready'; // seolah sedang termuat
  await prepare({ id: 'a', source: 'openai', apiName: 'm', baseUrl: 'https://api.contoh.com/v1' });
  assert.equal(llama.modelId, null); assert.equal(llama.state, 'idle');
});

test('ctxOf: model API bawaan 128k; nilai lama 8192 dianggap belum diatur; pilihan pengguna dihormati', async () => {
  const { ctxOf, API_DEFAULT_CTX } = await import('../server/agent/loop.js');
  assert.equal(API_DEFAULT_CTX, 128000);
  assert.equal(ctxOf({ source: 'openai', ctx: 8192 }), 128000);
  assert.equal(ctxOf({ source: 'openai' }), 128000);
  assert.equal(ctxOf({ source: 'openai', ctx: 32768 }), 32768);
  assert.equal(ctxOf({ source: 'openai', ctx: 8192, ctxSet: true }), 8192);
  assert.equal(ctxOf({ source: 'local', ctx: 8192 }), 8192);
});
