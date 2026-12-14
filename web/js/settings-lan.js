// Pengaturan → Perangkat (LAN): mode dua laptop.
//
// Alur (tiap langkah punya tombol Kembali, jadi salah pilih peran tidak mengunci):
//   Mode biasa (1 laptop) ── hanya dua pilihan: Utama atau Pembantu.
//   Utama     → halaman penuh isian (IP, port, kunci) → Hubungkan → halaman penuh "tersambung" + pengaturan yang bisa diubah.
//   Pembantu  → seluruh aplikasi berganti layar penuh (lihat lan-screen.js): info yang harus diisi di laptop utama;
//               setelah tersambung berubah jadi layar proses/log (laptop ini hanya jadi mesin). Batalkan/Putuskan = kembali ke awal.
import { h, toast, confirmBox, markSvg } from './util.js';
import { get, post, put, del } from './api.js';
import { toggle } from './ext.js';
import { runProvision } from './provision.js';
import { modelCard } from './lan-model.js';

export const LAN_EVENT = 'neva-lan-refresh';
export const pingLan = () => window.dispatchEvent(new Event(LAN_EVENT));

// ---------------------------------------------------------------- bagian kecil bersama
const dur = (s) => {
  s = Math.max(0, Math.round(s || 0));
  if (s < 60) return `${s} dtk`;
  if (s < 3600) return `${Math.floor(s / 60)} mnt`;
  const hr = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return hr >= 48 ? `${Math.floor(hr / 24)} hari` : `${hr} jam${m ? ` ${m} mnt` : ''}`;
};
const ago = (s) => (s < 3 ? 'baru saja' : `${dur(s)} lalu`);

async function copyText(text, what = 'Teks') {
  try { await navigator.clipboard.writeText(text); }
  catch {
    const t = h('textarea', { style: { position: 'fixed', opacity: '0' } }); t.value = text; document.body.append(t); t.select();
    try { document.execCommand('copy'); } finally { t.remove(); }
  }
  toast(`${what} disalin`, 'ok');
}

const orb = (state, glyph) => h('div', { class: `lan-orb ${state}`, 'aria-hidden': 'true' }, h('i'), h('i'), h('span', {}, glyph));
const hero = (state, glyph, title, sub, ...extra) => h('div', { class: `lan-hero ${state}` }, orb(state, glyph),
  h('div', { class: 'lan-hero-txt' }, h('b', {}, title), sub ? h('small', {}, sub) : null), ...extra);
const check = (state, name, note) => h('li', { class: `lan-ck ${state}` },
  h('i', { class: 'lan-ck-ic' }, state === 'ok' ? '✓' : state === 'off' ? '–' : state === 'run' ? '…' : '!'), h('div', {}, h('b', {}, name), h('small', {}, note)));
const steps = (...items) => h('ol', { class: 'lan-steps' }, items.map((t) => h('li', {}, t)));
const section = (title, sub, ...kids) => h('section', { class: 'lan-sec' }, title ? h('h4', { class: 'lan-sub' }, title) : null, sub ? h('p', { class: 'lan-lead' }, sub) : null, ...kids);
const tile = (w, title, ...kids) => h('section', { class: `tile w${w} lan-t` }, title ? h('h3', {}, title) : null, ...kids);

// Satu baris pilihan: sakelar + judul + keterangan + status.
const opt = (on, label, hint, chip, fn) => {
  const sw = toggle(on, fn);
  return h('div', { class: 'lan-opt', onclick: (e) => { if (!sw.contains(e.target)) sw.querySelector('input').click(); } },
    h('span', { class: 'lan-opt-txt' }, h('b', {}, label), h('small', {}, hint), chip ? h('em', { class: `lan-chip ${chip[0]}` }, chip[1]) : null), sw);
};

// Pembungkus aksi: satu tindakan sekali jalan, galat jadi toast.
function runner(box) {
  let busy = false;
  return async (fn) => {
    if (busy) return;
    busy = true; box?.classList.add('lan-busy');
    try { await fn(); } catch (e) { toast(e.message, 'err'); } finally { busy = false; box?.classList.remove('lan-busy'); }
  };
}

// ================================================================ jaringan, kabel, kecepatan, kesiapan (v2.5.0)
const KIND = { kabel: 'Kabel', wifi: 'WiFi', lain: 'Lain' };
const JOB = { perintah: 'Perintah', box: 'Ruang kerja (WSL)', mcp: 'Server MCP', 'uji kecepatan': 'Uji kecepatan' };
const jobName = (k) => JOB[k] || k;
const TOOLS = [['python', 'Python'], ['node', 'Node.js + npm'], ['uv', 'uv'], ['git', 'Git'], ['wsl', 'WSL'], ['box', 'Ruang kerja (neva-box)'], ['comfyui', 'ComfyUI'], ['suara', 'Suara (F5-TTS)'], ['llama', 'llama.cpp'], ['ollama', 'Ollama']];
const REQUIRED_TOOLS = ['python', 'node', 'uv', 'git'];

let netCache = null;                 // { at, data }: PowerShell tidak dipanggil tiap penggambaran ulang
let netOpen = false;
let speedState = null;               // null | 'run' | { ... hasil } | { error }
async function loadNet(fresh = false) {
  if (!fresh && netCache && Date.now() - netCache.at < 10000) return netCache.data;
  const d = await get(`/api/lan/net${fresh ? '?fresh=1' : ''}`);
  netCache = { at: Date.now(), data: d };
  return d;
}

const cmdBox = (label, cmd) => h('div', { class: 'lan-cmd' }, h('small', {}, label),
  h('div', { class: 'lan-cmd-row' }, h('code', { class: 'mono' }, cmd), h('button', { class: 'btn sm', type: 'button', onclick: () => copyText(cmd, 'Perintah') }, 'Salin')));
const adapterList = (list, empty) => (list.length
  ? h('ul', { class: 'lan-ads' }, list.map((a) => h('li', { class: `lan-ad ${a.up ? '' : 'down'}` },
    h('em', { class: `lan-chip ${a.kind === 'kabel' ? 'ok' : a.kind === 'wifi' ? 'warn' : ''}` }, KIND[a.kind] || a.kind),
    h('span', { class: 'mono' }, `${a.ip}/${a.prefix}`),
    h('small', {}, `${a.name}${a.up ? '' : ' · tidak aktif'}${a.linkLocal ? ' · alamat otomatis (tanpa IP manual)' : ''}`))))
  : h('p', { class: 'lan-lead' }, empty));
const fwBox = (state, cmd, who) => (state === 'manual'
  ? h('div', { class: 'callout warn' }, h('b', {}, `Firewall ${who} belum mengizinkan NeVa. `), 'Jalankan perintah ini di PowerShell sebagai Administrator, lalu coba lagi:', cmdBox('Izinkan NeVa di firewall', cmd))
  : null);

// Panel "Sambung dengan kabel": langkah, perintah IP manual, adaptor, firewall, uji kecepatan.
function netPanel(onRedraw) {
  const body = h('div', { class: 'lan-net-body' }, h('p', { class: 'lan-lead' }, 'Memuat…'));
  const det = h('details', { class: 'lan-more lan-net', open: netOpen, ontoggle: (e) => { netOpen = e.target.open; if (netOpen && !body.dataset.ok) fill(); } },
    h('summary', {}, 'Sambung dengan kabel LAN (disarankan)'), body);
  const speedRun = async (d) => {
    speedState = 'run'; render(d);
    try { speedState = await post('/api/lan/net/speed', { mb: 32 }); } catch (e) { speedState = { error: e.message }; }
    render(d);
  };
  function render(d) {
    body.dataset.ok = '1';
    const st = d.setup || {};
    const sp = speedState;
    const spView = sp === 'run' ? h('p', { class: 'lan-lead' }, 'Mengukur… (memindahkan 32 MB lewat kabel)')
      : sp && sp.error ? h('div', { class: 'callout err' }, sp.error)
      : sp ? h('div', { class: `callout ${sp.grade === 'lambat' ? 'warn' : 'ok'}` }, h('b', {}, sp.message), ` · latensi ${sp.latencyMs} ms${sp.via ? ` · lewat ${KIND[sp.via] || sp.via}` : ''}`)
      : null;
    body.replaceChildren(
      h('p', { class: 'lan-lead' }, 'Model bahasa (chat) tidak lewat LAN: ia tetap berjalan di laptop utama. Yang lewat kabel adalah tugas untuk laptop 2 (perintah, gambar & video, suara, server MCP, ruang kerja) dan, bila kamu mau, model suara yang dikirim sekali dari laptop utama (lihat “Model suara”). Kabel langsung membuatnya stabil, cepat, tanpa router, dengan latensi rendah.'),
      d.warnWifi ? h('div', { class: 'callout warn' }, h('b', {}, 'Kode sambungan memakai IP WiFi padahal kabel tersedia. '), 'Ganti kode dengan yang berisi IP kabel (di laptop 2 pilih IP berlabel Kabel), atau matikan WiFi di salah satu laptop.') : null,
      steps(
        'Colok satu kabel LAN langsung antara kedua laptop (kabel biasa cukup; port modern otomatis menyesuaikan).',
        `Jika tidak ada IP yang tampil, beri IP manual. Di PowerShell Administrator: laptop ini ${st.thisIp}, laptop satunya ${st.otherIp}, mask ${st.mask}. Gateway dan DNS dikosongkan.`,
        'Matikan WiFi di salah satu laptop, atau pastikan kode sambungan berisi IP kabel.',
        'Tekan Uji kecepatan di bawah setelah tersambung.'),
      cmdBox('Laptop ini', st.cmdThis || ''),
      cmdBox('Laptop satunya (jalankan di sana)', st.cmdOther || ''),
      cmdBox('Kembali ke IP otomatis (bila tidak dipakai lagi)', st.cmdUndo || ''),
      h('h4', { class: 'lan-sub' }, 'Adaptor laptop ini'), adapterList(d.adapters || [], 'Tidak ada adaptor jaringan aktif.'),
      d.helperConnected ? [h('h4', { class: 'lan-sub' }, 'Adaptor laptop 2'), adapterList(d.helperAdapters || [], d.helperNote || 'Laptop 2 tidak melaporkan adaptor.')] : null,
      fwBox(d.firewall, d.firewallCmd, 'di laptop ini'),
      d.helperConnected ? fwBox(d.helperFirewall, d.helperFirewallCmd, 'di laptop 2') : null,
      (d.publicNets || []).length ? h('div', { class: 'callout warn' }, h('b', {}, `Jaringan kabel “${d.publicNets[0]}” bertipe Public. `), 'Ubah ke Private agar Windows tidak memblokir sambungan:', cmdBox('PowerShell Administrator', d.privateCmd || '')) : null,
      (d.helperPublicNets || []).length ? h('div', { class: 'callout warn' }, h('b', {}, `Di laptop 2, jaringan kabel “${d.helperPublicNets[0]}” bertipe Public. `), 'Jalankan di laptop 2:', cmdBox('PowerShell Administrator', d.helperPrivateCmd || '')) : null,
      h('div', { class: 'row lan-actions' },
        d.helperConnected ? h('button', { class: 'btn pri', disabled: sp === 'run', onclick: () => speedRun(d) }, 'Uji kecepatan') : null,
        h('button', { class: 'btn', onclick: async () => { try { const n = await loadNet(true); render(n); } catch (e) { toast(e.message, 'err'); } } }, 'Periksa ulang adaptor'),
        d.helperConnected ? null : h('small', { class: 'lan-lead' }, 'Uji kecepatan tersedia setelah tersambung ke laptop 2.')),
      spView);
  }
  async function fill() {
    if (netCache) render(netCache.data);
    try { render(await loadNet()); } catch (e) { body.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
  }
  if (netOpen) fill();
  return det;
}

// Kesiapan laptop 2 + tombol pasang dari laptop utama.
function readyCard(hp, run) {
  const r = hp.ready;
  if (!r) return h('p', { class: 'lan-lead' }, 'Laptop 2 belum melaporkan kesiapan (NeVa di sana mungkin versi lama).');
  const missing = REQUIRED_TOOLS.filter((k) => !r[k]);
  return h('div', {},
    h('ul', { class: 'lan-checks' }, TOOLS.map(([k, label]) => check(r[k] ? 'ok' : (REQUIRED_TOOLS.includes(k) ? 'warn' : 'off'), label, r[k] ? 'Siap' : (REQUIRED_TOOLS.includes(k) ? 'Belum ada' : 'Belum terpasang (opsional)')))),
    h('p', { class: 'lan-lead' }, missing.length ? `Yang belum siap: ${missing.map((k) => TOOLS.find((t) => t[0] === k)[1]).join(', ')}. Perintah agen di laptop 2 memakai alat di laptop 2, jadi pasang dulu.` : 'Alat dasar lengkap. Perintah, build, dan skrip bisa berjalan di laptop 2.'),
    h('div', { class: 'row lan-actions' }, h('button', { class: 'btn pri', onclick: () => run(async () => { await runProvision(null, { manual: true, remote: true }); pingLan(); }) }, 'Pasang kelengkapan di laptop 2')));
}
const capChips = (hp) => h('div', { class: 'lan-caps' }, [['comfy', 'ComfyUI'], ['stt', 'STT'], ['tts', 'TTS'], ['mcp', 'MCP'], ['box', 'WSL']].map(([k, l]) => h('em', { class: `lan-chip ${hp[k] ? 'ok' : ''}` }, `${l} ${hp[k] ? '✓' : '✗'}`)));

// ================================================================ LAPTOP PEMBANTU (layar penuh)
let ipIdx = 0, codeKeyShown = false, logOpen = true, asking = false;

export function helperPage(v, onView) {
  const o = v.host || {};
  const connected = !!o.connected;
  const lost = !connected && o.seenAgo != null;           // pernah tersambung, kini diam
  const working = (o.busy || []).length > 0;
  const root = h('section', { class: 'lan-page lan-helper' });
  const run = runner(root);

  const state = !v.running ? 'err' : working ? 'busy' : connected ? 'ok' : lost ? 'warn' : 'wait';
  const glyph = { err: '!', busy: '⚙', ok: '✓', warn: '!', wait: '…' }[state];
  const title = !v.running ? 'Mode pembantu gagal menyala'
    : working ? 'Sedang mengerjakan tugas'
    : connected ? 'Tersambung & siap menerima tugas'
    : lost ? 'Sambungan terputus'
    : 'Menunggu laptop utama';
  const sub = !v.running ? 'Port mungkin dipakai program lain. Batalkan lalu coba lagi.'
    : working ? o.busy.map((b) => `${jobName(b.kind)} (${dur(b.secs)})`).join(' · ')
    : connected ? `Laptop utama ${o.from} · lewat ${o.link ? `${o.link.kind === 'kabel' ? 'kabel' : o.link.kind === 'wifi' ? 'WiFi' : 'jaringan lain'} (${o.link.name}, ${o.link.ip})` : 'jaringan'} · terakhir terdengar ${ago(o.seenAgo)}`
    : lost ? `Laptop utama terakhir terlihat ${ago(o.seenAgo)}. Pastikan NeVa terbuka di sana. Menunggu tersambung lagi…`
    : 'Isi data di bawah pada laptop utama, lalu tekan Hubungkan di sana.';

  const cancel = () => run(async () => {
    if (connected) {
      if (asking) return;                                   // dialog sudah terbuka: klik berulang tidak menumpuk dialog
      asking = true;
      let ok = false;
      try { ok = await confirmBox('Putuskan sambungan?', 'Laptop ini berhenti jadi pembantu dan kembali ke mode biasa. Tugas yang sedang berjalan dihentikan.', 'Putuskan'); }
      finally { asking = false; }
      if (!ok) return;
    }
    const r = await post('/api/lan', { share: false });
    codeKeyShown = false; ipIdx = 0; onView(r); pingLan();
  });

  const top = h('header', { class: 'lan-top' },
    h('div', { class: 'lan-brand' }, markSvg('lan-mark'), h('b', {}, 'NeVa'), h('span', { class: `lan-tag ${connected ? 'ok' : ''}` }, 'MODE PEMBANTU')),
    h('button', { class: 'btn danger', onclick: cancel }, connected ? 'Putuskan' : 'Batalkan'));

  const r = o.ready || {};
  const mkReady = () => h('ul', { class: 'lan-checks' },
    check('ok', 'Perintah, build, skrip', 'Siap. Alatnya (Node, Python, dll.) harus ada di laptop ini.'),
    check(r.comfy ? 'ok' : 'warn', 'Gambar & video (ComfyUI)', r.comfy ? 'Siap. ComfyUI menyala sendiri saat diminta.' : 'Belum siap. Pasang ComfyUI di Model → Gambar & video, lalu nyalakan konektornya.'),
    check(r.stt && r.tts ? 'ok' : 'warn', 'Suara (STT & TTS)', r.stt && r.tts ? 'Siap.' : `Belum lengkap: ${[!r.stt && 'mendengar (STT)', !r.tts && 'berbicara (TTS)'].filter(Boolean).join(' dan ')} masih memakai suara browser. Pilih mesin suara di Pengaturan → Suara. Untuk F5-TTS cukup pasang mesinnya di sini; rekaman suara diunggah di laptop utama, dan modelnya bisa dikirim dari laptop utama lewat LAN (Pengaturan → Perangkat → Model suara) tanpa mengunduh ulang.`),
    check(r.mcp ? 'ok' : 'off', 'Server MCP', r.mcp ? 'Siap menjalankan server MCP untuk laptop utama.' : 'Tidak tersedia di build ini.'),
    check(r.box ? 'ok' : 'off', 'Ruang kerja WSL (neva-box)', r.box ? 'Siap dipakai laptop utama bila sakelarnya dinyalakan di sana.' : 'Belum terpasang di laptop ini. Laptop utama bisa memasangnya.'),
    check(!r.tools || REQUIRED_TOOLS.every((k) => r.tools[k]) ? 'ok' : 'warn', 'Alat dasar (Python, Node.js, uv, Git)', !r.tools ? 'Belum diperiksa.' : REQUIRED_TOOLS.every((k) => r.tools[k]) ? 'Lengkap.' : `Belum ada: ${REQUIRED_TOOLS.filter((k) => !r.tools[k]).join(', ')}. Dari laptop utama: Pengaturan → Perangkat → Pasang kelengkapan di laptop 2.`));

  // ---- log proses
  const log = o.log || [];
  const mkLog = () => h('details', { class: 'lan-more lan-logbox', open: logOpen || connected, ontoggle: (e) => { logOpen = e.target.open; } },
    h('summary', {}, `Log proses${log.length ? ` (${log.length})` : ''}`),
    log.length
      ? h('ul', { class: 'lan-log' }, log.map((l) => h('li', { class: l.level }, h('time', {}, ago(l.ago)), h('span', {}, l.text))))
      : h('p', { class: 'lan-lead' }, 'Belum ada kegiatan. Tugas dari laptop utama akan muncul di sini.'));

  const stat = (k, val) => h('div', { class: 'lan-stat' }, h('b', {}, val), h('small', {}, k));
  const fwWarn = () => fwBox(o.firewall, o.firewallCmd, 'di laptop ini');
  const mkStats = () => h('div', { class: 'lan-stats' },
    stat('Tugas selesai', o.done ?? 0), stat('Gagal', o.failed ?? 0), stat('Menyala sejak', dur(o.uptime)),
    stat('Tugas terakhir', o.last ? `${jobName(o.last.kind)} ${o.last.ok ? '✓' : '✗'} · ${ago(o.last.ago)}` : 'belum ada'));

  const mkLid = () => h('details', { class: 'lan-more' },
    h('summary', {}, o.awake ? 'Laptop ini tidak akan tidur sendiri' : 'Atur agar laptop ini tidak tidur'),
    h('p', { class: 'lan-lead' }, 'NeVa mencegah Windows masuk mode tidur selama mode pembantu menyala. Untuk menutup penutup (lid) laptop, ubah dulu: Windows → Pengaturan → Sistem → Daya → “Saat saya menutup penutup” → Tidak melakukan apa-apa. Biarkan charger tersambung.'));

  // ---- data untuk laptop utama
  const codes = v.codes || [];
  const cur = codes[Math.min(ipIdx, codes.length - 1)];
  const kv = (label, value, secret) => {
    let shown = !secret;
    const val = h('span', { class: 'mono lan-kv-v' }, shown ? value : '•'.repeat(14));
    const eye = secret ? h('button', { class: 'btn sm', type: 'button', onclick: () => { shown = !shown; codeKeyShown = shown; val.textContent = shown ? value : '•'.repeat(14); eye.textContent = shown ? 'Sembunyi' : 'Lihat'; } }, 'Lihat') : null;
    if (secret && codeKeyShown) { shown = true; val.textContent = value; eye.textContent = 'Sembunyi'; }
    return h('div', { class: 'lan-kv' }, h('small', {}, label), h('div', { class: 'lan-kv-row' }, val, eye, h('button', { class: 'btn sm', type: 'button', onclick: () => copyText(value, label) }, 'Salin')));
  };
  const mkInfo = () => !codes.length
    ? h('div', { class: 'callout err' }, 'Alamat LAN tidak ditemukan. Sambungkan laptop ini ke router (Wi-Fi atau kabel LAN), lalu tunggu beberapa detik.')
    : h('div', { class: 'lan-give' },
      codes.length > 1 ? h('div', { class: 'seg lan-ips' }, codes.map((c, i) => h('button', { class: i === ipIdx ? 'on' : '', onclick: () => { ipIdx = i; onView(v, true); } }, `${c.ip} · ${KIND[c.kind] || c.kind}${c.recommended ? ' ★' : ''}`))) : null,
      cur.kind === 'wifi' && codes.some((c) => c.kind === 'kabel') ? h('div', { class: 'callout warn' }, 'Kode ini berisi IP WiFi. Kabel tersedia: pilih IP berlabel Kabel (★ disarankan).') : null,
      cur.kind === 'kabel' ? h('p', { class: 'lan-lead' }, `Lewat kabel (${cur.name}) · disarankan: stabil dan tanpa router.`) : null,
      h('div', { class: 'lan-kvs' }, kv('Alamat IP', cur.ip), kv('Port', String(v.port)), kv('Kunci', v.key, true)),
      h('div', { class: 'lan-give-all' },
        h('button', { class: 'btn pri', onclick: () => copyText(cur.code, 'Kode lengkap') }, 'Salin kode lengkap'),
        h('small', {}, 'Cukup tempel kode lengkap di satu kotak di laptop utama; IP, port, dan kunci terisi otomatis.')));

  const waitView = () => [
    section('Isi di laptop utama', 'Buka NeVa di laptop utama → Pengaturan → Perangkat (LAN) → pilih “Laptop utama”, lalu isi:', mkInfo(),
      steps('Di laptop utama, pilih peran “Laptop utama”.', 'Isi IP, port, dan kunci di atas (atau tempel kode lengkap), lalu tekan Hubungkan.', 'Bila Windows Firewall bertanya, izinkan untuk jaringan Private.', 'Kedua laptop harus di jaringan yang sama (router), lewat kabel LAN atau Wi-Fi.'),
      h('div', { class: 'row lan-actions' }, h('button', { class: 'btn', onclick: () => run(async () => { if (await confirmBox('Ganti kunci?', 'Kunci lama langsung tidak berlaku; laptop utama harus mengisi kunci baru.', 'Ganti', false)) onView(await post('/api/lan/reset-key')); }) }, 'Ganti kunci'))),
    fwWarn(),
    section('Kesiapan laptop ini', null, mkReady()),
    netPanel(), mkLog(), mkLid()];
  const engineView = () => [mkStats(), fwWarn(), section('Kesiapan laptop ini', null, mkReady()), netPanel(), mkLog(), mkLid(),
    h('details', { class: 'lan-more' }, h('summary', {}, 'Data sambungan (untuk menyambung ulang)'), mkInfo())];

  root.append(top, hero(state, glyph, title, sub), ...(connected ? engineView() : waitView()));
  return root;
}

// ================================================================ LAPTOP UTAMA + pilihan peran
export async function mountLan(box) {
  const draft = { ip: '', port: '8899', key: '' };    // isian dipertahankan saat tampilan digambar ulang
  let stage = null;                                   // null = mulai, 'utama' = halaman isian
  let last = null;
  let linkSteps = null;                               // animasi "proses keberhasilan" setelah tersambung
  const run = runner(box);

  const reload = async () => draw(await get('/api/lan'));
  const setStage = (s) => { stage = s; draw(last); };

  const parseCode = (txt) => {
    const m = String(txt).trim().match(/^\[?([0-9a-fA-F.:]+?)\]?(?::(\d{2,5}))?#([0-9a-fA-F]{8,})$/);
    return m ? { ip: m[1], port: m[2] || '8899', key: m[3] } : null;
  };

  // ---------------------------------------------------------------- 1. pilih peran (mode biasa)
  const choosePage = () => {
    const card = (num, cls, title, text, points, cta, fn) => h('button', { class: `tile w6 lan-t lan-choice ${cls}`, onclick: fn },
      h('span', { class: 'lan-choice-n' }, num), h('b', {}, title), h('p', {}, text),
      h('ul', {}, points.map((p) => h('li', {}, p))), h('span', { class: 'lan-choice-go' }, cta));
    return h('div', { class: 'bento' },
      h('section', { class: 'tile w12 lan-t' }, h('div', { class: 'lan-top' }, h('h3', { class: 'lan-h3' }, 'Perangkat (LAN)'), h('span', { class: 'lan-tag' }, 'MODE BIASA · 1 LAPTOP')),
        h('p', { class: 'tile-lead' }, 'Satu laptop saja? Tidak ada yang perlu diatur: NeVa berjalan seperti biasa. Pilih peran hanya bila kamu memakai dua laptop.')),
      card('1', 'main', 'Laptop utama', 'Laptop yang menjalankan model AI dan percakapan. Ia mengirim tugas berat ke laptop pembantu.',
        ['Menyambung ke laptop pembantu lewat IP, port, dan kunci', 'Memilih tugas mana yang dikirim (perintah, gambar & video, suara)'], 'Pilih sebagai utama →', () => setStage('utama')),
      card('2', 'helper', 'Laptop pembantu', 'Laptop kedua yang hanya jadi mesin. Seluruh aplikasi berubah jadi layar penuh berisi data sambungan, lalu log proses.',
        ['Menampilkan IP, port, dan kunci untuk diisi di laptop utama', 'Bisa dibatalkan kapan saja untuk kembali ke mode biasa'], 'Pilih sebagai pembantu →',
        () => run(async () => { await post('/api/lan', { share: true }); pingLan(); await reload(); })),
      h('section', { class: 'tile w12 lan-t' }, netPanel()),
      h('p', { class: 'lan-foot' }, 'Salah pilih? Setiap langkah punya tombol Kembali, dan memilih peran tidak mengubah apa pun sampai kamu menyambungkannya.'));
  };

  // ---------------------------------------------------------------- 2. halaman isian (utama)
  const connectPage = (v) => {
    const paired = v.paired;
    const lostLink = paired && v.mode !== 2;          // tersimpan tapi laptop 2 tidak terdeteksi
    const status = !lostLink ? null
      : h('div', { class: 'callout warn lan-banner' }, h('b', {}, 'Laptop 2 tidak terdeteksi. '),
        `Tugas tetap dikerjakan di laptop ini. Alamat tersimpan: ${v.helperAddr || '—'}. Pastikan laptop 2 menyala, NeVa terbuka, dan mode pembantunya aktif, lalu coba lagi.`);
    const field = (label, hint, el) => h('div', { class: 'field' }, h('label', {}, label), el, hint ? h('div', { class: 'hl' }, hint) : null);
    const ipIn = h('input', { class: 'inp mono', value: draft.ip, placeholder: v.helperAddr ? v.helperAddr.split(':')[0] : '192.168.1.11', spellcheck: false, autocomplete: 'off', oninput: (e) => { draft.ip = e.target.value.trim(); } });
    const portIn = h('input', { class: 'inp mono', value: draft.port, placeholder: '8899', inputmode: 'numeric', spellcheck: false, oninput: (e) => { draft.port = e.target.value.trim(); } });
    const keyIn = h('input', { class: 'inp mono', type: 'password', value: draft.key, placeholder: paired ? 'kosongkan untuk memakai kunci tersimpan' : 'kunci dari laptop 2', spellcheck: false, autocomplete: 'off', oninput: (e) => { draft.key = e.target.value.trim(); } });
    const eye = h('button', { class: 'btn', type: 'button', onclick: () => { keyIn.type = keyIn.type === 'password' ? 'text' : 'password'; eye.textContent = keyIn.type === 'password' ? 'Lihat' : 'Sembunyi'; } }, 'Lihat');
    const fill = (c) => { Object.assign(draft, c); ipIn.value = c.ip; portIn.value = c.port; keyIn.value = c.key; };
    const whole = h('input', { class: 'inp mono', placeholder: '192.168.x.x:8899#kunci…  (tempel kode lengkap di sini)', spellcheck: false, autocomplete: 'off',
      oninput: (e) => { const c = parseCode(e.target.value); if (c) { fill(c); e.target.value = ''; toast('Kode terbaca: IP, port, dan kunci terisi', 'ok'); } } });
    const paste = h('button', { class: 'btn', type: 'button', onclick: () => run(async () => {
      const t = (await navigator.clipboard.readText()).trim(); const c = parseCode(t);
      if (!c) throw new Error('Isi clipboard bukan kode sambungan. Salin “kode lengkap” dari laptop 2.');
      fill(c);
    }) }, 'Tempel kode');

    const msg = h('div', { class: 'lan-msg', hidden: true });
    const connect = () => run(async () => {
      msg.hidden = true;
      const usingSaved = lostLink && !draft.ip && !draft.key;
      if (usingSaved) { await reload(); return; }
      if (!draft.ip || !draft.key) throw new Error('Isi IP dan kunci dari laptop 2 (atau tempel kode lengkap).');
      const port = draft.port || '8899';
      if (!/^\d{4,5}$/.test(port) || +port < 1024 || +port > 65535) throw new Error('Port harus angka 1024–65535 (bawaan 8899).');
      linkSteps = [['run', 'Menghubungi laptop 2', `${draft.ip}:${port}`]]; showLink();
      let r;
      try { r = await post('/api/lan/helper', { code: `${draft.ip}:${port}#${draft.key}` }); }
      catch (e) {
        linkSteps = null; draw(last);
        const m2 = box.querySelector('.lan-msg'); if (m2) { m2.hidden = false; m2.replaceChildren(h('b', {}, 'Belum tersambung'), h('p', {}, e.message), h('ul', {}, [
          'NeVa terbuka di laptop 2 dan layarnya sudah “Mode pembantu”.', 'Kedua laptop di jaringan yang sama (bukan tamu/guest Wi-Fi).', 'Firewall Windows di laptop 2 mengizinkan NeVa untuk jaringan Private.', 'IP, port, dan kunci sama persis dengan yang tampil di laptop 2.'].map((t) => h('li', {}, t)))); }
        return;
      }
      const hp = r.helper || {};
      const seq = [
        ['ok', 'Laptop 2 dijangkau', `${hp.address} · respons ${hp.ms} ms`],
        ['ok', 'Kunci cocok', 'Sambungan ditandatangani & aman di jaringan lokal'],
        ['ok', 'Perintah, build, skrip agen', 'Siap'],
        [hp.comfy ? 'ok' : 'warn', 'Gambar & video (ComfyUI)', hp.comfy ? 'Siap' : 'Belum siap di laptop 2 — sementara dikerjakan di laptop ini'],
        [hp.stt && hp.tts ? 'ok' : 'warn', 'Suara (STT & TTS)', hp.stt && hp.tts ? 'Siap' : 'Belum lengkap di laptop 2 — sebagian dikerjakan di laptop ini']];
      linkSteps = []; for (const s of seq) { linkSteps.push(s); showLink('Tersambung', true); await new Promise((res) => setTimeout(res, 330)); }
      await new Promise((res) => setTimeout(res, 500));
      linkSteps = null; Object.assign(draft, { ip: '', key: '' }); stage = null; draw(r);
    });

    return h('div', { class: 'bento' },
      h('section', { class: 'tile w12 lan-t' },
        h('div', { class: 'lan-top' },
          h('button', { class: 'btn sm', onclick: lostLink ? () => run(async () => { if (await confirmBox('Lepas laptop 2?', 'Alamat dan kunci tersimpan dihapus; NeVa kembali ke mode biasa (1 laptop).', 'Lepas & kembali')) { draw(await del('/api/lan/helper')); stage = null; draw(last); } }) : () => setStage(null) }, lostLink ? '← Putuskan & kembali' : '← Kembali'),
          h('span', { class: 'lan-tag' }, 'LAPTOP UTAMA')),
        h('h3', {}, lostLink ? 'Hubungkan ulang ke laptop pembantu' : paired ? 'Ganti kode sambungan' : 'Hubungkan ke laptop pembantu'),
        h('p', { class: 'tile-lead' }, 'Isi data yang tampil di layar laptop pembantu.'), status),
      tile(7, 'Data sambungan',
        field('Kode lengkap (opsional)', 'Tempel satu kode, dan tiga kotak di bawah terisi sendiri.', h('div', { class: 'lan-inrow' }, whole, paste)),
        h('div', { class: 'lan-grid' }, field('Alamat IP laptop 2', null, ipIn), field('Port', null, portIn)),
        field('Kunci', null, h('div', { class: 'lan-inrow' }, keyIn, eye)),
        msg,
        h('div', { class: 'row lan-actions' },
          h('button', { class: 'btn pri lan-go', onclick: connect }, lostLink && !draft.ip && !draft.key ? 'Coba lagi' : 'Hubungkan'),
          lostLink ? h('button', { class: 'btn', onclick: () => run(reload) }, 'Cek lagi') : null)),
      tile(5, 'Cara menyambung',
        steps('Di laptop kedua: Pengaturan → Perangkat (LAN) → pilih “Laptop pembantu”.', 'Layar di sana menampilkan IP, port, dan kunci. Salin atau tempel kode lengkapnya di sini.', 'Tekan Hubungkan. Kedua laptop harus di jaringan yang sama.'),
        h('div', { class: 'lan-link', id: 'lan-link', hidden: true })),
      h('section', { class: 'tile w12 lan-t' }, netPanel()));
  };

  // Panel proses di halaman isian: ditampilkan saat menghubungi dan saat berhasil.
  function showLink(title = 'Menghubungi laptop 2…', done = false) {
    const el = box.querySelector('#lan-link'); if (!el || !linkSteps) return;
    el.hidden = false;
    el.replaceChildren(h('b', { class: 'lan-link-t' }, title), h('ul', { class: 'lan-checks' }, linkSteps.map(([st, n, d]) => check(st, n, d))),
      done ? null : h('div', { class: 'lan-bar' }, h('i')));
    el.scrollIntoView?.({ block: 'nearest', behavior: 'smooth' });
  }

  // ---------------------------------------------------------------- 3. tersambung (Mode 2)
  const connectedPage = (v) => {
    const hp = v.helper;
    const part = (key, label, hint, ok, okNote, noNote, offNote = 'Dimatikan: dikerjakan di laptop ini') => {
      const chip = !v[key] ? ['off', offNote] : ok ? ['ok', okNote] : ['warn', noNote];
      return opt(v[key], label, hint, chip, (on) => run(async () => { await put('/api/settings', { lan: { [key]: on } }); await reload(); }));
    };
    const fb = v.fallback && v.fallback.ago < 900 ? h('div', { class: 'callout warn' }, h('b', {}, 'Ada tugas yang jatuh kembali ke laptop ini. '), v.fallback.msg, ` (${ago(v.fallback.ago)})`) : null;
    const change = h('details', { class: 'lan-more' }, h('summary', {}, 'Ganti kode sambungan'),
      h('p', { class: 'lan-lead' }, 'Dipakai bila laptop 2 mengganti kunci atau IP-nya.'),
      h('div', { class: 'row lan-actions' }, h('button', { class: 'btn', onclick: () => setStage('ganti') }, 'Isi kode baru')));
    return h('div', { class: 'bento' },
      h('section', { class: 'tile w12 lan-t' },
        h('div', { class: 'lan-top' }, h('span', { class: 'lan-tag ok' }, 'MODE 2 AKTIF'),
          h('button', { class: 'btn danger sm', onclick: () => run(async () => { if (await confirmBox('Putuskan dari laptop 2?', 'Semua tugas kembali dikerjakan di laptop ini (mode biasa). Alamat dan kunci tersimpan dihapus.', 'Putuskan & kembali')) { draw(await del('/api/lan/helper')); } }) }, 'Putuskan & kembali')),
        hero('ok', '✓', 'Laptop 2 tersambung & siap bekerja', `${hp.address} · respons ${hp.ms} ms`,
          h('button', { class: 'btn sm lan-hero-btn', onclick: () => run(async () => { await reload(); toast('Sambungan diperiksa ulang', 'ok'); }) }, 'Uji sambungan')),
        fb),
      tile(7, 'Pembagian tugas',
        h('p', { class: 'tile-lead' }, 'Yang dikirim ke laptop 2. Sisanya tetap dikerjakan di laptop ini. Perubahan langsung berlaku.'),
        h('div', { class: 'lan-opts' },
          part('exec', 'Perintah, build, skrip agen', 'Dijalankan di laptop 2 pada salinan folder kerja; hasilnya disalin balik.', true, 'Dikerjakan laptop 2', ''),
          part('media', 'Gambar & video (ComfyUI)', 'Dibuat oleh ComfyUI di laptop 2.', hp.comfy, 'Dikerjakan laptop 2', 'ComfyUI belum siap di laptop 2 → dikerjakan di laptop ini'),
          part('voice', 'Suara (STT & TTS)', 'Mendengar dan berbicara lewat mesin suara laptop 2.', hp.stt && hp.tts, 'Dikerjakan laptop 2', 'Mesin suara belum lengkap di laptop 2 → sebagian dikerjakan di laptop ini'),
          part('mcp', 'Server MCP', 'Per server, pilih “Jalankan di: Laptop 2” di Pengaturan → Server MCP. Sakelar ini mengizinkannya; bawaan server tetap di laptop ini.', hp.mcp, 'Boleh dijalankan di laptop 2', 'Laptop 2 belum mendukung server MCP jarak jauh', 'Dimatikan: semua server MCP di laptop ini'),
          part('box', 'Ruang kerja WSL (repo & neva-box)', 'Repo tetap di tempat ia dibuat: memindahkan ke laptop 2 tidak memindahkan data yang sudah ada. Pilih dengan sadar.', hp.box, 'Ruang kerja dikerjakan laptop 2', 'neva-box belum terpasang di laptop 2', 'Dimatikan: ruang kerja tetap di laptop ini')),
        capChips(hp)),
      tile(5, 'Sambungan',
        h('div', { class: 'lan-stats lan-stats-col' },
          h('div', { class: 'lan-stat' }, h('b', { class: 'mono' }, hp.address), h('small', {}, 'Alamat laptop 2')),
          h('div', { class: 'lan-stat' }, h('b', {}, `${hp.ms} ms`), h('small', {}, 'Waktu respons')),
          h('div', { class: 'lan-stat' }, h('b', {}, 'Tiap ±8 dtk'), h('small', {}, 'Dicek otomatis'))), change),
      tile(12, 'Jaringan & kabel', netPanel()),
      tile(12, 'Model suara (kirim lewat LAN)', modelCard()),
      tile(12, 'Kesiapan laptop 2', readyCard(hp, run)));
  };

  // ---------------------------------------------------------------- gambar
  const draw = (v) => {
    last = v;
    let page;
    if (v.share) page = helperPage(v, draw);                       // layar penuh pembantu juga muncul di atas seluruh aplikasi (lan-screen.js)
    else if (stage === 'utama' || stage === 'ganti') page = connectPage(v);
    else if (v.paired && v.mode === 2) page = connectedPage(v);
    else if (v.paired) page = connectPage(v);
    else page = choosePage();
    box.replaceChildren(h('div', { class: 'lan-root' }, page));
    if (linkSteps) showLink();
  };

  await reload();

  // Perbarui otomatis, kecuali sedang mengetik atau ada proses berjalan.
  const timer = setInterval(async () => {
    if (!box.isConnected) { clearInterval(timer); return; }
    const a = document.activeElement, typing = box.contains(a) && a.tagName === 'INPUT' && ['text', 'password'].includes(a.type);
    if (document.hidden || typing || linkSteps || box.classList.contains('lan-busy')) return;
    try { const v = await get('/api/lan'); if (JSON.stringify(v) !== JSON.stringify(last)) draw(v); } catch { /* biarkan tampilan terakhir */ }
  }, 3000);
  window.addEventListener(LAN_EVENT, () => { if (box.isConnected && !linkSteps) get('/api/lan').then(draw).catch(() => {}); });
}
