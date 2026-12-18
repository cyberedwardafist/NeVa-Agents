// Bagian gambar/video di formulir "Tambah model": mesin (bawaan NeVa, Ollama, API), resep model,
// berkas pendamping (encoder teks, VAE) langsung di formulir yang sama, dan unduh dari tautan.
import { h, icon, toast, bytes } from './util.js';
import { get, post, del } from './api.js';
import { postGuarded } from './safety.js';
import { pickPath } from './models.js';

const KIND_TXT = { image: 'Gambar', video: 'Video' };
const FIRST = { image: 'qwen-image', video: 'wan21' };

/**
 * ctx: { getVia(): 'llama.cpp' | 'ollama' | 'api', getKind(): 'image' | 'video', done(ok), cancel(): Node|null, redraw() }
 * Kembalian: { el, render() } — render() dipanggil setiap mesin/jenis berubah.
 */
export function mediaForm(ctx) {
  let meta = null, engine = { installed: false }, loadErr = '';
  let presetId = null, src = {}, dls = {}, busy = false, polling = 0, installing = false;
  const files = {};
  const name = h('input', { class: 'inp', placeholder: 'mis. Wan 2.1 1.3B' });
  const args = h('input', { class: 'inp mono', placeholder: 'mis. --flow-shift 3.0', spellcheck: 'false' });
  const remote = {
    modelName: h('input', { class: 'inp mono', placeholder: 'x/z-image-turbo', spellcheck: 'false' }),
    baseUrl: h('input', { class: 'inp mono', placeholder: 'https://api.openai.com/v1', spellcheck: 'false' }),
    apiKey: h('input', { class: 'inp mono', type: 'password', placeholder: 'sk-…  (boleh kosong)', autocomplete: 'off', spellcheck: 'false' }),
  };
  const slotInputs = {}, urlInputs = {};
  let submitBtn = null, readyNow = false;
  const box = h('div', { class: 'mf-form' });

  const preset = () => meta?.presets.find((p) => p.id === presetId);
  const slotInfo = (k) => meta.slots.find((s) => s.key === k);
  const kindPresets = () => meta.presets.filter((p) => !p.kind || p.kind === ctx.getKind());

  async function load() {
    try {
      [meta, engine] = await Promise.all([get('/api/media/presets'), get('/api/media/models')]);
      loadErr = '';
    } catch (e) { loadErr = e.message; }
    render();
  }

  function ensurePreset() {
    const list = kindPresets();
    if (!list.some((p) => p.id === presetId)) { presetId = (list.find((p) => p.id === FIRST[ctx.getKind()]) || list[0]).id; }
  }

  // ---- unduhan dari tautan ----
  async function pollDl() {
    clearTimeout(polling);
    const run = Object.values(dls).some((d) => d.state === 'running');
    if (!run) return;
    try {
      const { downloads } = await get('/api/media/downloads');
      for (const [slot, d] of Object.entries(dls)) {
        const now = downloads.find((x) => x.id === d.id);
        if (!now) continue;
        dls[slot] = now;
        if (now.state === 'done') { files[slot] = now.path; if (slotInputs[slot]) slotInputs[slot].value = now.path; if (!name.value.trim() && (slot === 'model' || slot === 'diffusion')) name.value = now.name.replace(/\.(gguf|safetensors|ckpt|pt|pth|bin)$/i, ''); }
        if (now.state === 'error') toast(`${now.name}: ${now.error}`, 'err');
      }
    } catch { /* coba lagi */ }
    render();
    polling = setTimeout(pollDl, 1000);
  }
  async function fetchSlot(slot, urlInput) {
    const url = urlInput.value.trim();
    if (!url) return;
    try {
      dls[slot] = await post('/api/media/fetch', { url });
      if (dls[slot].state === 'done') { files[slot] = dls[slot].path; toast(`${dls[slot].name} sudah ada di komputer, dipakai langsung`, 'ok'); }
      render(); pollDl();
    } catch (e) { toast(e.message, 'err'); }
  }

  // ---- satu baris berkas (utama / pendamping) ----
  function slotRow(k, required) {
    const si = slotInfo(k);
    const input = slotInputs[k] || (slotInputs[k] = h('input', { class: 'inp mono', placeholder: 'D:\\Model\\berkas.gguf', spellcheck: 'false', oninput: (e) => { files[k] = e.target.value.trim(); updateBtn(); } }));
    input.value = files[k] || '';
    const url = urlInputs[k] || (urlInputs[k] = h('input', { class: 'inp mono', placeholder: 'https://huggingface.co/…/resolve/main/berkas.gguf', spellcheck: 'false' }));
    const d = dls[k];
    const mode = src[k] || 'file';
    const pct = d?.total ? Math.min(100, (d.done / d.total) * 100) : 0;
    return h('div', { class: 'field mf-slot' },
      h('label', {}, si.label, required ? h('span', { class: 'mf-req' }, ' wajib') : h('span', { class: 'mf-opt' }, ' opsional')),
      h('div', { class: 'gm-seg' }, [['file', 'Dari komputer'], ['url', 'Dari tautan']].map(([m, l]) => h('button', { type: 'button', class: mode === m ? 'on' : '', onclick: () => { src[k] = m; render(); } }, l))),
      mode === 'file'
        ? h('div', { class: 'inline' }, input, h('button', { class: 'btn', type: 'button', onclick: () => pickPath(files[k] || '', (p) => { files[k] = p; input.value = p; if (!name.value.trim() && (k === 'model' || k === 'diffusion')) name.value = p.split(/[\\/]/).pop().replace(/\.[^.]+$/, ''); render(); }, { title: `Pilih berkas: ${si.label}`, ext: 'gguf,safetensors,ckpt,pt,pth,bin' }) }, icon('folder'), 'Telusuri…'))
        : h('div', { class: 'inline' }, url, h('button', { class: 'btn pri', type: 'button', disabled: d?.state === 'running', onclick: () => fetchSlot(k, url) }, icon('download'), 'Unduh')),
      d && mode === 'url' ? (d.state === 'running'
        ? h('div', { class: 'imm-dl' }, h('b', {}, d.name), h('div', { class: `bar ${d.total ? '' : 'indet'}` }, h('i', { style: { width: `${pct}%` } })), h('span', {}, d.total ? `${bytes(d.done)} / ${bytes(d.total)} · ${Math.round(pct)}%` : bytes(d.done)),
          h('button', { class: 'btn sm', type: 'button', onclick: () => del(`/api/media/downloads/${d.id}`) }, icon('x'), 'Batalkan'))
        : d.state === 'done' ? h('span', { class: 'hl' }, `✓ ${d.name} siap dipakai.`)
          : d.state === 'error' ? h('div', { class: 'callout err' }, d.error) : null) : null,
      h('span', { class: 'hl' }, si.hint));
  }

  // Tombol Tambah ikut berubah saat mengetik, tanpa menggambar ulang (supaya fokus kolom tidak hilang).
  function updateBtn() {
    if (!submitBtn) return;
    const via = ctx.getVia(), kind = ctx.getKind();
    let ok = readyNow;
    if (via !== 'llama.cpp') ok = kind === 'image' && !!remote.modelName.value.trim() && (via === 'ollama' || /^https?:\/\//.test(remote.baseUrl.value.trim()));
    else { const p = preset(); ok = p ? (p.id === 'custom' ? !!(files.model || files.diffusion) : p.req.every((k) => files[k])) : false; }
    const downloading = Object.values(dls).some((d) => d.state === 'running');
    submitBtn.disabled = busy || downloading || !ok || !name.value.trim();
  }

  // ---- kirim ----
  async function submit() {
    const via = ctx.getVia(), kind = ctx.getKind();
    const body = { kind, name: name.value.trim() };
    if (via === 'llama.cpp') Object.assign(body, { via: 'sdcpp', preset: presetId, files: { ...files }, args: args.value.trim() });
    else Object.assign(body, { via, modelName: remote.modelName.value.trim(), baseUrl: remote.baseUrl.value.trim(), apiKey: remote.apiKey.value.trim() });
    busy = true; render();
    try {
      const r = via === 'api' ? await postGuarded('/api/media/models', body) : await post('/api/media/models', body);
      busy = false;
      if (!r) { render(); return; }
      toast(`${body.name} ditambahkan — pilih di daftar model chat untuk memakainya`, 'ok');
      ctx.done(true);
    } catch (e) { busy = false; render(); toast(e.message, 'err'); }
  }

  async function installEngine() {
    installing = true; render();
    try { await post('/api/provision/start', { items: ['sdcpp'] }); } catch (e) { installing = false; render(); toast(e.message, 'err'); return; }
    const tick = async () => {
      try { engine = await get('/api/media/models'); } catch { /* lanjut */ }
      if (engine.installed) { installing = false; toast('Mesin gambar & video terpasang', 'ok'); render(); return; }
      if (installing && box.isConnected) setTimeout(tick, 2500); else installing = false;
    };
    setTimeout(tick, 2500);
  }

  function render() {
    if (!meta) { box.replaceChildren(loadErr ? h('div', { class: 'callout err' }, loadErr) : h('div', { class: 'status-line' }, h('span', { class: 'spin' }), 'Menyiapkan…')); return; }
    const via = ctx.getVia(), kind = ctx.getKind();
    const parts = [];
    let ready = false;
    if (via === 'llama.cpp') {
      ensurePreset();
      const p = preset();
      parts.push(
        engine.installed ? null : h('div', { class: 'callout warn' }, 'Mesin gambar & video (stable-diffusion.cpp) belum dipasang di komputer ini. Modelnya tetap bisa didaftarkan sekarang, tapi baru jalan setelah mesinnya ada. ',
          h('button', { class: 'btn sm pri', type: 'button', disabled: installing, onclick: installEngine }, installing ? h('span', { class: 'spin' }) : icon('download'), installing ? 'Memasang…' : 'Pasang mesin')),
        h('div', { class: 'field' }, h('label', {}, 'Jenis model'),
          h('div', { class: 'gm-chips' }, kindPresets().map((x) => h('button', { type: 'button', class: x.id === presetId ? 'on' : '', onclick: () => { presetId = x.id; render(); } }, x.label))),
          h('span', { class: 'hl' }, p.hint)));
      const main = p.id === 'custom' ? ['model', 'diffusion'] : p.req.includes('model') ? ['model'] : ['diffusion'];
      const order = [...new Set([...main, ...p.req, ...p.opt])];
      parts.push(...order.map((k) => slotRow(k, p.req.includes(k))));
      if (p.id === 'custom') parts.push(h('div', { class: 'callout' }, 'Isi minimal satu berkas model utama (model atau difusi); sisanya sesuai kebutuhan modelmu.'));
      const have = p.req.filter((k) => files[k]).length;
      ready = p.id === 'custom' ? !!(files.model || files.diffusion) : have === p.req.length;
      const missing = p.req.filter((k) => !files[k]).map((k) => slotInfo(k).label);
      if (!ready && p.id !== 'custom') parts.push(h('p', { class: 'hl' }, `Masih kurang: ${missing.join(', ')}.`));
    } else if (via === 'ollama') {
      parts.push(
        kind === 'video' ? h('div', { class: 'callout err' }, 'Ollama belum bisa membuat video. Pilih jenis Gambar, atau pakai mesin bawaan NeVa untuk video.')
          : h('div', { class: 'callout' }, 'Ollama menjalankan model gambar lewat fitur eksperimentalnya. Tarik dulu modelnya di Ollama (ollama pull …), lalu tulis namanya persis di sini.'),
        h('div', { class: 'field' }, h('label', {}, 'Nama model di Ollama'), remote.modelName, h('span', { class: 'hl' }, 'Contoh: x/z-image-turbo. Alamat Ollama mengikuti pengaturan mesin Ollama NeVa.')));
      ready = kind === 'image' && !!remote.modelName.value.trim();
    } else {
      parts.push(
        kind === 'video' ? h('div', { class: 'callout err' }, 'Server API yang kompatibel dengan OpenAI belum punya jalur video yang baku. Pilih jenis Gambar, atau pakai mesin bawaan NeVa untuk video.')
          : h('div', { class: 'callout' }, 'Server harus menyediakan /images/generations (gaya OpenAI), mis. OpenAI atau server lokal yang mendukungnya.'),
        h('div', { class: 'field' }, h('label', {}, 'Alamat API'), remote.baseUrl),
        h('div', { class: 'field' }, h('label', {}, 'Kunci API'), remote.apiKey, h('span', { class: 'hl' }, 'Disimpan di folder data NeVa dan hanya dikirim ke alamat di atas.')),
        h('div', { class: 'field' }, h('label', {}, 'Nama model di server'), remote.modelName, h('span', { class: 'hl' }, 'Contoh: gpt-image-1.')));
      ready = kind === 'image' && !!remote.modelName.value.trim() && /^https?:\/\//.test(remote.baseUrl.value.trim());
    }
    readyNow = ready && (via === 'llama.cpp' || kind === 'image');
    submitBtn = h('button', { class: 'btn pri', type: 'button', onclick: submit }, busy ? h('span', { class: 'spin' }) : icon('plus'), `Tambah model ${KIND_TXT[kind].toLowerCase()}`);
    parts.push(
      h('div', { class: 'field' }, h('label', {}, 'Nama di NeVa'), name),
      via === 'llama.cpp' ? h('details', {}, h('summary', { style: { cursor: 'pointer', margin: '6px 0 10px', fontWeight: 600 } }, 'Pengaturan lanjutan'),
        h('div', { class: 'field' }, h('label', {}, 'Argumen tambahan sd-cli'), args, h('span', { class: 'hl' }, 'Kosong = bawaan resep. Isian bawaan bisa beda antarversi mesin; cek `sd-cli --help` bila model gagal jalan.'))) : null,
      h('div', { class: 'foot' }, ctx.cancel(), submitBtn));
    updateBtn();
    box.replaceChildren(...parts.filter(Boolean));
  }

  name.addEventListener('input', updateBtn);
  for (const i of Object.values(remote)) i.addEventListener('input', updateBtn);
  load();
  return { el: box, render };
}
