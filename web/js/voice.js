// Mesin suara di sisi browser: mikrofon selalu dipantau (VAD adaptif), rekam → STT, jawaban dibacakan per kalimat selagi model masih
// menulis, menyela (barge-in), kata panggil, tahan-untuk-bicara. Tanpa DOM; tampilan ada di modes.js.
import { SentenceStream, Vad, SENS, encodeWav, wakeMatch, shouldRelisten } from './voice-core.js';

const KEY = 'neva.voice.v1';
export const DEF = { auto: true, bargeIn: true, wake: false, wakeGreeting: false, wakeWindow: 20, ptt: true, sens: 'normal', hangover: 900, maxUtter: 30, preStt: true, fastEnd: true, segMs: 2000, liveSub: true,
  echo: true, noise: true, agc: true, chime: true, muted: false, micId: '', rate: 1, voiceName: '', debug: false };
export function loadCfg() { try { return { ...DEF, ...JSON.parse(localStorage.getItem(KEY) || '{}') }; } catch { return { ...DEF }; } }
export function saveCfg(c) { try { localStorage.setItem(KEY, JSON.stringify(c)); } catch {} }

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const PRE = 400;

export function createVoice(o) {
  // o: { cfg(), mode(), wakeWord(), ask(text,{images,mode}), stopAnswer(), isBusy(), frame(), onState(s), onCaption(text,kind), onNote(msg,err), onMetric(k,v), onTag() }
  const E = { state: 'idle', active: false, level: 0, metrics: {}, status: null };
  let stream = null, ac = null, micOK = true, micNote = '';
  const Ear = { open: false, proc: null, src: null, sink: null, vad: null, sr: 48000, ring: [], ringMs: 0, rec: null, intent: 'off', eb: 1, spkAt: 0, echoWarned: false };
  let dictCb = null, token = 0, turn = null, listenId = 0, awakeUntil = 0, wakeBusy = false, transcribing = false, pttHeld = false, audio = null;
  let skipRun = false, utter = null, warnedVoice = false;
  const cache = new Map();
  const cfg = () => o.cfg();
  const awake = () => Math.max(0, awakeUntil - Date.now());
  E.awakeLeft = awake;

  const setState = (s) => { E.state = s; syncIntent(); o.onState?.(s); };
  const metric = (k, v) => { E.metrics[k] = v; o.onMetric?.(k, v); };

  // ---------- mikrofon ----------
  async function ensureMic() {
    if (stream || !micOK) return;
    const c = cfg();
    const mk = (id) => ({ audio: { echoCancellation: !!c.echo, noiseSuppression: !!c.noise, autoGainControl: !!c.agc, channelCount: 1, ...(id ? { deviceId: { exact: id } } : {}) } });
    try {
      try { stream = await navigator.mediaDevices.getUserMedia(mk(c.micId)); }
      catch (e) { if (c.micId && ['OverconstrainedError', 'NotFoundError'].includes(e.name)) { o.onNote?.('Mikrofon pilihan tidak ditemukan — memakai mikrofon bawaan'); stream = await navigator.mediaDevices.getUserMedia(mk('')); } else throw e; }
      ac = new (window.AudioContext || window.webkitAudioContext)();
      const t = stream.getAudioTracks()[0];
      t.onended = () => { releaseMic(); micNote = 'Mikrofon terputus'; micOK = true; o.onNote?.('Mikrofon terputus, mencoba lagi…'); if (E.active) openSoon(); };
    } catch (e) { micOK = false; micNote = e?.name === 'NotAllowedError' ? 'Izin mikrofon ditolak browser' : 'Mikrofon tidak bisa dibuka'; o.onNote?.(micNote, true); }
  }
  function releaseMic() { earClose(); try { stream?.getTracks().forEach((t) => t.stop()); } catch {} try { ac?.close(); } catch {} stream = ac = null; }
  const openSoon = () => ensureMic().then(() => { if (E.active && earOpen()) o.onTag?.(); });
  E.micInfo = () => ({ ok: micOK, open: !!stream, note: micNote, label: stream?.getAudioTracks()[0]?.label || '' });
  // Panaskan jalur suara sebelum kamu bicara: muat TTS (permintaan kecil, hasilnya dibuang) supaya kalimat pertama jawaban tidak menunggu model suara dimuat.
  // Dipanggil begitu masuk Voice/Live/Standby. (1) Suara browser disiapkan dulu (daftar suara dimuat + ucapan hening) karena juga dipakai
  // sebagai cadangan; (2) mesin server (F5/Piper/OpenAI) diuji dengan permintaan kecil. Gagal = langsung diberi tahu, bukan baru saat jawaban pertama.
  E.warmTts = async () => {
    try { if ('speechSynthesis' in window) { await voices(); const u = new SpeechSynthesisUtterance(' '); u.volume = 0; u.rate = 2; speechSynthesis.speak(u); } } catch {}
    if (ttsKind() === 'browser') return true;
    try {
      const r = await fetch('/api/voice/tts', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ text: 'Siap.' }) });
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || `TTS ${r.status}`);
      await r.blob(); return true;
    } catch (e) { o.onNote?.(`Mesin suara belum siap (${e.message}). Jawaban memakai suara browser.`, true); return false; }
  };
  E.micTrack = () => stream?.getAudioTracks()[0] || null;   // untuk rekaman video (suaramu ikut terekam)
  E.listMics = async () => { try { return (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audioinput' && d.deviceId !== 'communications'); } catch { return []; } };
  E.switchMic = async () => { const was = !!stream; releaseMic(); micOK = true; if (E.active || was) { await ensureMic(); if (E.active) earOpen(); } };

  // ---------- telinga: VAD + pre-roll ----------
  const vadOpts = () => Object.assign({}, SENS[cfg().sens] || SENS.normal, { hangoverMs: +cfg().hangover || 900, maxUtterMs: (+cfg().maxUtter || 30) * 1000 });
  function earOpen() {
    if (Ear.open) return true;
    if (!stream || !ac || !ac.createScriptProcessor) return false;
    Ear.sr = ac.sampleRate; Ear.vad = new Vad(vadOpts()); Ear.ring = []; Ear.ringMs = 0;
    Ear.src = ac.createMediaStreamSource(stream); Ear.proc = ac.createScriptProcessor(2048, 1, 1); Ear.sink = ac.createGain(); Ear.sink.gain.value = 0;
    Ear.src.connect(Ear.proc); Ear.proc.connect(Ear.sink); Ear.sink.connect(ac.destination);
    Ear.proc.onaudioprocess = earProcess; Ear.open = true; syncIntent(); return true;
  }
  function earClose() {
    if (!Ear.open) return; Ear.open = false; Ear.rec = null;
    try { Ear.proc.onaudioprocess = null; Ear.src.disconnect(); Ear.proc.disconnect(); Ear.sink.disconnect(); } catch {}
    Ear.proc = Ear.src = Ear.sink = null; Ear.intent = 'off';
  }
  function earProcess(e) {
    const d = e.inputBuffer.getChannelData(0), n = d.length, ms = (n / Ear.sr) * 1000, now = performance.now();
    let s = 0; for (let i = 0; i < n; i++) s += d[i] * d[i]; E.level = Math.sqrt(s / n);
    if (cfg().muted) { if (Ear.rec && !Ear.rec.ptt) recCancel('muted'); return; }
    const c = new Float32Array(d); Ear.ring.push(c); Ear.ringMs += ms;
    while (Ear.ringMs > 1400 && Ear.ring.length > 1) { Ear.ringMs -= (Ear.ring[0].length / Ear.sr) * 1000; Ear.ring.shift(); }
    const r = Ear.rec; if (r) { r.chunks.push(c); r.ms += ms; r.dur += ms; if (E.level > (r.peak || 0)) r.peak = E.level; }
    // 'Sedang memutar' juga berlaku saat menunggu jawaban (think): derau kecil tidak boleh membatalkan jawaban yang belum sempat diucapkan.
    const playing = E.state === 'speak' || (E.state === 'think' && Ear.intent === 'barge');
    onVad(Ear.vad.step(E.level, now, playing, Ear.eb));
    preSegment(now);
    const q = Ear.rec;
    if (q && !q.started && !q.ptt && now > q.noSpeechAt) { // VAD tak memicu tapi ada suara jelas: serahkan ke Whisper (punya VAD sendiri)
      if (q.kind === 'utter' && q.ms > 1500 && (q.peak || 0) > Math.max(0.03, (Ear.vad.floor || 0) * 3)) recFinish(); else recCancel('nospeech');
    }
  }
  const tail = (chunks, ms) => { let acc = 0; const out = []; for (let i = chunks.length - 1; i >= 0 && acc < ms; i--) { out.unshift(chunks[i]); acc += (chunks[i].length / Ear.sr) * 1000; } return { chunks: out, ms: acc }; };
  function recStart(p) { const t = tail(Ear.ring, p.preMs || 0); Ear.rec = { chunks: t.chunks, ms: t.ms, dur: 0, started: !!p.started, ptt: !!p.ptt, kind: p.kind, done: p.done, noSpeechAt: p.noSpeechMs ? performance.now() + p.noSpeechMs : Infinity, cut: 0, cutVoice: 0, segs: null, chain: null, ovNext: false, pvAt: 0, pvN: 0, pvBusy: false, pvId: 0 }; }
  // ---------- transkripsi bersambung ----------
  // Selagi user masih bicara, ucapan dipotong dan tiap potongan langsung dikirim ke STT; saat ucapan selesai tinggal sisanya
  // (sering kosong) yang perlu dikenali. Dua pemicu potong: (1) jeda napas ±0,4 dtk, (2) interval waktu tetap (segMs, bawaan 2 dtk)
  // supaya bicara panjang tanpa jeda tetap berjalan paralel. Potongan waktu dipotong di frame paling sepi pada 800 ms terakhir
  // agar jarang memenggal kata. Keputusan "selesai bicara" tetap dari diam (hangover), tidak terpengaruh potongan.
  const SEG_PAUSE = 380, SEG_MIN = 1100, SEG_SEEK = 800, SEG_OVER = 350, STT_PAR = 2;
  const endsSentence = (t) => /[.?!…]["')\]]*$/.test(t);
  const frameMs = (c) => (c.length / Ear.sr) * 1000;
  const frameRms = (c) => { let s = 0; for (let i = 0; i < c.length; i++) s += c[i] * c[i]; return Math.sqrt(s / (c.length || 1)); };
  // Tumpang tindih: potongan sesudah potongan-waktu membawa SEG_OVER ms audio dari potongan sebelumnya, supaya kata yang terpenggal
  // di batas utuh di salah satu sisi. Saat teks disusun, kata ganda di sambungan dibuang (pencocokan kata utuh atau awalan kata).
  const wnorm = (w) => w.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
  const wsame = (a, b) => { a = wnorm(a); b = wnorm(b); if (!a || !b) return false; if (a === b) return true; const m = Math.min(a.length, b.length); return m >= 2 && (a.startsWith(b) || b.startsWith(a)); };
  function mergeTexts(segs) {
    let out = [];
    for (const sg of segs) {
      const w = (sg.text || '').split(/\s+/).filter(Boolean); if (!w.length) continue;
      if (sg.ov && out.length) {
        let k = Math.min(4, out.length, w.length);
        for (; k > 0; k--) { let ok = true; for (let i = 0; i < k; i++) if (!wsame(out[out.length - k + i], w[i])) { ok = false; break; } if (ok) break; }
        if (k > 0) out = out.slice(0, out.length - k);      // buang kata di ekor potongan lama yang diulang (dan mungkin terpenggal) di kepala yang baru
      }
      out = out.concat(w);
    }
    return out.join(' ').trim();
  }
  function overFrom(r) {                                         // indeks frame awal potongan berikutnya (termasuk tumpang tindih)
    if (!r.ovNext) return r.cut || 0; let acc = 0, i = r.cut || 0;
    while (i > 0 && acc < SEG_OVER) { i--; acc += frameMs(r.chunks[i]); } return i;
  }
  let sttBusy = 0; const sttWait = [];
  const sttSlot = () => sttBusy < STT_PAR ? (sttBusy++, Promise.resolve()) : new Promise((res) => sttWait.push(res));
  const sttFree = () => { const n = sttWait.shift(); if (n) n(); else sttBusy--; };
  function livePreview(r, now) {                                // subtitle langsung: kenali sementara audio sejak potongan terakhir
    const v = Ear.vad; if (cfg().liveSub === false || r.pvBusy || sttBusy > 0 || !v.speaking) return;
    if (now - (r.pvAt || 0) < 500 || v.lastVoice <= (r.cutVoice || 0)) return;
    const from = overFrom(r), n = r.chunks.length; let ms = 0; for (let i = r.cut || 0; i < n; i++) ms += frameMs(r.chunks[i]);
    if (ms < 450 || n === r.pvN) return;                          // belum cukup audio baru / tak ada yang berubah
    r.pvAt = now; r.pvN = n; r.pvBusy = true; const id = (r.pvId = (r.pvId || 0) + 1), ov = !!r.ovNext && from < (r.cut || 0);
    const w = encodeWav(r.chunks.slice(from, n), Ear.sr, 16000);
    stt(new Blob([w.buffer], { type: 'audio/wav' }), false).then((j) => {
      if (Ear.rec !== r || E.state !== 'listen' || r.pvId !== id) return;
      const all = mergeTexts([...(r.segs || []), { text: (j.text || '').trim(), ov }]); if (all) o.onCaption?.(all, 'user');
    }, () => {}).then(() => { r.pvBusy = false; });
  }
  function queueSeg(r, blob, ov) {
    const seg = { text: '', err: null, ov: !!ov }; (r.segs || (r.segs = [])).push(seg); r.pvId = (r.pvId || 0) + 1;   // pratinjau yang masih jalan jadi basi
    // paralel: tiap potongan langsung berangkat (maks STT_PAR sekaligus); urutan teks dijaga lewat urutan r.segs
    seg.p = sttSlot().then(() => stt(blob, false)).then((j) => { seg.text = (j.text || '').trim(); }, (e) => { seg.err = e; }).then(() => {
      sttFree();
      if (Ear.rec !== r || E.state !== 'listen' || seg.err) return;
      const all = mergeTexts(r.segs);
      if (all) o.onCaption?.(all, 'user');                      // teks muncul selagi masih bicara
      if (cfg().fastEnd !== false && Ear.vad && Ear.vad.lastVoice === r.cutVoice && r.segs[r.segs.length - 1] === seg && endsSentence(seg.text)) Ear.vad.fast = true;
    });
  }
  function preSegment(now) {
    const r = Ear.rec, v = Ear.vad;
    if (!r || !r.started || r.kind !== 'utter' || cfg().preStt === false || !v) return;
    if (v.fast && v.lastVoice > (r.cutVoice || 0)) v.fast = false;   // bicara lagi: batalkan akhir cepat
    if (v.lastVoice <= (r.cutVoice || 0)) return;                    // belum ada suara baru sejak potongan terakhir
    livePreview(r, now);
    const from = r.cut || 0; let ms = 0; for (let i = from; i < r.chunks.length; i++) ms += frameMs(r.chunks[i]);
    if (ms < SEG_MIN) return;
    if (v.speaking && now - v.lastVoice < SEG_PAUSE) {               // masih bicara terus: potong menurut waktu
      const segMs = cfg().segMs ?? 2000;
      if (!(segMs > 0) || ms < Math.max(segMs, SEG_MIN + SEG_SEEK)) return;
      let best = -1, bl = Infinity, acc = 0;                         // frame paling sepi pada SEG_SEEK ms terakhir
      for (let i = r.chunks.length - 1; i > from && acc < SEG_SEEK; i--) { acc += frameMs(r.chunks[i]); const l = frameRms(r.chunks[i]); if (l < bl) { bl = l; best = i; } }
      if (best < 0) return;
      let after = 0; for (let i = best + 1; i < r.chunks.length; i++) after += frameMs(r.chunks[i]);
      const of = overFrom(r), hadOv = r.ovNext && of < from;
      const w = encodeWav(r.chunks.slice(of, best + 1), Ear.sr, 16000);
      r.cut = best + 1; r.ovNext = !(bl < v.threshold(false));   // celah nyata (frame di bawah ambang suara): tak ada kata terpenggal, tanpa tumpang tindih r.cutVoice = Math.min(v.lastVoice, now - after);  // suara setelah titik potong dihitung belum terkirim
      queueSeg(r, new Blob([w.buffer], { type: 'audio/wav' }), hadOv);
      return;
    }
    if (!v.speaking) return;
    if (now - v.lastVoice < SEG_PAUSE) return;
    const of = overFrom(r), hadOv = r.ovNext && of < from;
    const w = encodeWav(r.chunks.slice(of), Ear.sr, 16000);
    r.cut = r.chunks.length; r.cutVoice = v.lastVoice; r.ovNext = false;
    queueSeg(r, new Blob([w.buffer], { type: 'audio/wav' }), hadOv);
  }
  function recFinish() {
    const r = Ear.rec; Ear.rec = null; if (!r || !r.done) return;
    const w = encodeWav(r.chunks, Ear.sr, 16000);
    if (w.seconds < 0.25) { r.done(null, 'short'); return; }
    const res = { blob: new Blob([w.buffer], { type: 'audio/wav' }), seconds: w.seconds };
    if (r.segs?.length) {                                      // sebagian besar ucapan sudah ditranskrip selagi user bicara
      if (Ear.vad.lastVoice > r.cutVoice) {                    // masih ada ucapan setelah potongan terakhir: kirim sisanya saja
        const of = overFrom(r), hadOv = r.ovNext && of < r.cut;
        const t = encodeWav(r.chunks.slice(of), Ear.sr, 16000);
        if (t.seconds >= 0.25) queueSeg(r, new Blob([t.buffer], { type: 'audio/wav' }), hadOv);
      }
      res.pre = Promise.all(r.segs.map((x) => x.p)).then(() => {
        if (r.segs.some((x) => x.err)) throw new Error('segmen gagal');
        return { text: mergeTexts(r.segs) };
      });
    }
    r.done(res);
  }
  function recCancel(why) { const r = Ear.rec; Ear.rec = null; if (r?.done) r.done(null, why); }
  function onVad(ev) {
    if (!ev) return; const r = Ear.rec;
    if (ev === 'start') {
      if (r) { if (!r.started) { r.started = true; const t = tail(r.chunks, PRE + Ear.vad.o.minSpeechMs + 120); r.chunks = t.chunks; r.ms = t.ms; } return; }
      if (Ear.intent === 'barge' && turn) { if (echoSuspect()) return; barge(); recStart({ preMs: PRE + Ear.vad.o.playMinSpeechMs + 120, started: true, kind: 'utter', done: onUtterance }); return; }
      if (Ear.intent === 'wake') recStart({ preMs: PRE + Ear.vad.o.minSpeechMs + 120, started: true, kind: 'wake', done: onWakeSeg });
      return;
    }
    if (!r || r.ptt) return;
    if (ev === 'end' || ev === 'maxlen') { if (r.started) recFinish(); return; }
    if (ev === 'discard') { if (r.kind === 'utter' && r.noSpeechAt < Infinity) r.started = false; else recCancel('discard'); }
  }
  // Gema: suara NeVa dari speaker bocor ke mikrofon (peredam gema browser tidak melihat suara sistem Windows), lalu terbaca sebagai
  // ucapanmu dan memutus jawaban sesaat setelah mulai bicara. Sela yang terpicu <1,6 dtk sejak kalimat mulai dibacakan dianggap gema:
  // jawaban tidak dipotong dan ambang sela dinaikkan. Menyela sungguhan tetap bisa (lebih keras / lewat headset / tombol).
  function echoSuspect() {
    if (E.state !== 'speak' || performance.now() - Ear.spkAt > 1600) return false;
    Ear.eb = Math.min(4, Ear.eb * 1.6); metric('echo', (E.metrics.echo || 0) + 1);
    if (!Ear.echoWarned) { Ear.echoWarned = true; o.onNote?.('Suara NeVa terdengar masuk ke mikrofon (gema), jadi tidak kupotong. Pakai headset bila ingin menyela.', true); }
    return true;
  }
  function syncIntent() {
    let i = 'off';
    if (E.active && Ear.open && !cfg().muted) {
      if (E.state === 'listen') i = 'utter';
      else if ((E.state === 'speak' || E.state === 'think') && turn && cfg().bargeIn) i = 'barge';
      else if (E.state === 'idle' && cfg().wake && !awake() && !wakeBusy && !transcribing) i = 'wake';
    }
    if (i !== Ear.intent) { const old = Ear.intent; Ear.intent = i; if (old === 'wake' && Ear.rec?.kind === 'wake' && i !== 'wake') recCancel('intent'); }
    o.onTag?.();
  }
  E.intent = () => Ear.intent;
  E.applyCfg = () => { if (Ear.vad) Object.assign(Ear.vad.o, vadOpts()); if (E.active && (cfg().wake || cfg().bargeIn) && !Ear.open && !cfg().muted) openSoon(); if (cfg().muted && Ear.rec && !Ear.rec.ptt) recCancel('muted'); syncIntent(); };
  const chime = () => { if (!cfg().chime || !ac) return; try { const x = ac.createOscillator(), g = ac.createGain(); x.frequency.value = 880; g.gain.setValueAtTime(0.0001, ac.currentTime); g.gain.exponentialRampToValueAtTime(0.06, ac.currentTime + 0.02); g.gain.exponentialRampToValueAtTime(0.0001, ac.currentTime + 0.22); x.connect(g); g.connect(ac.destination); x.start(); x.stop(ac.currentTime + 0.25); } catch {} };

  // ---------- STT ----------
  async function stt(blob, wake) {
    const r = await fetch(`/api/voice/stt${wake ? '?wake=1' : ''}`, { method: 'POST', headers: { 'Content-Type': 'audio/wav' }, body: blob });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) { const e = new Error(j.error || `STT ${r.status}`); e.code = j.code; throw e; }
    return j;
  }
  async function onUtterance(res, why) {
    const id = listenId;
    if (E.state !== 'listen') return;
    const cb = dictCb; dictCb = null;
    if (!res) {
      if (why === 'nospeech') { setState('idle'); afterIdle(true); if (!handsFree()) o.onNote?.('Tidak ada suara terdengar.'); }
      else if (why === 'short' || why === 'manual') { setState('idle'); afterIdle(true); o.onNote?.('Rekaman terlalu singkat. Coba lagi.'); }
      else setState('idle');
      return;
    }
    setState('think'); o.onCaption?.('Mengenali suara…', 'sys'); transcribing = true; syncIntent();
    let r = null, err = null; const t0 = performance.now();
    try {
      if (res.pre) { try { r = await res.pre; } catch {} if (r) r.ms = Math.round(performance.now() - t0); if (!r?.text) r = null; }   // hasil bersambung; gagal/kosong: kenali ulang utuh
      if (!r) r = await stt(res.blob, false);
    } catch (e) { err = e; }
    transcribing = false;
    if (id !== listenId || E.state !== 'think') { syncIntent(); return; }
    const txt = (r?.text || '').trim();
    if (txt) { metric('stt', r.ms || 0); if (cb) { setState('idle'); o.onCaption?.('', 'user'); cb(txt); return; } submit(txt); return; }
    o.onCaption?.('', 'user'); setState('idle');
    if (err) o.onNote?.(err.code === 'NO_STT' ? 'Pengenalan suara belum disiapkan. Buka Pengaturan → Suara.' : `Pengenalan suara gagal: ${err.message}`, true);
    else { if (!handsFree()) o.onNote?.('Suara terekam tapi tidak ada ucapan yang dikenali. Coba lebih dekat ke mikrofon.'); afterIdle(true); }
  }
  async function onWakeSeg(res) {
    if (!res || E.state !== 'idle' || !cfg().wake || wakeBusy) return;
    wakeBusy = true; syncIntent();
    let r = null; try { r = await stt(res.blob, true); } catch {}
    wakeBusy = false; if (E.state !== 'idle' || !E.active) { syncIntent(); return; }
    const m = wakeMatch(r?.text || '', o.wakeWord(), { requireGreeting: !!cfg().wakeGreeting });
    if (!m.matched) { syncIntent(); return; }
    awakeUntil = Date.now() + cfg().wakeWindow * 1000; chime(); o.onWake?.();
    if (m.command && m.command.replace(/[^\p{L}\p{N}]/gu, '').length >= 2) { listenId++; setState('think'); submit(m.command); }
    else listen({ noSpeechMs: Math.min(9000, cfg().wakeWindow * 1000) });
  }

  // ---------- giliran bicara ----------
  async function listen(p = {}) {
    stopSpeak(); listenId++; if (cfg().muted && !p.ptt) { cfg().muted = false; o.save?.(); }
    await ensureMic(); try { if (ac?.state === 'suspended') await ac.resume(); } catch {}
    if (!earOpen()) { o.onNote?.(micNote || 'Mikrofon tidak tersedia.', true); setState('idle'); return false; }
    Ear.vad.reset(); setState('listen'); o.onCaption?.('', 'user');
    recStart({ preMs: 250, started: !!p.ptt, ptt: !!p.ptt, kind: 'utter', done: onUtterance, noSpeechMs: p.ptt ? 0 : (p.noSpeechMs || 9000) });
    return true;
  }
  E.listen = listen;
  E.dictate = (cb) => { dictCb = cb; };
  E.finishListening = () => { const r = Ear.rec; if (!r) return; if (r.started || r.ms > 700) recFinish(); else recCancel('manual'); };

  async function submit(text) {
    setState('think'); o.onCaption?.(text, 'user');
    turn = newTurn(); syncIntent();
    const images = o.mode() === 'live' ? [await o.frame?.(text)].filter(Boolean) : [];   // Live: gambar hanya bila tampilan berubah atau diminta melihat
    const ok = await o.ask(text, { images, mode: o.mode() });
    if (ok === 'instant') { turn = null; setState('idle'); if (o.mode() === 'standby') afterIdle(true); return; } // sudah dikerjakan tanpa model
    if (!ok) { turn = null; setState('idle'); o.onNote?.('NeVa masih menjawab. Tunggu sebentar atau hentikan dulu.'); }
  }
  const newTurn = () => ({ ss: new Map(), q: [], playing: false, done: false, dead: false, t0: performance.now(), tTok: 0, tAud: 0, said: 0, my: ++token });
  E.say = (text) => { const t = newTurn(); t.done = true; turn = t; const s = new SentenceStream(); for (const x of s.finish(text)) { t.q.push(x); t.said++; } pump(t); };

  // peristiwa dari chat (aliran jawaban)
  E.onChat = (ev) => {
    if (ev.type === 'done' && skipRun) { skipRun = false; return; }          // akhir jawaban yang tadi dihentikan
    if (!E.active || o.mode() === 'chat') return;                            // mode Chat tetap tanpa suara
    // Di Voice/Live/Standby SEMUA jawaban dibacakan, juga yang tidak dimulai lewat mikrofon (kirim ulang, lanjutan, masuk mode saat menjawab).
    if ((!turn || turn.dead) && !skipRun && ev.type === 'text' && (E.state === 'idle' || E.state === 'think')) {
      turn = newTurn(); setState('think');
    }
    const t = turn; if (!t || t.dead) return;
    if (ev.type === 'text') {
      if (!t.tTok && ev.full.trim()) { t.tTok = performance.now(); metric('llm', t.tTok - t.t0); }
      let ss = t.ss.get(ev.id); if (!ss) { ss = new SentenceStream(); t.ss.set(ev.id, ss); }
      for (const s of ss.feed(ev.full, false)) { t.q.push(s); t.said++; }
      t.q.slice(0, 2).forEach(warm); pump(t);
    } else if (ev.type === 'assistant_end') {
      const ss = t.ss.get(ev.id); if (ss) { for (const s of ss.finish(ev.full || '')) { t.q.push(s); t.said++; } t.ss.delete(ev.id); pump(t); }
    } else if (ev.type === 'approval') {
      t.q.push(`Aku butuh izinmu untuk ${ev.label.toLowerCase()}. Katakan izinkan atau tolak.`); t.wait = true; t.said++; pump(t);
    } else if (ev.type === 'tool' && !t.said && E.state === 'think') o.onCaption?.(ev.label || 'Bekerja…', 'sys');
    else if (ev.type === 'done') {
      for (const [id, ss] of t.ss) for (const s of ss.finish(ev.fulls?.[id] || '')) { t.q.push(s); t.said++; }
      t.ss.clear(); t.done = true;
      if (ev.error && !t.said) { t.q.push('Maaf, terjadi kesalahan.'); }
      pump(t); if (!t.playing && !t.q.length) finishTurn(t);
    }
  };
  async function pump(t) {
    if (t.playing) return; t.playing = true;
    try {
      while (t.q.length && t.my === token && !t.dead) {
        const s = t.q.shift(); t.q.slice(0, 2).forEach(warm);
        if (E.state !== 'speak') setState('speak');
        Ear.spkAt = performance.now();
        o.onCaption?.(s, 'ai'); if (!t.tAud) { t.tAud = performance.now(); metric('first', t.tAud - t.t0); }
        await speakOne(s, () => t.my === token && !t.dead);
      }
    } finally { t.playing = false; }
    if (t.done && !t.q.length && !t.dead && t.my === token) finishTurn(t);
    else if (t.wait && !t.q.length && !t.dead && t.my === token) { t.wait = false; listen({ noSpeechMs: 12000 }); } // menunggu jawaban izin
  }
  function finishTurn(t) { if (turn !== t) return; turn = null; setState('idle'); afterIdle(false); }
  // Obrolan lepas tangan (Voice/Live/Standby): selama "Percakapan terus" aktif, mikrofon kembali mendengar walau kamu sempat diam.
  const handsFree = () => cfg().auto && !cfg().muted && ['voice', 'live', 'standby'].includes(o.mode());
  function afterIdle(timeout) {
    if (!E.active) return;
    const standby = o.mode() === 'standby';
    if ((standby ? !timeout : awake() > 0 && !timeout)) awakeUntil = Date.now() + cfg().wakeWindow * 1000;
    const aw = awake() > 0;
    if (shouldRelisten({ standby, awake: aw, auto: cfg().auto, handsFree: handsFree(), timeout })) setTimeout(() => { if (E.active && E.state === 'idle' && !cfg().muted && !o.isBusy()) listen({ noSpeechMs: Math.min(9000, Math.max(3000, awake() || 9000)) }); }, 350);
    else o.onTag?.();
  }

  // ---------- TTS ----------
  const ttsKind = () => E.status?.tts?.kind || 'browser';
  function warm(s) { if (ttsKind() === 'browser' || cache.has(s)) return; cache.set(s, fetch('/api/voice/tts', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ text: s }) }).then(async (r) => { if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || `TTS ${r.status}`); return URL.createObjectURL(await r.blob()); })); if (cache.size > 40) cache.delete(cache.keys().next().value); }
  async function speakOne(s, alive) {
    if (ttsKind() !== 'browser') {
      try {
        warm(s); const url = await cache.get(s); cache.delete(s); if (!alive()) { URL.revokeObjectURL(url); return; }
        await new Promise((res, rej) => {
          const a = new Audio(url); audio = a; a.playbackRate = cfg().rate || 1;
          const end = (err) => { URL.revokeObjectURL(url); if (audio === a) audio = null; a.onended = a.onerror = a.onpause = null; if (err && alive()) rej(err); else res(); };
          a.onended = a.onpause = () => end(); a.onerror = () => end(new Error('audio tidak bisa diputar'));
          a.play().catch((e) => end(e));
        });
        return;
      } catch (e) { cache.delete(s); o.onNote?.(`Suara server gagal (${e.message}); memakai suara Windows/browser.`, true); }
    }
    await speakBrowser(s, alive);
  }
  // Daftar suara dimuat belakangan oleh Chromium/WebView2: tunggu sebentar bila masih kosong.
  async function voices() {
    let v = speechSynthesis.getVoices();
    for (let i = 0; !v.length && i < 20; i++) { await sleep(100); v = speechSynthesis.getVoices(); }
    return v;
  }
  async function speakBrowser(s, alive) {
    if (!('speechSynthesis' in window)) { o.onNote?.('Jendela ini tidak mendukung suara. Pilih mesin suara F5-TTS atau Piper di Pengaturan → Suara.', true); return; }
    const v = await voices(); if (!alive()) return;
    const id = v.filter((x) => /^(id|in)([-_]|$)/i.test(x.lang));
    const pick = (cfg().voiceName && v.find((x) => x.name === cfg().voiceName)) || id.find((x) => /google|online|natural/i.test(x.name)) || id[0] || v.find((x) => x.default) || v[0];
    if (!id.length && !warnedVoice) { warnedVoice = true; o.onNote?.(v.length ? 'Suara Indonesia belum terpasang di Windows; memakai suara bawaan.' : 'Tidak ada suara di Windows. Tambahkan lewat Pengaturan Windows → Ucapan.', true); }
    await new Promise((res) => {
      const u = new SpeechSynthesisUtterance(s); utter = u;                 // simpan rujukan: Chromium bisa membuang utterance sebelum selesai
      if (pick) { u.voice = pick; u.lang = pick.lang; } else u.lang = 'id-ID';
      u.rate = cfg().rate || 1;
      let started = false, t1 = 0, t2 = 0;
      const end = () => { clearTimeout(t1); clearTimeout(t2); if (utter === u) utter = null; res(); };
      u.onstart = () => { started = true; };
      u.onend = end;
      u.onerror = (e) => { if (alive() && !['canceled', 'interrupted'].includes(e?.error)) o.onNote?.(`Suara gagal diputar (${e?.error || 'tidak diketahui'}).`, true); end(); };
      t1 = setTimeout(() => { if (!started && alive()) { o.onNote?.('Suara tidak keluar. Periksa suara Windows atau pilih F5-TTS/Piper di Pengaturan → Suara.', true); speechSynthesis.cancel(); end(); } }, 5000);
      t2 = setTimeout(end, 8000 + (s.length * 150) / Math.min(1, u.rate));   // jaga-jaga bila onend tidak pernah datang
      speechSynthesis.resume(); speechSynthesis.speak(u);
    });
  }
  function stopSpeak() { token++; if (o.isBusy()) skipRun = true; if (turn) { turn.dead = true; turn.q.length = 0; } try { speechSynthesis.cancel(); } catch {} try { audio?.pause(); audio = null; } catch {} }
  function barge() { metric('barge', (E.metrics.barge || 0) + 1); listenId++; stopSpeak(); turn = null; if (o.isBusy()) o.stopAnswer(); setState('listen'); o.onCaption?.('', 'user'); }
  E.stopSpeak = stopSpeak;
  E.cancel = () => { dictCb = null; listenId++; if (Ear.rec) { Ear.rec.done = null; Ear.rec = null; } stopSpeak(); turn = null; if (o.isBusy()) o.stopAnswer(); setState('idle'); };
  E.interrupt = () => { if (E.state === 'speak' || E.state === 'think') { E.cancel(); } };

  // ---------- siklus hidup ----------
  E.start = async () => { if (E.active) return; E.active = true; try { E.status = await (await fetch('/api/voice/status')).json(); } catch {} setState('idle'); if (cfg().wake || cfg().bargeIn || cfg().auto) { await ensureMic(); earOpen(); } syncIntent(); };
  E.stop = () => { E.active = false; E.cancel(); awakeUntil = 0; pttHeld = false; releaseMic(); o.onTag?.(); };
  E.refreshStatus = async () => { try { E.status = await (await fetch('/api/voice/status')).json(); } catch {} return E.status; };
  E.pttDown = async () => { if (pttHeld || !E.active) return; pttHeld = true; if (turn) barge(); await listen({ ptt: true }); if (!pttHeld) E.finishListening(); };
  E.pttUp = () => { if (!pttHeld) return; pttHeld = false; E.finishListening(); };
  E.tick = () => { if (E.active && cfg().wake && Ear.open) { syncIntent(); o.onTag?.(); } };
  return E;
}
