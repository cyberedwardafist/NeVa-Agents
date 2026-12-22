// Worker pendeteksi Live. Jalan di thread terpisah: model (tubuh/tangan/benda) dan hitungan gerakan TIDAK menyentuh thread utama,
// jadi video dan UI tetap mulus. Thread utama hanya mengirim gambar kecil (ImageBitmap, dipindahkan tanpa salinan) dan menerima kotak.
import { humanConfig, normalizeResult, Motion, activityIn } from './detect-core.js';

import { loadEngine } from './detect-engines.js';

let ext = null;
const MW = 64, MH = 36;
const motion = new Motion(MW, MH);
let human = null, backend = '', mctx = null;

const post = (m) => self.postMessage(m);
const errText = (e) => String((e && (e.message || e)) || e);

function motionOf(bmp) {
  if (!mctx) { const c = new OffscreenCanvas(MW, MH); mctx = c.getContext('2d', { willReadFrequently: true }); mctx.imageSmoothingQuality = 'low'; }
  mctx.drawImage(bmp, 0, 0, MW, MH);
  const d = mctx.getImageData(0, 0, MW, MH).data, g = new Uint8Array(MW * MH);
  for (let i = 0; i < g.length; i++) g[i] = (d[i * 4] * 77 + d[i * 4 + 1] * 150 + d[i * 4 + 2] * 29) >> 8;
  return motion.step(g);
}

async function boot(msg) {
  const t0 = performance.now(), base = msg.base || '/vendor/human/';
  const mod = await import(`${base}human.esm.js`), Human = mod.default || mod.Human;
  let last = null;
  for (const be of msg.backends || ['humangl', 'webgl', 'wasm']) {
    try {
      const h = new Human(humanConfig(base, be));
      await h.init(); await h.load();
      const got = h.tf.getBackend();
      if (be !== 'wasm' && got !== be && got !== 'humangl' && got !== 'webgl') throw new Error(`backend ${be} tidak tersedia (dapat ${got})`);
      // Pemanasan: kompilasi shader & alokasi tensor sekarang, bukan saat frame pertama (kalau tidak, ada jeda ±1 dtk).
      const c = new OffscreenCanvas(256, 144), x = c.getContext('2d');
      const g = x.createLinearGradient(0, 0, 256, 144); g.addColorStop(0, '#345'); g.addColorStop(1, '#dcb'); x.fillStyle = g; x.fillRect(0, 0, 256, 144);
      for (let i = 0; i < 2; i++) { const bm = await createImageBitmap(c); await h.detect(bm, { object: { enabled: true } }); bm.close(); }
      human = h; backend = got; motion.prev = null;
      return { backend: got, ms: Math.round(performance.now() - t0), tried: be };
    } catch (e) { last = e; try { human?.tf?.engine?.().reset?.(); } catch {} }
  }
  throw last || new Error('Tidak ada backend yang bisa dipakai');
}

async function frame(m) {
  const { bmp, id, withObjects } = m, W = bmp.width, H = bmp.height;
  let mot = { boxes: [], level: 0, mask: null }, items = [], err = '';
  try { mot = motionOf(bmp); } catch (e) { err = 'gerak: ' + errText(e); }
  const t0 = performance.now();
  try {
    const res = await human.detect(bmp, { object: { enabled: !!withObjects && !ext } });
    if (ext && withObjects) {
      try { res.object = await ext.detect(bmp); }
      catch (e) { post({ type: 'engine', error: errText(e) }); ext = null; }
    }
    items = normalizeResult(res, { aspect: W / H });
    if (mot.mask) for (const it of items) it.act = activityIn(it.box, mot.mask, MW, MH);
  } catch (e) { err = errText(e); }
  const ms = performance.now() - t0;
  try { bmp.close(); } catch {}
  post({ type: 'result', id, ms, items, motion: mot.boxes, level: mot.level, global: !!mot.global, withObjects: !!withObjects, w: W, h: H, err });
}

// Antrian pesan dijalankan berurutan; thread utama hanya mengirim frame baru bila hasil sebelumnya sudah kembali (tanpa antrean menumpuk).
let chain = Promise.resolve();
self.onmessage = (ev) => {
  const m = ev.data;
  if (m.type === 'init') chain = chain.then(() => boot(m).then((r) => post({ type: 'ready', ...r }), (e) => post({ type: 'error', message: errText(e) })));
  // Dimuat di luar antrean: selama mengunduh, mesin bawaan tetap bekerja.
  else if (m.type === 'engine') loadEngine(m.engine).then((x) => { ext = x; if (x) post({ type: 'engine', name: x.name, device: x.device }); }, (e) => post({ type: 'engine', error: errText(e) }));
  else if (m.type === 'frame') { if (!human) { try { m.bmp.close(); } catch {} post({ type: 'result', id: m.id, ms: 0, items: [], motion: [], level: 0, err: 'belum siap' }); return; } chain = chain.then(() => frame(m)); }
  else if (m.type === 'dispose') { try { human?.tf?.engine?.().disposeVariables?.(); } catch {} self.close(); }
};
self.addEventListener('unhandledrejection', (e) => post({ type: 'error', message: errText(e.reason), soft: true }));
