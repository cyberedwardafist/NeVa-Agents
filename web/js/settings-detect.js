// Pengaturan → Deteksi: nyala/mati bawaan dan mesin pendeteksi benda untuk mode Live.
// Kunci localStorage sama dengan yang dipakai modes.js dan detect.js.
import { h, toast } from './util.js';
import { get, post } from './api.js';
import { ENGINES } from './detect-engines.js';
import { CLASSES, matchClasses } from './detect-rules.js';
import { checkPack, readZip, listPacks, savePack, removePack } from './detect-packs.js';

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
      h('div', { class: 'list' }, ENGINES.map(row))),
    await slots(box, cur),
    ...custom(box)));
}

function custom(box) {
  const rules = (() => { try { return JSON.parse(read('neva.det.rules', '[]')); } catch { return []; } })();
  const keep = (list) => { write('neva.det.rules', JSON.stringify(list)); mountDeteksi(box); };
  const name = h('input', { class: 'inp', placeholder: 'Nama deteksi, mis. Kopiku', 'aria-label': 'Nama deteksi' });
  const words = h('input', { class: 'inp', placeholder: 'Benda yang dicari, mis. cangkir, botol', 'aria-label': 'Benda yang dicari' });
  const add = () => {
    const classes = matchClasses(words.value);
    if (!name.value.trim() || !classes.length) { toast('Isi nama dan sebut minimal satu benda dari daftar.', 'err'); return; }
    keep([...rules, { name: name.value.trim(), classes }]);
  };
  const askAi = async () => {
    const q = `Saya ingin mendeteksi: "${words.value || name.value}". Dari daftar benda ini saja, sebutkan yang cocok, dipisah koma, atau jawab "tidak ada": ${CLASSES.map(([, id]) => id).join(', ')}.`;
    try { await navigator.clipboard.writeText(q); toast('Pertanyaan disalin. Tempel di chat, lalu salin jawabannya ke kolom benda.', 'ok'); location.hash = '#/baru'; } catch { toast('Tidak bisa menyalin.', 'err'); }
  };
  return [
    h('section', { class: 'tile w12' }, h('h3', {}, 'Yang dikenali'),
      h('p', { class: 'muted small' }, 'Kepala, tangan (menggenggam, menunjuk, mencubit), tubuh orang, gerakan, dan benda berikut:'),
      h('p', { class: 'muted small' }, CLASSES.map(([, id]) => id).join(', '))),
    h('section', { class: 'tile w12' }, h('h3', {}, 'Deteksi buatanmu'),
      h('div', { class: 'list' }, rules.map((r, i) => h('div', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, r.name), h('span', {}, r.classes.map((c) => CLASSES.find(([en]) => en === c)?.[1] || c).join(', '))),
        h('button', { class: 'btn sm', onclick: () => keep(rules.filter((_, n) => n !== i)) }, 'Hapus')))),
      name, words, h('button', { class: 'btn sm', onclick: add }, 'Tambah'), h('button', { class: 'btn sm', onclick: askAi }, 'Tanya AI')),
  ];
}

async function slots(box, cur) {
  const packs = await listPacks().catch(() => []);
  const file = h('input', { type: 'file', multiple: true, accept: '.zip,.json,.onnx', 'aria-label': 'Berkas paket deteksi' });
  file.onchange = async () => {
    try {
      let all = [...file.files].map((f) => ({ name: f.name, blob: f }));
      const zip = all.find((f) => f.name.toLowerCase().endsWith('.zip'));
      if (zip) all = await readZip(await zip.blob.arrayBuffer());
      const meta = all.find((f) => f.name.endsWith('.json'))?.blob, model = all.find((f) => f.name.toLowerCase().endsWith('.onnx'))?.blob;
      if (!meta) throw new Error('Pilih paket.json (dan .onnx bila paketnya berisi model).');
      const p = checkPack(JSON.parse(await meta.text()), !!model);
      if (p.type === 'aturan') {
        const old = JSON.parse(read('neva.det.rules', '[]'));
        write('neva.det.rules', JSON.stringify([...old.filter((r) => !p.rules.some((n) => n.name === r.name)), ...p.rules]));
      } else await savePack({ id: `paket:${p.name}`, ...p, model });
      toast(`Paket “${p.name}” terpasang`, 'ok'); mountDeteksi(box);
    } catch (e) { toast(`Paket ditolak: ${e.message}`, 'err'); }
  };
  return h('section', { class: 'tile w12' }, h('h3', {}, 'Slot paket deteksi'),
    h('p', { class: 'muted small' }, 'Unggah paket.json beserta model .onnx (YOLOv8/YOLO11) untuk mengenali hal baru, tanpa memperbarui NeVa. Yang dipakai menggantikan mesin benda.'),
    h('div', { class: 'list' }, packs.map((p) => h('div', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, p.name), h('span', {}, p.labels.join(', '))),
      p.id === cur ? h('span', { class: 'tag ok' }, 'Dipakai') : h('button', { class: 'btn sm', onclick: () => { write('neva.det.engine', p.id); mountDeteksi(box); } }, 'Pakai'),
      h('button', { class: 'btn sm', onclick: async () => { await removePack(p.id); if (p.id === cur) write('neva.det.engine', 'human'); mountDeteksi(box); } }, 'Hapus')))),
    h('p', { class: 'muted small' }, 'Belum punya paket? Unduh template, kirim zip-nya ke AI, jelaskan yang ingin dideteksi, lalu unggah zip buatannya di sini.'),
    h('a', { class: 'btn sm', href: '/template-deteksi.zip', download: 'template-deteksi.zip' }, 'Template'),
    file);
}
