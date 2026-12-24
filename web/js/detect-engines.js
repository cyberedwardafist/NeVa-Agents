// Mesin deteksi benda tambahan (Transformers.js + model ONNX dari Hugging Face). Tubuh & tangan tetap oleh mesin bawaan.
import { loadYolox } from './yolox.js';
import { loadPack } from './detect-packs.js';

export const ENGINES = [
  { id: 'human', desc: 'Paling ringan, langsung siap tanpa unduhan', name: 'Bawaan' },
  { id: 'dfine-n', desc: 'Ringan dan cukup teliti', name: 'D-FINE Nano', repo: 'onnx-community/dfine_n_coco-ONNX' },
  { id: 'dfine-s', desc: 'Lebih teliti, sedikit lebih berat', name: 'D-FINE Small', repo: 'onnx-community/dfine_s_coco-ONNX' },
  { id: 'rtdetr', desc: 'Paling teliti, paling berat (GPU disarankan)', name: 'RT-DETRv2', repo: 'onnx-community/rtdetr_v2_r18vd-ONNX' },
  { id: 'yolox-n', desc: 'Sangat ringan, cocok untuk laptop biasa', name: 'YOLOX Nano', repo: 'yolox/nano', file: 'yolox_nano.onnx' },
  { id: 'yolox-t', desc: 'Ringan, lebih teliti dari Nano', name: 'YOLOX Tiny', repo: 'yolox/tiny', file: 'yolox_tiny.onnx' },
  { id: 'yolos', desc: 'Alternatif ringan', name: 'YOLOS Tiny', repo: 'Xenova/yolos-tiny' },
];

export async function loadEngine(id) {
  if (id?.startsWith('paket:')) return loadPack(id, self.navigator.gpu ? 'webgpu' : 'wasm');
  const e = ENGINES.find((x) => x.id === id);
  if (!e?.repo) return null;
  const plan = await fetch(`/api/detect/plan?repo=${encodeURIComponent(e.repo)}`).then((r) => r.json()).catch(() => ({}));
  let device = plan.device === 'webgpu' && self.navigator.gpu ? 'webgpu' : 'wasm';
  if (e.file) return loadYolox(e, device);
  const T = await import('/vendor/tjs/transformers.min.js');
  T.env.allowLocalModels = false;
  T.env.remoteHost = `${self.location.origin}/detect-hf/`;
  T.env.backends.onnx.wasm.wasmPaths = '/vendor/tjs/';
  const make = (device) => T.pipeline('object-detection', e.repo, { device, dtype: device === 'webgpu' ? 'fp32' : 'q8' });
  let pipe;
  try { pipe = await make(device); } catch (err) { if (device === 'wasm') throw err; device = 'wasm'; pipe = await make(device); }
  const canvas = new OffscreenCanvas(1, 1), ctx = canvas.getContext('2d', { willReadFrequently: true });
  return {
    name: e.name, device,
    async detect(bmp) {
      canvas.width = bmp.width; canvas.height = bmp.height; ctx.drawImage(bmp, 0, 0);
      const out = await pipe(T.RawImage.fromCanvas(canvas), { threshold: 0.45, percentage: true });
      return out.filter((o) => o.label !== 'N/A').map(({ label, score, box: b }) => ({ label, score, boxRaw: [b.xmin, b.ymin, b.xmax - b.xmin, b.ymax - b.ymin] }));
    },
    dispose: () => pipe.dispose(),
  };
}
