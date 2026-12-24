// Logika murni suara (tanpa DOM, bisa diuji di Node): pembersih teks ucapan, pemecah kalimat streaming, kata panggil (fuzzy), VAD, penyandi WAV.
// Diadaptasi dari mesin suara proyek contoh, tanpa persona.
const NL = '\u0001';                                   // penanda batas baris (batas kalimat keras)
const LETTER = /[\p{L}\p{N}]/u;

/* ---------- pembersih teks untuk diucapkan ---------- */
const EMOJI = /[\u{1F300}-\u{1FAFF}☀-➿️]/gu;
export function cleanForSpeech(md, o) {
  o = o || {};
  let t = String(md || '').replace(/\r/g, '');
  let first = true;
  const phrase = () => { const p = first ? NL + 'Kodenya kutampilkan di layar.' + NL : NL; first = false; return p; };
  t = t.replace(/```[\s\S]*?```/g, phrase);            // blok kode tertutup
  const open = t.indexOf('```');
  if (open >= 0) t = t.slice(0, open) + (o.final ? phrase() : NL);   // blok kode yang belum tertutup (streaming)
  t = t.replace(/<think>[\s\S]*?<\/think>/g, ' ').replace(/<[^>\n]+>/g, ' ');
  t = t.replace(/!\[[^\]]*\]\([^)]*\)/g, ' ').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1');
  t = t.replace(/https?:\/\/\S*[^\s.,;:!?)\]]/g, ' tautan ').replace(/`([^`\n]*)`/g, '$1');
  const lines = t.split('\n').map(l => {
    if (/^\s*(\|?\s*:?-{2,}:?\s*)+\|?\s*$/.test(l) && /[-|]/.test(l)) return '';       // garis tabel / ---
    l = l.replace(/^\s{0,3}#{1,6}\s*/, '').replace(/^\s*>+\s?/, '').replace(/^\s*([-*+•]|\d+[.)])\s+/, '');
    l = l.replace(/\|/g, ', ').replace(/^\s*,\s*/, '').replace(/,\s*$/, '');
    l = l.replace(/\*+/g, '').replace(/~~/g, '').replace(/(^|[\s(])_+([^_\n]+?)_+(?=[\s).,!?]|$)/g, '$1$2');
    return l.replace(EMOJI, '').replace(/[ \t]+/g, ' ').replace(/\s+([.,;:!?])/g, '$1').trim();
  });
  t = lines.join(NL).replace(/\u0001{2,}/g, NL).replace(/^\u0001+/, '');
  return o.plain ? t.split(NL).join('. ').replace(/([.!?:;])\s*\./g, '$1').trim() : t;
}

/* ---------- pemecah kalimat ---------- */
const ABBR = new Set(('dr drs ir prof hj h kh bpk ibu sdr no nr hal tgl bln thn jl gg rt rw kec kab kel yg dg dgn tsb dll dsb dst dkk spt mis ' +
  'cth ttg sbg pt cv tbk ltd inc co vs mr mrs ms st mt jr sr fig al approx etc eg ie sekr dir kol let jend mayjen brigjen kapt').split(' '));
function isBoundaryDot(t, i) {                         // t[i] === '.'  (diikuti spasi)
  let j = i - 1;
  while (j >= 0 && /[\p{L}.]/u.test(t[j])) j--;
  const word = t.slice(j + 1, i).toLowerCase().replace(/\./g, '');
  if (ABBR.has(word) || /^\p{L}$/u.test(t.slice(j + 1, i))) return false;     // singkatan / inisial
  if (/\d$/.test(t.slice(0, i)) && /^\s+\d/.test(t.slice(i + 1, i + 3))) return false;    // "3. 5"
  let k = i + 1; while (k < t.length && /\s/.test(t[k])) k++;
  if (k < t.length && /\p{Ll}/u.test(t[k])) return false;                        // titik diikuti huruf kecil
  return true;
}
/* -> indeks akhir (eksklusif) tiap kalimat LENGKAP di t. final=true: sisa teks juga dianggap lengkap. */
function boundaries(t, o) {
  o = o || {};
  const ends = [], n = t.length;
  let i = 0;
  while (i < n) {
    const c = t[i];
    if (c === NL) { ends.push(i + 1); i++; continue; }
    if (c === '!' || c === '?' || c === '…' || c === '.') {
      let j = i; while (j + 1 < n && /[.!?…"'”’)\]]/.test(t[j + 1])) j++;
      const atEnd = j + 1 >= n, nxt = t[j + 1];
      if (atEnd) { if (o.final) ends.push(n); }
      else if (/\s/.test(nxt) || nxt === NL) {
        const dot = c === '.' && j === i;
        if (!dot || isBoundaryDot(t, i)) ends.push(j + 1);
      }
      i = j + 1; continue;
    }
    i++;
  }
  if (o.final && (!ends.length || ends[ends.length - 1] < n)) ends.push(n);
  return ends;
}
/* bagi segmen panjang di tanda koma/titik koma/titik dua (lalu spasi) supaya audio pertama cepat */
function clauseSplit(seg, limit) {
  const out = [];
  while (seg.length > limit) {
    let cut = -1;
    for (let k = Math.min(limit, seg.length - 1); k >= 20; k--) if (/[,;:—]/.test(seg[k]) && seg[k + 1] === ' ') { cut = k + 1; break; }
    if (cut < 0) { const sp = seg.lastIndexOf(' ', limit); cut = sp > 20 ? sp : limit; }
    out.push(seg.slice(0, cut)); seg = seg.slice(cut).replace(/^\s+/, '');
  }
  if (seg) out.push(seg);
  return out;
}
class SentenceStream {
  constructor(o) { this.o = Object.assign({ firstMax: 70, maxLen: 200 }, o); this.pos = 0; this.count = 0; }
  /* raw = teks Markdown KUMULATIF. Mengembalikan kalimat baru yang sudah lengkap. */
  feed(raw, final) {
    const t = cleanForSpeech(raw, { final }), out = [];
    const ends = boundaries(t, { final });
    const take = (seg) => {
      seg = seg.split(NL).join(' ').replace(/\s+/g, ' ').trim();
      if (!LETTER.test(seg)) return;
      for (const p of clauseSplit(seg, this.count === 0 ? this.o.firstMax : this.o.maxLen)) { out.push(p); this.count++; }
    };
    for (const e of ends) { if (e > this.pos) { take(t.slice(this.pos, e)); this.pos = e; } }
    if (!final) {                                       // ekor panjang tanpa batas -> keluarkan di tanda koma agar suara mulai lebih awal
      const tail = t.slice(this.pos), lim = this.count === 0 ? this.o.firstMax : this.o.maxLen;
      if (tail.length > lim && tail.indexOf(NL) < 0) {
        const parts = clauseSplit(tail, lim);
        if (parts.length > 1) { const used = tail.length - parts[parts.length - 1].length; for (const p of parts.slice(0, -1)) { if (LETTER.test(p)) { out.push(p.trim()); this.count++; } } this.pos += used; }
      }
    }
    return out;
  }
  finish(raw) { return this.feed(raw, true); }
}

/* ---------- wake word ---------- */
function levenshtein(a, b) {
  const m = a.length, n = b.length; if (!m) return n; if (!n) return m;
  let prev = Array.from({ length: n + 1 }, (_, j) => j);
  for (let i = 1; i <= m; i++) {
    const cur = [i];
    for (let j = 1; j <= n; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return prev[n];
}
const strip = s => String(s || '').toLowerCase().normalize('NFD').replace(/[̀-ͯ]/g, '');
function phonetic(s) {                                 // kunci fonetik sederhana (ejaan Indonesia/Inggris -> bunyi kira-kira sama)
  s = strip(s).replace(/[^a-z]/g, '');
  s = s.replace(/ph/g, 'f').replace(/th/g, 't').replace(/ck/g, 'k').replace(/sh/g, 's').replace(/kh/g, 'k').replace(/x/g, 'ks')
    .replace(/[qc]/g, 'k').replace(/v/g, 'f').replace(/y/g, 'i').replace(/^h/, '').replace(/(.)\1+/g, '$1');
  return s;
}
const GREET = new Set(['hai', 'hei', 'hey', 'halo', 'hallo', 'hello', 'hi', 'ok', 'oke', 'okay', 'woi', 'eh']);
function tokenize(text) {
  const out = [], rx = /[\p{L}\p{N}']+/gu; let m;
  while ((m = rx.exec(text))) out.push({ w: m[0], n: strip(m[0]).replace(/[^a-z0-9]/g, ''), s: m.index, e: m.index + m[0].length });
  return out;
}
/* Kata panggil bebas (mis. "neva"): toleransi salah dengar mengikuti panjang kata.
   -> {matched, command, score, name}. words: string | string[]. */
function wakeMatch(text, words, opt) {
  opt = opt || {};
  const list = (Array.isArray(words) ? words : [words]).map(w => strip(w).replace(/[^a-z0-9]/g, '')).filter(Boolean);
  if (!list.length) return { matched: false, command: '', score: 0 };
  const als = list.map(w => ({ w, d: w.length <= 4 ? 0 : 1, dg: w.length <= 4 ? 1 : 2 })), tk = tokenize(String(text || ''));
  let best = null;
  for (let i = 0; i < tk.length && i <= 3; i++) {
    const greet = i > 0 && GREET.has(tk[i - 1].n);
    if (opt.requireGreeting && !greet) continue;
    for (let len = 1; len <= 3 && i + len <= tk.length; len++) {
      const cand = phonetic(tk.slice(i, i + len).map(x => x.n).join(''));
      if (!cand) continue;
      for (const a of als) {
        const d = levenshtein(cand, phonetic(a.w)), lim = greet ? a.dg : a.d;
        if (d > lim) continue;
        const sc = d * 10 - (greet ? 1 : 0) - len * 0.1;       // makin kecil makin baik
        if (!best || sc < best.sc) best = { sc, d, greet, end: tk[i + len - 1].e, name: a.w };
      }
    }
  }
  if (!best) return { matched: false, command: '', score: 0 };
  const command = String(text).slice(best.end).replace(/^[\s,.!?:;\-–—]+/, '').trim();
  return { matched: true, command, score: Math.max(0, 1 - best.d / 4), name: best.name, greeted: best.greet };
}

/* ---------- VAD ---------- */
const SENS = {                                         // sensitivitas mikrofon
  low: { absMin: .022, ratio: 3.6, playAbsMin: .06 }, normal: { absMin: .015, ratio: 2.8, playAbsMin: .04 }, high: { absMin: .010, ratio: 2.1, playAbsMin: .03 }
};
class Vad {
  constructor(o) { this.o = Object.assign({ absMin: .015, ratio: 2.8, playBoost: 2.2, playAbsMin: .04, minSpeechMs: 160, playMinSpeechMs: 320, hangoverMs: 900,
    minUtterMs: 280, maxUtterMs: 30000, calibMs: 500, floorMax: .02, hysteresis: .7, fastHangMs: 650 }, o); this.reset(); }
  reset() { this.floor = null; this.calT = 0; this.cal = []; this.calRun = 0; this.last = null; this.speaking = false; this.run = 0; this.start = 0; this.lastVoice = 0; this.fast = false; }
  threshold(playing, boost) { const f = this.floor == null ? this.o.absMin : this.floor; const base = Math.max(this.o.absMin, f * this.o.ratio); return playing ? Math.max(base * this.o.playBoost, this.o.playAbsMin) * (boost || 1) : base; }
  /* level = RMS 0..1, now = ms. Mengembalikan 'start' | 'end' | 'discard' | 'maxlen' | null */
  step(level, now, playing, boost) {
    const dt = this.last == null ? 0 : Math.min(200, Math.max(0, now - this.last)); this.last = now;
    const o = this.o;
    if (this.floor == null) {                          // kalibrasi derau latar
      /* Derau diambil dari sepertiga TERENDAH sampel (bukan rata-rata), dan ucapan yang sudah mulai selama kalibrasi tetap terdeteksi.
         Dulu rata-rata ikut menghitung suara user yang langsung bicara setelah mengetuk mikrofon -> ambang melonjak -> ucapan tidak pernah terdeteksi. */
      this.cal.push(level); this.calT += dt;
      this.calRun = level > o.absMin * 1.2 ? this.calRun + dt : Math.max(0, this.calRun - dt);
      const est = () => { const a = this.cal.slice().sort((x, y) => x - y), k = Math.max(1, Math.ceil(a.length / 3)); let s = 0; for (let i = 0; i < k; i++) s += a[i]; return s / k; };
      if (this.calRun >= o.minSpeechMs) {              // sudah bicara sebelum kalibrasi selesai
        this.floor = Math.min(o.absMin * .6, est()); this.speaking = true; this.start = now - this.calRun; this.lastVoice = now; this.run = 0;
        return 'start';
      }
      if (this.calT >= o.calibMs) this.floor = Math.min(o.floorMax, est());
      return null;
    }
    const thr = this.threshold(playing, boost), loud = level > (this.speaking ? thr * o.hysteresis : thr);
    if (!this.speaking) {
      if (!loud) { const k = level < this.floor ? .3 : (playing ? 0 : .02); this.floor = Math.min(o.floorMax, this.floor + (level - this.floor) * k); this.run = Math.max(0, this.run - dt * 2); }
      else this.run += dt;
      if (this.run >= (playing ? o.playMinSpeechMs : o.minSpeechMs)) { this.speaking = true; this.start = now - this.run; this.lastVoice = now; return 'start'; }
      return null;
    }
    if (loud) this.lastVoice = now;
    let hang = o.hangoverMs + Math.min(500, (now - this.start) * .15);   // ucapan panjang boleh jeda (napas) lebih lama
    const dur = now - this.start;
    if (this.fast) hang = Math.min(hang, o.fastHangMs);                // kalimat terakhir sudah selesai (tanda baca akhir dari STT): tak perlu menunggu penuh
    if (dur >= o.maxUtterMs) { this.speaking = false; this.run = 0; return 'maxlen'; }
    if (now - this.lastVoice >= hang) { this.speaking = false; this.run = 0; return (this.lastVoice - this.start) >= o.minUtterMs ? 'end' : 'discard'; }
    return null;
  }
}

/* ---------- WAV ---------- */
function encodeWav(chunks, srcRate, dstRate) {
  dstRate = dstRate || 16000;
  let n = 0; for (const c of chunks) n += c.length;
  const all = new Float32Array(n); let p = 0; for (const c of chunks) { all.set(c, p); p += c.length; }
  const ratio = srcRate / dstRate, m = Math.max(1, Math.floor(n / ratio)), pcm = new Int16Array(m);
  for (let i = 0; i < m; i++) {                        // rata-rata kotak (anti-alias sederhana)
    const a = Math.floor(i * ratio), b = Math.max(a + 1, Math.min(n, Math.floor((i + 1) * ratio)));
    let s = 0; for (let k = a; k < b; k++) s += all[k];
    const v = Math.max(-1, Math.min(1, s / (b - a || 1))); pcm[i] = v < 0 ? v * 0x8000 : v * 0x7fff;
  }
  const buf = new ArrayBuffer(44 + m * 2), dv = new DataView(buf), w = (o, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
  w(0, 'RIFF'); dv.setUint32(4, 36 + m * 2, true); w(8, 'WAVE'); w(12, 'fmt '); dv.setUint32(16, 16, true); dv.setUint16(20, 1, true); dv.setUint16(22, 1, true);
  dv.setUint32(24, dstRate, true); dv.setUint32(28, dstRate * 2, true); dv.setUint16(32, 2, true); dv.setUint16(34, 16, true); w(36, 'data'); dv.setUint32(40, m * 2, true);
  new Int16Array(buf, 44, m).set(pcm);
  return { buffer: buf, samples: m, seconds: m / dstRate };
}


export { SentenceStream, boundaries, clauseSplit, wakeMatch, levenshtein, phonetic, Vad, encodeWav, SENS, NL };

/** Apakah mik mendengar lagi sendiri setelah satu giliran. Standby hanya selama jendela bangun (sesudah kata panggil). */
export function shouldRelisten({ standby, awake, auto, handsFree, timeout }) {
  if (standby) return awake;
  return awake || (auto && !timeout) || handsFree;
}
