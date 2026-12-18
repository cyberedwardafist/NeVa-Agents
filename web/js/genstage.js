// Kartu "sedang membuat gambar/video" di chat, lalu berubah jadi hasilnya.
import { h, icon } from './util.js';

const VIDEO_RE = /\.(mp4|webm)$/i;
const PIC_RE = /\.(png|jpe?g|gif|webp|bmp|svg)$/i;
const MCP_GEN = /(generate|create|make|render)_?(an?_)?(image|video)|(image|video)_?generat|(text|txt|image|img)_?(to|2)_?(image|img|video)/i;

/** 'image' | 'video' bila pemanggilan tool ini membuat media, selain itu null. */
export function mediaKind(name, args = {}) {
  if (name === 'comfyui_generate') return args?.kind === 'video' ? 'video' : 'image';
  if (name === 'sdcpp_generate') return args?.kind === 'video' || Number(args?.frames) > 0 ? 'video' : 'image'; // mesin bawaan NeVa (stable-diffusion.cpp)
  if (!name.startsWith('mcp__')) return null;
  const tool = name.split('__').at(-1).replace(/-/g, '_');
  if (!MCP_GEN.test(tool)) return null;
  return /video/i.test(tool) ? 'video' : 'image';
}

const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** Awan titik yang bergerak; warnanya mengikuti tema. Berhenti sendiri saat kartunya dilepas. */
function paintField(canvas, state) {
  const g = canvas.getContext('2d');
  let last = 0;
  const frame = (now) => {
    if (!state.busy || !canvas.isConnected) return;
    requestAnimationFrame(frame);
    if (now - last < 33) return; // 30 fps cukup: GPU sedang dipakai untuk membuat medianya
    last = now;
    state.tick();
    const w = canvas.clientWidth, hgt = canvas.clientHeight, dpr = Math.min(2, devicePixelRatio || 1);
    if (!w || !hgt) return;
    if (canvas.width !== Math.round(w * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(hgt * dpr); }
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, hgt);
    const css = getComputedStyle(canvas);
    const t = still() || state.waiting ? 1.7 : now / 1000;
    const gap = 14, ox = (w % gap) / 2 + gap / 2, oy = (hgt % gap) / 2 + gap / 2;
    const cx = w * (.5 + .3 * Math.sin(t * .55)), cy = hgt * (.5 + .28 * Math.cos(t * .43));
    const reach = Math.max(w, hgt) * .55;
    for (let y = oy; y < hgt; y += gap) {
      for (let x = ox; x < w; x += gap) {
        const near = Math.max(0, 1 - Math.hypot(x - cx, y - cy) / reach);
        const wave = .5 + .5 * Math.sin(x * .031 + t * 2.1) * Math.cos(y * .027 - t * 1.6);
        const v = near * .7 + wave * .45;
        g.globalAlpha = Math.min(1, .12 + v * v);
        g.fillStyle = css.getPropertyValue(near > .55 ? '--accent' : '--accent2');
        g.beginPath(); g.arc(x, y, .7 + v * 2.3, 0, Math.PI * 2); g.fill();
      }
    }
  };
  requestAnimationFrame(frame);
}

export function createStage(kind, args = {}, { live = true, fileUrl, open }) {
  const word = kind === 'video' ? 'video' : 'gambar';
  const ratio = Math.min(2, Math.max(.5, (Number(args.width) || (kind === 'video' ? 16 : 1)) / (Number(args.height) || (kind === 'video' ? 9 : 1))));
  const canvas = h('canvas', { 'aria-hidden': 'true' });
  const frame = h('div', { class: 'gen-frame', style: { aspectRatio: String(ratio) } }, canvas,
    kind === 'video' ? h('div', { class: 'gen-film', 'aria-hidden': 'true' }, Array.from({ length: 10 }, (_, i) => h('i', { style: { '--i': i } }))) : null);
  const label = h('span', { class: 'gen-label' }), time = h('span', { class: 'gen-time' });
  const el = h('figure', { class: `gen busy ${kind}`, style: { '--ratio': ratio } }, frame,
    h('figcaption', {}, h('div', { class: 'gen-row', role: 'status' }, label, time), args.prompt ? h('div', { class: 'gen-prompt', title: args.prompt }, args.prompt) : null));

  let since = Date.now();
  const state = {
    busy: true, waiting: false,
    tick() {
      const s = Math.floor((Date.now() - since) / 1000);
      const txt = state.waiting ? '' : s < 60 ? `${s} dtk` : `${Math.floor(s / 60)} mnt ${s % 60} dtk`;
      if (time.textContent !== txt) time.textContent = txt;
    },
  };
  label.textContent = `Membuat ${word}…`;
  if (live) paintField(canvas, state);

  const wait = () => { state.waiting = true; el.classList.add('waiting'); label.textContent = 'Menunggu izinmu'; time.textContent = ''; };
  const run = () => { if (!state.waiting) return; state.waiting = false; since = Date.now(); el.classList.remove('waiting'); label.textContent = `Membuat ${word}…`; };

  function finish(status, result = {}) {
    if (!state.busy) return;
    state.busy = false;
    el.classList.remove('busy', 'waiting');
    if (status === 'denied' && /^(Galat: )?Dibatalkan/.test(result.text || '')) status = 'stopped'; // tombol Stop, bukan penolakan izin
    time.textContent = '';
    const paths = [...(result.images || []), ...(result.files || []).map((f) => f.path)].filter((p) => p && (PIC_RE.test(p) || VIDEO_RE.test(p)));
    if (status !== 'done' || !paths.length) {
      // MCP bisa selesai tanpa berkas lokal (mis. hanya mengirim tautan): kartunya dibuang, hasil teks tetap ada di rincian alat.
      if (status === 'done') { el.remove(); return; }
      el.classList.add('failed');
      frame.remove();
      label.textContent = status === 'denied' ? `Pembuatan ${word} ditolak` : status === 'stopped' ? `Pembuatan ${word} dihentikan` : `Gagal membuat ${word}`;
      const why = String(result.text || '').split('\n')[0].slice(0, 200);
      if (why && status === 'error') el.querySelector('figcaption').append(h('div', { class: 'gen-why' }, why));
      return;
    }
    const took = result.ms >= 1000 ? ` dalam ${Math.round(result.ms / 1000)} dtk` : '';
    label.textContent = `${VIDEO_RE.test(paths[0]) ? 'Video' : 'Gambar'} selesai${took}`;
    frame.replaceChildren(...paths.map((p) => (VIDEO_RE.test(p)
      ? h('video', { src: fileUrl(p), controls: true, loop: true, muted: true, autoplay: live && !still(), playsinline: true, preload: 'metadata' })
      : h('img', { src: fileUrl(p), alt: args.prompt || 'gambar hasil', onclick: () => open(p) }))));
    frame.style.aspectRatio = '';
    el.classList.add('ready');
    if (live) el.classList.add('reveal');
    el.querySelector('.gen-row').append(h('a', { class: 'ic-btn', href: `/api/download?path=${encodeURIComponent(paths[0])}`, download: paths[0].split(/[\\/]/).pop(), title: 'Unduh' }, icon('download')));
  }

  return { el, wait, run, finish, get busy() { return state.busy; } };
}
