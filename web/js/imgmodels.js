// Model → Gambar & video (dirombak): mesin dipasang otomatis, model gambar/video bebas ditambah sebanyak yang kamu mau,
// satu per jenis dipilih (seperti model chat). Tidak ada paket model bawaan dan tidak ada syarat "perlu checkpoint".
// ComfyUI (mesin workflow) tinggal di bagian "Lanjutan" di bawah, terpisah dari jalur gambar/video biasa.
import { h, icon, toast, bytes, confirmBox } from './util.js';
import { get, post, put, del } from './api.js';
import { pickPath, openAddModel, refresh } from './models.js';

const VIA = { sdcpp: 'Bawaan NeVa', comfy: 'ComfyUI', ollama: 'Ollama', api: 'API' };
const KIND = [
  { id: 'image', title: 'Gambar', ic: 'image', empty: 'Belum ada model gambar.', hint: 'SD 1.5, SDXL, Flux, Qwen-Image, Z-Image, atau model apa pun yang kamu punya.' },
  { id: 'video', title: 'Video', ic: 'play', empty: 'Belum ada model video.', hint: 'Wan 2.1 / 2.2 atau model video lain yang kamu punya.' },
];

export function mountImageModels(box) {
  let alive = true, timer = 0, state = null, presets = {}, autoTried = false, comfyOff = null;
  const engineEl = h('section', { class: 'gm-hero gmx-engine' });
  const colsEl = h('div', { class: 'gmx-cols' });
  const askEl = h('section', { class: 'gm-card gmx-ask' });
  const advEl = h('details', { class: 'gm-card gmx-adv' });
  const advBody = h('div', { class: 'gmx-adv-body' });

  const btn = (label, ic, on, cls = '') => h('button', { type: 'button', class: `btn sm ${cls}`, onclick: async (e) => { const b = e.currentTarget; b.disabled = true; try { await on(); } finally { b.disabled = false; } } }, ic ? icon(ic) : null, label);
  const fail = (e) => toast(e.message, 'err');

  // ---------------------------------------------------------------- mesin (otomatis)
  function drawEngine() {
    const e = state.engine || {};
    const mode = state.installed ? 'ok' : e.running ? 'run' : e.error ? 'err' : 'wait';
    const text = {
      ok: `Terpasang. Menyala sendiri saat kamu meminta gambar atau video. ComfyUI: ${state.comfy?.installed ? 'siap' : 'dipasang otomatis saat kamu menambah model ComfyUI'}.`,
      run: `Sedang dipasang otomatis${e.detail ? ` — ${e.detail}` : '…'}`,
      err: `Pemasangan otomatis gagal: ${e.error}`,
      wait: 'Belum terpasang. NeVa memasangnya otomatis (± 50 MB).',
    }[mode];
    engineEl.replaceChildren(
      h('span', { class: `gm-dot ${mode === 'ok' ? 'ok' : mode === 'run' || mode === 'wait' ? 'run' : 'off'}`, 'aria-hidden': 'true' }),
      h('div', { class: 'grow' }, h('h2', {}, 'Mesin gambar & video'), h('p', {}, text)),
      mode === 'err' ? btn('Coba lagi', 'bolt', installEngine, 'pri') : null);
  }
  async function installEngine() {
    try { await post('/api/media/engine'); await load(); } catch (e) { fail(e); }
  }

  // ---------------------------------------------------------------- model per jenis
  const meta = (m) => `${VIA[m.via] || VIA.sdcpp}${m.comfyName ? ` · ${m.comfyName}` : m.modelName ? ` · ${m.modelName}` : m.preset && presets[m.preset] ? ` · ${presets[m.preset]}` : ''}`;
  async function choose(kind, m) {
    try { await put('/api/media/active', { kind, id: m.id }); await load(); } catch (e) { fail(e); }
  }
  async function remove(m) {
    if (!await confirmBox('Hapus model?', `${m.name} dihapus dari daftar. Berkas modelnya di komputer tidak ikut dihapus.`)) return;
    try { await del(`/api/media/models/${m.id}`); await refresh(); await load(); } catch (e) { fail(e); }
  }
  function row(kind, m) {
    const on = state.active[kind] === m.id;
    return h('div', { class: `gmx-model${on ? ' on' : ''}` },
      h('button', { type: 'button', class: 'gmx-radio', role: 'radio', 'aria-checked': String(on), 'aria-label': `${on ? 'Dipakai' : 'Pakai'} ${m.name}`, onclick: () => !on && choose(kind, m) }, h('i')),
      h('div', { class: 'grow' }, h('b', {}, m.name), h('span', { class: 'meta' }, meta(m))),
      on ? h('span', { class: 'gmx-used' }, 'Dipakai') : h('button', { type: 'button', class: 'btn sm', onclick: () => choose(kind, m) }, 'Pakai'),
      h('button', { type: 'button', class: 'btn sm ico', title: 'Hapus', 'aria-label': `Hapus ${m.name}`, onclick: () => remove(m) }, icon('trash')));
  }
  const add = (kind) => openAddModel({ startKind: kind, onAdded: load });
  function drawCols() {
    colsEl.replaceChildren(...KIND.map((k) => {
      const list = state.models.filter((m) => (m.kind === 'video' ? 'video' : 'image') === k.id);
      return h('section', { class: 'gm-card gmx-col' },
        h('div', { class: 'gmx-col-head' }, h('h3', {}, icon(k.ic), k.title, list.length ? h('span', { class: 'cnt' }, list.length) : null), h('span', { class: 'grow' }),
          list.length ? btn('Tambah model', 'plus', async () => add(k.id)) : null),
        list.length
          ? h('div', { class: 'gmx-list', role: 'radiogroup', 'aria-label': `Model ${k.title.toLowerCase()} yang dipakai` }, list.map((m) => row(k.id, m)))
          : h('div', { class: 'gmx-empty' }, h('b', {}, k.empty), h('span', {}, k.hint), btn(`Tambah model ${k.title.toLowerCase()}`, 'plus', async () => add(k.id), 'pri')),
        list.length > 1 ? h('p', { class: 'hl' }, 'Yang bertanda “Dipakai” dipilih NeVa saat kamu minta lewat chat. Model lain tetap bisa dipilih kapan saja.') : null);
    }));
  }

  // ---------------------------------------------------------------- perilaku di chat
  function drawAsk() {
    const img = state.models.find((m) => m.id === state.active.image);
    const opt = (val, title, text) => h('button', { type: 'button', class: `gmx-choice${state.ask === val ? ' on' : ''}`, role: 'radio', 'aria-checked': String(state.ask === val),
      onclick: async () => { if (state.ask === val) return; try { await put('/api/media/config', { ask: val }); await load(); } catch (e) { fail(e); } } },
      h('b', {}, title), h('span', {}, text));
    askEl.replaceChildren(
      h('div', {}, h('h3', {}, 'Saat kamu meminta gambar atau video di chat'), h('p', { class: 'hl' }, 'NeVa sudah tahu model mana yang ada. Kamu tidak perlu mengatur apa-apa di tiap chat.')),
      h('div', { class: 'gmx-choices', role: 'radiogroup', 'aria-label': 'Cara memilih model' },
        opt(true, 'Tanya aku dulu', 'Kartu pilihan muncul untuk memilih model gambar/video yang sudah kamu tambah. Bila model chat-mu sendiri bisa membuat gambar (mis. gpt-image-1), ia ikut jadi pilihan. Model teks seperti Gemma tidak pernah ditawarkan.'),
        opt(false, 'Langsung pakai yang terpilih', 'Tanpa pertanyaan. Model yang bertanda “Dipakai” di atas yang bekerja.')),
      state.ask ? h('div', { class: 'gmx-sample', 'aria-label': 'Contoh kartu pilihan' },
        h('div', { class: 'q' }, 'Contoh: “buatkan gambar kucing astronot”'),
        h('div', { class: 'opts' }, h('span', { class: 'o' }, icon('image'), 'Model gambar lain yang kamu tambah'), h('span', { class: 'o on' }, icon('image'), img ? img.name : 'Model gambar terpilih', img ? h('em', {}, 'terpilih') : null))) : null);
  }

  // ---------------------------------------------------------------- lanjutan: ComfyUI
  advEl.append(h('summary', {}, icon('sliders'), 'Lanjutan: mesin ComfyUI dan berkasnya'), advBody);
  advEl.addEventListener('toggle', () => { if (advEl.open && !comfyOff) comfyOff = mountComfy(advBody, () => alive); });

  // ---------------------------------------------------------------- muat & ulang
  async function load() {
    let r;
    try { r = await get('/api/media/models'); } catch (e) { if (alive) engineEl.replaceChildren(h('div', { class: 'callout err' }, e.message)); schedule(); return; }
    if (!alive) return;
    state = { ...r, models: r.models || [], active: r.active || {} };
    drawEngine(); drawCols(); drawAsk();
    // Mesin belum ada: pasang sendiri sekali saat halaman dibuka (instalasi/pembaruan biasanya sudah memasangnya).
    if (!state.installed && !autoTried && !state.engine?.running && !state.engine?.error) { autoTried = true; installEngine(); return; }
    schedule();
  }
  function schedule() {
    clearTimeout(timer);
    if (alive && state && !state.installed) timer = setTimeout(load, 2000);
  }

  box.replaceChildren(h('div', { class: 'gm' }, engineEl, colsEl, askEl, advEl));
  get('/api/media/presets').then((p) => { presets = Object.fromEntries((p.presets || []).map((x) => [x.id, x.label])); if (state) drawCols(); }).catch(() => {});
  load();
  return () => { alive = false; clearTimeout(timer); comfyOff?.(); };
}

// ====================================================================================================
// Lanjutan: ComfyUI. Hanya untuk workflow buatan sendiri; gambar/video biasa tidak memerlukannya.
const HINT = {
  checkpoints: 'SD 1.5, SDXL — dipakai workflow ComfyUI-mu.',
  diffusion_models: 'Wan, Flux — dipakai workflow ComfyUI-mu.',
  text_encoders: 'umt5 untuk Wan, T5/CLIP untuk Flux.',
  vae: 'VAE pasangan model.',
  loras: 'Penyetel gaya; hanya lewat workflow milikmu.',
};
const MARK = { wait: '○', run: '◌', ok: '✓', err: '✕' };

function mountComfy(box, isAlive) {
  let st = null, timer = 0, alive = true, last = '', typ = 'checkpoints', src = 'url';
  const engineEl = h('section', { class: 'gmx-sub' }), listEl = h('section', { class: 'gmx-sub' }), addEl = h('section', { class: 'gmx-sub' }), xferEl = h('div');
  const url = h('input', { class: 'inp mono', placeholder: 'https://huggingface.co/…/resolve/main/model.safetensors', 'aria-label': 'Tautan model' });
  const act = async (name, body = {}) => {
    try { apply(await post(`/api/comfy/${name}`, body)); return true; } catch (e) { toast(e.message, 'err'); return false; }
  };
  const btn = (label, ic, on, cls = '') => h('button', { type: 'button', class: `btn sm ${cls}`, onclick: async (e) => { const b = e.currentTarget; b.disabled = true; try { await on(); } finally { b.disabled = false; } } }, icon(ic), label);
  const files = (t) => (st?.models || []).filter((m) => m.type === t);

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
      h('div', { class: 'gm-head' }, h('span', { class: `gm-dot ${dot}` }), h('div', { class: 'grow' }, h('h4', {}, 'Mesin ComfyUI'), h('p', {}, label)), h('div', { class: 'inline' }, buttons)),
      h('code', { class: 'mono gm-dir' }, st.dir),
      !st.installed && !busy ? h('p', { class: 'hl' }, `Unduhan besar: sekitar 9 GB (GPU NVIDIA) atau 4 GB (CPU), di luar model.${st.free ? ` Ruang kosong sekarang ${bytes(st.free)}.` : ''}`) : null,
      busy || i.state === 'error' ? h('ul', { class: 'imm-steps' }, i.steps.map((s) => h('li', { class: s.state }, h('span', { 'aria-hidden': 'true' }, MARK[s.state]), h('b', {}, s.label), s.detail ? h('small', {}, s.detail) : null))) : null,
      i.error ? h('div', { class: 'callout err' }, i.error) : null);
  }
  function drawList() {
    const names = Object.fromEntries(st.types), cur = st.checkpoint || files('checkpoints')[0]?.name;
    const groups = st.types.map(([t]) => [t, files(t)]).filter(([, a]) => a.length);
    listEl.replaceChildren(h('h4', {}, 'Berkas model ComfyUI', h('span', { class: 'cnt' }, st.models.length)),
      groups.length ? groups.map(([t, arr]) => h('div', { class: 'gm-group' }, h('h4', {}, names[t]),
        arr.map((m) => h('div', { class: 'li' }, icon('box'), h('div', { class: 'grow' }, h('b', {}, m.name), h('span', {}, bytes(m.size))),
          t === 'checkpoints' ? (m.name === cur ? h('span', { class: 'gmx-used' }, 'Dipakai') : btn('Pakai', 'check', () => act('config', { checkpoint: m.name }))) : null,
          h('button', { type: 'button', class: 'btn sm ico', title: 'Hapus', 'aria-label': `Hapus ${m.name}`, onclick: async () => { if (await confirmBox('Hapus model?', `${m.name} akan dihapus dari disk.`)) await act('remove', { type: m.type, name: m.name }); } }, icon('trash')))))) : h('p', { class: 'muted' }, 'Belum ada berkas.'));
  }
  const fromDisk = (move) => pickPath('', async (path) => { if (await act('add-file', { path, type: typ, move })) toast(move ? 'Berkas dipindahkan ke NeVa' : 'Berkas disalin ke NeVa', 'ok'); }, { title: 'Pilih berkas model', ext: 'safetensors,ckpt,pt,pth' });
  function drawAdd() {
    addEl.replaceChildren(h('h4', {}, 'Tambah berkas untuk ComfyUI'),
      h('div', { class: 'gm-chips' }, (st?.types || []).map(([t, l]) => h('button', { type: 'button', class: t === typ ? 'on' : '', onclick: () => { typ = t; drawAdd(); } }, l.split(' (')[0]))),
      h('p', { class: 'hl' }, HINT[typ] || ''),
      h('div', { class: 'gm-seg' }, [['url', 'Dari tautan'], ['disk', 'Dari komputer']].map(([k, l]) => h('button', { type: 'button', class: src === k ? 'on' : '', onclick: () => { src = k; drawAdd(); } }, l))),
      src === 'url'
        ? h('div', { class: 'inline' }, url, btn('Unduh', 'download', async () => { if (url.value.trim() && await act('add-url', { url: url.value.trim(), type: typ })) url.value = ''; }, 'pri'))
        : h('div', { class: 'inline' }, btn('Pindahkan ke NeVa', 'folder', () => fromDisk(true)), btn('Salin ke NeVa', 'folder', () => fromDisk(false))),
      xferEl);
  }
  function drawTransfer() {
    const t = st.transfer;
    if (t.state === 'running') {
      const pct = t.total ? Math.min(100, (t.done / t.total) * 100) : 0;
      xferEl.replaceChildren(h('div', { class: 'imm-dl' }, h('b', {}, t.name), h('div', { class: `bar ${t.total ? '' : 'indet'}` }, h('i', { style: { width: `${pct}%` } })), h('span', {}, t.total ? `${bytes(t.done)} / ${bytes(t.total)} · ${Math.round(pct)}%` : bytes(t.done)), btn('Batalkan', 'x', () => act('cancel-transfer'))));
    } else xferEl.replaceChildren(...(t.state === 'error' ? [h('div', { class: 'callout err' }, `${t.name}: ${t.error}`)] : []));
  }
  box.replaceChildren(h('p', { class: 'hl' }, 'Model ComfyUI ditambahkan lewat tombol Tambah model di kolom Gambar atau Video (pilih mesin “ComfyUI”). Di sini hanya untuk mengelola mesin dan berkas ComfyUI secara langsung, atau bila kamu memakai workflow sendiri (Pengaturan → Konektor).'), engineEl, listEl, addEl);
  drawAdd();
  function apply(next) {
    if (!alive) return;
    st = next;
    const key = JSON.stringify([st.installed, st.running, st.starting, st.install, st.dir, st.models, st.checkpoint]);
    if (key !== last) { last = key; drawEngine(); drawList(); if (!addEl.querySelector('.gm-chips button')) drawAdd(); }
    drawTransfer();
  }
  const poll = async () => {
    try { apply(await get('/api/comfy')); } catch (e) { engineEl.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
    if (alive && isAlive()) timer = setTimeout(poll, st?.install.state === 'running' || st?.transfer.state === 'running' ? 1000 : 4000);
  };
  poll();
  return () => { alive = false; clearTimeout(timer); };
}
