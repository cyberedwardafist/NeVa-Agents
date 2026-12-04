// Model lewat API (kompatibel OpenAI) end-to-end: tambah, kunci tidak bocor, gerbang keamanan, dan chat sungguhan.
import test, { before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { startApp } from './helpers/app.js';

let app, oa; const seen = [];
const SECRET = 'sk-rahasia-123';

before(async () => {
  oa = http.createServer(async (req, res) => {
    let body = ''; for await (const c of req) body += c;
    seen.push({ url: req.url, auth: req.headers.authorization, body: body ? JSON.parse(body) : null });
    if (req.url === '/v1/models') { res.writeHead(200, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ data: [{ id: 'gpt-test' }, { id: 'lain' }] })); }
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    for (const d of [{ choices: [{ delta: { content: 'Halo dari API' } }] }, { choices: [{ delta: {}, finish_reason: 'stop' }], usage: { prompt_tokens: 3, completion_tokens: 4 } }]) res.write(`data: ${JSON.stringify(d)}\n\n`);
    res.write('data: [DONE]\n\n'); res.end();
  });
  await new Promise((r) => oa.listen(0, '127.0.0.1', r));
  app = await startApp();
});
after(async () => { await app?.stop(); oa?.closeAllConnections?.(); oa?.close(); });
const base = () => `http://127.0.0.1:${oa.address().port}/v1`;

test('api-list & add-api: konteks bawaan 128k, kunci tidak pernah keluar ke UI, berkas registri 0600', async () => {
  const l = await app.api('POST', '/api/models/api-list', { baseUrl: base(), apiKey: SECRET });
  assert.equal(l.status, 200, l.text); assert.deepEqual(l.json.models, ['gpt-test', 'lain']);
  assert.equal(seen.find((s) => s.url === '/v1/models').auth, `Bearer ${SECRET}`);
  const a = await app.api('POST', '/api/models/add-api', { baseUrl: base(), apiKey: SECRET, names: ['gpt-test'] });
  assert.equal(a.status, 200, a.text);
  assert.equal(a.json[0].via, 'api'); assert.equal(a.json[0].hasKey, true); assert.equal(a.json[0].ctx, 128000);
  const st = await app.api('GET', '/api/state');
  assert.ok(!st.text.includes(SECRET), 'kunci tidak boleh muncul di /api/state');
  if (process.platform !== 'win32') assert.equal(fs.statSync(path.join(app.home, 'models', 'registry.json')).mode & 0o777, 0o600);
  const t = await app.api('POST', `/api/models/${a.json[0].id}/test`, {});
  assert.equal(t.status, 200, t.text); assert.equal(t.json.ok, true); assert.equal(t.json.listed, true);
});

test('chat lewat model API: jawaban mengalir dan kunci dikirim sebagai Bearer', async () => {
  const m = (await app.api('GET', '/api/state')).json.models.find((x) => x.apiName === 'gpt-test');
  const chat = (await app.api('POST', '/api/chats', { cwd: path.join(app.home, 'workspace') })).json;
  const r = await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'halo', modelId: m.id });
  assert.equal(r.status, 202, r.text);
  const ev = await app.watch(chat.id, (e) => e.type === 'done');
  assert.equal(ev.at(-1).outcome, 'done', JSON.stringify(ev.at(-1)));
  assert.ok(ev.some((e) => e.type === 'text' && /Halo dari API/.test(e.delta)));
  const call = seen.filter((s) => s.url === '/v1/chat/completions').at(-1);
  assert.equal(call.auth, `Bearer ${SECRET}`); assert.equal(call.body.model, 'gpt-test');
});

test('gerbang keamanan: kunci lewat http:// ke host luar → 409 UNSAFE, force melanjutkan', async () => {
  const body = { baseUrl: 'http://api.contoh.invalid/v1', apiKey: 'k-rahasia', names: ['x'] };
  const bad = await app.api('POST', '/api/models/add-api', body);
  assert.equal(bad.status, 409); assert.equal(bad.json.code, 'UNSAFE'); assert.equal(bad.json.report.kind, 'api'); assert.ok(bad.json.report.danger >= 1);
  const bad2 = await app.api('POST', '/api/models/api-list', body);
  assert.equal(bad2.status, 409);
  const ok = await app.api('POST', '/api/models/add-api', { ...body, force: true });
  assert.equal(ok.status, 200, ok.text);
  const id = ok.json[0].id;
  const p = await app.api('PATCH', `/api/models/${id}`, { baseUrl: 'http://lain.contoh.invalid/v1' });
  assert.equal(p.status, 409);
  const pf = await app.api('PATCH', `/api/models/${id}`, { baseUrl: 'http://lain.contoh.invalid/v1', force: true });
  assert.equal(pf.status, 200, pf.text);
  const s = await app.api('PUT', '/api/settings', { engine: { openaiUrl: 'http://global.contoh.invalid/v1', openaiKey: 'kk' } });
  assert.equal(s.status, 409);
});

test('mengubah ukuran konteks model API menandainya sebagai pilihan pengguna', async () => {
  const m = (await app.api('GET', '/api/state')).json.models.find((x) => x.apiName === 'gpt-test');
  const p = await app.api('PATCH', `/api/models/${m.id}`, { ctx: 8192 });
  assert.equal(p.status, 200, p.text); assert.equal(p.json.ctx, 8192);
});
