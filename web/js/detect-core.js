// Pendeteksi Live — logika murni (tanpa DOM): dipakai thread utama, worker, dan uji Node.
// Alur: Worker menjalankan model (Human/TFJS) pada gambar kecil → normalizeResult() → kotak ternormalisasi 0..1
//       → Tracker menghaluskan + memprediksi → thread utama menggambar di kanvas terpisah dengan kecepatan layar (60 fps).
// Deteksi (10–30×/dtk) dan penggambaran (60×/dtk) sengaja dipisah supaya video tetap mulus dan tajam.

export const KINDS = ['body', 'head', 'hand', 'object', 'motion'];

export const LABEL_ID = {
  person: 'Orang', bicycle: 'Sepeda', car: 'Mobil', motorcycle: 'Motor', airplane: 'Pesawat', bus: 'Bus', train: 'Kereta', truck: 'Truk', boat: 'Perahu',
  'traffic light': 'Lampu lalu lintas', 'fire hydrant': 'Hidran', 'stop sign': 'Rambu stop', 'parking meter': 'Meter parkir', bench: 'Bangku', bird: 'Burung',
  cat: 'Kucing', dog: 'Anjing', horse: 'Kuda', sheep: 'Domba', cow: 'Sapi', elephant: 'Gajah', bear: 'Beruang', zebra: 'Zebra', giraffe: 'Jerapah',
  backpack: 'Ransel', umbrella: 'Payung', handbag: 'Tas tangan', tie: 'Dasi', suitcase: 'Koper', frisbee: 'Frisbee', skis: 'Ski', snowboard: 'Papan salju',
  'sports ball': 'Bola', kite: 'Layang-layang', 'baseball bat': 'Pemukul bisbol', 'baseball glove': 'Sarung bisbol', skateboard: 'Skateboard',
  surfboard: 'Papan selancar', 'tennis racket': 'Raket tenis', bottle: 'Botol', 'wine glass': 'Gelas anggur', cup: 'Cangkir', fork: 'Garpu', knife: 'Pisau',
  spoon: 'Sendok', bowl: 'Mangkuk', banana: 'Pisang', apple: 'Apel', sandwich: 'Sandwich', orange: 'Jeruk', broccoli: 'Brokoli', carrot: 'Wortel',
  'hot dog': 'Hot dog', pizza: 'Pizza', donut: 'Donat', cake: 'Kue', chair: 'Kursi', couch: 'Sofa', 'potted plant': 'Tanaman pot', bed: 'Kasur',
  'dining table': 'Meja makan', toilet: 'Toilet', tv: 'TV', laptop: 'Laptop', mouse: 'Mouse', remote: 'Remote', keyboard: 'Keyboard', 'cell phone': 'Ponsel',
  microwave: 'Microwave', oven: 'Oven', toaster: 'Pemanggang roti', sink: 'Wastafel', refrigerator: 'Kulkas', book: 'Buku', clock: 'Jam', vase: 'Vas',
  scissors: 'Gunting', 'teddy bear': 'Boneka beruang', 'hair drier': 'Pengering rambut', toothbrush: 'Sikat gigi',
};
const HAND_ID = { hand: 'Tangan', fist: 'Tangan menggenggam', pinch: 'Tangan mencubit', point: 'Tangan menunjuk', tip: 'Tangan', pinchtip: 'Tangan mencubit' };

/** Warna per jenis (terang, terbaca di atas video gelap maupun terang). */
export const STYLE = {
  body: { color: '#4ADE80', name: 'Tubuh' },
  head: { color: '#FACC15', name: 'Kepala' },
  hand: { color: '#22D3EE', name: 'Tangan' },
  object: { color: '#A78BFA', name: 'Benda' },
  motion: { color: '#FB923C', name: 'Gerakan' },
};

/** Konfigurasi Human untuk pendeteksi: hanya modul yang dipakai, tanpa cache lintas-frame (kotak harus selalu segar). */
export function humanConfig(base = '/vendor/human/', backend = 'webgl') {
  return {
    backend, modelBasePath: `${base}models/`, wasmPath: `${base}wasm/`,
    debug: false, async: true, warmup: 'none', cacheModels: true, validateModels: false,
    cacheSensitivity: 0, skipAllowed: false, deallocate: false,
    filter: { enabled: false }, gesture: { enabled: false }, segmentation: { enabled: false },
    face: { enabled: false },
    body: { enabled: true, modelPath: 'movenet-multipose.json', maxDetected: 6, minConfidence: 0.25, skipFrames: 0, skipTime: 0 },
    // Tangan: Human baru mengembalikan hasil bila model detektor DAN landmark termuat; kotak akhir dihitung dari titik jari.
    hand: { enabled: true, landmarks: true, rotation: false, maxDetected: 6, minConfidence: 0.35, iouThreshold: 0.3, skipFrames: 0, skipTime: 0,
      detector: { modelPath: 'handtrack.json' }, skeleton: { modelPath: 'handlandmark-lite.json' } },
    object: { enabled: true, modelPath: 'centernet.json', minConfidence: 0.35, iouThreshold: 0.4, maxDetected: 12, skipFrames: 0, skipTime: 0 },
  };
}

// ---------- geometri ----------
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
export const clampBox = (b) => { const x0 = clamp(b[0], 0, 1), y0 = clamp(b[1], 0, 1), x1 = clamp(b[0] + b[2], 0, 1), y1 = clamp(b[1] + b[3], 0, 1); return [x0, y0, Math.max(0, x1 - x0), Math.max(0, y1 - y0)]; };
export function iou(a, b) {
  const x0 = Math.max(a[0], b[0]), y0 = Math.max(a[1], b[1]), x1 = Math.min(a[0] + a[2], b[0] + b[2]), y1 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x1 - x0) * Math.max(0, y1 - y0), u = a[2] * a[3] + b[2] * b[3] - i;
  return u > 0 ? i / u : 0;
}
const cen = (b) => [b[0] + b[2] / 2, b[1] + b[3] / 2];
const pad = (b, l, t, r, bt) => clampBox([b[0] - b[2] * l, b[1] - b[3] * t, b[2] * (1 + l + r), b[3] * (1 + t + bt)]);

/** Kotak ternormalisasi (0..1 terhadap bingkai video) → piksel kanvas, sesuai object-fit (cover/contain) dan cermin. */
export function mapBox(box, vw, vh, cw, ch, fit = 'cover', mirror = false) {
  if (!vw || !vh || !cw || !ch) return null;
  const s = fit === 'contain' ? Math.min(cw / vw, ch / vh) : Math.max(cw / vw, ch / vh);
  const dw = vw * s, dh = vh * s, ox = (cw - dw) / 2, oy = (ch - dh) / 2;
  let x = ox + box[0] * dw; const y = oy + box[1] * dh, w = box[2] * dw, h = box[3] * dh;
  if (mirror) x = cw - x - w;
  return [x, y, w, h];
}

// ---------- hasil Human → kotak seragam ----------
const kpMap = (b) => { const m = {}; for (const k of b.keypoints || []) { const p = k.positionRaw || k.position; if (p && k.score != null) m[k.part] = { x: p[0], y: p[1], s: k.score }; } return m; };
const vis = (p, min) => (p && p.s >= min ? p : null);

export function bodyBox(kp, o = {}) {
  const pts = Object.values(kp).filter((p) => p.s >= (o.kpMin ?? 0.25));
  if (pts.length < 4) return null;
  let x0 = 1, y0 = 1, x1 = 0, y1 = 0;
  for (const p of pts) { x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y); }
  const b = [x0, y0, x1 - x0, y1 - y0];
  if (b[2] < 0.02 || b[3] < 0.03) return null;
  return pad(b, 0.1, 0.16, 0.1, 0.05); // keypoint berhenti di mata/pergelangan: beri ruang untuk puncak kepala dan tepi badan
}

/** Kepala dari titik wajah (hidung, mata, telinga). Dihitung dalam satuan "lebar bingkai" (y ÷ aspect, aspect = lebar/tinggi bingkai) supaya proporsinya benar di bingkai 16:9:
 *  lebar dari jarak telinga/mata, tinggi ≈ 1,2× lebar, garis mata ±52% dari atas. */
export function headBox(kp, o = {}) {
  const min = o.kpMin ?? 0.3, a = o.aspect || 1;
  const nose = vis(kp.nose, min), le = vis(kp.leftEye, min), re = vis(kp.rightEye, min), la = vis(kp.leftEar, min), ra = vis(kp.rightEar, min);
  const pts = [nose, le, re, la, ra].filter(Boolean).map((p) => ({ x: p.x, y: p.y / a }));
  if (pts.length < 2) return null;
  const P = (p) => (p ? { x: p.x, y: p.y / a } : null), L = P(la), R = P(ra), E1 = P(le), E2 = P(re);
  let x0 = 9, y0 = 9, x1 = -9, y1 = -9;
  for (const p of pts) { x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y); }
  const bw = x1 - x0, bh = y1 - y0;
  let w;
  if (L && R) w = Math.hypot(L.x - R.x, L.y - R.y) * 1.02;
  else if (E1 && E2) w = Math.hypot(E1.x - E2.x, E1.y - E2.y) * 2.25;
  else w = Math.max(bw, bh) * 2.2;
  w = Math.max(w, bw * 1.4, 0.02 * Math.min(1, a));
  const h = w * 1.2, cx = (x0 + x1) / 2;
  const eyes = [E1, E2].filter(Boolean), ay = (eyes.length ? eyes : pts).reduce((s, p) => s + p.y, 0) / (eyes.length || pts.length);
  const b = clampBox([cx - w / 2, (ay - h * 0.52) * a, w, h * a]);
  return b[2] < 0.015 || b[3] < 0.02 ? null : b;
}

const sane = (b, a = 1) => { const r = (b[2] / (b[3] || 1)) * a; return b[2] > 0.012 && b[3] > 0.012 && r > 0.3 && r < 3.4; };
// Ambang per gerakan tangan: genggaman (fist) paling sering salah (paha, sepatu, wajah) → minta skor lebih tinggi.
const HAND_MIN = { hand: 0.45, point: 0.6, pinch: 0.6, fist: 0.6, tip: 0.6, pinchtip: 0.6 };

/** Hasil mentah Human → daftar item {kind,label,score,box:[x,y,w,h] 0..1}. */
export function normalizeResult(res, o = {}) {
  const items = [];
  for (const b of res.body || []) {
    if ((b.score ?? 1) < (o.bodyMin ?? 0.25)) continue;
    const kp = kpMap(b);
    const bb = bodyBox(kp, o); if (bb) items.push({ kind: 'body', label: 'Tubuh', score: b.score, box: bb });
    const hb = headBox(kp, o); if (hb) items.push({ kind: 'head', label: 'Kepala', score: Math.min(0.99, (b.score + 0.2)), box: hb });
  }
  const heads = items.filter((i) => i.kind === 'head');
  for (const h of res.hand || []) {
    if (h.label === 'face' || (h.score ?? 0) < (o.handMin ?? HAND_MIN[h.label] ?? 0.45)) continue;
    const raw = h.boxRaw || h.box; if (!raw) continue;
    const b = pad(clampBox(raw), 0.1, 0.1, 0.1, 0.1);
    if (!sane(b, o.aspect || 1)) continue;
    const c = cen(b); // wajah sering terbaca sebagai tangan: buang yang berpusat di dalam kotak kepala dan tidak yakin
    if (h.score < 0.7 && heads.some((x) => c[0] > x.box[0] && c[0] < x.box[0] + x.box[2] && c[1] > x.box[1] && c[1] < x.box[1] + x.box[3])) continue;
    items.push({ kind: 'hand', label: HAND_ID[h.label] || 'Tangan', score: h.score, box: b });
  }
  const bodies = items.filter((i) => i.kind === 'body');
  for (const ob of res.object || []) {
    if ((ob.score ?? 0) < (o.objectMin ?? 0.35) || !ob.label || ob.label === '???') continue;
    const b = clampBox(ob.boxRaw || ob.box); if (b[2] < 0.01 || b[3] < 0.01) continue;
    if (ob.label === 'person') { // orang yang tak tertangkap model tubuh tetap diberi kotak, tapi tidak digandakan
      if (ob.score >= 0.4 && !bodies.some((x) => iou(x.box, b) > 0.25)) items.push({ kind: 'body', label: 'Orang', score: ob.score, box: b });
      continue;
    }
    items.push({ kind: 'object', label: LABEL_ID[ob.label] || (ob.label[0].toUpperCase() + ob.label.slice(1)), score: ob.score, box: b, cls: ob.label });
  }
  return items;
}

// ---------- gerakan: selisih bingkai pada gambar abu-abu kecil ----------
export class Motion {
  constructor(w = 64, h = 36) { this.w = w; this.h = h; this.prev = null; this.noise = 3; this.mask = new Uint8Array(w * h); this.tmp = new Uint8Array(w * h); }
  /** gray: Uint8Array(w*h). Hasil: {level 0..1, boxes:[{box,score}], mask} (mask = sel aktif, untuk menilai "bergerak" per kotak). */
  step(gray) {
    const { w, h } = this, n = w * h;
    if (!this.prev) { this.prev = Uint8Array.from(gray); return { level: 0, boxes: [], mask: this.mask }; }
    let sum = 0; const d = this.tmp;
    for (let i = 0; i < n; i++) { const v = Math.abs(gray[i] - this.prev[i]); d[i] = v; sum += v; this.prev[i] = gray[i]; }
    const mean = sum / n;
    if (mean > 22) { this.mask.fill(0); return { level: mean / 255, boxes: [], mask: this.mask, global: true }; } // pergantian eksposur/adegan, bukan gerakan
    this.noise = this.noise * 0.95 + Math.min(mean, 8) * 0.05;
    const T = Math.max(14, this.noise * 4 + 8), m = this.mask; m.fill(0);
    let on = 0;
    for (let i = 0; i < n; i++) if (d[i] > T) { m[i] = 1; on++; }
    if (on < 4) return { level: on / n, boxes: [], mask: m };
    // dilasi 1 sel, lalu komponen terhubung (4-arah) → kotak
    const dil = new Uint8Array(n);
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) if (m[y * w + x]) for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) { const xx = x + dx, yy = y + dy; if (xx >= 0 && yy >= 0 && xx < w && yy < h) dil[yy * w + xx] = 1; }
    const seen = new Uint8Array(n), boxes = [], stack = [];
    for (let s = 0; s < n; s++) {
      if (!dil[s] || seen[s]) continue;
      let x0 = w, y0 = h, x1 = 0, y1 = 0, cnt = 0, act = 0; stack.push(s); seen[s] = 1;
      while (stack.length) {
        const p = stack.pop(), px = p % w, py = (p / w) | 0; cnt++; if (m[p]) act++;
        if (px < x0) x0 = px; if (px > x1) x1 = px; if (py < y0) y0 = py; if (py > y1) y1 = py;
        if (px > 0 && dil[p - 1] && !seen[p - 1]) { seen[p - 1] = 1; stack.push(p - 1); }
        if (px < w - 1 && dil[p + 1] && !seen[p + 1]) { seen[p + 1] = 1; stack.push(p + 1); }
        if (py > 0 && dil[p - w] && !seen[p - w]) { seen[p - w] = 1; stack.push(p - w); }
        if (py < h - 1 && dil[p + w] && !seen[p + w]) { seen[p + w] = 1; stack.push(p + w); }
      }
      if (act < 5) continue;
      boxes.push({ box: [x0 / w, y0 / h, (x1 - x0 + 1) / w, (y1 - y0 + 1) / h], score: Math.min(1, act / (cnt * 0.6)), area: act });
    }
    boxes.sort((a, b) => b.area - a.area);
    return { level: on / n, boxes: boxes.slice(0, 4).map(({ box, score }) => ({ box, score })), mask: m };
  }
}

/** Seberapa besar bagian kotak (0..1 bingkai) yang berisi sel gerak aktif. */
export function activityIn(box, mask, w, h) {
  const x0 = Math.max(0, Math.floor(box[0] * w)), y0 = Math.max(0, Math.floor(box[1] * h)), x1 = Math.min(w, Math.ceil((box[0] + box[2]) * w)), y1 = Math.min(h, Math.ceil((box[1] + box[3]) * h));
  let on = 0, n = 0;
  for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) { n++; if (mask[y * w + x]) on++; }
  return n ? on / n : 0;
}

// ---------- pelacak: cocokkan antar-deteksi, haluskan, prediksi ----------
export class Tracker {
  constructor(o = {}) {
    this.o = Object.assign({
      tau: 0.05, tauSize: 0.1, lead: 0.16, deadband: 0.08, fadeIn: 0.12, fadeOut: 0.2, matchIou: 0.1,
      ttl: { body: 0.4, head: 0.35, hand: 0.35, object: 0.9, motion: 0.3 }, minHits: { body: 1, head: 1, hand: 2, object: 2, motion: 2 },
      movingOn: 0.14, movingOff: 0.06,
    }, o);
    this.ttl0 = { ...this.o.ttl }; this.tracks = []; this.nextId = 1; this.last = 0;
  }
  reset() { this.tracks.length = 0; }
  /** Selang antar-hasil deteksi (detik): kotak harus bertahan ≥2,5× selang itu, kalau tidak berkedip di mesin yang lambat. */
  setInterval(sec) { const k = Math.max(0, sec) * 2.5; for (const kind of ['body', 'head', 'hand', 'motion']) this.o.ttl[kind] = Math.max(this.ttl0[kind], k); }
  /** Detektor objek berjalan tiap sekian detik → jaga kotak benda tetap hidup di antara dua deteksi. */
  setObjectInterval(sec) { this.o.ttl.object = Math.max(0.9, sec * 2.6); }
  /** items: hasil deteksi; t: detik saat frame DIAMBIL (dasar prediksi gerak); tNow: detik saat hasil TIBA (dasar masa hidup kotak). */
  update(items, t, tNow = t) {
    const pairs = [];
    items.forEach((it, i) => this.tracks.forEach((tr, j) => {
      if (tr.kind !== it.kind || (it.kind === 'object' && tr.cls !== it.cls)) return;
      const pr = this._pred(tr, t), v = iou(pr, it.box), a = cen(pr), b = cen(it.box);
      const dia = 0.5 * (Math.hypot(pr[2], pr[3]) + Math.hypot(it.box[2], it.box[3])), d = Math.hypot(a[0] - b[0], a[1] - b[1]) / (dia || 1);
      if (v >= this.o.matchIou || d < 0.6) pairs.push({ i, j, s: v + (1 - Math.min(d, 1)) * 0.3 });
    }));
    pairs.sort((x, y) => y.s - x.s);
    const ui = new Set(), uj = new Set();
    for (const p of pairs) {
      if (ui.has(p.i) || uj.has(p.j)) continue; ui.add(p.i); uj.add(p.j);
      const tr = this.tracks[p.j], it = items[p.i], dt = t - tr.mt;
      if (dt > 0.005) {
        const a = cen(tr.meas), b = cen(it.box), k = dt < 0.25 ? 0.55 : 0.25;
        tr.vx += (clamp((b[0] - a[0]) / dt, -3, 3) - tr.vx) * k; tr.vy += (clamp((b[1] - a[1]) / dt, -3, 3) - tr.vy) * k;
      }
      tr.meas = it.box; tr.mt = t; tr.seen = tNow; tr.hits++; tr.score = it.score; tr.label = it.label;
      if (it.act != null) { tr.act += (it.act - tr.act) * 0.5; if (!tr.moving && tr.act > this.o.movingOn) tr.moving = true; else if (tr.moving && tr.act < this.o.movingOff) tr.moving = false; }
    }
    items.forEach((it, i) => {
      if (ui.has(i)) return;
      this.tracks.push({ id: this.nextId++, kind: it.kind, cls: it.cls, label: it.label, score: it.score, meas: it.box, mt: t, seen: tNow, hits: 1, vx: 0, vy: 0,
        disp: it.box.slice(), alpha: 0, moving: false, act: it.act || 0 });
    });
  }
  // Prediksi dari waktu PENGAMBILAN frame (mt): menutup keterlambatan inferensi + selang antar-deteksi. Kecepatan kecil (getar/noise) dibuang agar kotak diam tidak melayang.
  _pred(tr, t) { const dt = clamp(t - tr.mt, 0, this.o.lead), m = tr.meas, db = this.o.deadband, sf = (v) => Math.sign(v) * Math.max(0, Math.abs(v) - db); return [m[0] + sf(tr.vx) * dt, m[1] + sf(tr.vy) * dt, m[2], m[3]]; }
  /** Kotak yang harus digambar pada waktu t (detik). Dipanggil tiap frame layar. */
  step(t) {
    const dt = clamp(t - this.last, 0, 0.1); this.last = t;
    const kp = 1 - Math.exp(-dt / this.o.tau), ks = 1 - Math.exp(-dt / this.o.tauSize), out = [];
    for (const tr of this.tracks) {
      const alive = t - tr.seen <= this.o.ttl[tr.kind], show = tr.hits >= this.o.minHits[tr.kind];
      tr.alpha = clamp(tr.alpha + (alive && show ? dt / this.o.fadeIn : -dt / this.o.fadeOut), 0, 1);
      if (!alive && tr.alpha <= 0) { tr.dead = true; continue; }
      const p = this._pred(tr, t), d = tr.disp;
      if (iou(d, p) < 0.02) { d[0] = p[0]; d[1] = p[1]; d[2] = p[2]; d[3] = p[3]; } // lompatan jauh: jangan "meluncur" melintasi layar
      else { d[0] += (p[0] - d[0]) * kp; d[1] += (p[1] - d[1]) * kp; d[2] += (p[2] - d[2]) * ks; d[3] += (p[3] - d[3]) * ks; }
      if (tr.alpha > 0.02) out.push({ id: tr.id, kind: tr.kind, label: tr.label, score: tr.score, box: d, alpha: tr.alpha, moving: tr.moving });
    }
    if (this.tracks.some((x) => x.dead)) this.tracks = this.tracks.filter((x) => !x.dead);
    return out;
  }
  get busy() { return this.tracks.length > 0; }
}
