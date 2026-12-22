// YOLOX (Apache-2.0, ONNX resmi Megvii): pra-proses, dekode grid, dan NMS.
import { LABEL_ID, iou } from './detect-core.js';
const NAMES = Object.keys(LABEL_ID), S = 416;

/** out: [N,85] mentah. r: skala letterbox. W,H: ukuran gambar asli. */
export function decode(out, r, W, H, min = 0.4) {
  const found = [];
  let i = 0;
  for (const st of [8, 16, 32]) for (let gy = 0; gy < S / st; gy++) for (let gx = 0; gx < S / st; gx++, i++) {
    const o = i * 85, obj = out[o + 4];
    if (obj < min) continue;
    let c = 0; for (let k = 1; k < 80; k++) if (out[o + 5 + k] > out[o + 5 + c]) c = k;
    const score = obj * out[o + 5 + c];
    if (score < min) continue;
    const w = Math.exp(out[o + 2]) * st / r, h = Math.exp(out[o + 3]) * st / r;
    const x = (out[o] + gx) * st / r - w / 2, y = (out[o + 1] + gy) * st / r - h / 2;
    const x0 = Math.max(0, x / W), y0 = Math.max(0, y / H);
    found.push({ label: NAMES[c], score, boxRaw: [x0, y0, Math.min(1, (x + w) / W) - x0, Math.min(1, (y + h) / H) - y0] });
  }
  found.sort((a, b) => b.score - a.score);
  return found.filter((a, n) => !found.slice(0, n).some((b) => b.label === a.label && iou(a.boxRaw, b.boxRaw) > 0.45));
}

/** RGBA 416×416 → tensor NCHW urutan BGR, nilai 0..255. */
export function toInput(rgba) {
  const d = new Float32Array(3 * S * S);
  for (let i = 0; i < S * S; i++) for (let c = 0; c < 3; c++) d[c * S * S + i] = rgba[i * 4 + 2 - c];
  return d;
}

export async function loadYolox(e, device) {
  const ort = await import('/vendor/tjs/ort.webgpu.bundle.min.mjs');
  ort.env.wasm.wasmPaths = '/vendor/tjs/';
  const res = await fetch(`/detect-hf/${e.repo}/resolve/main/${e.file}`);
  if (!res.ok) throw new Error(`Unduhan model gagal (${res.status})`);
  const model = new Uint8Array(await res.arrayBuffer());
  const make = (d) => ort.InferenceSession.create(model, { executionProviders: [d] });
  let session;
  try { session = await make(device); } catch (err) { if (device === 'wasm') throw err; device = 'wasm'; session = await make(device); }
  const ctx = new OffscreenCanvas(S, S).getContext('2d', { willReadFrequently: true });
  return {
    name: e.name, device,
    async detect(bmp) {
      const r = Math.min(S / bmp.width, S / bmp.height);
      ctx.fillStyle = 'rgb(114,114,114)'; ctx.fillRect(0, 0, S, S); ctx.drawImage(bmp, 0, 0, bmp.width * r, bmp.height * r);
      const input = new ort.Tensor('float32', toInput(ctx.getImageData(0, 0, S, S).data), [1, 3, S, S]);
      const out = await session.run({ [session.inputNames[0]]: input });
      return decode(await out[session.outputNames[0]].getData(), r, bmp.width, bmp.height);
    },
    dispose: () => session.release(),
  };
}
