// Tab "Repo": ruang kerja terisolasi (neva-box) + repo orang lain yang dijalankan di dalamnya.
import { h, icon, toast, confirmBox, modal } from './util.js';
import { get, post, put, del } from './api.js';
import { postGuarded } from './safety.js';

let pollT = null;
export const stopRepoPoll = () => { clearTimeout(pollT); pollT = null; };

const sw = (on, fn) => h('label', { class: 'switch' }, h('input', { type: 'checkbox', checked: !!on, onchange: (e) => fn(e.target.checked) }), h('i'));
const when = (ms) => { try { return new Date(Number(ms)).toLocaleString('id-ID'); } catch { return ''; } };
const kb = (n) => (n > 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

export async function repoTab(box) {
  stopRepoPoll();
  const root = h('div');
  box.replaceChildren(root);
  const paint = async () => {
    let st; let rp; let lan = null;
    try { [st, rp] = await Promise.all([get('/api/box'), get('/api/repos')]); }
    catch (e) { root.replaceChildren(h('div', { class: 'callout err' }, e.message)); return; }
    try { lan = await get('/api/lan'); } catch { lan = null; } // tanpa info LAN, sakelar laptop 2 tidak tampil
    root.replaceChildren(wherePanel(st, lan, paint), boxCard(st, paint), st.ready ? repoSection(rp.repos, paint, st.where === 'helper') : introRepo());
    if (st.install?.running) { stopRepoPoll(); pollT = setTimeout(paint, 1500); }
  };
  await paint();
}

// ---------- tempat ruang kerja berjalan: laptop ini / laptop 2 (LAN) ----------
function wherePanel(st, lan, reload) {
  if (!lan) return null;
  const remote = st.where === 'helper' || lan.box === true;
  const hp = lan.helper; // null bila laptop 2 tidak terhubung
  const ver = hp ? Number(hp.v || 0) : 0;
  const can = !!hp && ver >= 2;
  const set = async (on) => {
    try { await put('/api/settings', { lan: { box: on } }); toast(on ? 'Ruang kerja dipindah ke laptop 2' : 'Ruang kerja kembali ke laptop ini', 'ok'); } catch (e) { toast(e.message, 'err'); }
    reload();
  };
  const seg = (label, active, disabled, fn) => h('button', { class: `btn${active ? ' pri' : ''}`, disabled: !!disabled, 'aria-pressed': String(!!active), onclick: () => { if (!active) fn(); } }, label);
  let hint = null;
  if (!hp) hint = 'Laptop 2 tidak terhubung. Sambungkan di Pengaturan → Perangkat untuk memilih ruang kerja di laptop 2.';
  else if (ver < 2) hint = 'Laptop 2 belum memakai NeVa v2.5.0, jadi belum bisa menjalankan ruang kerja.';
  else if (remote && !hp.box && st.where === 'helper' && !st.ready) hint = 'Ruang kerja di laptop 2 belum terpasang. Pasang di kartu di bawah.';
  else if (remote && st.helperDown) hint = 'Laptop 2 tidak terhubung atau ruang kerjanya belum siap. Sementara ini yang dipakai ruang kerja laptop ini.';
  return h('div', { class: 'boxcard' },
    h('div', { class: 'boxhead' },
      h('div', { class: 'grow' }, h('b', {}, 'Ruang kerja berjalan di'), h('span', { class: 'small muted' }, 'Repo dan tool agen (box_exec) dikerjakan di sini. Daftar repo dan pengaturan tetap di laptop ini.')),
      h('div', { style: { display: 'flex', gap: '6px' } }, seg('Laptop ini', !remote, false, () => set(false)), seg('Laptop 2', remote, !can && !remote, () => set(true)))),
    hint ? h('div', { class: 'callout' }, hint) : null,
    h('p', { class: 'small muted' }, 'Memindahkan ruang kerja tidak memindahkan data. Repo yang sudah ada tetap di ruang kerja tempat ia dibuat; untuk memakainya lagi, kembalikan pilihan ini.'));
}

function introRepo() {
  return h('div', { class: 'empty' }, h('b', {}, 'Repo menunggu ruang kerja'), 'Setelah ruang kerja terpasang, kamu bisa mengirim repo orang lain. NeVa memindainya dulu, lalu memasang dan menjalankannya di dalam ruang kerja, bukan di komputermu.');
}

const mb = (n) => (n >= 1073741824 ? `${(n / 1073741824).toFixed(1)} GB` : `${Math.max(1, Math.round(n / 1048576))} MB`);

// Dialog hapus dengan tiga pilihan: batal, hapus saja, atau cadangkan dulu lalu hapus.
function askDelete() {
  return new Promise((res) => {
    const m = modal(h('div', {},
      h('h2', {}, 'Hapus ruang kerja?'),
      h('p', { class: 'lead' }, 'Semua repo dan berkas di dalam ruang kerja ikut hilang permanen. Komputer aslimu tidak terpengaruh. Cadangan yang sudah ada tidak ikut terhapus.'),
      h('div', { class: 'foot' },
        h('button', { class: 'btn', onclick: () => { res('batal'); m.close(); } }, 'Batal'),
        h('button', { class: 'btn danger', onclick: () => { res('hapus'); m.close(); } }, 'Hapus tanpa cadangan'),
        h('button', { class: 'btn pri', onclick: () => { res('cadangan'); m.close(); } }, 'Cadangkan lalu hapus'))), { onClose: () => res('batal') });
  });
}

async function hapusFlow(reload) {
  const pilih = await askDelete();
  if (pilih === 'batal') return;
  try {
    if (pilih === 'cadangan') toast('Mencadangkan dulu… tunggu sampai selesai');
    await post('/api/box/remove', { backup: pilih === 'cadangan' });
    toast(pilih === 'cadangan' ? 'Dicadangkan lalu dihapus' : 'Ruang kerja dihapus', 'ok');
  } catch (e) { toast(e.message, 'err'); }
  reload();
}

function pathsBlock(p) {
  if (!p) return null;
  const rows = [['Disk ruang kerja (isi Linux, repo)', p.distro], ['Cadangan', p.backup], ['Daftar repo', p.registry], ['Log aksi agen', p.log]].filter((r) => r[1]);
  return h('details', { class: 'boxpaths' }, h('summary', {}, 'Lokasi berkas'),
    ...rows.map(([k, v]) => h('div', { class: 'small' }, h('span', { class: 'muted' }, `${k}: `), h('code', {}, v))),
    h('p', { class: 'small muted' }, 'Ikut lokasi penyimpanan NeVa (Pengaturan). Jangan ganti lokasi itu setelah ruang kerja terpasang: cadangkan dulu, hapus, ganti lokasi, lalu pulihkan. Isi disk ruang kerja tidak terlihat sebagai folder biasa; ambil hasil lewat agen (box_export).'));
}

async function doRestore(name, reload) {
  if (!(await confirmBox('Pulihkan dari cadangan?', `Isi ruang kerja sekarang (jika ada) dicadangkan otomatis dulu, lalu diganti dengan isi ${name}. Bila cadangan otomatis gagal, pemulihan dibatalkan dan tidak ada yang berubah. Proses ini bisa beberapa menit.`, 'Pulihkan', false))) return;
  toast('Memulihkan ruang kerja…');
  try { const r = await post('/api/box/restore', { name }); toast(r.safety && r.safety.name ? `Ruang kerja dipulihkan. Isi sebelumnya tersimpan sebagai ${r.safety.name}` : 'Ruang kerja dipulihkan', 'ok'); } catch (e) { toast(e.message, 'err'); }
  reload();
}

function backupList(list, reload) {
  if (!list || !list.length) return h('p', { class: 'small muted' }, 'Belum ada cadangan.');
  return h('div', { class: 'baklist' }, ...list.map((b) => h('div', { class: 'skmode' },
    h('div', { class: 'grow' }, h('b', {}, b.name), h('span', { class: 'small muted' }, `${when(b.at)} · ${mb(b.size)}`)),
    h('button', { class: 'btn', onclick: () => doRestore(b.name, reload) }, 'Pulihkan'))));
}

// ---------- kartu ruang kerja ----------
function boxCard(st, reload) {
  const s = st.settings || {};
  const card = h('div', { class: 'boxcard' });
  const head = (title, sub, badge) => h('div', { class: 'boxhead' }, h('div', { class: 'grow' }, h('b', {}, title), h('span', { class: 'small muted' }, sub)), badge ? h('span', { class: `tag ${badge[1]}` }, badge[0]) : null);

  if (!st.supported) {
    card.append(head('Ruang kerja terisolasi', 'Memakai WSL2, jadi hanya tersedia di Windows.', ['Tidak tersedia', 'warn']));
    return card;
  }
  const ins = st.install || {};
  const remote = st.where === 'helper';
  const lokasi = remote ? 'laptop 2' : 'laptop ini';
  if (ins.running) {
    card.append(head(remote ? 'Memasang ruang kerja di laptop 2…' : 'Memasang ruang kerja…', ins.step || '', ['Berjalan', 'on']), logBox(ins.log || []), h('p', { class: 'small muted' }, 'Pemasangan pertama bisa beberapa menit (unduh distro Linux dan alat dasar). Aman ditinggal.'));
    return card;
  }
  if (st.stale) {
    // neva-box masih terdaftar di WSL tetapi disknya (ext4.vhdx) hilang, mis. folder data terhapus saat NeVa di-uninstall
    const fix = h('button', { class: 'btn pri' }, 'Bersihkan & pasang ulang');
    fix.onclick = async () => {
      if (!(await confirmBox('Bersihkan pendaftaran lama?', `Pendaftaran neva-box di WSL (${lokasi}) akan dihapus, lalu ruang kerja dipasang baru. Disknya sudah hilang, jadi tidak ada data yang bisa diselamatkan dari pendaftaran itu.`, 'Bersihkan & pasang', false))) return;
      fix.disabled = true;
      try { await post('/api/box/install', {}); } catch (e) { toast(e.message, 'err'); }
      reload();
    };
    card.append(
      head(remote ? 'Ruang kerja di laptop 2' : 'Ruang kerja terisolasi', 'Terdaftar di WSL, tetapi disknya hilang.', ['Rusak (yatim)', 'warn']),
      h('div', { class: 'callout warn', style: { background: '#fff6d6', color: '#5c4500' } }, 'neva-box masih terdaftar di WSL tetapi berkas disknya (ext4.vhdx) tidak ada lagi. Biasanya terjadi setelah NeVa di-uninstall lalu dipasang ulang. Pemasangan baru akan gagal ("Failed to attach disk … ERROR_PATH_NOT_FOUND") sebelum pendaftaran lama dibersihkan.'),
      ins.error ? h('div', { class: 'callout err', style: { whiteSpace: 'pre-wrap' } }, ins.error) : null,
      h('div', { class: 'boxacts' }, fix));
    return card;
  }
  if (st.ready && remote) {
    card.append(
      head('Ruang kerja di laptop 2', 'Agen menjalankan repo dan tool di Linux terpisah (WSL2 neva-box) milik laptop 2, lewat kabel LAN.', ['Siap di laptop 2', 'on']),
      h('div', { class: 'callout' }, 'Cadangan, penghentian, dan penghapusan ruang kerja dilakukan dari NeVa di laptop 2 (atau kembalikan pilihan ke "Laptop ini" untuk ruang kerja laptop ini). Keluaran perintah panjang dikirim setelah selesai, belum bertahap.'),
      h('div', { class: 'boxacts' }, h('button', { class: 'btn', onclick: openLog }, 'Log aksi agen')),
      pathsBlock(st.paths));
    return card;
  }
  if (st.ready) {
    const row = (label, desc, el) => h('div', { class: 'skmode' }, h('div', { class: 'grow' }, h('b', {}, label), h('span', { class: 'small muted' }, desc)), el);
    const save = async (patch) => { try { await put('/api/settings', { box: patch }); } catch (e) { toast(e.message, 'err'); } };
    card.append(
      head('Ruang kerja terisolasi', 'Agen menjalankan repo dan tool di Linux terpisah (WSL2 neva-box). Drive Windows tidak terlihat dari dalam.', ['Siap', 'on']),
      row('Matikan shell Windows untuk agen', 'Agen hanya bisa menjalankan perintah di dalam ruang kerja (disarankan).', sw(s.exclusive !== false, (v) => save({ exclusive: v }))),
      row('Tanya sebelum tiap perintah', 'Tiap perintah di ruang kerja menunggu persetujuanmu. Bila mati, perintah jalan sendiri tetapi semuanya tercatat.', sw(s.confirm === true, (v) => save({ confirm: v }))),
      h('div', { class: 'boxacts' },
        h('button', { class: 'btn', onclick: openLog }, 'Log aksi agen'),
        h('button', { class: 'btn', title: 'Mematikan VM ruang kerja untuk melepas RAM. Menyala lagi otomatis saat dipakai.', onclick: async () => { try { await post('/api/box/stop'); toast('Ruang kerja dihentikan, RAM dilepas', 'ok'); } catch (e) { toast(e.message, 'err'); } } }, 'Hentikan (lepas RAM)'),
        h('button', { class: 'btn', title: 'Menyalin seluruh isi ruang kerja ke berkas .tar di folder NeVa/box/backup. VM dihentikan sebentar.', onclick: async (e) => {
          const b = e.currentTarget; b.disabled = true; toast('Mencadangkan… bisa beberapa menit, ruang kerja dihentikan sebentar');
          try { const r = await post('/api/box/backup'); toast(`Cadangan tersimpan (${mb(r.size)})`, 'ok'); } catch (err) { toast(err.message, 'err'); }
          reload();
        } }, icon('download'), 'Cadangkan sekarang'),
        h('button', { class: 'btn danger', onclick: () => hapusFlow(reload) }, icon('trash'), 'Hapus ruang kerja')),
      h('div', {}, h('b', {}, 'Cadangan'), h('span', { class: 'small muted' }, ' Disimpan di folder NeVa/box/backup, 3 terbaru disimpan. Satu cadangan bisa berukuran beberapa GB.'), backupList(st.backups, reload)),
      pathsBlock(st.paths));
    return card;
  }
  if (st.orphan) {
    // distro neva-box ada di WSL, tetapi NeVa tidak menemukan penandanya di lokasi penyimpanan yang sekarang
    const adopt = h('button', { class: 'btn pri' }, 'Pakai ruang kerja yang ada');
    adopt.onclick = async () => {
      adopt.disabled = true; toast('Memeriksa isolasi…');
      try { await post('/api/box/adopt'); toast('Ruang kerja dipakai kembali', 'ok'); } catch (e) { toast(e.message, 'err'); }
      reload();
    };
    card.append(
      head('Ruang kerja terisolasi', 'Ditemukan di WSL, tetapi tidak dikenali di lokasi penyimpanan sekarang.', ['Tidak dikenali', 'warn']),
      h('div', { class: 'callout' }, 'Distro neva-box masih ada di WSL, tetapi NeVa tidak menemukan penandanya di lokasi penyimpanan yang sekarang. Ini biasanya terjadi bila lokasi penyimpanan diganti setelah ruang kerja terpasang. "Pakai ruang kerja yang ada" mengunci dan memeriksa isolasinya lagi, lalu memakainya. Disk virtualnya tetap di lokasi lama; yang pindah hanya cadangan, daftar repo, dan log.'),
      h('div', { class: 'boxacts' }, adopt, h('button', { class: 'btn danger', onclick: () => hapusFlow(reload) }, icon('trash'), 'Hapus ruang kerja')),
      st.backups && st.backups.length ? h('div', {}, h('b', {}, 'Cadangan di lokasi ini'), backupList(st.backups, reload)) : null,
      pathsBlock(st.paths));
    return card;
  }
  // belum terpasang (atau gagal)
  const base = h('input', { class: 'inp mono', value: s.base || 'Ubuntu-24.04', spellcheck: 'false' });
  const rootfs = h('input', { class: 'inp mono', placeholder: 'Kosongkan untuk unduh otomatis', value: s.rootfs || '', spellcheck: 'false' });
  const ram = h('input', { class: 'inp', type: 'number', min: 2, max: 64, value: s.ramGb || 8, style: { width: '90px' } });
  const limit = h('input', { type: 'checkbox', checked: s.limitRam !== false });
  const go = h('button', { class: 'btn pri' }, remote ? 'Pasang di laptop 2' : 'Pasang ruang kerja');
  go.onclick = async () => {
    go.disabled = true;
    try { await post('/api/box/install', { base: base.value.trim(), rootfs: rootfs.value.trim(), limitRam: limit.checked, ramGb: Number(ram.value) || 8 }); reload(); }
    catch (e) { toast(e.message, 'err'); go.disabled = false; }
  };
  card.append(
    head(remote ? 'Ruang kerja di laptop 2' : 'Ruang kerja terisolasi', remote ? 'Satu distro Linux khusus milik NeVa (WSL2) di laptop 2. Belum terpasang.' : 'Satu distro Linux khusus milik NeVa (WSL2). Belum terpasang.', ['Belum terpasang', 'warn']),
    remote ? h('div', { class: 'callout' }, 'Pemasangan berjalan di laptop 2 (butuh internet di sana). Pilihan di bawah dikirim ke laptop 2; path rootfs berarti path di laptop 2.') : null,
    ins.error ? h('div', { class: 'callout err', style: { whiteSpace: 'pre-wrap' } }, ins.error) : null,
    ins.error && ins.log?.length ? logBox(ins.log) : null,
    st.paths ? h('div', { class: 'callout' }, `Akan dipasang di: ${st.paths.distro}. Disk virtualnya bisa membengkak sampai puluhan GB. Kalau drive ini sempit, ganti lokasi penyimpanan NeVa ke drive yang lapang SEBELUM memasang (setelah terpasang, jangan dipindah).`) : null,
    h('div', { class: 'callout' }, 'Yang dilakukan: mengunduh distro Linux, mengimpornya sebagai "neva-box", mematikan akses drive Windows dan interop, memeriksa sendiri bahwa isolasinya berhasil, lalu memasang git, python, node, nmap, dll. di dalamnya. Komputer aslimu tidak diubah (kecuali ~/.wslconfig untuk batas RAM, hanya bila file itu belum ada). Syarat: virtualisasi aktif di BIOS dan WSL terpasang (`wsl --install --no-distribution`, sekali, lalu restart).'),
    h('div', { class: 'field' }, h('label', {}, 'Basis distro'), base, h('span', { class: 'hl' }, 'Nama distro resmi untuk `wsl --install`, mis. Ubuntu-24.04 atau Debian. Jika distro itu sudah ada di komputermu, NeVa berhenti (tidak menyentuhnya).')),
    h('div', { class: 'field' }, h('label', {}, 'Atau pakai berkas rootfs sendiri (.tar, .tar.gz, .wsl)'), rootfs, h('span', { class: 'hl' }, 'Mis. rootfs Kali Linux. Bila diisi, basis di atas diabaikan.')),
    h('div', { class: 'field' }, h('label', {}, h('span', {}, 'Batasi RAM WSL '), limit, ' maksimal ', ram, ' GB'), h('span', { class: 'hl' }, 'Ditulis ke ~/.wslconfig hanya bila belum ada, dan berlaku untuk semua distro WSL. Memori dilepas otomatis saat tidak dipakai.')),
    h('div', { class: 'boxacts' }, go),
    !remote && st.backups && st.backups.length ? h('div', {}, h('b', {}, 'Atau pulihkan dari cadangan'), backupList(st.backups, reload)) : null);
  return card;
}

function logBox(lines) {
  const pre = h('pre', { class: 'boxlog' }, lines.join('\n'));
  setTimeout(() => { pre.scrollTop = pre.scrollHeight; }, 0);
  return pre;
}

async function openLog() {
  const body = h('pre', { class: 'boxlog tall' }, 'Memuat…');
  const m = modal(h('div', {}, h('h2', {}, 'Log aksi agen'), h('p', { class: 'lead' }, 'Setiap perintah yang dijalankan agen di ruang kerja, dan setiap berkas yang dipindah, tercatat di sini (300 terakhir).'), body, h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Tutup'))));
  try {
    const { lines } = await get('/api/box/log');
    body.textContent = lines.length ? lines.map((l) => `${when(l.t)}  ${l.text}`).join('\n') : 'Belum ada aksi.';
    body.scrollTop = body.scrollHeight;
  } catch (e) { body.textContent = e.message; }
}

// ---------- daftar repo ----------
function repoSection(repos, reload, remote) {
  const wrap = h('div');
  const bar = h('div', { class: 'apps-bar' }, h('span', { class: 'small muted' }, `${repos.length} repo${remote ? ' · ruang kerja di laptop 2' : ''}`), h('span', { class: 'grow' }), h('button', { class: 'btn pri', onclick: () => openAdd(reload) }, icon('plus'), 'Tambah repo'));
  const list = repos.length
    ? h('div', { class: 'sgrid' }, repos.map((r) => repoRow(r, reload)))
    : h('div', { class: 'empty' }, h('b', {}, 'Belum ada repo'), 'Tekan Tambah repo lalu tempel alamat GitHub atau pilih berkas zip lewat tombol folder. NeVa memindainya dulu. Setelah itu cukup minta lewat chat, mis. "pasang dan jalankan repo X".');
  wrap.append(bar, list, h('p', { class: 'small muted', style: { marginTop: '14px' } }, 'Pemindaian bersifat statis (hanya membaca): lolos bukan jaminan aman, tidak lolos bukan vonis. Karena semuanya berjalan di ruang kerja terpisah, dampak repo yang buruk tetap terbatas di sana.'));
  return wrap;
}

function repoRow(r, reload) {
  const bad = r.danger > 0; const warn = r.warn > 0;
  const badge = bad ? [`${r.danger} berisiko tinggi`, 'danger'] : warn ? [`${r.warn} perlu perhatian`, 'warn'] : ['Tidak ada temuan', 'on'];
  return h('div', { class: 'skrow', role: 'button', tabindex: 0, onclick: () => openDetail(r, reload), onkeydown: (e) => { if (e.key === 'Enter') openDetail(r, reload); } },
    h('div', { class: 'appav sm', style: { '--c': bad ? '#b4443b' : warn ? '#b98a2f' : '#3f8f6a' } }, (r.id || '?').slice(0, 2).toUpperCase()),
    h('div', { class: 'grow', style: { minWidth: 0 } }, h('b', {}, r.id), h('span', {}, `${(r.stack || []).join(' · ') || 'bahasa tak terdeteksi'} · ${r.files} berkas · ${kb(r.bytes || 0)}`)),
    h('span', { class: `tag ${badge[1]}`, style: { flex: 'none' } }, badge[0]));
}

function openAdd(reload) {
  let picked = null; // berkas .zip yang dipilih lewat tombol folder (File dari penjelajah berkas)
  const IDLE = 'Ambil & periksa';
  const src = h('input', { class: 'inp mono', placeholder: 'https://github.com/pemilik/repo   atau   D:\\folder\\repo', spellcheck: 'false' });
  const btn = h('button', { class: 'btn pri' }, IDLE);

  // zip: tombol kotak kecil berikon folder -> membuka penjelajah berkas, seperti tombol unggah
  const fileIn = h('input', { type: 'file', accept: '.zip,application/zip,application/x-zip-compressed', hidden: true });
  const pickBtn = h('button', { class: 'zip-pick', type: 'button', title: 'Pilih berkas .zip dari komputer', 'aria-label': 'Pilih berkas zip dari komputer', onclick: () => fileIn.click() }, icon('folder'));
  const zipName = h('span', { class: 'zip-name' });
  const zipClear = h('button', { class: 'zip-x', type: 'button', title: 'Batalkan pilihan zip', 'aria-label': 'Batalkan pilihan zip', onclick: () => setPicked(null) }, icon('x'));
  const zipHint = h('span', { class: 'small muted' }, 'Klik tombol folder untuk memilih berkas .zip');
  const zipChip = h('div', { class: 'zip-chip' }, icon('file'), zipName, zipClear);
  zipChip.hidden = true;
  const setPicked = (f) => {
    picked = f;
    zipChip.hidden = !f; zipHint.hidden = !!f;
    pickBtn.classList.toggle('has', !!f);
    if (f) { zipName.textContent = `${f.name} · ${kb(f.size)}`; src.value = ''; }
    src.disabled = !!f;
  };
  fileIn.addEventListener('change', () => {
    const f = fileIn.files && fileIn.files[0]; fileIn.value = '';
    if (!f) return;
    if (!/\.zip$/i.test(f.name)) { toast('Pilih berkas berekstensi .zip', 'err'); return; }
    setPicked(f);
  });

  const m = modal(h('div', {}, h('h2', {}, 'Tambah repo'), h('p', { class: 'lead' }, 'Repo diambil ke dalam ruang kerja (bukan ke komputermu) dan dipindai sebelum apa pun dijalankan. Alamat repo harus https biasa. Folder di komputermu bisa ditulis lokasinya; berkas .zip dipilih lewat tombol folder.'),
    h('div', { class: 'field' }, h('label', {}, 'Alamat repo atau lokasi folder'), src),
    h('div', { class: 'field' }, h('label', {}, 'Atau unggah berkas zip'), h('div', { class: 'zip-row' }, pickBtn, zipHint, zipChip), fileIn),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), btn)));

  // zip dikirim ke penyimpanan NeVa dulu (penjelajah berkas hanya memberi isi berkas, bukan lokasinya), lalu diperiksa seperti biasa
  const upload = async (f) => {
    const r = await fetch(`/api/upload?name=${encodeURIComponent(f.name)}`, { method: 'POST', body: f, credentials: 'same-origin', headers: { 'Content-Type': 'application/octet-stream' } });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(j.error || `Galat ${r.status}`);
    return j.path;
  };
  const go = async () => {
    if (!picked && !src.value.trim()) return toast('Isi alamat repo, atau pilih berkas zip lewat tombol folder.', 'err');
    btn.disabled = true;
    try {
      let source = src.value.trim();
      if (picked) { btn.textContent = 'Mengunggah zip…'; source = await upload(picked); }
      btn.textContent = 'Mengambil dan memindai…';
      const r = await postGuarded('/api/repos', { source });
      if (!r) { btn.disabled = false; btn.textContent = IDLE; return; }
      m.close(); toast(`Repo ${r.id} ditambahkan. Sekarang minta lewat chat untuk memasang/menjalankannya.`, 'ok'); reload();
    } catch (e) { toast(e.message, 'err'); btn.disabled = false; btn.textContent = IDLE; }
  };
  btn.onclick = go; src.addEventListener('keydown', (e) => e.key === 'Enter' && go());
  setTimeout(() => src.focus(), 30);
}

function openDetail(r, reload) {
  const finds = (r.findings || []).map((f) => h('li', { class: `sfind ${f.level}` },
    h('div', { class: 'sf-top' }, h('span', { class: 'sf-tag' }, f.level === 'danger' ? 'Berisiko tinggi' : 'Perlu perhatian'), h('code', { class: 'sf-where' }, f.where)),
    h('div', { class: 'sf-what' }, f.what),
    f.snippet ? h('pre', { class: 'sf-snip' }, f.snippet) : null,
    h('div', { class: 'sf-why' }, h('b', {}, 'Kenapa: '), f.why)));
  const act = (fn, msg) => async () => { try { const x = await fn(); m.close(); toast(typeof msg === 'function' ? msg(x) : msg, 'ok'); reload(); } catch (e) { toast(e.message, 'err'); } };
  const m = modal(h('div', { class: 'safety' },
    h('h2', {}, r.id),
    h('p', { class: 'lead' }, `Di ruang kerja: ${r.path} · sumber: ${r.source} · ditambahkan ${when(r.addedAt)}`),
    r.note ? h('div', { class: 'callout' }, r.note) : null,
    r.binaries?.length ? h('div', { class: 'small muted' }, `Berkas biner: ${r.binaries.slice(0, 6).join(', ')}`) : null,
    finds.length ? h('div', { class: 'sbody' }, h('ul', { class: 'sflist' }, finds)) : h('div', { class: 'callout' }, 'Pemindai tidak menemukan pola berbahaya yang dikenalnya.'),
    r.readme ? h('details', {}, h('summary', {}, 'README (awal)'), h('pre', { class: 'skbody' }, r.readme)) : null,
    h('div', { class: 'foot', style: { justifyContent: 'space-between' } },
      h('button', { class: 'btn danger', onclick: async () => { if (await confirmBox(`Hapus repo ${r.id}?`, 'Folder repo dihapus dari ruang kerja.')) act(() => del(`/api/repos/${encodeURIComponent(r.id)}`), 'Repo dihapus')(); } }, icon('trash'), 'Hapus'),
      h('div', { style: { display: 'flex', gap: '8px' } },
        r.danger > 0 ? h('button', { class: 'btn', title: 'Menghapus berkas yang ditandai berisiko tinggi dari repo, lalu memindai ulang.', onclick: act(() => post(`/api/repos/${encodeURIComponent(r.id)}/strip`), (x) => `${x.removed} berkas dibuang`) }, 'Buang berkas berisiko') : null,
        h('button', { class: 'btn', onclick: act(() => post(`/api/repos/${encodeURIComponent(r.id)}/rescan`), 'Dipindai ulang') }, 'Pindai ulang'),
        h('button', { class: 'btn pri', onclick: () => m.close() }, 'Tutup')))));
}
