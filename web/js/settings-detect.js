// Pengaturan → Deteksi: nyala/mati bawaan dan mesin pendeteksi benda untuk mode Live.
// Kunci localStorage sama dengan yang dipakai modes.js dan detect.js.
import { h, toast } from './util.js';
import { get, post } from './api.js';
import { ENGINES } from './detect-engines.js';

const read = (k, d) => { try { return localStorage.getItem(k) || d; } catch { return d; } };
const write = (k, v) => { try { localStorage.setItem(k, v); } catch { toast('Pilihan tidak bisa disimpan.', 'err'); } };

export async function mountDeteksi(box) {
  const st = await get('/api/detect/status').catch(() => null);
  const installed = (repo) => st?.models?.find((m) => m.repo === repo)?.installed;
  const cur = read('neva.det.engine', 'human');
  const on = h('input', { type: 'checkbox', checked: read('neva.live.det', '1') !== '0', onchange: (e) => write('neva.live.det', e.target.checked ? '1' : '0') });

  const row = (e) => {
    const ready = !e.repo || installed(e.repo), sel = e.id === cur;
    const note = h('span', {}, `${e.desc}. ${!e.repo ? 'Bawaan aplikasi' : ready ? 'Terpasang' : st ? 'Belum diunduh' : 'Status tidak diketahui'}.`);
    const get_ = ready ? null : h('button', { class: 'btn sm', onclick: async (ev) => {
      const b = ev.currentTarget; b.disabled = true; b.textContent = 'Mengunduh…';
      try { await post('/api/detect/install', { repo: e.repo }); toast(`${e.name} terpasang`, 'ok'); mountDeteksi(box); }
      catch (err) { toast(`Gagal mengunduh ${e.name}: ${err.message}`, 'err'); b.disabled = false; b.textContent = 'Unduh'; }
    } }, 'Unduh');
    const use = sel ? h('span', { class: 'tag ok' }, 'Dipakai')
      : h('button', { class: 'btn sm', onclick: () => { write('neva.det.engine', e.id); mountDeteksi(box); } }, 'Pakai');
    return h('div', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, e.name), note), get_, use);
  };

  box.replaceChildren(h('div', { class: 'bento' },
    h('section', { class: 'tile w12' }, h('h3', {}, 'Deteksi di mode Live'),
      h('label', { class: 'inline' }, on, h('span', {}, 'Nyalakan kotak deteksi saat masuk mode Live'))),
    h('section', { class: 'tile w12' }, h('h3', {}, 'Mesin pendeteksi benda'),
      h('p', { class: 'muted small tile-lead' }, 'Mesin ini mengenali benda. Kepala, tangan, dan tubuh selalu ditangani mesin bawaan.'),
      h('div', { class: 'list' }, ENGINES.map(row)))));
}
