// Layar penuh mode pembantu: begitu laptop ini dijadikan pembantu, seluruh aplikasi (termasuk sidebar) tertutup
// halaman ini. Awalnya menampilkan data yang harus diisi di laptop utama; setelah tersambung berubah jadi layar proses/log
// (laptop ini hanya jadi mesin). Batalkan/Putuskan mematikan mode pembantu dan membuka kembali aplikasi.
import { h } from './util.js';
import { get } from './api.js';
import { helperPage, LAN_EVENT } from './settings-lan.js';

let ov = null;
let sig = '';
let started = false;

function apply(v, force = false) {
  if (!v || !v.share) {
    if (ov) { ov.remove(); ov = null; sig = ''; document.documentElement.classList.remove('lan-helper-on'); }
    return;
  }
  const s = JSON.stringify(v);
  if (!ov) { ov = h('div', { id: 'lan-overlay', class: 'lan-overlay', role: 'dialog', 'aria-label': 'Mode pembantu' }); document.body.append(ov); document.documentElement.classList.add('lan-helper-on'); }
  if (force || s !== sig) {
    sig = s;
    const keep = ov.scrollTop;
    ov.replaceChildren(h('div', { class: 'lan-overlay-in' }, helperPage(v, apply)));
    ov.scrollTop = keep;
  }
}

export function startLanGuard() {
  if (started) return;
  started = true;
  const tick = async () => { try { apply(await get('/api/lan')); } catch { /* server belum siap: coba lagi nanti */ } };
  window.addEventListener(LAN_EVENT, tick);
  tick();
  setInterval(() => { if (ov || !document.hidden) tick(); }, 3000);
}
