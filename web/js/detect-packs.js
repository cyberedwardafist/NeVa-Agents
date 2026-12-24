// Slot paket deteksi: pengguna mengunggah paket.json (+ model .onnx), tanpa memperbarui aplikasi.
// Isi paket hanya DATA (tidak ada kode yang dijalankan). Disimpan di IndexedDB, dibaca halaman dan Worker.
import { iou } from './detect-core.js';

/** Periksa isi paket.json. `model` = ada berkas .onnx yang ikut diunggah. */
export function checkPack(p, model) {
  const str = (s) => typeof s === 'string' && s.trim().length > 0 && s.length <= 60;
  if (!p || !str(p.name)) throw new Error('paket.json harus punya "name".');
  if (Array.isArray(p.rules)) {
    if (!p.rules.every((r) => str(r.name) && Array.isArray(r.classes) && r.classes.every(str))) throw new Error('Tiap aturan butuh "name" dan "classes".');
    return { type: 'aturan', name: p.name, rules: p.rules.map((r) => ({ name: r.name, classes: r.classes })) };
  }
  if (!model) throw new Error('Paket model butuh berkas .onnx.');
  if (p.format !== 'yolov8') throw new Error('Format yang didukung: "yolov8" (juga hasil ekspor ONNX YOLO11).');
  if (!Array.isArray(p.labels) || !p.labels.length || !p.labels.every(str)) throw new Error('"labels" harus berisi nama kelas, urut sesuai model.');
  const size = Number(p.size || 640);
  if (!Number.isInteger(size) || size < 160 || size > 1280 || size % 32) throw new Error('"size" harus kelipatan 32 antara 160 dan 1280.');
  return { type: 'model', name: p.name, labels: p.labels, size };
}

/** Isi zip yang dibutuhkan paket: paket.json dan model .onnx (di folder mana pun, asal satu paket). */
export async function readZip(buf) {
  const v = new DataView(buf), dec = new TextDecoder();
  let end = buf.byteLength - 22;
  while (end >= 0 && v.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw new Error('Berkas zip rusak.');
  const found = [];
  for (let i = 0, o = v.getUint32(end + 16, true); i < v.getUint16(end + 10, true); i++) {
    const method = v.getUint16(o + 10, true), size = v.getUint32(o + 20, true), n = v.getUint16(o + 28, true), at = v.getUint32(o + 42, true);
    const name = dec.decode(new Uint8Array(buf, o + 46, n));
    o += 46 + n + v.getUint16(o + 30, true) + v.getUint16(o + 32, true);
    if (name.startsWith('__MACOSX') || !/(^|\/)paket\.json$|\.onnx$/i.test(name)) continue;
    const start = at + 30 + v.getUint16(at + 26, true) + v.getUint16(at + 28, true);
    let blob = new Blob([new Uint8Array(buf, start, size)]);
    if (method === 8) blob = await new Response(blob.stream().pipeThrough(new DecompressionStream('deflate-raw'))).blob();
    else if (method !== 0) throw new Error('Jenis kompresi zip tidak didukung.');
    found.push({ name: name.split('/').pop(), blob });
  }
  if (found.filter((f) => f.name === 'paket.json').length !== 1) throw new Error('Zip harus berisi tepat satu paket.json.');
  return found;
}

/** Keluaran YOLOv8 [1, 4+kelas, N]; koordinat dalam piksel masukan. */
export function decodeYolo8(out, n, labels, r, W, H, min = 0.4) {
  const found = [];
  for (let i = 0; i < n; i++) {
    let c = 0; for (let k = 1; k < labels.length; k++) if (out[(4 + k) * n + i] > out[(4 + c) * n + i]) c = k;
    const score = out[(4 + c) * n + i];
    if (score < min) continue;
    const w = out[2 * n + i] / r, h = out[3 * n + i] / r, x = out[i] / r - w / 2, y = out[n + i] / r - h / 2;
    const x0 = Math.max(0, x / W), y0 = Math.max(0, y / H);
    found.push({ label: labels[c], score, boxRaw: [x0, y0, Math.min(1, (x + w) / W) - x0, Math.min(1, (y + h) / H) - y0] });
  }
  found.sort((a, b) => b.score - a.score);
  return found.filter((a, k) => !found.slice(0, k).some((b) => b.label === a.label && iou(a.boxRaw, b.boxRaw) > 0.45));
}

const db = () => new Promise((ok, no) => { const q = indexedDB.open('neva-paket-deteksi', 1); q.onupgradeneeded = () => q.result.createObjectStore('p', { keyPath: 'id' }); q.onsuccess = () => ok(q.result); q.onerror = () => no(q.error); });
async function run(mode, fn) {
  const d = await db();
  try { return await new Promise((ok, no) => { const tx = d.transaction('p', mode), q = fn(tx.objectStore('p')); tx.oncomplete = () => ok(q.result); tx.onerror = tx.onabort = () => no(tx.error); }); }
  finally { d.close(); }
}
export const listPacks = () => run('readonly', (s) => s.getAll());
export const savePack = (p) => run('readwrite', (s) => s.put(p));
export const removePack = (id) => run('readwrite', (s) => s.delete(id));

export async function loadPack(id, device) {
  const p = await run('readonly', (s) => s.get(id));
  if (!p) throw new Error('Paket deteksi tidak ditemukan.');
  const ort = await import('/vendor/tjs/ort.webgpu.bundle.min.mjs');
  ort.env.wasm.wasmPaths = '/vendor/tjs/';
  const bytes = new Uint8Array(await p.model.arrayBuffer()), make = (d) => ort.InferenceSession.create(bytes, { executionProviders: [d] });
  let session;
  try { session = await make(device); } catch (err) { if (device === 'wasm') throw err; device = 'wasm'; session = await make(device); }
  const S = p.size, ctx = new OffscreenCanvas(S, S).getContext('2d', { willReadFrequently: true });
  return {
    name: p.name, device,
    async detect(bmp) {
      const r = Math.min(S / bmp.width, S / bmp.height);
      ctx.fillStyle = 'rgb(114,114,114)'; ctx.fillRect(0, 0, S, S); ctx.drawImage(bmp, 0, 0, bmp.width * r, bmp.height * r);
      const px = ctx.getImageData(0, 0, S, S).data, data = new Float32Array(3 * S * S);
      for (let i = 0; i < S * S; i++) for (let c = 0; c < 3; c++) data[c * S * S + i] = px[i * 4 + c] / 255;
      const res = await session.run({ [session.inputNames[0]]: new ort.Tensor('float32', data, [1, 3, S, S]) });
      const out = res[session.outputNames[0]];
      if (out.dims[1] !== 4 + p.labels.length) throw new Error(`Jumlah label (${p.labels.length}) tidak cocok dengan model (${out.dims[1] - 4}).`);
      return decodeYolo8(await out.getData(), out.dims[2], p.labels, r, bmp.width, bmp.height);
    },
    dispose: () => session.release(),
  };
}
