// Pilihan lokasi penyimpanan: pembukaan pertama, ganti folder induk atau folder tiap jenis data, dan memindahkan datanya.
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { EventEmitter } from 'node:events';
import { createRequire } from 'node:module';
import { DIRS, KINDS, locations, activateStorage, isConfigured, loadSettings, saveSettings, atomicWrite, resetSettingsCache } from './config.js';

const home = createRequire(import.meta.url)('./home.cjs');
export const events = new EventEmitter();

export const KIND_LIST = Object.entries(KINDS).map(([key, [sub, label, desc]]) => ({ key, sub, label, desc }));
const KEYS = KIND_LIST.map((k) => k.key);
const lower = (s) => (process.platform === 'win32' || process.platform === 'darwin' ? s.toLowerCase() : s);
const same = (a, b) => lower(path.resolve(a)) === lower(path.resolve(b));
export const inside = (child, parent) => { const rel = path.relative(lower(path.resolve(parent)), lower(path.resolve(child))); return rel === '' || (!!rel && !rel.startsWith('..') && !path.isAbsolute(rel)); };

export const systemDrive = () => (process.platform === 'win32' ? (process.env.SystemDrive || 'C:').toUpperCase() : null);
export const onSystemDrive = (p) => { const d = systemDrive(); return !!d && path.resolve(p).slice(0, 2).toUpperCase() === d; };

/** Ruang kosong di volume yang menampung `p` (naik sampai folder yang ada). */
export function diskInfo(p) {
  let cur = path.resolve(p);
  for (let i = 0; i < 40 && !fs.existsSync(cur); i++) { const up = path.dirname(cur); if (up === cur) break; cur = up; }
  try { const st = fs.statfsSync(cur); return { free: Number(st.bavail) * Number(st.bsize), size: Number(st.blocks) * Number(st.bsize), at: cur }; } catch { return { free: null, size: null, at: cur }; }
}
const devOf = (p) => { let cur = path.resolve(p); for (let i = 0; i < 40 && !fs.existsSync(cur); i++) cur = path.dirname(cur); try { return fs.statSync(cur).dev; } catch { return null; } };

export async function dirSize(dir) {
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
}

/** Pastikan folder bisa dibuat dan ditulis. */
export function checkWritable(dir) {
  const abs = path.resolve(String(dir || ''));
  if (!String(dir || '').trim()) throw new Error('Folder belum dipilih.');
  if (abs === path.parse(abs).root) throw new Error('Pilih sebuah folder, bukan akar drive. Buat folder baru, mis. NeVaData.');
  try { fs.mkdirSync(abs, { recursive: true }); } catch (e) { throw new Error(`Tidak bisa membuat folder ${abs}: ${e.code || e.message}`); }
  const probe = path.join(abs, `.neva-tes-${process.pid}`);
  try { fs.writeFileSync(probe, 'ok'); fs.rmSync(probe, { force: true }); } catch (e) { throw new Error(`Folder ${abs} tidak bisa ditulis: ${e.code || e.message}`); }
  return abs;
}

const clean = (v) => (typeof v === 'string' && v.trim() ? path.resolve(v.trim()) : null);

/** Normalisasi masukan {root, dirs} → lokasi lengkap. dirs[k] kosong/null = ikut folder induk. */
export function planLocations(input = {}, cur = locations()) {
  const root = clean(input.root) || cur.root || cur.suggested;
  const dirs = {};
  const src = input.dirs ?? (cur.configured ? Object.fromEntries(Object.keys(cur.custom || {}).map((k) => [k, cur.kinds[k]])) : {});
  for (const k of KEYS) { const v = clean(src?.[k]); if (v) dirs[k] = v; }
  // pilihan yang sama dengan bawaannya tidak perlu disimpan sebagai pilihan khusus
  for (const k of Object.keys(dirs)) if (same(dirs[k], path.join(root, KINDS[k][0]))) delete dirs[k];
  return { root, dirs, loc: home.build(root, dirs, { source: 'pointer', suggested: cur.suggested }) };
}

export function describe() {
  const L = locations();
  const out = {
    configured: L.configured, root: L.root, source: L.source, locked: !!L.locked, legacy: L.legacy || null,
    suggested: L.suggested, appRoot: L.appRoot, pointerFile: L.pointerFile || null, systemDrive: systemDrive(),
    kinds: KIND_LIST.map((k) => ({ ...k, path: L.kinds?.[k.key] || null, custom: !!L.custom?.[k.key], defaultPath: L.root ? path.join(L.root, k.sub) : null })),
  };
  return out;
}

export function setupInfo(roots) {
  const L = locations();
  const drives = (roots || []).filter((r) => r.kind === 'drive').map((r) => ({ name: r.name, path: r.path, ...diskInfo(r.path), system: process.platform === 'win32' ? onSystemDrive(r.path) : r.path === '/' }));
  return { ...describe(), drives, suggestedFree: diskInfo(L.suggested), home: os.homedir() };
}

/** Pembukaan pertama: simpan pilihan dan aktifkan di proses ini (belum ada data yang harus dipindah). */
export function firstSetup(input) {
  if (isConfigured()) throw new Error('Lokasi penyimpanan sudah dipilih. Ubah lewat Pengaturan → Memori & penyimpanan.');
  const { root, dirs, loc } = planLocations(input, locations());
  checkWritable(root);
  for (const d of Object.values(dirs)) checkWritable(d);
  const pointerFile = home.writePointer({ root, dirs });
  activateStorage({ ...loc, pointerFile });
  return describe();
}

// ---------- memindahkan data ----------
const ROOT_FILES = ['pengaturan.json', '.token'];

export async function plan(input) {
  const cur = locations();
  if (!cur.configured) throw new Error('Pilih lokasi penyimpanan dulu.');
  const { root, dirs, loc } = planLocations(input, cur);
  const steps = [];
  const warn = [];
  for (const k of KEYS) {
    const from = cur.kinds[k], to = loc.kinds[k];
    if (same(from, to)) continue;
    steps.push({ key: k, label: KINDS[k][1], from, to, bytes: await dirSize(from), toExists: fs.existsSync(to) && fs.readdirSync(to).length > 0, sameVolume: devOf(from) === devOf(to) });
  }
  if (!same(cur.root, loc.root)) steps.push({ key: '_root', label: 'Pengaturan & token', from: cur.root, to: loc.root, bytes: 0, toExists: false, sameVolume: devOf(cur.root) === devOf(loc.root), files: ROOT_FILES });
  // bahaya: folder baru berada di dalam folder lama atau sebaliknya
  for (const s of steps) {
    if (s.key !== '_root' && (inside(s.to, s.from) || inside(s.from, s.to))) warn.push(`“${s.label}”: folder baru tidak boleh berada di dalam folder lamanya (atau sebaliknya).`);
  }
  const copyBytes = steps.filter((s) => !s.sameVolume).reduce((a, s) => a + s.bytes, 0);
  const targets = new Map();
  for (const s of steps) { const di = diskInfo(s.to); const k = di.at; if (!targets.has(k)) targets.set(k, { ...di, need: 0 }); if (!s.sameVolume) targets.get(k).need += s.bytes; }
  for (const t of targets.values()) if (t.free != null && t.need > t.free * 0.98) warn.push(`Ruang di ${t.at} tidak cukup: butuh ${fmt(t.need)}, tersedia ${fmt(t.free)}.`);
  for (const s of steps) if (onSystemDrive(s.to) && s.bytes > 2e9) warn.push(`“${s.label}” (${fmt(s.bytes)}) akan berada di drive sistem ${systemDrive()}.`);
  return { root, dirs, steps, warn, totalBytes: steps.reduce((a, s) => a + s.bytes, 0), copyBytes, changed: steps.length > 0 || JSON.stringify(dirs) !== JSON.stringify(Object.fromEntries(Object.keys(cur.custom).map((k) => [k, cur.kinds[k]]))), locked: !!cur.locked };
}
const fmt = (n) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : n >= 1e6 ? `${(n / 1e6).toFixed(0)} MB` : `${Math.max(0, Math.round(n / 1e3))} KB`);

let job = null;
export const currentJob = () => job;
const emit = () => events.emit('update', job && { ...job, log: undefined });
const note = (t) => { if (job) { job.log.push(`${new Date().toLocaleTimeString('id-ID')}  ${t}`); if (job.log.length > 200) job.log.shift(); } };

async function copyTree(src, dst, tick) {
  const st = await fs.promises.stat(src);
  if (st.isDirectory()) {
    await fs.promises.mkdir(dst, { recursive: true });
    for (const e of await fs.promises.readdir(src)) await copyTree(path.join(src, e), path.join(dst, e), tick);
    return;
  }
  await fs.promises.mkdir(path.dirname(dst), { recursive: true });
  await new Promise((res, rej) => {
    const r = fs.createReadStream(src), w = fs.createWriteStream(dst);
    r.on('data', (c) => tick(c.length)); r.on('error', rej); w.on('error', rej); w.on('close', res); r.pipe(w);
  });
  const out = await fs.promises.stat(dst);
  if (out.size !== st.size) throw new Error(`Salinan ${path.basename(src)} tidak utuh (${out.size} ≠ ${st.size}).`);
  await fs.promises.utimes(dst, st.atime, st.mtime).catch(() => {});
}

/** Pindahkan isi folder: rename bila satu volume, selain itu salin + verifikasi ukuran + hapus sumber. */
async function moveTree(src, dst, tick) {
  if (!fs.existsSync(src)) { await fs.promises.mkdir(dst, { recursive: true }); return { warn: null }; }
  await fs.promises.mkdir(path.dirname(dst), { recursive: true });
  if (fs.existsSync(dst) && fs.readdirSync(dst).length === 0) await fs.promises.rmdir(dst);
  if (!fs.existsSync(dst)) {
    try { const b = await dirSize(src); await fs.promises.rename(src, dst); tick(b); return { warn: null }; }
    catch (e) { if (!['EXDEV', 'EPERM', 'EBUSY', 'EACCES', 'ENOTEMPTY', 'EEXIST'].includes(e.code)) throw e; try { await fs.promises.rm(dst, { recursive: true, force: true }); } catch {} }
  } else {
    // tujuan sudah berisi sesuatu: gabungkan tanpa menimpa yang sudah ada
    const merge = async (a, b) => {
      for (const e of await fs.promises.readdir(a, { withFileTypes: true })) {
        const pa = path.join(a, e.name), pb = path.join(b, e.name);
        if (e.isDirectory()) { await fs.promises.mkdir(pb, { recursive: true }); await merge(pa, pb); }
        else if (!fs.existsSync(pb)) await copyTree(pa, pb, tick);
        else tick((await fs.promises.stat(pa)).size);
      }
    };
    await merge(src, dst);
    try { await fs.promises.rm(src, { recursive: true, force: true }); return { warn: null }; } catch (e) { return { warn: `Sebagian berkas lama di ${src} tidak bisa dihapus (${e.code}). Hapus manual bila perlu.` }; }
  }
  await copyTree(src, dst, tick);
  try { await fs.promises.rm(src, { recursive: true, force: true }); return { warn: null }; }
  catch (e) { return { warn: `Salinan selesai, tetapi folder lama ${src} belum bisa dihapus (${e.code}). Hapus manual bila perlu.` }; }
}

/**
 * Terapkan lokasi baru. mode: 'move' = pindahkan data lama; 'use' = hanya tunjuk (tujuan sudah berisi data NeVa / mulai kosong).
 * hooks: { busy(): string|null, before(): Promise, after(): Promise }
 */
export async function apply(input, { mode = 'move', hooks = {} } = {}) {
  const cur = locations();
  if (!cur.configured) throw new Error('Pilih lokasi penyimpanan dulu.');
  if (cur.locked) throw new Error('Lokasi dikunci oleh variabel lingkungan NEVA_HOME. Hapus variabel itu untuk bisa mengubahnya dari sini.');
  if (job && job.state === 'running') throw new Error('Pemindahan lain sedang berjalan.');
  const busy = hooks.busy?.(); if (busy) throw new Error(busy);
  const p = await plan(input);
  if (p.warn.some((w) => /tidak boleh berada di dalam|tidak cukup/.test(w))) throw new Error(p.warn.find((w) => /tidak boleh berada di dalam|tidak cukup/.test(w)));
  checkWritable(p.root); for (const d of Object.values(p.dirs)) checkWritable(d);
  const { loc } = planLocations({ root: p.root, dirs: p.dirs }, cur);

  job = { id: `s_${Date.now().toString(36)}`, state: 'running', mode, steps: p.steps.map((s) => ({ key: s.key, label: s.label, state: 'queued', bytes: s.bytes })), total: mode === 'move' ? p.totalBytes : 0, done: 0, current: null, error: null, warnings: [], log: [], started: Date.now() };
  emit();
  (async () => {
    try {
      note('Menghentikan model dan server MCP…');
      await hooks.before?.();
      const tick = (n) => { job.done += n; if (Date.now() - (job._t || 0) > 250) { job._t = Date.now(); emit(); } };
      if (mode === 'move') {
        for (const s of p.steps) {
          const js = job.steps.find((x) => x.key === s.key);
          js.state = 'running'; job.current = s.label; emit(); note(`Memindahkan ${s.label}: ${s.from} → ${s.to}`);
          if (s.key === '_root') {
            fs.mkdirSync(s.to, { recursive: true });
            for (const f of ROOT_FILES) { const a = path.join(s.from, f); if (fs.existsSync(a)) { fs.copyFileSync(a, path.join(s.to, f)); fs.rmSync(a, { force: true }); } }
          } else {
            const r = await moveTree(s.from, s.to, tick);
            if (r.warn) { job.warnings.push(r.warn); note(r.warn); }
          }
          js.state = 'done'; emit();
        }
      } else {
        for (const s of p.steps) { fs.mkdirSync(s.to, { recursive: true }); job.steps.find((x) => x.key === s.key).state = 'done'; }
        note('Mode “pakai saja”: tidak ada berkas yang dipindahkan.');
      }
      const pointerFile = home.writePointer({ root: p.root, dirs: p.dirs });
      const old = { ...cur };
      activateStorage({ ...loc, pointerFile });
      if (!same(old.root, loc.root)) { try { fs.rmdirSync(old.root); } catch {} } // folder induk lama dihapus bila sudah kosong
      await fixPaths(old, locations());
      await hooks.after?.();
      job.state = 'done'; job.current = null; job.finished = Date.now(); note('Selesai.'); emit();
    } catch (e) {
      job.state = 'error'; job.error = e.message || String(e); note(`Gagal: ${job.error}`); emit();
      // Bila gagal di tengah jalan, lokasi lama tetap dipakai (penunjuk belum ditulis); model/MCP dinyalakan lagi.
      try { await hooks.after?.(); } catch {}
    }
  })();
  return { ...job, log: undefined };
}

/** Setelah pindah: perbaiki path mutlak di pengaturan dan percakapan yang menunjuk folder kerja lama. */
async function fixPaths(old, now) {
  const remap = (p) => (typeof p === 'string' && inside(p, old.kinds.workspace) ? path.join(now.kinds.workspace, path.relative(old.kinds.workspace, p)) : p);
  resetSettingsCache();
  const s = loadSettings();
  if (Array.isArray(s.workspaces)) saveSettings({ workspaces: s.workspaces.map(remap) });
  if (!same(old.kinds.workspace, now.kinds.workspace)) {
    try {
      for (const n of fs.readdirSync(now.kinds.chats).filter((x) => x.endsWith('.json'))) {
        const f = path.join(now.kinds.chats, n); const c = JSON.parse(fs.readFileSync(f, 'utf8'));
        const next = remap(c.cwd); if (next !== c.cwd) { c.cwd = next; atomicWrite(f, JSON.stringify(c)); }
      }
    } catch {}
  }
}

/** Kembalikan semua lokasi ke bawaan (di dalam folder induk) tanpa memindahkan folder induk. */
export const resetKinds = () => ({ root: locations().root, dirs: {} });
