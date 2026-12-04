// NeVa + llama/whisper/piper palsu, dengan satu model terpasang, untuk uji UI mode suara.
import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
import { startApp, FAKE_LLAMA } from './app.js';
import { makeData } from './fileserver.js';
const app = await startApp();
const here = path.dirname(new URL(import.meta.url).pathname);
const bin = fs.mkdtempSync(path.join(os.tmpdir(), 'vbin-'));
const wrap = (n, s) => { const f = path.join(bin, n); fs.writeFileSync(f, `#!/bin/sh\nexec node ${JSON.stringify(path.join(here, s))} "$@"\n`, { mode: 0o755 }); return f; };
fs.mkdirSync(path.join(app.home, 'suara'), { recursive: true });
fs.writeFileSync(path.join(app.home, 'suara', 'ggml-small.bin'), 'x'); fs.writeFileSync(path.join(app.home, 'suara', 'id.onnx'), 'x');
const gg = path.join(bin, 'Demo-Q4_K_M.gguf'); fs.writeFileSync(gg, makeData(1024 * 1024, 9));
await app.api('PUT', '/api/settings', { engine: { llamaServerPath: FAKE_LLAMA }, voice: { stt: { binary: wrap('whisper-server', 'fake-whisper-server.mjs') }, tts: { kind: process.env.TTS || 'piper', binary: wrap('piper', 'fake-piper.mjs') } } });
const r = await app.api('POST', '/api/models/import-local', { path: gg, mode: 'link', name: 'Demo' });
for (let i = 0; i < 50; i++) { const j = (await app.api('GET', '/api/jobs')).json.find((x) => x.id === r.json.id); if (j?.state === 'ready') break; await new Promise((r) => setTimeout(r, 100)); }
console.log('URL=' + app.url);
setInterval(() => {}, 1 << 30);
