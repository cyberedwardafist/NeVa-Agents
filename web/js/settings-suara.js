// Pengaturan → Suara. Tiga panel mengikuti alur suara: Mikrofon → Pendengaran (STT) → Suara NeVa (TTS).
// Tiap panel: pilih mesin (kartu) → atur hanya mesin yang dipilih → uji langsung di kolom kanan.
import { h, icon, toast, confirmBox } from './util.js';
import { get, post, put, del } from './api.js';
import { S } from './store.js';
import { loadCfg, saveCfg } from './voice.js';
import { encodeWav } from './voice-core.js';

const V = () => S.state.settings.voice;
const dtk = (ms) => `${(ms / 1000).toFixed(ms < 10000 ? 1 : 0)} dtk`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const STT_NAME = { auto: 'Otomatis', 'distil-whisper': 'distil-whisper', 'whisper.cpp': 'whisper.cpp', openai: 'Server OpenAI' };
const TTS_NAME = { browser: 'Suara browser', f5tts: 'F5-TTS', piper: 'Piper', openai: 'Server OpenAI' };
const PROMPTS = [
  'Selamat pagi, namaku NeVa. Hari ini aku siap membantu kamu mengerjakan banyak hal dengan tenang.',
  'Kalau ada yang ingin kamu tanyakan, bicara saja pelan-pelan, nanti aku dengarkan sampai selesai.',
  'Cuaca sore ini cukup cerah, jadi sebaiknya kita selesaikan pekerjaan lebih awal lalu minum teh bersama.',
];
const STEP_ICON = { wait: '', run: '', ok: '✓', skip: '–', err: '!' };
let lastPane = null;

// ---------------------------------------------------------------- bahan kecil
const card = (title, sub, ...kids) => h('section', { class: 'sv-card' }, title ? h('h3', {}, title) : null, sub ? h('p', { class: 'sv-sub' }, sub) : null, ...kids);
const field = (label, control, hint) => h('div', { class: 'sv-f' }, h('label', {}, label), control, hint ? h('span', { class: 'sv-hint' }, hint) : null);
const text = (val, ph, onsave, extra = {}) => { const i = h('input', { class: 'inp mono', value: val || '', placeholder: ph || '', ...extra }); i.addEventListener('change', () => onsave(i.value)); return i; };
const select = (opts, cur, fn) => { const s = h('select', { class: 'inp' }, opts.map(([k, l]) => h('option', { value: k, selected: k === cur }, l))); s.onchange = () => fn(s.value); return s; };
const seg = (opts, cur, fn) => h('div', { class: 'seg', role: 'group' }, opts.map(([k, l]) => h('button', { type: 'button', class: String(k) === String(cur) ? 'on' : '', 'aria-pressed': String(String(k) === String(cur)), onclick: () => fn(k) }, l)));
const choices = (opts, cur, fn) => h('div', { class: 'sv-choices', role: 'radiogroup' }, opts.map((o) => h('button', { type: 'button', role: 'radio', 'aria-checked': String(o.k === cur), class: `sv-choice ${o.k === cur ? 'on' : ''}`, onclick: () => { if (o.k !== cur) fn(o.k); } },
  h('span', { class: 'sv-choice-ic' }, icon(o.icon)), h('span', { class: 'sv-choice-tx' }, h('b', {}, o.title), h('small', {}, o.desc)), h('i', { class: 'sv-radio' }))));
const wave = () => h('div', { class: 'sv-wave', 'aria-hidden': 'true' }, Array.from({ length: 28 }, (_, i) => h('i', { style: { animationDelay: `${(i * 70) % 900}ms` } })));
const statusRow = (ok, label) => h('div', { class: `sv-status ${ok ? 'ok' : ''}` }, h('i', { class: `sv-led ${ok ? 'on' : ''}` }), label);

// Deretan batang tingkat suara (riwayat level mikrofon, bergulir ke kiri).
function bars(n = 40) {
  const els = Array.from({ length: n }, () => h('i')); const hist = new Array(n).fill(0);
  const paint = () => els.forEach((e, i) => { e.style.height = `${Math.max(4, Math.round(hist[i] * 100))}%`; });
  const api = { el: h('div', { class: 'sv-bars', 'aria-hidden': 'true' }, els), push(l) { hist.push(l); hist.shift(); paint(); }, reset() { hist.fill(0); paint(); } };
  api.reset(); return api;
}

// Merekam dari mikrofon + level suara langsung. Hasil akhir lewat promise `done` (juga bila berhenti otomatis).
async function startRec({ max = 20000, deviceId = '', onLevel, onTick } = {}) {
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: deviceId ? { deviceId: { exact: deviceId } } : true }); }
  catch (e) { if (!deviceId) throw e; stream = await navigator.mediaDevices.getUserMedia({ audio: true }); } // perangkat tersimpan sudah tak ada
  const mr = new MediaRecorder(stream); const chunks = [];
  const ac = new (window.AudioContext || window.webkitAudioContext)(); const an = ac.createAnalyser(); an.fftSize = 512;
  ac.createMediaStreamSource(stream).connect(an);
  const buf = new Uint8Array(an.fftSize); const t0 = performance.now(); let raf = 0; let auto = 0;
  const loop = () => {
    an.getByteTimeDomainData(buf); let s = 0; for (const x of buf) { const d = (x - 128) / 128; s += d * d; }
    onLevel?.(Math.min(1, Math.sqrt(s / buf.length) * 4)); onTick?.(performance.now() - t0); raf = requestAnimationFrame(loop);
  };
  const done = new Promise((res) => {
    mr.onstop = () => { cancelAnimationFrame(raf); clearTimeout(auto); stream.getTracks().forEach((t) => t.stop()); ac.close().catch(() => {}); res({ blob: new Blob(chunks, { type: mr.mimeType }), mime: mr.mimeType, ms: performance.now() - t0 }); };
  });
  mr.ondataavailable = (e) => { if (e.data.size) chunks.push(e.data); };
  auto = setTimeout(() => { if (mr.state !== 'inactive') mr.stop(); }, max);
  mr.start(); loop();
  return { stop: () => { if (mr.state !== 'inactive') mr.stop(); return done; }, done };
}

// whisper-server hanya membaca WAV, jadi rekaman peramban (webm/ogg) diubah dulu seperti di mode Voice.
async function toWav(blob) {
  const ac = new (window.AudioContext || window.webkitAudioContext)();
  try {
    const a = await ac.decodeAudioData(await blob.arrayBuffer());
    return new Blob([encodeWav([a.getChannelData(0)], a.sampleRate, 16000).buffer], { type: 'audio/wav' });
  } catch { return blob; } finally { ac.close().catch(() => {}); }
}

// Daftar langkah yang diperbarui di tempat (animasi tidak mengulang tiap polling).
function stepList() {
  const el = h('ol', { class: 'sv-steps' }); const rows = new Map();
  const set = (steps = []) => {
    for (const s of steps) {
      let r = rows.get(s.key);
      if (!r) {
        r = { li: h('li'), dot: h('i', { class: 'sv-dot' }), lab: h('b'), det: h('span', { class: 'sv-det' }), bar: h('div', { class: 'bar' }, h('i')) };
        r.li.append(r.dot, h('div', { class: 'sv-sb' }, r.lab, r.det, r.bar)); rows.set(s.key, r); el.append(r.li);
      }
      r.li.className = `st-${s.state}`; r.dot.textContent = STEP_ICON[s.state] || ''; r.lab.textContent = s.label;
      r.det.textContent = s.detail || ''; r.bar.hidden = s.state !== 'run';
      r.bar.classList.toggle('indet', s.pct == null); r.bar.firstChild.style.width = s.pct == null ? '' : `${s.pct}%`;
    }
  };
  return { el, set };
}

// Satu pemutar saja yang bersuara pada satu waktu (cuplikan di pustaka suara).
const clip = (() => {
  let a = null; let b = null;
  const reset = () => { if (b) { b.classList.remove('playing'); b.firstChild.replaceWith(icon('play')); } a?.pause(); a = null; b = null; };
  return (btn, src) => {
    if (b === btn) return reset();
    reset(); a = new Audio(src); b = btn; btn.classList.add('playing'); btn.firstChild.replaceWith(icon('pause'));
    a.onended = a.onerror = reset; a.play().catch(reset);
  };
})();

// ---------------------------------------------------------------- halaman
export async function mountSuara(box, { save }) {
  const cfg = loadCfg();
  const alive = () => box.isConnected;
  let vs = null; let st = null; // /api/voice/status · /api/voice/f5
  const draws = []; const installDraws = [];
  const onDraw = (f) => { draws.push(f); return f; };
  const redraw = () => draws.forEach((f) => { try { f(); } catch (e) { console.error(e); } });
  const load = async () => { [vs, st] = await Promise.all([get('/api/voice/status'), get('/api/voice/f5')]); };
  const reload = async () => { await load(); if (alive()) redraw(); };
  const patch = async (p, msg) => { await save(p, msg); await reload(); };                    // pilihan: gambar ulang panel
  const lives = new Set();
  const liveStatus = (f) => { const box = h('div'); const draw = () => box.replaceChildren(statusRow(...f())); draw.box = box; lives.add(draw); draw(); return box; };
  const patchLite = async (p, msg) => { await save(p, msg); await load(); drawFlow(); lives.forEach((d) => (d.box.isConnected ? d() : lives.delete(d))); };       // kolom teks: jangan rebut fokus
  const sv = (k) => (v) => patchLite({ voice: k(v) });
  await load();

  const root = h('div', { class: 'sv' });
  const flow = h('div', { class: 'sv-flow', role: 'tablist', 'aria-label': 'Bagian pengaturan suara' });
  const panes = { mic: h('section', { class: 'sv-pane', role: 'tabpanel' }), dengar: h('section', { class: 'sv-pane', role: 'tabpanel' }), bicara: h('section', { class: 'sv-pane', role: 'tabpanel' }) };
  root.append(flow, panes.mic, panes.dengar, panes.bicara);
  box.replaceChildren(root);

  // ---------- alur (juga berfungsi sebagai tab)
  const activeVoice = () => st.voices.find((v) => v.id === st.activeVoice);
  const ttsWhy = () => {
    if (vs.tts.kind !== 'f5tts') return 'Belum siap';
    if (!st.installed) return 'Mesin belum dipasang';
    if (!activeVoice()) return st.voices.length ? 'Pilih suara' : 'Belum ada suara';
    return activeVoice().refText ? 'Belum siap' : 'Isi teks rekaman';
  };
  const NODES = [
    ['mic', 'mic', 'Mikrofon & perilaku', () => `${cfg.wake ? `Kata panggil “Hai ${V().wakeWord || 'neva'}”` : 'Tanpa kata panggil'} · ${cfg.auto ? 'percakapan terus' : 'sekali bicara'}`, null],
    ['dengar', 'ear', 'Pendengaran', () => (vs.stt.ready ? STT_NAME[vs.stt.kind] || vs.stt.kind : 'Belum siap'), () => vs.stt.ready],
    ['bicara', 'speaker', 'Suara NeVa', () => (vs.tts.ready ? `${TTS_NAME[vs.tts.kind] || vs.tts.kind}${vs.tts.kind === 'f5tts' && activeVoice() ? ` · ${activeVoice().name}` : ''}` : ttsWhy()), () => vs.tts.ready],
  ];
  let pane = lastPane || (vs.stt.ready ? 'bicara' : 'dengar');
  function drawFlow() {
    flow.replaceChildren(...NODES.flatMap(([k, ic, title, sum, ready], i) => [
      i ? h('span', { class: 'sv-arrow', 'aria-hidden': 'true' }, icon('chev')) : null,
      h('button', { type: 'button', role: 'tab', 'aria-selected': String(pane === k), class: `sv-node ${pane === k ? 'on' : ''}`, onclick: () => showPane(k) },
        h('span', { class: 'sv-node-ic' }, icon(ic)),
        h('span', { class: 'sv-node-tx' }, h('b', {}, title), h('small', {}, ready ? h('i', { class: `sv-led ${ready() ? 'on' : ''}` }) : null, sum()))),
    ]));
  }
  function showPane(k) { pane = lastPane = k; for (const [key, el] of Object.entries(panes)) el.hidden = key !== k; drawFlow(); }
  onDraw(drawFlow);

  // ---------- pemasang mesin lokal (dipakai di panel Pendengaran dan Suara NeVa)
  let watching = false;
  async function watchInstall() {
    if (watching) return; watching = true;
    try {
      for (;;) {
        await sleep(800); if (!alive()) return;
        st = await get('/api/voice/f5'); installDraws.forEach((f) => f());
        if (st.install.state !== 'running') break;
      }
      if (st.install.state === 'ready') toast('Mesin suara siap', 'ok');
      await reload();
    } catch { /* koneksi putus: abaikan */ } finally { watching = false; }
  }
  async function startInstall() {
    try { await post('/api/voice/f5/install'); } catch (e) { toast(e.message, 'err'); return; }
    st = await get('/api/voice/f5'); installDraws.forEach((f) => f()); watchInstall();
  }
  function installCard() {
    const head = h('div'); const steps = stepList(); const log = h('pre', { class: 'sv-log mono' });
    const el = h('div', { class: 'sv-install' }, head, steps.el, log);
    const draw = () => {
      const i = st.install; const run = i.state === 'running';
      el.classList.toggle('need', !st.installed && !run);
      steps.el.hidden = !(run || i.state === 'error' || (i.state === 'ready' && i.elapsed)); steps.set(i.steps);
      log.hidden = !((run || i.state === 'error') && i.log?.length); log.textContent = (i.log || []).slice(-10).join('\n'); log.scrollTop = log.scrollHeight;
      head.replaceChildren(
        h('div', { class: 'sv-inst-row' }, h('i', { class: `sv-led ${st.installed ? 'on' : ''}` }),
          h('div', { class: 'sv-inst-tx' }, h('b', {}, st.installed ? 'Mesin lokal terpasang' : 'Mesin lokal belum dipasang'),
            h('span', {}, st.installed ? `F5-TTS dan faster-whisper berjalan di folder suara NeVa. Model pendengaran: ${st.sttModel}.` : 'Memasang Python venv, PyTorch, F5-TTS, faster-whisper, lalu mengunduh model (beberapa GB). Sekali saja, semuanya di dalam folder NeVa.')),
          run ? h('button', { type: 'button', class: 'btn', onclick: () => del('/api/voice/f5/install').catch(() => {}) }, 'Batal')
            : h('button', { type: 'button', class: `btn ${st.installed ? 'sm' : 'pri'}`, onclick: startInstall }, icon('download'), st.installed ? 'Periksa model' : 'Pasang mesin suara')),
        run ? h('div', { class: 'sv-note' }, `Berjalan ${dtk(i.elapsed)} — jangan tutup NeVa.`) : null,
        i.state === 'error' && !i.steps?.some((s) => s.state === 'err') ? h('div', { class: 'callout err' }, i.error) : null);
    };
    draws.push(draw); installDraws.push(draw); return el;
  }
  const deviceField = () => field('Perangkat hitung', select([['auto', 'Otomatis (GPU bila ada)'], ['cuda', 'GPU NVIDIA'], ['cpu', 'CPU']], V().tts.f5?.device || 'auto',
    (v) => patchLite({ voice: { tts: { f5: { device: v } }, stt: { distil: { device: v } } } })), 'Berlaku untuk F5-TTS dan distil-whisper.');

  // =================================================================== MIKROFON & PERILAKU
  {
    const main = h('div', { class: 'sv-col' }); const side = h('div', { class: 'sv-col sv-side' }); panes.mic.append(main, side);
    const mics = h('select', { class: 'inp', 'aria-label': 'Mikrofon' }); const ask = h('button', { type: 'button', class: 'btn sm', onclick: () => loadMics(true) }, icon('mic'), 'Izinkan akses untuk menampilkan nama');
    async function loadMics(allow = false) {
      if (allow) { try { (await navigator.mediaDevices.getUserMedia({ audio: true })).getTracks().forEach((t) => t.stop()); } catch { toast('Akses mikrofon ditolak.', 'err'); } }
      let d = []; try { d = (await navigator.mediaDevices.enumerateDevices()).filter((x) => x.kind === 'audioinput' && x.deviceId !== 'communications'); } catch { /* tanpa izin */ }
      ask.hidden = !d.length || d.some((x) => x.label);
      mics.replaceChildren(h('option', { value: '' }, 'Bawaan sistem'), ...d.map((x, i) => h('option', { value: x.deviceId, selected: x.deviceId === cfg.micId }, x.label || `Mikrofon ${i + 1}`)));
    }
    mics.onchange = () => { cfg.micId = mics.value; saveCfg(cfg); };
    loadMics();
    const sw = (key, label, hint) => { const i = h('input', { type: 'checkbox', checked: !!cfg[key] }); i.onchange = () => { cfg[key] = i.checked; saveCfg(cfg); drawFlow(); }; return h('label', { class: 'sv-sw' }, h('span', {}, h('b', {}, label), hint ? h('small', {}, hint) : null), h('span', { class: 'switch' }, i, h('i'))); };
    const wake = h('input', { class: 'inp mono', value: V().wakeWord || 'neva', placeholder: 'neva', 'aria-label': 'Kata panggil' });
    wake.addEventListener('change', () => patchLite({ voice: { wakeWord: wake.value.trim() || 'neva' } }, 'Kata panggil tersimpan'));
    const sens = h('div', { class: 'sv-stack-sm' });
    const SENS_HINT = { low: 'Rendah cocok untuk ruangan berisik.', normal: 'Seimbang untuk kebanyakan ruangan.', high: 'Tinggi cocok bila suaramu pelan atau mikrofon jauh.' };
    onDraw(() => sens.replaceChildren(seg([['low', 'Rendah'], ['normal', 'Normal'], ['high', 'Tinggi']], cfg.sens, (k) => { cfg.sens = k; saveCfg(cfg); redraw(); }), h('span', { class: 'sv-hint' }, SENS_HINT[cfg.sens] || '')));
    main.append(
      card('Mikrofon', 'Perangkat masukan dan seberapa peka NeVa menangkap suaramu.',
        field('Perangkat', h('div', { class: 'sv-stack-sm' }, mics, ask)),
        field('Kepekaan', sens)),
      card('Percakapan', null,
        sw('auto', 'Percakapan terus', 'Otomatis mendengar lagi setelah NeVa selesai bicara.'),
        sw('bargeIn', 'Boleh menyela', 'Bicara saat NeVa berbicara untuk menghentikannya. Pakai headset bila terjadi gema.')),
      card('Kata panggil', 'Bangunkan NeVa dengan ucapan, misalnya “Hai neva”. Mode Standby selalu memakainya.',
        field('Kata', h('div', { class: 'sv-prefix' }, h('span', {}, 'Hai'), wake)),
        sw('wake', 'Pakai di mode Voice dan Live'), sw('wakeGreeting', 'Wajib diawali “Hai” atau “Halo”'), sw('chime', 'Bunyi “ting” saat terbangun')),
      card('Pengolahan audio', 'Dilakukan peramban sebelum suara dikirim ke pendengaran.',
        sw('echo', 'Peredam gema'), sw('noise', 'Peredam derau'), sw('agc', 'Penguat otomatis'), sw('debug', 'Tampilkan latensi', 'Menampilkan waktu mendengar, berpikir, dan bicara di mode Voice.')));

    // cek mikrofon
    const meter = bars(44); const lvl = h('span', { class: 'sv-lvl' }, 'Tekan mulai, lalu bicara.'); let chk = null;
    const chkBtn = h('button', { type: 'button', class: 'btn pri' }, icon('mic'), h('span', {}, 'Mulai cek'));
    chkBtn.onclick = async () => {
      if (chk) { chk.stop(); return; }
      let last = '';
      try { chk = await startRec({ max: 30000, deviceId: cfg.micId, onLevel: (l) => { meter.push(l); const t = l < 0.05 ? 'Sunyi: coba bicara' : l > 0.8 ? 'Terlalu keras' : 'Level pas'; if (t !== last) { last = t; lvl.textContent = t; } } }); }
      catch { return toast('Mikrofon tidak bisa dipakai. Periksa izin akses mikrofon.', 'err'); }
      loadMics(); chkBtn.classList.add('live'); chkBtn.lastChild.textContent = 'Berhenti';
      const r = chk; r.done.then(() => { if (chk === r) chk = null; chkBtn.classList.remove('live'); chkBtn.lastChild.textContent = 'Mulai cek'; meter.reset(); lvl.textContent = 'Tekan mulai, lalu bicara.'; });
    };
    side.append(card('Cek mikrofon', 'Pastikan batang bergerak saat kamu bicara.', meter.el, h('div', { class: 'sv-row' }, lvl, chkBtn)),
      card('Pintasan', 'Di mode Voice dan Live.', h('dl', { class: 'sv-keys' },
        h('dt', {}, h('kbd', {}, 'Spasi')), h('dd', {}, 'Bicara / berhenti'),
        h('dt', {}, h('kbd', {}, 'Ctrl'), '+', h('kbd', {}, 'Spasi')), h('dd', {}, 'Tahan untuk bicara'),
        h('dt', {}, h('kbd', {}, 'Esc')), h('dd', {}, 'Keluar'))));
  }

  // =================================================================== PENDENGARAN (STT)
  {
    const main = h('div', { class: 'sv-col' }); const side = h('div', { class: 'sv-col sv-side' }); panes.dengar.append(main, side);
    const kinds = [
      { k: 'auto', icon: 'sliders', title: 'Otomatis', desc: 'distil-whisper bila terpasang, lalu whisper.cpp, lalu server OpenAI.' },
      { k: 'distil-whisper', icon: 'bolt', title: 'distil-whisper', desc: 'Lokal dan cepat. Satu mesin dengan F5-TTS.' },
      { k: 'whisper.cpp', icon: 'cpp', title: 'whisper.cpp', desc: 'Lokal, ringan, mendukung bahasa Indonesia.' },
      { k: 'openai', icon: 'api', title: 'Server OpenAI', desc: 'faster-whisper-server, LocalAI, dan sejenisnya.' },
    ];
    const engines = h('div'); const cfgBox = h('div', { class: 'sv-stack' }); const langBox = h('div'); let otherLang = false; let whSize = 'small';
    const dl = h('div', { class: 'sv-dl' }); const sttInstall = installCard();
    const drawDl = () => {
      const i = vs.install; const pct = i.total ? Math.round((i.done / i.total) * 100) : null;
      dl.replaceChildren(
        i.state === 'downloading' ? h('div', {}, h('div', { class: 'sv-row' }, h('span', { class: 'sv-note' }, `Mengunduh ggml-${i.size}.bin… ${pct == null ? '' : `${pct}%`}`), h('button', { type: 'button', class: 'btn sm', onclick: () => fetch('/api/voice/whisper-model', { method: 'DELETE' }) }, 'Batal')),
          (() => { const b = h('div', { class: `bar ${pct == null ? 'indet' : ''}` }, h('i')); if (pct != null) b.firstChild.style.width = `${pct}%`; return b; })())
          : i.state === 'ready' ? h('div', { class: 'sv-note ok' }, `ggml-${i.size}.bin siap dipakai.`)
          : i.state === 'error' ? h('div', { class: 'callout err' }, `Gagal: ${i.error}`) : null);
    };
    let watchingDl = false;
    async function watchDl() {
      if (watchingDl) return; watchingDl = true;
      try { for (;;) { await sleep(1200); if (!alive()) return; vs = await get('/api/voice/status'); drawDl(); if (vs.install.state !== 'downloading') break; } await reload(); } catch { /* abaikan */ } finally { watchingDl = false; }
    }
    const sttKindPatch = (k) => patch({ voice: { stt: { kind: k } } }, 'Mesin pendengaran diganti');
    onDraw(() => {
      const kind = V().stt.kind; const d = V().stt.distil || {};
      const modelField = () => field('Model pendengaran', select(st.sttModels, d.model || 'large-v3-turbo', (v) => patch({ voice: { stt: { distil: { model: v } } } }, 'Model diganti (diunduh saat dipakai pertama kali)')));
      engines.replaceChildren(card('Mesin pendengaran', 'Mengubah ucapanmu menjadi teks. Semua pilihan lokal berjalan tanpa internet.', choices(kinds, kind, sttKindPatch)));
      const blocks = [];
      if (kind === 'auto') blocks.push(card('Otomatis', null, statusRow(vs.stt.ready, vs.stt.ready ? `Aktif: ${STT_NAME[vs.stt.kind] || vs.stt.kind}` : 'Belum ada mesin pendengaran yang siap. Pasang salah satu di bawah, atau pilih mesin tertentu di atas.'), sttInstall,
        st.installed ? modelField() : null, st.installed ? deviceField() : null));
      if (kind === 'distil-whisper') blocks.push(card('distil-whisper', 'Whisper yang disuling: jauh lebih cepat, dijalankan oleh mesin lokal yang sama dengan F5-TTS.', sttInstall,
        modelField(), deviceField()));
      if (kind === 'whisper.cpp') {
        const sizeSel = select(Object.entries(vs.sizes).map(([k, mb]) => [k, `${k} (~${mb >= 1000 ? `${(mb / 1000).toFixed(1)} GB` : `${mb} MB`})`]), whSize, (v) => { whSize = v; });
        drawDl();
        blocks.push(card('whisper.cpp', 'Program whisper-server dari proyek whisper.cpp dengan model ggml.', liveStatus(() => [vs.stt.ready, vs.stt.ready ? 'Siap dipakai' : 'Belum siap: butuh program dan model']),
          field('Program whisper-server', text(V().stt.binary, 'whisper-server (kosong = cari otomatis)', sv((v) => ({ stt: { binary: v.trim() } }))), 'Unduh dari github.com/ggml-org/whisper.cpp/releases (Windows: whisper-bin-x64.zip). Boleh dikosongkan bila ada di PATH atau folder suara.'),
          field('Berkas model (ggml-*.bin)', text(V().stt.model, 'ggml-small.bin (kosong = cari di folder suara)', sv((v) => ({ stt: { model: v.trim() } }))), `Folder suara NeVa: ${vs.dir}`),
          field('Unduh model', h('div', { class: 'sv-row sv-row-l' }, sizeSel, h('button', { type: 'button', class: 'btn', disabled: vs.install.state === 'downloading', onclick: async () => { try { await post('/api/voice/whisper-model', { size: sizeSel.value }); await load(); redraw(); watchDl(); } catch (e) { toast(e.message, 'err'); } } }, icon('download'), 'Unduh')),
            '“small” seimbang untuk bahasa Indonesia, “base” lebih ringan, “medium” paling akurat.'), dl));
      }
      if (kind === 'openai') blocks.push(card('Server OpenAI-kompatibel', 'Alamat server yang menyediakan /v1/audio/transcriptions.', liveStatus(() => [vs.stt.ready, vs.stt.ready ? 'Alamat terisi (coba lewat Uji pendengaran)' : 'Isi alamat server']),
        field('Alamat server', text(V().stt.url, 'http://127.0.0.1:8000', sv((v) => ({ stt: { url: v.trim() } })))), field('Kunci API', text(V().stt.apiKey, 'opsional', sv((v) => ({ stt: { apiKey: v } })), { type: 'password' })),
        field('Model', text(V().stt.openaiModel, 'whisper-1', sv((v) => ({ stt: { openaiModel: v.trim() || 'whisper-1' } }))))));
      cfgBox.replaceChildren(...blocks);

      // bahasa
      const lang = V().stt.lang || 'id'; const segK = ['id', 'en'].includes(lang) && !otherLang ? lang : 'x';
      const warn = st.englishOnlyWarning ? h('div', { class: 'callout warn' }, h('b', {}, 'Model ini hanya mengerti bahasa Inggris. '), `Bahasa pendengaran saat ini “${lang}”.`,
        h('div', { class: 'sv-row sv-row-l', style: { marginTop: '8px' } }, h('button', { type: 'button', class: 'btn sm', onclick: () => patch({ voice: { stt: { distil: { model: 'large-v3-turbo' } } } }, 'Memakai large-v3-turbo') }, 'Pakai large-v3-turbo (multibahasa)'),
          h('button', { type: 'button', class: 'btn sm', onclick: () => patch({ voice: { stt: { lang: 'en' } } }) }, 'Ubah bahasa ke English'))) : null;
      langBox.replaceChildren(card('Bahasa yang kamu ucapkan', null, seg([['id', 'Indonesia'], ['en', 'English'], ['x', 'Lainnya']], segK, (k) => { otherLang = k === 'x'; if (otherLang) redraw(); else patch({ voice: { stt: { lang: k } } }); }),
        segK === 'x' ? field('Kode bahasa', text(lang, 'mis. ja, ms, jv', sv((v) => ({ stt: { lang: v.trim() || 'id' } })), { style: { maxWidth: '160px' } }), 'Kode dua huruf ISO 639-1.') : null, warn));
    });
    main.append(engines, cfgBox, langBox);
    if (vs.install.state === 'downloading') watchDl();

    // uji pendengaran
    const live = bars(44); const out = h('div', { class: 'sv-out' }); let rec = null;
    const btn = h('button', { type: 'button', class: 'btn pri' }, icon('mic'), h('span', {}, 'Mulai bicara'));
    btn.onclick = async () => {
      if (rec) { rec.stop(); return; }
      try { rec = await startRec({ max: 15000, deviceId: cfg.micId, onLevel: live.push }); } catch { return toast('Mikrofon tidak bisa dipakai. Periksa izin akses mikrofon.', 'err'); }
      btn.classList.add('live'); btn.lastChild.textContent = 'Berhenti & transkrip'; out.replaceChildren();
      const r = rec;
      r.done.then(async ({ blob }) => {
        if (rec === r) rec = null; btn.classList.remove('live'); btn.lastChild.textContent = 'Mulai bicara'; live.reset();
        out.replaceChildren(wave(), h('span', { class: 'sv-note' }, 'Mendengarkan…')); const t0 = performance.now();
        try {
          const wav = await toWav(blob);
          const rs = await fetch('/api/voice/stt', { method: 'POST', headers: { 'Content-Type': wav.type || 'audio/webm' }, body: wav, credentials: 'same-origin' });
          const j = await rs.json(); if (!rs.ok) throw new Error(j.error || `Galat ${rs.status}`);
          out.replaceChildren(h('blockquote', { class: 'sv-heard' }, j.text ? `“${j.text}”` : '(tidak ada ucapan terdeteksi)'), h('div', { class: 'sv-note' }, `Selesai ${dtk(j.ms || performance.now() - t0)} · mesin ${j.engine || '-'}`));
        } catch (e) { out.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
      });
    };
    side.append(card('Uji pendengaran', 'Ucapkan sesuatu (maksimal 15 detik), lalu lihat teks yang dikenali dan lama prosesnya.', live.el, h('div', { class: 'sv-row sv-row-l' }, btn), out));
  }

  // =================================================================== SUARA NEVA (TTS)
  {
    const main = h('div', { class: 'sv-col' }); const side = h('div', { class: 'sv-col sv-side' }); panes.bicara.append(main, side);
    const kinds = [
      { k: 'f5tts', icon: 'mic', title: 'Suaramu (F5-TTS)', desc: 'Menirukan suara dari rekaman. Lokal, perlu pemasangan.' },
      { k: 'piper', icon: 'chip', title: 'Piper', desc: 'Suara lokal yang ringan dan cepat.' },
      { k: 'browser', icon: 'globe', title: 'Suara browser', desc: 'Bawaan sistem, tanpa pemasangan.' },
      { k: 'openai', icon: 'api', title: 'Server OpenAI', desc: 'Kokoro-FastAPI, openedai-speech, dan sejenisnya.' },
    ];
    const engines = h('div'); const area = h('div', { class: 'sv-stack' });
    onDraw(() => engines.replaceChildren(card('Mesin suara', 'Pilih siapa yang berbicara saat NeVa menjawab lewat suara.', choices(kinds, V().tts.kind, (k) => patch({ voice: { tts: { kind: k } } }, 'Mesin suara diganti')))));

    // ----- F5-TTS: pemasang + pustaka suara + lanjutan (dibuat sekali agar pekerjaan yang berjalan tidak hilang)
    const ttsInstall = installCard();
    const libList = h('div', { class: 'sv-voices' }); const addBtn = h('button', { type: 'button', class: 'btn sm' }, icon('plus'), 'Tambah suara');
    const addPanel = (() => {
      let chosen = null; let refAuto = false; let running = false; let previewUrl = null; let pi = 0; let rec = null; let open = false;
      const file = h('input', { type: 'file', accept: 'audio/*,.wav,.mp3,.m4a,.ogg,.flac,.webm,.aac,.opus', hidden: true });
      const drop = h('div', { class: 'sv-drop', tabindex: '0', role: 'button', 'aria-label': 'Unggah rekaman suara', onclick: () => file.click(), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); file.click(); } } },
        icon('upload'), h('b', {}, 'Unggah rekaman'), h('span', {}, 'Seret berkas ke sini atau klik. wav, mp3, m4a, ogg, flac.'));
      const prompt = h('blockquote', { class: 'sv-prompt' }, PROMPTS[0]);
      const meter = bars(30); const recTime = h('span', { class: 'sv-note' }, 'Baca kalimat di atas dengan suara jelas.');
      const recBtn = h('button', { type: 'button', class: 'sv-rec' }, icon('mic'), h('span', {}, 'Rekam'));
      const picked = h('div', { class: 'sv-picked' });
      const nameIn = h('input', { class: 'inp', placeholder: 'Nama suara (mis. Suara Xier)', 'aria-label': 'Nama suara' });
      const textIn = h('textarea', { class: 'inp', rows: 3, placeholder: 'Kalimat yang diucapkan di rekaman', 'aria-label': 'Teks rekaman' });
      textIn.addEventListener('input', () => { refAuto = false; });
      const go = h('button', { type: 'button', class: 'btn pri', disabled: true }, icon('bolt'), 'Proses suara');
      const jobSteps = stepList(); const jobHead = h('div', { class: 'sv-jobhead' });
      const jobBar = h('div', { class: 'sv-bar', hidden: true }, h('i')); const jobBarTxt = h('div', { class: 'sv-bartxt mono', hidden: true });
      const jobLog = h('pre', { class: 'sv-log sv-joblog mono', 'aria-live': 'off', hidden: true });
      const jobBox = h('div', { class: 'sv-job', hidden: true }, jobHead, wave(), jobSteps.el, jobBar, jobBarTxt, jobLog);
      const fmtT = (ms) => `${String(Math.floor(ms / 60000)).padStart(2, '0')}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}`;
      const paintLog = (log = []) => {
        jobLog.hidden = !log.length; if (!log.length) return;
        const stick = jobLog.scrollHeight - jobLog.scrollTop - jobLog.clientHeight < 40;       // ikut ke bawah hanya bila pengguna belum menggulir ke atas
        jobLog.textContent = log.map((l) => `[${fmtT(l.t)}] ${l.m}`).join('\n'); if (stick) jobLog.scrollTop = jobLog.scrollHeight;
      };
      const paintBar = (p) => {
        const dl = p?.phase === 'unduh' && p.total > 0; jobBar.hidden = jobBarTxt.hidden = !dl; if (!dl) return;
        jobBar.firstChild.style.width = `${Math.min(100, (p.done / p.total) * 100)}%`;
        jobBarTxt.textContent = `Mengunduh model ${(p.done / 1048576).toFixed(0)} / ${(p.total / 1048576).toFixed(0)} MB${p.speed ? ` · ${(p.speed / 1048576).toFixed(1)} MB/dtk` : ''}`;
      };
      const closeBtn = h('button', { type: 'button', class: 'ic-btn', title: 'Tutup', 'aria-label': 'Tutup', onclick: () => setOpen(false) }, icon('x'));
      const el = h('div', { class: 'sv-add', hidden: true },
        h('div', { class: 'sv-add-head' }, h('b', {}, 'Suara baru'), closeBtn),
        h('div', { class: 'sv-add-grid' },
          h('div', { class: 'sv-add-src' }, h('div', { class: 'sv-add-lab' }, 'Rekam langsung'), prompt,
            h('div', { class: 'sv-row sv-row-l' }, recBtn, meter.el), h('div', { class: 'sv-row' }, recTime, h('button', { type: 'button', class: 'btn sm', onclick: () => { pi = (pi + 1) % PROMPTS.length; prompt.textContent = PROMPTS[pi]; } }, 'Ganti kalimat'))),
          h('div', { class: 'sv-or', 'aria-hidden': 'true' }, 'atau'),
          h('div', { class: 'sv-add-src' }, h('div', { class: 'sv-add-lab' }, 'Unggah berkas'), drop, file,
            h('p', { class: 'sv-hint' }, 'Terbaik 6–12 detik, satu pembicara, tanpa musik atau gema.'))),
        picked, h('div', { class: 'sv-grid2' }, field('Nama suara', nameIn), field('Teks rekaman (opsional)', textIn, 'Kosong = ditranskrip otomatis. Model distil-* hanya mengerti Inggris; untuk Indonesia pakai large-v3-turbo atau isi sendiri.')), h('div', { class: 'sv-row sv-row-l' }, go), jobBox);

      const sync = () => { go.disabled = !chosen || running || !st.installed; };
      function choose(f, o = {}) {
        chosen = f || null; if (previewUrl) URL.revokeObjectURL(previewUrl); previewUrl = f ? URL.createObjectURL(f) : null;
        picked.replaceChildren(...(f ? [h('div', { class: 'sv-chip' }, icon('file'), h('b', {}, f.name), h('span', {}, `${(f.size / 1048576).toFixed(1)} MB`), h('button', { type: 'button', class: 'ic-btn', 'aria-label': 'Buang', onclick: () => choose(null) }, icon('x'))), h('audio', { controls: true, src: previewUrl, preload: 'metadata' })] : []));
        if (f && !nameIn.value) nameIn.value = o.mic ? 'Suaraku' : f.name.replace(/\.[^.]+$/, '').slice(0, 40);
        if (o.mic && (!textIn.value || refAuto)) { textIn.value = prompt.textContent; refAuto = true; }
        else if (f && !o.mic && refAuto) { textIn.value = ''; refAuto = false; }
        sync();
      }
      file.onchange = () => { if (file.files[0]) choose(file.files[0]); };
      for (const ev of ['dragover', 'dragenter']) drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.add('over'); });
      for (const ev of ['dragleave', 'drop']) drop.addEventListener(ev, () => drop.classList.remove('over'));
      drop.addEventListener('drop', (e) => { e.preventDefault(); if (e.dataTransfer.files[0]) choose(e.dataTransfer.files[0]); });
      recBtn.onclick = async () => {
        if (rec) { rec.stop(); return; }
        try { rec = await startRec({ max: 20000, deviceId: cfg.micId, onLevel: meter.push, onTick: (ms) => { recTime.textContent = `Merekam… ${Math.floor(ms / 1000)} dtk (maks. 20)`; } }); }
        catch { return toast('Mikrofon tidak bisa dipakai. Periksa izin akses mikrofon.', 'err'); }
        recBtn.classList.add('live'); recBtn.lastChild.textContent = 'Berhenti'; const r = rec;
        r.done.then(({ blob, mime, ms }) => {
          if (rec === r) rec = null; recBtn.classList.remove('live'); recBtn.lastChild.textContent = 'Rekam ulang'; meter.reset();
          if (ms < 2500) { recTime.textContent = 'Terlalu pendek, rekam minimal 3 detik.'; return; }
          recTime.textContent = `Terekam ${Math.round(ms / 1000)} dtk.`;
          choose(new File([blob], `rekaman-mic.${/ogg/.test(mime) ? 'ogg' : /mp4/.test(mime) ? 'm4a' : 'webm'}`, { type: mime }), { mic: true });
        });
      };
      go.onclick = async () => {
        if (!chosen) return; running = true; sync(); let j;
        try {
          const q = new URLSearchParams({ name: nameIn.value.trim(), text: textIn.value.trim(), filename: chosen.name });
          const r = await fetch(`/api/voice/f5/voices?${q}`, { method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: chosen, credentials: 'same-origin' });
          j = await r.json(); if (!r.ok) throw new Error(j.error || `Galat ${r.status}`);
        } catch (e) { toast(e.message, 'err'); running = false; sync(); return; }
        jobBox.hidden = false; jobBox.className = 'sv-job busy'; jobLog.textContent = '';
        const paint = (v) => {
          jobSteps.set(v.steps); paintLog(v.log); paintBar(v.state === 'running' ? v.prog : null); jobBox.className = `sv-job ${v.state === 'running' ? 'busy' : v.state === 'done' ? 'done' : 'bad'}`;
          const p = v.prog; const dlp = p?.phase === 'unduh' && p.total ? ` · mengunduh model ${Math.round((p.done / p.total) * 100)}%` : '';
          jobHead.textContent = v.state === 'done' ? `Selesai dalam ${dtk(v.elapsed)}. Suara siap dipakai.` : v.state === 'error' ? `Gagal: ${v.error}` : `Memproses… ${dtk(v.elapsed)}${dlp}`;
        };
        paint(j);
        while (j.state === 'running') { await sleep(500); if (!alive()) return; try { j = await get(`/api/voice/f5/jobs/${j.id}`); } catch { break; } paint(j); }
        running = false;
        if (j.state === 'done') { toast('Suara selesai diproses', 'ok'); choose(null); file.value = ''; nameIn.value = ''; textIn.value = ''; refAuto = false; await reload(); }
        sync();
      };
      const setOpen = (v) => { open = v; drawLib(); };
      return { el, setOpen, get open() { return open; }, sync };
    })();
    addBtn.onclick = () => addPanel.setOpen(!addPanel.open);

    const hue = (id) => [...id].reduce((a, c) => (a * 31 + c.charCodeAt(0)) % 360, 7);
    const voiceCard = (v) => {
      const on = v.id === st.activeVoice; const v1 = `?t=${v.createdAt}`;
      const nm = h('input', { class: 'sv-nm', value: v.name, 'aria-label': 'Nama suara' });
      nm.addEventListener('change', async () => { try { await put(`/api/voice/f5/voices/${v.id}`, { name: nm.value }); await load(); drawFlow(); } catch (e) { toast(e.message, 'err'); } });
      const tx = h('textarea', { class: 'inp', rows: 3, placeholder: 'Teks persis yang diucapkan di rekaman…', 'aria-label': 'Teks rekaman' }, v.refText || '');
      const clipBtn = (label, src) => { const b = h('button', { type: 'button', class: 'sv-clip' }, icon('play'), h('span', {}, label)); b.onclick = () => clip(b, src); return b; };
      return h('article', { class: `sv-voice ${on ? 'on' : ''}` },
        h('div', { class: 'sv-voice-top' }, h('span', { class: 'sv-av', style: { '--c': `hsl(${hue(v.id)} 42% 46%)` } }, (v.name || '?').trim().charAt(0).toUpperCase()),
          h('div', { class: 'sv-voice-id' }, nm, h('span', { class: 'sv-note' }, `${v.seconds} dtk`, v.needsReview ? ' · periksa teks' : '')),
          h('button', { type: 'button', class: 'ic-btn', title: 'Hapus suara', 'aria-label': `Hapus ${v.name}`, onclick: async () => { if (await confirmBox(`Hapus suara “${v.name}”?`, 'Rekaman dan contohnya ikut terhapus.')) { try { await del(`/api/voice/f5/voices/${v.id}`); await reload(); } catch (e) { toast(e.message, 'err'); } } } }, icon('trash'))),
        h('div', { class: 'sv-clips' }, clipBtn('Rekaman asli', `/api/voice/f5/voices/${v.id}/audio/ref${v1}`), v.hasSample ? clipBtn('Hasil F5-TTS', `/api/voice/f5/voices/${v.id}/audio/contoh${v1}`) : null),
        h('details', { class: 'sv-ref', open: v.needsReview }, h('summary', {}, 'Teks rekaman'),
          v.needsReview ? h('div', { class: 'callout warn' }, v.refText ? `Periksa teks: transkrip otomatis bisa salah${st.sttModel.startsWith('distil-') ? ' (model distil hanya mengerti Inggris)' : ''}. Teks yang tepat membuat suara lebih mirip.` : 'Teks rekaman belum ada. Tulis kalimat yang diucapkan, lalu simpan.') : null,
          tx, h('div', { class: 'sv-row sv-row-l' }, h('button', { type: 'button', class: 'btn sm', onclick: async () => { try { await put(`/api/voice/f5/voices/${v.id}`, { refText: tx.value }); toast('Teks tersimpan. Contoh suara lama dihapus, coba lagi di Studio uji.', 'ok'); await reload(); } catch (e) { toast(e.message, 'err'); } } }, 'Simpan teks'))),
        on ? h('div', { class: 'sv-voice-foot on' }, icon('check'), 'Dipakai NeVa') : h('button', { type: 'button', class: 'btn sm sv-use', onclick: () => patch({ voice: { tts: { f5: { voiceId: v.id } } } }, 'Suara dipakai') }, 'Pakai suara ini'));
    };
    const libCard = card('Pustaka suara', 'Tiap rekaman menjadi satu suara yang bisa dipakai NeVa.', h('div', { class: 'sv-card-act' }, addBtn), addPanel.el, libList);
    function drawLib() {
      const vs0 = st.voices; const empty = !vs0.length;
      addBtn.disabled = !st.installed; addPanel.el.hidden = !(st.installed && (addPanel.open || empty)); addBtn.classList.toggle('on', addPanel.open); addPanel.sync();
      libList.replaceChildren(...(vs0.length ? vs0.map(voiceCard) : [h('div', { class: 'sv-empty' }, st.installed ? 'Belum ada suara. Rekam atau unggah suara di atas.' : 'Pasang mesin lokal dulu, lalu tambahkan suara dari rekamanmu.')]));
    }
    onDraw(drawLib);

    const advCard = h('div');
    onDraw(() => {
      const f = V().tts.f5 || {};
      const ckpt = h('input', { class: 'inp mono', value: f.ckpt || '', placeholder: 'D:\\model\\model.safetensors', 'aria-label': 'Berkas model' }); const vocab = h('input', { class: 'inp mono', value: f.vocab || '', placeholder: 'D:\\model\\vocab.txt', 'aria-label': 'Berkas vocab' });
      advCard.replaceChildren(h('details', { class: 'sv-card sv-adv', open: f.preset === 'custom' }, h('summary', {}, h('b', {}, 'Model & kualitas'), h('span', {}, 'Lanjutan')),
        h('div', { class: 'sv-grid2' },
          field('Model suara F5-TTS', select(st.ttsPresets, f.preset || 'indof5', (v) => patch({ voice: { tts: { f5: { preset: v } } } }, 'Model diganti (diunduh saat dipakai pertama kali)'))),
          field('Kualitas / kecepatan', seg([[16, 'Cepat'], [24, 'Seimbang'], [32, 'Terbaik']], f.nfe || 32, (k) => patch({ voice: { tts: { f5: { nfe: k } } } })), 'Cepat = langkah lebih sedikit, lebih ringan di CPU.'),
          deviceField(),
          ...(f.preset === 'custom' ? [field('Berkas model kustom (.safetensors / .pt)', ckpt), field('Berkas vocab.txt', vocab), h('div', { class: 'sv-f' }, h('button', { type: 'button', class: 'btn sm', onclick: () => patchLite({ voice: { tts: { f5: { ckpt: ckpt.value.trim(), vocab: vocab.value.trim() } } } }, 'Lokasi model tersimpan') }, 'Simpan lokasi model'))] : []))));
    });
    const f5Cards = [h('section', { class: 'sv-card' }, ttsInstall), libCard, advCard];

    // ----- mesin lain
    const webVoice = h('select', { class: 'inp', 'aria-label': 'Suara browser' });
    const fillVoices = () => { try { webVoice.replaceChildren(h('option', { value: '' }, 'Otomatis (utamakan bahasa Indonesia)'), ...speechSynthesis.getVoices().map((x) => h('option', { value: x.name, selected: x.name === cfg.voiceName }, `${x.name} · ${x.lang}`))); } catch { /* tanpa speechSynthesis */ } };
    fillVoices(); try { speechSynthesis.onvoiceschanged = fillVoices; } catch { /* abaikan */ }
    webVoice.onchange = () => { cfg.voiceName = webVoice.value; saveCfg(cfg); };
    const other = (k) => {
      const t = V().tts; const ready = () => vs.tts.ready && vs.tts.kind === k;
      if (k === 'piper') return card('Piper', 'Mesin suara lokal dari proyek rhasspy/piper.', liveStatus(() => [ready(), ready() ? 'Siap dipakai' : 'Belum siap: butuh program piper, suara .onnx, dan .onnx.json']),
        field('Program piper', text(t.binary, 'piper (kosong = cari otomatis)', sv((v) => ({ tts: { binary: v.trim() } }))), 'Dari github.com/rhasspy/piper atau OHF-Voice/piper1-gpl. Boleh dikosongkan bila ada di PATH atau folder suara.'),
        field('Suara Piper (.onnx)', text(t.model, 'id_ID-….onnx (kosong = cari di folder suara)', sv((v) => ({ tts: { model: v.trim() } }))), `Letakkan .onnx (+ .json) di folder suara NeVa: ${vs.dir}`));
      if (k === 'openai') return card('Server OpenAI-kompatibel', 'Alamat server yang menyediakan /v1/audio/speech.', liveStatus(() => [ready(), ready() ? 'Alamat terisi (coba lewat Studio uji)' : 'Isi alamat server']),
        h('div', { class: 'sv-grid2' }, field('Alamat server', text(t.url, 'http://127.0.0.1:8880', sv((v) => ({ tts: { url: v.trim() } })))), field('Kunci API', text(t.apiKey, 'opsional', sv((v) => ({ tts: { apiKey: v } })), { type: 'password' })),
          field('Model', text(t.openaiModel, 'tts-1', sv((v) => ({ tts: { openaiModel: v.trim() || 'tts-1' } })))), field('Nama suara', text(t.voice, 'alloy, af_bella, …', sv((v) => ({ tts: { voice: v.trim() } }))))));
      return card('Suara browser', 'Memakai suara bawaan sistem. Tidak perlu pemasangan, kualitas tergantung perangkat.', statusRow(true, 'Selalu tersedia'), field('Suara', webVoice, 'Juga dipakai sebagai cadangan bila mesin lain gagal.'));
    };
    onDraw(() => { const k = V().tts.kind; area.replaceChildren(...(k === 'f5tts' ? f5Cards : [other(k)])); });
    main.append(engines, area);

    // ----- studio uji (kolom kanan)
    const txt = h('textarea', { class: 'inp', rows: 4, 'aria-label': 'Kalimat uji' }, 'Halo, aku NeVa. Ini percobaan suara. Bagaimana menurutmu, sudah enak didengar?');
    const rateOut = h('span', { class: 'mono sv-note' }, `${cfg.rate}×`); let playing = null;
    const rate = h('input', { type: 'range', min: 0.7, max: 1.5, step: 0.05, value: cfg.rate, class: 'range', 'aria-label': 'Kecepatan bicara' });
    rate.oninput = () => { cfg.rate = +rate.value; rateOut.textContent = `${cfg.rate}×`; saveCfg(cfg); if (playing) playing.playbackRate = cfg.rate; };
    const head = h('div', { class: 'sv-jobhead' }); const out = h('div', { class: 'sv-out' }); const box2 = h('div', { class: 'sv-job', hidden: true }, head, wave(), out);
    const play = h('button', { type: 'button', class: 'btn pri' }, icon('play'), 'Putar');
    play.onclick = async () => {
      const t = txt.value.trim(); if (!t) return; const kind = V().tts.kind;
      if (kind === 'f5tts' && !st.activeVoice) return toast('Pilih atau tambahkan suara di pustaka dulu.', 'err');
      play.disabled = true; out.replaceChildren(); box2.hidden = false; box2.className = 'sv-job busy'; const t0 = performance.now(); head.textContent = 'Memproses…';
      const tick = setInterval(async () => {
        const ms = performance.now() - t0; let extra = '';
        if (kind === 'f5tts' && ms > 6000) { try { const p = (await get('/api/voice/f5')).prog; extra = p?.phase === 'unduh' && p.total ? ` · mengunduh model ${Math.round((p.done / p.total) * 100)}%` : p?.phase === 'muat' ? ' · memuat model (pertama kali agak lama)' : ' · pemakaian pertama memuat model, bisa beberapa menit'; } catch { /* abaikan */ } }
        head.textContent = `Memproses… ${dtk(ms)}${extra}`;
      }, 400);
      try {
        const r = await fetch('/api/voice/tts', { method: 'POST', headers: { 'Content-Type': 'application/json' }, credentials: 'same-origin', body: JSON.stringify(kind === 'f5tts' ? { text: t, engine: 'f5tts', voiceId: st.activeVoice } : { text: t }) });
        if (!r.ok) {
          const j = await r.json().catch(() => ({}));
          if (j.code === 'BROWSER_TTS' || (r.status === 501 && kind === 'browser')) {
            const u = new SpeechSynthesisUtterance(t); u.lang = 'id-ID'; u.rate = cfg.rate; const bv = speechSynthesis.getVoices().find((x) => x.name === cfg.voiceName); if (bv) u.voice = bv; speechSynthesis.speak(u);
            box2.className = 'sv-job done'; head.textContent = 'Memutar suara browser.'; return;
          }
          throw new Error(j.error || `Galat ${r.status}`);
        }
        const ms = Number(r.headers.get('x-neva-ms')) || performance.now() - t0; const sec = Number(r.headers.get('x-neva-audio-sec')) || 0;
        const a = h('audio', { controls: true, src: URL.createObjectURL(await r.blob()) }); a.defaultPlaybackRate = a.playbackRate = cfg.rate; playing = a;
        box2.className = 'sv-job done'; head.textContent = `Selesai dalam ${dtk(performance.now() - t0)}`;
        out.replaceChildren(a, sec ? h('div', { class: 'sv-note' }, `Suara ${sec.toFixed(1)} dtk · dibuat dalam ${dtk(ms)} · ${(ms / 1000 / sec).toFixed(2)}× waktu nyata${ms / 1000 > sec * 1.5 ? '. Lambat: mesin berjalan di CPU atau model baru dimuat; GPU NVIDIA jauh lebih cepat.' : ''}`) : null);
        a.play().catch(() => {});
      } catch (e) { box2.className = 'sv-job bad'; head.textContent = `Gagal: ${e.message}`; } finally { clearInterval(tick); play.disabled = false; }
    };
    side.append(card('Studio uji', 'Dengarkan suara NeVa yang sedang dipilih.', txt, field('Kecepatan bicara', h('div', { class: 'sv-row' }, rate, rateOut), 'Berlaku untuk semua mesin saat NeVa berbicara.'), h('div', { class: 'sv-row sv-row-l' }, play), box2));
  }

  redraw(); showPane(pane);
  if (st.install.state === 'running') watchInstall();
}
