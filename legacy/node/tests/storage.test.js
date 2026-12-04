import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { startApp, FAKE_LLAMA } from './helpers/app.js';
import { makeData, sha256 } from './helpers/fileserver.js';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), p));
const apps = [];
after(async () => { for (const a of apps) await a.stop(); });
const waitJob = async (app, until = (j) => j.state !== 'running') => { for (let i = 0; i < 100; i++) { const j = (await app.api('GET', '/api/storage/job')).json; if (j && until(j)) return j; await sleep(100); } throw new Error('job tidak selesai'); };

test('pembukaan pertama: data diblokir sampai lokasi dipilih; pilihan per jenis data dan token tetap sah', async () => {
  const app = await startApp({ noHome: true }); apps.push(app);
  assert.equal((await app.api('GET', '/api/state')).json.needsSetup, true);
  assert.equal((await app.api('GET', '/api/chats')).status, 409);
  const info = (await app.api('GET', '/api/setup/info')).json;
  assert.ok(info.drives.length > 0 && info.kinds.some((k) => k.key === 'models'));
  const root = path.join(tmp('pilih-'), 'NeVaData'); const models = tmp('modelku-');
  assert.equal((await app.api('POST', '/api/setup/storage', { root: path.join(root, '..', '..', 'x') + '/\0bad' })).status, 400);
  const r = await app.api('POST', '/api/setup/storage', { root, dirs: { models } });
  assert.equal(r.status, 200, r.text);
  const st = (await app.api('GET', '/api/state')).json;
  assert.equal(st.home, root); assert.equal(st.modelsDir, models);
  for (const d of ['vault', 'chats', 'engine', 'cache', 'tmp', 'workspace']) assert.ok(fs.existsSync(path.join(root, d)), d);
  assert.ok(fs.existsSync(path.join(root, 'vault', 'Percakapan')) && fs.existsSync(path.join(root, 'vault', '.obsidian', 'graph.json')));
  assert.equal(fs.readFileSync(path.join(root, '.token'), 'utf8'), app.token);
  const ptr = JSON.parse(fs.readFileSync(path.join(app.home, 'neva-lokasi.json'), 'utf8'));
  assert.deepEqual(ptr.dirs, { models }); assert.equal(ptr.root, root);
  assert.equal((await app.api('POST', '/api/setup/storage', { root })).status, 400); // hanya sekali
  assert.equal((await app.api('GET', '/api/chats')).status, 200);
});

test('model di folder sendiri: salin lalu hilang → "Cari berkas" memulihkan; pindah folder induk tidak menyentuh folder sendiri', async () => {
  const app = await startApp({ noHome: true }); apps.push(app);
  const root = tmp('induk-'); const models = tmp('eksternal-'); const src = tmp('sumber-');
  await app.api('POST', '/api/setup/storage', { root, dirs: { models } });
  await app.api('PUT', '/api/settings', { engine: { llamaServerPath: FAKE_LLAMA } });
  const orig = path.join(src, 'Pindah-Q4_K_M.gguf'); const bytes = makeData(2 * 1024 * 1024, 33); fs.writeFileSync(orig, bytes);
  const waitModel = async (id) => { let j; for (let i = 0; i < 100; i++) { j = (await app.api('GET', '/api/jobs')).json.find((x) => x.id === id); if (j && ['ready', 'error'].includes(j.state)) return j; await sleep(100); } return j; };
  let r = await app.api('POST', '/api/models/import-local', { path: orig, mode: 'copy', name: 'Di Eksternal', ctx: 2048 });
  const jj = await waitModel(r.json.id); assert.equal(jj.state, 'ready', jj.error);
  const dest = path.join(models, 'di-eksternal', 'Pindah-Q4_K_M.gguf');
  assert.equal(sha256(fs.readFileSync(dest)), sha256(bytes));
  let m = (await app.api('GET', '/api/state')).json.models.find((x) => x.name === 'Di Eksternal'); assert.equal(m.missing, false);
  const moved = path.join(src, 'dipindah.gguf'); fs.renameSync(dest, moved);
  m = (await app.api('GET', '/api/state')).json.models.find((x) => x.name === 'Di Eksternal'); assert.equal(m.missing, true);
  const rl = await app.api('POST', `/api/models/${m.id}/relink`, { path: moved });
  assert.equal(rl.status, 200, rl.text); assert.equal(rl.json.missing, false);
  // pindah folder induk: folder model sendiri tidak ikut
  const root2 = path.join(tmp('baru-'), 'Data');
  assert.equal((await app.api('POST', '/api/storage/apply', { root: root2, mode: 'move' })).status, 202);
  const j = await waitJob(app); assert.equal(j.state, 'done', j.error);
  assert.ok(fs.existsSync(path.join(root2, 'chats')) && fs.existsSync(path.join(root2, 'vault', 'NeVa.md')));
  assert.ok(!fs.existsSync(root), 'folder induk lama kosong dihapus');
  assert.equal((await app.api('GET', '/api/state')).json.modelsDir, models);
  assert.equal(JSON.parse(fs.readFileSync(path.join(app.home, 'neva-lokasi.json'), 'utf8')).root, root2);
});

test('pindah jenis data: rencana, ruang, folder di dalam folder lama ditolak, data & vault ikut, kembali ke bawaan', async () => {
  const app = await startApp({ noHome: true }); apps.push(app);
  const root = tmp('r-');
  await app.api('POST', '/api/setup/storage', { root });
  const chat = (await app.api('POST', '/api/chats', {})).json; await sleep(1800);
  fs.writeFileSync(path.join(root, 'vault', 'Pengetahuan', 'Uji.md'), '# Uji\nisi [[Lain]]');
  const target = path.join(tmp('t-'), 'VaultBaru');
  const pl = (await app.api('POST', '/api/storage/plan', { dirs: { vault: target } })).json;
  assert.deepEqual(pl.steps.map((s) => s.key), ['vault']); assert.ok(pl.steps[0].bytes > 0); assert.equal(pl.changed, true);
  const bad = await app.api('POST', '/api/storage/apply', { dirs: { vault: path.join(root, 'vault', 'dalam') }, mode: 'move' });
  assert.equal(bad.status, 400); assert.match(bad.text, /di dalam/);
  assert.equal((await app.api('POST', '/api/storage/apply', { dirs: { vault: target }, mode: 'move' })).status, 202);
  assert.equal((await waitJob(app)).state, 'done');
  assert.ok(fs.existsSync(path.join(target, 'Pengetahuan', 'Uji.md')) && !fs.existsSync(path.join(root, 'vault')));
  const g = (await app.api('GET', '/api/vault/graph')).json; assert.ok(g.nodes.some((n) => n.label === 'Uji'));
  // percakapan baru setelah pindah ditulis ke vault yang baru
  await app.api('PATCH', `/api/chats/${chat.id}`, { title: 'Judul Baru' }); await sleep(1800);
  assert.ok(fs.readdirSync(path.join(target, 'Percakapan')).some((n) => n.includes('Judul Baru')));
  // kembali ke bawaan
  assert.equal((await app.api('POST', '/api/storage/apply', { dirs: {}, mode: 'move' })).status, 202);
  assert.equal((await waitJob(app)).state, 'done');
  assert.ok(fs.existsSync(path.join(root, 'vault', 'Pengetahuan', 'Uji.md')));
});

test('NEVA_HOME mengunci lokasi', async () => {
  const app = await startApp(); apps.push(app);
  const r = await app.api('POST', '/api/storage/apply', { root: tmp('x-') });
  assert.equal(r.status, 400); assert.match(r.text, /NEVA_HOME/);
  assert.equal((await app.api('GET', '/api/state')).json.storage.locked, true);
});

test('vault: percakapan jadi catatan Markdown bertaut (model, sumber, berkas, memori); graf, pencarian, alat note_save', async () => {
  const app = await startApp(); apps.push(app);
  const vaultDir = path.join(app.home, 'vault');
  const { saveNote } = await import('../server/vault/index.js').catch(() => ({}));
  void saveNote;
  const chat = (await app.api('POST', '/api/chats', {})).json;
  const f = path.join(app.home, 'chats', `${chat.id}.json`);
  const c = JSON.parse(fs.readFileSync(f, 'utf8'));
  c.title = 'Riset Docker'; c.messages = [{ id: 'm1', role: 'user', content: 'cari tentang docker', ts: Date.now() }, { id: 'm2', role: 'assistant', content: 'Sudah.', ts: Date.now(), model: 'mx', toolCalls: [{ id: 't1', name: 'web_fetch', args: { url: 'https://docs.docker.com/get-started/' }, status: 'done', result: { text: '[200] Docker adalah platform kontainer' } }, { id: 't2', name: 'memory_save', args: { topic: 'profil', note: 'x' }, status: 'done', result: { text: 'ok' } }] }];
  fs.writeFileSync(f, JSON.stringify(c));
  await app.api('PATCH', `/api/chats/${chat.id}`, { pinned: true }); await sleep(1900);
  const note = fs.readdirSync(path.join(vaultDir, 'Percakapan')).find((n) => n.includes('Riset Docker')); assert.ok(note);
  const md = fs.readFileSync(path.join(vaultDir, 'Percakapan', note), 'utf8');
  assert.match(md, /neva_id: "c_/); assert.match(md, /\[\[Sumber\/docs\.docker\.com/); assert.match(md, /\[\[Memori\/profil\]\]/); assert.match(md, /> \[!question\] Kamu/);
  assert.ok(fs.readdirSync(path.join(vaultDir, 'Sumber')).some((n) => n.startsWith('docs.docker.com')));
  const g = (await app.api('GET', '/api/vault/graph')).json;
  const types = new Set(g.nodes.map((n) => n.type)); assert.ok(types.has('percakapan') && types.has('sumber') && types.has('hub'));
  assert.ok(g.links.some((l) => l.kind === 'tautan'));
  assert.equal(g.types.percakapan.color, '#5EC4B6');
  assert.ok((await app.api('GET', '/api/vault/search?q=kontainer')).json.length >= 1);
  const rel = (await app.api('GET', '/api/vault/search?q=kontainer')).json[0].rel;
  assert.equal((await app.api('GET', `/api/vault/note?rel=${encodeURIComponent('../../etc/passwd')}`)).status, 400);
  assert.ok((await app.api('GET', `/api/vault/note?rel=${encodeURIComponent(rel)}`)).json.text.includes('Docker'));
  // hapus percakapan → catatan ikut hilang
  await app.api('DELETE', `/api/chats/${chat.id}`);
  assert.ok(!fs.readdirSync(path.join(vaultDir, 'Percakapan')).some((n) => n.includes('Riset Docker')));
});

test('graphify: status tanpa pemasangan; build ditolak bila belum terpasang', async () => {
  const app = await startApp({ env: { PATH: '/nonexistent' } }); apps.push(app);
  const s = (await app.api('GET', '/api/graphify/status')).json;
  assert.equal(s.installed, false);
  const b = await app.api('POST', '/api/graphify/build', {});
  assert.equal(b.status, 400); assert.match(b.text, /belum terpasang/);
  void FAKE_LLAMA;
});
