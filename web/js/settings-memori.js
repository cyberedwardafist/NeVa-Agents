// Pengaturan → Memori & penyimpanan. Tiga bagian: Penyimpanan (meter disk + kartu per jenis data),
// Vault pengetahuan, dan Memori bersama (kartu yang bisa diedit, dengan penanda belum disimpan).
import { h, icon, toast, bytes, confirmBox } from './util.js';
import { get, put, post } from './api.js';
import { S } from './store.js';
import { changeLocation } from './storage-ui.js';

const PALETTE = ['#2E6B6A', '#D49A2A', '#4F7BD9', '#9A6BD6', '#D9627A', '#4FAE72', '#C4793A', '#7A8794'];
const slug = (t) => String(t).toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-|-$/g, '') || 'umum';
const pct = (a, b) => (b > 0 ? Math.round((a / b) * 100) : 0);
const fit = (ta) => { ta.style.height = 'auto'; ta.style.height = `${Math.min(320, ta.scrollHeight + 2)}px`; };
const copy = (t) => navigator.clipboard?.writeText(t).then(() => toast('Path disalin', 'ok'));

export async function mountMemori(box) {
  const [memRaw, st, vs] = await Promise.all([get('/api/memory'), get('/api/storage').catch(() => null), get('/api/vault/status').catch(() => null)]);
  let mem = memRaw; let q = '';
  const sto = S.state.storage;
  const kinds = sto?.kinds || [];
  const parts = st?.parts || [];
  const used = parts.reduce((a, p) => a + p.bytes, 0);
  const color = (key) => PALETTE[Math.max(0, kinds.findIndex((k) => k.key === key)) % PALETTE.length];
  const openDir = (kind) => post('/api/open-dir', { kind }).catch((e) => toast(e.message, 'err'));

  // ---------- Penyimpanan ----------
  const scale = st?.size || used || 1;
  const ordered = [...parts].filter((p) => p.bytes > 0).sort((a, b) => b.bytes - a.bytes);
  const label = (key) => kinds.find((k) => k.key === key)?.label || key;
  const meter = h('div', { class: 'st-meter', role: 'img', 'aria-label': `NeVa memakai ${bytes(used)}${st?.size ? ` dari disk ${bytes(st.size)}` : ''}` },
    ordered.map((p) => h('i', { style: { width: `${Math.max(0.8, (p.bytes / scale) * 100)}%`, background: color(p.key) }, title: `${label(p.key)} · ${bytes(p.bytes)}` })));
  const legend = h('div', { class: 'st-legend' }, ordered.length ? ordered.map((p) => h('span', {}, h('i', { style: { background: color(p.key) } }), label(p.key), h('b', {}, bytes(p.bytes)))) : h('span', { class: 'muted' }, 'Belum ada data tersimpan.'));
  const diskBox = st?.free != null ? h('div', { class: 'st-disk' }, h('span', {}, 'Sisa di disk'), h('b', {}, bytes(st.free)), st.size ? h('em', {}, `dari ${bytes(st.size)} · ${pct(st.size - st.free, st.size)}% terisi`) : null) : null;

  const hero = h('section', { class: 'tile w12 st-hero' },
    h('div', { class: 'st-head' }, h('div', {}, h('span', { class: 'st-eyebrow' }, 'Penyimpanan'), h('h3', {}, 'Semua data NeVa, satu folder induk')), h('span', { class: 'kn-grow', style: { flex: 1 } })),
    sto?.locked ? h('div', { class: 'callout warn' }, 'Lokasi dikunci oleh variabel lingkungan NEVA_HOME, jadi tidak bisa diubah dari sini.') : null,
    sto?.legacy ? h('div', { class: 'callout warn' }, `Data masih di lokasi lama (${sto.legacy.from}). Pakai “Ubah folder induk” untuk memindahkannya ke tempat pilihanmu.`) : null,
    h('div', { class: 'st-gauge' }, h('div', { class: 'st-big' }, h('b', {}, bytes(used)), h('span', {}, 'dipakai NeVa')), diskBox),
    meter, legend,
    h('div', { class: 'st-root' }, h('span', { class: 'st-ic' }, icon('home')),
      h('div', { class: 'st-root-t' }, h('b', {}, 'Folder induk'), h('button', { class: 'st-path', title: 'Klik untuk menyalin', onclick: () => copy(S.state.home) }, S.state.home),
        h('span', {}, 'Jenis data tanpa folder sendiri ada di sini. Model, vault, cache, dan berkas sementara ikut pilihan ini, tidak otomatis ke drive C.')),
      h('div', { class: 'st-act' }, h('button', { class: 'btn pri', disabled: sto?.locked, onclick: () => changeLocation(null) }, icon('folder'), 'Ubah folder induk'), h('button', { class: 'btn', onclick: () => openDir('home') }, 'Buka'))));

  const cards = h('div', { class: 'st-grid' }, kinds.map((k) => {
    const part = parts.find((p) => p.key === k.key);
    return h('article', { class: 'st-card', style: { '--k': color(k.key) } },
      h('div', { class: 'st-card-h' }, h('i'), h('b', {}, k.label), k.custom ? h('span', { class: 'tag' }, 'folder sendiri') : null, h('span', { class: 'st-size' }, part ? bytes(part.bytes) : '—')),
      k.desc ? h('p', {}, k.desc) : null,
      h('div', { class: 'st-mini', 'aria-hidden': 'true' }, h('i', { style: { width: `${part ? Math.max(part.bytes ? 2 : 0, pct(part.bytes, used)) : 0}%` } })),
      h('button', { class: 'st-path', title: `${k.path}\nKlik untuk menyalin`, onclick: () => copy(k.path) }, k.path),
      part?.disk?.free != null ? h('span', { class: 'st-free' }, `${bytes(part.disk.free)} kosong di disknya`) : null,
      h('div', { class: 'st-act' },
        h('button', { class: 'btn sm', disabled: sto?.locked, onclick: () => changeLocation(k.key) }, 'Ubah'),
        k.custom ? h('button', { class: 'btn sm', title: 'Kembali ke bawaan (di dalam folder induk)', onclick: () => changeLocation(k.key, { reset: true }) }, 'Bawaan') : null,
        h('button', { class: 'btn sm', onclick: () => openDir(k.key) }, 'Buka')));
  }));

  // ---------- Vault ----------
  const chip = (ok, on, off) => h('span', { class: `st-chip ${ok ? 'ok' : ''}` }, h('i'), ok ? on : off);
  const vault = h('section', { class: 'tile w12 st-vault' }, h('div', { class: 'st-vault-in' },
    h('span', { class: 'st-ic big' }, icon('graph')),
    h('div', { class: 'st-vault-t' }, h('h3', {}, 'Vault Obsidian & pengetahuan'),
      h('p', {}, 'Percakapan, memori, sumber web, berkas yang disentuh agen, dan pengetahuan tersimpan sebagai catatan Markdown. Buka di Obsidian, atau lihat sebagai peta di halaman Pengetahuan.'),
      vs ? h('div', { class: 'st-chips' }, h('span', { class: 'st-chip' }, `${vs.notes} catatan`), chip(vs.obsidian, 'Obsidian terdeteksi', 'Obsidian tidak terdeteksi'), chip(vs.graphify.installed, 'graphify terpasang', 'graphify belum terpasang')) : null,
      vs?.path ? h('button', { class: 'st-path', title: 'Klik untuk menyalin', onclick: () => copy(vs.path) }, vs.path) : null),
    h('div', { class: 'st-act col' },
      h('button', { class: 'btn pri', onclick: () => { location.hash = '#/pengetahuan'; } }, icon('graph'), 'Buka peta'),
      h('button', { class: 'btn', onclick: () => openDir('vault') }, icon('folder'), 'Folder vault'),
      h('button', { class: 'btn', onclick: async (e) => { const b = e.currentTarget; b.disabled = true; try { const r = await post('/api/vault/sync-all'); toast(`${r.chats} percakapan ditulis ulang ke vault`, 'ok'); } catch (er) { toast(er.message, 'err'); } b.disabled = false; } }, icon('refresh'), 'Sinkronkan'))));

  // ---------- Memori bersama ----------
  const memGrid = h('div', { class: 'mm-grid' });
  const count = h('span', { class: 'mm-count' });
  const search = h('label', { class: 'mm-search' }, icon('search'), h('input', { type: 'search', placeholder: 'Cari memori…', 'aria-label': 'Cari memori', oninput: (e) => { q = e.target.value.trim().toLowerCase(); drawMem(); } }));
  const addTopic = h('input', { class: 'inp', placeholder: 'Topik, mis. preferensi', 'aria-label': 'Topik memori', maxLength: 60 });
  const addText = h('textarea', { class: 'inp', rows: 3, placeholder: 'Tulis hal yang perlu NeVa ingat di semua percakapan…', 'aria-label': 'Isi memori' });
  const adder = h('div', { class: 'mm-add', hidden: true }, addTopic, addText,
    h('div', { class: 'st-act' }, h('button', { class: 'btn pri sm', onclick: async () => {
      if (!addText.value.trim()) { toast('Isi memori masih kosong.', 'err'); return; }
      const t = slug(addTopic.value || 'umum');
      if (mem.some((m) => m.topic === t) && !(await confirmBox(`Timpa memori “${t}”?`, 'Topik ini sudah ada; isinya akan diganti.', 'Timpa'))) return;
      try { await put(`/api/memory/${encodeURIComponent(t)}`, { text: addText.value }); } catch (e) { toast(e.message, 'err'); return; }
      mem = await get('/api/memory'); addTopic.value = addText.value = ''; adder.hidden = true; addBtn.classList.remove('on'); drawMem(); toast('Memori ditambahkan', 'ok');
    } }, 'Simpan memori'), h('button', { class: 'btn sm', onclick: () => { adder.hidden = true; addBtn.classList.remove('on'); } }, 'Batal')));
  const addBtn = h('button', { class: 'btn sm', onclick: () => { adder.hidden = !adder.hidden; addBtn.classList.toggle('on', !adder.hidden); if (!adder.hidden) addTopic.focus(); } }, icon('plus'), 'Tambah memori');

  function memCard(m) {
    let base = m.text;
    const ta = h('textarea', { class: 'inp', 'aria-label': `Isi memori ${m.topic}`, spellcheck: false }, m.text);
    const dot = h('span', { class: 'mm-state' }, 'Tersimpan');
    const saveBtn = h('button', { class: 'btn sm pri', disabled: true, onclick: doSave }, 'Simpan');
    async function doSave() {
      try { await put(`/api/memory/${encodeURIComponent(m.topic)}`, { text: ta.value }); } catch (e) { toast(e.message, 'err'); return; }
      base = ta.value; m.text = base; sync(); toast('Tersimpan', 'ok');
    }
    const sync = () => { const d = ta.value !== base; card.classList.toggle('dirty', d); saveBtn.disabled = !d; dot.textContent = d ? 'Belum disimpan' : 'Tersimpan'; meta.textContent = `${ta.value.length.toLocaleString('id-ID')} karakter`; };
    const meta = h('span', { class: 'mm-meta' });
    ta.addEventListener('input', () => { fit(ta); sync(); });
    ta.addEventListener('keydown', (e) => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); if (!saveBtn.disabled) doSave(); } });
    const card = h('article', { class: 'mm-card' },
      h('div', { class: 'mm-card-h' }, h('b', {}, m.topic), dot, h('span', { style: { flex: 1 } }),
        h('button', { class: 'kn-ib mm-del', title: 'Hapus memori', 'aria-label': `Hapus memori ${m.topic}`, onclick: async () => { if (!(await confirmBox(`Hapus memori “${m.topic}”?`, 'Berkasnya dihapus dari folder Memori.'))) return; await fetch(`/api/memory/${encodeURIComponent(m.topic)}`, { method: 'DELETE' }); mem = mem.filter((x) => x.topic !== m.topic); drawMem(); } }, icon('trash'))),
      ta, h('div', { class: 'mm-card-f' }, meta, saveBtn));
    sync(); requestAnimationFrame(() => fit(ta));
    return card;
  }
  function drawMem() {
    const list = mem.filter((m) => !q || m.topic.includes(q) || m.text.toLowerCase().includes(q));
    count.textContent = mem.length ? String(mem.length) : '';
    search.hidden = mem.length < 5;
    memGrid.replaceChildren(...(list.length ? list.map(memCard) : [mem.length
      ? h('div', { class: 'empty' }, h('b', {}, 'Tidak ada yang cocok'), 'Coba kata kunci lain.')
      : h('div', { class: 'empty' }, h('b', {}, 'Memori masih kosong'), 'Katakan “ingat bahwa …” di percakapan, atau tekan Tambah memori.')]));
  }
  const memTile = h('section', { class: 'tile w12 mm' },
    h('div', { class: 'st-head' }, h('div', {}, h('span', { class: 'st-eyebrow' }, 'Memori bersama'), h('h3', {}, 'Hal yang NeVa ingat tentangmu', count)), h('span', { style: { flex: 1 } }), search, addBtn),
    h('p', { class: 'mm-lead' }, 'Catatan yang dipakai di semua percakapan; tersimpan di folder Memori dalam vault. NeVa menambah lewat alat memory_save, dan kamu bebas mengedit atau menghapus. Ctrl+S menyimpan.'),
    adder, memGrid);
  drawMem();

  box.replaceChildren(h('div', { class: 'bento' }, hero, h('div', { class: 'w12', style: { gridColumn: '1/-1' } }, cards), vault, memTile));
}
