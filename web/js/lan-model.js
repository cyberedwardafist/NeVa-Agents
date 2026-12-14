// Kartu "Model suara" di halaman laptop utama (Pengaturan → Perangkat): kirim model F5-TTS / pendengaran dari
// laptop ini ke laptop 2 lewat LAN, supaya laptop 2 tidak mengunduh ulang dari internet. Hasilnya menetap di cache laptop 2.
import { h, toast, bytes, eta } from './util.js';
import { get, post } from './api.js';

const rate = (r) => (r > 0 ? `${bytes(r)}/dtk` : '—');

// Halaman LAN digambar ulang tiap status berubah; kartu ini dibuat sekali lalu dipakai ulang supaya centangan dan progres tidak hilang.
let inst = null;
export function modelCard() {
  if (inst) { inst.refresh(); return inst.el; }
  const root = h('div', { class: 'lan-model' }, h('p', { class: 'lan-lead' }, 'Memuat…'));
  let data = null, timer = null, busy = false, loadedAt = 0;
  const picked = new Set();      // repo yang dicentang
  let seeded = false;

  const stop = () => { clearInterval(timer); timer = null; };
  const poll = () => {
    stop();
    timer = setInterval(async () => {
      if (!root.isConnected) { stop(); return; }
      try { data = await get('/api/lan/helper/model'); } catch { return; }
      draw();
      if (!data.job.running) { stop(); load(); }
    }, 1000);
  };

  async function load() {
    loadedAt = Date.now();
    try { data = await get('/api/lan/helper/model'); } catch (e) { root.replaceChildren(h('div', { class: 'callout err' }, e.message)); return; }
    if (!seeded) { seeded = true; data.repos.filter((r) => r.complete && r.onHelper !== true).forEach((r) => picked.add(r.repo)); }
    draw();
    if (data.job.running) poll();
  }

  const act = async (fn) => {
    if (busy) return;
    busy = true;
    try { await fn(); } catch (e) { toast(e.message, 'err'); } finally { busy = false; }
  };

  const start = () => act(async () => {
    const repos = [...picked];
    if (!repos.length) { toast('Pilih minimal satu model.', 'err'); return; }
    await post('/api/lan/helper/model', { repos });
    data = await get('/api/lan/helper/model');
    draw(); poll();
  });
  const cancel = () => act(async () => { await post('/api/lan/helper/model/cancel'); toast('Membatalkan setelah potongan ini selesai…', 'ok'); });

  function status(r) {
    if (!r.complete) return ['', 'Belum utuh di laptop ini'];
    if (r.onHelper === true) return ['ok', 'Sudah ada di laptop 2'];
    if (r.partial > 0) return ['warn', `Separuh di laptop 2 (${bytes(r.partial)})`];
    return ['', 'Belum ada di laptop 2'];
  }

  function draw() {
    if (!data) return;
    const j = data.job || {};
    const running = !!j.running;
    const list = data.repos || [];
    const can = data.connected && data.supported && !running;

    const rows = list.map((r) => {
      const [cls, txt] = status(r);
      const cb = h('input', { type: 'checkbox', checked: picked.has(r.repo), disabled: !r.complete || running,
        onchange: (e) => { if (e.target.checked) picked.add(r.repo); else picked.delete(r.repo); draw(); } });
      return h('li', { class: 'lan-model-row' }, cb,
        h('span', { class: 'lan-mr-t' }, h('b', {}, r.repo), h('small', {}, `${bytes(r.size)} · ${r.files} berkas`)),
        h('em', { class: `lan-chip ${cls}` }, txt));
    });

    const prog = (running || j.finished) ? h('div', { class: 'lan-model-prog' },
      running ? h('div', { class: 'bar' }, h('i', { style: { width: `${j.pct || 0}%` } })) : null,
      h('small', { class: 'lan-lead' },
        running ? `${j.note || 'Mengirim…'} ${j.file ? `· ${j.file}` : ''}` : '',
        running && j.total ? ` · ${bytes(j.sent)} / ${bytes(j.total)} (${j.pct}%) · ${rate(j.rate)} · sisa ${eta(j.eta)}` : '')) : null;

    const result = !running && j.finished
      ? (j.error ? h('div', { class: 'callout err' }, j.error)
        : j.cancelled ? h('div', { class: 'callout warn' }, j.note)
        : h('div', { class: 'callout ok' }, h('b', {}, 'Selesai. '), `Model sudah ada di laptop 2 (${bytes(j.total)} dalam ${j.elapsed} dtk).`))
      : null;

    const total = list.filter((r) => picked.has(r.repo) && r.complete).reduce((a, r) => a + r.size, 0);
    root.replaceChildren(
      h('p', { class: 'lan-lead' }, 'Kirim model suara dari laptop ini ke laptop 2 lewat LAN, tanpa mengunduh ulang dari internet. Sekali kirim, modelnya menetap di laptop 2. Kalau terputus, tekan Kirim lagi: dilanjutkan dari bagian yang sudah masuk.'),
      data.note && !running ? h('div', { class: `callout ${data.connected ? 'warn' : 'err'}` }, data.note) : null,
      list.length
        ? h('ul', { class: 'lan-model-list' }, rows)
        : h('p', { class: 'lan-lead' }, 'Belum ada model suara di laptop ini. Pasang suara dulu di Pengaturan → Suara (unduhan pertama ada di sini), lalu kirim ke laptop 2.'),
      prog, result,
      h('div', { class: 'row lan-actions' },
        running
          ? h('button', { class: 'btn danger', onclick: cancel }, 'Batalkan')
          : h('button', { class: 'btn pri', disabled: !can || !picked.size, onclick: start }, picked.size ? `Kirim ke laptop 2 (${bytes(total)})` : 'Kirim ke laptop 2'),
        h('button', { class: 'btn', disabled: running, onclick: () => act(load) }, 'Periksa ulang')));
  }

  // Dipanggil saat halaman digambar ulang: muat ulang hanya bila datanya sudah lama dan tidak ada pengiriman berjalan.
  const refresh = () => { if (!timer && Date.now() - loadedAt > 15000) load(); };
  inst = { el: root, refresh };
  load();
  return root;
}
