import { h, icon, toast, confirmBox } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { get, put, post } from './api.js';
import { S, emit, on, activeModel } from './store.js';
import { refresh } from './models.js';
import { toggle } from './ext.js';
import { pickPath } from './models.js';
import { putGuarded } from './safety.js';
import { mountSuara } from './settings-suara.js';
import { mountStandby } from './settings-standby.js';
import { mountMemori } from './settings-memori.js';
import { mountResource } from './settings-resource.js';
import { mountUpdate } from './settings-update.js';
import { mountLan } from './settings-lan.js';
import { mountDeteksi } from './settings-detect.js';
import { runProvision } from './provision.js';
import { ACCENTS, loadLook, saveLook, resetLook, setTheme } from './look.js';

let tab = 'umum';
const MODES = [['sandbox', 'Ruang aman', 'Agen bekerja di folder staging tanpa terus bertanya. Di akhir kamu menerima laporan: setujui untuk menerapkan hasilnya, atau tolak dengan alasan agar diperbaiki.'], ['tanya', 'Tanya dulu', 'Membaca otomatis. Menulis berkas, menjalankan perintah, membuka aplikasi, dan alat MCP meminta izinmu setiap kali.'], ['auto-edit', 'Edit otomatis', 'Berkas di folder kerja boleh dibaca/ditulis tanpa tanya. Perintah shell dan kontrol komputer tetap ditanya.'], ['penuh', 'Akses penuh', 'Tidak bertanya sama sekali. Hanya perintah yang pasti merusak sistem yang tetap diblokir. Pakai dengan sadar.']];

export function mountSettings(main, sub) {
  if (['umum', 'izin', 'mesin', 'deteksi', 'sumberdaya', 'suara', 'standby', 'memori', 'perangkat', 'tampilan', 'pembaruan'].includes(sub)) tab = sub;
  const body = h('div');
  const tabs = h('div', { class: 'tabs' }, [['umum', 'Umum'], ['izin', 'Izin & akses'], ['mesin', 'Mesin & model'], ['deteksi', 'Deteksi'], ['sumberdaya', 'Sumber daya'], ['suara', 'Suara'], ['standby', 'Standby'], ['memori', 'Memori & penyimpanan'], ['perangkat', 'Perangkat (LAN)'], ['tampilan', 'Tampilan'], ['pembaruan', 'Pembaruan']].map(([k, l]) => h('button', { class: tab === k ? 'on' : '', onclick: () => { location.hash = `#/pengaturan/${k}`; } }, l)));
  main.replaceChildren(h('div', { class: 'topbar' }, h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')), h('h1', {}, '')),
    h('div', { class: 'page' }, h('div', { class: 'page-in' }, h('h1', {}, 'Pengaturan'), tabs, body)));
  ({ umum, izin, mesin, deteksi: mountDeteksi, sumberdaya, suara, standby: mountStandby, memori, perangkat, tampilan, pembaruan })[tab](body).catch((e) => body.replaceChildren(h('div', { class: 'callout err' }, e.message)));
  return () => {};
}

const save = async (patch, msg = 'Tersimpan') => { const r = await putGuarded('/api/settings', patch); if (!r) return; await refresh(); toast(msg, 'ok'); };
const field = (label, input, hint) => h('div', { class: 'field' }, h('label', {}, label), input, hint ? h('span', { class: 'hl' }, hint) : null);
// Bento: grid 12 kolom; lebar tile (3 sampai 12) mengikuti seberapa banyak isinya.
const tile = (w, title, ...kids) => h('section', { class: `tile w${w}` }, title ? h('h3', {}, title) : null, ...kids);
const bento = (...kids) => h('div', { class: 'bento' }, ...kids);
const goTab = (k) => { location.hash = `#/pengaturan/${k}`; };
const stat = (label, value, sub, onclick) => h('button', { class: 'tile w3 stat', onclick }, h('span', { class: 'k' }, label), h('b', {}, value), h('span', { class: 'sub' }, sub));
function summary() {
  const s = S.state.settings, m = activeModel();
  return [
    stat('Model aktif', m ? m.name : 'Belum ada', m ? (m.loaded ? 'Sedang dimuat' : 'Belum dimuat') : 'Pasang di halaman Model', () => { location.hash = '#/model'; }),
    stat('Mode izin', MODES.find((x) => x[0] === s.permissionMode)?.[1] || s.permissionMode, `${s.workspaces.length} folder dipercaya`, () => goTab('izin')),
    stat('Mesin', 'Otomatis', 'Mengikuti model yang dipakai', () => goTab('mesin')),
    stat('Kata panggil', `Hai ${s.voice?.wakeWord || 'neva'}`, 'Dipakai mode Standby', () => goTab('suara')),
  ];
}

async function umum(box) {
  const s = S.state.settings;
  const sp = h('textarea', { class: 'inp', rows: 6, style: { fontFamily: 'var(--sans)' }, placeholder: 'Contoh: Jawab ringkas. Saya memakai Windows dan lebih suka Node.js daripada Python.' }, s.systemPrompt || '');
  const gaya = tile(12, 'Gaya jawaban', field('Instruksi tambahan untuk NeVa', sp, 'Disisipkan ke setiap percakapan. NeVa tidak punya kepribadian bawaan — di sini kamu bisa mengatur gaya jawaban.'),
    h('button', { class: 'btn pri', onclick: () => save({ systemPrompt: sp.value }) }, 'Simpan'));
  gaya.style.display = 'block';
  const pm = h('select', { class: 'inp' }, [['otomatis', 'Otomatis (ringan bila konteks sempit)'], ['ringan', 'Selalu ringan'], ['penuh', 'Selalu penuh']].map(([k, l]) => h('option', { value: k, selected: (s.promptMode || 'otomatis') === k }, l)));
  const ringan = tile(12, 'Mode prompt', field('Ukuran prompt ke model', pm, 'Mode ringan hanya mengirim instruksi singkat dan tool inti (baca/tulis berkas, perintah, web, memori), tanpa aturan proyek, skill, dan tool MCP. Cocok untuk model lokal berkonteks kecil. Otomatis: beralih ke ringan kalau prompt penuh memakan lebih dari 35% konteks model.'),
    h('button', { class: 'btn pri', onclick: () => save({ promptMode: pm.value }) }, 'Simpan'));
  ringan.style.display = 'block';
  box.replaceChildren(bento(...summary(), gaya, ringan));
}

// Matriks keputusan di bawah mencerminkan server/agent/permissions.js (decide). Ubah keduanya bersamaan.
const ASK = 'tanya', AUTO = 'auto';
const PERM_ROWS = ['Baca berkas', 'Tulis berkas', 'Perintah shell', 'Kontrol komputer', 'Alat MCP'];
const PERM_MATRIX = {
  sandbox: [AUTO, AUTO, AUTO, ASK, ASK],
  tanya: [AUTO, ASK, ASK, ASK, ASK],
  'auto-edit': [AUTO, AUTO, ASK, ASK, ASK],
  penuh: [AUTO, AUTO, AUTO, AUTO, AUTO],
};
const MODE_NOTE = {
  sandbox: 'Kerja otomatis di staging; tulis/perintah di luarnya, jaringan, dan pasang paket tetap ditanya. Hasil baru masuk ke folder tujuan setelah kamu setujui. Ini pembatas folder, bukan mesin virtual.',
  tanya: 'Cocok kalau kamu ingin melihat setiap perubahan sebelum terjadi.',
  'auto-edit': 'Cocok untuk menulis kode di folder proyek tanpa terus ditanya.',
  penuh: 'Hanya perintah yang pasti merusak sistem yang tetap diblokir.',
};

async function izin(box) {
  const s = S.state.settings;
  const setMode = async (k, l) => {
    if (k === s.permissionMode) return;
    if (k === 'penuh' && !(await confirmBox('Pakai akses penuh?', 'Agen akan menulis berkas, menjalankan perintah, dan mengendalikan komputer tanpa bertanya. Perintah yang pasti merusak sistem tetap diblokir.', 'Ya, akses penuh', true))) return;
    await save({ permissionMode: k }, `Mode: ${l}`); izin(box);
  };
  const modeCard = ([k, l, d]) => {
    const on = s.permissionMode === k;
    return h('button', { class: `perm-card${on ? ' on' : ''}${k === 'penuh' ? ' risk' : ''}`, role: 'radio', 'aria-checked': String(on), onclick: () => setMode(k, l) },
      h('span', { class: 'perm-head' }, h('b', {}, l), k === 'sandbox' ? h('span', { class: 'tag ok' }, 'Disarankan') : null, on ? h('span', { class: 'tag' }, 'Aktif') : null),
      h('span', { class: 'perm-desc' }, MODE_NOTE[k]),
      h('span', { class: 'perm-rows' }, PERM_ROWS.map((r, i) => h('span', { class: `perm-row ${PERM_MATRIX[k][i]}` }, h('span', {}, r), h('em', {}, PERM_MATRIX[k][i] === AUTO ? 'Langsung' : 'Tanya')))));
  };

  const addIn = h('input', { class: 'inp mono', placeholder: 'Path folder, mis. /home/saya/proyek', 'aria-label': 'Path folder kerja' });
  const addWs = async () => { const v = addIn.value.trim(); if (!v) return; await save({ workspaces: [...s.workspaces, v] }, 'Folder ditambahkan'); izin(box); };
  addIn.addEventListener('keydown', (e) => { if (e.key === 'Enter') addWs(); });
  const wsRow = (w, i) => h('div', { class: 'li' }, icon('folder'),
    h('div', { class: 'grow' }, h('b', { class: 'mono', style: { fontWeight: 500 } }, w), i === 0 ? h('span', {}, 'Folder utama untuk chat baru') : null),
    s.workspaces.length > 1 ? h('button', { class: 'ic-btn', 'aria-label': `Hapus ${w}`, title: 'Hapus dari daftar', onclick: async () => { await save({ workspaces: s.workspaces.filter((_, j) => j !== i) }, 'Folder dihapus'); izin(box); } }, icon('x')) : null);

  const allowRow = (t) => h('div', { class: 'allow' }, h('span', { class: 'mono' }, t),
    h('button', { class: 'ic-btn', 'aria-label': `Cabut izin ${t}`, title: 'Cabut', onclick: async () => { await save({ alwaysAllow: s.alwaysAllow.filter((x) => x !== t) }, 'Izin dicabut'); izin(box); } }, icon('x')));

  box.replaceChildren(h('div', { class: 'bento' },
    h('div', { class: 'perm-modes', role: 'radiogroup', 'aria-label': 'Mode izin' }, MODES.map(modeCard)),
    tile(7, 'Folder kerja yang dipercaya',
      h('p', { class: 'muted small tile-lead' }, 'Di dalam folder ini agen bekerja leluasa. Di luarnya, membaca dan menulis selalu bertanya (kecuali Akses penuh).'),
      h('div', { class: 'list' }, s.workspaces.map(wsRow)),
      h('div', { class: 'inline', style: { marginTop: '12px' } }, addIn,
        h('button', { class: 'btn', onclick: () => pickPath(s.workspaces[0], async (v) => { await save({ workspaces: [...s.workspaces, v] }, 'Folder ditambahkan'); izin(box); }, { folder: true, title: 'Pilih folder kerja' }) }, 'Telusuri'),
        h('button', { class: 'btn pri', onclick: addWs }, 'Tambah'))),
    tile(5, 'Alat yang selalu diizinkan',
      s.alwaysAllow.length
        ? h('div', { class: 'allow-wrap' }, s.alwaysAllow.map(allowRow))
        : h('div', { class: 'muted small' }, 'Belum ada. Muncul di sini saat kamu menekan “Selalu izinkan alat ini” pada permintaan izin.'),
      h('p', { class: 'muted small tile-lead', style: { marginTop: '12px' } }, 'run_command dengan perintah berisiko (rm, sudo, git push, dan sejenisnya) tetap bertanya walau alatnya ada di daftar ini.')),
    tile(12, 'Yang tidak bisa diubah',
      h('div', { class: 'guards' },
        h('div', { class: 'guard' }, icon('lock'), h('div', {}, h('b', {}, 'Hanya dari komputer ini'), h('span', {}, 'Server NeVa menolak koneksi dari luar dan memakai token rahasia per instalasi, jadi situs lain tidak bisa menyetir agen.'))),
        h('div', { class: 'guard' }, icon('warn'), h('div', {}, h('b', {}, 'Perintah perusak diblokir'), h('span', {}, 'rm -rf /, mkfs, format, diskpart, dan sejenisnya ditolak di semua mode, termasuk Akses penuh.')))))));
}

const JOB_ACTIVE = ['queued', 'downloading', 'verifying', 'preparing', 'loading'];
const mb = (n) => `${Math.round(n / 1048576)} MB`;

async function mesin(box) {
  const s = S.state.settings; const e = s.engine;
  const det = await get('/api/engines/detect').catch(() => null);
  const llamaOk = !!det?.llama?.binary, ol = det?.ollama || {}, oa = det?.openai || {};
  let dirty = false;
  const act = (label, fn, cls = 'btn sm') => h('button', { class: cls, onclick: async (ev) => { const b = ev.currentTarget; b.disabled = true; try { await fn(); if (!dirty) mesin(box); } catch (x) { toast(x.message, 'err'); b.disabled = false; } } }, label);
  const install = (engine) => async () => { const j = await post('/api/engine/install', { engine }); if (!S.state.jobs.some((x) => x.id === j.id)) S.state.jobs.unshift(j); };

  const bin = h('input', { class: 'inp mono', value: e.llamaServerPath, placeholder: 'kosong = otomatis' });
  const extra = h('input', { class: 'inp mono', value: e.extraArgs, placeholder: 'mis. -fa on --no-mmap' });
  const idle = h('input', { class: 'inp', type: 'number', min: 0, value: e.idleUnloadMinutes });
  const oll = h('input', { class: 'inp mono', value: e.ollamaUrl });
  const ou = h('input', { class: 'inp mono', value: e.openaiUrl, placeholder: 'terisi otomatis saat terdeteksi' });
  const ok = h('input', { class: 'inp', type: 'password', value: e.openaiKey });
  const hf = h('input', { class: 'inp', type: 'password', value: s.hfToken, placeholder: 'hf_…' });

  const saveBtn = h('button', { class: 'btn pri', disabled: true, onclick: async () => {
    await save({ hfToken: hf.value.trim(), engine: { llamaServerPath: bin.value.trim(), extraArgs: extra.value.trim(), idleUnloadMinutes: Number(idle.value) || 0, ollamaUrl: oll.value.trim(), openaiUrl: ou.value.trim(), openaiKey: ok.value } });
    dirty = false; mesin(box);
  } }, 'Simpan perubahan');
  const hint = h('span', { class: 'muted small' }, 'Belum ada perubahan.');
  box.addEventListener('input', () => { dirty = true; saveBtn.disabled = false; hint.textContent = 'Ada perubahan yang belum disimpan.'; }, { once: true });

  // Satu baris per mesin: nama dan status | penjelasan | tombol. Bilah kemajuan muncul di bawahnya saat memasang.
  const paints = {};
  const eng = (key, name, up, state, meta, desc, actions) => {
    const fill = h('i'); const bar = h('div', { class: 'bar' }, fill); const note = h('span', { class: 'muted small' });
    const prog = h('div', { class: 'eng-prog', hidden: true }, bar, note);
    const acts = h('div', { class: 'eng-act' }, ...actions.filter(Boolean));
    paints[key] = (j) => {
      const on_ = !!j && JOB_ACTIVE.includes(j.state);
      prog.hidden = !on_; acts.hidden = on_; if (!on_) return;
      bar.classList.toggle('indet', !j.total); fill.style.width = j.total ? `${Math.min(100, (j.done / j.total) * 100)}%` : '';
      note.textContent = `${j.note || 'Memasang…'}${j.total ? ` · ${mb(j.done)} / ${mb(j.total)}` : ''}`;
    };
    paints[key](S.state.jobs.find((j) => j.kind === 'engine' && (j.engine || 'llama') === key && JOB_ACTIVE.includes(j.state)));
    return tile(12, null,
      h('div', { class: 'eng-id' }, h('div', { class: 'eng-head' }, h('i', { class: `led ${up ? 'on' : ''}` }), h('h3', {}, name)), h('span', { class: `tag ${up ? 'ok' : ''}` }, state), meta ? h('span', { class: 'muted small' }, meta) : null),
      h('p', { class: 'eng-desc' }, desc),
      acts, prog);
  };
  const rowClass = (t) => { t.classList.add('eng2'); return t; };

  const llama = eng('llama', 'llama.cpp', llamaOk, llamaOk ? 'Siap' : 'Belum terpasang', null,
    'Menjalankan model GGUF dari Hugging Face atau berkas lokal. Build CUDA, Vulkan, atau CPU dipilih sesuai komputermu dan disimpan di folder data NeVa.',
    [llamaOk ? act('Perbarui', install('llama'), 'btn sm') : act('Pasang llama.cpp', install('llama'), 'btn pri')]);

  const olState = ol.running ? `Berjalan, ${ol.models} model` : ol.cli ? 'Terpasang, belum jalan' : 'Belum terpasang';
  const olMeta = ol.managed ? `Dipasang NeVa${ol.tag ? `, ${ol.tag}` : ''}` : ol.cli ? 'Terpasang di komputermu' : null;
  const ollama = eng('ollama', 'Ollama', !!ol.running, olState, olMeta,
    'Mengelola dan menjalankan model dari pustaka Ollama. NeVa memasangnya dari rilis resminya tanpa installer, menyalakannya saat dibutuhkan, dan mematikannya saat NeVa ditutup.',
    [
      !ol.cli ? act('Pasang Ollama', install('ollama'), 'btn pri') : null,
      ol.cli && !ol.running ? act('Jalankan', () => post('/api/ollama/start'), 'btn pri') : null,
      ol.running && ol.models ? act('Impor model', async () => { const names = (await get('/api/ollama/models')).map((m) => m.name); const r = await post('/api/ollama/import', { names }); toast(`${r.length} model diimpor`, 'ok'); await refresh(); }) : null,
      ol.running && ol.started ? act('Hentikan', () => post('/api/ollama/stop')) : null,
      ol.managed ? act('Perbarui', install('ollama')) : null,
    ]);

  const openai = eng('openai', 'OpenAI-compatible', !!oa.reachable, oa.reachable ? `Terdeteksi, ${oa.models} model` : 'Tidak terdeteksi', null,
    'Server lokal seperti LM Studio. Ini aplikasi desktop dengan installer sendiri, jadi dipasang dari situs resminya. Setelah dibuka dan server lokalnya dinyalakan, NeVa mengenalinya otomatis.',
    [oa.reachable
      ? act(oa.configured ? 'Impor model' : 'Hubungkan & impor', async () => { if (!oa.configured) await put('/api/settings', { engine: { openaiUrl: oa.url } }); const r = await post('/api/models/import-external'); toast(`${r.length} model diimpor`, 'ok'); await refresh(); })
      : act('Unduh LM Studio', async () => { await post('/api/engine/open-download'); toast('Halaman unduhan dibuka di peramban', 'ok'); }, 'btn pri')]);

  const off = on('job', (j) => {
    if (!box.isConnected) { off(); return; }
    if (j.kind !== 'engine') return;
    paints[j.engine || 'llama']?.(j);
    if ((j.state === 'ready' || j.state === 'error') && !dirty) mesin(box);
  });

  box.replaceChildren(h('div', { class: 'bento' },
    tile(12, null, h('p', { class: 'eng-intro' }, 'NeVa memilih mesin sendiri sesuai modelnya: GGUF lewat llama.cpp, model Ollama lewat Ollama, model LM Studio lewat servernya. Pindah model berarti mesin sebelumnya dilepas dari memori otomatis.'),
      h('a', { class: 'btn sm', href: '#/model' }, 'Kelola model')),
    tile(12, null, h('p', { class: 'eng-intro' }, 'Pasang semua kelengkapan sekaligus: alat dasar (Python, Node.js + npm, uv, Git) dan mesin yang kamu centang. Yang sudah terpasang dilewati.'),
      h('button', { class: 'btn', onclick: async () => { await runProvision(S.state, { manual: true }); mesin(box); } }, 'Instalasi kelengkapan…')),
    rowClass(llama), rowClass(ollama), rowClass(openai),
    tile(5, 'Token Hugging Face (opsional)',
      h('p', { class: 'tile-lead' }, 'Kunci akses akunmu di huggingface.co. Perlu hanya untuk model yang dikunci, misalnya keluarga Llama atau Gemma, yang meminta login dan persetujuan lisensi. Model terbuka tetap terunduh tanpa token, jadi kosongkan kalau tidak yakin.'),
      field('Token', hf, 'Disimpan di komputer ini dan hanya dikirim ke huggingface.co.'),
      h('a', { class: 'eng-link', href: 'https://huggingface.co/settings/tokens', target: '_blank', rel: 'noopener' }, 'Buat token jenis Read')),
    tile(12, 'Python milik NeVa',
      h('p', { class: 'tile-lead' }, 'Suara (F5-TTS) dan graphify butuh Python. Bila menyala, NeVa mengunduh Python sendiri ke folder Mesin & alat (sekitar 40 MB) dan tidak memakai Python sistem, jadi tidak ada yang masuk ke drive C. Matikan untuk memakai Python yang sudah terpasang di komputer.'),
      h('label', { class: 'row', style: { gap: '10px', alignItems: 'center' } }, toggle(s.pythonOwn !== false, async (v) => { await save({ pythonOwn: v }, v ? 'Memakai Python milik NeVa' : 'Memakai Python sistem'); }), h('span', {}, 'Pakai Python di folder NeVa'))),
    tile(7, 'Pengaturan lanjutan',
      h('details', { class: 'eng-adv' }, h('summary', {}, 'Path, argumen, alamat server (biasanya tidak perlu diubah)'),
        h('div', { class: 'eng-fields two' },
          field('Path llama-server', bin, 'Kosong = pakai yang dipasang NeVa. Isi hanya bila kamu punya build sendiri.'),
          field('Argumen tambahan llama-server', extra, 'Opsi tambahan saat model dimuat.'),
          field('Lepas model dari memori setelah idle (menit)', idle, '0 = tidak pernah dilepas.'),
          field('URL Ollama', oll, 'Bawaannya sudah benar.'),
          field('URL server OpenAI-compatible', ou, 'Terisi otomatis saat LM Studio terdeteksi.'),
          field('API key server (opsional)', ok, 'Hanya bila servernya meminta.')))),
    h('div', { class: 'eng-save' }, hint, saveBtn)));
}

async function memori(box) { await mountMemori(box); }
async function sumberdaya(box) { await mountResource(box); }
async function perangkat(box) { await mountLan(box); }
async function pembaruan(box) { await mountUpdate(box); }
void toggle; void emit;

// ---------- Suara: panel tersendiri (settings-suara.js) ----------
async function suara(box) { await mountSuara(box, { save }); }

// ---------- Tampilan: tersimpan di peramban, berlaku langsung ----------
async function tampilan(box) {
  const l = loadLook();
  const redo = () => tampilan(box);
  const segOf = (cur, opts, fn) => h('div', { class: 'seg' }, opts.map(([k, t]) => h('button', { class: String(cur) === String(k) ? 'on' : '', onclick: () => { fn(k); redo(); } }, t)));
  const range = (min, max, step, val, unit, key) => {
    const out = h('span', { class: 'mono small muted' }, `${val}${unit}`);
    const r = h('input', { type: 'range', min, max, step, value: val, class: 'range', 'aria-label': key, oninput: (e) => { out.textContent = `${e.target.value}${unit}`; saveLook({ [key]: Number(e.target.value) }); } });
    return h('div', { class: 'inline' }, r, out);
  };
  const theme = localStorage.getItem('neva.theme') || 'auto';
  const swatches = h('div', { class: 'swatches' }, ACCENTS.map(([k, t, c]) => h('button', { class: `sw ${l.accent === k ? 'on' : ''}`, style: { '--c': c }, title: t, 'aria-label': t, 'aria-pressed': l.accent === k, onclick: () => { saveLook({ accent: k }); redo(); } }, h('i'), h('span', {}, t))));
  box.replaceChildren(bento(
    tile(6, 'Tema', field('Mode warna', segOf(theme, [['auto', 'Otomatis'], ['light', 'Terang'], ['dark', 'Gelap']], (k) => setTheme(k))), field('Warna aksen', swatches)),
    tile(6, 'Kaca', field('Keburaman kaca', range(0, 40, 2, l.blur, ' px', 'blur'), 'Makin besar, makin buram lapisan di belakang panel.'), field('Latar berwarna', segOf(l.bg, [['color', 'Nyala'], ['plain', 'Polos']], (k) => saveLook({ bg: k })), 'Polos mematikan bercak warna di belakang kaca.')),
    tile(6, 'Tata letak', field('Kepadatan', segOf(l.dens, [['cozy', 'Nyaman'], ['compact', 'Padat']], (k) => saveLook({ dens: k })), 'Padat memperkecil jarak baris dan panel.'), field('Lebar sidebar', range(216, 320, 8, l.sbw, ' px', 'sbw')), field('Lebar kolom chat', range(640, 1100, 20, l.col, ' px', 'col'))),
    tile(6, 'Teks', field('Ukuran teks', range(13, 18, 1, l.fs, ' px', 'fs')),
      h('div', { class: 'callout', style: { margin: '4px 0 14px' } }, 'Contoh: NeVa membaca folder Unduhan dan mengusulkan cara merapikannya.'),
      h('button', { class: 'btn', onclick: () => { resetLook(); setTheme('auto'); redo(); } }, 'Kembalikan ke bawaan')),
  ));
}
