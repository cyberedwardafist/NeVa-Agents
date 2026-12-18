// Model → Gambar & video (didesain ulang): mesin, kemampuan (gambar/video), model terpasang, tambah model.
import { h, icon, toast, bytes, confirmBox } from './util.js';
import { get, post, del } from './api.js';
import { pickPath, openAddModel, refresh } from './models.js';

const MARK = { wait: '○', run: '◌', ok: '✓', err: '✕' };
const HF = 'https://huggingface.co/Comfy-Org/Wan_2.1_ComfyUI_repackaged/resolve/main/split_files';
// Paket video: tiga berkas yang dicari otomatis oleh workflow video bawaan (Wan 2.1 teks→video, 1.3B).
const PACK = [
  { type: 'diffusion_models', label: 'Model Wan 2.1 (1.3B)', url: `${HF}/diffusion_models/wan2.1_t2v_1.3B_fp16.safetensors` },
  { type: 'text_encoders', label: 'Encoder teks umt5', url: `${HF}/text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors` },
  { type: 'vae', label: 'VAE Wan', url: `${HF}/vae/wan_2.1_vae.safetensors` },
];
const HINT = {
  checkpoints: 'SD 1.5, SDXL — langsung dipakai untuk gambar.',
  diffusion_models: 'Wan (video), Flux — Wan dipakai otomatis untuk video.',
  text_encoders: 'umt5 untuk Wan, T5/CLIP untuk Flux.',
  vae: 'VAE pasangan model (mis. wan_2.1_vae).',
  loras: 'Penyetel gaya; hanya lewat workflow milikmu.',
};
const base = (u) => decodeURIComponent(u.split('?')[0].split('/').pop());

export function mountImageModels(box) {
  let st = null, timer = 0, alive = true, last = '', typ = 'checkpoints', src = 'url', pack = null;
  const mediaEl = h('section', { class: 'gm-card' }), engineEl = h('section', { class: 'gm-hero' }), capsEl = h('div', { class: 'gm-caps' }), listEl = h('section'), addEl = h('section', { class: 'gm-card' }), prefEl = h('section', { class: 'gm-card' }), xferEl = h('div');
  const url = h('input', { class: 'inp mono', placeholder: 'https://huggingface.co/…/resolve/main/model.safetensors', 'aria-label': 'Tautan model' });

  const act = async (name, body = {}) => {
    try { apply(await post(`/api/comfy/${name}`, body)); return true; }
    catch (e) { toast(e.message, 'err'); return false; }
  };
  const btn = (label, ic, on, cls = '') => h('button', { class: `btn sm ${cls}`, onclick: async (e) => { const b = e.currentTarget; b.disabled = true; try { await on(); } finally { b.disabled = false; } } }, icon(ic), label);
  const files = (t) => (st?.models || []).filter((m) => m.type === t);
  const has = (t, re) => files(t).find((m) => re.test(m.name));

  // ---- Model gambar & video (mesin bawaan NeVa, Ollama, atau API) ----
  const VIA = { sdcpp: 'Bawaan NeVa', ollama: 'Ollama', api: 'API' };
  async function drawMedia() {
    let r;
    try { r = await get('/api/media/models'); } catch (e) { mediaEl.replaceChildren(h('div', { class: 'callout err' }, e.message)); return; }
    if (!alive) return;
    const del1 = async (m) => { if (await confirmBox('Hapus model?', `${m.name} dihapus dari daftar. Berkas modelnya di komputer tidak ikut dihapus.`)) { try { await del(`/api/media/models/${m.id}`); await refresh(); await drawMedia(); } catch (e) { toast(e.message, 'err'); } } };
    mediaEl.replaceChildren(
      h('div', { class: 'gm-head' }, h('div', { class: 'grow' }, h('h2', {}, 'Model gambar & video'), h('p', {}, r.installed ? 'Mesin bawaan NeVa (stable-diffusion.cpp) terpasang. Pilih modelnya di daftar model chat, lalu tulis permintaanmu.' : 'Mesin bawaan NeVa (stable-diffusion.cpp) belum terpasang; model lewat Ollama atau API tetap bisa dipakai.')),
        h('div', { class: 'inline' }, btn('Tambah model', 'plus', async () => { openAddModel({ startKind: 'image', onAdded: drawMedia }); }, 'pri'))),
      r.models.length ? r.models.map((m) => h('div', { class: 'li' }, icon('box'), h('div', { class: 'grow' }, h('b', {}, m.name), h('span', {}, `${m.kind === 'video' ? 'Video' : 'Gambar'} · ${VIA[m.via] || VIA.sdcpp}${m.modelName ? ` · ${m.modelName}` : m.preset ? ` · ${m.preset}` : ''}`)),
        h('button', { class: 'btn sm ico', title: 'Hapus', 'aria-label': `Hapus ${m.name}`, onclick: () => del1(m) }, icon('trash')))) : h('p', { class: 'muted' }, 'Belum ada model gambar atau video. Tambahkan lewat tombol di atas: pilih jenis Gambar atau Video, lalu mesinnya.'));
  }

  // ---- Mesin ----
  function drawEngine() {
    const i = st.install, busy = i.state === 'running';
    const dot = busy ? 'run' : st.running ? 'ok' : st.installed ? 'idle' : 'off';
    const label = busy ? 'Sedang dipasang…' : st.running ? 'Berjalan' : st.starting ? 'Menyalakan…' : st.installed ? 'Siap — menyala otomatis saat dipakai' : 'Belum dipasang';
    const buttons = busy ? [btn('Batalkan', 'x', () => act('cancel'))]
      : st.installed ? [
        st.running ? btn('Matikan (kosongkan VRAM)', 'x', () => act('stop')) : btn('Nyalakan', 'bolt', () => act('start'), 'pri'),
        btn('Hapus mesin', 'trash', async () => { if (await confirmBox('Hapus ComfyUI?', 'Kode dan lingkungan Python dihapus. Model gambarmu tetap disimpan.')) await act('uninstall'); }),
      ] : [btn('Pasang ComfyUI', 'download', () => act('install'), 'pri')];
    engineEl.replaceChildren(
      h('div', { class: 'gm-head' }, h('span', { class: `gm-dot ${dot}` }), h('div', { class: 'grow' }, h('h2', {}, 'ComfyUI (lanjutan)'), h('p', {}, `Mesin berbasis workflow. ${label}`)), h('div', { class: 'inline' }, buttons)),
      h('code', { class: 'mono gm-dir' }, st.dir),
      st.outsideApp ? h('div', { class: 'callout warn' }, 'Lokasi ini di luar folder NeVa. Ubah folder “Mesin & alat” di Pengaturan → Penyimpanan bila semuanya mau di dalam NeVa.') : null,
      !st.installed && !busy ? h('p', { class: 'hl' }, `Perlu unduhan besar: sekitar 9 GB (GPU NVIDIA) atau 4 GB (CPU), di luar model.${st.free ? ` Ruang kosong sekarang ${bytes(st.free)}.` : ''}`) : null,
      busy || i.state === 'error' ? h('ul', { class: 'imm-steps' }, i.steps.map((s) => h('li', { class: s.state }, h('span', { 'aria-hidden': 'true' }, MARK[s.state]), h('b', {}, s.label), s.detail ? h('small', {}, s.detail) : null))) : null,
      i.error ? h('div', { class: 'callout err' }, i.error) : null);
  }

  // ---- Kemampuan: apa yang sudah bisa dibuat ----
  const req = (ok, text) => h('li', { class: ok ? 'ok' : 'no' }, h('span', { 'aria-hidden': 'true' }, ok ? '✓' : '✕'), text);
  function drawCaps() {
    const ck = files('checkpoints'), cur = st.checkpoint || ck[0]?.name;
    const u = has('diffusion_models', /wan/i), t = has('text_encoders', /umt5/i), v = has('vae', /wan/i);
    const vidOk = !!(u && t && v), done = PACK.filter((p) => files(p.type).some((m) => m.name === base(p.url))).length;
    const badge = (ok, yes, no) => h('span', { class: `gm-badge ${ok ? 'ok' : 'no'}` }, ok ? yes : no);
    const packBtn = pack ? h('div', { class: 'gm-pack' }, h('b', {}, `Memasang ${pack.i + 1}/${pack.n}: ${pack.label}`), h('span', {}, 'Boleh pindah halaman; unduhan jalan terus.'))
      : !vidOk ? btn('Pasang paket video (± 10 GB)', 'download', runPack, 'pri') : null;
    capsEl.replaceChildren(
      h('article', { class: 'gm-card' }, h('div', { class: 'gm-head' }, h('h3', {}, 'Gambar'), badge(!!ck.length, 'Siap', 'Perlu model')),
        h('ul', { class: 'gm-req' }, req(!!ck.length, ck.length ? `Checkpoint dipakai: ${cur}` : 'Belum ada checkpoint (SD 1.5 / SDXL)')),
        ck.length ? null : h('p', { class: 'hl' }, 'Tambahkan satu checkpoint di bawah, lalu minta gambar lewat chat.')),
      h('article', { class: 'gm-card' }, h('div', { class: 'gm-head' }, h('h3', {}, 'Video'), badge(vidOk, 'Siap', `${done}/3 berkas`)),
        h('ul', { class: 'gm-req' }, req(!!u, u ? `Model: ${u.name}` : 'Model Wan 2.1 teks→video'), req(!!t, t ? `Encoder: ${t.name}` : 'Encoder teks umt5'), req(!!v, v ? `VAE: ${v.name}` : 'VAE Wan 2.1')),
        packBtn, vidOk ? null : h('p', { class: 'hl' }, 'Wan 1.3B butuh VRAM sekitar 8 GB. Video lain lewat workflow milikmu.')));
  }
  async function runPack() {
    for (let i = 0; i < PACK.length && alive; i++) {
      const p = PACK[i];
      if (files(p.type).some((m) => m.name === base(p.url))) continue;
      pack = { i, n: PACK.length, label: p.label }; last = ''; drawCaps();
      if (!await act('add-url', { url: p.url, type: p.type })) break;
      await new Promise((r) => setTimeout(r, 1200));
      let tr;
      while (alive) { const s = await get('/api/comfy'); apply(s); tr = s.transfer; if (tr.state !== 'running') break; await new Promise((r) => setTimeout(r, 1500)); }
      if (tr?.state === 'error') break;
    }
    pack = null; last = ''; if (st) apply(st);
  }

  // ---- Model terpasang, dikelompokkan per jenis ----
  function drawList() {
    const names = Object.fromEntries(st.types), cur = st.checkpoint || files('checkpoints')[0]?.name;
    const groups = st.types.map(([t]) => [t, files(t)]).filter(([, a]) => a.length);
    listEl.replaceChildren(h('h2', { class: 'gm-h' }, 'Model terpasang', h('span', { class: 'cnt' }, st.models.length)),
      groups.length ? groups.map(([t, arr]) => h('div', { class: 'gm-card gm-group' }, h('h4', {}, names[t]),
        arr.map((m) => h('div', { class: 'li' }, icon('box'), h('div', { class: 'grow' }, h('b', {}, m.name), h('span', {}, bytes(m.size))),
          t === 'checkpoints' ? (m.name === cur ? h('span', { class: 'imm-used' }, 'Dipakai') : btn('Pakai', 'check', () => act('config', { checkpoint: m.name }))) : null,
          h('button', { class: 'btn sm ico', title: 'Hapus', 'aria-label': `Hapus ${m.name}`, onclick: async () => { if (await confirmBox('Hapus model?', `${m.name} akan dihapus dari disk.`)) await act('remove', { type: m.type, name: m.name }); } }, icon('trash')))))) : h('p', { class: 'muted' }, 'Belum ada model.'));
  }

  // ---- Tambah model ----
  const fromDisk = (move) => pickPath('', async (path) => { if (await act('add-file', { path, type: typ, move })) toast(move ? 'Model dipindahkan ke NeVa' : 'Model disalin ke NeVa', 'ok'); }, { title: 'Pilih berkas model gambar', ext: 'safetensors,ckpt,pt,pth' });
  function drawAdd() {
    addEl.replaceChildren(h('h3', {}, 'Tambah model manual'),
      h('div', { class: 'gm-chips' }, (st?.types || []).map(([t, l]) => h('button', { type: 'button', class: t === typ ? 'on' : '', onclick: () => { typ = t; drawAdd(); } }, l.split(' (')[0]))),
      h('p', { class: 'hl' }, HINT[typ] || ''),
      h('div', { class: 'gm-seg' }, [['url', 'Dari tautan'], ['disk', 'Dari komputer']].map(([k, l]) => h('button', { type: 'button', class: src === k ? 'on' : '', onclick: () => { src = k; drawAdd(); } }, l))),
      src === 'url'
        ? h('div', { class: 'inline' }, url, btn('Unduh', 'download', async () => { if (url.value.trim() && await act('add-url', { url: url.value.trim(), type: typ })) url.value = ''; }, 'pri'))
        : h('div', { class: 'inline' }, btn('Pindahkan ke NeVa', 'folder', () => fromDisk(true)), btn('Salin ke NeVa', 'folder', () => fromDisk(false)), h('span', { class: 'hl' }, 'Disk penuh? Pakai “Pindahkan” supaya tidak ada dua salinan.')),
      xferEl);
  }
  function drawTransfer() {
    const t = st.transfer;
    if (t.state === 'running') {
      const pct = t.total ? Math.min(100, (t.done / t.total) * 100) : 0;
      xferEl.replaceChildren(h('div', { class: 'imm-dl' }, h('b', {}, t.name), h('div', { class: `bar ${t.total ? '' : 'indet'}` }, h('i', { style: { width: `${pct}%` } })), h('span', {}, t.total ? `${bytes(t.done)} / ${bytes(t.total)} · ${Math.round(pct)}%` : bytes(t.done)), btn('Batalkan', 'x', () => act('cancel-transfer'))));
    } else xferEl.replaceChildren(...(t.state === 'error' ? [h('div', { class: 'callout err' }, `${t.name}: ${t.error}`)] : []));
  }

  // ---- Ukuran bawaan ----
  function drawPref() {
    prefEl.replaceChildren(h('h3', {}, 'Ukuran gambar bawaan'), h('div', { class: 'gm-seg' }, [[0, 'Ikuti permintaan'], [512, '512'], [768, '768'], [1024, '1024']].map(([v, l]) => h('button', { type: 'button', class: st.size === v ? 'on' : '', onclick: () => act('config', { size: v }) }, l))),
      h('p', { class: 'hl' }, '512 untuk SD 1.5 / VRAM kecil, 1024 untuk SDXL. Video memakai 832×480 kecuali kamu minta lain.'));
  }

  box.replaceChildren(h('div', { class: 'gm' }, mediaEl, engineEl, capsEl, listEl, addEl, prefEl));
  drawMedia();
  drawAdd();

  function apply(next) {
    if (!alive) return;
    st = next;
    const key = JSON.stringify([st.installed, st.running, st.starting, st.install, st.dir, st.models, st.checkpoint, st.size, !!pack]);
    if (key !== last) { last = key; drawEngine(); drawCaps(); drawList(); drawPref(); if (!addEl.querySelector('.gm-chips button')) drawAdd(); }
    drawTransfer();
  }
  const poll = async () => {
    try { apply(await get('/api/comfy')); } catch (e) { engineEl.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
    if (alive) timer = setTimeout(poll, st?.install.state === 'running' || st?.transfer.state === 'running' ? 1000 : 4000);
  };
  poll();
  return () => { alive = false; clearTimeout(timer); };
}
