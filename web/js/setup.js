// Layar pembuka pertama: pilih tempat NeVa menyimpan semua datanya (bisa dipisah per jenis data).
import { h, icon, markSvg, bytes, toast } from './util.js';
import { get, post } from './api.js';
import { pickPath } from './models.js';

const sepOf = (p) => (p.includes('\\') ? '\\' : '/');
const join = (a, b) => `${a.replace(/[\\/]+$/, '')}${sepOf(a)}${b}`;

export function runSetup(state) {
  return new Promise(async (resolve) => {
    let info;
    try { info = await get('/api/setup/info'); } catch (e) { toast(e.message, 'err'); info = state.storage; info.drives = []; }
    const drives = (info.drives || []).filter((d) => d.free != null);
    // saran awal: drive non-sistem dengan ruang kosong terbesar, selain itu folder instalasi
    const best = [...drives].filter((d) => !d.system).sort((a, b) => b.free - a.free)[0];
    let root = best ? join(best.path, 'NeVaData') : info.suggested;
    const dirs = {};
    let adv = false;

    const root$ = h('input', { class: 'inp mono', value: root, oninput: (e) => { root = e.target.value; draw(); } });
    const out = h('div');
    const go = h('button', { class: 'btn pri', style: { minWidth: '180px' }, onclick: async () => {
      go.disabled = true; go.textContent = 'Menyiapkan…';
      try { await post('/api/setup/storage', { root: root.trim(), dirs: Object.fromEntries(Object.entries(dirs).filter(([, v]) => v && v.trim())) }); card.remove(); resolve(); }
      catch (e) { toast(e.message, 'err'); go.disabled = false; go.textContent = 'Simpan & mulai'; }
    } }, 'Simpan & mulai');

    const driveCard = (d) => h('button', { class: `variant ${root.toLowerCase().startsWith(d.path.toLowerCase()) ? 'sel' : ''}`, style: { textAlign: 'left', width: '100%' }, onclick: () => { root = join(d.path, 'NeVaData'); root$.value = root; draw(); } },
      icon('hdd'), h('div', { class: 'nm', style: { whiteSpace: 'normal' } }, h('b', {}, d.name, d.system ? h('span', { class: 'tag', style: { marginLeft: '8px' } }, 'drive sistem') : null), h('div', { class: 'small muted' }, `${bytes(d.free)} kosong dari ${bytes(d.size)}`)));

    function draw() {
      const sys = drives.find((d) => d.system && root.toLowerCase().startsWith(d.path.toLowerCase()));
      const kinds = info.kinds || [];
      out.replaceChildren(
        sys ? h('div', { class: 'callout warn' }, `Folder ini berada di drive sistem (${sys.name}). Boleh, tetapi model AI bisa puluhan GB. Kamu bisa memindahkan tiap jenis data ke disk lain kapan saja.`) : null,
        h('button', { class: 'btn sm', style: { margin: '10px 0' }, onclick: () => { adv = !adv; draw(); } }, adv ? 'Sembunyikan pengaturan lanjutan' : 'Atur lokasi tiap jenis data terpisah…'),
        adv ? h('div', { class: 'list' }, kinds.map((k) => {
          const inp = h('input', { class: 'inp mono', value: dirs[k.key] || '', placeholder: join(root || info.suggested, k.sub), oninput: (e) => { dirs[k.key] = e.target.value; } });
          return h('div', { class: 'li', style: { alignItems: 'flex-start' } }, h('div', { class: 'grow' }, h('b', {}, k.label), h('span', { class: 'wrap' }, k.desc), h('div', { class: 'inline', style: { marginTop: '6px' } }, inp, h('button', { class: 'btn sm', onclick: () => pickPath(dirs[k.key] || root, (p) => { dirs[k.key] = p; inp.value = p; }, { folder: true, title: `Folder untuk: ${k.label}` }) }, 'Telusuri…'))));
        })) : null);
    }

    const card = h('div', { class: 'setup-scrim' }, h('div', { class: 'setup-card' },
      h('div', { class: 'setup-brand' }, markSvg(), h('span', {}, 'neva'), h('small', {}, 'agents')),
      h('h2', {}, 'Di mana NeVa menyimpan datanya?'),
      h('p', { class: 'lead' }, 'Model AI, percakapan, vault Obsidian, cache, dan berkas sementara semuanya disimpan di folder yang kamu pilih, bukan otomatis di drive C. Pilihan ini bisa diubah nanti di Pengaturan → Memori & penyimpanan.'),
      drives.length ? h('div', { class: 'field' }, h('label', {}, 'Pilih drive'), h('div', { class: 'variants' }, drives.map(driveCard))) : null,
      h('div', { class: 'field' }, h('label', {}, 'Folder penyimpanan'), h('div', { class: 'inline' }, root$, h('button', { class: 'btn', onclick: () => pickPath(root, (p) => { root = p; root$.value = p; draw(); }, { folder: true, title: 'Pilih folder penyimpanan NeVa', lead: 'Masuk ke drive tujuan lalu pilih atau buat folder (mis. NeVaData). Semua data NeVa akan berada di dalamnya.' }) }, icon('folder'), 'Telusuri…')),
        h('span', { class: 'hl' }, `Satu berkas kecil (neva-lokasi.json, di ${info.appRoot}) hanya mengingat pilihanmu.`)),
      out,
      h('div', { class: 'foot' }, go)));
    draw();
    document.body.append(card);
  });
}
