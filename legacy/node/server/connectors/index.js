// Konektor ke aplikasi lokal populer: AnythingLLM, ComfyUI, Upscayl, Buzz. Aktif hanya bila dinyalakan di Pengaturan.
import fs from 'node:fs';
import path from 'node:path';
import { loadSettings, DIRS, IS_WIN } from '../config.js';
import { runProcess } from '../tools/shell.js';
import { whichOnPath } from '../engine/runtime.js';

const cfg = (k) => loadSettings().connectors[k];
const base = (u) => String(u || '').replace(/\/+$/, '');

export function comfyWorkflow({ prompt, negative = 'blurry, low quality, watermark, text', width = 1024, height = 1024, steps = 25, seed, checkpoint }) {
  return {
    3: { class_type: 'KSampler', inputs: { seed: seed ?? Math.floor(Math.random() * 2 ** 31), steps, cfg: 7, sampler_name: 'euler', scheduler: 'normal', denoise: 1, model: ['4', 0], positive: ['6', 0], negative: ['7', 0], latent_image: ['5', 0] } },
    4: { class_type: 'CheckpointLoaderSimple', inputs: { ckpt_name: checkpoint } },
    5: { class_type: 'EmptyLatentImage', inputs: { width, height, batch_size: 1 } },
    6: { class_type: 'CLIPTextEncode', inputs: { text: prompt, clip: ['4', 1] } },
    7: { class_type: 'CLIPTextEncode', inputs: { text: negative, clip: ['4', 1] } },
    8: { class_type: 'VAEDecode', inputs: { samples: ['3', 0], vae: ['4', 2] } },
    9: { class_type: 'SaveImage', inputs: { filename_prefix: 'NeVa', images: ['8', 0] } },
  };
}

function fillTemplate(node, vars) {
  if (typeof node === 'string') return node.replace(/\{\{(\w+)\}\}/g, (_, k) => (k in vars ? String(vars[k]) : `{{${k}}}`));
  if (Array.isArray(node)) return node.map((x) => fillTemplate(x, vars));
  if (node && typeof node === 'object') return Object.fromEntries(Object.entries(node).map(([k, v]) => [k, fillTemplate(v, vars)]));
  return node;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export function connectorTools() {
  const out = [];
  const c1 = cfg('anythingllm');
  if (c1?.enabled) out.push({
    name: 'anythingllm_ask', risk: 'net',
    description: 'Tanya basis pengetahuan/dokumen pengguna di AnythingLLM (RAG). Mengembalikan jawaban + sumber.',
    schema: { type: 'object', properties: { question: { type: 'string' }, workspace: { type: 'string', description: 'slug workspace (opsional, bawaan dari Pengaturan)' } }, required: ['question'] },
    async run(a, ctx) {
      const ws = a.workspace || c1.workspace;
      if (!ws) throw new Error('Isi slug workspace AnythingLLM di Pengaturan → Konektor.');
      const r = await fetch(`${base(c1.url)}/api/v1/workspace/${encodeURIComponent(ws)}/chat`, { method: 'POST', headers: { Authorization: `Bearer ${c1.apiKey}`, 'Content-Type': 'application/json' }, body: JSON.stringify({ message: a.question, mode: 'query' }), signal: ctx.signal });
      if (!r.ok) throw new Error(`AnythingLLM membalas ${r.status}: ${(await r.text()).slice(0, 200)}`);
      const j = await r.json();
      const src = (j.sources || []).slice(0, 5).map((s) => `- ${s.title || s.url || 'sumber'}`).join('\n');
      return { text: `${j.textResponse || '(kosong)'}${src ? `\n\nSumber:\n${src}` : ''}` };
    },
  });

  const c2 = cfg('comfyui');
  if (c2?.enabled) out.push({
    name: 'comfyui_generate', risk: 'net',
    description: 'Buat gambar lewat ComfyUI lokal (workflow teks→gambar). Gambar disimpan di folder kerja dan ditampilkan.',
    schema: { type: 'object', properties: { prompt: { type: 'string' }, negative: { type: 'string' }, width: { type: 'integer' }, height: { type: 'integer' }, steps: { type: 'integer' }, seed: { type: 'integer' } }, required: ['prompt'] },
    async run(a, ctx) {
      const url = base(c2.url);
      let graph;
      if (c2.workflowPath) {
        const tpl = JSON.parse(fs.readFileSync(c2.workflowPath, 'utf8'));
        graph = fillTemplate(tpl, { prompt: a.prompt, negative: a.negative || '', seed: a.seed ?? Math.floor(Math.random() * 2 ** 31), width: a.width || 1024, height: a.height || 1024, steps: a.steps || 25 });
      } else {
        let ckpt = c2.checkpoint;
        if (!ckpt) {
          const oi = await fetch(`${url}/object_info/CheckpointLoaderSimple`, { signal: ctx.signal }).then((r) => r.json()).catch(() => null);
          ckpt = oi?.CheckpointLoaderSimple?.input?.required?.ckpt_name?.[0]?.[0];
        }
        if (!ckpt) throw new Error('ComfyUI tidak punya checkpoint. Taruh model di ComfyUI/models/checkpoints atau isi workflow sendiri di Pengaturan → Konektor.');
        graph = comfyWorkflow({ ...a, checkpoint: ckpt });
      }
      const q = await fetch(`${url}/prompt`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ prompt: graph }), signal: ctx.signal });
      if (!q.ok) throw new Error(`ComfyUI menolak workflow (${q.status}): ${(await q.text()).slice(0, 300)}`);
      const { prompt_id } = await q.json();
      const deadline = Date.now() + 15 * 60 * 1000;
      while (Date.now() < deadline) {
        if (ctx.signal?.aborted) throw new Error('Dibatalkan');
        const h = await fetch(`${url}/history/${prompt_id}`, { signal: ctx.signal }).then((r) => r.json()).catch(() => ({}));
        const rec = h[prompt_id];
        if (rec?.status?.status_str === 'error') throw new Error('ComfyUI melaporkan galat saat membuat gambar.');
        if (rec?.outputs) {
          const files = [];
          for (const o of Object.values(rec.outputs)) for (const im of o.images || []) {
            const img = await fetch(`${url}/view?${new URLSearchParams({ filename: im.filename, subfolder: im.subfolder || '', type: im.type || 'output' })}`, { signal: ctx.signal });
            const dest = path.join(DIRS.workspace, 'gambar', `${Date.now()}-${im.filename}`);
            fs.mkdirSync(path.dirname(dest), { recursive: true });
            fs.writeFileSync(dest, Buffer.from(await img.arrayBuffer()));
            files.push(dest);
          }
          if (files.length) return { text: `Gambar dibuat:\n${files.join('\n')}`, images: files };
        }
        await sleep(1500);
      }
      throw new Error('ComfyUI terlalu lama.');
    },
  });

  const c3 = cfg('upscayl');
  if (c3?.enabled) out.push({
    name: 'upscayl_run', risk: 'exec',
    description: 'Perbesar/pertajam gambar dengan Upscayl (upscayl-bin). scale 2/3/4.',
    schema: { type: 'object', properties: { input: { type: 'string' }, output: { type: 'string' }, scale: { type: 'integer' }, model: { type: 'string', description: 'mis. realesrgan-x4plus, remacri' } }, required: ['input'] },
    describe: (a) => `Upscayl ${a.input}`,
    async run(a, ctx) {
      const bin = c3.binary || whichOnPath(IS_WIN ? 'upscayl-bin.exe' : 'upscayl-bin');
      if (!bin) throw new Error('Isi lokasi upscayl-bin di Pengaturan → Konektor (ada di folder resources/bin milik aplikasi Upscayl).');
      const inp = path.resolve(ctx.cwd, a.input);
      const ext = path.extname(inp);
      const outp = a.output ? path.resolve(ctx.cwd, a.output) : inp.slice(0, -ext.length) + `-x${a.scale || 4}.png`;
      const args = ['-i', inp, '-o', outp, '-s', String(a.scale || 4), '-n', a.model || 'realesrgan-x4plus'];
      if (c3.models) args.push('-m', c3.models);
      const r = await runProcess(bin, args, { timeoutMs: 20 * 60 * 1000, signal: ctx.signal, cwd: path.dirname(bin) });
      if (r.code !== 0 || !fs.existsSync(outp)) return { text: `Upscayl gagal: ${r.out.slice(-600)}`, isError: true };
      return { text: `Selesai: ${outp}`, images: [outp] };
    },
  });

  const c4 = cfg('buzz');
  if (c4?.enabled) out.push({
    name: 'buzz_transcribe', risk: 'exec',
    description: 'Transkripsi audio/video ke teks memakai Buzz (Whisper offline). Hasil .txt disimpan di samping berkas.',
    schema: { type: 'object', properties: { file: { type: 'string' }, language: { type: 'string', description: 'kode bahasa, mis. id, en' }, model_size: { type: 'string', enum: ['tiny', 'base', 'small', 'medium', 'large'] } }, required: ['file'] },
    describe: (a) => `Buzz transkripsi ${a.file}`,
    async run(a, ctx) {
      const bin = c4.binary || whichOnPath(IS_WIN ? 'buzz.exe' : 'buzz');
      if (!bin) throw new Error('Isi lokasi buzz di Pengaturan → Konektor, atau pasang Buzz (pip install buzz-captions).');
      const f = path.resolve(ctx.cwd, a.file);
      const args = ['add', '--task', 'transcribe', '--model-type', 'whisper', '--model-size', a.model_size || 'small', '--txt', '--hide-gui'];
      if (a.language) args.push('--language', a.language);
      args.push(f);
      const r = await runProcess(bin, args, { timeoutMs: 60 * 60 * 1000, signal: ctx.signal });
      const dir = path.dirname(f);
      const stem = path.basename(f, path.extname(f));
      const txt = fs.readdirSync(dir).filter((n) => n.startsWith(stem) && n.endsWith('.txt')).map((n) => path.join(dir, n)).sort((x, y) => fs.statSync(y).mtimeMs - fs.statSync(x).mtimeMs)[0];
      if (txt && fs.statSync(txt).mtimeMs > Date.now() - 3600_000) return { text: `Transkrip: ${txt}\n\n${fs.readFileSync(txt, 'utf8').slice(0, 6000)}` };
      return { text: `Buzz selesai tanpa berkas teks. Keluaran: ${r.out.slice(-500)}`, isError: true };
    },
  });
  return out;
}
