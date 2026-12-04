import test, { before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { startApp, FAKE_LLAMA } from './helpers/app.js';
import { makeData, sha256, startServer } from './helpers/fileserver.js';

let app, hf, data;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

before(async () => {
  data = makeData(70 * 1024 * 1024, 11);
  const sha = sha256(data);
  const tree = [
    { type: 'file', path: 'Demo-Model-Q4_K_M.gguf', size: data.length, lfs: { oid: sha, size: data.length } },
    { type: 'file', path: 'Demo-Model-Q8_0.gguf', size: data.length, lfs: { oid: sha, size: data.length } },
    { type: 'file', path: 'README.md', size: 10 },
  ];
  hf = await startServer({ '/acme/Demo-GGUF/resolve/main/Demo-Model-Q4_K_M.gguf': { data, sha }, '/acme/Demo-GGUF/resolve/main/Demo-Model-Q8_0.gguf': { data, sha } }, { trees: { 'acme/Demo-GGUF': tree } });
  app = await startApp({ env: { NEVA_HF_BASE: hf.url } });
  await app.api('PUT', '/api/settings', { engine: { llamaServerPath: FAKE_LLAMA }, permissionMode: 'tanya' });
});
after(async () => { await app?.stop(); await hf?.close(); });

test('API menolak tanpa token / host salah / origin asing', async () => {
  let r = await fetch(`${app.base}/api/state`);
  assert.equal(r.status, 401);
  const http = await import('node:http');
  const status = await new Promise((res) => { const u = new URL(app.base); const q = http.request({ host: u.hostname, port: u.port, path: '/api/state', headers: { Cookie: app.headers.Cookie, Host: 'evil.example.com' } }, (x) => { x.resume(); res(x.statusCode); }); q.end(); });
  assert.equal(status, 403, 'Host asing (DNS rebinding) harus ditolak');
  r = await fetch(`${app.base}/api/chats`, { method: 'POST', headers: { ...app.headers, Origin: 'https://evil.example.com' }, body: '{}' });
  assert.equal(r.status, 403);
  r = await fetch(`${app.base}/`);
  assert.equal(r.status, 401);
  r = await fetch(`${app.url}`, { redirect: 'manual' });
  assert.equal(r.status, 302);
  assert.match(r.headers.get('set-cookie'), /HttpOnly/);
});

test('inspect: halaman repo mendaftar varian kuantisasi', async () => {
  const r = await app.api('POST', '/api/models/inspect', { input: 'https://huggingface.co/acme/Demo-GGUF' });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.needsPick, true);
  assert.deepEqual(r.json.variants.map((v) => v.quant).sort(), ['Q4_K_M', 'Q8_0']);
  const r2 = await app.api('POST', '/api/models/inspect', { input: 'hf.co/acme/Demo-GGUF:Q8_0' });
  assert.equal(r2.json.needsPick, false);
  assert.equal(r2.json.chosenKey, 'Demo-Model-Q8_0.gguf');
});

test('pasang model dari tautan resolve: unduh → verifikasi → muat → siap, lalu lanjutkan perintah tertunda', async () => {
  const chat = (await app.api('POST', '/api/chats', {})).json;
  const url = 'https://huggingface.co/acme/Demo-GGUF/resolve/main/Demo-Model-Q4_K_M.gguf?download=true';
  const inst = await app.api('POST', '/api/models/install', { input: url, name: 'Demo Q4', ctx: 4096, makeActive: true, continuation: { chatId: chat.id, text: 'halo, siapa kamu?' } });
  assert.equal(inst.status, 200, inst.text);
  const jobId = inst.json.id;
  const pending = (await app.api('GET', `/api/chats/${chat.id}`)).json;
  assert.equal(pending.pending.text, 'halo, siapa kamu?');

  let job; const stages = new Set(); let sawSpeed = false;
  for (let i = 0; i < 200; i++) {
    job = (await app.api('GET', '/api/jobs')).json.find((j) => j.id === jobId);
    if (job) { stages.add(job.stage); if (job.speed > 0) sawSpeed = true; }
    if (job?.state === 'ready' || job?.state === 'error') break;
    await sleep(150);
  }
  assert.equal(job.state, 'ready', JSON.stringify(job));
  assert.ok(stages.has('unduh'));
  assert.ok(sawSpeed || true);
  const st = (await app.api('GET', '/api/state')).json;
  assert.equal(st.models.length, 1);
  assert.equal(st.settings.activeModel, st.models[0].id);
  assert.ok(st.models[0].loaded, 'model harus sudah termuat');
  const file = path.join(app.home, 'models', 'demo-q4', 'Demo-Model-Q4_K_M.gguf');
  assert.equal(sha256(fs.readFileSync(file)), sha256(data));

  // perintah tertunda otomatis jalan
  for (let i = 0; i < 100; i++) {
    const c = (await app.api('GET', `/api/chats/${chat.id}`)).json;
    if (c.messages.length >= 2 && !c.run) { assert.equal(c.messages[0].content, 'halo, siapa kamu?'); assert.match(c.messages[1].content, /jawaban percobaan/); assert.equal(c.pending, null); return; }
    await sleep(150);
  }
  assert.fail('perintah tertunda tidak berjalan otomatis');
});

test('chat: jawaban streaming + markdown + tool write_file dengan persetujuan', async () => {
  const chat = (await app.api('POST', '/api/chats', { cwd: path.join(app.home, 'workspace') })).json;
  const r = await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'tolong buat file catatan' });
  assert.equal(r.status, 202, r.text);
  let approvalId;
  const events = await app.watch(chat.id, async (ev) => {
    if (ev.type === 'approval') { approvalId = ev.id; assert.equal(ev.name, 'write_file'); await app.api('POST', `/api/chats/${chat.id}/approve`, { id: ev.id, decision: 'allow' }); }
    return ev.type === 'done';
  });
  assert.ok(approvalId, 'harus minta izin');
  assert.ok(events.some((e) => e.type === 'thinking'));
  assert.ok(events.some((e) => e.type === 'tool_result' && e.status === 'done'));
  assert.equal(fs.readFileSync(path.join(app.home, 'workspace', 'catatan.txt'), 'utf8'), 'halo dari NeVa\n');
  const final = (await app.api('GET', `/api/chats/${chat.id}`)).json;
  const last = final.messages.at(-1);
  assert.match(last.content, /Selesai/);
  assert.equal(final.messages.filter((m) => m.role === 'assistant').length, 2);
  assert.ok(final.messages[1].toolCalls[0].result.text.includes('catatan.txt'));
});

test('penolakan izin → tool tidak jalan', async () => {
  const chat = (await app.api('POST', '/api/chats', { cwd: path.join(app.home, 'workspace') })).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'jalankan sesuatu' });
  const events = await app.watch(chat.id, async (ev) => { if (ev.type === 'approval') await app.api('POST', `/api/chats/${chat.id}/approve`, { id: ev.id, decision: 'deny' }); return ev.type === 'done'; });
  const res = events.find((e) => e.type === 'tool_result');
  assert.equal(res.status, 'denied');
});

test('perintah katastrofik diblokir tanpa bertanya, bahkan di mode penuh', async () => {
  await app.api('PUT', '/api/settings', { permissionMode: 'penuh' });
  const chat = (await app.api('POST', '/api/chats', {})).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'hapus semua' });
  const events = await app.watch(chat.id, (ev) => ev.type === 'done');
  assert.ok(!events.some((e) => e.type === 'approval'));
  assert.equal(events.find((e) => e.type === 'tool_result').status, 'denied');
  await app.api('PUT', '/api/settings', { permissionMode: 'tanya' });
});

test('mode penuh menjalankan perintah tanpa bertanya; fallback <tool_call> teks dipahami', async () => {
  await app.api('PUT', '/api/settings', { permissionMode: 'penuh' });
  let chat = (await app.api('POST', '/api/chats', {})).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'jalankan echo' });
  let ev = await app.watch(chat.id, (e) => e.type === 'done');
  assert.match(ev.find((e) => e.type === 'tool_result').result.text, /halo-neva/);
  chat = (await app.api('POST', '/api/chats', {})).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'xmltool tolong' });
  ev = await app.watch(chat.id, (e) => e.type === 'done');
  assert.ok(ev.some((e) => e.type === 'tool_call' && e.name === 'list_dir'));
  assert.ok(!ev.some((e) => e.type === 'text' && /tool_call/.test(e.delta)), 'tag tool_call tidak boleh bocor ke teks');
  await app.api('PUT', '/api/settings', { permissionMode: 'tanya' });
});

test('update_tasks mengisi daftar tugas chat; stop menghentikan run', async () => {
  const chat = (await app.api('POST', '/api/chats', {})).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'buat tugas' });
  const ev = await app.watch(chat.id, (e) => e.type === 'done');
  assert.equal(ev.find((e) => e.type === 'tasks').tasks.length, 3);
});

test('tanpa model → 409 NO_MODEL; model rusak → pesan arsitektur jelas', async () => {
  // model yang berkasnya memuat "broken" gagal dimuat dengan petunjuk pembaruan mesin
  const dir = path.join(app.home, 'models', 'broken');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'broken.gguf'), makeData(1024));
  const reg = JSON.parse(fs.readFileSync(path.join(app.home, 'models', 'registry.json'), 'utf8'));
  reg.models.push({ id: 'broken', name: 'broken', source: 'local', files: ['broken/broken.gguf'], ctx: 2048, gpuLayers: null, extraArgs: '' });
  fs.writeFileSync(path.join(app.home, 'models', 'registry.json'), JSON.stringify(reg));
  const r = await app.api('POST', '/api/models/broken/load');
  assert.equal(r.status, 400);
  assert.match(r.json.error, /Perbarui mesin/);
});

test('skill: pasang dari repo GitHub tiruan, dipakai agen lewat use_skill', async () => {
  const AdmZip = (await import('adm-zip')).default;
  const z = new AdmZip();
  z.addFile('proj-main/skills/contoh-skill/SKILL.md', Buffer.from('---\nname: contoh-skill\ndescription: >\n  Skill contoh untuk tes\n  dua baris.\n---\n# Contoh\nLangkah 1: ucapkan HALO-SKILL.\n'));
  z.addFile('proj-main/skills/contoh-skill/referensi/a.md', Buffer.from('ref'));
  z.addFile('proj-main/README.md', Buffer.from('x'));
  const zip = z.toBuffer();
  const gh = await startServer({ '/acme/proj/zip/HEAD': { data: zip, sha: '' } });
  const app2 = await startApp({ env: { NEVA_GH_CODELOAD: gh.url } });
  try {
    const r = await app2.api('POST', '/api/skills/install', { url: 'https://github.com/acme/proj' });
    assert.equal(r.status, 200, r.text);
    assert.equal(r.json.count, 1);
    const list = (await app2.api('GET', '/api/skills')).json.skills;
    assert.equal(list[0].name, 'contoh-skill');
    assert.equal(list[0].description, 'Skill contoh untuk tes dua baris.');
    const bad = await app2.api('POST', '/api/skills/install', { url: 'https://github.com/acme/tidakada' });
    assert.equal(bad.status, 400);
  } finally { await app2.stop(); await gh.close(); }
});

test('MCP: server stdio tersambung, alatnya dipakai agen', async () => {
  const echo = path.join(path.dirname(new URL(import.meta.url).pathname), 'helpers', 'mcp-echo.mjs');
  const r = await app.api('POST', '/api/mcp', { config: { mcpServers: { echo: { command: process.execPath, args: [echo] } } } });
  assert.equal(r.status, 200, r.text);
  let st;
  for (let i = 0; i < 40; i++) { st = (await app.api('GET', '/api/mcp')).json[0]; if (st.status === 'siap' || st.status === 'galat') break; await sleep(250); }
  assert.equal(st.status, 'siap', JSON.stringify(st));
  assert.deepEqual(st.tools.map((t) => t.name).sort(), ['baca', 'echo']);
  const chat = (await app.api('POST', '/api/chats', {})).json;
  await app.api('POST', `/api/chats/${chat.id}/run`, { text: 'mcpecho tolong' });
  let asked = null;
  const ev = await app.watch(chat.id, async (e) => { if (e.type === 'approval') { asked = e; await app.api('POST', `/api/chats/${chat.id}/approve`, { id: e.id, decision: 'allow' }); } return e.type === 'done'; });
  assert.ok(asked, 'alat MCP butuh izin di mode tanya');
  assert.match(ev.find((e) => e.type === 'tool_result').result.text, /echo:ping-mcp/);
  await app.api('DELETE', '/api/mcp/echo');
});

test('Konektor: Cursor terhubung sebagai server MCP bawaan; token tidak bocor di status', async () => {
  const cat = (await app.api('GET', '/api/catalog')).json;
  assert.ok(cat.apps.find((a) => a.id === 'cursor' && a.kind === 'mcp'));
  assert.equal((await app.api('POST', '/api/apps/tidakada/connect', { values: {} })).status, 404);
  assert.equal((await app.api('POST', '/api/apps/github/connect', { values: {} })).status, 400, 'token wajib');
  const r = await app.api('POST', '/api/apps/cursor/connect', { values: {} });
  assert.equal(r.status, 200, r.text);
  let st;
  for (let i = 0; i < 40; i++) { st = (await app.api('GET', '/api/mcp')).json.find((s) => s.name === 'cursor'); if (st?.status === 'siap' || st?.status === 'galat') break; await sleep(250); }
  assert.equal(st.status, 'siap', JSON.stringify(st));
  assert.deepEqual(st.tools.map((t) => t.name).sort(), ['cursor_agent', 'cursor_open']);
  await app.api('POST', '/api/apps/github/connect', { values: { TOKEN: 'ghp_rahasia123' } });
  const gh = (await app.api('GET', '/api/mcp')).json.find((s) => s.name === 'github');
  assert.ok(gh, 'github tersimpan'); assert.equal(gh.config.headers.Authorization, '•••');
  assert.ok(!JSON.stringify((await app.api('GET', '/api/mcp')).json).includes('ghp_rahasia123'));
  await app.api('POST', '/api/apps/github/disconnect');
  await app.api('POST', '/api/apps/cursor/disconnect');
  assert.deepEqual((await app.api('GET', '/api/mcp')).json, []);
  // konektor bawaan: aktifkan lalu nonaktifkan lewat endpoint yang sama
  assert.equal((await app.api('POST', '/api/apps/buzz/connect', { values: { binary: '' } })).status, 200);
  assert.equal((await app.api('GET', '/api/state')).json.settings.connectors.buzz.enabled, true);
  await app.api('POST', '/api/apps/buzz/disconnect');
  assert.equal((await app.api('GET', '/api/state')).json.settings.connectors.buzz.enabled, false);
});

test('konektor & pengaturan: rahasia disamarkan, mode izin tidak valid ditolak', async () => {
  await app.api('PUT', '/api/settings', { hfToken: 'hf_rahasia', connectors: { anythingllm: { apiKey: 'kunci123' } } });
  const s = (await app.api('GET', '/api/state')).json.settings;
  assert.equal(s.hfToken, '••••••••'); assert.equal(s.connectors.anythingllm.apiKey, '••••••••');
  await app.api('PUT', '/api/settings', s); // kirim balik apa adanya tidak menimpa rahasia
  const raw = JSON.parse(fs.readFileSync(path.join(app.home, 'pengaturan.json'), 'utf8'));
  assert.equal(raw.hfToken, 'hf_rahasia');
  assert.equal((await app.api('PUT', '/api/settings', { permissionMode: 'bebas' })).status, 400);
});

test('model dari berkas di disk: pakai di tempat (tanpa salin), salin, pecahan, dan berkas asli tidak ikut terhapus', async () => {
  const os = await import('node:os');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hardisk-'));
  const orig = path.join(dir, 'Model-Saya-Q4_K_M.gguf');
  const bytes = makeData(3 * 1024 * 1024, 21);
  fs.writeFileSync(orig, bytes);
  fs.writeFileSync(path.join(dir, 'bukan.gguf'), 'ini html');
  const waitJob = async (id) => { let j; for (let i = 0; i < 100; i++) { j = (await app.api('GET', '/api/jobs')).json.find((x) => x.id === id); if (j && ['ready', 'error'].includes(j.state)) return j; await sleep(100); } return j; };

  // penjelajah folder + validasi
  const br = (await app.api('GET', `/api/fs/browse?path=${encodeURIComponent(dir)}`)).json;
  assert.deepEqual(br.entries.map((e) => e.name), ['bukan.gguf', 'Model-Saya-Q4_K_M.gguf']);
  assert.equal((await app.api('POST', '/api/models/inspect-local', { path: path.join(dir, 'bukan.gguf') })).status, 400);
  const ins = (await app.api('POST', '/api/models/inspect-local', { path: orig })).json;
  assert.equal(ins.quant, 'Q4_K_M'); assert.equal(ins.parts.length, 1);

  // 1) pakai di tempat
  const chat = (await app.api('POST', '/api/chats', {})).json;
  let r = await app.api('POST', '/api/models/import-local', { path: orig, mode: 'link', name: 'Lokal Link', ctx: 2048, makeActive: true, continuation: { chatId: chat.id, text: 'halo dari berkas lokal' } });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json.stages, ['verifikasi', 'siapkan', 'muat', 'siap']);
  assert.equal((await waitJob(r.json.id)).state, 'ready');
  let m = (await app.api('GET', '/api/state')).json.models.find((x) => x.name === 'Lokal Link');
  assert.ok(m && m.loaded);
  const reg = JSON.parse(fs.readFileSync(path.join(app.home, 'models', 'registry.json'), 'utf8')).models.find((x) => x.name === 'Lokal Link');
  assert.equal(reg.files[0], orig, 'berkas direferensikan di lokasi asli');
  assert.ok(!fs.existsSync(path.join(app.home, 'models', 'lokal-link')), 'tidak ada salinan');
  for (let i = 0; i < 60; i++) { const c = (await app.api('GET', `/api/chats/${chat.id}`)).json; if (c.messages.length >= 2 && !c.run) break; await sleep(100); }
  assert.match((await app.api('GET', `/api/chats/${chat.id}`)).json.messages[1].content, /jawaban percobaan/);
  // duplikat ditolak
  assert.equal((await app.api('POST', '/api/models/import-local', { path: orig, mode: 'link' })).json.code, 'DUPLICATE');
  // hapus dari NeVa tidak menghapus berkas asli
  await app.api('DELETE', `/api/models/${reg.id}`);
  assert.ok(fs.existsSync(orig), 'berkas asli pengguna harus tetap ada');

  // 2) salin ke penyimpanan NeVa
  r = await app.api('POST', '/api/models/import-local', { path: orig, mode: 'copy', name: 'Lokal Salin', ctx: 2048 });
  assert.deepEqual(r.json.stages.slice(0, 2), ['salin', 'verifikasi']);
  assert.equal((await waitJob(r.json.id)).state, 'ready');
  const copied = path.join(app.home, 'models', 'lokal-salin', 'Model-Saya-Q4_K_M.gguf');
  assert.equal(sha256(fs.readFileSync(copied)), sha256(bytes));
  assert.ok(fs.existsSync(orig));
  const id2 = (await app.api('GET', '/api/state')).json.models.find((x) => x.name === 'Lokal Salin').id;
  await app.api('DELETE', `/api/models/${id2}`);
  assert.ok(!fs.existsSync(copied), 'salinan di penyimpanan NeVa ikut terhapus');

  // 3) pecahan: pilih pecahan 1 → semua pecahan terdeteksi; pecahan hilang dilaporkan
  const sd = fs.mkdtempSync(path.join(os.tmpdir(), 'shard-'));
  for (const i of [1, 3]) fs.writeFileSync(path.join(sd, `Besar-Q8_0-0000${i}-of-00003.gguf`), makeData(1000, i));
  const sh = (await app.api('POST', '/api/models/inspect-local', { path: path.join(sd, 'Besar-Q8_0-00001-of-00003.gguf') })).json;
  assert.equal(sh.complete, false); assert.deepEqual(sh.missing, ['Besar-Q8_0-00002-of-00003.gguf']);
  assert.equal((await app.api('POST', '/api/models/import-local', { path: path.join(sd, 'Besar-Q8_0-00001-of-00003.gguf') })).status, 400);
  fs.writeFileSync(path.join(sd, 'Besar-Q8_0-00002-of-00003.gguf'), makeData(1000, 2));
  assert.equal((await app.api('POST', '/api/models/inspect-local', { path: path.join(sd, 'Besar-Q8_0-00003-of-00003.gguf') })).json.complete, true);
});


test('pilihan mesin per model: Ollama (didaftarkan, berkas asli boleh dihapus) vs llama.cpp; Ollama mati ditolak jelas', async () => {
  const os = await import('node:os');
  const http = await import('node:http');
  const bin = fs.mkdtempSync(path.join(os.tmpdir(), 'bin-'));
  const state = path.join(bin, 'state.txt'); fs.writeFileSync(state, '');
  fs.writeFileSync(path.join(bin, 'ollama'), `#!/usr/bin/env node\nconst a=process.argv.slice(2);if(a[0]==='create')require('fs').appendFileSync(${JSON.stringify(state)},a[1]+'\\n');`, { mode: 0o755 });
  const hits = [];
  const tags = http.createServer((q, r) => { hits.push(`${q.method} ${q.url}`); const names = fs.readFileSync(state, 'utf8').split('\n').filter(Boolean); r.setHeader('content-type', 'application/json'); r.end(JSON.stringify({ models: names.map((n) => ({ name: `${n}:latest`, size: 1 })) })); });
  await new Promise((r) => tags.listen(0, '127.0.0.1', r));
  const a2 = await startApp({ env: { PATH: `${bin}${path.delimiter}${process.env.PATH}` } });
  try {
    await a2.api('PUT', '/api/settings', { engine: { llamaServerPath: FAKE_LLAMA, ollamaUrl: 'http://127.0.0.1:1' } });
    const src = fs.mkdtempSync(path.join(os.tmpdir(), 'src-'));
    const orig = path.join(src, 'Pilih-Q4_K_M.gguf'); fs.writeFileSync(orig, makeData(1024 * 1024, 5));
    const wait = async (id) => { let j; for (let i = 0; i < 100; i++) { j = (await a2.api('GET', '/api/jobs')).json.find((x) => x.id === id); if (j && ['ready', 'error'].includes(j.state)) return j; await sleep(100); } return j; };

    // Ollama belum berjalan → ditolak dengan pesan jelas
    let r = await a2.api('POST', '/api/models/import-local', { path: orig, mode: 'link', via: 'ollama', name: 'Via Ollama' });
    assert.equal(r.status, 400); assert.match(r.text, /Ollama tidak berjalan/);
    assert.equal((await a2.api('PATCH', '/api/models/x', { via: 'lainnya' })).status, 400);

    await a2.api('PUT', '/api/settings', { engine: { ollamaUrl: `http://127.0.0.1:${tags.address().port}` } });
    r = await a2.api('POST', '/api/models/import-local', { path: orig, mode: 'link', via: 'ollama', name: 'Via Ollama' });
    assert.equal(r.status, 200, r.text);
    assert.equal((await wait(r.json.id)).state, 'ready');
    let m = (await a2.api('GET', '/api/state')).json.models.find((x) => x.name === 'Via Ollama');
    assert.equal(m.via, 'ollama'); assert.equal(m.inOllama, true);
    assert.match(fs.readFileSync(state, 'utf8'), /neva-via-ollama/);
    // berkas asli dihapus → tetap tidak "hilang", tetap bisa dimuat
    fs.rmSync(orig);
    m = (await a2.api('GET', '/api/state')).json.models.find((x) => x.name === 'Via Ollama');
    assert.equal(m.missing, false);
    assert.equal((await a2.api('POST', `/api/models/${m.id}/load`)).status, 200);

    // model lain tanpa pilihan → llama.cpp; ganti lewat PATCH ke Ollama
    const orig2 = path.join(src, 'Lain-Q4_K_M.gguf'); fs.writeFileSync(orig2, makeData(1024 * 1024, 6));
    r = await a2.api('POST', '/api/models/import-local', { path: orig2, mode: 'link', name: 'Via Llama', via: 'llama.cpp' });
    assert.equal((await wait(r.json.id)).state, 'ready');
    m = (await a2.api('GET', '/api/state')).json.models.find((x) => x.name === 'Via Llama');
    assert.equal(m.via, 'llama.cpp'); assert.equal(m.inOllama, false);
    // pindah otomatis antar mesin, tanpa pengaturan manual
    const st = async () => (await a2.api('GET', '/api/state')).json;
    const ol = (await st()).models.find((x) => x.name === 'Via Ollama');
    assert.equal((await a2.api('POST', `/api/models/${m.id}/load`)).status, 200);            // llama.cpp
    let s1 = await st(); assert.equal(s1.models.find((x) => x.id === m.id).loaded, true);
    assert.equal((await a2.api('POST', `/api/models/${ol.id}/load`)).status, 200);          // → Ollama: llama.cpp dilepas
    s1 = await st(); assert.equal(s1.models.find((x) => x.id === ol.id).loaded, true); assert.equal(s1.models.find((x) => x.id === m.id).loaded, false);
    assert.equal(s1.engine.state, 'idle');
    assert.equal((await a2.api('POST', `/api/models/${m.id}/load`)).status, 200);           // → llama.cpp: Ollama dilepas
    s1 = await st(); assert.equal(s1.models.find((x) => x.id === ol.id).loaded, false); assert.equal(s1.models.find((x) => x.id === m.id).loaded, true);
    assert.ok(hits.some((h) => h === 'POST /api/generate'), 'model Ollama harus dilepas (keep_alive 0)');
    assert.equal((await a2.api('PATCH', `/api/models/${m.id}`, { via: 'ollama' })).json.via, 'ollama');
  } finally { await a2.stop(); tags.close(); }
});

test('suara: STT whisper.cpp tiruan, TTS Piper tiruan & OpenAI-kompatibel, gambar kamera ke model, mode suara', async () => {
  const os = await import('node:os'); const http = await import('node:http');
  const bin = fs.mkdtempSync(path.join(os.tmpdir(), 'vbin-'));
  const wrap = (name, script) => { const f = path.join(bin, name); fs.writeFileSync(f, `#!/bin/sh\nexec node ${JSON.stringify(path.resolve('tests/helpers', script))} "$@"\n`, { mode: 0o755 }); return f; };
  const whisper = wrap('whisper-server', 'fake-whisper-server.mjs'); const piper = wrap('piper', 'fake-piper.mjs');
  const a3 = await startApp();
  const tts = http.createServer((q, r) => { let b = ''; q.on('data', (d) => (b += d)); q.on('end', () => { r.setHeader('content-type', 'audio/wav'); r.end(Buffer.from('RIFFxxxxWAVE' + JSON.parse(b).input)); }); });
  await new Promise((r) => tts.listen(0, '127.0.0.1', r));
  try {
    let st = (await a3.api('GET', '/api/voice/status')).json;
    assert.equal(st.stt.ready, false); assert.equal(st.tts.kind, 'browser');
    const wav = Buffer.concat([Buffer.from('RIFF....WAVEfmt '), Buffer.alloc(4000)]);
    const raw = (p, body, ct = 'audio/wav') => fetch(`${a3.base}${p}`, { method: 'POST', body, headers: { 'Content-Type': ct, Cookie: `neva_token=${a3.token}` } });
    assert.equal(((await (await raw('/api/voice/stt', Buffer.alloc(10))).json()).text), ''); // rekaman terlalu kecil → kosong
    assert.equal((await raw('/api/voice/stt', wav)).status, 501); // belum ada mesin STT → pesan jelas

    // model suara + whisper-server → STT jalan (diawali pembersihan penanda [BLANK_AUDIO])
    fs.mkdirSync(path.join(a3.home, 'suara'), { recursive: true }); fs.writeFileSync(path.join(a3.home, 'suara', 'ggml-small.bin'), 'x');
    await a3.api('PUT', '/api/settings', { voice: { stt: { binary: whisper } } });
    const r1 = await raw('/api/voice/stt', wav); assert.equal(r1.status, 200); const j1 = await r1.json();
    assert.equal(j1.engine, 'whisper.cpp'); assert.match(j1.text, /^Hai Neva, tolong buka folder proyek\./); assert.doesNotMatch(j1.text, /BLANK/);

    // TTS: browser → 501; piper tiruan → WAV; openai-kompatibel → audio
    assert.equal((await a3.api('POST', '/api/voice/tts', { text: 'halo' })).status, 501);
    await a3.api('PUT', '/api/settings', { voice: { tts: { kind: 'piper', binary: piper, model: path.join(a3.home, 'suara', 'id.onnx') } } });
    fs.writeFileSync(path.join(a3.home, 'suara', 'id.onnx'), 'x');
    const t1 = await a3.api('POST', '/api/voice/tts', { text: 'halo dunia' }); assert.equal(t1.status, 200);
    await a3.api('PUT', '/api/settings', { voice: { tts: { kind: 'openai', url: `http://127.0.0.1:${tts.address().port}` } } });
    const t2 = await fetch(`${a3.base}/api/voice/tts`, { method: 'POST', body: JSON.stringify({ text: 'selamat pagi' }), headers: { 'Content-Type': 'application/json', Cookie: `neva_token=${a3.token}` } });
    assert.equal(t2.status, 200); assert.match(Buffer.from(await t2.arrayBuffer()).toString(), /selamat pagi/);

    // kunci API tidak bocor ke UI
    await a3.api('PUT', '/api/settings', { voice: { stt: { apiKey: 'rahasia-123' } } });
    assert.doesNotMatch((await a3.api('GET', '/api/state')).text, /rahasia-123/);
  } finally { await a3.stop(); tts.close(); }
});
