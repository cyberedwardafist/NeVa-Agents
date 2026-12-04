// Pengunduh bergaya FDM/IDM: beberapa koneksi (segmen), bisa jeda/lanjut, tahan putus jaringan.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { EventEmitter } from 'node:events';

const SEGMENTS = 4;
const MIN_SEGMENT = 32 * 1024 * 1024;

export class PausedError extends Error { constructor() { super('dijeda'); this.name = 'PausedError'; } }

const sleep = (ms, signal) => new Promise((res, rej) => {
  const t = setTimeout(res, ms);
  signal?.addEventListener('abort', () => { clearTimeout(t); rej(new PausedError()); }, { once: true });
});

// Hitung kecepatan dengan jendela geser agar angkanya tidak meloncat-loncat.
export class Speedo {
  constructor(windowMs = 4000) { this.w = windowMs; this.s = []; }
  add(bytes) { const now = Date.now(); this.s.push([now, bytes]); this.#trim(now); }
  #trim(now) { while (this.s.length && now - this.s[0][0] > this.w) this.s.shift(); }
  get bps() {
    const now = Date.now(); this.#trim(now);
    if (this.s.length < 1) return 0;
    const total = this.s.reduce((a, x) => a + x[1], 0);
    const span = Math.max(1000, now - this.s[0][0]);
    return total / (span / 1000);
  }
}

/**
 * Unduh satu berkas ke `dest`. Berkas sementara `${dest}.part` + `${dest}.part.json` (untuk lanjut).
 * opts: { url, dest, size?, headers?, segments?, signal, onBytes(n), retries? }
 */
export async function downloadFile(opts) {
  const { url, dest, headers = {}, signal, onBytes = () => {}, retries = 6 } = opts;
  const part = `${dest}.part`;
  const stateFile = `${dest}.part.json`;
  fs.mkdirSync(path.dirname(dest), { recursive: true });

  // 1) Tanya server: ukuran + dukungan Range.
  let size = opts.size || 0;
  let ranges = false;
  let finalUrl = url;
  {
    const r = await fetch(url, { headers: { ...headers, Range: 'bytes=0-0' }, redirect: 'follow', signal });
    if (!r.ok && r.status !== 206) {
      throw httpError(r.status);
    }
    try { await r.body?.cancel(); } catch {}
    finalUrl = r.url || url;
    if (r.status === 206) {
      ranges = true;
      const cr = r.headers.get('content-range');
      if (cr) size = Number(cr.split('/')[1]) || size;
    } else {
      size = Number(r.headers.get('content-length')) || size;
    }
    const linked = Number(r.headers.get('x-linked-size')) || 0;
    if (linked > size) size = linked;
  }
  if (!size) ranges = false;

  // 2) Susun segmen (atau muat dari sesi sebelumnya).
  let state = null;
  try { state = JSON.parse(fs.readFileSync(stateFile, 'utf8')); } catch {}
  if (!state || state.size !== size || !fs.existsSync(part)) {
    const n = ranges ? Math.max(1, Math.min(opts.segments || SEGMENTS, Math.floor(size / MIN_SEGMENT))) : 1;
    const segs = [];
    if (size) {
      const each = Math.ceil(size / n);
      for (let i = 0; i < n; i++) {
        const start = i * each;
        const end = Math.min(size - 1, start + each - 1);
        if (start <= end) segs.push({ start, end, pos: start });
      }
    } else segs.push({ start: 0, end: -1, pos: 0 });
    state = { url, size, segs };
    try { fs.rmSync(part, { force: true }); } catch {}
  }
  if (!ranges && state.segs.length === 1) state.segs[0].pos = state.segs[0].start; // tanpa Range: mulai ulang

  const fh = await fs.promises.open(part, fs.existsSync(part) ? 'r+' : 'w+');
  if (size) { try { await fh.truncate(size); } catch {} }
  const already = state.segs.reduce((a, s) => a + (s.pos - s.start), 0);
  onBytes(already, { initial: true, size });

  const persist = () => { try { fs.writeFileSync(stateFile, JSON.stringify(state)); } catch {} };
  const saver = setInterval(persist, 1500);
  const abortAll = new AbortController();
  const onAbort = () => abortAll.abort();
  signal?.addEventListener('abort', onAbort, { once: true });

  async function runSegment(seg) {
    let attempt = 0;
    while (true) {
      if (abortAll.signal.aborted) throw new PausedError();
      if (seg.end >= 0 && seg.pos > seg.end) return;
      try {
        const h = { ...headers };
        if (ranges) h.Range = seg.end >= 0 ? `bytes=${seg.pos}-${seg.end}` : `bytes=${seg.pos}-`;
        const r = await fetch(finalUrl, { headers: h, redirect: 'follow', signal: abortAll.signal });
        if (r.status === 403 && finalUrl !== url) { finalUrl = url; throw new Error('Tautan CDN kedaluwarsa, mencoba lagi'); }
        if (!(r.status === 206 || (r.status === 200 && (!ranges || seg.pos === 0)))) throw httpError(r.status);
        if (r.status === 200 && seg.pos !== seg.start) seg.pos = seg.start;
        const reader = r.body.getReader();
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          let buf = value;
          if (seg.end >= 0) {
            const room = seg.end - seg.pos + 1;
            if (room <= 0) break;
            if (buf.length > room) buf = buf.subarray(0, room);
          }
          await fh.write(buf, 0, buf.length, seg.pos);
          seg.pos += buf.length;
          onBytes(buf.length);
          attempt = 0;
        }
        if (seg.end < 0 || seg.pos > seg.end) { seg.end = seg.end < 0 ? seg.pos - 1 : seg.end; return; }
        throw new Error('Koneksi terputus sebelum selesai');
      } catch (e) {
        if (abortAll.signal.aborted || e instanceof PausedError) throw new PausedError();
        if (e.fatal) throw e;
        attempt++;
        if (attempt > retries) throw e;
        await sleep(Math.min(8000, 500 * 2 ** attempt), abortAll.signal);
      }
    }
  }

  try {
    await Promise.all(state.segs.map((s) => runSegment(s).catch((e) => { abortAll.abort(); throw e; })));
  } catch (e) {
    persist();
    await fh.close().catch(() => {});
    throw e;
  } finally {
    clearInterval(saver);
    signal?.removeEventListener('abort', onAbort);
  }
  await fh.sync().catch(() => {});
  await fh.close();
  if (size) {
    const got = fs.statSync(part).size;
    if (got !== size) throw new Error(`Ukuran hasil unduhan ${got} ≠ ${size}`);
  }
  fs.renameSync(part, dest);
  try { fs.rmSync(stateFile, { force: true }); } catch {}
  return { size: fs.statSync(dest).size };
}

function httpError(status) {
  const e = new Error(status === 401 || status === 403 ? 'Akses ditolak (token Hugging Face / lisensi model?)' : status === 404 ? 'Berkas tidak ditemukan (404)' : `Server membalas ${status}`);
  if (status === 401 || status === 403 || status === 404) e.fatal = true;
  return e;
}

export async function sha256File(file, signal, onBytes = () => {}) {
  const h = crypto.createHash('sha256');
  const s = fs.createReadStream(file, { highWaterMark: 8 * 1024 * 1024 });
  for await (const chunk of s) {
    if (signal?.aborted) { s.destroy(); throw new PausedError(); }
    h.update(chunk);
    onBytes(chunk.length);
  }
  return h.digest('hex');
}

export async function isGguf(file) {
  const fh = await fs.promises.open(file, 'r');
  try {
    const b = Buffer.alloc(4);
    await fh.read(b, 0, 4, 0);
    return b.toString('latin1') === 'GGUF';
  } finally { await fh.close(); }
}

/** Salin berkas besar dengan progres, bisa dijeda/dilanjutkan (.part). */
export async function copyFileProgress(src, dest, { signal, onBytes = () => {} } = {}) {
  const part = `${dest}.part`;
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  const size = fs.statSync(src).size;
  let start = 0;
  try { start = Math.max(0, fs.statSync(part).size - 8 * 1024 * 1024); } catch {}
  if (start > size) start = 0;
  onBytes(start, { initial: true, size });
  const rs = fs.createReadStream(src, { start, highWaterMark: 8 * 1024 * 1024 });
  const ws = fs.createWriteStream(part, { flags: start ? 'r+' : 'w', start });
  const done = new Promise((res, rej) => { ws.on('finish', res); ws.on('error', rej); });
  try {
    for await (const chunk of rs) {
      if (signal?.aborted) throw new PausedError();
      if (!ws.write(chunk)) await new Promise((r) => ws.once('drain', r));
      onBytes(chunk.length);
    }
    ws.end();
    await done;
  } catch (e) { rs.destroy(); ws.destroy(); throw e; }
  if (fs.statSync(part).size !== size) throw new Error(`Ukuran salinan ${fs.statSync(part).size} ≠ ${size}`);
  fs.renameSync(part, dest);
  return { size };
}

export { EventEmitter };
