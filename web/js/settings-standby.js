import { h } from './util.js';
import { put } from './api.js';
import { S } from './store.js';
import { DEFAULTS, EXTRAS } from './standby.js';

export async function mountStandby(box) {
  const a = h('div'), b = h('div');
  box.replaceChildren(a, b);
  section(a, 'standbyShortcuts', DEFAULTS, 'Catatan Standby', 'Petunjuk kecil untuk model. Bila sebutannya muncul di ucapanmu, catatannya ikut dibaca; model tetap memahami dan mengerjakan sisanya.');
  section(b, 'standbyExtras', EXTRAS, 'Tambahan perintah', 'Bisa ditempel pada pintasan mana pun, mis. “telfon abc, loudspeaker”. Pisahkan beberapa sebutan dengan koma.');
}

function section(box, key_, defaults, title, sub) {
  const rows = (S.state.settings.voice?.[key_] || defaults).map((x) => ({ ...x }));
  const info = h('span', { class: 'sv-hint', role: 'status' });
  const save = async () => {
    const list = rows.filter((x) => x.say.trim() && x.guide.trim()).map((x) => ({ say: x.say.trim(), guide: x.guide.trim() }));
    try {
      await put('/api/settings', { voice: { [key_]: list } });
      S.state.settings.voice[key_] = list;
      info.textContent = 'Tersimpan.';
    } catch (e) { info.textContent = e.message; }
  };
  const field = (row, key, ph) => h('input', { class: 'inp', value: row[key], placeholder: ph, 'aria-label': ph, oninput: (e) => { row[key] = e.target.value; }, onchange: save });
  const draw = () => box.replaceChildren(h('section', { class: 'sv-card' },
    h('h3', {}, title),
    h('p', { class: 'sv-sub' }, sub),
    rows.map((row, i) => h('div', { class: 'sbs-row' }, field(row, 'say', 'Kata, mis. telfon'), field(row, 'guide', 'Petunjuk arah'),
      h('button', { class: 'btn', onclick: () => { rows.splice(i, 1); draw(); save(); } }, 'Hapus'))),
    h('button', { class: 'btn', onclick: () => { rows.push({ say: '', guide: '' }); draw(); } }, 'Tambah'),
    h('button', { class: 'btn', onclick: () => { rows.push(...defaults.filter((d) => !rows.some((r) => r.say === d.say)).map((d) => ({ ...d }))); draw(); save(); } }, 'Tambah bawaan yang belum ada'), info));
  draw();
}
