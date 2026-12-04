// Menjalankan NeVa + Hugging Face palsu + llama-server palsu untuk uji UI manual/otomatis.
import { startApp, FAKE_LLAMA } from './app.js';
import { makeData, sha256, startServer } from './fileserver.js';
const data = makeData(90 * 1024 * 1024, 4);
const sha = sha256(data);
const tree = [{ type: 'file', path: 'Qwen3.6-35B-A3B-Q4_K.gguf', size: data.length, lfs: { oid: sha, size: data.length } }];
const hf = await startServer({ '/huihui-ai/Qwen-Demo-GGUF/resolve/main/Qwen3.6-35B-A3B-Q4_K.gguf': { data, sha } }, { slowMs: Number(process.env.SLOW || 110), trees: { 'huihui-ai/Qwen-Demo-GGUF': tree } });
const app = await startApp({ env: { NEVA_HF_BASE: hf.url } });
await app.api('PUT', '/api/settings', { engine: { llamaServerPath: FAKE_LLAMA } });
console.log('URL=' + app.url);
console.log('HFBASE=' + hf.url);
setInterval(() => {}, 1 << 30);
