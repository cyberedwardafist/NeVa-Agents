// Mode antarmuka: Chat · Voice · Live · Standby. Semuanya memakai satu mesin suara (voice.js) dan satu percakapan yang sama.
//  Voice   = bicara-dengar layar penuh (gelombang, teks yang diucapkan, bisa disela)
//  Live    = Voice + kamera / layar penuh; tangkapan terbaru ikut dikirim ke model tiap giliran (butuh model vision)
//  Standby = pulau kecil melayang di tepi layar, siaga menunggu kata panggil; tahan = bagikan layar
import { h, icon, markSvg, toast, menu } from './util.js';
import { S, emit, activeModel } from './store.js';
import { put } from './api.js';
import { createVoice, loadCfg, saveCfg } from './voice.js';
import { toggleSidebar } from './sidebar.js';
import { approvalPanel } from './approval.js';
import { chatBus, ask as chatAsk, isBusy, stopAnswer, hasChat, voiceHost } from './chat.js';

// Jembatan ke jendela desktop (wry): ada `window.ipc` hanya di jendela NeVa, tidak di peramban biasa.
// Di jendela NeVa, Standby mengubah seluruh jendela jadi "pulau" (Dynamic Island): tanpa bingkai, tanpa tombol taskbar,
// selalu di atas, di tengah-atas layar. Di peramban, pulau tetap melayang di dalam halaman seperti sebelumnya.
const NATIVE = typeof window.ipc?.postMessage === 'function';
const win = (m) => { try { window.ipc.postMessage(JSON.stringify(m)); } catch { /* abaikan */ } };
const rootEl = document.documentElement;

const LABEL = { chat: 'Chat', voice: 'Voice', live: 'Live', standby: 'Standby' };
const ICON = { chat: 'chat', voice: 'voice', live: 'live', standby: 'island' };
const STATE_TXT = { idle: 'Ketuk mikrofon untuk bicara', listen: 'Mendengarkan…', think: 'Berpikir…', speak: 'Berbicara… bicara saja untuk menyela' };
const cfg = loadCfg();
// Standby selalu siaga menunggu kata panggil, tanpa mengubah pengaturan tersimpan.
const cfgView = new Proxy(cfg, { get: (t, k) => (k === 'wake' && modes.current === 'standby' ? true : t[k]) });
const save = () => saveCfg(cfg);
const wakeWord = () => S.state?.settings?.voice?.wakeWord || 'neva';

export const modes = { current: 'chat' };
let eng = null, ui = null, share = null, shareTimer = 0;

// ---------- sumber gambar (kamera / layar) ----------
const media = { stream: null, kind: null, facing: 'user', video: document.createElement('video') };
media.video.muted = true; media.video.playsInline = true;
async function startCamera(facing = media.facing) {
  stopMedia();
  const s = await navigator.mediaDevices.getUserMedia({ video: { facingMode: facing, width: { ideal: 1280 } }, audio: false });
  media.stream = s; media.kind = 'camera'; media.facing = facing; media.video.srcObject = s; await media.video.play().catch(() => {});
  s.getVideoTracks()[0].onended = () => { stopMedia(); ui?.sync(); };
}
async function startScreen() {
  stopMedia();
  const s = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
  media.stream = s; media.kind = 'screen'; media.video.srcObject = s; await media.video.play().catch(() => {});
  s.getVideoTracks()[0].onended = () => { stopMedia(); ui?.sync(); };
}
function stopMedia() { try { media.stream?.getTracks().forEach((t) => t.stop()); } catch {} media.stream = null; media.kind = null; media.video.srcObject = null; }
function frame() {
  const v = media.video; if (!media.stream || !v.videoWidth) return null;
  const k = Math.min(1, 896 / Math.max(v.videoWidth, v.videoHeight)); const c = document.createElement('canvas');
  c.width = Math.round(v.videoWidth * k); c.height = Math.round(v.videoHeight * k);
  c.getContext('2d').drawImage(v, 0, 0, c.width, c.height);
  return c.toDataURL('image/jpeg', 0.72);
}

// ---------- mesin ----------
let pendingApproval = null;
async function ask(text, extra) {
  if (pendingApproval) { // jawaban izin lewat suara
    const t = text.toLowerCase();
    const yes = /\b(izinkan|boleh|iya|ya|oke|ok|lanjut(kan)?|setuju)\b/.test(t), no = /\b(tolak|jangan|tidak|batal|nggak|gak)\b/.test(t);
    if (yes !== no) { const a = pendingApproval; pendingApproval = null; ui?.approval(null); await a.answer(yes ? 'allow' : 'deny').catch(() => {}); return true; }
  }
  if (!hasChat()) { location.hash = '#/baru'; for (let i = 0; i < 20 && !hasChat(); i++) await new Promise((r) => setTimeout(r, 50)); }
  return chatAsk(text, extra);
}
function engine() {
  if (eng) return eng;
  eng = createVoice({
    cfg: () => cfgView, save, mode: () => modes.current, wakeWord,
    ask, stopAnswer, isBusy, frame: async () => frame(),
    onState: (s) => { ui?.state(s); dictHook(s); }, onCaption: (t, k) => ui?.caption(t, k), onNote: (m, err) => { ui?.note(m, err); if (!ui && modes.current === 'chat') toast(m, err ? 'err' : ''); }, onMetric: () => ui?.metrics(), onTag: () => ui?.tag(), onWake: () => ui?.state(eng.state),
  });
  chatBus.on((ev) => {
    if (ev.type === 'approval') { pendingApproval = ev; ui?.approval(ev); }
    if (ev.type === 'done') { pendingApproval = null; ui?.approval(null); }
    eng.onChat(ev);
  });
  setInterval(() => eng.tick(), 1000);
  return eng;
}

// ---------- pemilih mode (di kotak ketik chat) ----------
const DESC = { chat: 'Antarmuka berbasis percakapan', voice: 'Interaksi berbasis suara', live: 'Interaksi dunia nyata: kamera atau layar', standby: 'Widget melayang di layar · tahan = bagikan layar' };
export function modePicker() {
  const items = () => ['chat', 'voice', 'live', 'standby'].map((m) => ({ label: LABEL[m], sub: DESC[m], sel: modes.current === m, run: () => (m === 'chat' ? leave() : enter(m)) }));
  const btn = h('button', { class: 'pill mode-pick', 'aria-haspopup': 'menu', onclick: () => menu(btn, items(), { up: true, align: 'right' }) });
  const draw = () => { btn.title = `Mode: ${LABEL[modes.current]}`; btn.replaceChildren(icon(ICON[modes.current]), h('span', {}, LABEL[modes.current]), icon('chevd')); };
  draw(); btn.redraw = draw; switches.add(btn);
  return btn;
}
const switches = new Set();
const redrawSwitches = () => switches.forEach((s) => s.isConnected ? s.redraw() : switches.delete(s));

export async function enter(mode) {
  if (!hasChat()) { location.hash = '#/baru'; await new Promise((r) => setTimeout(r, 120)); }
  const e = engine();
  if (modes.current === mode) return;
  const prev = modes.current; teardownUi();
  modes.current = mode;
  if (prev === 'standby' || prev === 'chat' || !e.active) { await e.start(); }
  e.refreshStatus().then((st) => { if (mode !== 'chat' && st?.stt && !st.stt.ready) ui?.note('Pengenalan suara belum disiapkan — buka Pengaturan → Suara.', true); });
  if (NATIVE && prev === 'standby' && mode !== 'standby') { rootEl.classList.remove('standby-native'); win({ cmd: 'standby', on: false }); }
  if (mode === 'standby') {
    stopMedia(); ui = buildIsland();
    if (NATIVE) { rootEl.classList.add('standby-native'); win({ cmd: 'standby', on: true }); ui.sync(); }
  }
  else {
    ui = (mode === 'voice' && buildVoiceBar()) || buildOverlay(mode);
    if (mode === 'live' && !media.stream) { try { await startCamera(); } catch { ui.note('Kamera tidak tersedia/ditolak. Pakai tombol Layar untuk berbagi layar.', true); } ui.sync(); }
    if (mode === 'voice') stopMedia();
  }
  ui.state(e.state); redrawSwitches();
  // Voice, Live & Standby langsung mendengarkan begitu dibuka, seperti mengobrol: tidak perlu mengetuk mikrofon dulu.
  if (cfg.auto && !cfg.muted && e.state === 'idle' && !isBusy()) e.listen();
}
export function leave() {
  if (modes.current === 'chat') return;
  const wasStandby = modes.current === 'standby';
  teardownUi(); stopMedia(); modes.current = 'chat'; eng?.stop(); redrawSwitches();
  if (NATIVE && wasStandby) { rootEl.classList.remove('standby-native'); win({ cmd: 'standby', on: false }); }
}
function teardownUi() { ui?.destroy(); ui = null; }
window.addEventListener('neva-route', () => { if (modes.current === 'voice' || modes.current === 'live') leave(); });

// ---------- Dikte: suara jadi teks di kotak ketik, dikirim manual ----------
let dict = null;
function dictHook(s) {
  if (!dict) return;
  dict.onState?.(s);
  if (s === 'idle' && dict.armed) {
    dict = null;
    setTimeout(() => { if (modes.current === 'chat') eng?.stop(); }, 0);
  }
}
async function dictate(onState, onText) {
  if (modes.current !== 'chat') return;
  const e = engine();
  if (dict) { if (e.state === 'listen') e.finishListening(); return; }
  dict = { onState, armed: false };
  try { await e.start(); } catch { dict = null; onState('idle'); return; }
  if (!dict) return;
  dict.armed = true; e.dictate(onText);
  e.refreshStatus().then((st) => { if (st?.stt && !st.stt.ready) toast('Pengenalan suara belum disiapkan. Buka Pengaturan → Suara.', 'err'); });
  await e.listen({ noSpeechMs: 9000 });
}
/** Tombol mik untuk kotak ketik: bicara, hasilnya ditambahkan ke ta, lalu pengguna menekan kirim sendiri. */
export function dictationButton(ta) {
  const btn = h('button', { class: 'ic-btn mic', type: 'button', 'aria-label': 'Dikte suara' }, icon('mic'));
  const ph = ta.placeholder;
  const paint = (s) => {
    btn.classList.toggle('rec', s === 'listen'); btn.classList.toggle('busy', s === 'think');
    btn.title = s === 'listen' ? 'Selesai bicara (klik lagi)' : s === 'think' ? 'Mengenali suara…' : 'Dikte: ucapkan, teks masuk ke kotak ketik';
    btn.setAttribute('aria-pressed', String(s === 'listen'));
    ta.placeholder = s === 'listen' ? 'Mendengarkan… ucapkan lalu berhenti sejenak' : s === 'think' ? 'Mengenali suara…' : ph;
  };
  paint('idle');
  const put = (t) => {
    const v = ta.value; ta.value = v && !/\s$/.test(v) ? `${v} ${t}` : v + t;
    ta.dispatchEvent(new Event('input')); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length);
  };
  btn.addEventListener('click', () => dictate(paint, put));
  return btn;
}

// ---------- gelombang ----------
function wave(canvas, getState) {
  const N = 48, lv = new Array(N).fill(0); let raf = 0, t0 = performance.now();
  const loop = (now) => {
    raf = requestAnimationFrame(loop);
    const W = canvas.clientWidth, H = canvas.clientHeight; if (!W) return;
    const dpr = Math.min(2, devicePixelRatio || 1); if (canvas.width !== W * dpr) { canvas.width = W * dpr; canvas.height = H * dpr; }
    const c = canvas.getContext('2d'); c.setTransform(dpr, 0, 0, dpr, 0, 0); c.clearRect(0, 0, W, H);
    const st = getState(), t = now - t0, lvl = eng?.level || 0;
    for (let i = 0; i < N; i++) {
      const env = Math.sin((i / (N - 1)) * Math.PI); let v;
      if (st === 'listen') v = Math.min(1, (Math.min(1, lvl * 9) * (0.5 + 0.9 * Math.abs(Math.sin(t / 130 + i * 0.6)))) * (0.4 + 0.9 * env) + 0.04);
      else if (st === 'speak') v = Math.min(1, (0.25 + 0.5 * Math.abs(Math.sin(t / 140 + i * 0.45)) * Math.abs(Math.sin(t / 410 + i * 0.2))) * (0.5 + 0.7 * env));
      else if (st === 'think') { const x = ((t / 700) % 1.4) - 0.2; v = Math.max(0, 0.5 - Math.abs(i / N - x) * 3.2) * 0.8 + 0.03; }
      else v = 0.05 + 0.025 * Math.sin(t / 900 + i * 0.3);
      lv[i] += (v - lv[i]) * (v > lv[i] ? 0.45 : 0.15);
      const bw = W / N, w = Math.max(2, bw * 0.55), hh = Math.max(3, lv[i] * (H - 8)), x = i * bw + (bw - w) / 2;
      c.globalAlpha = st === 'idle' ? 0.45 : 0.55 + lv[i] * 0.45; c.fillStyle = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#2E6B6A';
      c.beginPath(); c.roundRect ? c.roundRect(x, H / 2 - hh / 2, w, hh, w / 2) : c.rect(x, H / 2 - hh / 2, w, hh); c.fill();
    }
  };
  raf = requestAnimationFrame(loop);
  return () => cancelAnimationFrame(raf);
}

// ---------- bagian bersama: kartu izin, tag, metrik ----------
function approvalCard(ev) {
  if (!ev) return null;
  const go = (d) => { pendingApproval = null; ev.answer(d.startsWith('deny') ? 'deny' : 'allow'); ui?.approval(null); };
  const p = approvalPanel({ title: `${ev.label} — butuh izinmu`, reason: 'Katakan “izinkan” atau “tolak”, atau tekan tombol.', detail: ev.detail, danger: ev.danger }, go, { compact: true });
  return p.el;
}
function tagText() {
  const e = eng; if (!e?.active) return { t: '', c: '' };
  if (cfg.muted) return { t: 'Mikrofon dibisukan', c: 'mute' };
  if (cfg.wake && e.intent() !== 'off' || (modes.current === 'standby' && e.micInfo().open)) { const left = Math.ceil(e.awakeLeft() / 1000); return left ? { t: `Terbangun · ${left} dtk`, c: 'awake' } : { t: `Siaga — ucapkan “Hai ${wakeWord()}”`, c: 'standby' }; }
  return { t: '', c: '' };
}
const metricText = () => { if (!cfg.debug || !eng) return ''; const m = eng.metrics, f = (l, v) => (v ? `${l} ${v >= 1000 ? (v / 1000).toFixed(1) + ' dtk' : Math.round(v) + ' ms'}` : ''); return [f('STT', m.stt), f('token pertama', m.llm), f('suara pertama', m.first), m.barge ? `menyela ${m.barge}×` : ''].filter(Boolean).join(' · ') || 'latensi: belum ada data'; };

let livePaused = false;
function micAction() {
  if (livePaused) return;
  const e = eng, s = e.state;
  if (s === 'idle') e.listen();
  else if (s === 'listen') e.finishListening();
  else e.interrupt();
}

// ---------- Voice & Live: lapisan penuh ----------
function buildOverlay(mode) {
  const live = mode === 'live';
  const root = h('div', { class: `vo ${live ? 'live' : ''}`, 'data-s': 'idle' });
  const wrapCam = h('div', { class: 'vo-cam' });
  const cv = h('canvas', { class: 'vo-wave', 'aria-hidden': 'true' });
  const cap = h('div', { class: 'vo-cap' }), userLn = h('div', { class: 'vo-user' }), aiLn = h('div', { class: 'vo-ai' }), st = h('div', { class: 'vo-st' }, STATE_TXT.idle);
  const tagEl = h('span', { class: 'vo-tag', hidden: true }), metEl = h('span', { class: 'vo-met', hidden: true });
  const apBox = h('div', { class: 'vo-ap' });
  const btnMic = h('button', { class: 'vo-mic', title: 'Ketuk untuk bicara / berhenti (Spasi)', onclick: micAction }, icon('mic'));
  const btnMute = h('button', { class: 'vo-b', title: 'Bisukan mikrofon', onclick: () => { cfg.muted = !cfg.muted; save(); eng.applyCfg(); if (cfg.muted && eng.state === 'listen') eng.cancel(); sync(); } }, icon('micoff'));
  const btnAuto = h('button', { class: 'vo-b', title: 'Percakapan terus: otomatis mendengar lagi setelah NeVa selesai bicara', onclick: () => { cfg.auto = !cfg.auto; save(); sync(); } }, icon('retry'));
  const btnCam = h('button', { class: 'vo-b', title: 'Kamera', onclick: async () => { try { if (media.kind === 'camera') stopMedia(); else await startCamera(); } catch { note('Kamera tidak bisa dibuka (izin ditolak?).', true); } sync(); } }, icon('camoff'));
  const btnScr = h('button', { class: 'vo-b', title: 'Bagikan layar', onclick: async () => { try { if (media.kind === 'screen') stopMedia(); else await startScreen(); } catch { note('Berbagi layar dibatalkan atau tidak didukung.', true); } sync(); } }, icon('screen'));
  const btnFlip = h('button', { class: 'vo-b', title: 'Balik kamera', onclick: async () => { try { await startCamera(media.facing === 'user' ? 'environment' : 'user'); } catch {} sync(); } }, icon('flip'));
  const btnEnd = h('button', { class: 'vo-b end', title: 'Selesai — kembali ke chat', onclick: () => leave() }, icon('x'));
  const btnSide = h('button', { class: 'ic-btn vo-side', title: 'Buka sidebar (Ctrl B)', 'aria-label': 'Buka/tutup sidebar', onclick: toggleSidebar }, icon('panel'));
  const top = h('div', { class: 'vo-top' }, btnSide, h('span', { class: 'vo-mode' }, icon(live ? 'live' : 'voice'), live ? 'Live' : 'Voice'), tagEl, metEl, h('span', { class: 'sp' }), btnEnd);
  // Live: [kamera] [layar] [ pill: + · pengaturan · titik-titik suara · mic · bisu · terus · model ] [jeda]
  livePaused = false;
  const dkBtn = (cls, title, ic, fn) => h('button', { class: cls, type: 'button', title, 'aria-label': title, onclick: fn }, icon(ic));
  const btnPlus = dkBtn('dk-ic', 'Tambah: balik kamera, ketik pesan', 'plus', (e) => menu(e.currentTarget, [
    media.kind === 'camera' ? { label: 'Balik kamera', icon: 'flip', run: () => btnFlip.click() } : null,
    { label: 'Ketik pesan', sub: 'Kembali ke chat', icon: 'chat', run: () => leave() },
  ].filter(Boolean), { up: true }));
  const btnTune = dkBtn('dk-ic', 'Pengaturan suara', 'sliders', () => { location.hash = '#/pengaturan/suara'; });
  const cvDots = h('canvas', { class: 'dk-dots', 'aria-hidden': 'true' });
  const modelName = h('span', {}, '');
  const btnModel = h('button', { class: 'dk-model', type: 'button', title: 'Ganti model', 'aria-haspopup': 'menu', onclick: (e) => menu(e.currentTarget, (S.state?.models || []).map((m) => ({ label: m.name, sel: m.id === activeModel()?.id, run: async () => { await put('/api/settings', { activeModel: m.id }); emit('state'); sync(); } })), { up: true, align: 'right' }) }, modelName, icon('chevd'));
  let autoWas = false;
  const btnPause = h('button', { class: 'dk-round', type: 'button', title: 'Jeda', 'aria-pressed': 'false', onclick: () => {
    livePaused = !livePaused;
    if (livePaused) { autoWas = !!cfg.auto; cfg.auto = false; eng.applyCfg(); eng.cancel(); } else { cfg.auto = autoWas; eng.applyCfg(); }
    sync();
  } }, icon('pause'));
  for (const b of [btnCam, btnScr]) b.classList.add('dk-round');
  btnFlip.classList.add('dk-ic'); btnFlip.classList.remove('vo-b');
  btnMute.classList.add('dk-mini'); btnAuto.classList.add('dk-auto');
  const bar = live
    ? h('div', { class: 'vo-bar dk' }, btnCam, btnScr, h('div', { class: 'dk-pill', role: 'toolbar', 'aria-label': 'Kontrol Live' }, btnPlus, btnTune, btnFlip, cvDots, btnMic, btnMute, btnAuto, btnModel), btnPause)
    : h('div', { class: 'vo-bar' }, btnMute, btnMic, btnAuto);
  if (live) { media.video.className = 'vo-video'; wrapCam.append(media.video); }
  root.append(live ? wrapCam : h('div'), top, h('div', { class: 'vo-center' }, cv, cap, apBox), bar);
  cap.append(userLn, aiLn, st);
  document.getElementById('main').append(root);
  const stopWave = wave(cv, () => eng?.state || 'idle');
  const stopDots = live ? dots(cvDots, () => (livePaused ? 'idle' : eng?.state || 'idle')) : () => {};
  let noteT = 0, curState = 'idle';

  function sync() {
    btnMute.classList.toggle('on', !!cfg.muted); btnMute.replaceChildren(icon(cfg.muted ? 'micoff' : 'mic')); btnMute.title = cfg.muted ? 'Bunyikan mikrofon' : 'Bisukan mikrofon';
    btnAuto.classList.toggle('on', !!cfg.auto); btnAuto.setAttribute('aria-pressed', !!cfg.auto);
    btnCam.classList.toggle('on', media.kind === 'camera'); btnScr.classList.toggle('on', media.kind === 'screen'); btnFlip.hidden = media.kind !== 'camera';
    if (live) {
      btnCam.replaceChildren(icon(media.kind === 'camera' ? 'cam' : 'camoff')); btnCam.setAttribute('aria-pressed', String(media.kind === 'camera')); btnScr.setAttribute('aria-pressed', String(media.kind === 'screen'));
      modelName.textContent = activeModel()?.name || 'Belum ada model';
      btnPause.replaceChildren(icon(livePaused ? 'play' : 'pause')); btnPause.title = livePaused ? 'Lanjutkan' : 'Jeda'; btnPause.setAttribute('aria-pressed', String(livePaused)); btnPause.classList.toggle('on', livePaused);
      for (const b of [btnMic, btnMute, btnAuto]) b.disabled = livePaused;
      root.classList.toggle('paused', livePaused);
      if (livePaused) st.textContent = 'Dijeda';
    }
    root.classList.toggle('has-video', !!media.stream); tag();
  }
  function state(s) {
    curState = s; root.dataset.s = s; btnMic.classList.toggle('live', s === 'listen' || s === 'speak'); btnMic.replaceChildren(icon(s === 'idle' ? 'mic' : s === 'think' ? 'stop' : s === 'listen' ? 'send' : 'stop'));
    if (Date.now() > noteT) { st.classList.remove('err'); st.textContent = livePaused ? 'Dijeda' : cfg.muted ? 'Mikrofon dibisukan' : STATE_TXT[s]; }
    tag();
  }
  function caption(t, kind) { if (kind === 'user') { userLn.textContent = t || ''; if (t) aiLn.textContent = ''; } else if (kind === 'ai') aiLn.textContent = t; else if (kind === 'sys') userLn.textContent = t; }
  function note(m, err) { noteT = Date.now() + 5000; st.textContent = m; st.classList.toggle('err', !!err); setTimeout(() => { if (Date.now() >= noteT) { st.classList.remove('err'); st.textContent = STATE_TXT[curState]; } }, 5100); }
  function tag() { const g = tagText(); tagEl.hidden = !g.t; tagEl.textContent = g.t; tagEl.className = `vo-tag ${g.c}`; const m = metricText(); metEl.hidden = !m; metEl.textContent = m; }
  function approval(ev) { apBox.replaceChildren(...(ev ? [approvalCard(ev)] : [])); }
  const key = (e) => {
    if (e.target.closest('input,textarea,select')) return;
    if (e.code === 'Space' && e.ctrlKey && cfg.ptt) { e.preventDefault(); if (!e.repeat) eng.pttDown(); }
    else if (e.code === 'Space' && !e.ctrlKey && !e.target.closest('button')) { e.preventDefault(); micAction(); }
    else if (e.key === 'Escape') leave();
  };
  const keyUp = (e) => { if (e.code === 'Space' || e.key === 'Control') eng.pttUp(); };
  document.addEventListener('keydown', key); document.addEventListener('keyup', keyUp);
  const vis = () => { if (document.hidden && eng.state === 'speak') eng.cancel(); };
  document.addEventListener('visibilitychange', vis);
  sync();
  return { state, caption, note, tag, sync, approval, metrics: tag, destroy() { livePaused = false; stopWave(); stopDots(); document.removeEventListener('keydown', key); document.removeEventListener('keyup', keyUp); document.removeEventListener('visibilitychange', vis); root.remove(); } };
}

// ---------- Voice: pita suara di dalam komposer chat ----------
function dots(canvas, getState) {
  const lv = []; let raf = 0, col = '#2E6B6A', colAt = 0; const t0 = performance.now();
  const loop = (now) => {
    raf = requestAnimationFrame(loop);
    const W = canvas.clientWidth, H = canvas.clientHeight; if (!W) return;
    const dpr = Math.min(2, devicePixelRatio || 1); if (canvas.width !== Math.round(W * dpr)) { canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr); }
    const c = canvas.getContext('2d'); c.setTransform(dpr, 0, 0, dpr, 0, 0); c.clearRect(0, 0, W, H);
    if (now - colAt > 500) { col = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || col; colAt = now; }
    const st = getState(), t = now - t0, lvl = eng?.level || 0, N = Math.max(8, Math.floor(W / 11)), step = W / N;
    c.fillStyle = col;
    for (let i = 0; i < N; i++) {
      const env = Math.sin((i / (N - 1)) * Math.PI); let v;
      if (st === 'listen') v = Math.min(1, (Math.min(1, lvl * 9) * (0.5 + 0.9 * Math.abs(Math.sin(t / 130 + i * 0.6)))) * (0.4 + 0.9 * env) + 0.04);
      else if (st === 'speak') v = Math.min(1, (0.25 + 0.5 * Math.abs(Math.sin(t / 140 + i * 0.45)) * Math.abs(Math.sin(t / 410 + i * 0.2))) * (0.5 + 0.7 * env));
      else if (st === 'think') { const x = ((t / 700) % 1.4) - 0.2; v = Math.max(0, 0.5 - Math.abs(i / N - x) * 3.2) * 0.8 + 0.03; }
      else v = 0.05 + 0.025 * Math.sin(t / 900 + i * 0.3);
      const prev = lv[i] || 0; lv[i] = prev + (v - prev) * (v > prev ? 0.45 : 0.15);
      c.globalAlpha = st === 'idle' ? 0.5 : 0.55 + lv[i] * 0.45;
      c.beginPath(); c.arc((i + 0.5) * step, H / 2, 1.5 + lv[i] * 3.4, 0, Math.PI * 2); c.fill();
    }
  };
  raf = requestAnimationFrame(loop);
  return () => cancelAnimationFrame(raf);
}

function buildVoiceBar() {
  const host = voiceHost(); if (!host) return null;
  const root = h('div', { class: 'composer vc', 'data-s': 'idle' });
  const st = h('div', { class: 'vc-st', 'aria-live': 'polite' }, STATE_TXT.idle);
  const tagEl = h('span', { class: 'vo-tag', hidden: true }), metEl = h('span', { class: 'vo-met', hidden: true });
  const cv = h('canvas', { class: 'vc-wave', 'aria-hidden': 'true' });
  const btnMic = h('button', { class: 'vc-mic', title: 'Ketuk untuk bicara / berhenti (Spasi)', 'aria-label': 'Bicara atau berhenti', onclick: micAction }, icon('mic'));
  const btnEnd = h('button', { class: 'vc-b', title: 'Selesai, kembali ke ketik (Esc)', 'aria-label': 'Keluar dari mode Voice', onclick: () => leave() }, icon('x'));
  const btnCfg = h('button', { class: 'vc-b', title: 'Pengaturan suara', 'aria-label': 'Pengaturan suara', onclick: () => { location.hash = '#/pengaturan/suara'; } }, icon('sliders'));
  const btnMute = h('button', { class: 'vc-b', title: 'Bisukan mikrofon', onclick: () => { cfg.muted = !cfg.muted; save(); eng.applyCfg(); if (cfg.muted && eng.state === 'listen') eng.cancel(); sync(); state(eng.state); } }, icon('micoff'));
  const btnAuto = h('button', { class: 'vc-b', title: 'Percakapan terus: otomatis mendengar lagi setelah NeVa selesai bicara', onclick: () => { cfg.auto = !cfg.auto; save(); sync(); } }, icon('retry'));
  root.append(h('div', { class: 'vc-top' }, st, tagEl, metEl), h('div', { class: 'vc-row' }, btnEnd, btnCfg, cv, btnMic, btnMute, btnAuto));
  host.classList.add('voicing'); host.append(root);
  const stopWave = dots(cv, () => eng?.state || 'idle');
  let noteT = 0, curState = 'idle', waitingOk = false;
  const base = () => (waitingOk ? 'Butuh izin: ucapkan “izinkan” atau “tolak”' : cfg.muted ? 'Mikrofon dibisukan' : STATE_TXT[curState]);
  function sync() {
    btnMute.classList.toggle('on', !!cfg.muted); btnMute.setAttribute('aria-pressed', !!cfg.muted); btnMute.replaceChildren(icon(cfg.muted ? 'micoff' : 'mic')); btnMute.title = cfg.muted ? 'Bunyikan mikrofon' : 'Bisukan mikrofon';
    btnAuto.classList.toggle('on', !!cfg.auto); btnAuto.setAttribute('aria-pressed', !!cfg.auto); tag();
  }
  function state(s) {
    curState = s; root.dataset.s = s; btnMic.classList.toggle('live', s === 'listen' || s === 'speak');
    btnMic.replaceChildren(icon(s === 'idle' ? 'mic' : s === 'listen' ? 'send' : 'stop'));
    if (Date.now() > noteT) { st.classList.remove('err', 'user'); st.textContent = base(); }
    tag();
  }
  function caption(t, kind) { if (kind === 'ai' || !t) return; st.classList.remove('err'); st.classList.add('user'); st.textContent = t; }
  function note(m, err) { noteT = Date.now() + 5000; st.classList.remove('user'); st.textContent = m; st.classList.toggle('err', !!err); setTimeout(() => { if (Date.now() >= noteT) { st.classList.remove('err'); st.textContent = base(); } }, 5100); }
  function tag() { const g = tagText(); tagEl.hidden = !g.t; tagEl.textContent = g.t; tagEl.className = `vo-tag ${g.c}`; const m = metricText(); metEl.hidden = !m; metEl.textContent = m; }
  function approval(ev) { waitingOk = !!ev; if (Date.now() > noteT) { st.classList.remove('err', 'user'); st.textContent = base(); } }
  const key = (e) => {
    if (e.target.closest('input,textarea,select')) return;
    if (e.code === 'Space' && e.ctrlKey && cfg.ptt) { e.preventDefault(); if (!e.repeat) eng.pttDown(); }
    else if (e.code === 'Space' && !e.ctrlKey && !e.target.closest('button')) { e.preventDefault(); micAction(); }
    else if (e.key === 'Escape') leave();
  };
  const keyUp = (e) => { if (e.code === 'Space' || e.key === 'Control') eng.pttUp(); };
  const vis = () => { if (document.hidden && eng.state === 'speak') eng.cancel(); };
  document.addEventListener('keydown', key); document.addEventListener('keyup', keyUp); document.addEventListener('visibilitychange', vis);
  sync();
  return { state, caption, note, tag, sync, approval, metrics: tag, destroy() { stopWave(); document.removeEventListener('keydown', key); document.removeEventListener('keyup', keyUp); document.removeEventListener('visibilitychange', vis); host.classList.remove('voicing'); root.remove(); } };
}

// ---------- Standby: pulau melayang ----------
const POS_KEY = 'neva.standby.v1';
function buildIsland() {
  let pos = { edge: 'right', frac: 0.3 }; try { Object.assign(pos, JSON.parse(localStorage.getItem(POS_KEY) || '{}')); } catch {}
  let open = false, tucked = false, sharing = false, curState = 'idle';
  const cv = h('canvas', { class: 'sbi-wave' });
  const nameEl = h('b', { class: 'sbi-name' }, 'NeVa'), capEl = h('div', { class: 'sbi-cap' }, 'Standby'), tagEl = h('div', { class: 'sbi-tag' });
  const apBox = h('div', { class: 'sbi-ap' });
  const lblEl = h('span', { class: 'sbi-lbl' }, 'NeVa');
  const PADX = 16, PADB = 10; let sentW = 0, sentH = 0, autoOpened = false, closeT = 0, sizeT = 0;
  const isl = h('div', { class: `sbi${NATIVE ? ' nat' : ''}`, 'data-sub': 'dock', 'data-edge': NATIVE ? 'top' : pos.edge, 'data-st': 'idle', role: 'button', tabindex: '0', title: 'Klik: buka · Tahan diam ±0,6 dtk: bagikan layar · Seret: pindahkan' },
    h('div', { class: 'sbi-clip' }, h('div', { class: 'sbi-pill' }, markSvg('sbi-mark'), lblEl, h('span', { class: 'sbi-eq' }, h('i'), h('i'), h('i'))),
    h('div', { class: 'sbi-card' }, h('div', { class: 'sbi-top' }, markSvg('sbi-mark'), nameEl, h('span', { class: 'sp' }),
      h('button', { class: 'sbi-x', title: 'Buka chat penuh', onclick: (e) => { e.stopPropagation(); leave(); } }, icon('chat')), h('button', { class: 'sbi-x', title: 'Tutup Standby', onclick: (e) => { e.stopPropagation(); leave(); } }, icon('x'))),
      cv, capEl, tagEl, apBox,
      h('div', { class: 'sbi-act' }, h('button', { class: 'btn', onclick: (e) => { e.stopPropagation(); micAction(); } }, icon('mic'), 'Bicara'), h('button', { class: 'btn', title: 'Bisukan / bunyikan mikrofon', onclick: (e) => {
        e.stopPropagation(); cfg.muted = !cfg.muted; save(); eng.applyCfg();
        e.currentTarget.replaceChildren(icon(cfg.muted ? 'micoff' : 'mic'), cfg.muted ? 'Bunyikan' : 'Bisu');
        if (cfg.muted) eng.cancel(); else if (cfg.auto && !isBusy()) eng.listen();
      } }, icon(cfg.muted ? 'micoff' : 'mic'), cfg.muted ? 'Bunyikan' : 'Bisu'), h('button', { class: 'btn', onclick: async (e) => { e.stopPropagation(); await toggleShare(); } }, icon('screen'), 'Layar')))));
  document.body.append(isl);
  const stopWave = wave(cv, () => eng?.state || 'idle');

  // Jendela asli = pulau + ruang transparan (PADX kiri-kanan untuk lekukan telinga, PADB di bawah untuk bayangan); sisi atas menempel tepi layar. Membesar: jendela dibesarkan dulu lalu pulau beranimasi;
  // mengecil: pulau beranimasi dulu, jendela menyusul.
  const nativePlace = () => {
    const w = open ? 340 : 240, hh = open ? 232 : 34, ww = w + PADX * 2, wh = hh + PADB;
    Object.assign(isl.style, { width: `${w}px`, height: `${hh}px` }); isl.dataset.sub = open ? 'card' : 'dock';
    clearTimeout(sizeT);
    const send = () => { if (ww !== sentW || wh !== sentH) { sentW = ww; sentH = wh; win({ cmd: 'island', w: ww, h: wh }); } };
    if (ww >= sentW && wh >= sentH) send(); else sizeT = setTimeout(send, 380);
  };
  const place = () => {
    if (NATIVE) return nativePlace();
    const vw = innerWidth, vh = innerHeight, M = 10, w = open ? 280 : (pos.edge === 'left' || pos.edge === 'right' ? 40 : 138), hh = open ? 236 : (pos.edge === 'left' || pos.edge === 'right' ? 126 : 40);
    let x, y;
    if (pos.edge === 'top' || pos.edge === 'bottom') { x = Math.max(M, Math.min(vw - w - M, pos.frac * vw - w / 2)); y = pos.edge === 'top' ? M : vh - hh - M; }
    else { y = Math.max(M, Math.min(vh - hh - M, pos.frac * vh - hh / 2)); x = pos.edge === 'left' ? M : vw - w - M; }
    Object.assign(isl.style, { left: `${x}px`, top: `${y}px`, width: `${w}px`, height: `${hh}px` }); isl.dataset.sub = open ? 'card' : 'dock'; isl.dataset.edge = pos.edge;
  };
  const savePos = () => { try { localStorage.setItem(POS_KEY, JSON.stringify(pos)); } catch {} };
  async function toggleShare() {
    if (sharing) { stopMedia(); sharing = false; clearTimeout(shareTimer); } else { try { await startScreen(); sharing = true; shareTimer = setTimeout(() => { stopMedia(); sharing = false; draw(); toast('Berbagi layar berhenti otomatis (10 menit).'); }, 10 * 60e3); } catch { note('Berbagi layar dibatalkan atau tidak didukung.', true); } }
    draw();
  }
  function draw() { isl.classList.toggle('sharing', sharing); isl.dataset.st = curState; lblEl.textContent = sharing ? 'Layar dibagikan' : ({ listen: 'Mendengarkan', think: 'Berpikir…', speak: 'Berbicara' }[curState] || 'NeVa'); capEl.dataset.err = ''; tagEl.textContent = tagText().t; place(); }
  // gestur: klik buka/tutup · tahan = bagikan layar · seret = pindah
  let pd = null, holdT = 0;
  isl.addEventListener('pointerdown', (e) => {
    if (e.target.closest('button')) return;
    pd = { x: e.clientX, y: e.clientY, moved: false, held: false }; isl.setPointerCapture(e.pointerId);
    holdT = setTimeout(() => { if (pd && !pd.moved) { pd.held = true; toggleShare(); } }, 650);
  });
  isl.addEventListener('pointermove', (e) => {
    if (!pd || NATIVE) return; if (!pd.moved && Math.hypot(e.clientX - pd.x, e.clientY - pd.y) > 9) { pd.moved = true; clearTimeout(holdT); isl.classList.add('drag'); }
    if (pd.moved) { isl.style.transition = 'none'; isl.style.left = `${e.clientX - isl.offsetWidth / 2}px`; isl.style.top = `${e.clientY - isl.offsetHeight / 2}px`; }
  });
  isl.addEventListener('pointerup', (e) => {
    clearTimeout(holdT); const p = pd; pd = null; isl.classList.remove('drag'); isl.style.transition = '';
    if (!p) return;
    if (p.moved) { const vw = innerWidth, vh = innerHeight, dl = e.clientX, dr = vw - e.clientX, dt = e.clientY, db = vh - e.clientY, m = Math.min(dl, dr, dt, db); pos.edge = m === dt ? 'top' : m === db ? 'bottom' : m === dl ? 'left' : 'right'; pos.frac = pos.edge === 'top' || pos.edge === 'bottom' ? e.clientX / vw : e.clientY / vh; savePos(); place(); return; }
    if (p.held) return;
    open = !open; tucked = !open; autoOpened = false; clearTimeout(closeT); place();
  });
  const onResize = () => place(); addEventListener('resize', onResize);
  const key = (e) => { if (e.key === 'Escape' && open) { open = false; tucked = true; place(); } };
  document.addEventListener('keydown', key);
  let noteT = 0;
  function state(s) { curState = s; draw(); if (s === 'listen' && !open && !tucked) { open = true; autoOpened = true; place(); } clearTimeout(closeT); if (NATIVE && s === 'idle' && autoOpened && open) closeT = setTimeout(() => { if (curState === 'idle' && autoOpened && !apBox.children.length) { open = false; autoOpened = false; place(); } }, 6000); if (Date.now() > noteT) capEl.textContent = s === 'idle' ? (sharing ? 'Layar dibagikan · bicara saja' : 'Standby') : s === 'listen' ? 'Mendengarkan…' : s === 'think' ? 'Berpikir…' : 'Berbicara…'; }
  function caption(t, kind) { if (!t) return; if (kind === 'user') capEl.textContent = t; else if (kind === 'ai') capEl.textContent = t; else capEl.textContent = t; }
  function note(m, err) { noteT = Date.now() + 5000; capEl.textContent = m; capEl.classList.toggle('err', !!err); setTimeout(() => capEl.classList.remove('err'), 5100); }
  function approval(ev) { apBox.replaceChildren(...(ev ? [approvalCard(ev)] : [])); if (ev && !open) { open = true; autoOpened = true; place(); } }
  place(); draw();
  return { state, caption, note, tag: draw, sync: draw, approval, metrics() {}, destroy() { stopWave(); clearTimeout(holdT); clearTimeout(shareTimer); clearTimeout(closeT); clearTimeout(sizeT); sharing = false; removeEventListener('resize', onResize); document.removeEventListener('keydown', key); isl.remove(); } };
}
