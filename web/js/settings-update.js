// Pengaturan > Pembaruan: versi terpasang, periksa pembaruan, dan proses pembaruan yang kelihatan
// (tahap, berkas, log, galat lengkap). Semua data berasal dari server (/api/update/*), tidak ada tebakan di sisi UI.
import { h, icon, markSvg, toast, confirmBox, bytes, eta } from './util.js';
import { get, post } from './api.js';

const ORDER = ['cek', 'sums', 'unduh', 'verif', 'jalan', 'pasang'];
const WEIGHT = { cek: 5, sums: 5, unduh: 60, verif: 10, jalan: 5, pasang: 15 };
const POLL_MS = 400;

// Hasil pemeriksaan terakhir bertahan selama aplikasi terbuka, jadi pindah tab tidak menghapusnya.
let cache = null;

const secs = (ms) => (ms >= 1000 ? `${(ms / 1000).toFixed(1)} dtk` : '<1 dtk');
const clock = (iso) => { try { return new Date(iso).toLocaleTimeString('id-ID', { hour: '2-digit', minute: '2-digit', second: '2-digit' }); } catch { return ''; } };

async function copyText(text) {
  try { await navigator.clipboard.writeText(text); }
  catch {
    const t = h('textarea', { style: { position: 'fixed', opacity: 0 } }, text);
    document.body.append(t); t.select();
    try { document.execCommand('copy'); } finally { t.remove(); }
  }
  toast('Laporan disalin', 'ok');
}

// Kotak galat: pesan, saran, dan detail teknis. `report` = teks lengkap untuk disalin.
function errBox({ message, hint, detail, report, actions = [] }) {
  return h('div', { class: 'upd-err', role: 'alert' },
    h('div', { class: 'upd-err-h' }, icon('warn'), h('b', {}, message || 'Terjadi galat')),
    hint ? h('p', { class: 'upd-hint' }, hint) : null,
    detail ? h('details', { class: 'upd-det', open: true }, h('summary', {}, 'Detail teknis'), h('pre', {}, detail)) : null,
    h('div', { class: 'upd-err-a' },
      report ? h('button', { class: 'btn sm', onclick: () => copyText(report) }, icon('copy'), ' Salin laporan') : null, ...actions));
}

const errReport = (title, e) => [`${title}`, `Pesan: ${e.message}`, e.data?.hint ? `Saran: ${e.data.hint}` : '', e.data?.detail ? `Detail:\n${e.data.detail}` : ''].filter(Boolean).join('\n');

export async function mountUpdate(box) {
  const ver = await get('/api/health').then((j) => j.version).catch(() => '?');
  let timer = null, failCount = 0, lastPhase = 'idle', lastStart = '', logN = 0, instN = 0, workDir = '';
  let dismissed = false;
  const fileRows = new Map();

  // ---------- kartu versi + hasil periksa ----------
  const metaRepo = h('span', { class: 'muted small' });
  const metaChecked = h('span', { class: 'muted small' }, 'Belum diperiksa');
  const checkBtn = h('button', { class: 'btn pri', onclick: () => doCheck() }, icon('refresh'), ' Periksa pembaruan');
  const verCard = h('section', { class: 'tile w5 upd-ver' },
    h('div', { class: 'upd-brand' }, markSvg('upd-mark'), h('div', {}, h('div', { class: 'muted small' }, 'NeVa Agents'), h('div', { class: 'upd-v' }, `v${ver}`))),
    h('div', { class: 'upd-meta' }, h('span', { class: 'muted small' }, `Platform: ${navigator.userAgent.includes('Windows') ? 'Windows' : navigator.platform}`), metaRepo, metaChecked),
    checkBtn);
  const result = h('section', { class: 'tile w7 upd-result' });

  // ---------- kartu proses ----------
  const title = h('h3', { class: 'upd-title' });
  const sub = h('div', { class: 'muted small upd-sub' });
  const cancelBtn = h('button', { class: 'btn sm', onclick: async () => { cancelBtn.disabled = true; await post('/api/update/cancel').catch(() => {}); } }, 'Batalkan');
  const fill = h('i');
  const meter = h('div', { class: 'upd-meter' }, h('div', { class: 'upd-track' }, fill), h('span', { class: 'mono small' }));
  const pct = meter.querySelector('span');
  const stepEls = ORDER.map((id) => {
    const mark = h('span', { class: 'upd-mark-s' }, h('i', { class: 'upd-spin' }), icon('check'), icon('x'));
    const label = h('b', {}), detail = h('span', { class: 'muted small' }), time = h('em', { class: 'mono small muted' });
    const li = h('li', { class: 's-pending', 'data-id': id }, mark, h('div', { class: 'grow' }, label, detail), time);
    return { id, li, label, detail, time };
  });
  const stepList = h('ol', { class: 'upd-steps' }, stepEls.map((s) => s.li));
  const filesBox = h('div', { class: 'upd-files' });
  const instHead = h('h4', { hidden: true });
  const instList = h('div', { class: 'upd-inst', hidden: true });
  const term = h('div', { class: 'upd-term', role: 'log', 'aria-label': 'Log pembaruan' });
  const errHost = h('div');
  const waitBox = h('div', { class: 'upd-wait', hidden: true },
    h('i', { class: 'upd-spin lg' }),
    h('div', {}, h('b', {}, 'NeVa sedang menutup agar berkasnya bisa diganti'), h('p', { class: 'muted small' }, 'Installer memasang berkas, lalu NeVa terbuka lagi sendiri. Kalau jendela baru belum muncul dalam satu menit, buka NeVa Agents dari Start Menu atau Desktop; hasilnya akan tampil di tab ini.')));
  const run = h('section', { class: 'tile w12 upd-run', hidden: true },
    h('div', { class: 'upd-head' }, h('div', {}, title, sub), cancelBtn), meter, waitBox,
    h('div', { class: 'upd-cols' }, stepList, h('div', {}, h('h4', {}, 'Berkas'), filesBox, instHead, instList)),
    h('h4', {}, 'Log'), term, errHost);

  const lastBox = h('section', { class: 'tile w12 upd-last', hidden: true });

  box.replaceChildren(h('div', { class: 'bento' }, verCard, result, run, lastBox));

  // ---------- hasil periksa ----------
  function showResult(r) {
    if (!r) { result.replaceChildren(h('h3', {}, 'Pembaruan'), h('p', { class: 'muted' }, 'Tekan “Periksa pembaruan” untuk melihat apakah ada versi yang lebih baru di GitHub.')); return; }
    if (r === 'loading') { result.replaceChildren(h('h3', {}, 'Pembaruan'), h('div', { class: 'upd-line' }, h('i', { class: 'upd-spin' }), h('span', {}, 'Menghubungi GitHub…'))); return; }
    if (r.error) {
      const e = r.error;
      result.replaceChildren(h('h3', {}, 'Pembaruan'), errBox({ message: e.message, hint: e.data?.hint, detail: e.data?.detail, report: errReport(`Gagal memeriksa pembaruan (versi ${ver})`, e), actions: [h('button', { class: 'btn sm pri', onclick: () => doCheck() }, 'Coba lagi')] }));
      return;
    }
    metaRepo.textContent = r.repo ? `Sumber: github.com/${r.repo}` : '';
    metaChecked.textContent = r.checkedAt ? `Terakhir diperiksa: ${clock(r.checkedAt)}` : '';
    if (r.unsupported) { result.replaceChildren(h('h3', {}, 'Pembaruan'), h('div', { class: 'callout warn' }, r.unsupported)); return; }
    if (r.available) {
      const ok = r.canApply && r.hasSums;
      const go = h('button', { class: 'btn pri', disabled: !ok, onclick: () => begin(r) }, icon('download'), ` Perbarui ke v${r.latest}`);
      result.replaceChildren(
        h('h3', {}, 'Pembaruan'),
        h('div', { class: 'upd-avail' }, h('span', { class: 'upd-ico bolt' }, icon('bolt')), h('div', {}, h('b', {}, `Versi ${r.latest} tersedia`), h('div', { class: 'muted small' }, `Kamu memakai ${r.current}. Installer: ${r.assetName} · ${bytes(r.size)}`))),
        r.problem ? h('div', { class: 'callout warn' }, r.problem) : null,
        !r.canApply ? h('div', { class: 'callout warn' }, 'Pembaruan otomatis hanya tersedia di Windows. Unduh versi baru dari halaman rilis.') : null,
        r.notes ? h('details', { class: 'upd-det' }, h('summary', {}, 'Catatan rilis'), h('pre', { class: 'upd-notes' }, r.notes)) : null,
        h('div', { class: 'upd-actions' }, go, r.page ? h('a', { class: 'btn sm', href: r.page, target: '_blank', rel: 'noopener' }, 'Halaman rilis') : null));
      return;
    }
    result.replaceChildren(
      h('h3', {}, 'Pembaruan'),
      h('div', { class: 'upd-avail' }, h('span', { class: `upd-ico ${r.problem ? 'warn' : 'ok'}` }, icon(r.problem ? 'warn' : 'check')),
        h('div', {}, h('b', {}, r.problem ? 'Ada rilis baru, tetapi belum bisa dipasang otomatis' : 'Sudah versi terbaru'),
          h('div', { class: 'muted small' }, r.newest ? `Rilis terbaru di GitHub: ${r.newest} · kamu memakai v${r.current}` : `Belum ada rilis di GitHub untuk dibandingkan (memeriksa ${r.scanned ?? 0} rilis) · kamu memakai v${r.current}`))),
      r.problem ? h('div', { class: 'callout warn' }, r.problem) : null);
  }

  async function doCheck() {
    checkBtn.disabled = true; checkBtn.classList.add('busy');
    showResult('loading');
    try { cache = await get('/api/update/check'); showResult(cache); }
    catch (e) { cache = { error: e }; showResult(cache); }
    finally { checkBtn.disabled = false; checkBtn.classList.remove('busy'); }
  }

  // ---------- proses ----------
  async function begin(r) {
    const okay = await confirmBox(`Perbarui ke v${r.latest}?`, 'NeVa akan mengunduh installer, memeriksa checksum-nya, lalu menutup dan terbuka lagi sendiri. Percakapan dan pengaturanmu tidak dihapus. Hentikan dulu tugas agen yang sedang berjalan.', 'Perbarui', false);
    if (!okay) return;
    dismissed = false; logN = 0; instN = 0; lastStart = '';
    term.replaceChildren(); instList.replaceChildren(); fileRows.clear(); filesBox.replaceChildren(); errHost.replaceChildren();
    try { await post('/api/update/apply'); }
    catch (e) {
      run.hidden = false; title.textContent = 'Tidak bisa memulai pembaruan'; sub.textContent = '';
      errHost.replaceChildren(errBox({ message: e.message, hint: e.data?.hint, detail: e.data?.detail, report: errReport(`Gagal memulai pembaruan (versi ${ver})`, e) }));
      return;
    }
    startPolling();
  }

  function startPolling() { stopPolling(); failCount = 0; tick(); timer = setInterval(tick, POLL_MS); }
  function stopPolling() { if (timer) { clearInterval(timer); timer = null; } }

  async function tick() {
    if (!box.isConnected) { stopPolling(); return; }
    let st;
    try { st = await get('/api/update/status'); failCount = 0; }
    catch (e) {
      failCount++;
      if (failCount >= 2 && lastPhase === 'installing') { waitBox.hidden = false; sub.textContent = 'Menunggu NeVa terbuka lagi…'; }
      else if (failCount >= 4 && lastPhase === 'running') {
        stopPolling();
        errHost.replaceChildren(errBox({ message: 'NeVa berhenti merespons di tengah pembaruan', detail: `Permintaan status gagal ${failCount} kali berturut-turut: ${e.message}`, hint: `Buka NeVa lagi lalu cek tab ini. Log tersimpan di ${workDir}\\update.log.` }));
      }
      return;
    }
    render(st);
    if (!['running', 'installing'].includes(st.phase)) stopPolling();
  }

  function progressOf(st) {
    let p = 0;
    for (const s of st.steps) {
      const w = WEIGHT[s.id] || 0;
      if (s.state === 'ok') p += w;
      else if (s.state === 'run') {
        if (s.id === 'unduh') { const f = st.files.find((x) => x.note === 'installer'); p += w * (f && f.size ? Math.min(1, f.done / f.size) : 0); }
        else p += w * 0.4;
      }
    }
    return Math.min(100, Math.round(p));
  }

  function fileRow(f) {
    let r = fileRows.get(f.name);
    if (!r) {
      const st = h('span', { class: 'upd-fs' }, h('i', { class: 'upd-spin' }), icon('check'), icon('x'), icon('file'));
      const nm = h('b', { class: 'mono' }, f.name), note = h('span', { class: 'muted small' }), sz = h('span', { class: 'mono small muted' });
      const bf = h('i'), bar = h('div', { class: 'upd-fbar' }, bf);
      const el = h('div', { class: 'upd-frow' }, st, h('div', { class: 'grow' }, nm, note), sz, bar);
      r = { el, note, sz, bf };
      fileRows.set(f.name, r); filesBox.append(el);
    }
    return r;
  }

  function render(st) {
    lastPhase = st.phase; workDir = st.workDir || workDir;
    if (st.phase === 'idle' || dismissed) { run.hidden = true; return; }
    run.hidden = false;
    if (st.startedAt !== lastStart) { lastStart = st.startedAt; logN = 0; instN = 0; term.replaceChildren(); instList.replaceChildren(); }
    const cur = st.steps.find((s) => s.state === 'run') || st.steps.filter((s) => s.state === 'ok').pop();
    const idx = Math.max(0, ORDER.indexOf(cur?.id)) + 1;
    title.textContent = `Memperbarui ${st.from} → ${st.to || '…'}`;
    sub.textContent = { running: `Tahap ${idx} dari ${ORDER.length} · ${cur?.label || ''}`, installing: 'Installer memasang berkas · NeVa akan menutup dan terbuka lagi sendiri', error: `Gagal pada tahap: ${st.error?.step || '-'}`, cancelled: 'Dibatalkan' }[st.phase] || '';
    run.dataset.phase = st.phase;
    cancelBtn.hidden = !(st.phase === 'running' && !['jalan', 'pasang'].includes(cur?.id)); cancelBtn.disabled = false;
    waitBox.hidden = st.phase !== 'installing' || failCount < 2;

    const p = st.phase === 'installing' ? Math.max(progressOf(st), 88) : progressOf(st);
    fill.style.width = `${p}%`; pct.textContent = `${p}%`;
    meter.classList.toggle('run', st.phase === 'running' || st.phase === 'installing');
    meter.classList.toggle('err', st.phase === 'error' || st.phase === 'cancelled');

    for (const el of stepEls) {
      const s = st.steps.find((x) => x.id === el.id); if (!s) continue;
      el.li.className = `s-${s.state}`;
      el.label.textContent = s.label; el.detail.textContent = s.detail || '';
      el.time.textContent = s.state === 'ok' || s.state === 'err' ? secs(s.ms) : '';
    }

    for (const f of st.files) {
      const r = fileRow(f);
      r.el.className = `upd-frow f-${f.state}`;
      r.bf.style.width = f.size ? `${Math.min(100, (f.done / f.size) * 100)}%` : (f.state === 'ok' ? '100%' : '0%');
      const speed = f.state === 'run' && st.bps ? ` · ${bytes(st.bps)}/dtk · sisa ${eta((f.size - f.done) / st.bps)}` : '';
      r.sz.textContent = f.size ? `${bytes(f.done)} / ${bytes(f.size)}` : bytes(f.done);
      r.note.textContent = `${f.note || ''}${f.state === 'ok' ? ' · selesai' : ''}${speed}`.replace(/^ · /, '');
    }

    if (st.installed.length > instN) {
      instHead.hidden = instList.hidden = false;
      for (const f of st.installed.slice(instN)) instList.append(h('div', { class: 'upd-inst-i mono' }, icon('check'), h('span', {}, f)));
      instN = st.installed.length; instList.scrollTop = instList.scrollHeight;
    }
    instHead.textContent = `Dipasang installer (${st.installed.length})`;

    const stick = term.scrollTop + term.clientHeight >= term.scrollHeight - 24;
    for (const l of st.log.filter((x) => x.n > logN)) { term.append(h('div', { class: `ln ${l.level}` }, h('time', {}, l.t), h('span', {}, l.msg))); logN = l.n; }
    if (stick) term.scrollTop = term.scrollHeight;

    errHost.replaceChildren();
    if (st.error) {
      errHost.append(errBox({
        message: st.error.message, hint: st.error.hint, detail: st.error.detail, report: st.report,
        actions: [h('button', { class: 'btn sm pri', onclick: () => cache?.available && begin(cache) }, 'Coba lagi'), h('button', { class: 'btn sm', onclick: () => { dismissed = true; run.hidden = true; } }, 'Tutup')],
      }));
    }
    if (st.phase === 'running' || st.phase === 'installing') term.classList.add('live'); else term.classList.remove('live');
  }

  // ---------- hasil pembaruan terakhir (dibaca versi baru setelah restart) ----------
  async function showLast() {
    let l = null;
    try { l = await get('/api/update/last'); } catch { /* tidak ada */ }
    if (!l) { lastBox.hidden = true; return; }
    lastBox.hidden = false;
    const dismiss = h('button', { class: 'btn sm', onclick: async () => { await post('/api/update/last/dismiss').catch(() => {}); lastBox.hidden = true; } }, 'Tutup');
    if (l.success) {
      lastBox.replaceChildren(
        h('div', { class: 'upd-avail' }, h('span', { class: 'upd-ico ok' }, icon('check')), h('div', {}, h('b', {}, `Berhasil diperbarui: ${l.from} → ${l.current}`), h('div', { class: 'muted small' }, `Installer ${l.asset} · SHA256 ${String(l.sha256 || '').slice(0, 12)}… · ${l.fileCount} berkas tercatat di log installer${l.installerSucceeded ? ' · installer melapor sukses' : ''}`))),
        l.files.length ? h('details', { class: 'upd-det' }, h('summary', {}, `Berkas yang dipasang (${l.fileCount})`), h('div', { class: 'upd-inst tall' }, l.files.map((f) => h('div', { class: 'upd-inst-i mono' }, icon('check'), h('span', {}, f))))) : null,
        h('div', { class: 'upd-actions' }, dismiss));
    } else {
      lastBox.replaceChildren(
        h('div', { class: 'upd-avail' }, h('span', { class: 'upd-ico warn' }, icon('warn')), h('div', {}, h('b', {}, `Pembaruan ke ${l.to} tidak selesai`), h('div', { class: 'muted small' }, `Versi yang berjalan masih ${l.current}.`))),
        errBox({ message: l.note, detail: l.logTail ? `Log installer (${l.logPath}):\n${l.logTail}` : `Log installer: ${l.logPath} (kosong atau tidak ada)`, report: `Pembaruan ${l.from} → ${l.to} tidak selesai\n${l.note}\nLog: ${l.logPath}\n${l.logTail || ''}`, actions: [dismiss] }));
    }
  }

  // ---------- awal ----------
  showResult(cache);
  if (cache && !cache.error) { metaRepo.textContent = cache.repo ? `Sumber: github.com/${cache.repo}` : ''; metaChecked.textContent = cache.checkedAt ? `Terakhir diperiksa: ${clock(cache.checkedAt)}` : ''; }
  await showLast();
  try {
    const st = await get('/api/update/status');
    if (st.phase !== 'idle') { render(st); if (['running', 'installing'].includes(st.phase)) startPolling(); }
  } catch { /* server belum siap */ }
}
