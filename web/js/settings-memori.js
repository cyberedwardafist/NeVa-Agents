// Pengaturan → Memori & penyimpanan. Tiga bagian: Penyimpanan (meter disk + kartu per jenis data),
// Vault pengetahuan, dan Memori bersama (kartu yang bisa diedit, dengan penanda belum disimpan).
import { h, icon, toast, bytes, confirmBox } from './util.js';
import { get, put, post } from './api.js';
import { S } from './store.js';
import { changeLocation } from './storage-ui.js';
import { toggle } from './ext.js';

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
      part?.linked > 0 ? h('span', { class: 'st-free' }, `${bytes(part.linked)} berbagi data dengan GGUF asli (hard link, tidak dihitung)`) : null,
      h('div', { class: 'st-act' },
        h('button', { class: 'btn sm', disabled: sto?.locked, onclick: () => changeLocation(k.key) }, 'Ubah'),
        k.custom ? h('button', { class: 'btn sm', title: 'Kembali ke bawaan (di dalam folder induk)', onclick: () => changeLocation(k.key, { reset: true }) }, 'Bawaan') : null,
        h('button', { class: 'btn sm', onclick: () => openDir(k.key) }, 'Buka')));
  }));

  // ---------- Rapikan ----------
  const tidyList = h('div', { class: 'st-tidy-list' }, h('span', { class: 'muted' }, 'Tekan “Periksa” untuk mencari data yang bisa dibuang tanpa merusak model.'));
  const scanBtn = h('button', { class: 'btn pri', onclick: () => runScan() }, icon('search'), 'Periksa');
  const tidy = h('section', { class: 'tile w12 st-tidy' },
    h('div', { class: 'st-head' }, h('div', {}, h('span', { class: 'st-eyebrow' }, 'Rapikan'), h('h3', {}, 'Penyimpanan terus membesar?')), h('span', { style: { flex: 1 } }), scanBtn),
    h('p', { class: 'st-tidy-lead' }, 'Mencari salinan ganda model di Ollama (diganti hard link, model tetap jalan), model Ollama yang tertinggal setelah dihapus, varian konteks lama, GGUF tanpa model, sisa unduhan, dan berkas sementara lama.'),
    tidyList);
  async function runScan() {
    scanBtn.disabled = true;
    tidyList.replaceChildren(h('span', { class: 'muted' }, 'Memeriksa…'));
    let r; try { r = await get('/api/storage/tidy'); } catch (e) { toast(e.message, 'err'); scanBtn.disabled = false; return; }
    scanBtn.disabled = false;
    const items = r.items || [];
    if (!items.length) { tidyList.replaceChildren(h('div', { class: 'callout' }, 'Sudah rapi — tidak ada salinan ganda atau sisa yang bisa dibuang.')); return; }
    const picked = new Set(items.filter((i) => i.checked).map((i) => i.key));
    const sum = () => items.filter((i) => picked.has(i.key)).reduce((a, i) => a + i.bytes, 0);
    const go = h('button', { class: 'btn danger', onclick: () => doApply() });
    const label = () => { go.textContent = `Bersihkan terpilih · ${bytes(sum())}`; go.disabled = !picked.size; };
    const rows = items.map((i) => h('label', { class: 'st-tidy-row' },
      h('input', { type: 'checkbox', checked: picked.has(i.key), onchange: (e) => { e.target.checked ? picked.add(i.key) : picked.delete(i.key); label(); } }),
      h('div', { class: 'st-tidy-t' }, h('b', {}, i.title), h('span', {}, i.detail)),
      h('b', { class: 'st-size' }, i.bytes ? bytes(i.bytes) : 'kecil')));
    label();
    async function doApply() {
      const keys = [...picked];
      const dup = keys.some((k) => k.startsWith('dup:'));
      const ok = await confirmBox('Bersihkan penyimpanan?', `${keys.length} item dipilih, sekitar ${bytes(sum())}.${dup ? ' Salinan ganda diperiksa isinya dulu (model besar bisa butuh 1–2 menit), lalu diganti hard link.' : ''} Ollama NeVa dihentikan sebentar dan jalan lagi otomatis saat dibutuhkan.`, 'Bersihkan');
      if (!ok) return;
      go.disabled = true; go.textContent = 'Membersihkan…'; scanBtn.disabled = true;
      let res; try { res = await post('/api/storage/tidy', { keys }); } catch (e) { toast(e.message, 'err'); label(); scanBtn.disabled = false; return; }
      toast(`${bytes(res.freed || 0)} dibebaskan`, 'ok');
      if (res.errors?.length) toast(res.errors.slice(0, 3).join(' · '), 'err');
      mountMemori(box);
    }
    tidyList.replaceChildren(h('div', { class: 'st-tidy-rows' }, rows), h('div', { class: 'st-act' }, h('span', { class: 'muted' }, `Bisa dibebaskan: ${bytes(r.total || 0)}`), h('span', { style: { flex: 1 } }), go));
  }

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

  // ---------- Ingatan otomatis ----------
  const autoOn = S.state.settings?.memory?.autoDistill !== false;
  const autoTile = h('section', { class: 'tile w12 rs-card' },
    h('label', { class: 'rs-row rs-sw' },
      h('span', { class: 'rs-l' }, 'Catat keputusan & preferensi otomatis', h('em', {}, 'Setelah giliran selesai dan NeVa menganggur, satu panggilan model singkat merangkum pilihan yang kamu sebut (mis. “pakai warna hijau”) ke memori/01-keputusan-preferensi.md, supaya chat baru atau model lain ikut tahu. Hanya dari ucapanmu, rahasia dan data pribadi dibuang, maksimal 40 butir. Riwayat pekerjaan (memori/00-riwayat-kerja.md) selalu dicatat tanpa panggilan model.')),
      toggle(autoOn, async (v) => { try { await put('/api/settings', { memory: { autoDistill: v } }); toast(v ? 'Pencatatan otomatis aktif' : 'Pencatatan otomatis dimatikan', 'ok'); } catch (e) { toast(e.message, 'err'); } })));

  box.replaceChildren(h('div', { class: 'bento' }, hero, tidy, h('div', { class: 'w12', style: { gridColumn: '1/-1' } }, cards), vault, autoTile, memTile));
}
