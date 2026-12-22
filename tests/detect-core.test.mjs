// Uji logika inti pendeteksi Live (tanpa browser): node --test tests/detect-core.test.mjs
import test from 'node:test'; import assert from 'node:assert/strict';
import { mapBox, iou, Tracker, Motion, headBox, normalizeResult, activityIn } from '../web/js/detect-core.js';

const near = (a, b, e, m) => assert.ok(Math.abs(a - b) <= e, `${m || ''} ${a} ≉ ${b} (±${e})`);

test('mapBox: cover, contain, dan cermin', () => {
  // 1280×720 di kanvas 800×800: cover memotong sisi kiri/kanan
  let r = mapBox([0.5, 0.5, 0.1, 0.1], 1280, 720, 800, 800, 'cover'); near(r[0], 400, 0.01); near(r[1], 400, 0.01); near(r[2], 142.2, 0.1);
  r = mapBox([0, 0, 1, 1], 1280, 720, 800, 800, 'cover'); near(r[0], -311.1, 0.1); near(r[2], 1422.2, 0.1); // meluap = benar (terpotong)
  // contain memberi pita atas/bawah
  r = mapBox([0, 0, 1, 1], 1280, 720, 800, 800, 'contain'); near(r[1], 175, 0.01); near(r[3], 450, 0.01);
  // cermin: tepi kiri video jadi tepi kanan kanvas
  const m = mapBox([0, 0, 0.25, 1], 1280, 720, 1280, 720, 'cover', true); near(m[0], 960, 0.01); near(m[2], 320, 0.01);
  assert.equal(mapBox([0, 0, 1, 1], 0, 0, 10, 10), null);
});

test('headBox: proporsi benar di bingkai 16:9 (tinggi piksel ≈ 1,2× lebar)', () => {
  const a = 16 / 9, kp = { nose: { x: 0.5, y: 0.4, s: 0.9 }, leftEye: { x: 0.52, y: 0.37, s: 0.9 }, rightEye: { x: 0.48, y: 0.37, s: 0.9 }, leftEar: { x: 0.55, y: 0.385, s: 0.9 }, rightEar: { x: 0.45, y: 0.385, s: 0.9 } };
  const b = headBox(kp, { aspect: a }), wpx = b[2] * 1280, hpx = b[3] * 720;
  near(hpx / wpx, 1.2, 0.05, 'rasio piksel'); near(b[0] + b[2] / 2, 0.5, 0.01);
  assert.equal(headBox({ nose: { x: 0.5, y: 0.5, s: 0.9 } }, { aspect: a }), null, 'satu titik tidak cukup');
});

test('normalizeResult: saring tangan palsu, tanpa duplikat orang', () => {
  const kp = (part, x, y, s = 0.9) => ({ part, positionRaw: [x, y, 0], score: s });
  const body = { score: 0.8, keypoints: [kp('nose', .5, .2), kp('leftEye', .52, .18), kp('rightEye', .48, .18), kp('leftShoulder', .6, .35), kp('rightShoulder', .4, .35), kp('leftHip', .58, .65), kp('rightHip', .42, .65), kp('leftAnkle', .58, .95)] };
  const res = {
    body: [body],
    hand: [{ label: 'hand', score: 0.7, boxRaw: [.7, .5, .08, .12] }, { label: 'face', score: 0.9, boxRaw: [.4, .1, .1, .1] }, { label: 'fist', score: 0.5, boxRaw: [.1, .8, .05, .08] }, { label: 'hand', score: 0.5, boxRaw: [.47, .15, .05, .07] }],
    object: [{ label: 'person', score: 0.9, boxRaw: [.35, .1, .3, .88] }, { label: 'person', score: 0.8, boxRaw: [.05, .2, .15, .7] }, { label: 'cup', score: 0.7, boxRaw: [.8, .8, .05, .08] }, { label: 'cup', score: 0.2, boxRaw: [.1, .1, .05, .05] }],
  };
  const it = normalizeResult(res, { aspect: 16 / 9 }), k = (n) => it.filter((i) => i.kind === n);
  assert.equal(k('head').length, 1); assert.equal(k('hand').length, 1, 'wajah, genggaman lemah, dan tangan di dalam kepala dibuang');
  assert.equal(k('body').length, 2, 'orang kedua (tak terbaca model tubuh) tetap dapat kotak; orang pertama tidak digandakan');
  assert.deepEqual(k('object').map((o) => o.label), ['Cangkir']);
});

test('Tracker: mengikuti gerak, menghaluskan noise, tidak melompat', () => {
  const tr = new Tracker(), truth = (t) => 0.1 + 0.5 * t; let seed = 7; const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647 - 0.5);
  let prev = null, maxJump = 0, errSum = 0, n = 0, rawJit = 0, dispJit = 0, prevRaw = null;
  for (let f = 0; f < 240; f++) {
    const t = f / 60;
    if (f % 4 === 0) { const x = truth(t - 0.03) + rnd() * 0.01, b = [x, 0.3, 0.2, 0.3]; if (prevRaw != null) rawJit += Math.abs(x - prevRaw); prevRaw = x; tr.update([{ kind: 'body', label: 'Tubuh', score: .9, box: b }], t - 0.03, t); } // deteksi 15×/dtk; frame diambil 30 ms sebelum hasil tiba
    const out = tr.step(t); if (!out.length) continue; const d = out[0].box;
    if (prev != null) { maxJump = Math.max(maxJump, Math.abs(d[0] - prev)); dispJit += Math.abs(d[0] - prev); } prev = d[0];
    if (t > 1) { errSum += Math.abs(d[0] - truth(t)); n++; }
  }
  assert.ok(maxJump < 0.02, `lompatan antar-frame ${maxJump}`);
  assert.ok(errSum / n < 0.03, `galat rata-rata ${errSum / n}`);
  assert.ok(dispJit / 4 < rawJit * 1.3, 'gerak tertampil tidak lebih bergetar daripada pengukuran mentah');
});

test('Tracker: minHits, masa hidup, memudar, dan dibuang', () => {
  const tr = new Tracker(), hand = { kind: 'hand', label: 'Tangan', score: .8, box: [.4, .4, .1, .1] };
  tr.update([hand], 0); assert.equal(tr.step(0.016).length, 0, 'tangan butuh 2 deteksi');
  tr.update([hand], 0.05); let out = tr.step(0.07); for (let t = 0.07; t < 0.4; t += 0.016) out = tr.step(t); assert.equal(out.length, 1); near(out[0].alpha, 1, 0.01);
  for (let t = 0.4; t < 0.55; t += 0.016) out = tr.step(t); assert.equal(out.length, 1, 'masih hidup ≤ ttl');
  for (let t = 0.55; t < 1.2; t += 0.016) out = tr.step(t); assert.equal(out.length, 0, 'sudah dibuang'); assert.equal(tr.tracks.length, 0);
  tr.setInterval(1.0); assert.ok(tr.o.ttl.hand >= 2.5, 'ttl menyesuaikan selang deteksi yang lambat');
});

test('Tracker: dua benda sejenis tidak tertukar', () => {
  const tr = new Tracker(), A = (x) => ({ kind: 'object', cls: 'cup', label: 'Cangkir', score: .8, box: [x, .5, .08, .1] });
  for (let i = 0; i < 6; i++) tr.update([A(0.2 + i * 0.01), A(0.7 - i * 0.01)], i * 0.05);
  const ids = tr.tracks.map((t) => t.id).sort(); assert.equal(ids.length, 2); assert.deepEqual(ids, [1, 2]);
});

test('Motion: kotak mengikuti objek bergerak, abaikan noise & perubahan eksposur', () => {
  const W = 64, H = 36, mk = (v, noise = 0, block = null) => { const g = new Uint8Array(W * H).fill(v); if (noise) for (let i = 0; i < g.length; i++) g[i] += ((i * 2654435761) >>> 0) % (noise * 2 + 1) - noise; if (block) for (let y = block[1]; y < block[1] + block[3]; y++) for (let x = block[0]; x < block[0] + block[2]; x++) g[y * W + x] = 230; return g; };
  const m = new Motion(W, H); m.step(mk(100, 2)); for (let i = 0; i < 5; i++) assert.equal(m.step(mk(100, 2)).boxes.length, 0, 'noise sensor bukan gerakan');
  m.step(mk(100, 0, [10, 10, 8, 8])); const r = m.step(mk(100, 0, [14, 10, 8, 8]));
  assert.ok(r.boxes.length >= 1); const b = r.boxes[0].box; assert.ok(iou(b, [10 / W, 10 / H, 12 / W, 8 / H]) > 0.3, 'kotak gerak menutupi area yang bergeser');
  assert.ok(activityIn([8 / W, 8 / H, 14 / W, 12 / H], r.mask, W, H) > 0.1); near(activityIn([0.8, 0.8, 0.15, 0.15], r.mask, W, H), 0, 0.001);
  const g = new Motion(W, H); g.step(mk(60)); const gr = g.step(mk(140)); assert.equal(gr.boxes.length, 0); assert.ok(gr.global, 'lonjakan eksposur dianggap global');
});

test('Tracker: hasil yang tiba sangat terlambat (mesin lambat) tetap ditampilkan', () => {
  const tr = new Tracker(); tr.update([{ kind: 'body', label: 'Tubuh', score: .9, box: [.3, .3, .2, .3] }], 10 - 5, 10); // frame diambil 5 dtk lalu
  const out = tr.step(10.05); assert.equal(out.length, 1, 'tampil walau frame berumur 5 dtk');
});
