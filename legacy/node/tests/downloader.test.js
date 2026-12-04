import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { downloadFile, sha256File, isGguf, PausedError, Speedo } from '../server/models/downloader.js';
import { makeData, sha256, startServer } from './helpers/fileserver.js';

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'neva-dl-'));

test('unduh multi-segmen menghasilkan berkas identik', async () => {
  const data = makeData(80 * 1024 * 1024);
  const s = await startServer({ '/m.gguf': { data, sha: sha256(data) } });
  const dest = path.join(tmp(), 'm.gguf');
  let got = 0;
  await downloadFile({ url: `${s.url}/m.gguf`, dest, onBytes: (n, meta) => { if (!meta) got += n; } });
  assert.equal(sha256(fs.readFileSync(dest)), sha256(data));
  assert.equal(got, data.length);
  assert.ok(s.hits.ranges.length >= 3, 'harus memakai beberapa segmen');
  assert.ok(await isGguf(dest));
  assert.equal(await sha256File(dest), sha256(data));
  await s.close();
});

test('mengikuti redirect ala Hugging Face (resolve → CDN) dan baca x-linked-size', async () => {
  const data = makeData(40 * 1024 * 1024, 7);
  const s = await startServer({ '/u/r/resolve/main/a.gguf': { data, sha: sha256(data) } });
  const dest = path.join(tmp(), 'a.gguf');
  await downloadFile({ url: `${s.url}/u/r/resolve/main/a.gguf`, dest });
  assert.equal(sha256(fs.readFileSync(dest)), sha256(data));
  await s.close();
});

test('jeda lalu lanjut tidak mengunduh ulang dari nol', async () => {
  const data = makeData(96 * 1024 * 1024, 3);
  const s = await startServer({ '/m.gguf': { data, sha: sha256(data) } }, { slowMs: 2 });
  const dest = path.join(tmp(), 'm.gguf');
  const ctl = new AbortController();
  let first = 0;
  await assert.rejects(downloadFile({ url: `${s.url}/m.gguf`, dest, signal: ctl.signal, onBytes: (n, m) => { if (!m) { first += n; if (first > 20 * 1024 * 1024) ctl.abort(); } } }), (e) => e instanceof PausedError);
  assert.ok(fs.existsSync(`${dest}.part.json`), 'status lanjut harus tersimpan');
  let second = 0;
  await downloadFile({ url: `${s.url}/m.gguf`, dest, onBytes: (n, m) => { if (!m) second += n; } });
  assert.equal(sha256(fs.readFileSync(dest)), sha256(data));
  assert.ok(second < data.length * 0.9, `sesi kedua hanya mengunduh sisanya (${second})`);
  assert.ok(!fs.existsSync(`${dest}.part`));
  await s.close();
});

test('koneksi putus di tengah → otomatis mencoba lagi', async () => {
  const data = makeData(48 * 1024 * 1024, 5);
  const s = await startServer({ '/m.gguf': { data, sha: sha256(data) } }, { dropAfter: 2 * 1024 * 1024 });
  const dest = path.join(tmp(), 'm.gguf');
  await downloadFile({ url: `${s.url}/m.gguf`, dest });
  assert.equal(sha256(fs.readFileSync(dest)), sha256(data));
  await s.close();
});

test('server tanpa Range: unduh satu aliran', async () => {
  const data = makeData(6 * 1024 * 1024, 9);
  const s = await startServer({ '/m.gguf': { data, sha: sha256(data) } }, { noRange: true });
  const dest = path.join(tmp(), 'm.gguf');
  await downloadFile({ url: `${s.url}/m.gguf`, dest });
  assert.equal(sha256(fs.readFileSync(dest)), sha256(data));
  await s.close();
});

test('404 gagal cepat dengan pesan jelas', async () => {
  const s = await startServer({});
  await assert.rejects(downloadFile({ url: `${s.url}/hilang.gguf`, dest: path.join(tmp(), 'x.gguf') }), /404/);
  await s.close();
});

test('Speedo menghitung byte/detik', () => {
  const sp = new Speedo(5000);
  sp.add(1_000_000); sp.add(1_000_000);
  assert.ok(sp.bps > 0);
});
