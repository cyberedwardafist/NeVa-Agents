// Halaman "Kelola pet" (dibuka dari tombol di bawah tab Pet). Dua tab:
//   Tambah — pasang pet dari berkas zip atau `npx petdex@latest install <nama>`; ada pratinjau dan log pemasangan,
//            lalu tombol "Tambahkan" mendaftarkannya sebagai pet yang siap dipakai.
//   Kelola — daftar semua pet: nonaktifkan (tidak muncul di layar maupun di pilihan) atau hapus (pet buatan pengguna).
// Seluruh logika daftar pet ada di pets.js; halaman ini hanya menerima ctx dari sana.
import { h, icon, toast } from './util.js';
import { api } from './api.js';

const FW = 192, FH = 208, COLS = 8, ROWS = 9;

/** Potongan animasi diam (baris 0) sebuah atlas pet. k = skala terhadap bingkai 192x208. */
function thumb(url, k = 0.5, cls = '') {
  const w = FW * k, hh = FH * k;
  return h('div', { class: `pm-thumb ${cls}`.trim() },
    h('i', { style: `width:${w}px;height:${hh}px;background-image:url("${url}");background-size:${COLS * w}px ${ROWS * hh}px;--end:${-6 * w}px` }));
}

export function buildManager(ctx) {
  let tab = 'add', mode = 'zip', cur = null, pollT = 0, committing = false;

  // ------------------------------------------------------------ tab Tambah
  const res = h('div', { class: 'pm-res', 'aria-live': 'polite' });

  const stopPoll = () => { clearTimeout(pollT); pollT = 0; };
  async function cancel() {
    stopPoll();
    const t = cur?.token; cur = null; committing = false;
    res.replaceChildren();
    if (t) { try { await api('POST', '/api/pets/discard', { token: t }); } catch { /* abaikan */ } }
  }

  const logBox = () => h('pre', { class: 'pm-log', tabindex: '0', 'aria-label': 'Log pemasangan' });

  /** Mulai satu pekerjaan stage; `begin()` mengembalikan { token }. */
  async function start(begin) {
    await cancel();
    const log = logBox(); log.textContent = 'Menyiapkan…';
    const state = h('div', { class: 'pm-state' }, h('span', { class: 'pm-spin' }), 'Memeriksa…');
    res.append(h('div', { class: 'pm-card' }, state, log));
    let token;
    try { ({ token } = await begin()); } catch (e) { return showError(log, state, e.message); }
    cur = { token };
    const tick = async () => {
      if (!cur || cur.token !== token) return;
      let s;
      try { s = await api('GET', `/api/pets/stage/${token}`); } catch (e) { return showError(log, state, e.message); }
      if (!cur || cur.token !== token) return;
      log.textContent = s.log.join('\n') || 'Menyiapkan…';
      log.scrollTop = log.scrollHeight;
      if (s.state === 'running') { pollT = setTimeout(tick, 600); return; }
      if (s.state === 'error') return showError(log, state, null);
      showReady(s.pet, log);
    };
    tick();
  }

  function showError(log, state, msg) {
    if (msg) log.textContent = msg;
    state.className = 'pm-state err';
    state.replaceChildren(icon('warn'), 'Gagal. Periksa log di bawah.');
    const card = state.parentElement;
    card.append(h('div', { class: 'pm-actions' }, h('button', { class: 'pm-btn', type: 'button', onclick: cancel }, 'Tutup')));
  }

  function showReady(pet, log) {
    const name = h('input', { class: 'pm-input', type: 'text', value: pet.name, maxlength: '60', 'aria-label': 'Nama pet' });
    const msg = h('div', { class: 'pm-note', hidden: true });
    const add = h('button', { class: 'pm-btn primary', type: 'button' }, icon('check'), 'Tambahkan');
    const go = async (replace) => {
      if (committing) return; committing = true; add.disabled = true;
      try {
        const r = await api('POST', '/api/pets/commit', { token: cur.token, name: name.value.trim() || pet.name, replace });
        stopPoll(); cur = null;
        await ctx.reload();
        res.replaceChildren(h('div', { class: 'pm-card ok' },
          h('div', { class: 'pm-state ok' }, icon('check'), `${r.pet?.name || pet.name} ${r.replaced ? 'diperbarui' : 'ditambahkan'}. Siap dipakai.`),
          h('div', { class: 'pm-actions' },
            h('button', { class: 'pm-btn primary', type: 'button', onclick: () => { ctx.activate(r.pet?.id || pet.id); toast(`${pet.name} dikeluarkan`); } }, 'Keluarkan sekarang'),
            h('button', { class: 'pm-btn', type: 'button', onclick: () => res.replaceChildren() }, 'Tambah lagi'))));
      } catch (e) {
        committing = false; add.disabled = false;
        if (e.code === 'PET_EXISTS') {
          msg.hidden = false; msg.className = 'pm-note warn';
          msg.replaceChildren(`Pet dengan id "${pet.id}" sudah ada. `, h('button', { class: 'pm-link', type: 'button', onclick: () => go(true) }, 'Timpa pet lama'));
        } else { msg.hidden = false; msg.className = 'pm-note err'; msg.textContent = e.message; }
      }
    };
    add.onclick = () => go(false);
    res.replaceChildren(h('div', { class: 'pm-card' },
      h('div', { class: 'pm-prev' },
        h('div', { class: 'pm-prev-art' }, thumb(pet.preview, 0.62)),
        h('div', { class: 'pm-prev-meta' }, name, h('p', { class: 'pm-desc' }, pet.description || 'Tanpa deskripsi.'), h('small', {}, `id: ${pet.id}`))),
      msg,
      h('div', { class: 'pm-actions' }, add, h('button', { class: 'pm-btn', type: 'button', onclick: cancel }, 'Batal')),
      h('details', { class: 'pm-logwrap' }, h('summary', {}, 'Log pemasangan'), log)));
  }

  // sumber: zip
  const fileIn = h('input', { type: 'file', accept: '.zip,application/zip', hidden: true });
  const takeFile = (f) => {
    if (!f) return;
    if (!/\.zip$/i.test(f.name)) { toast('Pilih berkas .zip', 'err'); return; }
    start(async () => {
      const r = await fetch(`/api/pets/stage?name=${encodeURIComponent(f.name)}`, { method: 'POST', body: f, credentials: 'same-origin', headers: { 'Content-Type': 'application/zip' } });
      const j = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(j.error || `Galat ${r.status}`);
      return j;
    });
  };
  fileIn.addEventListener('change', () => { takeFile(fileIn.files[0]); fileIn.value = ''; });
  const drop = h('button', { class: 'pm-drop', type: 'button', onclick: () => fileIn.click() },
    icon('upload'), h('b', {}, 'Pilih zip pet'), h('span', {}, 'atau seret berkasnya ke sini'), h('small', {}, 'Isi: pet.json + spritesheet.webp (1536×1872)'));
  ['dragenter', 'dragover'].forEach((ev) => drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.add('over'); }));
  ['dragleave', 'drop'].forEach((ev) => drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.remove('over'); }));
  drop.addEventListener('drop', (e) => takeFile(e.dataTransfer?.files?.[0]));
  const zipBox = h('div', { class: 'pm-src' }, drop, fileIn);

  // sumber: petdex
  const dexIn = h('input', { class: 'pm-input', type: 'text', placeholder: 'cubone-3d', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Nama pet atau perintah petdex' });
  const dexGo = () => { const v = dexIn.value.trim(); if (!v) { dexIn.focus(); return; } start(() => api('POST', '/api/pets/stage-petdex', { input: v })); };
  dexIn.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); dexGo(); } });
  const dexBox = h('div', { class: 'pm-src' },
    h('label', { class: 'pm-lbl' }, 'Nama pet atau perintah'),
    h('div', { class: 'pm-row' }, dexIn, h('button', { class: 'pm-btn primary', type: 'button', onclick: dexGo }, 'Pasang')),
    h('code', { class: 'pm-cmd' }, 'npx petdex@latest install cubone-3d'),
    h('small', { class: 'pm-hint' }, 'Butuh Node.js dan internet. Pet diunduh ke folder sementara, diperiksa dulu, dan baru masuk setelah kamu klik Tambahkan.'));

  const modes = [['zip', 'Berkas zip'], ['petdex', 'Petdex']];
  const modeBtns = modes.map(([id, label]) => h('button', { type: 'button', 'data-id': id, 'aria-pressed': 'false', onclick: () => setMode(id) }, label));
  const modeSeg = h('div', { class: 'pt-seg pm-seg', role: 'group', 'aria-label': 'Sumber pet' }, modeBtns);
  function setMode(m) {
    mode = m;
    modeBtns.forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === m)));
    zipBox.hidden = m !== 'zip'; dexBox.hidden = m !== 'petdex';
  }
  const addView = h('div', { class: 'pm-view', role: 'tabpanel' }, modeSeg, zipBox, dexBox, res);

  // ------------------------------------------------------------ tab Kelola
  const manageList = h('div', { class: 'pm-list' });
  const summary = h('p', { class: 'pm-sum' });
  const manageView = h('div', { class: 'pm-view', role: 'tabpanel' }, summary, manageList);
  function drawManage() {
    const all = ctx.all();
    const off = all.filter((p) => ctx.isDisabled(p.id)).length;
    summary.textContent = `${all.length} pet · ${all.length - off} aktif${off ? ` · ${off} nonaktif` : ''}. Pet nonaktif tidak muncul di layar maupun di pilihan.`;
    manageList.replaceChildren(...all.map((p) => {
      const on = !ctx.isDisabled(p.id);
      const sw = h('input', { type: 'checkbox', checked: on, role: 'switch', 'aria-label': `${on ? 'Nonaktifkan' : 'Aktifkan'} ${p.name}`, onchange: async (e) => {
        e.target.disabled = true;
        try { await ctx.setEnabled(p.id, e.target.checked); } catch (er) { toast(er.message, 'err'); e.target.checked = !e.target.checked; }
        e.target.disabled = false;
      } });
      let del = null;
      if (p.custom) {
        let armed = 0;
        del = h('button', { class: 'pm-del', type: 'button', title: `Hapus ${p.name}`, 'aria-label': `Hapus ${p.name}` }, icon('trash'));
        del.onclick = async () => {
          if (!armed) {
            armed = setTimeout(() => { armed = 0; del.classList.remove('arm'); del.replaceChildren(icon('trash')); }, 3000);
            del.classList.add('arm'); del.replaceChildren('Yakin?');
            return;
          }
          clearTimeout(armed); del.disabled = true;
          try { await api('POST', '/api/pets/remove', { id: p.id }); await ctx.reload(); toast(`${p.name} dihapus`); } catch (er) { toast(er.message, 'err'); del.disabled = false; }
        };
      }
      return h('div', { class: `pm-item${on ? '' : ' off'}` },
        thumb(p.sheet, 0.3), h('div', { class: 'pm-name' }, h('b', {}, p.name), h('small', {}, p.custom ? 'Kustom' : 'Bawaan')),
        del, h('label', { class: 'pm-sw', title: on ? 'Aktif' : 'Nonaktif' }, sw, h('span', {})));
    }));
  }
  ctx.onLib(drawManage);

  // ------------------------------------------------------------ rangka
  const tabDefs = [['add', 'Tambah'], ['manage', 'Kelola']];
  const tabBtns = tabDefs.map(([id, label]) => h('button', { class: 'sc-tab', type: 'button', role: 'tab', 'data-tab': id, 'aria-selected': 'false', onclick: () => setTab(id) }, label));
  function setTab(t) {
    tab = t;
    tabBtns.forEach((b) => { const on = b.dataset.tab === t; b.setAttribute('aria-selected', String(on)); b.tabIndex = on ? 0 : -1; });
    addView.hidden = t !== 'add'; manageView.hidden = t !== 'manage';
    if (t === 'manage') drawManage();
  }
  const back = h('button', { class: 'pm-back', type: 'button', onclick: () => { cancel(); ctx.back(); } }, icon('back'), 'Pet');
  const root = h('div', { class: 'pm' },
    h('div', { class: 'pm-head' }, back, h('b', {}, 'Kelola pet')),
    h('div', { class: 'sc-tabs pm-tabs', role: 'tablist', 'aria-label': 'Kelola pet' }, tabBtns),
    h('div', { class: 'pm-body' }, addView, manageView));
  setMode(mode); setTab(tab);
  root.open = (t = 'add') => { setTab(t); setTimeout(() => back.focus(), 30); };
  root.reset = cancel;
  return root;
}
