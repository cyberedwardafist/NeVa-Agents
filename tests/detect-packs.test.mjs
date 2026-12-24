import test from 'node:test';
import assert from 'node:assert';
import { checkPack, decodeYolo8 } from '../web/js/detect-packs.js';
test('periksa paket', () => {
  assert.equal(checkPack({ name: 'a', format: 'yolov8', labels: ['x'] }, true).size, 640);
  assert.throws(() => checkPack({ name: 'a', format: 'yolov8', labels: ['x'] }, false));
  assert.equal(checkPack({ name: 'b', rules: [{ name: 'k', classes: ['cup'] }] }).type, 'aturan');
});
test('dekode yolov8', () => {
  // satu kotak di tengah gambar 100x100, dua kelas
  const out = [50, 50, 20, 20, 0.1, 0.9];
  const [hit] = decodeYolo8(out, 1, ['a', 'b'], 1, 100, 100);
  assert.equal(hit.label, 'b');
  assert.deepEqual(hit.boxRaw.map((v) => Math.round(v * 10) / 10), [0.4, 0.4, 0.2, 0.2]);
});
import { readFile } from 'node:fs/promises';
import { readZip } from '../web/js/detect-packs.js';
test('baca zip', async () => {
  const b = await readFile(new URL('../web/template-deteksi.zip', import.meta.url));
  await assert.rejects(readZip(b.buffer.slice(b.byteOffset, b.byteOffset + b.length)), /tepat satu/); // template berisi dua contoh
});
