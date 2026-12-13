// Pengaturan → Perangkat: mode dua laptop lewat LAN.
// Tiga tampilan: laptop utama belum tersambung, laptop utama Mode 2 (tersambung), dan laptop 2 yang sedang jadi pembantu.
import { h, toast, confirmBox } from './util.js';
import { get, post, put, del } from './api.js';
import { toggle } from './ext.js';

const tile = (title, sub, ...kids) => h('section', { class: 'tile w6 lan-tile', style: { display: 'block' } },
  title ? h('h3', {}, title) : null, sub ? h('p', { class: 'tile-lead' }, sub) : null, ...kids);

// Satu baris pilihan: sakelar + judul + keterangan. div (bukan label) supaya tidak ada label di dalam label.
const opt = (on, label, hint, fn) => {
  const sw = toggle(on, fn);
  return h('div', { class: 'lan-opt', onclick: (e) => { if (!sw.contains(e.target)) sw.querySelector('input').click(); } },
    h('span', { class: 'lan-opt-txt' }, h('b', {}, label), h('small', {}, hint)), sw);
};
const steps = (...items) => h('ol', { class: 'lan-steps' }, items.map((t) => h('li', {}, t)));

const dur = (s) => {
  s = Math.max(0, Math.round(s || 0));
  if (s < 60) return `${s} dtk`;
  if (s < 3600) return `${Math.floor(s / 60)} mnt`;
  const hr = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return hr >= 48 ? `${Math.floor(hr / 24)} hari` : `${hr} jam${m ? ` ${m} mnt` : ''}`;
};

// Lingkaran status besar: warna dan gerak menunjukkan keadaan sekilas pandang.
const orb = (state, glyph) => h('div', { class: `lan-orb ${state}`, 'aria-hidden': 'true' }, h('i'), h('i'), h('span', {}, glyph));
const hero = (state, glyph, title, sub, ...extra) => h('div', { class: `lan-hero ${state}` }, orb(state, glyph),
  h('div', { class: 'lan-hero-txt' }, h('b', {}, title), sub ? h('small', {}, sub) : null), ...extra);

const check = (state, name, note) => h('li', { class: `lan-ck ${state}` },
  h('i', { class: 'lan-ck-ic' }, state === 'ok' ? '✓' : state === 'off' ? '–' : '!'), h('div', {}, h('b', {}, name), h('small', {}, note)));

export async function mountLan(box) {
  // Isi kotak kode disimpan di sini, jadi tidak hilang saat tampilan digambar ulang.
  let draft = '';
  let busy = false;
  let last = null;
  let codeOpen = false;

  const run = async (fn) => {
    if (busy) return;
    busy = true; box.classList.add('lan-busy');
    try { await fn(); } catch (e) { toast(e.message, 'err'); } finally { busy = false; box.classList.remove('lan-busy'); }
  };
  const reload = async () => draw(await get('/api/lan'));
  const copy = (text) => run(async () => { await navigator.clipboard.writeText(text); toast('Kode disalin', 'ok'); });

  // ================================================================ LAPTOP 2 (pembantu)
  const drawHost = (v) => {
    const o = v.host || {};
    const working = (o.busy || []).length > 0;
    const state = !v.running ? 'err' : working ? 'busy' : o.connected ? 'ok' : 'wait';
    const title = !v.running ? 'Mode pembantu gagal menyala'
      : working ? 'Sedang mengerjakan tugas'
      : o.connected ? 'Terhubung & siap dipakai'
      : 'Menunggu laptop utama';
    const sub = !v.running ? 'Matikan lalu nyalakan lagi. Bila tetap gagal, port mungkin dipakai program lain.'
      : working ? o.busy.map((b) => `${b.kind} (${dur(b.secs)})`).join(' · ')
      : o.connected ? `Laptop utama ${o.from} · terakhir terdengar ${dur(o.seenAgo)} lalu`
      : o.seenAgo != null ? `Laptop utama terakhir terlihat ${dur(o.seenAgo)} lalu. Pastikan NeVa terbuka di sana.`
      : 'Di laptop utama: tempel kode di bawah lalu tekan Sambungkan.';
    const glyph = { err: '!', busy: '⚙', ok: '✓', wait: '…' }[state];

    const stat = (k, val) => h('div', { class: 'lan-stat' }, h('b', {}, val), h('small', {}, k));
    const r = o.ready || {};
    const ready = h('ul', { class: 'lan-checks' },
      check('ok', 'Perintah, build, skrip', 'Siap. Alatnya (Node, Python, dll.) harus ada di laptop ini.'),
      check(r.comfy ? 'ok' : 'warn', 'Gambar & video (ComfyUI)', r.comfy ? 'Siap. ComfyUI menyala sendiri saat diminta.' : 'Belum siap. Pasang ComfyUI di Model → Gambar & video, lalu nyalakan konektornya di sini.'),
      check(r.stt && r.tts ? 'ok' : 'warn', 'Suara (STT & TTS)', r.stt && r.tts ? 'Siap.' : `Belum lengkap${r.stt ? '' : ': mendengar (STT)'}${!r.stt && !r.tts ? ' dan' : ''}${r.tts ? '' : ' berbicara (TTS)'} masih memakai suara browser. Pilih mesin suara di Pengaturan → Suara.`));

    const lid = h('div', { class: 'lan-lid' },
      h('b', {}, o.awake ? 'Layar boleh dimatikan, laptop tidak akan tidur sendiri' : 'Atur agar laptop ini tidak tidur'),
      h('small', {}, 'NeVa mencegah Windows masuk mode tidur selama mode pembantu menyala. Untuk menutup penutup (lid) laptop, ubah dulu: Windows → Pengaturan → Sistem → Daya → “Saat saya menutup penutup” → Tidak melakukan apa-apa. Biarkan charger tersambung.'));

    const codes = h('details', { class: 'lan-more', open: codeOpen, ontoggle: (e) => { codeOpen = e.target.open; } },
      h('summary', {}, 'Kode sambungan untuk laptop utama'),
      !v.codes.length ? h('div', { class: 'callout err' }, 'Alamat LAN tidak ditemukan. Sambungkan laptop ini ke router (Wi-Fi atau kabel LAN).') : null,
      ...v.codes.map((c) => h('div', { class: 'lan-code' },
        h('div', {}, h('small', {}, 'Kode sambungan'), h('span', { class: 'mono' }, `${c.ip}:${v.port}#••••••`)),
        h('button', { class: 'btn pri', onclick: () => copy(c.code) }, 'Salin kode'))),
      h('div', { class: 'row lan-actions' },
        h('button', { class: 'btn', onclick: async () => { if (await confirmBox('Ganti kunci?', 'Laptop utama harus menempel kode baru.', 'Ganti')) run(async () => draw(await post('/api/lan/reset-key'))); } }, 'Ganti kunci')),
      steps('Salin kode, lalu tempel di laptop utama.', 'Bila Windows Firewall bertanya, izinkan untuk jaringan Private.', 'Kedua laptop harus ada di jaringan lokal (router) yang sama, lewat kabel LAN atau Wi-Fi.'));

    return [h('div', { class: 'lan-wide' },
      h('section', { class: 'tile lan-tile lan-host' },
        h('span', { class: 'lan-tag' }, 'MODE PEMBANTU'),
        hero(state, glyph, title, sub),
        h('div', { class: 'lan-stats' },
          stat('Tugas selesai', o.done ?? 0), stat('Gagal', o.failed ?? 0), stat('Menyala sejak', dur(o.uptime)),
          stat('Tugas terakhir', o.last ? `${o.last.kind} ${o.last.ok ? '✓' : '✗'} · ${dur(o.last.ago)} lalu` : 'belum ada')),
        h('h4', { class: 'lan-sub' }, 'Kesiapan laptop ini'), ready, lid, codes,
        h('div', { class: 'row lan-actions' },
          h('button', { class: 'btn', onclick: () => run(async () => draw(await post('/api/lan', { share: false }))) }, 'Matikan mode pembantu'))))];
  };

  // ================================================================ LAPTOP UTAMA
  const drawMain = (v) => {
    const part = (key, label, hint) => opt(v[key], label, hint, (on) => run(async () => { await put('/api/settings', { lan: { [key]: on } }); await reload(); }));
    const m2 = v.mode === 2;
    const warn = v.paired && !m2;

    const input = h('input', {
      class: 'inp mono', type: 'password', value: draft, spellcheck: false, autocomplete: 'off', placeholder: '192.168.x.x:8899#kunci…',
      oninput: (e) => { draft = e.target.value; }, onkeydown: (e) => { if (e.key === 'Enter') connect(); },
    });
    const eye = h('button', { class: 'btn lan-eye', type: 'button', onclick: () => {
      input.type = input.type === 'password' ? 'text' : 'password'; eye.textContent = input.type === 'password' ? 'Lihat' : 'Sembunyi';
    } }, 'Lihat');
    const paste = h('button', { class: 'btn', type: 'button', onclick: () => run(async () => { draft = (await navigator.clipboard.readText()).trim(); input.value = draft; }) }, 'Tempel');
    const connect = () => run(async () => {
      if (!draft.trim()) throw new Error('Tempel kode dari laptop 2 dulu.');
      const r = await post('/api/lan/helper', { code: draft.trim() });
      draft = ''; draw(r);
    });
    const form = [
      h('div', { class: 'field' }, h('label', {}, v.paired ? 'Ganti kode sambungan' : 'Kode sambungan dari laptop 2'), h('div', { class: 'lan-inrow' }, input, eye, paste)),
      h('div', { class: 'row lan-actions' },
        h('button', { class: 'btn pri', onclick: connect }, 'Sambungkan'),
        h('button', { class: 'btn', onclick: () => run(reload) }, 'Cek lagi'),
        v.paired ? h('button', { class: 'btn', onclick: () => run(async () => draw(await del('/api/lan/helper'))) }, 'Lepas') : null)];

    if (!m2) {
      return [tile('Ini laptop utama', null,
        hero(warn ? 'warn' : 'idle', warn ? '!' : '•', warn ? 'Laptop 2 tidak terdeteksi' : 'Mode 1: semua di laptop ini',
          warn ? 'Tugas tetap dikerjakan di sini. Pastikan laptop 2 menyala dan mode pembantunya aktif, lalu tekan Cek lagi.' : 'Belum tersambung ke laptop pembantu.'),
        v.paired ? null : steps('Di laptop 2, nyalakan “Jadikan laptop ini pembantu” lalu salin kodenya.', 'Tempel kodenya di bawah, lalu tekan Sambungkan.'),
        ...form),
      tile('Dikirim ke laptop 2 saat Mode 2', null,
        part('exec', 'Perintah, build, skrip agen', 'Dijalankan di laptop 2 pada salinan folder kerja.'),
        part('media', 'Gambar & video (ComfyUI)', 'Dibuat oleh ComfyUI di laptop 2.'),
        part('voice', 'Suara (STT & TTS)', 'Mendengar dan berbicara lewat mesin suara laptop 2.'))];
    }

    const hp = v.helper;
    const item = (key, label, ok, okNote, noNote) => !v[key] ? check('off', label, 'Dimatikan: dikerjakan di laptop ini.') : ok ? check('ok', label, okNote) : check('warn', label, noNote);
    const ready = h('ul', { class: 'lan-checks' },
      item('exec', 'Perintah, build, skrip agen', true, 'Dikerjakan laptop 2.', ''),
      item('media', 'Gambar & video (ComfyUI)', hp.comfy, 'Dikerjakan laptop 2.', 'ComfyUI belum siap di laptop 2, jadi dikerjakan di laptop ini.'),
      item('voice', 'Suara (STT & TTS)', hp.stt && hp.tts, 'Dikerjakan laptop 2.', 'Mesin suara belum lengkap di laptop 2, jadi sebagian dikerjakan di laptop ini.'));
    return [h('div', { class: 'lan-wide' },
      h('section', { class: 'tile lan-tile lan-host' },
        h('span', { class: 'lan-tag ok' }, 'MODE 2 AKTIF'),
        hero('ok', '✓', 'Laptop 2 tersambung & siap bekerja', `${hp.address} · respons ${hp.ms} ms`),
        h('h4', { class: 'lan-sub' }, 'Yang dikirim ke laptop 2'),
        ready,
        h('div', { class: 'lan-toggles' },
          part('exec', 'Kirim perintah, build, skrip agen', 'Dijalankan di laptop 2 pada salinan folder kerja.'),
          part('media', 'Kirim gambar & video (ComfyUI)', 'Dibuat oleh ComfyUI di laptop 2.'),
          part('voice', 'Kirim suara (STT & TTS)', 'Mendengar dan berbicara lewat mesin suara laptop 2.')),
        h('details', { class: 'lan-more', open: codeOpen, ontoggle: (e) => { codeOpen = e.target.open; } }, h('summary', {}, 'Ganti atau lepas sambungan'), ...form)))];
  };

  const draw = (v) => { last = v; box.replaceChildren(h('div', { class: v.share ? 'lan-host-page' : 'bento' }, ...(v.share ? drawHost(v) : drawMain(v)))); };

  await reload();

  // Perbarui status otomatis, kecuali sedang mengetik atau ada proses berjalan.
  const timer = setInterval(async () => {
    if (!box.isConnected) { clearInterval(timer); return; }
    const a = document.activeElement, typing = box.contains(a) && a.tagName === 'INPUT' && ['text', 'password'].includes(a.type);
    if (busy || document.hidden || typing) return;
    try { const v = await get('/api/lan'); if (JSON.stringify(v) !== JSON.stringify(last)) draw(v); } catch { /* biarkan tampilan terakhir */ }
  }, 3000);
}
