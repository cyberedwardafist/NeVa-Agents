// Layar instalasi mesin pendeteksi: muncul saat pemasangan awal atau setelah pembaruan yang membawa mesin baru.
import { h, brandLockup } from './util.js';
import { get, post } from './api.js';
import { ENGINES } from './detect-engines.js';

export async function runEngineSetup() {
  const st = await get('/api/detect/status').catch(() => null);
  const missing = (st?.models || []).filter((m) => !m.installed).map((m) => ENGINES.find((e) => e.repo === m.repo)).filter(Boolean);
  const key = missing.map((e) => e.id).join();
  let skipped = ''; try { skipped = localStorage.getItem('neva.det.skip') || ''; } catch {}
  if (!missing.length || key === skipped) return;
  await new Promise((resolve) => {
    const rows = missing.map((e) => { const s = h('span', { class: 'small muted' }, 'Belum terpasang'); return { e, s, el: h('div', { class: 'li' }, h('b', { class: 'grow' }, e.name), s) }; });
    const close = () => { card.remove(); resolve(); };
    const go = h('button', { class: 'btn pri', onclick: async () => {
      go.disabled = true; let failed = 0;
      for (const r of rows) {
        r.s.textContent = 'Mengunduh…';
        try { await post('/api/detect/install', { repo: r.e.repo }); r.s.textContent = 'Terpasang'; }
        catch (err) { failed++; r.s.textContent = `Gagal: ${err.message}`; }
      }
      if (!failed) close(); else { go.disabled = false; go.textContent = 'Coba lagi'; }
    } }, 'Unduh semua');
    const skip = h('button', { class: 'btn', onclick: () => { try { localStorage.setItem('neva.det.skip', key); } catch {} close(); } }, 'Lewati');
    const card = h('div', { class: 'setup-scrim' }, h('div', { class: 'setup-card' }, h('div', { class: 'setup-brand' }, brandLockup('lg')),
      h('h2', {}, 'Mesin pendeteksi baru'), h('p', { class: 'lead' }, 'Unduh sekarang agar mode Live langsung siap. Perlu internet.'),
      h('div', { class: 'list' }, rows.map((r) => r.el)), h('div', { class: 'foot' }, skip, go)));
    document.body.append(card);
  });
}
