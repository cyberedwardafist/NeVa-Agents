// Mengubah lokasi penyimpanan: pilih folder → lihat rencana (ukuran, ruang kosong, peringatan) → pindahkan dengan progres.
import { h, icon, modal, toast, bytes } from './util.js';
import { get, post } from './api.js';
import { S, emit } from './store.js';
import { pickPath } from './models.js';
import { refresh } from './models.js';

const customDirs = () => Object.fromEntries((S.state.storage?.kinds || []).filter((k) => k.custom).map((k) => [k.key, k.path]));
const kindOf = (key) => (S.state.storage?.kinds || []).find((k) => k.key === key);

/** kind = null → ganti folder induk; kind = 'models' dst → ganti folder satu jenis data; kind + reset → kembalikan ke bawaan. */
export function changeLocation(kind = null, { reset = false } = {}) {
  const st = S.state.storage;
  if (st?.locked) { toast('Lokasi dikunci oleh variabel lingkungan NEVA_HOME.', 'err'); return; }
  const label = kind ? kindOf(kind)?.label : 'Folder induk (semua data)';
  const propose = (picked) => {
    if (!kind) return { root: picked, dirs: customDirs() };
    const dirs = customDirs();
    if (picked) dirs[kind] = picked; else delete dirs[kind];
    return { root: st.root, dirs };
  };
  if (reset) return review(propose(null), label);
  const start = kind ? kindOf(kind)?.path : st.root;
  pickPath(start, (p) => review(propose(p), label), {
    folder: true,
    title: `Pilih folder baru: ${label}`,
    lead: kind ? 'Folder ini hanya dipakai untuk jenis data ini; yang lain tetap di folder induk.' : 'Semua jenis data yang belum punya folder sendiri akan ikut pindah ke sini.',
  });
}

async function review(input, label) {
  let plan;
  try { plan = await post('/api/storage/plan', input); } catch (e) { toast(e.message, 'err'); return; }
  if (!plan.changed) { toast('Lokasinya sama seperti sekarang.', 'ok'); return; }
  let mode = 'move';
  const hasData = plan.steps.some((s) => s.bytes > 0);
  const blocked = plan.warn.some((w) => /tidak boleh berada di dalam|tidak cukup/.test(w));
  const stepRow = (s) => h('div', { class: 'st-step' }, h('span', { class: 'st-ic' }, icon(s.key === '_root' ? 'gear' : 'folder')), h('div', { class: 'grow' }, h('b', {}, s.label), h('span', { class: 'to' }, s.from), h('span', { class: 'to new' }, `→ ${s.to}`)), h('span', { class: 'tag' }, s.key === '_root' ? 'berkas kecil' : s.sameVolume ? `${bytes(s.bytes)} · instan` : `${bytes(s.bytes)} · disalin`));
  const radios = h('div', { class: 'st-opts' },
    [['move', 'Pindahkan data lama ke lokasi baru', 'Disarankan. Data dipindah lalu dihapus dari lokasi lama setelah terverifikasi utuh.'], ['use', 'Pakai lokasi baru saja, jangan pindahkan', 'Untuk folder yang sudah berisi data NeVa, atau mau mulai kosong. Data lama tetap di tempatnya.']]
      .map(([k, t, d]) => h('label', { class: 'st-opt' }, h('input', { type: 'radio', name: 'mvmode', checked: k === mode, onchange: () => { mode = k; } }), h('div', {}, h('b', {}, t), h('span', {}, d)))));
  const go = h('button', { class: 'btn pri', disabled: blocked, onclick: () => { m.close(); apply({ ...input, mode }, label); } }, 'Terapkan');
  const m = modal(h('div', {},
    h('h2', {}, 'Ubah lokasi penyimpanan'), h('p', { class: 'lead' }, `${label}. Sebelum memindahkan, NeVa menghentikan model dan server MCP sebentar.`),
    h('div', {}, plan.steps.map(stepRow)),
    plan.warn.map((w) => h('div', { class: 'callout warn' }, w)),
    hasData ? radios : null,
    hasData ? h('p', { class: 'small muted', style: { margin: '10px 0 0' } }, `Total ${bytes(plan.totalBytes)}${plan.copyBytes ? `, ${bytes(plan.copyBytes)} harus disalin antar disk (bisa beberapa menit)` : ''}.`) : null,
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), go)));
}

async function apply(body, label) {
  try { await post('/api/storage/apply', body); } catch (e) { toast(e.message, 'err'); return; }
  const bar = h('i', { style: { width: '0%' } });
  const cur = h('div', { class: 'small muted' }, 'Memulai…');
  const logBox = h('pre', { class: 'mono small', style: { maxHeight: '160px', overflow: 'auto', margin: '10px 0 0', whiteSpace: 'pre-wrap', color: 'var(--muted)' } });
  const foot = h('div', { class: 'foot' });
  const m = modal(h('div', {}, h('h2', {}, 'Memindahkan data'), h('p', { class: 'lead' }, label), h('div', { class: 'st-prog' }, bar), cur, logBox, foot));
  let timer;
  const tick = async () => {
    let j; try { j = await get('/api/storage/job'); } catch { timer = setTimeout(tick, 600); return; }
    if (!j) return;
    bar.style.width = `${j.total ? Math.min(100, Math.round((j.done / j.total) * 100)) : j.state === 'done' ? 100 : 8}%`;
    cur.textContent = j.state === 'running' ? `${j.current || 'Menyiapkan'}${j.total ? ` · ${bytes(j.done)} dari ${bytes(j.total)}` : ''}` : j.state === 'done' ? 'Selesai.' : `Gagal: ${j.error}`;
    try { const full = await get('/api/storage'); void full; } catch {}
    if (j.state === 'running') { timer = setTimeout(tick, 400); return; }
    await refresh(); emit('state');
    if (j.warnings?.length) logBox.textContent = j.warnings.join('\n');
    foot.replaceChildren(h('button', { class: 'btn pri', onclick: () => { m.close(); window.dispatchEvent(new HashChangeEvent('hashchange')); } }, 'Tutup'));
    if (j.state === 'done') toast('Lokasi penyimpanan diperbarui', 'ok');
  };
  tick();
  m.el.addEventListener('remove', () => clearTimeout(timer));
}
