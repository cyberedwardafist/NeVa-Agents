// Pendeteksi Live (thread utama). Prinsip supaya video tidak patah-patah dan gambarnya tidak turun mutu:
//  1. <video> tidak disentuh sama sekali: tetap dirender native (akselerasi perangkat keras) pada resolusi & fps kamera penuh.
//  2. Model berjalan di Worker. Yang dikirim ke sana hanya salinan KECIL (≤640 px, ImageBitmap dipindahkan tanpa salinan).
//  3. Tak ada antrean: frame baru dikirim hanya saat hasil sebelumnya sudah kembali (terbaru-menang), jadi tidak ada keterlambatan menumpuk.
//  4. Kotak digambar di <canvas> terpisah di atas video, tiap frame layar (60 fps) memakai pelacak yang menghaluskan + memprediksi,
//     jadi gerak kotak mulus walau deteksinya 10–30×/dtk.
//  5. Beban menyesuaikan diri: ukuran gambar dan frekuensi detektor benda naik-turun mengikuti kecepatan mesin.
import { applyRules } from './detect-rules.js';
import { toast } from './util.js';
import { Tracker, mapBox, iou, STYLE } from './detect-core.js';
import { post } from './api.js';

const SIDES = [320, 384, 448, 512, 576, 640];
const IDLE_MS = 90000;               // worker dimatikan bila Live ditutup >90 dtk (masuk lagi dalam waktu itu = langsung siap)
const DRAW_ORDER = ['body', 'object', 'head', 'hand', 'motion'];
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const BASE = new URL('../vendor/human/', import.meta.url).pathname;

const told = new Map();
const readRules = () => { try { return JSON.parse(localStorage.getItem('neva.det.rules')) || []; } catch { return []; } };

export function createDetector() {
  let booted = '', worker = null, readyP = null, state = 'off', backend = '', errMsg = '', idleT = 0;
  let view = null, size = { cw: 0, ch: 0, dpr: 1 }, ro = null;
  let active = false, loopId = 0, rafId = 0, inflight = false, seq = 0, cycle = 0, errRun = 0, lastRes = 0;
  // Rem otomatis: kelancaran layar didahulukan. Bila selang frame layar (rAF) melebar saat deteksi jalan, jeda antar-deteksi diperpanjang.
  let gap = 0, rafDt = 0, rafLast = 0, baseDt = 16.7, rafN = 0, lastAdapt = 0;
  const tracker = new Tracker(), seen = new Map(); let lastSave = 0;
  const st = { ms: 0, msObj: 0, msNo: 0, fps: 0, side: 512, n: 0, objEvery: 3 };
  const labelW = new Map(), dbg = [], sentAt = new Map();

  const status = () => view?.onStatus?.({ state, backend, msg: errMsg });

  function engineId() { try { return localStorage.getItem('neva.det.engine') || 'human'; } catch { return 'human'; } }
  // ---------- worker ----------
  function backends() { try { const o = localStorage.getItem('neva.det.be'); if (o) return o.split(','); } catch {} return ['humangl', 'webgl', 'wasm']; }
  // Tiap backend dicoba dengan worker sendiri dan batas waktu: GPU yang macet (bukan error) tidak boleh menahan selamanya → jatuh ke backend berikutnya.
  function bootOne(be, ms) {
    return new Promise((resolve, reject) => {
      let w; try { w = new Worker(new URL('./detect-worker.js', import.meta.url), { type: 'module' }); } catch (e) { reject(e); return; }
      const fail = (e) => { clearTimeout(to); try { w.terminate(); } catch {} reject(e instanceof Error ? e : new Error(String(e))); };
      const to = setTimeout(() => fail(new Error(`Backend ${be} terlalu lama dimuat.`)), ms);
      w.onmessage = (ev) => {
        const m = ev.data;
        if (m.type === 'ready') { clearTimeout(to); worker = w; w.onmessage = (e2) => { const r = e2.data; if (r.type === 'result') onResult(r); else if (r.type === 'engine') view?.onEngine?.(r); }; w.onerror = null; booted = engineId(); w.postMessage({ type: 'engine', engine: booted }); resolve(m); }
        else if (m.type === 'error' && !m.soft) fail(new Error(m.message));
      };
      w.onerror = (e) => fail(new Error(e.message || 'Worker pendeteksi gagal dijalankan.'));
      w.postMessage({ type: 'init', base: BASE, backends: [be] });
    });
  }
  function boot() {
    if (readyP) return readyP;
    clearTimeout(idleT); state = 'loading'; errMsg = ''; status();
    readyP = (async () => {
      const list = backends(); let last = null;
      for (let i = 0; i < list.length; i++) {
        try { const m = await bootOne(list[i], i === list.length - 1 ? 150000 : 45000); backend = m.backend; state = 'ready'; if (backend === 'wasm') { st.side = 384; st.objEvery = 4; } status(); return m; }
        catch (e) { last = e; }
      }
      throw last || new Error('Tidak ada backend yang bisa dipakai.');
    })();
    readyP.catch((e) => { state = 'error'; errMsg = String(e?.message || e); status(); kill(); });
    return readyP;
  }
  function kill() { try { worker?.terminate(); } catch {} worker = null; readyP = null; inflight = false; if (state !== 'error') state = 'off'; }

  // ---------- pengambilan frame ----------
  function schedule(id) {
    const v = view?.video; if (!v) return;
    if ('requestVideoFrameCallback' in v) v.requestVideoFrameCallback(() => tick(id)); else requestAnimationFrame(() => tick(id));
  }
  function tick(id) {
    if (id !== loopId || !active || !view) return;
    schedule(id);
    if (inflight || document.hidden || state !== 'ready') return;
    if (performance.now() - lastRes < Math.max(gap, backend === 'wasm' ? st.ms * 0.8 : 0)) return; // jeda rem / siklus kerja ≤55% untuk jalur CPU
    const v = view.video; if (v.readyState < 2 || !v.videoWidth || v.paused) return;
    const k = st.side / Math.max(v.videoWidth, v.videoHeight), w = Math.max(32, Math.round(v.videoWidth * k)), h = Math.max(32, Math.round(v.videoHeight * k));
    inflight = true;
    createImageBitmap(v, { resizeWidth: w, resizeHeight: h, resizeQuality: 'low' }).then((bmp) => {
      if (id !== loopId || !worker) { bmp.close(); inflight = false; return; }
      const fid = ++seq; sentAt.set(fid, performance.now()); if (sentAt.size > 8) sentAt.delete(sentAt.keys().next().value);
      worker.postMessage({ type: 'frame', id: fid, withObjects: cycle++ % st.objEvery === 0, bmp }, [bmp]);
    }).catch(() => { inflight = false; });
  }

  // ---------- hasil ----------
  function onResult(m) {
    inflight = false;
    const now = performance.now();
    dbg.push({ ms: Math.round(m.ms), obj: m.withObjects, n: m.items.length, w: m.w, h: m.h, err: m.err }); if (dbg.length > 60) dbg.shift();
    if (m.err) { if (++errRun >= 8) { state = 'error'; errMsg = m.err; status(); setActive(false); kill(); } return; }
    errRun = 0;
    if (!active) return;
    // statistik + penyesuaian beban
    const ema = (a, b, k = 0.15) => (a ? a + (b - a) * k : b);
    st.ms = ema(st.ms, m.ms); if (m.withObjects) st.msObj = ema(st.msObj, m.ms); else st.msNo = ema(st.msNo, m.ms);
    if (lastRes) st.fps = ema(st.fps, 1000 / Math.max(1, now - lastRes), 0.1); lastRes = now;
    if (++st.n % 12 === 0) {
      if (st.ms < 22 && st.side < SIDES[SIDES.length - 1]) st.side = SIDES[SIDES.indexOf(st.side) + 1] || st.side;
      else if (st.ms > 55 && st.side > SIDES[0]) st.side = SIDES[SIDES.indexOf(st.side) - 1] || st.side;
      const extra = Math.max(0, st.msObj - st.msNo);
      st.objEvery = extra < 6 ? 1 : clamp(Math.ceil(extra / 8), 2, 10);
    }
    tracker.setObjectInterval(st.objEvery * (st.fps ? 1 / st.fps : 0.05)); tracker.setInterval(st.fps ? 1 / st.fps : 0.05);
    const t = (sentAt.get(m.id) ?? now) / 1000, items = m.items.slice(); sentAt.delete(m.id); // waktu pengambilan frame, bukan waktu hasil tiba
    // gerakan yang tidak sama dengan kotak lain ditampilkan sebagai kotak "Gerakan"
    if (!m.global) for (const mb of m.motion || []) if (!items.some((it) => it.kind !== 'motion' && iou(it.box, mb.box) > 0.55)) items.push({ kind: 'motion', label: 'Gerakan', score: mb.score, box: mb.box, act: 1 });
    // Deteksi buatan pengguna (Pengaturan → Deteksi): ganti nama kotak dan beri tahu, paling sering tiap 30 detik.
    for (const name of applyRules(items, readRules())) if (now - (told.get(name) || 0) > 30000) { told.set(name, now); toast(`Terdeteksi: ${name}`, 'ok'); }
    tracker.update(items, t, now / 1000);
    for (const it of items) if (it.kind === 'object' && it.score >= 0.6) seen.set(it.cls, it.box);
    if (seen.size && now - lastSave > 10000) { lastSave = now; learn(); }
  }

  // Pustaka benda: paling sering tiap 10 dtk, jadi tidak membebani video real-time.
  function learn() {
    const v = view?.video; if (!v?.videoWidth) return;
    const items = [...seen].map(([label, [x, y, w, h]]) => {
      const sw = Math.max(1, w * v.videoWidth), sh = Math.max(1, h * v.videoHeight), k = 96 / Math.max(sw, sh), c = document.createElement('canvas');
      c.width = Math.max(1, Math.round(sw * k)); c.height = Math.max(1, Math.round(sh * k));
      c.getContext('2d').drawImage(v, x * v.videoWidth, y * v.videoHeight, sw, sh, 0, 0, c.width, c.height);
      return { label, ratio: sw / sh, thumb: c.toDataURL('image/jpeg', 0.6) };
    });
    seen.clear(); post('/api/detect/library', { items }).catch(() => {});
  }

  // ---------- penggambaran ----------
  function resize() {
    if (!view) return; const c = view.canvas, r = c.getBoundingClientRect(), dpr = Math.min(2, window.devicePixelRatio || 1);
    size = { cw: r.width, ch: r.height, dpr };
    const W = Math.max(1, Math.round(r.width * dpr)), H = Math.max(1, Math.round(r.height * dpr));
    if (c.width !== W || c.height !== H) { c.width = W; c.height = H; }
  }
  function textW(ctx, s) { let w = labelW.get(s); if (w == null) { w = ctx.measureText(s).width; if (labelW.size > 300) labelW.clear(); labelW.set(s, w); } return w; }
  function drawBox(ctx, px, r) {
    const [x, y, w, h] = px, c = STYLE[r.kind].color, motionKind = r.kind === 'motion';
    ctx.globalAlpha = r.alpha;
    ctx.fillStyle = c; ctx.globalAlpha = r.alpha * 0.035; ctx.fillRect(x, y, w, h); ctx.globalAlpha = r.alpha; // isian nyaris tak terlihat: wajah/benda tidak boleh berubah warna
    ctx.strokeStyle = c; ctx.lineWidth = motionKind ? 1.5 : 2;
    if (motionKind) { ctx.setLineDash([6, 5]); ctx.strokeRect(x, y, w, h); ctx.setLineDash([]); }
    else { // sudut saja → tidak menutupi isi gambar
      const L = Math.min(20, w / 3, h / 3);
      ctx.beginPath();
      ctx.moveTo(x, y + L); ctx.lineTo(x, y); ctx.lineTo(x + L, y);
      ctx.moveTo(x + w - L, y); ctx.lineTo(x + w, y); ctx.lineTo(x + w, y + L);
      ctx.moveTo(x + w, y + h - L); ctx.lineTo(x + w, y + h); ctx.lineTo(x + w - L, y + h);
      ctx.moveTo(x + L, y + h); ctx.lineTo(x, y + h); ctx.lineTo(x, y + h - L);
      ctx.stroke();
    }
    const pct = r.kind === 'object' || r.kind === 'hand' ? ` ${Math.round(r.score * 100)}%` : '';
    const txt = `${r.label}${pct}${r.moving && !motionKind ? ' • bergerak' : ''}`, tw = textW(ctx, txt) + 12, th = 18;
    let lx = x, ly = y - th - 1; if (ly < 2) ly = y + 2; if (lx + tw > size.cw) lx = size.cw - tw;
    ctx.fillStyle = c; ctx.globalAlpha = r.alpha * 0.92; ctx.beginPath(); ctx.roundRect ? ctx.roundRect(lx, ly, tw, th, 5) : ctx.rect(lx, ly, tw, th); ctx.fill();
    ctx.globalAlpha = r.alpha; ctx.fillStyle = '#0b0f0e'; ctx.fillText(txt, lx + 6, ly + 13);
  }
  function frame(ts) {
    rafId = 0; if (!active || !view) return;
    rafId = requestAnimationFrame(frame);
    if (rafLast && !document.hidden) { // ukur kelancaran layar
      const dt = ts - rafLast;
      if (dt < 250) { rafDt = rafDt ? rafDt + (dt - rafDt) * 0.06 : dt; if (++rafN > 90) baseDt = clamp(Math.min(baseDt, rafDt), 6.9, 33.3); }
      if (ts - lastAdapt > 500 && state === 'ready') {
        lastAdapt = ts; const thr = Math.max(22, baseDt * 1.35);
        if (rafDt > thr) gap = Math.min(400, gap * 1.6 + 25); else if (rafDt < thr * 0.8) gap = gap < 4 ? 0 : gap * 0.85;
      }
    }
    rafLast = ts;
    const list = tracker.step(ts / 1000), ctx = view.ctx, v = view.video;
    if (!list.length && !view.hud?.() && !frame.dirty) return; // tak ada yang digambar & kanvas sudah bersih
    if (size.cw === 0) resize();
    ctx.setTransform(size.dpr, 0, 0, size.dpr, 0, 0); ctx.clearRect(0, 0, size.cw, size.ch);
    ctx.font = '600 12px system-ui, -apple-system, "Segoe UI", sans-serif'; ctx.textBaseline = 'alphabetic';
    const vi = view.getView?.() || { fit: 'cover', mirror: false };
    list.sort((a, b) => DRAW_ORDER.indexOf(a.kind) - DRAW_ORDER.indexOf(b.kind));
    for (const r of list) { const px = mapBox(r.box, v.videoWidth, v.videoHeight, size.cw, size.ch, vi.fit, vi.mirror); if (px) drawBox(ctx, px, r); }
    ctx.globalAlpha = 1;
    if (view.hud?.()) hud(ctx);
    frame.dirty = list.length > 0 || !!view.hud?.();
  }
  function hud(ctx) {
    const s = `Deteksi ${st.fps ? st.fps.toFixed(0) : '–'}/dtk · ${st.ms ? st.ms.toFixed(0) : '–'} ms · ${backend || '…'} · ${st.side}px · benda 1/${st.objEvery} · jeda ${Math.round(gap)}`, w = textW(ctx, s) + 12;
    ctx.fillStyle = 'rgba(0,0,0,.55)'; ctx.beginPath(); ctx.roundRect ? ctx.roundRect(12, 60, w, 20, 6) : ctx.rect(12, 60, w, 20); ctx.fill();
    ctx.fillStyle = '#fff'; ctx.fillText(s, 18, 74);
  }

  // ---------- kendali ----------
  function setActive(on) {
    on = !!on && !!view;
    if (on === active) { if (on && state === 'off') boot().catch(() => {}); return; }
    active = on; loopId++;
    if (on) {
      clearTimeout(idleT); inflight = false; cycle = 0; errRun = 0; lastRes = 0; gap = 0; rafLast = 0; rafDt = 0; rafN = 0; tracker.reset(); resize();
      boot().then(() => { if (active) { schedule(loopId); } }).catch(() => {});
      if (!rafId) rafId = requestAnimationFrame(frame);
    } else {
      if (rafId) cancelAnimationFrame(rafId); rafId = 0; tracker.reset(); inflight = false;
      if (view) { view.ctx.setTransform(1, 0, 0, 1, 0, 0); view.ctx.clearRect(0, 0, view.canvas.width, view.canvas.height); }
    }
  }
  return {
    get engine() { return engineId(); },
    /** Ganti mesin: worker dimulai ulang agar memori GPU model lama langsung dilepas. */
    setEngine(id) { try { localStorage.setItem('neva.det.engine', id); } catch {} const was = active; setActive(false); kill(); state = 'off'; setActive(was); },
    /** Siapkan worker + model di latar belakang (dipanggil saat masuk Live) supaya saat dibutuhkan sudah siap. */
    prewarm() { boot().catch(() => {}); },
    attach(v) { // v: {video, canvas, getView(): {fit, mirror}, onStatus(s), hud(): boolean}
      clearTimeout(idleT); if (readyP && booted && booted !== engineId()) { kill(); state = 'off'; } // mesin diganti dari Pengaturan
      view = { ...v, ctx: v.canvas.getContext('2d', { desynchronized: true }) };
      ro = new ResizeObserver(resize); ro.observe(v.canvas); resize(); status();
    },
    detach() { setActive(false); ro?.disconnect(); ro = null; view = null; clearTimeout(idleT); idleT = setTimeout(() => { kill(); state = 'off'; }, IDLE_MS); },
    setActive,
    get state() { return state; }, get backend() { return backend; }, get stats() { return { ...st }; },
    /** Untuk uji: kotak yang sedang digambar. */
    _tracks(t = performance.now() / 1000) { return tracker.step(t); }, _dbg: dbg,
  };
}
