import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import AdmZip from 'adm-zip';
import * as tar from 'tar';
import { pickOllamaAsset } from '../server/engine/ollama.js';
import { startApp } from './helpers/app.js';

const A = (name) => ({ name, browser_download_url: `http://x/${name}`, size: 1 });
const ASSETS = ['ollama-windows-amd64.zip', 'ollama-windows-arm64.zip', 'ollama-darwin.tgz', 'ollama-linux-amd64.tar.zst', 'ollama-linux-amd64.tgz', 'ollama-linux-amd64-rocm.tar.zst', 'ollama-linux-arm64.tar.zst', 'sha256sum.txt', 'OllamaSetup.exe'].map(A);

test('pickOllamaAsset memilih berkas sesuai OS dan arsitektur', () => {
  assert.equal(pickOllamaAsset(ASSETS, { platform: 'win32', arch: 'x64' }).name, 'ollama-windows-amd64.zip');
  assert.equal(pickOllamaAsset(ASSETS, { platform: 'win32', arch: 'arm64' }).name, 'ollama-windows-arm64.zip');
  assert.equal(pickOllamaAsset(ASSETS, { platform: 'darwin', arch: 'arm64' }).name, 'ollama-darwin.tgz');
  // Linux: tgz didahulukan karena bisa dibuka tanpa zstd; varian rocm tidak pernah terpilih
  assert.equal(pickOllamaAsset(ASSETS, { platform: 'linux', arch: 'x64' }).name, 'ollama-linux-amd64.tgz');
  assert.equal(pickOllamaAsset(ASSETS.filter((a) => !/\.tgz$/.test(a.name)), { platform: 'linux', arch: 'x64' }).name, 'ollama-linux-amd64.tar.zst');
  assert.equal(pickOllamaAsset(ASSETS, { platform: 'linux', arch: 'ia32' }), null);
});

// Ollama palsu: `ollama serve` membuka /api/tags di OLLAMA_HOST.
const FAKE = `#!/usr/bin/env node
const http = require('http');
if (process.argv[2] === 'serve') {
  const [h, p] = process.env.OLLAMA_HOST.split(':');
  http.createServer((q, r) => { r.setHeader('Content-Type', 'application/json'); r.end(JSON.stringify({ models: [{ name: 'tiny:1b', size: 1 }] })); }).listen(Number(p), h);
}
`;

async function packFake(dir) {
  const win = process.platform === 'win32';
  const exe = win ? 'ollama.exe' : 'ollama';
  const src = path.join(dir, 'pkg'); fs.mkdirSync(path.join(src, 'bin'), { recursive: true });
  fs.writeFileSync(path.join(src, 'bin', exe), win ? 'MZ' : FAKE, { mode: 0o755 });
  if (win) { const z = new AdmZip(); z.addLocalFolder(src); const f = path.join(dir, 'ollama-windows-amd64.zip'); z.writeZip(f); return f; }
  const name = process.platform === 'darwin' ? 'ollama-darwin.tgz' : `ollama-linux-${process.arch === 'arm64' ? 'arm64' : 'amd64'}.tgz`;
  const f = path.join(dir, name);
  await tar.c({ gzip: true, file: f, cwd: src }, ['bin']);
  return f;
}

test('pasang Ollama dari GitHub tiruan, jalankan, hentikan', { skip: process.platform === 'win32' && 'biner palsu butuh node shebang' }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'neva-ol-'));
  const archive = await packFake(dir);
  const name = path.basename(archive);
  const gh = http.createServer((req, res) => {
    if (req.url === '/repos/ollama/ollama/releases/latest') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ tag_name: 'v9.9.9', assets: [{ name, size: fs.statSync(archive).size, browser_download_url: `http://127.0.0.1:${gh.address().port}/dl/${name}` }] }));
    } else if (req.url === `/dl/${name}`) {
      const buf = fs.readFileSync(archive);
      res.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Length': buf.length, 'Accept-Ranges': 'bytes' });
      res.end(buf);
    } else { res.writeHead(404).end(); }
  });
  await new Promise((r) => gh.listen(0, '127.0.0.1', r));
  const port = 30000 + Math.floor(Math.random() * 20000);
  // PATH dikosongkan dari ollama sungguhan supaya yang terdeteksi hanya hasil pasangan NeVa
  const app = await startApp({ env: { NEVA_GH_API: `http://127.0.0.1:${gh.address().port}`, PATH: `${path.dirname(process.execPath)}:/usr/bin:/bin` } });
  t.after(async () => { await app.api('POST', '/api/ollama/stop'); app.stop?.(); gh.close(); });
  await app.api('PUT', '/api/settings', { engine: { ollamaUrl: `http://127.0.0.1:${port}` } });

  let det = (await app.api('GET', '/api/engines/detect')).json;
  assert.equal(det.ollama.cli, false);
  assert.equal(det.ollama.running, false);

  const job = (await app.api('POST', '/api/engine/install', { engine: 'ollama' })).json;
  assert.equal(job.kind, 'engine'); assert.equal(job.engine, 'ollama'); assert.equal(job.name, 'Ollama');
  let j;
  for (let i = 0; i < 60; i++) { j = (await app.api('GET', '/api/jobs')).json.find((x) => x.id === job.id); if (j && ['ready', 'error'].includes(j.state)) break; await new Promise((r) => setTimeout(r, 250)); }
  assert.equal(j.state, 'ready', j.error);

  det = (await app.api('GET', '/api/engines/detect')).json;
  assert.equal(det.ollama.cli, true);
  assert.equal(det.ollama.managed, true);
  assert.equal(det.ollama.tag, 'v9.9.9');
  assert.equal(det.ollama.running, false);

  const st = (await app.api('POST', '/api/ollama/start')).json;
  assert.equal(st.started, true);
  det = (await app.api('GET', '/api/engines/detect')).json;
  assert.equal(det.ollama.running, true);
  assert.equal(det.ollama.started, true);
  assert.equal(det.ollama.models, 1);

  assert.equal((await app.api('POST', '/api/ollama/stop')).json.stopped, true);
  await new Promise((r) => setTimeout(r, 400));
  assert.equal((await app.api('GET', '/api/engines/detect')).json.ollama.running, false);
});

test('mesin tidak dikenal ditolak', async (t) => {
  const app = await startApp();
  t.after(() => app.stop?.());
  const r = await app.api('POST', '/api/engine/install', { engine: 'nope' });
  assert.notEqual(r.status, 200);
});
