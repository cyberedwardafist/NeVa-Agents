import { h, icon, modal, toast, bytes, eta, confirmBox, debounce } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { get, post, put, patch, del } from './api.js';
import { S, on, emit } from './store.js';
import { postGuarded, patchGuarded } from './safety.js';
import { changeLocation } from './storage-ui.js';
import { mountImageModels } from './imgmodels.js';
import { mediaForm } from './mediaform.js';

const STAGE = { bongkar: 'Membongkar dari memori', ekstrak: 'Menyimpan GGUF', daftar: 'Menghapus dari daftar', berkas: 'Menghapus berkas', selesai: 'Selesai', salin: 'Menyalin', unduh: 'Mengunduh', verifikasi: 'Memverifikasi', mesin: 'Memasang mesin', siapkan: 'Menyiapkan', muat: 'Memuat', siap: 'Siap' };
const STATE_TXT = { queued: 'Mengantre…', downloading: 'Mengunduh', verifying: 'Memverifikasi berkas', preparing: 'Menyiapkan', loading: 'Memuat model ke memori', paused: 'Dijeda', error: 'Gagal', ready: 'Siap dipakai', canceled: 'Dibatalkan' };
const ACTIVE = ['queued', 'downloading', 'verifying', 'preparing', 'loading'];

// Tanda (SVG) untuk dua cara menjalankan model. Dipakai di semua tempat agar konsisten.
const RT = {
  'llama.cpp': { key: 'llama.cpp', cls: 'cpp', ic: 'cpp', name: 'llama.cpp', sub: 'Berkas .gguf dibaca langsung oleh mesin bawaan NeVa' },
  ollama: { key: 'ollama', cls: 'oll', ic: 'ollama', name: 'Ollama', sub: 'Model dikelola dan dijalankan oleh Ollama' },
  api: { key: 'api', cls: 'api', ic: 'api', name: 'API', sub: 'Model yang dijalankan di server lain lewat API (OpenAI, OpenRouter, LM Studio, dll.)' },
};
const RT_ORDER = ['llama.cpp', 'ollama', 'api'];
// ComfyUI hanya untuk model gambar/video (bukan chat), jadi tidak masuk RT_ORDER.
RT.comfy = { key: 'comfy', cls: 'cpp', ic: 'bolt', name: 'ComfyUI', sub: 'Gambar/video lewat ComfyUI (workflow dibuat NeVa)' };
const rtOf = (m) => (m.via === 'ollama' ? RT.ollama : m.via === 'api' ? RT.api : RT['llama.cpp']);
// Tipe awal form Tambah bila dibuka dari tombol di grup yang kosong.
let wantVia = null;
const PROVIDERS = [
  ['openai', 'OpenAI', 'https://api.openai.com/v1'],
  ['openrouter', 'OpenRouter', 'https://openrouter.ai/api/v1'],
  ['groq', 'Groq', 'https://api.groq.com/openai/v1'],
  ['gemini', 'Google Gemini', 'https://generativelanguage.googleapis.com/v1beta/openai'],
  ['lmstudio', 'LM Studio (di komputer ini)', 'http://127.0.0.1:1234/v1'],
  ['custom', 'Lainnya (alamat sendiri)', ''],
];
const sign = (rt, cls = '') => h('span', { class: `sg ${rt.cls} ${cls}`.trim(), title: rt.name }, icon(rt.ic));

// ---------- form "Tambah model" (dipakai di halaman Tambah & di dialog) ----------
/** Dialog untuk dipanggil dari tempat lain (chat, beranda). */
export function openAddModel(opts = {}) {
  let m;
  const f = addModelForm({ ...opts, isModal: true, done: (ok, kind) => { m.close(); if (ok) opts.onAdded?.(); if (ok) location.hash = kind === 'api' ? '#/model' : kind === 'media' ? '#/model/gambar' : '#/model/tambah'; } });
  m = modal(f.el);
  f.focus();
  return m;
}

/** Form tambah model. done(started, kind) dipanggil saat selesai atau dibatalkan. */
function addModelForm({ continuation = null, prefill = '', isModal = false, startVia = null, startKind = null, done = () => {} } = {}) {
  // Jenis: chat (bawaan) atau gambar/video. Gambar & video memakai bagian formulir sendiri (mediaform.js).
  let kind = startKind === 'image' || startKind === 'video' ? startKind : 'chat';
  let tab = 'link'; let info = null; let sel = null; let busy = false; let checking = false; let via = RT[startVia] ? startVia : 'llama.cpp';
  // Tipe API: alamat + kunci, ambil daftar model, pilih/ketik nama model.
  let provider = 'openai'; let apiList = null; let apiSel = new Set(); let apiErr = null; let apiLoading = false; let apiQ = '';
  const apiUrl = h('input', { class: 'inp mono', placeholder: 'https://api.openai.com/v1', value: PROVIDERS[0][2], spellcheck: 'false' });
  const apiKey = h('input', { class: 'inp mono', type: 'password', placeholder: 'sk-…  (boleh kosong)', autocomplete: 'off', spellcheck: 'false' });
  const apiManual = h('input', { class: 'inp mono', placeholder: 'mis. gpt-4o-mini', spellcheck: 'false' });
  const apiBox = h('div', { class: 'apibox' });
  // Tidak ada pilihan manual: Ollama → berkas tidak dipindah (tab File) / diunduh ke folder GGUF khusus (tab Tautan); llama.cpp → masuk folder model NeVa.
  // llama.cpp: pilih sendiri — "pakai di tempat" (berkas asli tidak disalin; hemat disk) atau salin ke folder model NeVa.
  const inPlace = h('input', { type: 'checkbox', checked: true, onchange: () => draw() });
  const modeOf = () => (via === 'ollama' || inPlace.checked ? 'link' : 'copy');
  const url = h('input', { class: 'inp mono', placeholder: 'https://huggingface.co/…/resolve/main/model-Q4_K_M.gguf', value: prefill, autofocus: isModal });
  const filePath = h('input', { class: 'inp mono', placeholder: 'D:\\Model\\Qwen3.6-35B-A3B-Q4_K.gguf   atau   /mnt/hardisk/model.gguf' });
  const out = h('div'); const foot = h('div', { class: 'foot' }); const tabsEl = h('div', { class: `seg ${isModal ? '' : 'full'}`, style: { marginBottom: '14px' } });
  const name = h('input', { class: 'inp' });
  const ctx = h('select', { class: 'inp' }, [2048, 4096, 8192, 16384, 32768, 65536].map((n) => h('option', { value: n, selected: n === 8192 }, `${n.toLocaleString('id-ID')} token`)));
  const gpu = h('input', { class: 'inp', type: 'number', min: 0, placeholder: 'Otomatis' });
  const makeActive = h('input', { type: 'checkbox', checked: true });
  const mm = h('input', { type: 'checkbox' });
  let mmChk = null; let mmSel = null; let mmManual = ''; // proyektor gambar (mmproj) untuk berkas lokal
  const linkField = h('div', { class: 'field' }, h('label', {}, 'Tautan model'), url, h('span', { class: 'hl' }, `Contoh: huihui-ai/…/resolve/main/….gguf — model besar yang dipecah beberapa berkas pun didukung. Tujuan penyimpanan mengikuti tipe model di atas.`));
  const browseBtn = h('button', { class: 'btn', onclick: () => pickPath(filePath.value, (p) => { filePath.value = p; checkFile(); }) }, icon('folder'), 'Telusuri…');
  const fileField = h('div', { class: 'field' }, h('label', {}, 'Berkas GGUF di komputer / hardisk'), h('div', { class: 'inline' }, filePath, browseBtn),
    h('span', { class: 'hl' }, 'Sudah mengunduh sendiri (mis. lewat FDM) atau menyalin dari hardisk? Pilih berkasnya di sini — tanpa unduh ulang. Boleh tempel path langsung.'));
  const typeEl = h('div', { class: 'types' });
  const kindEl = h('div', { class: 'field' }); const mediaHost = h('div');
  const el = h('div', { class: 'addform' }, isModal ? h('h2', {}, kind === 'image' ? 'Tambah model gambar' : kind === 'video' ? 'Tambah model video' : 'Tambah model') : null, kindEl, typeEl, mediaHost, tabsEl,
    continuation ? h('div', { class: 'callout' }, 'Perintahmu tersimpan: ', h('b', {}, `“${continuation.text.slice(0, 90)}${continuation.text.length > 90 ? '…' : ''}”`), ' — akan dijalankan otomatis begitu model siap.') : null,
    linkField, fileField, out, apiBox, foot);
  const close = () => done(false);
  const cancel = () => (isModal ? h('button', { class: 'btn', onclick: close }, 'Batal') : null);
  const media = mediaForm({ getVia: () => via, getKind: () => kind, done: async (ok) => { if (ok) await refresh(); done(ok, 'media'); }, cancel: () => cancel() });
  mediaHost.append(media.el);
  const MEDIA_NOTE = { 'llama.cpp': 'stable-diffusion.cpp · berkas .gguf / .safetensors', ollama: 'Gambar lewat Ollama (eksperimental)', api: 'Gambar lewat server API', comfy: 'ComfyUI · .safetensors / .ckpt' };
  // Jenis (chat / gambar / video) ditentukan dari tempat masuk, bukan dipilih di sini: tab Tambah & unduhan = chat; tombol di Gambar & video = gambar atau video.
  const drawKind = () => kindEl.replaceChildren();
  const setTab = (t) => { tab = t; info = null; sel = null; out.replaceChildren(); draw(); (t === 'link' ? url : filePath).focus(); };

  const check = async () => {
    const v = url.value.trim(); if (!v) return;
    out.replaceChildren(h('div', { class: 'status-line' }, h('span', { class: 'spin' }), 'Memeriksa tautan…')); info = null; draw();
    try {
      info = await post('/api/models/inspect', { input: v });
      sel = info.chosenKey || (info.variants.find((x) => x.quant === 'Q4_K_M') || info.variants[0])?.key;
      const cur = info.variants.find((x) => x.key === sel); if (cur) name.value = cur.suggestedName;
      draw();
    } catch (e) { out.replaceChildren(h('div', { class: 'callout err' }, e.message)); draw(); }
  };
  const checkFile = async () => {
    const v = filePath.value.trim(); if (!v || checking) return; checking = true;
    out.replaceChildren(h('div', { class: 'status-line' }, h('span', { class: 'spin' }), 'Memeriksa berkas…')); info = null; draw();
    try {
      info = await post('/api/models/inspect-local', { path: v }); name.value = info.suggestedName; filePath.value = info.path;
      mmManual = ''; const cands = info.mmprojCandidates || [];
      mmChk = h('input', { type: 'checkbox', checked: !!info.mmproj, onchange: () => draw(true) });
      mmSel = h('select', { class: 'inp' }, cands.map((c, i) => h('option', { value: c.path, selected: i === 0 }, `${c.name} · ${bytes(c.size)}`)));
      draw();
    }
    catch (e) { out.replaceChildren(h('div', { class: 'callout err' }, e.message)); draw(); }
    checking = false;
  };

  const dest = () => {
    const ol = via === 'ollama'; const md = S.state.modelsDir || 'folder model NeVa'; const od = S.state.ollamaDir || 'folder GGUF Ollama';
    const t = tab === 'link'
      ? (ol ? ['GGUF diunduh sementara ke: ', od, '. Setelah model terdaftar di Ollama, file unduhan itu otomatis dihapus — yang tersisa hanya salinan di Ollama (hemat ruang). Butuh file .gguf-nya lagi? Pakai tombol “Ekstrak” di kartu model.']
            : ['File GGUF hasil unduhan disimpan di folder model llama.cpp: ', md, '.'])
      : (ol ? ['File GGUF pilihanmu tidak dihapus dan tidak dipindah — tetap di lokasinya. Ollama hanya mendaftarkannya (di satu drive berupa hard link, tanpa ruang tambahan). Tombol “Ekstrak” tetap tersedia di kartu model.', null, null]
            : ['File GGUF disalin ke folder model llama.cpp: ', md, '. Berkas aslimu tidak diubah.']);
    return h('div', { class: 'callout dest' }, icon('folder'), h('div', {}, t[0], t[1] ? h('code', { class: 'mono' }, t[1]) : null, t[2] || ''));
  };
  const common = (cur) => [
    dest(),
    h('div', { class: 'field' }, h('label', {}, 'Nama di NeVa'), name),
    h('details', {}, h('summary', { style: { cursor: 'pointer', margin: '6px 0 10px', fontWeight: 600 } }, 'Pengaturan lanjutan'),
      h('div', { class: 'field' }, h('label', {}, 'Ukuran konteks'), ctx, h('span', { class: 'hl' }, 'Makin besar makin boros memori. 8.192 aman untuk kebanyakan laptop.')),
      h('div', { class: 'field' }, h('label', {}, 'Layer di GPU'), gpu, h('span', { class: 'hl' }, 'Kosongkan = otomatis. Isi 0 untuk CPU saja.')),
      tab === 'link' && info?.hasMmproj ? h('label', { class: 'inline', style: { marginBottom: '10px' } }, mm, 'Unduh juga proyektor gambar (mmproj) untuk model vision') : null),
    h('label', { class: 'inline' }, makeActive, 'Jadikan model aktif setelah siap'),
  ];
  const TYPE_NOTE = { 'llama.cpp': 'Mesin bawaan NeVa · berkas .gguf', ollama: 'Dikelola Ollama · berkas .gguf', api: 'Server online / jaringan' };
  const drawTypes = () => typeEl.replaceChildren(h('label', { class: 'lbl' }, 'Jalankan model dengan'), h('div', { class: 'types-row' }, (kind !== 'chat' ? [...RT_ORDER, 'comfy'] : RT_ORDER).map((k) => h('button', { class: `type ${via === k ? 'sel' : ''}`, type: 'button', onclick: () => { if (via !== k) { via = k; draw(); } } }, sign(RT[k], 'sm'), h('b', {}, kind !== 'chat' && k === 'llama.cpp' ? 'Bawaan NeVa' : RT[k].name), h('span', {}, kind !== 'chat' ? MEDIA_NOTE[k] : TYPE_NOTE[k])))));

  // ----- tipe API -----
  // Model API umumnya punya konteks besar: pilihan & bawaan berbeda dari model lokal.
  const apiCtx = h('select', { class: 'inp' }, [8192, 32768, 65536, 128000, 200000, 1000000].map((n) => h('option', { value: n, selected: n === 128000 }, `${n.toLocaleString('id-ID')} token`)));
  const apiHost = () => { try { return new URL(apiUrl.value.trim()).host; } catch { return ''; } };
  const loadApi = async () => {
    apiErr = null; apiLoading = true; drawApi();
    try { const r = await postGuarded('/api/models/api-list', { baseUrl: apiUrl.value.trim(), apiKey: apiKey.value.trim() }); if (!r) { apiLoading = false; drawApi(); draw(true); return; } apiList = r.models; if (!apiList.length) apiErr = 'Server tidak mengembalikan daftar model. Ketik nama modelnya secara manual.'; }
    catch (e) { apiErr = e.message; apiList = apiList || []; }
    apiLoading = false; drawApi(); draw(true);
  };
  const addManual = () => { const v = apiManual.value.trim(); if (!v) return; apiList = apiList || []; if (!apiList.includes(v)) apiList.unshift(v); apiSel.add(v); apiManual.value = ''; drawApi(); draw(true); };
  const drawApi = () => {
    const list = (apiList || []).filter((n) => !apiQ || n.toLowerCase().includes(apiQ.toLowerCase()));
    apiBox.replaceChildren(
      h('div', { class: 'field' }, h('label', {}, 'Penyedia'),
        h('select', { class: 'inp', onchange: (e) => { provider = e.target.value; const pr = PROVIDERS.find((x) => x[0] === provider); apiUrl.value = pr[2]; apiList = null; apiSel = new Set(); apiErr = null; drawApi(); draw(true); (provider === 'custom' ? apiUrl : apiKey).focus(); } }, PROVIDERS.map(([k, l]) => h('option', { value: k, selected: k === provider }, l)))),
      h('div', { class: 'field' }, h('label', {}, 'Alamat API'), apiUrl, h('span', { class: 'hl' }, 'Alamat dasar yang kompatibel dengan OpenAI (biasanya berakhiran /v1).')),
      h('div', { class: 'field' }, h('label', {}, 'Kunci API'), apiKey, h('span', { class: 'hl' }, 'Disimpan di folder data NeVa dan hanya dikirim ke alamat di atas. Server lokal seperti LM Studio biasanya tanpa kunci.')),
      h('div', { class: 'field' }, h('button', { class: 'btn', type: 'button', disabled: apiLoading || !apiUrl.value.trim(), onclick: loadApi }, apiLoading ? h('span', { class: 'spin' }) : icon('refresh'), apiList ? 'Muat ulang daftar model' : 'Ambil daftar model')),
      apiErr ? h('div', { class: 'callout err' }, apiErr) : null,
      apiList && apiList.length ? h('div', { class: 'field' }, h('label', {}, `Model tersedia (${apiList.length})`),
        apiList.length > 8 ? h('input', { class: 'inp', placeholder: 'Cari model', value: apiQ, oninput: (e) => { apiQ = e.target.value; drawApi(); const i = apiBox.querySelector('input[placeholder="Cari model"]'); i?.focus(); i?.setSelectionRange(apiQ.length, apiQ.length); } }) : null,
        h('div', { class: 'list apilist' }, list.length ? list.map((n) => {
          const cb = h('input', { type: 'checkbox', checked: apiSel.has(n), onchange: () => { cb.checked ? apiSel.add(n) : apiSel.delete(n); draw(true); } });
          return h('label', { class: 'li' }, cb, h('div', { class: 'grow' }, h('b', { class: 'mono' }, n)));
        }) : [h('div', { class: 'li muted' }, 'Tidak ada yang cocok.')])) : null,
      h('div', { class: 'field' }, h('label', {}, 'Atau ketik nama model'), h('div', { class: 'inline' }, apiManual, h('button', { class: 'btn', type: 'button', onclick: addManual }, icon('plus'), 'Tambah')),
        h('span', { class: 'hl' }, 'Pakai ini bila penyedia tidak menampilkan daftar model. Tekan Enter untuk menambah.')),
      h('details', {}, h('summary', { style: { cursor: 'pointer', margin: '6px 0 10px', fontWeight: 600 } }, 'Pengaturan lanjutan'),
        h('div', { class: 'field' }, h('label', {}, 'Ukuran konteks'), apiCtx, h('span', { class: 'hl' }, 'Batas riwayat percakapan yang dikirim NeVa ke model. Bawaan 128.000 token cocok untuk kebanyakan model API; kecilkan bila penyedia membatasi.'))),
      h('label', { class: 'inline' }, makeActive, 'Jadikan model aktif setelah ditambahkan'));
  };
  const addApi = async () => {
    busy = true; draw(true);
    try {
      const names = [...apiSel];
      const added = await postGuarded('/api/models/add-api', { baseUrl: apiUrl.value.trim(), apiKey: apiKey.value.trim(), names, ctx: Number(apiCtx.value), makeActive: makeActive.checked });
      if (!added) { busy = false; draw(true); return; }
      await refresh(); busy = false; toast(`${names.length} model API ditambahkan`, 'ok'); done(true, 'api');
    } catch (e) { busy = false; draw(true); apiErr = e.message; drawApi(); }
  };
  const draw = (keep) => {
    drawKind(); drawTypes();
    const isMedia = kind !== 'chat';
    mediaHost.hidden = !isMedia; foot.hidden = isMedia;
    if (isMedia) { tabsEl.hidden = linkField.hidden = fileField.hidden = out.hidden = apiBox.hidden = true; media.render(); return; }
    const isApi = via === 'api';
    tabsEl.hidden = isApi; linkField.hidden = isApi || tab !== 'link'; fileField.hidden = isApi || tab !== 'file'; out.hidden = isApi; apiBox.hidden = !isApi;
    if (isApi) {
      if (!keep) drawApi();
      const n = apiSel.size;
      foot.replaceChildren(cancel(), h('button', { class: 'btn pri', type: 'button', disabled: busy || !n || !apiUrl.value.trim(), onclick: addApi }, icon('plus'), n ? `Tambah ${n} model` : 'Tambah model'));
      return;
    }
    tabsEl.replaceChildren(...[['link', 'link', 'Dari tautan'], ['file', 'folder', 'Dari file GGUF']].map(([k, ic, l]) => h('button', { class: tab === k ? 'on' : '', onclick: () => tab !== k && setTab(k) }, icon(ic), l)));
    const go = tab === 'link' ? check : checkFile;
    foot.replaceChildren(cancel(),
      info ? h('button', { class: 'btn pri', disabled: busy || (tab === 'link' ? !sel : !info.complete || (modeOf() === 'copy' && info.freeBytes != null && info.freeBytes < info.size * 1.05)), onclick: () => install(false) }, icon(tab === 'link' ? 'download' : 'check'), tab === 'link' ? 'Unduh & pasang' : via === 'ollama' ? 'Daftarkan ke Ollama' : modeOf() === 'link' ? 'Pasang (pakai di tempat)' : 'Salin & pasang') : h('button', { class: 'btn pri', onclick: go }, tab === 'link' ? 'Periksa tautan' : 'Periksa berkas'));
    if (!info) return;
    if (tab === 'link') {
      const cur = info.variants.find((x) => x.key === sel); const free = info.freeBytes; const need = cur?.size || 0;
      out.replaceChildren(
        h('div', { class: 'field' }, h('label', {}, info.repo ? `Repo: ${info.repo}` : 'Berkas langsung'), info.variants.length > 1 || info.needsPick ? h('span', { class: 'hl' }, 'Pilih kuantisasi (lebih kecil = lebih ringan, sedikit kurang akurat):') : null,
          h('div', {}, info.variants.map((v) => h('div', { class: `variant ${v.key === sel ? 'sel' : ''}`, onclick: () => { sel = v.key; name.value = v.suggestedName; draw(); } },
            h('input', { type: 'radio', checked: v.key === sel, name: 'v' }), h('div', { class: 'nm' }, h('b', {}, v.quant || '—'), h('span', { class: 'muted' }, ` ${v.name}`), v.parts > 1 ? h('span', { class: 'tag', style: { marginLeft: '6px' } }, `${v.parts} pecahan`) : null), h('b', {}, v.sizePretty), !v.complete ? h('span', { class: 'tag' }, 'tidak lengkap') : null)))),
        free != null && need ? h('div', { class: `callout ${free < need * 1.05 ? 'err' : ''}` }, `Ukuran ${cur.sizePretty} · ruang disk tersisa ${bytes(free)}${free < need * 1.05 ? ' — TIDAK CUKUP.' : '.'}`) : null,
        ...common(cur));
      return;
    }
    const free = info.freeBytes;
    out.replaceChildren(
      h('div', { class: 'callout' }, h('b', {}, info.name), ` · ${info.quant || 'kuantisasi tidak terdeteksi'} · ${info.sizePretty}${info.parts.length > 1 ? ` · ${info.parts.length} pecahan terdeteksi lengkap` : ''}`),
      !info.complete ? h('div', { class: 'callout err' }, `Pecahan belum lengkap, kurang: ${info.missing.join(', ')}. Letakkan semua pecahan di folder yang sama.`) : null,
      modeOf() === 'copy' && free != null ? h('div', { class: `callout ${free < info.size * 1.05 ? 'err' : ''}` }, `Menyalin memakai ${info.sizePretty} ruang disk (tersisa ${bytes(free)})${free < info.size * 1.05 ? ' — TIDAK CUKUP. Centang "Pakai di tempat" agar berkas tidak disalin.' : '.'}`) : null,
      via === 'ollama' ? h('div', { class: 'callout warn' }, 'Jangan hapus atau pindahkan berkas aslinya sebelum model terdaftar di Ollama (proses berikut selesai).') : null,
      mmBox(),
      via !== 'ollama' ? h('label', { class: 'inline', style: { marginBottom: '10px' } }, inPlace, 'Pakai di tempat — jangan salin berkas (hemat disk). Berkas aslinya tidak boleh dipindah atau dihapus selama modelnya dipakai.') : null,
      ...common());
  };
  // Model vision (mis. Inkling) = GGUF utama + proyektor gambar (mmproj) di berkas terpisah.
  const mmChosen = () => (tab !== 'file' || !info ? null : mmManual || (mmChk?.checked && mmSel?.value) || null);
  const mmBox = () => {
    const cands = info?.mmprojCandidates || [];
    if (!cands.length && !mmManual) {
      return h('div', { class: 'field' }, h('label', {}, 'Proyektor gambar (mmproj) — opsional'),
        h('button', { class: 'btn', type: 'button', onclick: () => pickPath(info.path, (p) => { mmManual = p; draw(true); }) }, icon('folder'), 'Pilih berkas mmproj…'),
        h('span', { class: 'hl' }, 'Hanya untuk model vision (bisa melihat gambar). Tidak ada berkas “mmproj…gguf” di folder yang sama, jadi pilih manual kalau modelmu butuh.'));
    }
    if (mmManual) {
      return h('div', { class: 'callout' }, h('b', {}, 'Proyektor gambar: '), mmManual.split(/[\\/]/).pop(), ' ', h('button', { class: 'btn', type: 'button', onclick: () => { mmManual = ''; draw(true); } }, 'Lepas'));
    }
    return h('div', { class: 'field' },
      h('label', { class: 'inline' }, mmChk, h('span', {}, h('b', {}, 'Sertakan proyektor gambar (mmproj)'), ' — ditemukan di folder yang sama; dibutuhkan agar model bisa melihat gambar.')),
      cands.length > 1 && mmChk.checked ? mmSel : null,
      via === 'ollama' && mmChk.checked ? h('span', { class: 'hl' }, 'Didaftarkan bersama modelnya ke Ollama. Kalau Ollama versi ini menolak mmproj terpisah, model tetap terdaftar tanpa gambar dan kamu diberi tahu (gambar tetap bisa lewat llama.cpp).') : null);
  };
  const install = async (force) => {
    busy = true; draw();
    try {
      const common = { via, name: name.value.trim(), ctx: Number(ctx.value), gpuLayers: gpu.value === '' ? null : Number(gpu.value), makeActive: makeActive.checked, continuation, force };
      if (tab === 'link') await post('/api/models/install', { input: url.value.trim(), variantKey: sel, withMmproj: mm.checked, ...common });
      else await post('/api/models/import-local', { path: info.path, mode: modeOf(), mmproj: mmChosen(), ...common });
      busy = false; toast('Pemasangan dimulai — pantau di kolom Sedang berjalan', 'ok'); done(true);
    } catch (e) {
      busy = false; draw();
      if (e.code === 'DUPLICATE') { if (await confirmBox('Sudah terpasang', `${e.message} Pasang salinan lagi?`, 'Pasang lagi', false)) return install(true); return; }
      out.prepend(h('div', { class: 'callout err' }, e.message));
    }
  };
  url.addEventListener('paste', () => setTimeout(check, 30));
  url.addEventListener('keydown', (e) => { if (e.key === 'Enter') check(); });
  url.addEventListener('input', debounce(() => { if (tab === 'link' && !info && /^(https?:\/\/|hf\.co\/|[\w.-]+\/[\w.-]+)/.test(url.value.trim()) && url.value.trim().length > 12) check(); }, 900));
  filePath.addEventListener('keydown', (e) => { if (e.key === 'Enter') checkFile(); });
  filePath.addEventListener('paste', () => setTimeout(checkFile, 30));
  apiManual.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); addManual(); } });
  apiUrl.addEventListener('change', () => { apiList = null; apiSel = new Set(); apiErr = null; drawApi(); draw(true); });
  draw();
  if (prefill) check();
  return { el, focus: () => (via === 'api' ? apiUrl : tab === 'link' ? url : filePath).focus() };
}

// Penelusur berkas GGUF di komputer (jalan di sisi server, jadi bisa melihat semua drive/hardisk).
export function pickPath(start, onPick, { folder = false, title = null, lead = null, ext = '' } = {}) {
  const pathIn = h('input', { class: 'inp mono', placeholder: 'ketik path folder lalu Enter' });
  const list = h('div', { class: 'list', style: { maxHeight: '46vh', overflow: 'auto' } });
  const sel = { file: null };
  const pickBtn = h('button', { class: 'btn pri', disabled: !folder, onclick: () => { md.close(); onPick(folder ? cur.path : sel.file); } }, folder ? 'Pilih folder ini' : 'Pilih berkas ini');
  const upBtn = h('button', { class: 'btn', onclick: () => go(cur.parent) }, '↑ Naik');
  const newName = h('input', { class: 'inp', placeholder: 'nama folder baru', style: { maxWidth: '220px' } });
  const mkBtn = h('button', { class: 'btn', onclick: async () => { const n = newName.value.trim(); if (!n || !cur.path) return; try { const r = await post('/api/fs/mkdir', { parent: cur.path, name: n }); newName.value = ''; await go(r.path); } catch (e) { toast(e.message, 'err'); } } }, icon('plus'), 'Buat folder');
  let cur = { path: '', parent: null };
  const row = (ic, title, sub, on, dbl, cls = '') => h('div', { class: `li ${cls}`, style: { cursor: 'pointer' }, onclick: on, ondblclick: dbl }, icon(ic), h('div', { class: 'grow' }, h('b', { style: { fontWeight: 500 } }, title), sub ? h('span', {}, sub) : null));
  async function go(p) {
    sel.file = null; pickBtn.disabled = !folder;
    list.replaceChildren(h('div', { class: 'li muted' }, 'Memuat…'));
    try {
      cur = await get(`/api/fs/browse?path=${encodeURIComponent(p || '')}${ext ? `&ext=${ext}` : ''}`);
      pathIn.value = cur.path; upBtn.disabled = cur.parent == null; if (folder) pickBtn.disabled = !cur.path;
      const items = cur.path === '' ? cur.roots.map((r) => row(r.kind === 'drive' ? 'box' : 'folder', r.name, r.path, () => go(r.path))) :
        cur.entries.filter((e) => !folder || e.type === 'dir').map((e) => e.type === 'dir' ? row('folder', e.name, '', () => go(e.path)) :
          row('file', e.name, bytes(e.size), (ev) => { list.querySelectorAll('.li').forEach((x) => (x.style.background = '')); ev.currentTarget.style.background = 'var(--accent-soft)'; sel.file = e.path; pickBtn.disabled = false; }, () => { md.close(); onPick(e.path); }));
      list.replaceChildren(...(items.length ? items : [h('div', { class: 'li muted' }, cur.path === '' ? 'Tidak ada lokasi.' : ext ? 'Tidak ada folder atau berkas model di sini.' : 'Tidak ada folder atau berkas .gguf di sini.')]));
    } catch (e) { list.replaceChildren(h('div', { class: 'li', style: { color: 'var(--danger)' } }, e.message)); }
  }
  pathIn.addEventListener('keydown', (e) => { if (e.key === 'Enter') go(pathIn.value.trim()); });
  const md = modal(h('div', {}, h('h2', {}, title || (folder ? 'Pilih folder' : 'Pilih berkas model (.gguf)')), h('p', { class: 'lead' }, lead || (folder ? 'Telusuri drive dan hardisk, masuk ke folder tujuan, lalu tekan “Pilih folder ini”. Perlu folder baru? Ketik namanya lalu tekan “Buat folder”.' : 'Telusuri drive dan hardisk. Hanya folder dan berkas .gguf yang ditampilkan. Klik dua kali pada berkas untuk memilihnya.')),
    h('div', { class: 'inline', style: { marginBottom: '10px' } }, upBtn, h('button', { class: 'btn', onclick: () => go('') }, 'Drive & lokasi'), pathIn), folder ? h('div', { class: 'inline', style: { marginBottom: '10px' } }, newName, mkBtn) : null, list,
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => md.close() }, 'Batal'), pickBtn)));
  const s0 = (start || '').trim();
  go(s0 ? s0.replace(/[\\/][^\\/]*\.gguf$/i, '') : '');
}

// ---------- halaman Model: dua halaman — Terpasang | Tambah & unduhan ----------
export function mountModels(main, sub = 'terpasang') {
  const page = sub === 'tambah' || sub === 'gambar' ? sub : 'terpasang';
  const tabsBox = h('div'); const body = h('div');
  const root = h('div', { class: 'page' }, h('div', { class: 'page-in' },
    h('h1', {}, 'Model'),
    h('p', { class: 'lead' }, page === 'gambar' ? 'Mesin dan model untuk membuat gambar atau video. Terpisah dari model chat.' : page === 'tambah' ? 'Tambahkan model baru dan pantau yang sedang diunduh atau dipasang.' : 'Model AI yang dipakai NeVa, dipisah menurut cara menjalankannya: llama.cpp, Ollama, atau API.'),
    tabsBox, body));
  main.replaceChildren(h('div', { class: 'topbar' }, h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')), h('h1', {}, '')), root);

  const drawTabs = () => {
    const running = S.state.jobs.filter((j) => ACTIVE.includes(j.state)).length;
    const t = (k, label, n, hl) => h('button', { class: page === k ? 'on' : '', onclick: () => { location.hash = k === 'terpasang' ? '#/model' : `#/model/${k}`; } }, label, n ? h('span', { class: `cnt ${hl ? 'live' : ''}` }, n) : null);
    tabsBox.replaceChildren(h('div', { class: 'tabs' }, t('terpasang', 'Terpasang', S.state.models.length), t('tambah', 'Tambah & unduhan', running, true), t('gambar', 'Gambar & video')));
  };
  drawTabs();
  const offs = [];
  if (page === 'gambar') {
    offs.push(mountImageModels(body), on('state', drawTabs));
  } else if (page === 'terpasang') {
    const ui = installedView(body);
    offs.push(on('state', () => { drawTabs(); ui.draw(); }), on('engine', () => ui.draw()));
  } else {
    const ui = addView(body);
    offs.push(on('job', () => { drawTabs(); ui.drawJobs(); }), on('state', () => { drawTabs(); ui.drawJobs(); }));
  }
  return () => offs.forEach((o) => o());
}

// ===== Halaman 1: Terpasang =====
// Susunan bento: [model aktif] + [tiga petak mesin = filter], lalu grid kartu model, lalu petak penyimpanan.
let fltRt = 'semua'; let fltQ = '';
const run = (fn) => (ev) => { const b = ev.currentTarget; b.disabled = true; Promise.resolve(fn()).catch((x) => toast(x.message, 'err')).finally(() => { b.disabled = false; }); };
const tbtn = (label, ic, fn, cls = '') => h('button', { class: `btn sm ${cls}`, onclick: run(fn) }, icon(ic), label);

// Kemampuan membuat gambar/video/SVG: ditampilkan apa adanya dari bukti (isi berkas, laporan server, uji nyata), bukan tebakan.
const CAP_LABEL = { image: 'Gambar', video: 'Video', svg: 'SVG' };
function capState(m, k) {
  if (Array.isArray(m.mediaOut)) return { v: m.mediaOut.includes(k), why: 'ditandai olehmu' };
  const c = m.caps && m.caps[k];
  return c && typeof c.v === 'boolean' ? { v: c.v, why: c.why || '' } : null;
}
const capsLine = (m) => h('div', { class: 'small muted caps-line' }, ['image', 'video', 'svg'].map((k) => {
  const st = capState(m, k);
  const none = k === 'svg' ? 'diuji otomatis saat kamu meminta gambar di chat' : 'belum dicek — tekan “Cek kemampuan”';
  return h('span', { class: 'cap-chip', style: 'margin-right:14px', title: st ? st.why : none }, `${CAP_LABEL[k]}: ${st ? (st.v ? 'bisa' : 'tidak') : 'belum diketahui'}`);
}));
const ibtn = (label, ic, fn, cls = '') => h('button', { class: `btn sm ico ${cls}`, title: label, 'aria-label': label, onclick: run(fn) }, icon(ic));

function installedView(box) {
  const top = h('div', { class: 'mx-top' }); const bar = h('div', { class: 'mx-bar' }); const listBox = h('div'); const store = h('div');
  box.replaceChildren(top, bar, listBox, store);

  const drawTop = () => {
    const ms = S.state.models; const active = S.state.settings.activeModel;
    top.replaceChildren(heroTile(ms.find((m) => m.id === active), ms.length), runtimeTiles(ms));
  };
  const drawBar = () => {
    const ms = S.state.models; const shownN = fltRt === 'semua' ? ms.length : ms.filter((m) => rtOf(m).key === fltRt).length;
    const q = h('input', { class: 'inp', placeholder: 'Cari nama, repo, atau kuantisasi', value: fltQ, 'aria-label': 'Cari model', oninput: (e) => { fltQ = e.target.value; drawList(); } });
    bar.replaceChildren(
      h('div', { class: 'mx-title' }, h('h2', {}, fltRt === 'semua' ? 'Semua model' : `Model ${RT[fltRt].name}`), h('span', { class: 'cnt' }, shownN),
        fltRt !== 'semua' ? h('button', { class: 'mx-clear', onclick: () => { fltRt = 'semua'; draw(); } }, icon('x'), 'Tampilkan semua') : null),
      h('div', { class: 'grow' }),
      h('div', { class: 'mdl-search' }, icon('search'), q),
      h('button', { class: 'btn pri', onclick: () => { location.hash = '#/model/tambah'; } }, icon('plus'), 'Tambah model'));
  };
  const drawList = () => {
    const ms = S.state.models; const active = S.state.settings.activeModel; const q = fltQ.trim().toLowerCase();
    if (!ms.length) {
      listBox.replaceChildren(h('div', { class: 'empty mdl-zero' },
        h('div', { class: 'duo' }, RT_ORDER.map((k) => sign(RT[k]))),
        h('b', {}, 'Belum ada model'),
        'Tidak ada yang terpasang otomatis. Tambahkan lewat tautan Hugging Face, pilih file GGUF yang sudah ada di disk, pakai model dari Ollama, atau hubungkan model online lewat API (OpenAI, OpenRouter, dll.).',
        h('div', { style: { marginTop: '14px' } }, h('button', { class: 'btn pri', onclick: () => { location.hash = '#/model/tambah'; } }, icon('plus'), 'Tambah model'))));
      return;
    }
    const hit = (m) => !q || [m.name, m.repo, m.quant, m.apiName].filter(Boolean).some((s) => String(s).toLowerCase().includes(q));
    const shown = ms.filter((m) => (fltRt === 'semua' || rtOf(m).key === fltRt) && hit(m))
      .sort((a, b) => (b.id === active) - (a.id === active) || (b.loaded === true) - (a.loaded === true));
    if (!shown.length) {
      listBox.replaceChildren(h('div', { class: 'rt-empty' }, fltRt !== 'semua' && !q ? [sign(RT[fltRt], 'sm'), h('div', { class: 'grow' }, `Belum ada model ${RT[fltRt].name}.`),
        h('button', { class: 'btn sm', onclick: () => { wantVia = fltRt; location.hash = '#/model/tambah'; } }, icon('plus'), 'Tambah model')] : 'Tidak ada model yang cocok dengan pencarianmu.'));
      return;
    }
    listBox.replaceChildren(h('div', { class: 'mx-grid' }, shown.map((m) => modelCard(m, active))));
  };
  const drawStore = () => {
    const rows = [];
    if (fltRt === 'semua' || fltRt === 'llama.cpp') rows.push(folderRow(RT['llama.cpp'], 'Folder model', S.state.modelsDir, 'models'));
    if (fltRt === 'semua' || fltRt === 'ollama') rows.push(folderRow(RT.ollama, 'Folder GGUF hasil unduhan (boleh dihapus/dibiarkan)', S.state.ollamaDir, 'ollamaGguf'));
    store.replaceChildren(rows.length ? h('section', { class: 'mx-store' }, h('h3', {}, icon('folder'), 'Penyimpanan'), ...rows) : '');
  };
  const draw = () => { drawTop(); drawBar(); drawList(); drawStore(); };
  draw();
  return { draw };
}

function folderRow(rt, label, path, which) {
  return h('div', { class: 'mx-folder' }, sign(rt, 'sm'),
    h('div', { class: 'mx-fp' }, h('span', { class: 'k' }, `${rt.name} · ${label}`), h('code', { class: 'mono' }, path || '—')),
    tbtn('Ubah lokasi…', 'folder', () => changeLocation(which)),
    tbtn('Buka folder', 'folder', () => post('/api/open-models-dir', which === 'models' ? {} : { which: 'ollama' })));
}

// Kartu besar: model yang sedang dipakai agen.
function heroTile(m, total) {
  if (!m) {
    return h('section', { class: 'mx-hero none' }, h('span', { class: 'eyebrow' }, 'Model aktif'),
      h('h2', {}, total ? 'Belum ada model yang dipilih' : 'Belum ada model'),
      h('p', {}, total ? 'Pilih satu dari daftar di bawah lewat tombol “Jadikan aktif”, supaya agen tahu harus bicara lewat model yang mana.' : 'Tambahkan model pertamamu untuk mulai memakai NeVa.'),
      total ? null : h('div', {}, h('button', { class: 'btn pri', onclick: () => { location.hash = '#/model/tambah'; } }, icon('plus'), 'Tambah model')));
  }
  const rt = rtOf(m); const isApi = m.via === 'api';
  const spec = (k, v) => h('div', { class: 'spec' }, h('span', { class: 'k' }, k), h('b', {}, v));
  const specs = isApi ? [spec('Server', m.apiHost || '—'), spec('Kunci', m.hasKey ? 'Tersimpan' : 'Tanpa kunci'), spec('Konteks', m.ctx.toLocaleString('id-ID'))]
    : [spec('Kuantisasi', m.quant || '—'), spec('Ukuran', m.size ? bytes(m.size) : '—'), spec('Konteks', m.ctx.toLocaleString('id-ID'))];
  const state = m.missing ? ['bad', 'Berkas tidak ditemukan'] : isApi ? ['ok', 'Lewat jaringan'] : m.loaded ? ['ok', 'Sudah di memori'] : ['idle', 'Belum dimuat ke memori'];
  return h('section', { class: `mx-hero ${rt.cls}` },
    h('div', { class: 'hero-head' }, sign(rt, 'lg'), h('div', { class: 'grow' }, h('span', { class: 'eyebrow' }, `Model aktif · ${rt.name}`), h('h2', { title: m.name }, m.name)),
      h('span', { class: `mdl-live ${state[0]}` }, h('i'), state[1])),
    h('div', { class: 'specs' }, specs),
    capsLine(m),
    h('div', { class: 'hero-act' },
      tbtn('Cek kemampuan', 'bolt', async () => {
        const r = await post(`/api/models/${m.id}/caps`);
        const img = r && r.caps && r.caps.image;
        toast(img && typeof img.v === 'boolean' ? `Gambar: ${img.v ? 'bisa' : 'tidak'} (${img.why})` : 'Belum ada bukti kemampuan gambar/video dari berkas atau server.');
        if (r && r.canProbeImage && !(img && typeof img.v === 'boolean')
          && await confirmBox('Uji membuat gambar?', 'Server tidak menyebut kemampuan modelnya, jadi NeVa perlu benar-benar meminta satu gambar kecil. Ini bisa dikenai biaya oleh penyedia API.', 'Uji sekarang', false)) {
          const t = await postGuarded(`/api/models/${m.id}/caps/probe-image`);
          if (t) toast(t.note, t.ok ? 'ok' : undefined);
        }
        await refresh();
      }),
      isApi ? tbtn('Uji koneksi', 'bolt', async () => { const r = await postGuarded(`/api/models/${m.id}/test`); if (!r) return; toast(r.note || `Terhubung ke ${r.host}${r.listed === false ? ' — nama model tidak ada di daftar server' : ''}`, r.listed === false ? undefined : 'ok'); }, 'pri')
        : m.missing ? null
        : m.loaded ? tbtn('Bongkar dari memori', 'x', async () => { await post('/api/engine/unload'); await refresh(); })
        : tbtn('Muat sekarang', 'bolt', async () => { toast(`Memuat ${m.name}…`); await post(`/api/models/${m.id}/load`); toast(`${m.name} siap`, 'ok'); await refresh(); }, 'pri'),
      m.source === 'local' || isApi ? tbtn('Atur', 'gear', () => editModel(m)) : null));
}

// Tiga petak mesin: status singkat + tindakan mesin; klik petak = saring daftar.
function runtimeTiles(ms) {
  const e = S.state.engine; const set = S.state.settings;
  const st = { idle: 'Siaga', loading: 'Memuat…', ready: 'Siap', error: 'Galat' }[e.state] || e.state;
  const ollamaName = ms.find((m) => m.id === e.ollamaModelId)?.name;
  const llamaName = ms.find((m) => m.id === e.modelId)?.name || e.modelId;
  const actNow = ms.find((m) => m.id === set.activeModel); const inUse = (k) => (actNow ? (actNow.via || 'llama.cpp') === k : false);
  const n = (k) => ms.filter((m) => rtOf(m).key === k).length;
  const info = {
    'llama.cpp': [e.binary ? `Mesin ${st.toLowerCase()}${e.state === 'ready' && llamaName ? ` · ${llamaName}` : ''}${e.nvidia ? ' · GPU NVIDIA' : ''}` : 'Mesin belum terpasang',
      [tbtn(e.binary ? 'Perbarui mesin' : 'Pasang mesin', 'download', () => post('/api/engine/install').then(() => toast('Mengunduh mesin…', 'ok'))),
        e.state === 'ready' ? ibtn('Bongkar dari memori', 'x', () => post('/api/engine/unload').then(refresh)) : null]],
    ollama: [ollamaName ? `Dimuat: ${ollamaName}` : 'Dikelola oleh Ollama', [h('code', { class: 'mono url' }, set.engine.ollamaUrl), ollamaName ? ibtn('Bongkar dari memori', 'x', () => post('/api/engine/unload').then(refresh)) : null]],
    api: ['Server lain, tanpa memori komputer', []],
  };
  return h('div', { class: 'mx-rts' }, RT_ORDER.map((k) => {
    const rt = RT[k]; const on = fltRt === k;
    return h('div', { class: `mx-rt ${rt.cls} ${on ? 'on' : ''}` },
      h('button', { class: 'mx-rt-main', 'aria-pressed': on, title: on ? 'Tampilkan semua' : `Hanya tampilkan ${rt.name}`, onclick: () => { fltRt = on ? 'semua' : k; emit('state'); } },
        sign(rt), h('div', { class: 'tx' }, h('b', {}, rt.name, h('span', { class: 'cnt' }, n(k)), inUse(k) ? h('span', { class: 'badge' }, 'dipakai') : null), h('span', { class: 'sub' }, info[k][0]))),
      h('div', { class: 'mx-rt-act' }, info[k][1]));
  }));
}

function modelCard(m, active) {
  const isActive = m.id === active; const isApi = m.via === 'api'; const rt = rtOf(m);
  const sub = m.ollamaGone ? 'Model tidak ada lagi di Ollama NeVa dan file GGUF-nya tidak disimpan. Pilih file GGUF-nya atau tambahkan lagi lewat tautan.' : m.missing ? 'Berkas dipindah, dihapus, atau hardisk belum tersambung.' : isApi ? (m.apiName && m.apiName !== m.name ? m.apiName : '') : m.repo || (m.apiName && m.apiName !== m.name ? m.apiName : '');
  const spec = (k, v) => h('div', { class: 'spec' }, h('span', { class: 'k' }, k), h('b', {}, v));
  const specs = isApi ? [spec('Server', m.apiHost || '—'), spec('Kunci', m.hasKey ? 'Tersimpan' : 'Tanpa kunci'), spec('Konteks', m.ctx.toLocaleString('id-ID'))]
    : [spec('Kuantisasi', m.quant || '—'), spec('Ukuran', m.size ? bytes(m.size) : '—'), spec('Konteks', m.ctx.toLocaleString('id-ID'))];
  const flags = [m.loaded ? h('span', { class: 'tag ok' }, 'di memori') : null, m.linked ? h('span', { class: 'tag' }, 'di lokasi asli') : null,
    m.inOllama ? h('span', { class: 'tag ok' }, 'sudah di Ollama') : null, m.ollamaOnly && m.inOllama ? h('span', { class: 'tag' }, 'hanya di Ollama') : null, m.missing ? h('span', { class: 'tag bad' }, m.ollamaGone ? 'hilang dari Ollama' : 'berkas tidak ditemukan') : null];
  return h('article', { class: `mcard ${rt.cls} ${isActive ? 'act' : ''} ${m.missing ? 'miss' : ''}` },
    h('div', { class: 'mc-head' }, sign(rt), h('div', { class: 'mc-t' }, h('div', { class: 'nm', title: m.name }, m.name), sub ? h('div', { class: `msub ${m.missing ? 'bad' : ''}`, title: sub }, sub) : null),
      isActive ? h('span', { class: 'badge solid' }, 'Aktif') : null),
    h('div', { class: 'specs' }, specs),
    flags.some(Boolean) ? h('div', { class: 'mf' }, flags) : null,
    h('div', { class: 'mc-act' },
      m.missing ? tbtn(m.ollamaGone ? 'Pilih file GGUF…' : 'Cari berkas…', 'folder', () => pickPath('', async (p) => { try { await post(`/api/models/${m.id}/relink`, { path: p }); toast('Lokasi baru tersimpan', 'ok'); await refresh(); } catch (e) { toast(e.message, 'err'); } }), 'pri') : null,
      !isActive ? tbtn('Jadikan aktif', 'check', async () => { await put('/api/settings', { activeModel: m.id }); await refresh(); }, 'pri') : null,
      isApi ? tbtn('Uji koneksi', 'bolt', async () => { const r = await postGuarded(`/api/models/${m.id}/test`); if (!r) return; toast(r.note || `Terhubung ke ${r.host}${r.listed === false ? ' — nama model tidak ada di daftar server' : ''}`, r.listed === false ? undefined : 'ok'); })
        : !m.loaded ? (m.missing ? null : tbtn('Muat', 'bolt', async () => { toast(`Memuat ${m.name}…`); await post(`/api/models/${m.id}/load`); toast(`${m.name} siap`, 'ok'); await refresh(); })) : tbtn('Bongkar', 'x', async () => { await post('/api/engine/unload'); await refresh(); }),
      m.via === 'ollama' && !m.missing && (m.inOllama || m.source === 'ollama') ? tbtn('Ekstrak', 'download', () => extractModel(m)) : null,
      h('div', { class: 'grow' }),
      m.source === 'local' || isApi ? ibtn('Atur', 'gear', () => editModel(m)) : null,
      ibtn('Hapus', 'trash', async () => {
        if (m.source === 'local' && m.via === 'ollama') {
          const save = await askSaveGguf(m);
          if (save === null) return;
          const job = await post(`/api/models/${m.id}/uninstall${save ? '?save=1' : ''}`);
          if (!S.state.jobs.some((x) => x.id === job.id)) S.state.jobs.unshift(job);
          emit('state');
          location.hash = '#/model/tambah';
          return;
        }
        const rel = !m.linked && m.source === 'local' && m.via === 'llama.cpp';
        const why = m.linked ? 'Hanya dihapus dari daftar NeVa — berkas aslimu di hardisk tidak disentuh.'
          : rel ? 'Model dilepas dari NeVa. Berkas GGUF-nya tidak dihapus — dipindah ke folder khusus (_dilepas) di folder model, jadi tidak tampil di aplikasi dan tidak berdampak apa pun. Kamu bisa mengurusnya manual di sana.'
          : m.source === 'local' ? 'Berkas model akan dihapus dari disk.' : 'Hanya dihapus dari daftar NeVa.';
        if (!await confirmBox(`${rel ? 'Lepas' : 'Hapus'} ${m.name}?`, `${why} Prosesnya tampil di halaman Tambah & unduhan.`, rel ? 'Lepas' : 'Hapus', !rel)) return;
        const job = await post(`/api/models/${m.id}/uninstall`);
        if (!S.state.jobs.some((x) => x.id === job.id)) S.state.jobs.unshift(job);
        emit('state');
        location.hash = '#/model/tambah';
      }, 'danger')));
}

// Hapus model Ollama: tanya dulu apakah GGUF-nya mau disimpan (diekstrak ke folder khusus) atau dibuang saja. null = batal.
function askSaveGguf(m) {
  return new Promise((res) => {
    let md;
    const pick = (v) => { res(v); md.close(); };
    const keepNote = m.linked ? 'Berkas GGUF asli yang dulu kamu pilih tidak ikut dihapus, tetap di tempatnya. ' : '';
    md = modal(h('div', {},
      h('h2', {}, `Hapus ${m.name}?`),
      h('p', { class: 'lead' }, `Model akan dihapus dari daftar dan dari Ollama NeVa. ${keepNote}Mau menyimpan file .gguf-nya dulu? NeVa akan mengekstraknya ke folder khusus (_ekstrak) sehingga kamu tidak perlu mengunduh atau mengonversi manual lagi nanti — tapi itu memakai ruang sebesar model${m.size ? ` (± ${bytes(m.size)})` : ''}.`),
      h('div', { class: 'foot' },
        h('button', { class: 'btn', onclick: () => pick(null) }, 'Batal'),
        h('button', { class: 'btn danger', onclick: () => pick(false) }, icon('trash'), 'Hapus saja (hemat ruang)'),
        h('button', { class: 'btn pri', onclick: () => pick(true) }, icon('download'), 'Simpan GGUF, lalu hapus'))), { popup: true, onClose: () => res(null) });
  });
}

// Tombol "Ekstrak" (khusus Ollama): salin model jadi file .gguf di folder khusus. Model di Ollama tidak berubah.
async function extractModel(m) {
  const ok = await confirmBox(`Ekstrak ${m.name}?`, `NeVa menyalin model ini dari Ollama menjadi file .gguf di folder khusus (_ekstrak)${m.size ? `; butuh ruang ± ${bytes(m.size)}` : ''}. Model di Ollama tidak berubah dan tetap bisa dipakai. Prosesnya tampil di halaman Tambah & unduhan.`, 'Ekstrak', false);
  if (!ok) return;
  const job = await post(`/api/models/${m.id}/extract`);
  if (!S.state.jobs.some((x) => x.id === job.id)) S.state.jobs.unshift(job);
  emit('state');
  location.hash = '#/model/tambah';
}

// ===== Halaman 2: Tambah & unduhan =====
function addView(box) {
  const addBox = h('div'); const jobsBox = h('div'); const jobsHead = h('div', { class: 'mdl-sub' });
  box.replaceChildren(h('ol', { class: 'mdl-steps' }, ['Pilih mesin', 'Isi sumber model', 'Pasang & pantau'].map((s, i) => h('li', {}, h('b', {}, i + 1), s))), h('div', { class: 'mdl-cols mdl-add' },
    h('section', { class: 'mdl-tile' }, h('h3', {}, icon('plus'), 'Tambah model chat'), h('p', { class: 'small muted' }, 'Pilih mesin, isi sumbernya, lalu pasang. Unduhan langsung muncul di kolom sebelah. Model gambar dan video ditambahkan dari tab Gambar & video.'), addBox),
    h('section', { class: 'mdl-tile mdl-jobs' }, jobsHead, jobsBox)));
  const mountForm = () => {
    const sv = wantVia; wantVia = null;
    const f = addModelForm({ startVia: sv, done: (ok, kind) => { if (ok && kind === 'api') { location.hash = '#/model'; return; } if (ok) mountForm(); } });
    addBox.replaceChildren(f.el);
  };
  mountForm();
  const drawJobs = () => {
    const jobs = S.state.jobs.filter((j) => j.state !== 'canceled').sort((a, b) => ACTIVE.includes(b.state) - ACTIVE.includes(a.state));
    const run = jobs.filter((j) => ACTIVE.includes(j.state)).length;
    jobsHead.replaceChildren(h('h3', {}, icon('download'), 'Sedang diunduh, dipasang & dihapus', run ? h('span', { class: 'cnt live' }, run) : null));
    if (!jobs.length) { jobsBox.replaceChildren(h('div', { class: 'empty' }, h('b', {}, 'Tidak ada unduhan'), 'Model yang sedang diunduh, disalin, atau dimuat akan tampil di sini lengkap dengan kecepatan dan sisa waktu.')); return; }
    jobsBox.replaceChildren(...jobs.map(jobCard));
  };
  drawJobs();
  return { drawJobs };
}

export function jobProgress(j) {
  if (j.kind === 'uninstall') return j.state === 'ready' ? 1 : (j.stage === 'berkas' || j.stage === 'ekstrak') && j.total ? j.done / j.total : null;
  if (j.stage === 'unduh' || j.stage === 'salin') return j.total ? j.done / j.total : null;
  if (j.stage === 'verifikasi') return j.verifyTotal ? Math.min(1, (j.verified || 0) / j.verifyTotal) : null;
  // Tahap muat/daftar: persen NYATA dari backend (hash berkas, salin, titik progres llama.cpp, keluaran ollama create).
  if (j.stage === 'muat' && j.phase) return j.phase.total ? Math.min(1, (j.phase.done || 0) / j.phase.total) : null;
  if (j.stage === 'mesin') return j.engineTotal ? j.engineDone / j.engineTotal : (j.kind === 'engine' && j.total ? j.done / j.total : null);
  return j.state === 'ready' ? 1 : null;
}

const UNINSTALL_TXT = { queued: 'Mengantre…', preparing: 'Menghapus…', paused: 'Dijeda', error: 'Gagal', ready: 'Selesai dihapus' };
const RELEASE_TXT = { queued: 'Mengantre…', preparing: 'Melepas…', paused: 'Dijeda', error: 'Gagal', ready: 'Selesai dilepas' };
function uninstallCard(j) {
  const running = ['queued', 'preparing'].includes(j.state);
  const idx = j.stages.indexOf(j.stage);
  const p = jobProgress(j);
  const keep = j.keepFiles === true;
  const stageTxt = (st) => (keep && st === 'berkas' ? 'Memindahkan berkas ke folder khusus' : STAGE[st]);
  const closeJob = () => post(`/api/jobs/${j.id}/dismiss`).then(() => { S.state.jobs = S.state.jobs.filter((x) => x.id !== j.id); emit('state'); });
  const acts = [];
  if (j.state === 'paused' || j.state === 'error') acts.push(btn(j.state === 'paused' ? 'Lanjut' : 'Coba lagi', j.state === 'paused' ? 'play' : 'refresh', () => post(`/api/jobs/${j.id}/resume`), true));
  if (j.savedTo && j.state === 'ready') acts.push(btn('Buka folder GGUF', 'folder', () => post('/api/open-models-dir', { which: 'ekstrak' }), true));
  if (!running) acts.push(btn('Tutup', 'x', closeJob));
  return h('div', { class: `job st-${j.state} ${running ? 'run' : ''} ${j.state === 'error' ? 'err' : ''}` },
    h('div', { class: 'job-top' }, h('div', { class: 'job-ic' }, icon('trash')),
      h('div', { class: 'job-t' }, h('h3', { title: j.name }, `${keep ? 'Lepas' : 'Hapus'} ${j.name}`), h('div', { class: 'sub' }, j.saveGguf ? 'Model Ollama dihapus; GGUF-nya disimpan dulu ke folder khusus' : j.deleteFiles === false ? 'Hanya dari daftar NeVa' : keep ? 'Dari daftar; berkas GGUF dipindah, tidak dihapus' : 'Daftar dan berkas model'),
        h('span', { class: `tag st-${j.state} ${j.state === 'ready' ? 'ok' : ''}` }, (keep ? RELEASE_TXT : UNINSTALL_TXT)[j.state] || j.state))),
    h('div', { class: `bar ${p == null && running ? 'indet' : ''}` }, h('i', { style: { width: `${Math.round((p ?? (j.state === 'ready' ? 1 : 0)) * 100)}%` } })),
    j.total ? h('div', { class: 'job-nums' }, num(`${bytes(j.done)} / ${bytes(j.total)}`, j.stage === 'ekstrak' ? 'Tersimpan' : keep ? 'Dipindah' : 'Terhapus'), num(j.removed ? `${j.removed}` : '—', 'Berkas')) : null,
    h('div', { class: 'steps' }, j.stages.map((s, i) => h('div', { class: `s ${i < idx || j.state === 'ready' ? 'done' : i === idx ? 'cur' : ''}` }, stageTxt(s)))),
    j.error ? h('div', { class: 'errtx' }, j.error) : j.note ? h('div', { class: 'note' }, j.note) : null,
    acts.length ? h('div', { class: 'acts' }, acts) : null);
}

const EXTRACT_TXT = { queued: 'Mengantre…', downloading: 'Mengekstrak', paused: 'Dijeda', error: 'Gagal', ready: 'Selesai diekstrak' };
function extractCard(j) {
  const p = jobProgress(j);
  const running = ['queued', 'downloading'].includes(j.state);
  const idx = j.stages.indexOf(j.stage);
  const acts = [];
  if (j.state === 'downloading' || j.state === 'queued') acts.push(btn('Jeda', 'pause', () => post(`/api/jobs/${j.id}/pause`)));
  if (j.state === 'paused') acts.push(btn('Lanjut', 'play', () => post(`/api/jobs/${j.id}/resume`), true));
  if (j.state === 'error') acts.push(btn('Coba lagi', 'refresh', () => post(`/api/jobs/${j.id}/resume`), true));
  if (j.state === 'ready') acts.push(btn('Buka folder GGUF', 'folder', () => post('/api/open-models-dir', { which: 'ekstrak' }), true));
  if (j.state === 'ready') acts.push(btn('Tutup', 'x', () => post(`/api/jobs/${j.id}/dismiss`).then(() => { S.state.jobs = S.state.jobs.filter((x) => x.id !== j.id); emit('state'); })));
  else acts.push(btn('Batalkan', 'x', async () => { if (await confirmBox('Batalkan ekstrak?', 'Salinan yang belum selesai akan dihapus. Model di Ollama tidak terpengaruh.', 'Batalkan')) post(`/api/jobs/${j.id}/cancel`); }, false, 'danger'));
  return h('div', { class: `job st-${j.state} ${running ? 'run' : ''} ${j.state === 'error' ? 'err' : ''}` },
    h('div', { class: 'job-top' }, h('div', { class: 'job-ic' }, icon('download')),
      h('div', { class: 'job-t' }, h('h3', { title: j.name }, `Ekstrak ${j.name}`), h('div', { class: 'sub' }, 'Model Ollama → berkas .gguf di folder khusus; model tidak berubah'),
        h('span', { class: `tag st-${j.state} ${j.state === 'ready' ? 'ok' : ''}` }, EXTRACT_TXT[j.state] || j.state))),
    h('div', { class: `bar ${p == null && running ? 'indet' : ''}` }, h('i', { style: { width: `${Math.round((p ?? (j.state === 'ready' ? 1 : 0)) * 100)}%` } })),
    j.stage === 'salin' ? h('div', { class: 'job-nums' },
      num(p != null ? `${(p * 100).toFixed(1)}%` : '—', 'Selesai'),
      num(`${bytes(j.done)} / ${bytes(j.total)}`, 'Tersalin'),
      num(running && j.speed ? `${bytes(j.speed)}/dtk` : '—', 'Kecepatan'),
      num(running ? eta(j.eta) : '—', 'Sisa waktu')) : null,
    h('div', { class: 'steps' }, j.stages.map((s, i) => h('div', { class: `s ${i < idx || j.state === 'ready' ? 'done' : i === idx ? 'cur' : ''}` }, s === 'salin' ? 'Menyalin' : 'Selesai'))),
    j.error ? h('div', { class: 'errtx' }, j.error) : j.note ? h('div', { class: 'note' }, j.note) : null,
    acts.length ? h('div', { class: 'acts' }, acts) : null);
}

// ---- progres nyata tahap muat: daftar langkah + waktu berjalan ----
const mmss = (s) => { s = Math.max(0, Math.floor(s)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };
let tickerOn = false;
function startTicker() {
  if (tickerOn) return; tickerOn = true;
  setInterval(() => { document.querySelectorAll('[data-since]').forEach((el) => { el.textContent = mmss((Date.now() - Number(el.dataset.since)) / 1000); }); }, 1000);
}
/** Kotak "sampai mana": tiap langkah backend, yang sedang jalan memuat persen / byte-nya sendiri. */
function phaseBox(j) {
  if (!j.subs?.length || j.stage !== 'muat') return null;
  const ph = j.phase;
  const idx = ph ? j.subs.findIndex(([k]) => k === ph.key) : -1;
  const done = j.state === 'ready';
  const pctOf = (x) => (x && x.total ? Math.min(100, (x.done / x.total) * 100) : null);
  const rows = j.subs.map(([k, label], i) => {
    const cur = !done && i === idx; const ok = done || i < idx;
    const p = cur ? pctOf(ph) : null;
    const right = cur ? (p != null ? `${p.toFixed(p < 10 ? 1 : 0)}%` : '…') : ok ? '✓' : '';
    return h('div', { class: `pstep ${ok ? 'p-ok' : cur ? 'p-cur' : ''}` },
      h('span', { class: 'p-dot' }), h('span', { class: 'p-lb' }, cur && ph.label ? ph.label : label), h('span', { class: 'p-rt' }, right));
  });
  startTicker();
  return h('div', { class: 'phase' }, rows,
    ph && ph.startedAt ? h('div', { class: 'ph-det' }, 'Langkah ini sudah berjalan ', h('b', { 'data-since': String(ph.startedAt) }, mmss((Date.now() - ph.startedAt) / 1000))) : null);
}

function jobCard(j) {
  if (j.kind === 'uninstall') return uninstallCard(j);
  if (j.kind === 'extract') return extractCard(j);
  const p = jobProgress(j);
  const running = ['queued', 'downloading', 'verifying', 'preparing', 'loading'].includes(j.state);
  const idx = j.stages.indexOf(j.stage);
  const sub = [j.repo || (j.local ? { link: 'Berkas lokal · dipakai di tempat', copy: 'Berkas lokal · disalin', move: 'Berkas lokal · dipindahkan' }[j.local.mode] : null), j.quant, j.files?.length > 1 ? `${j.files.length} pecahan` : null].filter(Boolean).join(' · ') || (j.kind === 'engine' ? 'Runtime untuk menjalankan model GGUF' : '');
  const acts = [];
  if (j.state === 'downloading' || j.state === 'queued') acts.push(btn('Jeda', 'pause', () => post(`/api/jobs/${j.id}/pause`)));
  if (j.state === 'paused') acts.push(btn('Lanjut', 'play', () => post(`/api/jobs/${j.id}/resume`), true));
  if (j.state === 'error') acts.push(btn(j.installed ? 'Coba muat lagi' : 'Coba lagi', 'refresh', () => post(`/api/jobs/${j.id}/resume`), true));
  if (j.state === 'ready') { acts.push(btn('Mulai chat', 'chat', () => { location.hash = '#/baru'; }, true)); acts.push(btn('Tutup', 'x', () => post(`/api/jobs/${j.id}/dismiss`).then(() => { S.state.jobs = S.state.jobs.filter((x) => x.id !== j.id); emit('state'); }))); }
  if (!['ready'].includes(j.state)) acts.push(btn('Batalkan', 'x', async () => { if (await confirmBox('Batalkan pemasangan?', 'Berkas yang sudah terunduh akan dihapus.', 'Batalkan')) post(`/api/jobs/${j.id}/cancel`); }, false, 'danger'));
  return h('div', { class: `job st-${j.state} ${running ? 'run' : ''} ${j.state === 'error' ? 'err' : ''}` },
    h('div', { class: 'job-top' }, h('div', { class: 'job-ic' }, icon(j.kind === 'engine' ? 'bolt' : 'box')),
      h('div', { class: 'job-t' }, h('h3', { title: j.name }, j.name), h('div', { class: 'sub' }, sub),
        h('span', { class: `tag st-${j.state} ${j.state === 'ready' ? 'ok' : ''}` }, (j.state === 'loading' && j.stateText) || STATE_TXT[j.state] || j.state))),
    h('div', { class: `bar ${p == null && running ? 'indet' : ''}` }, h('i', { style: { width: `${Math.round((p ?? (j.state === 'ready' ? 1 : 0)) * 100)}%` } })),
    j.stage === 'muat' && j.phase ? h('div', { class: 'job-nums' },
      num(p != null ? `${(p * 100).toFixed(p < 0.1 ? 1 : 0)}%` : '…', 'Langkah ini'),
      j.phase.bytes && j.phase.total ? num(`${bytes(j.phase.done)} / ${bytes(j.phase.total)}`, 'Diproses') : null,
      running && j.speed ? num(`${bytes(j.speed)}/dtk`, 'Kecepatan') : null,
      running && j.eta ? num(eta(j.eta), 'Sisa waktu') : null) : null,
    phaseBox(j),
    j.stage === 'unduh' || j.stage === 'salin' || j.stage === 'mesin' ? h('div', { class: 'job-nums' },
      num(p != null ? `${(p * 100).toFixed(1)}%` : '—', 'Selesai'),
      num(j.stage === 'mesin' && j.kind !== 'engine' ? `${bytes(j.engineDone || 0)} / ${bytes(j.engineTotal || 0)}` : `${bytes(j.done)} / ${bytes(j.total)}`, j.stage === 'salin' ? 'Tersalin' : 'Terunduh'),
      num(running && j.speed ? `${bytes(j.speed)}/dtk` : '—', 'Kecepatan'),
      num(running ? eta(j.eta) : '—', 'Sisa waktu')) : null,
    h('div', { class: 'steps' }, j.stages.map((s, i) => h('div', { class: `s ${i < idx || j.state === 'ready' ? 'done' : i === idx ? 'cur' : ''}` }, STAGE[s]))),
    j.error ? h('div', { class: 'errtx' }, j.error) : j.note ? h('div', { class: 'note' }, j.note) : null,
    j.continuation && j.state !== 'ready' ? h('div', { class: 'note' }, '↪ Setelah siap, NeVa melanjutkan perintahmu: ', h('i', {}, `“${j.continuation.text.slice(0, 70)}${j.continuation.text.length > 70 ? '…' : ''}”`)) : null,
    acts.length ? h('div', { class: 'acts' }, acts) : null);
}
const num = (v, l) => h('div', {}, h('b', {}, v), h('span', {}, l));
const btn = (label, ic, fn, pri = false, extra = '') => h('button', { class: `btn sm ${pri ? 'pri' : ''} ${extra}`, onclick: (e) => { const b = e.currentTarget; b.disabled = true; Promise.resolve(fn()).catch((x) => toast(x.message, 'err')).finally(() => { b.disabled = false; }); } }, icon(ic), label);

export async function refresh() { S.state = await get('/api/state'); emit('state'); }

function editApiModel(m) {
  const name = h('input', { class: 'inp', value: m.name });
  const apiName = h('input', { class: 'inp mono', value: m.apiName || '' });
  const base = h('input', { class: 'inp mono', value: m.baseUrl || '' });
  const key = h('input', { class: 'inp mono', type: 'password', autocomplete: 'off', placeholder: m.hasKey ? 'tersimpan — kosongkan bila tidak diubah' : 'tanpa kunci' });
  const ctx = h('input', { class: 'inp', type: 'number', value: m.ctx, min: 512, step: 512 });
  const md = modal(h('div', {}, h('h2', {}, `Atur ${m.name}`), h('p', { class: 'lead' }, 'Model ini berjalan di server lain lewat API.'),
    h('div', { class: 'field' }, h('label', {}, 'Nama di NeVa'), name),
    h('div', { class: 'field' }, h('label', {}, 'ID model di server'), apiName),
    h('div', { class: 'field' }, h('label', {}, 'Alamat API'), base),
    h('div', { class: 'field' }, h('label', {}, 'Kunci API'), key, m.hasKey ? h('button', { class: 'btn sm danger', style: { alignSelf: 'flex-start' }, onclick: async () => { await patch(`/api/models/${m.id}`, { clearKey: true }); md.close(); toast('Kunci dihapus', 'ok'); await refresh(); } }, 'Hapus kunci tersimpan') : null),
    h('div', { class: 'field' }, h('label', {}, 'Ukuran konteks (token)'), ctx),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => md.close() }, 'Batal'), h('button', { class: 'btn pri', onclick: async () => {
      try { const r = await patchGuarded(`/api/models/${m.id}`, { name: name.value.trim() || m.name, apiName: apiName.value.trim(), baseUrl: base.value.trim(), apiKey: key.value.trim(), ctx: Number(ctx.value) || m.ctx }); if (!r) return; md.close(); await refresh(); } catch (e) { toast(e.message, 'err'); } } }, 'Simpan'))));
}

function editModel(m) {
  if (m.via === 'api') return editApiModel(m);
  const name = h('input', { class: 'inp', value: m.name });
  const ctx = h('input', { class: 'inp', type: 'number', value: m.ctx, min: 512, step: 512 });
  const gpu = h('input', { class: 'inp', type: 'number', min: 0, value: m.gpuLayers ?? '', placeholder: 'Otomatis' });
  const via = h('select', { class: 'inp' }, [['llama.cpp', 'llama.cpp (bawaan NeVa)'], ['ollama', 'Ollama']].map(([v, l]) => h('option', { value: v, selected: m.via === v }, l)));
  const extra = h('input', { class: 'inp mono', value: m.extraArgs || '', placeholder: 'mis. --n-cpu-moe 20 -fa on' });
  const md = modal(h('div', {}, h('h2', {}, `Atur ${m.name}`), h('p', { class: 'lead' }, 'Perubahan konteks/GPU berlaku saat model dimuat ulang.'),
    h('div', { class: 'field' }, h('label', {}, 'Nama'), name), h('div', { class: 'field' }, h('label', {}, 'Jalankan dengan'), via, h('span', { class: 'hl' }, 'Ollama menyalin model ke penyimpanannya saat pertama dimuat; sesudah itu berkas .gguf asli boleh dihapus.')), h('div', { class: 'field' }, h('label', {}, 'Ukuran konteks (token)'), ctx),
    h('div', { class: 'field' }, h('label', {}, 'Layer di GPU'), gpu, h('span', { class: 'hl' }, 'Kosong = otomatis. Model MoE besar di GPU 4 GB: coba argumen --n-cpu-moe.')),
    h('div', { class: 'field' }, h('label', {}, 'Argumen llama-server tambahan'), extra),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => md.close() }, 'Batal'), h('button', { class: 'btn pri', onclick: async () => { await patch(`/api/models/${m.id}`, { via: via.value, name: name.value.trim() || m.name, ctx: Number(ctx.value) || m.ctx, gpuLayers: gpu.value === '' ? null : Number(gpu.value), extraArgs: extra.value.trim() }); md.close(); await refresh(); } }, 'Simpan'))));
}

