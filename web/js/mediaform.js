// Bagian gambar/video di formulir "Tambah model": mesin (bawaan NeVa, Ollama, API), resep model,
// berkas pendamping (encoder teks, VAE) langsung di formulir yang sama, dan unduh dari tautan.
import { h, icon, toast, bytes } from './util.js';
import { get, post, del } from './api.js';
import { postGuarded } from './safety.js';
import { pickPath } from './models.js';

const KIND_TXT = { image: 'Gambar', video: 'Video' };
const FIRST = { image: 'sdxl', video: 'wan21' };
// Tebak keluarga model dari nama berkas supaya pengguna tidak perlu memilih resep sendiri (tetap bisa diubah).
const GUESS = [
  [/wan[-_. ]?2[-_. ]?2/i, 'wan22'], [/wan/i, 'wan21'], [/qwen[-_ ]?image/i, 'qwen-image'], [/z[-_ ]?image/i, 'z-image'],
  [/flux/i, 'flux'], [/sd[-_ ]?1[-_.]?5|v1-5|stable-diffusion-v1/i, 'sd15'], [/sdxl|sd[-_ ]?xl|xl[-_ ]?base|pony|illustrious/i, 'sdxl'],
];
const fmtSize = (n) => (n >= 1073741824 ? `${(n / 1073741824).toFixed(1)} GB` : `${Math.round(n / 1048576)} MB`);
const isUrl = (v) => /^https?:\/\//i.test(String(v || '').trim());
const baseName = (v) => String(v || '').split(/[?#]/)[0].split(/[\\/]/).pop().replace(/\.[^.]+$/, '');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let autoPref = true; // saklar "unduh berkas pendamping otomatis" (ingat selama aplikasi terbuka)
const guessPreset = (file, kind) => { const n = String(file || '').split(/[\\/]/).pop(); const g = GUESS.find(([re]) => re.test(n)); return g && (kind === 'video') === (g[1].startsWith('wan')) ? g[1] : null; };

/**
 * ctx: { getVia(): 'llama.cpp' | 'ollama' | 'api', getKind(): 'image' | 'video', done(ok), cancel(): Node|null, redraw() }
 * Kembalian: { el, render() } — render() dipanggil setiap mesin/jenis berubah.
 */
export function mediaForm(ctx) {
  let meta = null, engine = { installed: false }, loadErr = '';
  let presetId = null, dls = {}, busy = false, cancelled = false;
  let plan = null, planBusy = false, planSeq = 0; // rencana dari server: jenis, berkas pendamping yang ketemu, ruang disk
  const vals = {}; // isian per berkas: lokasi di komputer ATAU tautan (dikenali otomatis)
  // ComfyUI: berkas dari komputer (cfiles) atau yang sudah ada di folder ComfyUI (cnames), per slot.
  const cfiles = {}, cnames = {}; let comfyModels = [];
  const COMFY_SLOTS = { image: [['model', 'Checkpoint (SD 1.5 / SDXL)', 'checkpoints']], video: [['model', 'Model Wan 2.1', 'diffusion_models'], ['clip', 'Encoder teks umt5', 'text_encoders'], ['vae', 'VAE Wan', 'vae']] };
  const comfyReady = (kind) => COMFY_SLOTS[kind].every(([k]) => cfiles[k] || cnames[k]);
  const name = h('input', { class: 'inp', placeholder: 'mis. Wan 2.1 1.3B' });
  const args = h('input', { class: 'inp mono', placeholder: 'mis. --flow-shift 3.0', spellcheck: 'false' });
  const remote = {
    modelName: h('input', { class: 'inp mono', placeholder: 'x/z-image-turbo', spellcheck: 'false' }),
    baseUrl: h('input', { class: 'inp mono', placeholder: 'https://api.openai.com/v1', spellcheck: 'false' }),
    apiKey: h('input', { class: 'inp mono', type: 'password', placeholder: 'sk-…  (boleh kosong)', autocomplete: 'off', spellcheck: 'false' }),
  };
  const slotInputs = {};
  let submitBtn = null, readyNow = false;
  const box = h('div', { class: 'mf-form' });

  const preset = () => meta?.presets.find((p) => p.id === presetId);
  const slotInfo = (k) => meta.slots.find((s) => s.key === k);
  const kindPresets = () => meta.presets.filter((p) => !p.kind || p.kind === ctx.getKind());

  async function load() {
    try {
      [meta, engine] = await Promise.all([get('/api/media/presets'), get('/api/media/models')]);
      comfyModels = (await get('/api/comfy').catch(() => null))?.models || [];
      loadErr = '';
    } catch (e) { loadErr = e.message; }
    render();
  }

  // Berkas utama menentukan keluarga model: resep dipilih otomatis (bisa diubah lewat "Ubah jenis model").
  let userPicked = false;
  function autoPreset(slot, path) {
    if (userPicked || (slot !== 'model' && slot !== 'diffusion')) return;
    const g = guessPreset(path, ctx.getKind());
    if (g && kindPresets().some((p) => p.id === g)) presetId = g;
  }

  function ensurePreset() {
    const list = kindPresets();
    if (!list.some((p) => p.id === presetId)) { presetId = (list.find((p) => p.id === FIRST[ctx.getKind()]) || list[0]).id; }
  }

  // ---- unduhan dari tautan: otomatis, bagian dari tombol Tambah (tanpa langkah "Unduh" terpisah) ----
  async function download(slot, url) {
    let d = await post('/api/media/fetch', { url });
    dls[slot] = d; render();
    while (d.state === 'running' && !cancelled) {
      await sleep(800);
      const { downloads } = await get('/api/media/downloads');
      d = downloads.find((x) => x.id === d.id) || d; dls[slot] = d; render();
    }
    if (cancelled) throw new Error('Dibatalkan');
    if (d.state === 'error') throw new Error(`${d.name}: ${d.error}`);
    return d.path;
  }
  function cancelAll() { cancelled = true; for (const d of Object.values(dls)) if (d.state === 'running') del(`/api/media/downloads/${d.id}`).catch(() => {}); }
  const needKeys = (p) => (p.id === 'custom' ? [] : p.req);
  const mainKey = (p) => (p.id === 'custom' ? null : p.req.includes('model') ? 'model' : 'diffusion');
  const autoFiles = (p) => (autoPref && plan && plan.preset === p.id ? Object.fromEntries(plan.companions.map((c) => [c.slot, c.url])) : {});
  // Tanya server: jenis model dikenali dari isi berkas, pendamping dicari lewat Hugging Face, ruang disk diperiksa.
  async function refreshPlan() {
    const p = preset(); const k = p && mainKey(p);
    const src = (k && vals[k]) || vals.model || vals.diffusion || '';
    const seq = ++planSeq;
    if (!src) { plan = null; planBusy = false; return render(); }
    planBusy = true; render();
    try {
      const r = await post('/api/media/plan', { source: src });
      if (seq !== planSeq) return;
      plan = r;
      if (r.preset && !userPicked && r.preset !== presetId && kindPresets().some((x) => x.id === r.preset)) presetId = r.preset;
    } catch (e) { if (seq === planSeq) plan = { ok: false, error: e.message, companions: [], missing: [] }; }
    if (seq === planSeq) { planBusy = false; render(); }
  }
  const haveAll = (p) => (p.id === 'custom' ? !!(vals.model || vals.diffusion) : needKeys(p).every((k) => vals[k] || autoFiles(p)[k]));

  // ---- satu baris berkas (utama / pendamping) ----
  function slotRow(k, required) {
    const si = slotInfo(k);
    const input = slotInputs[k] || (slotInputs[k] = h('input', { class: 'inp mono', placeholder: 'Tempel tautan Hugging Face, atau lokasi berkas di komputer', spellcheck: 'false',
      oninput: (e) => { vals[k] = e.target.value.trim(); updateBtn(); },
      onchange: (e) => { vals[k] = e.target.value.trim(); named(k, vals[k]); const before = presetId; autoPreset(k, vals[k]); if (presetId !== before) render(); else updateBtn(); if (k === 'model' || k === 'diffusion') refreshPlan(); } }));
    input.value = vals[k] || '';
    const d = dls[k];
    const pct = d?.total ? Math.min(100, (d.done / d.total) * 100) : 0;
    return h('div', { class: 'field mf-slot' },
      h('label', {}, si.label, required ? h('span', { class: 'mf-req' }, ' wajib') : h('span', { class: 'mf-opt' }, ' opsional')),
      h('div', { class: 'inline' }, input, h('button', { class: 'btn', type: 'button', disabled: busy, onclick: () => pickPath(isUrl(vals[k]) ? '' : (vals[k] || ''), (pth) => { vals[k] = pth; input.value = pth; named(k, pth); autoPreset(k, pth); render(); if (k === 'model' || k === 'diffusion') refreshPlan(); }, { title: `Pilih berkas: ${si.label}`, ext: 'gguf,safetensors,ckpt,pt,pth,bin' }) }, icon('folder'), 'Telusuri…')),
      d && busy ? (d.state === 'running'
        ? h('div', { class: 'imm-dl' }, h('b', {}, d.name), h('div', { class: `bar ${d.total ? '' : 'indet'}` }, h('i', { style: { width: `${pct}%` } })), h('span', {}, d.total ? `${bytes(d.done)} / ${bytes(d.total)} · ${Math.round(pct)}%` : bytes(d.done)))
        : d.state === 'done' ? h('span', { class: 'hl' }, `✓ ${d.name} siap.`) : null) : null,
      h('span', { class: 'hl' }, isUrl(vals[k]) ? 'Tautan ini diunduh otomatis saat kamu menekan Tambah.' : si.hint));
  }
  function named(k, v) { if (!name.value.trim() && (k === 'model' || k === 'diffusion')) name.value = baseName(v); }

  const comfyInstalled = () => engine.comfy?.installed === true;
  // Satu berkas ComfyUI: pilih yang sudah ada di ComfyUI, atau telusuri berkas di komputer (disalin).
  function comfySlot(k, label, type) {
    const have = comfyModels.filter((m) => m.type === type);
    const input = slotInputs[`c_${k}`] || (slotInputs[`c_${k}`] = h('input', { class: 'inp mono', placeholder: 'D:\\Model\\berkas.safetensors', spellcheck: 'false', oninput: (e) => { cfiles[k] = e.target.value.trim(); updateBtn(); } }));
    input.value = cfiles[k] || '';
    const pickedName = (p) => { if (!name.value.trim() && k === 'model') name.value = p.split(/[\\/]/).pop().replace(/\.[^.]+$/, ''); };
    const sel = h('select', { class: 'inp', 'aria-label': `${label} yang sudah ada di ComfyUI`, onchange: (e) => { cnames[k] = e.target.value; if (cnames[k]) { cfiles[k] = ''; input.value = ''; if (!name.value.trim() && k === 'model') name.value = cnames[k].replace(/\.[^.]+$/, ''); } updateBtn(); } },
      h('option', { value: '' }, have.length ? 'Pilih yang sudah ada di ComfyUI…' : 'Belum ada berkas di ComfyUI'), have.map((m) => h('option', { value: m.name, selected: cnames[k] === m.name }, m.name)));
    return h('div', { class: 'field mf-slot' }, h('label', {}, label, h('span', { class: 'mf-req' }, ' wajib')),
      have.length ? sel : null,
      h('div', { class: 'inline' }, input, h('button', { class: 'btn', type: 'button', onclick: () => pickPath(cfiles[k] || '', (p) => { cfiles[k] = p; cnames[k] = ''; input.value = p; pickedName(p); render(); }, { title: `Pilih berkas: ${label}`, ext: 'safetensors,ckpt,pt,pth' }) }, icon('folder'), 'Telusuri…')));
  }

  // Tombol Tambah ikut berubah saat mengetik, tanpa menggambar ulang (supaya fokus kolom tidak hilang).
  function updateBtn() {
    if (!submitBtn) return;
    const via = ctx.getVia(), kind = ctx.getKind();
    let ok = readyNow;
    if (via === 'comfy') ok = comfyReady(kind);
    else if (via !== 'llama.cpp') ok = kind === 'image' && !!remote.modelName.value.trim() && (via === 'ollama' || /^https?:\/\//.test(remote.baseUrl.value.trim()));
    else { const p = preset(); ok = p ? haveAll(p) && !(autoPref && plan && plan.preset === p.id && plan.enough === false) : false; }
    submitBtn.disabled = busy || !ok || !name.value.trim();
  }

  // ---- kirim ----
  async function submit() {
    const via = ctx.getVia(), kind = ctx.getKind();
    const body = { kind, name: name.value.trim() };
    if (via === 'comfy') Object.assign(body, { via: 'comfy', files: { ...cfiles }, comfy: { ...cnames } });
    else if (via !== 'llama.cpp') Object.assign(body, { via, modelName: remote.modelName.value.trim(), baseUrl: remote.baseUrl.value.trim(), apiKey: remote.apiKey.value.trim() });
    busy = true; cancelled = false; dls = {}; render();
    try {
      if (via === 'llama.cpp') {
        // Satu langkah: unduh semua tautan (termasuk berkas pendamping otomatis), lalu daftarkan model.
        const p = preset(); const auto = autoFiles(p);
        const allowed = new Set(p.id === 'custom' ? meta.slots.map((x) => x.key) : [...p.req, ...p.opt, 'model', 'diffusion']);
        const resolved = {};
        for (const k of allowed) { const v = vals[k] || auto[k]; if (!v) continue; resolved[k] = isUrl(v) ? await download(k, v) : v; }
        Object.assign(body, { via: 'sdcpp', preset: presetId, files: resolved, args: args.value.trim() });
      }
      const r = via === 'api' ? await postGuarded('/api/media/models', body) : await post('/api/media/models', body);
      busy = false;
      if (!r) { render(); return; }
      toast(`${body.name} ditambahkan. Tinggal minta lewat chat; kalau ada lebih dari satu model, pilih yang dipakai di Model → Gambar & video.`, 'ok');
      ctx.done(true);
    } catch (e) { busy = false; render(); if (!cancelled) toast(e.message, 'err'); }
  }

  function render() {
    if (!meta) { box.replaceChildren(loadErr ? h('div', { class: 'callout err' }, loadErr) : h('div', { class: 'status-line' }, h('span', { class: 'spin' }), 'Menyiapkan…')); return; }
    const via = ctx.getVia(), kind = ctx.getKind();
    const parts = [];
    let advancedBox = [];
    let ready = false;
    if (via === 'llama.cpp') {
      ensurePreset();
      const p = preset();
      const advanced = [];
      parts.push(
        engine.installed ? null : h('div', { class: 'callout' }, engine.engine?.running ? 'Mesin gambar & video sedang dipasang otomatis. Kamu tetap bisa menambahkan modelnya sekarang.' : 'Mesin gambar & video belum terpasang; NeVa memasangnya otomatis. Modelnya tetap bisa ditambahkan sekarang.'),
      );
      const main = p.id === 'custom' ? ['model', 'diffusion'] : p.req.includes('model') ? ['model'] : ['diffusion'];
      const companionKeys = p.req.filter((k) => !main.includes(k) && k !== 'high_noise');
      const waiting = autoPref && (planBusy || !plan); // menunggu hasil pencarian: jangan banjiri formulir dengan kolom dulu
      const extraReq = waiting ? [] : p.req.filter((k) => !main.includes(k) && !(autoPref && autoFiles(p)[k]));
      // Cukup satu berkas utama. Pendamping dicari NeVa sendiri (saklar); yang tidak ketemu baru ditampilkan untuk diisi.
      parts.push(...main.map((k) => slotRow(k, p.req.includes(k))));
      if (companionKeys.length) {
        const sw = h('label', { class: 'switch' }, h('input', { type: 'checkbox', checked: autoPref, disabled: busy, onchange: (e) => { autoPref = e.target.checked; render(); } }), h('i'));
        const here = plan && plan.preset === p.id;
        const lines = [];
        if (autoPref) {
          if (planBusy) lines.push(h('span', { class: 'hl', style: { display: 'block' } }, 'Memeriksa berkas dan mencari pendamping di Hugging Face…'));
          else if (!plan) lines.push(h('span', { class: 'hl', style: { display: 'block' } }, 'Isi berkas utama dulu; NeVa lalu mencari berkas pendampingnya sendiri.'));
          else if (plan.ok === false) lines.push(h('span', { class: 'hl', style: { display: 'block', color: 'var(--danger)' } }, plan.error));
          else if (here) {
            if (plan.companions.length) lines.push(h('ul', { class: 'mf-plan' }, plan.companions.map((c) => h('li', {}, h('b', {}, c.label), ` — ${c.have ? 'sudah ada' : fmtSize(c.size)} · ${c.from}`))));
            if (plan.missing.length) lines.push(h('span', { class: 'hl', style: { display: 'block' } }, `Belum ketemu otomatis: ${plan.missing.map((m) => m.label).join(', ')}. Isi sendiri di bawah.`));
            lines.push(h('span', { class: 'hl', style: { display: 'block' } }, `Total yang akan diunduh ± ${fmtSize(plan.need)}${plan.free != null ? ` · ruang disk tersisa ${fmtSize(plan.free)}` : ''}.`));
            if (!plan.enough && plan.note) lines.push(h('div', { class: 'callout err' }, plan.note));
          }
        } else lines.push(h('span', { class: 'hl', style: { display: 'block' } }, 'Mati: isi sendiri berkas pendampingnya di bawah.'));
        parts.push(h('div', { class: 'mf-slot mf-auto' }, h('div', { class: 'inline' }, sw, h('div', { class: 'grow' }, h('b', {}, 'Cari & unduh berkas pendamping otomatis'), ...lines))));
      }
      if (extraReq.length) parts.push(h('p', { class: 'hl mf-comp' }, `Model ${p.label} butuh berkas pendamping berikut agar bisa jalan:`), ...extraReq.map((k) => slotRow(k, true)));
      advanced.push(...p.opt.filter((k) => !main.includes(k)).map((k) => slotRow(k, false)));
      advanced.unshift(h('div', { class: 'field mf-fam' }, h('label', {}, 'Resep model'), h('div', { class: 'gm-chips' }, kindPresets().map((x) => h('button', { type: 'button', class: x.id === presetId ? 'on' : '', onclick: () => { presetId = x.id; userPicked = true; render(); } }, x.label))),
        h('span', { class: 'hl' }, `Terdeteksi otomatis dari nama berkas (${p.label}). Ubah hanya bila salah. ${p.hint || ''}`)));
      if (p.id === 'custom') parts.push(h('div', { class: 'callout' }, 'Isi minimal satu berkas model utama (model atau difusi); sisanya sesuai kebutuhan modelmu.'));
      advancedBox = advanced;
      ready = haveAll(p) && !(autoPref && plan && plan.preset === p.id && plan.enough === false);
      const missing = needKeys(p).filter((k) => !vals[k] && !autoFiles(p)[k]).map((k) => slotInfo(k).label);
      if (!ready && p.id !== 'custom') parts.push(h('p', { class: 'hl' }, `Masih kurang: ${missing.join(', ')}.`));
    } else if (via === 'comfy') {
      parts.push(h('div', { class: 'callout' }, comfyInstalled() ? 'ComfyUI siap. Berkas dari komputer disalin ke folder model ComfyUI (di dalam penyimpanan NeVa).' : 'ComfyUI belum terpasang; NeVa memasangnya otomatis begitu model ini ditambahkan (unduhan besar, ± 4–9 GB).'),
        ...COMFY_SLOTS[kind].map(([k, label, type]) => comfySlot(k, label, type)),
        kind === 'video' ? h('span', { class: 'hl' }, 'Video lewat ComfyUI memakai workflow Wan 2.1 teks→video. Ketiga berkas harus pasangan yang cocok.') : h('span', { class: 'hl' }, 'Gambar lewat ComfyUI memakai workflow checkpoint (SD 1.5 / SDXL). Untuk Flux dan lainnya, pakai mesin bawaan NeVa.'));
      ready = comfyReady(kind);
    } else if (via === 'ollama') {
      parts.push(
        kind === 'video' ? h('div', { class: 'callout err' }, 'Ollama belum bisa membuat video. Pakai mesin bawaan NeVa untuk video.')
          : h('div', { class: 'callout' }, 'Ollama menjalankan model gambar lewat fitur eksperimentalnya. Tarik dulu modelnya di Ollama (ollama pull …), lalu tulis namanya persis di sini.'),
        h('div', { class: 'field' }, h('label', {}, 'Nama model di Ollama'), remote.modelName, h('span', { class: 'hl' }, 'Contoh: x/z-image-turbo. Alamat Ollama mengikuti pengaturan mesin Ollama NeVa.')));
      ready = kind === 'image' && !!remote.modelName.value.trim();
    } else {
      parts.push(
        kind === 'video' ? h('div', { class: 'callout err' }, 'Server API yang kompatibel dengan OpenAI belum punya jalur video yang baku. Pakai mesin bawaan NeVa untuk video.')
          : h('div', { class: 'callout' }, 'Server harus menyediakan /images/generations (gaya OpenAI), mis. OpenAI atau server lokal yang mendukungnya.'),
        h('div', { class: 'field' }, h('label', {}, 'Alamat API'), remote.baseUrl),
        h('div', { class: 'field' }, h('label', {}, 'Kunci API'), remote.apiKey, h('span', { class: 'hl' }, 'Disimpan di folder data NeVa dan hanya dikirim ke alamat di atas.')),
        h('div', { class: 'field' }, h('label', {}, 'Nama model di server'), remote.modelName, h('span', { class: 'hl' }, 'Contoh: gpt-image-1.')));
      ready = kind === 'image' && !!remote.modelName.value.trim() && /^https?:\/\//.test(remote.baseUrl.value.trim());
    }
    readyNow = ready && (via === 'llama.cpp' || via === 'comfy' || kind === 'image');
    submitBtn = h('button', { class: 'btn pri', type: 'button', onclick: submit }, busy ? h('span', { class: 'spin' }) : icon('plus'), busy ? 'Mengunduh & menambahkan…' : `Tambah model ${KIND_TXT[kind].toLowerCase()}`);
    parts.push(
      h('div', { class: 'field' }, h('label', {}, 'Nama di NeVa'), name),
      via === 'llama.cpp' ? h('details', { class: 'mf-adv' }, h('summary', { style: { cursor: 'pointer', margin: '6px 0 10px', fontWeight: 600 } }, 'Pengaturan lanjutan'),
        ...advancedBox,
        h('div', { class: 'field' }, h('label', {}, 'Argumen tambahan sd-cli'), args, h('span', { class: 'hl' }, 'Kosong = bawaan resep. Isian bawaan bisa beda antarversi mesin; cek `sd-cli --help` bila model gagal jalan.'))) : null,
      h('div', { class: 'foot' }, busy && via === 'llama.cpp' ? h('button', { class: 'btn', type: 'button', onclick: cancelAll }, 'Batalkan') : ctx.cancel(), submitBtn));
    updateBtn();
    box.replaceChildren(...parts.filter(Boolean));
  }

  name.addEventListener('input', updateBtn);
  for (const i of Object.values(remote)) i.addEventListener('input', updateBtn);
  load();
  return { el: box, render };
}
