import express from 'express';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import os from 'node:os';
import { DIRS, HOME, LEGACY_HOME, ensureDirs, loadSettings, saveSettings, loadToken, persistToken, isConfigured, uid, modelsRoot, isManaged, toStored } from './config.js';
import * as storage from './storage.js';
import * as vault from './vault/index.js';
import * as graphify from './vault/graphify.js';
import * as store from './store.js';
import * as registry from './models/registry.js';
import { viaOf } from './engine/index.js';
import { ctxOf } from './agent/loop.js';
import * as voice from './voice/index.js';
import * as f5 from './voice/f5.js';
import * as installer from './models/installer.js';
import { planFromInput, prettySize, suggestName } from './models/hf.js';
import { browse, inspectLocal, roots as fsRoots } from './models/local.js';
import * as engine from './engine/index.js';
import { llama } from './engine/llama.js';
import { hasNvidia, pickAssets, whichOnPath } from './engine/runtime.js';
import { findOllama, startOllama, stopOllama, ollamaManaged } from './engine/ollama.js';
import * as runs from './agent/runs.js';
import * as skills from './skills/manager.js';
import * as mcp from './mcp/manager.js';
import { publicCatalog, findApp, buildAppConfig, builtinValues } from './apps.js';
import * as safety from './safety.js';
import { openTarget } from './tools/computer.js';
import { IS_WIN } from './config.js';
import { inWorkspace } from './agent/permissions.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.join(here, '..', 'web');
export const VERSION = JSON.parse(fs.readFileSync(path.join(here, '..', 'package.json'), 'utf8')).version;
const MASK = '••••••••';
const SECRETS = [['hfToken'], ['engine', 'openaiKey'], ['connectors', 'anythingllm', 'apiKey'], ['voice', 'stt', 'apiKey'], ['voice', 'tts', 'apiKey']];

function maskSettings(s) {
  const c = structuredClone(s);
  for (const p of SECRETS) { let o = c; for (const k of p.slice(0, -1)) o = o[k]; if (o[p.at(-1)]) o[p.at(-1)] = MASK; }
  return c;
}
function dropMasked(patch) {
  const c = structuredClone(patch);
  for (const p of SECRETS) { let o = c; for (const k of p.slice(0, -1)) { o = o?.[k]; if (!o) break; } if (o && o[p.at(-1)] === MASK) delete o[p.at(-1)]; }
  return c;
}

function sameVolume(a, b) {
  try { return fs.statSync(a).dev === fs.statSync(b).dev; } catch { return false; }
}

export async function startServer({ port = Number(process.env.NEVA_PORT) || 8777, open = false, quiet = false } = {}) {
  const token = loadToken();
  // Sebelum lokasi penyimpanan dipilih (pembukaan pertama) server hanya melayani layar pemilihan; tidak ada data yang ditulis.
  let activated = false;
  const activate = () => {
    ensureDirs(); vault.initVault(); installer.resetJobs(); installer.restoreJobs(); mcp.connectAll().catch(() => {});
    if (!activated) {
      activated = true;
      store.hooks.save.push(vault.scheduleChat); store.hooks.remove.push(vault.removeChat);
      runs.hooks.finish.push((chat) => { vault.flush(); autoGraph(); });
    }
  };
  let autoTimer = null;
  const autoGraph = () => {
    if (!loadSettings().vault?.autoGraphify) return;
    clearTimeout(autoTimer);
    autoTimer = setTimeout(() => { if (graphify.detect().installed && !runs.activeRuns().length) graphify.build().catch(() => {}); }, 90_000);
    autoTimer.unref?.();
  };
  if (isConfigured()) activate();

  const app = express();
  app.disable('x-powered-by');
  let boundPort = port;
  const hostOk = (h) => { if (!h) return false; const [name, p] = h.split(':'); return (name === '127.0.0.1' || name === 'localhost' || name === '[::1]') && (!p || Number(p) === boundPort); };

  // Anti DNS-rebinding + anti-CSRF: server ini bisa menjalankan perintah, jadi harus ketat.
  app.use((req, res, next) => {
    if (!hostOk(req.headers.host)) return res.status(403).type('text').send('Host tidak diizinkan.');
    const origin = req.headers.origin;
    if (origin && req.method !== 'GET' && req.method !== 'HEAD') { try { if (!hostOk(new URL(origin).host)) return res.status(403).json({ error: 'Origin tidak diizinkan.' }); } catch { return res.status(403).json({ error: 'Origin tidak valid.' }); } }
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Referrer-Policy', 'no-referrer');
    res.setHeader('Content-Security-Policy', "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'");
    next();
  });
  const cookieToken = (req) => (req.headers.cookie || '').split(/;\s*/).map((c) => c.split('=')).find(([k]) => k === 'neva_token')?.[1];
  const authed = (req) => cookieToken(req) === token || req.headers['x-neva-token'] === token;
  app.use((req, res, next) => {
    if (req.query.t && req.query.t === token && req.method === 'GET' && !req.path.startsWith('/api')) {
      res.setHeader('Set-Cookie', `neva_token=${token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000`);
      const q = new URLSearchParams(req.query); q.delete('t');
      return res.redirect(req.path + (q.size ? `?${q}` : ''));
    }
    next();
  });
  const guard = (req, res, next) => (authed(req) ? next() : res.status(401).json({ error: 'Tidak diizinkan. Buka NeVa lewat aplikasi atau tautan dari terminal.' }));

  app.get('/', (req, res, next) => {
    if (!authed(req)) return res.status(401).type('html').send('<meta charset=utf-8><body style="font:16px system-ui;padding:3rem;max-width:36rem;margin:auto"><h2>Akses ditolak</h2><p>Buka NeVa Agents lewat aplikasinya, atau pakai tautan lengkap (dengan <code>?t=…</code>) yang dicetak di terminal saat server dijalankan.</p>');
    next();
  });
  app.use(express.static(WEB, { index: 'index.html', etag: true, maxAge: 0 }));
  app.use('/api', guard);
  app.use('/api', express.json({ limit: '16mb' }));
  // Belum ada lokasi penyimpanan: hanya rute pemilihan lokasi, penelusur folder, dan status yang boleh jalan.
  app.use('/api', (req, res, next) => (isConfigured() || /^\/(health|state|setup\/|fs\/)/.test(req.path) ? next() : res.status(409).json({ error: 'Pilih lokasi penyimpanan dulu.', code: 'NEEDS_SETUP' })));
  const wrap = (fn) => async (req, res) => {
    try { await fn(req, res); } catch (e) { if (!res.headersSent) res.status(e.status || (e.code === 'NO_MODEL' ? 409 : 400)).json({ error: e.message || String(e), code: e.code, ...(e.report ? { report: e.report, token: e.token } : {}) }); }
  };
  // Pemeriksaan keamanan: temuan = 409 UNSAFE + laporan. Klien menampilkan dialog Lanjutkan/Batal; Lanjutkan = kirim ulang dengan force: true.
  const unsafe = (report, token) => Object.assign(new Error('Pemeriksaan keamanan menemukan hal yang perlu kamu putuskan.'), { status: 409, code: 'UNSAFE', report, token });
  const gate = (report, force, token) => { if (report.verdict === 'unsafe' && force !== true) throw unsafe(report, token); };

  // ---------- umum ----------
  app.get('/api/health', (req, res) => res.json({ ok: true, version: VERSION }));
  const snapshot = () => (!isConfigured() ? { needsSetup: true, version: VERSION, platform: process.platform, arch: process.arch, hostname: os.hostname(), storage: storage.describe() } : {
    version: VERSION, home: HOME, platform: process.platform, arch: process.arch, hostname: os.hostname(),
    settings: maskSettings(loadSettings()),
    modelsDir: modelsRoot(),
    ollamaDir: DIRS.ollamaGguf,
    storage: { ...storage.describe(), job: storage.currentJob() && { ...storage.currentJob(), log: undefined } },
    vault: { path: DIRS.vault },
    models: registry.listModels().map(publicModel),
    jobs: installer.listJobs(),
    engine: { ...engine.status(), nvidia: hasNvidia(), disk: installer.diskFree() },
    skills: skills.listSkills().map(({ dir, ...s }) => s),
    mcp: mcp.status(),
    runs: runs.activeRuns(),
  });
  const hostOf = (u) => { try { return new URL(u).host; } catch { return ''; } };
  const publicModel = (m) => ({ id: m.id, name: m.name, source: m.source, repo: m.repo, quant: m.quant, size: m.size, ctx: m.source === 'openai' ? ctxOf(m) : m.ctx, gpuLayers: m.gpuLayers, extraArgs: m.extraArgs, addedAt: m.addedAt, apiName: m.apiName, linked: !!m.linked, via: m.source === 'openai' ? 'api' : viaOf(m), baseUrl: m.source === 'openai' ? (m.baseUrl || loadSettings().engine.openaiUrl || '') : undefined, apiHost: m.source === 'openai' ? hostOf(m.baseUrl || loadSettings().engine.openaiUrl) : undefined, hasKey: m.source === 'openai' ? !!(m.apiKey || loadSettings().engine.openaiKey) : undefined, inOllama: !!m.inOllama, missing: m.source === 'local' && !(m.inOllama && viaOf(m) === 'ollama') && (m.paths || []).some((p) => !fs.existsSync(p)), files: m.files?.length, loaded: viaOf(m) === 'ollama' ? engine.ollamaLoadedId() === m.id : llama.modelId === m.id && llama.state === 'ready' });
  app.get('/api/state', wrap((req, res) => res.json(snapshot())));
  app.put('/api/settings', wrap((req, res) => {
    const force = req.body?.force === true;
    const patch = dropMasked(req.body || {});
    delete patch.force;
    for (const [id, vals] of Object.entries(patch.connectors || {})) { // konektor yang menyala lewat sini tetap diperiksa
      const a = findApp(id);
      const merged = { ...loadSettings().connectors?.[id], ...vals };
      if (a?.kind === 'builtin' && merged.enabled) gate(safety.scanConnectorReport(a, {}, merged), force);
    }
    if (patch.engine && ('openaiUrl' in patch.engine || 'openaiKey' in patch.engine)) { // alamat/kunci server OpenAI global
      const cur = loadSettings().engine; const url = (patch.engine.openaiUrl ?? cur.openaiUrl) || ''; const key = patch.engine.openaiKey ?? cur.openaiKey;
      const changed = url !== (cur.openaiUrl || '') || typeof patch.engine.openaiKey === 'string'; // simpan ulang tanpa perubahan tidak perlu bertanya lagi
      if (url && changed) gateApi(cleanBase(url), key, force);
    }
    if (patch.workspaces) patch.workspaces = patch.workspaces.map((w) => path.resolve(w)).filter(Boolean);
    delete patch.modelsDir; // model selalu disimpan di dalam folder data
    if (patch.permissionMode && !['tanya', 'auto-edit', 'penuh'].includes(patch.permissionMode)) throw new Error('Mode izin tidak valid.');
    res.json(maskSettings(saveSettings(patch)));
  }));
  // ---------- penyimpanan & deteksi mesin ----------
  const dirSize = async (dir) => {
    let total = 0;
    const walk = async (d) => {
      let ents; try { ents = await fs.promises.readdir(d, { withFileTypes: true }); } catch { return; }
      await Promise.all(ents.map(async (e) => {
        const f = path.join(d, e.name);
        if (e.isDirectory()) await walk(f);
        else if (e.isFile()) { try { total += (await fs.promises.stat(f)).size; } catch {} }
      }));
    };
    await walk(dir); return total;
  };
  app.get('/api/storage', wrap(async (req, res) => {
    const d = storage.describe(); const di = storage.diskInfo(HOME);
    const parts = await Promise.all(d.kinds.map(async (k) => ({ key: k.key, bytes: await dirSize(k.path), path: k.path, disk: storage.diskInfo(k.path) })));
    res.json({ ...d, free: di.free, size: di.size, parts, job: storage.currentJob() && { ...storage.currentJob(), log: undefined } });
  }));
  // ---------- pilihan lokasi penyimpanan ----------
  app.get('/api/setup/info', wrap((req, res) => res.json(storage.setupInfo(fsRoots()))));
  app.post('/api/setup/storage', wrap((req, res) => {
    const out = storage.firstSetup(req.body || {});
    persistToken(token); activate();
    res.json({ ok: true, storage: out });
  }));
  app.post('/api/storage/plan', wrap(async (req, res) => res.json(await storage.plan(req.body || {}))));
  const storageHooks = {
    busy: () => (runs.activeRuns().length ? 'Ada percakapan yang sedang dijawab. Tunggu selesai atau hentikan dulu.' : installer.listJobs().some((j) => activeJobStates.includes(j.state)) ? 'Ada unduhan/pemasangan model yang berjalan. Jeda atau tunggu selesai dulu.' : graphify.status().phase === 'building' || graphify.status().phase === 'installing' ? 'graphify sedang bekerja.' : voice.status().install?.state === 'downloading' ? 'Model suara sedang diunduh.' : null),
    before: async () => { vault.flush(); voice.stopAll(); stopOllama(); await llama.stop(); await mcp.shutdown(); },
    after: async () => { vault.resetIndex(); activate(); },
  };
  const activeJobStates = ['queued', 'downloading', 'verifying', 'preparing', 'loading'];
  app.post('/api/storage/apply', wrap(async (req, res) => res.status(202).json(await storage.apply(req.body || {}, { mode: req.body?.mode === 'use' ? 'use' : 'move', hooks: storageHooks }))));
  app.get('/api/storage/job', wrap((req, res) => { const j = storage.currentJob(); res.json(j ? { ...j } : null); }));
  app.post('/api/fs/mkdir', wrap((req, res) => {
    const parent = path.resolve(String(req.body?.parent || '')); const name = String(req.body?.name || '').trim();
    if (!name || /[\\/:*?"<>|]/.test(name) || name === '.' || name === '..') throw new Error('Nama folder tidak valid.');
    const dir = path.join(parent, name); fs.mkdirSync(dir, { recursive: true }); res.json({ path: dir });
  }));
  app.post('/api/open-dir', wrap(async (req, res) => {
    const k = String(req.body?.kind || 'home'); const p = k === 'home' ? HOME : DIRS[k];
    if (!p) throw new Error('Jenis folder tidak dikenal.'); fs.mkdirSync(p, { recursive: true }); await openTarget(p); res.json({ ok: true });
  }));
  // ---------- vault Obsidian, graf neuron, graphify ----------
  const obsidianInstalled = () => { try { if (IS_WIN) return fs.existsSync(path.join(process.env.LOCALAPPDATA || '', 'Obsidian', 'Obsidian.exe')); if (process.platform === 'darwin') return fs.existsSync('/Applications/Obsidian.app'); return !!whichOnPath('obsidian') || fs.existsSync('/var/lib/flatpak/app/md.obsidian.Obsidian'); } catch { return false; } };
  app.get('/api/vault/status', wrap((req, res) => res.json({ path: DIRS.vault, notes: vault.countNotes(), obsidian: obsidianInstalled(), graphify: graphify.status(), auto: !!loadSettings().vault?.autoGraphify, mode: loadSettings().vault?.graphifyMode || 'llm', types: vault.typeMap() })));
  app.get('/api/vault/graph', wrap((req, res) => { vault.flush(); res.json({ ...vault.buildGraph({ graphify: graphify.loadGraph() }), vault: DIRS.vault, types: vault.typeMap() }); }));
  app.get('/api/vault/note', wrap((req, res) => res.json(vault.readNote(req.query.rel))));
  app.get('/api/vault/search', wrap((req, res) => res.json(vault.searchNotes(req.query.q, 15))));
  app.post('/api/vault/open-obsidian', wrap(async (req, res) => {
    const rel = req.body?.rel ? String(req.body.rel) : '';
    const abs = rel ? path.resolve(DIRS.vault, rel) : DIRS.vault;
    if (!inWorkspace(abs, [DIRS.vault])) throw new Error('Di luar vault.');
    await openTarget(`obsidian://open?path=${encodeURIComponent(abs)}`); res.json({ ok: true });
  }));
  app.post('/api/vault/sync-all', wrap((req, res) => { let n = 0; for (const m of store.listChats()) { const c = store.getChat(m.id); if (c) { vault.syncChat(c); n++; } } res.json({ chats: n }); }));
  app.put('/api/vault/settings', wrap((req, res) => {
    const b = req.body || {}; const patch = {};
    if ('autoGraphify' in b) patch.autoGraphify = !!b.autoGraphify;
    if (b.graphifyMode) { if (!['llm', 'kode'].includes(b.graphifyMode)) throw new Error('Mode tidak valid.'); patch.graphifyMode = b.graphifyMode; }
    if ('graphifyPath' in b) patch.graphifyPath = String(b.graphifyPath || '');
    saveSettings({ vault: patch }); res.json({ ok: true });
  }));
  app.get('/api/graphify/status', wrap((req, res) => res.json(graphify.status())));
  app.get('/api/graphify/log', wrap((req, res) => res.json({ lines: graphify.logLines() })));
  app.post('/api/graphify/install', wrap(async (req, res) => res.status(202).json(await graphify.install())));
  app.post('/api/graphify/build', wrap(async (req, res) => { vault.flush(); res.status(202).json(await graphify.build({ mode: req.body?.mode, modelId: req.body?.modelId })); }));
  app.post('/api/graphify/cancel', wrap((req, res) => res.json({ ok: graphify.cancel() })));
  app.get('/api/engines/detect', wrap(async (req, res) => {
    const s = loadSettings().engine;
    const probe = async (url, headers = {}) => { try { const r = await fetch(url, { headers, signal: AbortSignal.timeout(1500) }); return r.ok ? await r.json().catch(() => ({})) : null; } catch { return null; } };
    const oaUrl = (s.openaiUrl || 'http://127.0.0.1:1234/v1').replace(/\/+$/, '');
    const [tags, oa] = await Promise.all([probe(`${s.ollamaUrl.replace(/\/+$/, '')}/api/tags`), probe(`${oaUrl}/models`, s.openaiKey ? { Authorization: `Bearer ${s.openaiKey}` } : {})]);
    res.json({
      llama: { binary: engine.status().binary },
      ollama: { running: !!tags, models: tags?.models?.length || 0, cli: !!findOllama(), managed: findOllama()?.managed ?? false, started: ollamaManaged(), tag: findOllama()?.tag || null, url: s.ollamaUrl },
      openai: { url: oaUrl, reachable: !!oa, models: oa?.data?.length || 0, configured: !!s.openaiUrl },
    });
  }));
  app.post('/api/open-models-dir', wrap(async (req, res) => { const dir = req.body?.which === 'ollama' ? DIRS.ollamaGguf : modelsRoot(); fs.mkdirSync(dir, { recursive: true }); await openTarget(dir); res.json({ ok: true }); }));
  app.post('/api/models/:id/relink', wrap(async (req, res) => {
    const m = registry.getModel(req.params.id);
    if (!m || m.source !== 'local') return res.status(404).json({ error: 'Model tidak ada.' });
    const info = inspectLocal(String(req.body?.path || ''));
    if (!info.complete) throw new Error(`Pecahan belum lengkap, kurang: ${info.missing.join(', ')}`);
    if (llama.modelId === m.id) await llama.stop();
    const files = info.parts.map((p) => toStored(p.path));
    const out = registry.updateModel(m.id, { files, size: info.size, quant: info.quant || m.quant, linked: info.parts.every((p) => !isManaged(p.path)) || undefined });
    res.json(publicModel(out));
  }));
  app.post('/api/open-home', wrap(async (req, res) => { await openTarget(HOME); res.json({ ok: true }); }));

  // ---------- SSE global ----------
  app.get('/api/events', (req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache, no-transform', Connection: 'keep-alive', 'X-Accel-Buffering': 'no' });
    const send = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify(data)}\n\n`);
    const onJob = (j) => send('job', j);
    const onEng = (e) => send('engine', { ...engine.status(), ...e });
    const onMcp = () => send('mcp', mcp.status());
    const onSto = (j) => send('storage', j); const onGfy = (j) => send('graphify', j);
    installer.events.on('update', onJob); llama.on('state', onEng); mcp.events.on('change', onMcp); storage.events.on('update', onSto); graphify.events.on('update', onGfy);
    const hb = setInterval(() => res.write(': hb\n\n'), 20000);
    send('hello', { ok: true });
    req.on('close', () => { clearInterval(hb); installer.events.off('update', onJob); llama.off('state', onEng); mcp.events.off('change', onMcp); storage.events.off('update', onSto); graphify.events.off('update', onGfy); });
  });

  // ---------- chat ----------
  app.get('/api/chats', wrap((req, res) => res.json(store.listChats())));
  app.get('/api/search', wrap((req, res) => res.json(store.searchChats(req.query.q))));
  app.post('/api/chats', wrap((req, res) => {
    const s = loadSettings();
    res.json(store.createChat({ modelId: req.body?.modelId || s.activeModel, cwd: req.body?.cwd || s.workspaces[0] }));
  }));
  app.get('/api/chats/:id', wrap((req, res) => {
    const c = store.getChat(req.params.id);
    if (!c) return res.status(404).json({ error: 'Tidak ada.' });
    const r = runs.getRun(c.id);
    res.json({ ...c, run: r && r.state !== 'finished' ? { state: r.state, seq: r.seq } : null });
  }));
  app.patch('/api/chats/:id', wrap((req, res) => {
    const c = store.getChat(req.params.id);
    if (!c) return res.status(404).json({ error: 'Tidak ada.' });
    for (const k of ['title', 'pinned', 'modelId', 'cwd']) if (k in req.body) c[k] = req.body[k];
    res.json(store.save(c));
  }));
  app.delete('/api/chats/:id', wrap((req, res) => { runs.stopRun(req.params.id); res.json({ ok: store.deleteChat(req.params.id) }); }));
  app.post('/api/chats/:id/run', wrap((req, res) => res.status(202).json(runs.startRun(req.params.id, { text: req.body?.text, modelId: req.body?.modelId, cwd: req.body?.cwd, images: req.body?.images, mode: req.body?.mode }))));
  app.post('/api/chats/:id/retry', wrap((req, res) => {
    const c = store.getChat(req.params.id);
    if (!c) return res.status(404).json({ error: 'Tidak ada.' });
    while (c.messages.length && c.messages.at(-1).role !== 'user') c.messages.pop();
    store.save(c);
    res.status(202).json(runs.startRun(c.id, { modelId: req.body?.modelId }));
  }));
  app.post('/api/chats/:id/stop', wrap((req, res) => res.json({ ok: runs.stopRun(req.params.id) })));
  app.post('/api/chats/:id/approve', wrap((req, res) => res.json({ ok: runs.answerApproval(req.params.id, req.body?.id, req.body?.decision) })));
  app.get('/api/chats/:id/events', (req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache, no-transform', Connection: 'keep-alive', 'X-Accel-Buffering': 'no' });
    const last = Number(req.headers['last-event-id'] || req.query.last || 0);
    const off = runs.subscribe(req.params.id, last, (ev) => res.write(`id: ${ev.seq}\nevent: ev\ndata: ${JSON.stringify(ev)}\n\n`));
    if (!off) { res.write('event: none\ndata: {}\n\n'); return res.end(); }
    const hb = setInterval(() => res.write(': hb\n\n'), 15000);
    req.on('close', () => { clearInterval(hb); off(); });
  });

  // ---------- model ----------
  app.post('/api/models/inspect', wrap(async (req, res) => {
    const plan = await planFromInput(req.body?.input, { token: loadSettings().hfToken, quantPick: req.body?.quant });
    const free = installer.diskFree();
    res.json({
      source: plan.source, repo: plan.repo, rev: plan.rev, needsPick: plan.needsPick, freeBytes: free,
      variants: plan.variants.map((v) => ({ key: v.key, name: v.name, quant: v.quant, size: v.size, sizePretty: prettySize(v.size), parts: v.files.length, complete: v.complete, suggestedName: suggestName(v, plan.repo) })),
      chosenKey: plan.chosen?.key || null, hasMmproj: plan.mmproj.length > 0,
    });
  }));
  app.post('/api/models/install', wrap(async (req, res) => {
    const b = req.body || {};
    const plan = await planFromInput(b.input, { token: loadSettings().hfToken });
    const v = plan.variants.find((x) => x.key === b.variantKey) || plan.chosen;
    if (!v) throw new Error('Pilih salah satu varian/kuantisasi dulu.');
    if (!v.complete) throw new Error('Berkas pecahan model tidak lengkap di repo ini.');
    const exists = registry.listModels().find((m) => m.source === 'local' && m.repo === plan.repo && m.files?.some((f) => v.files.some((pf) => path.basename(pf.path) === path.basename(f))));
    if (exists && !b.force) { const e = new Error(`Model ini sudah terpasang sebagai "${exists.name}".`); e.code = 'DUPLICATE'; throw e; }
    let cont = null;
    if (b.continuation?.chatId && store.getChat(b.continuation.chatId)) {
      cont = { chatId: b.continuation.chatId, text: String(b.continuation.text || '') };
    }
    const mm = b.withMmproj && plan.mmproj[0] ? { ...plan.mmproj[0], url: (await import('./models/hf.js')).resolveUrl(plan.repo, plan.rev, plan.mmproj[0].path) } : null;
    if (b.via === 'ollama') await needOllama();
    const job = installer.createModelJob(v, { via: b.via, name: b.name, repo: plan.repo, ctx: b.ctx, gpuLayers: b.gpuLayers, makeActive: b.makeActive, continuation: cont, mmproj: mm });
    if (cont) { const c = store.getChat(cont.chatId); c.pending = { text: cont.text, jobId: job.id, ts: Date.now() }; store.save(c); }
    res.json(job);
  }));
  // ---------- model dari berkas di disk ----------
  const needOllama = async () => {
    if (!findOllama()) throw new Error('Ollama belum terpasang. Pasang dari Pengaturan → Mesin & model, atau pilih llama.cpp.');
    await startOllama().catch((e) => { throw new Error(e.message); });
  };
  app.get('/api/fs/browse', wrap((req, res) => res.json(browse(String(req.query.path || '')))));
  app.post('/api/models/inspect-local', wrap((req, res) => {
    const info = inspectLocal(req.body?.path);
    res.json({ ...info, sizePretty: prettySize(info.size), freeBytes: installer.diskFree(), suggestedName: suggestName({ name: info.name, quant: info.quant }, null), sameVolume: sameVolume(info.parts[0].path, DIRS.models) });
  }));
  app.post('/api/models/import-local', wrap(async (req, res) => {
    const b = req.body || {};
    const info = inspectLocal(b.path);
    if (!info.complete) throw new Error(`Pecahan model tidak lengkap, kurang: ${info.missing.join(', ')}`);
    const dup = registry.listModels().find((m) => m.source === 'local' && m.files?.some((f) => info.parts.some((p) => path.basename(p.path) === path.basename(f))));
    if (dup && !b.force) { const e = new Error(`Model dengan berkas yang sama sudah terpasang sebagai "${dup.name}".`); e.code = 'DUPLICATE'; throw e; }
    let cont = null;
    if (b.continuation?.chatId && store.getChat(b.continuation.chatId)) cont = { chatId: b.continuation.chatId, text: String(b.continuation.text || '') };
    if (b.via === 'ollama') await needOllama();
    const job = installer.createLocalJob(info, { via: b.via, name: b.name, mode: b.mode, ctx: b.ctx, gpuLayers: b.gpuLayers, makeActive: b.makeActive, continuation: cont });
    if (cont) { const c = store.getChat(cont.chatId); c.pending = { text: cont.text, jobId: job.id, ts: Date.now() }; store.save(c); }
    res.json(job);
  }));
  app.get('/api/jobs', wrap((req, res) => res.json(installer.listJobs())));
  for (const act of ['pause', 'resume', 'cancel', 'dismiss']) {
    app.post(`/api/jobs/:id/${act}`, wrap((req, res) => {
      const j = installer.getJob(req.params.id);
      const ok = installer[act](req.params.id, act === 'cancel' ? { removeFiles: req.body?.removeFiles !== false } : undefined);
      if (act === 'cancel' && j?.continuation?.chatId) { const c = store.getChat(j.continuation.chatId); if (c?.pending?.jobId === j.id) { c.pending = null; store.save(c); } }
      res.json({ ok });
    }));
  }
  app.patch('/api/models/:id', wrap(async (req, res) => {
    const patch = {};
    for (const k of ['name', 'ctx', 'gpuLayers', 'extraArgs']) if (k in req.body) patch[k] = req.body[k];
    const cur = registry.getModel(req.params.id);
    if (cur?.source === 'openai') { // model API: ID model, alamat, dan kunci (kosong = kunci tidak diubah)
      if (typeof req.body.apiName === 'string' && req.body.apiName.trim()) patch.apiName = req.body.apiName.trim();
      if (typeof req.body.baseUrl === 'string' && req.body.baseUrl.trim()) patch.baseUrl = cleanBase(req.body.baseUrl);
      if (typeof req.body.apiKey === 'string' && req.body.apiKey.trim()) patch.apiKey = req.body.apiKey.trim();
      if (req.body.clearKey === true) patch.apiKey = null;
      if ('ctx' in req.body) patch.ctxSet = true; // pengguna menentukan sendiri → jangan diganti nilai bawaan API
      if (patch.baseUrl || patch.apiKey) { // alamat atau kunci berubah → periksa tujuan akhirnya
        const eff = patch.baseUrl || cur.baseUrl || loadSettings().engine.openaiUrl;
        gateApi(eff, patch.apiKey ?? cur.apiKey ?? loadSettings().engine.openaiKey, req.body.force === true);
      }
    }
    if ('via' in req.body) { if (!['llama.cpp', 'ollama'].includes(req.body.via)) throw new Error('Mesin tidak valid.'); patch.via = req.body.via; if (req.body.via === 'ollama') await needOllama(); }
    const m = registry.updateModel(req.params.id, patch);
    if (!m) return res.status(404).json({ error: 'Model tidak ada.' });
    if (llama.modelId === m.id && ('ctx' in patch || 'gpuLayers' in patch || 'extraArgs' in patch || 'via' in patch)) llama.stop();
    res.json(publicModel(m));
  }));
  app.delete('/api/models/:id', wrap(async (req, res) => {
    if (llama.modelId === req.params.id) await llama.stop();
    const ok = registry.removeModel(req.params.id, { deleteFiles: req.query.files !== '0' });
    if (loadSettings().activeModel === req.params.id) saveSettings({ activeModel: registry.listModels()[0]?.id || null });
    res.json({ ok });
  }));
  app.post('/api/models/:id/activate', wrap((req, res) => {
    if (!registry.getModel(req.params.id)) return res.status(404).json({ error: 'Model tidak ada.' });
    saveSettings({ activeModel: req.params.id });
    res.json({ ok: true });
  }));
  app.post('/api/models/:id/load', wrap(async (req, res) => {
    const m = registry.getModel(req.params.id);
    if (!m) return res.status(404).json({ error: 'Model tidak ada.' });
    await engine.prepare(m);
    res.json({ ok: true });
  }));
  app.post('/api/engine/unload', wrap(async (req, res) => { await engine.unload(); res.json({ ok: true }); }));
  app.post('/api/engine/install', wrap((req, res) => {
    const which = req.body?.engine || 'llama';
    if (!['llama', 'ollama'].includes(which)) throw new Error('Mesin tidak dikenal.');
    res.json(installer.createEngineJob(which));
  }));
  app.post('/api/ollama/start', wrap(async (req, res) => res.json(await startOllama())));
  app.post('/api/ollama/stop', wrap((req, res) => res.json({ stopped: stopOllama() })));
  // Server OpenAI-compatible (LM Studio dan sejenisnya) berupa aplikasi desktop: tidak bisa dipasang diam-diam, jadi hanya dibuka halaman resminya.
  app.post('/api/engine/open-download', wrap(async (req, res) => { await openTarget('https://lmstudio.ai/download'); res.json({ ok: true }); }));
  app.get('/api/ollama/models', wrap(async (req, res) => res.json((await engine.ollamaTags()).map((t) => ({ name: t.name, size: t.size })))));
  app.post('/api/ollama/import', wrap(async (req, res) => {
    const out = [];
    for (const name of req.body?.names || []) {
      if (registry.listModels().some((m) => m.source === 'ollama' && m.apiName === name)) continue;
      out.push(publicModel(registry.addModel({ name, source: 'ollama', apiName: name, ctx: 8192 })));
    }
    if (out[0] && !loadSettings().activeModel) saveSettings({ activeModel: out[0].id });
    res.json(out);
  }));
  // ---------- model lewat API (kompatibel OpenAI): OpenAI, OpenRouter, Groq, Gemini, LM Studio, dsb. ----------
  const cleanBase = (u) => {
    const v = String(u || '').trim().replace(/\/+$/, '');
    let x; try { x = new URL(v); } catch { throw new Error('Alamat API tidak valid. Contoh: https://api.openai.com/v1'); }
    if (!/^https?:$/.test(x.protocol)) throw new Error('Alamat API harus diawali http:// atau https://');
    return v;
  };
  // Pemeriksaan keamanan alamat API (kunci dikirim ke sana): http:// ke host luar, IP langsung, kredensial di alamat, dsb.
  const gateApi = (base, key, force) => gate(safety.scanApiReport(base, { hasKey: !!key }), force);
  async function fetchApiModels(base, key) {
    let r;
    try { r = await fetch(`${base}/models`, { headers: key ? { Authorization: `Bearer ${key}` } : {}, signal: AbortSignal.timeout(10000) }); }
    catch (e) { throw new Error(`Tidak bisa menghubungi ${hostOf(base) || base}: ${e.cause?.code || e.message}`); }
    if (r.status === 401 || r.status === 403) throw new Error('Kunci API ditolak (' + r.status + '). Periksa kunci dan hak aksesnya.');
    if (!r.ok) { const e = new Error(`Server membalas ${r.status}. Daftar model mungkin tidak disediakan — ketik nama modelnya secara manual.`); e.reachable = true; throw e; }
    const j = await r.json().catch(() => ({}));
    const arr = j.data || j.models || [];
    return [...new Set(arr.map((m) => (typeof m === 'string' ? m : m.id || m.name)).filter(Boolean).map(String))].sort();
  }
  app.post('/api/models/api-list', wrap(async (req, res) => {
    const base = cleanBase(req.body?.baseUrl);
    const key = String(req.body?.apiKey || '').trim();
    gateApi(base, key, req.body?.force === true);
    const models = await fetchApiModels(base, key);
    res.json({ host: hostOf(base), models });
  }));
  app.post('/api/models/add-api', wrap((req, res) => {
    const b = req.body || {};
    const base = cleanBase(b.baseUrl); const key = String(b.apiKey || '').trim();
    gateApi(base, key, b.force === true);
    const names = [...new Set((b.names || []).map((x) => String(x).trim()).filter(Boolean))];
    if (!names.length) throw new Error('Pilih atau ketik minimal satu nama model.');
    const out = [];
    for (const n of names) {
      if (registry.listModels().some((m) => m.source === 'openai' && m.apiName === n && String(m.baseUrl || '').replace(/\/+$/, '') === base)) continue;
      out.push(registry.addModel({ name: n, source: 'openai', apiName: n, baseUrl: base, apiKey: key || undefined, ctx: Number(b.ctx) || 128000 }));
    }
    if (!out.length) throw new Error('Model-model itu sudah ada di daftar.');
    if (b.makeActive !== false) saveSettings({ activeModel: out[0].id });
    res.json(out.map(publicModel));
  }));
  app.post('/api/models/:id/test', wrap(async (req, res) => {
    const m = registry.getModel(req.params.id);
    if (!m || m.source !== 'openai') return res.status(404).json({ error: 'Bukan model API.' });
    const s = loadSettings().engine; const base = cleanBase(m.baseUrl || s.openaiUrl);
    gateApi(base, m.apiKey || s.openaiKey, req.body?.force === true);
    try { const list = await fetchApiModels(base, m.apiKey || s.openaiKey); res.json({ ok: true, host: hostOf(base), count: list.length, listed: list.includes(m.apiName) }); }
    catch (e) { if (e.reachable) return res.json({ ok: true, host: hostOf(base), note: 'Server terhubung, tetapi tidak menyediakan daftar model.' }); throw e; }
  }));
  app.post('/api/models/import-external', wrap(async (req, res) => {
    const s = loadSettings().engine;
    if (!s.openaiUrl) throw new Error('Isi URL server OpenAI-compatible di Pengaturan → Mesin.');
    const r = await fetch(`${s.openaiUrl.replace(/\/+$/, '')}/models`, { headers: s.openaiKey ? { Authorization: `Bearer ${s.openaiKey}` } : {}, signal: AbortSignal.timeout(8000) });
    if (!r.ok) throw new Error(`Server membalas ${r.status}`);
    const j = await r.json();
    const out = (j.data || []).map((m) => publicModel(registry.addModel({ name: m.id, source: 'openai', apiName: m.id, ctx: 128000 })));
    res.json(out);
  }));

  // ---------- skill ----------
  app.get('/api/skills', wrap((req, res) => res.json({ skills: skills.listSkills().map(({ dir, ...s }) => s), sources: skills.listSources() })));
  app.post('/api/skills/install', wrap(async (req, res) => {
    const { url, force } = req.body || {};
    let token = req.body?.token;
    if (!token) token = (await skills.stageGithub(url)).token; // diunduh & diperiksa dulu; belum dipasang
    const report = skills.stageReport(token);
    if (!report) throw Object.assign(new Error('Pemeriksaan sudah kedaluwarsa. Ulangi pemasangan.'), { status: 410 });
    gate(report, force, token);
    res.json(await skills.installStaged(token));
  }));
  app.post('/api/skills/discard', wrap((req, res) => { skills.discardStage(String(req.body?.token || '')); res.json({ ok: true }); }));
  app.post('/api/skills/toggle', wrap((req, res) => { skills.setEnabled(req.body.id, !!req.body.enabled); res.json({ ok: true }); }));
  app.post('/api/skills/remove', wrap((req, res) => res.json({ ok: req.body.source ? skills.removeSource(req.body.source) : skills.removeSkill(req.body.id) })));
  app.get('/api/skills/read', wrap((req, res) => { const s = skills.readSkill(String(req.query.id)); if (!s) return res.status(404).json({ error: 'Tidak ada.' }); const { dir, ...rest } = s; res.json(rest); }));

  // ---------- MCP ----------
  app.get('/api/mcp', wrap((req, res) => res.json(mcp.status())));
  app.post('/api/mcp', wrap(async (req, res) => {
    const incoming = mcp.normalizeInput(req.body?.config ?? req.body);
    gate(safety.scanMcp(incoming), req.body?.force);
    res.json({ added: await mcp.saveServers(incoming) });
  }));
  app.post('/api/mcp/:name/restart', wrap(async (req, res) => { await mcp.connect(req.params.name); res.json({ ok: true }); }));
  app.post('/api/mcp/:name/toggle', wrap(async (req, res) => { await mcp.setDisabled(req.params.name, !!req.body?.disabled); res.json({ ok: true }); }));
  app.delete('/api/mcp/:name', wrap(async (req, res) => { await mcp.removeServer(req.params.name); res.json({ ok: true }); }));

  app.get('/api/catalog', (req, res) => res.json(publicCatalog()));

  // ---------- Konektor: aplikasi yang dihubungkan ----------
  // kind 'mcp'  → disimpan sebagai server MCP bernama sama dengan id aplikasi.
  // kind 'builtin' → konektor bawaan; disimpan di pengaturan.connectors[id].
  app.post('/api/apps/:id/connect', wrap(async (req, res) => {
    const a = findApp(req.params.id);
    if (!a) return res.status(404).json({ error: 'Aplikasi tidak dikenal.' });
    if (a.kind === 'mcp') {
      const servers = { [a.id]: buildAppConfig(a, req.body?.values) };
      gate(safety.scanMcp(servers), req.body?.force);
      await mcp.saveServers(servers);
    } else {
      const values = builtinValues(a, req.body?.values);
      gate(safety.scanConnectorReport(a, values, loadSettings().connectors?.[a.id]), req.body?.force);
      saveSettings({ connectors: { [a.id]: { ...values, enabled: true } } });
    }
    res.json({ ok: true });
  }));
  app.post('/api/apps/:id/disconnect', wrap(async (req, res) => {
    const a = findApp(req.params.id);
    if (!a) return res.status(404).json({ error: 'Aplikasi tidak dikenal.' });
    if (a.kind === 'mcp') await mcp.removeServer(a.id);
    else saveSettings({ connectors: { [a.id]: { enabled: false } } });
    res.json({ ok: true });
  }));

  // ---------- memori bersama ----------
  const memFile = (t) => path.join(DIRS.memory, `${String(t).toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-|-$/g, '') || 'umum'}.md`);
  app.get('/api/memory', wrap((req, res) => {
    let files = []; try { files = fs.readdirSync(DIRS.memory).filter((n) => n.endsWith('.md')); } catch {}
    res.json(files.map((n) => ({ topic: n.replace(/\.md$/, ''), text: fs.readFileSync(path.join(DIRS.memory, n), 'utf8') })));
  }));
  app.put('/api/memory/:topic', wrap((req, res) => { fs.mkdirSync(DIRS.memory, { recursive: true }); fs.writeFileSync(memFile(req.params.topic), String(req.body?.text ?? '')); res.json({ ok: true }); }));
  app.delete('/api/memory/:topic', wrap((req, res) => { try { fs.unlinkSync(memFile(req.params.topic)); } catch {} res.json({ ok: true }); }));


  // ---------- berkas ----------
  // ---- suara ----
  app.get('/api/voice/status', wrap((req, res) => res.json(voice.status())));
  app.post('/api/voice/stt', express.raw({ type: () => true, limit: '40mb' }), wrap(async (req, res) => {
    if (!Buffer.isBuffer(req.body) || req.body.length < 800) return res.json({ text: '', ms: 0 });
    try { res.json(await voice.transcribe(req.body, { mime: req.headers['content-type'] || 'audio/wav', wake: req.query.wake === '1', engine: String(req.query.engine || '') })); }
    catch (e) { res.status(e.code === 'NO_STT' || e.code === 'NO_F5' ? 501 : 502).json({ error: e.message, code: e.code }); }
  }));
  app.post('/api/voice/tts', wrap(async (req, res) => {
    try { const r = await voice.synthesize(req.body?.text, { voiceId: req.body?.voiceId ? String(req.body.voiceId) : undefined, speed: req.body?.speed ? Number(req.body.speed) : undefined, engine: req.body?.engine === 'f5tts' ? 'f5tts' : undefined }); res.setHeader('Content-Type', r.mime); if (r.ms) res.setHeader('X-Neva-Ms', String(r.ms)); if (r.audioSec) res.setHeader('X-Neva-Audio-Sec', String(r.audioSec)); res.send(r.audio); }
    catch (e) { res.status(e.code === 'BROWSER_TTS' || e.code === 'NO_F5' ? 501 : 502).json({ error: e.message, code: e.code }); }
  }));
  // F5-TTS + distil-whisper: pemasangan mesin, profil suara dari rekaman, pekerjaan pemrosesan
  app.get('/api/voice/f5', wrap((req, res) => res.json(f5.status())));
  app.post('/api/voice/f5/install', wrap((req, res) => res.json(f5.startInstall())));
  app.delete('/api/voice/f5/install', wrap((req, res) => { f5.cancelInstall(); res.json({ ok: true }); }));
  app.post('/api/voice/f5/voices', express.raw({ type: () => true, limit: '120mb' }), wrap((req, res) => {
    if (!Buffer.isBuffer(req.body) || req.body.length < 2000) return res.status(400).json({ error: 'Rekaman kosong atau terlalu kecil.' });
    try { res.json(f5.startVoiceJob(req.body, { name: String(req.query.name || ''), text: String(req.query.text || ''), filename: path.basename(String(req.query.filename || 'rekaman')) })); }
    catch (e) { res.status(e.code === 'NO_F5' ? 501 : 409).json({ error: e.message, code: e.code }); }
  }));
  app.get('/api/voice/f5/jobs/:id', wrap((req, res) => { const j = f5.getJob(req.params.id); j ? res.json(j) : res.status(404).json({ error: 'Pekerjaan tidak ada.' }); }));
  app.get('/api/voice/f5/voices/:id/audio/:which', wrap((req, res) => { const p = f5.voiceFile(req.params.id, req.params.which === 'ref' ? 'ref' : 'contoh'); p ? res.type('audio/wav').sendFile(p) : res.status(404).json({ error: 'Berkas suara tidak ada.' }); }));
  app.put('/api/voice/f5/voices/:id', wrap((req, res) => { try { res.json(f5.updateVoice(req.params.id, req.body || {})); } catch (e) { res.status(404).json({ error: e.message }); } }));
  app.delete('/api/voice/f5/voices/:id', wrap((req, res) => { f5.deleteVoice(req.params.id); res.json({ ok: true }); }));
  app.post('/api/voice/whisper-model', wrap((req, res) => res.json(voice.startWhisperModelInstall(String(req.body?.size || 'small')))));
  app.delete('/api/voice/whisper-model', wrap((req, res) => { voice.cancelWhisperModelInstall(); res.json({ ok: true }); }));
  app.post('/api/voice/warmup', wrap(async (req, res) => { try { if (['whisper.cpp', 'distil-whisper'].includes(voice.status().stt.kind)) await voice.warmSTT(); res.json({ ok: true }); } catch (e) { res.json({ ok: false, error: e.message }); } }));
  app.post('/api/upload', express.raw({ type: () => true, limit: '300mb' }), wrap((req, res) => {
    const name = path.basename(String(req.query.name || 'berkas')).replace(/[^\w.\- ()]/g, '_') || 'berkas';
    const dir = path.join(DIRS.workspace, 'unggahan');
    fs.mkdirSync(dir, { recursive: true });
    let dest = path.join(dir, name);
    if (fs.existsSync(dest)) dest = path.join(dir, `${Date.now()}-${name}`);
    fs.writeFileSync(dest, req.body);
    res.json({ path: dest, name: path.basename(dest), size: req.body.length });
  }));
  app.get('/api/file', wrap((req, res) => {
    const p = path.resolve(String(req.query.path || ''));
    if (!(inWorkspace(p, [...new Set(Object.values(DIRS))]) )) return res.status(403).json({ error: 'Di luar folder yang diizinkan.' });
    if (!fs.existsSync(p) || !fs.statSync(p).isFile()) return res.status(404).json({ error: 'Tidak ada.' });
    if (!/\.(png|jpe?g|gif|webp|svg|bmp|mp3|wav|ogg|mp4|webm|txt|md|json|pdf)$/i.test(p)) return res.status(415).json({ error: 'Tipe tidak ditampilkan.' });
    res.sendFile(p, { headers: { 'Content-Security-Policy': "default-src 'none'; style-src 'unsafe-inline'; img-src data:" } });
  }));

  app.use('/api', (req, res) => res.status(404).json({ error: 'Rute tidak ada.' }));

  // bongkar model idle
  setInterval(() => {
    const m = loadSettings().engine.idleUnloadMinutes;
    if (!(m > 0) || runs.activeRuns().length || engine.localInUse()) return;
    if (llama.state === 'ready' && Date.now() - llama.lastUsed > m * 60_000) llama.stop();
    if (engine.ollamaLoadedId() && engine.ollamaIdleMs() > m * 60_000) engine.releaseOllama();
  }, 30_000).unref();

  const server = await new Promise((resolve, reject) => {
    const tryListen = (p, left) => {
      const s = app.listen(p, '127.0.0.1');
      s.once('listening', () => resolve(s));
      s.once('error', (e) => { if (e.code === 'EADDRINUSE' && left > 0) tryListen(p + 1, left - 1); else reject(e); });
    };
    tryListen(port, 20);
  });
  boundPort = server.address().port;
  const url = `http://127.0.0.1:${boundPort}/?t=${token}`;
  if (!quiet) console.log(`\n  NeVa Agents ${VERSION}\n  Penyimpanan : ${HOME || '(belum dipilih — pilih di layar pembuka)'}\n  Buka        : ${url}\n`);
  if (open) openTarget(url).catch(() => {});
  return { server, url, port: boundPort, token, close: async () => { voice.stopAll(); vault.flush(); stopOllama(); await mcp.shutdown(); await llama.stop(); await new Promise((r) => { server.closeAllConnections?.(); server.close(r); }); } };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  startServer({ open: process.argv.includes('--open') }).catch((e) => { console.error(e); process.exit(1); });
  const bye = () => { voice.stopAll(); stopOllama(); llama.stop().finally(() => process.exit(0)); };
  process.on('SIGINT', bye); process.on('SIGTERM', bye);
}
