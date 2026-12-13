// Model → Gambar & video: pasang ComfyUI milik NeVa dan kelola model gambarnya (terpisah dari model chat).
import { h, icon, toast, bytes, confirmBox } from './util.js';
import { get, post } from './api.js';
import { pickPath } from './models.js';

const EXTS = 'safetensors,ckpt,pt,pth';
const MARK = { wait: '○', run: '◌', ok: '✓', err: '✕' };

export function mountImageModels(box) {
  let st = null, timer = 0, alive = true, last = '';
  const engine = h('section', { class: 'card imm' }), list = h('div'), transfer = h('div');
  const type = h('select', { class: 'inp', 'aria-label': 'Jenis model' });
  const url = h('input', { class: 'inp mono', placeholder: 'https://huggingface.co/…/resolve/main/model.safetensors', 'aria-label': 'Tautan model' });
  const size = h('select', { class: 'inp', onchange: () => act('config', { size: Number(size.value) }) },
    [[0, 'Ikuti permintaan (bawaan 1024)'], [512, '512 × 512 (SD 1.5, VRAM kecil)'], [768, '768 × 768'], [1024, '1024 × 1024 (SDXL)']].map(([v, l]) => h('option', { value: v }, l)));

  const act = async (name, body = {}) => {
    try { apply(await post(`/api/comfy/${name}`, body)); return true; }
    catch (e) { toast(e.message, 'err'); return false; }
  };
  const btn = (label, ic, on, cls = '') => h('button', { class: `btn sm ${cls}`, onclick: async (e) => { const b = e.currentTarget; b.disabled = true; try { await on(); } finally { b.disabled = false; } } }, icon(ic), label);
  const fromDisk = (move) => pickPath('', async (path) => { if (await act('add-file', { path, type: type.value, move })) toast(move ? 'Model dipindahkan ke NeVa' : 'Model disalin ke NeVa', 'ok'); }, { title: 'Pilih berkas model gambar', lead: 'Hanya folder dan berkas .safetensors, .ckpt, .pt, .pth yang ditampilkan.', ext: EXTS });

  const add = h('section', { class: 'card imm' },
    h('h2', {}, 'Tambah model gambar'),
    h('div', { class: 'field' }, h('label', {}, 'Jenis'), type, h('span', { class: 'hl' }, 'SD 1.5 dan SDXL = Checkpoint. Jenis lain (LoRA, VAE, difusi, text encoder) hanya terpakai lewat workflow milikmu.')),
    h('div', { class: 'field' }, h('label', {}, 'Dari tautan (.safetensors)'), h('div', { class: 'inline' }, url, btn('Unduh', 'download', async () => { if (url.value.trim() && await act('add-url', { url: url.value.trim(), type: type.value })) url.value = ''; }, 'pri'))),
    h('div', { class: 'field' }, h('label', {}, 'Dari berkas di komputer'), h('div', { class: 'inline' }, btn('Pindahkan ke NeVa', 'folder', () => fromDisk(true)), btn('Salin ke NeVa', 'folder', () => fromDisk(false))), h('span', { class: 'hl' }, 'Disk penuh? Pakai “Pindahkan” supaya tidak ada dua salinan.')),
    transfer);

  box.replaceChildren(engine, add, list, h('section', { class: 'card imm' }, h('div', { class: 'field' }, h('label', {}, 'Ukuran gambar bawaan'), size)));

  function drawEngine() {
    const i = st.install, busy = i.state === 'running';
    const label = busy ? 'Sedang dipasang…' : st.running ? 'Berjalan' : st.starting ? 'Menyalakan…' : st.installed ? 'Terpasang · menyala otomatis saat dipakai' : 'Belum dipasang';
    const buttons = busy ? [btn('Batalkan', 'x', () => act('cancel'))]
      : st.installed ? [
        st.running ? btn('Matikan (kosongkan VRAM)', 'x', () => act('stop')) : btn('Nyalakan', 'bolt', () => act('start'), 'pri'),
        btn('Hapus mesin', 'trash', async () => { if (await confirmBox('Hapus ComfyUI?', 'Kode dan lingkungan Python dihapus. Model gambarmu tetap disimpan.')) await act('uninstall'); }),
      ] : [btn('Pasang ComfyUI', 'download', () => act('install'), 'pri')];
    engine.replaceChildren(
      h('h2', {}, 'Mesin gambar (ComfyUI)'),
      h('p', { class: 'imm-state' }, label),
      h('code', { class: 'mono imm-dir' }, st.dir),
      st.outsideApp ? h('div', { class: 'callout warn' }, 'Lokasi ini di luar folder NeVa. Ubah folder “Mesin & alat” di Pengaturan → Penyimpanan dulu bila semuanya mau di dalam NeVa.') : null,
      !st.installed && !busy ? h('p', { class: 'hl' }, `Perlu unduhan besar: sediakan sekitar 9 GB (GPU NVIDIA) atau 4 GB (CPU), di luar model.${st.free ? ` Ruang kosong sekarang ${bytes(st.free)}.` : ''}`) : null,
      busy || i.state === 'error' ? h('ul', { class: 'imm-steps' }, i.steps.map((s) => h('li', { class: s.state }, h('span', { 'aria-hidden': 'true' }, MARK[s.state]), h('b', {}, s.label), s.detail ? h('small', {}, s.detail) : null))) : null,
      i.error ? h('div', { class: 'callout err' }, i.error) : null,
      h('div', { class: 'inline' }, buttons));
  }

  function drawList() {
    const names = Object.fromEntries(st.types);
    const cks = st.models.filter((m) => m.type === 'checkpoints');
    const current = st.checkpoint || cks[0]?.name;
    list.replaceChildren(h('h2', {}, 'Model gambar terpasang'), st.models.length ? h('div', { class: 'card list imm-list' }, st.models.map((m) => h('div', { class: 'li' }, icon('box'),
      h('div', { class: 'grow' }, h('b', {}, m.name), h('span', {}, `${names[m.type]} · ${bytes(m.size)}`)),
      m.type !== 'checkpoints' ? null : m.name === current ? h('span', { class: 'imm-used' }, 'Dipakai') : btn('Pakai', 'check', () => act('config', { checkpoint: m.name })),
      h('button', { class: 'btn sm ico', title: 'Hapus', 'aria-label': `Hapus ${m.name}`, onclick: async () => { if (await confirmBox('Hapus model?', `${m.name} akan dihapus dari disk.`)) await act('remove', { type: m.type, name: m.name }); } }, icon('trash')),
    ))) : h('p', { class: 'muted' }, 'Belum ada model. Tambahkan minimal satu checkpoint supaya bisa membuat gambar.'));
  }

  function drawTransfer() {
    const t = st.transfer;
    if (t.state === 'running') {
      const pct = t.total ? Math.min(100, (t.done / t.total) * 100) : 0;
      transfer.replaceChildren(h('div', { class: 'imm-dl' }, h('b', {}, t.name), h('div', { class: `bar ${t.total ? '' : 'indet'}` }, h('i', { style: { width: `${pct}%` } })), h('span', {}, t.total ? `${bytes(t.done)} / ${bytes(t.total)}` : bytes(t.done)), btn('Batalkan', 'x', () => act('cancel-transfer'))));
    } else transfer.replaceChildren(...(t.state === 'error' ? [h('div', { class: 'callout err' }, `${t.name}: ${t.error}`)] : []));
  }

  function apply(next) {
    if (!alive) return;
    st = next;
    if (!type.options.length) type.append(...st.types.map(([v, l]) => h('option', { value: v }, l)));
    size.value = String(st.size);
    // Gambar ulang hanya bila ada perubahan, supaya tombol tidak berkedip saat diklik.
    const key = JSON.stringify([st.installed, st.running, st.starting, st.install, st.dir, st.models, st.checkpoint]);
    if (key !== last) { last = key; drawEngine(); drawList(); }
    drawTransfer();
  }

  const poll = async () => {
    try { apply(await get('/api/comfy')); } catch (e) { engine.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
    if (alive) timer = setTimeout(poll, st?.install.state === 'running' || st?.transfer.state === 'running' ? 1000 : 4000);
  };
  poll();
  return () => { alive = false; clearTimeout(timer); };
}
