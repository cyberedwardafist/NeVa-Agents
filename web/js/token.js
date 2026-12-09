// Halaman Token: ringkasan pemakaian, kalender aktivitas per hari (pilih tahun), dan rincian per model.
// Data dari GET /api/usage (dicatat agent.rs per giliran jawaban). Model yang sudah dihapus tetap tampil dan ditandai.
import { h, icon, toast } from './util.js';
import { get } from './api.js';
import { toggleSidebar } from './sidebar.js';

const BLN = ['Jan', 'Feb', 'Mar', 'Apr', 'Mei', 'Jun', 'Jul', 'Agu', 'Sep', 'Okt', 'Nov', 'Des'];
const HARI = ['Minggu', 'Senin', 'Selasa', 'Rabu', 'Kamis', 'Jumat', 'Sabtu'];
const DAY = 864e5;
const PER = 5;
const ENG = { ollama: { l: 'Ollama', c: 'var(--warn)' }, 'llama.cpp': { l: 'llama.cpp', c: 'var(--accent)' }, api: { l: 'API', c: 'var(--tk-api)' } };
const LEVELS = [['0', 0], ['1 – 10 rb', 1], ['10 – 100 rb', 2], ['100 rb – 1 jt', 3], ['di atas 1 jt', 4]];

const fmt = (n) => Math.round(n || 0).toLocaleString('id-ID');
const short = (n) => {
  if (n >= 1e9) return `${(n / 1e9).toFixed(2).replace('.', ',')} M`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1).replace('.', ',')} jt`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} rb`;
  return String(Math.round(n || 0));
};
const pad = (n) => String(n).padStart(2, '0');
const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const parse = (s) => { const [y, m, d] = s.split('-').map(Number); return new Date(y, m - 1, d, 12); };
const nice = (d) => `${d.getDate()} ${BLN[d.getMonth()]} ${d.getFullYear()}`;
const level = (n) => (n <= 0 ? 0 : n <= 1e4 ? 1 : n <= 1e5 ? 2 : n <= 1e6 ? 3 : 4);
const diffDays = (a, b) => Math.round((parse(b) - parse(a)) / DAY);

export function mountToken(main) {
  let data = null; let alive = true; let ro = null;
  let year = null; let eng = 'all'; let stat = 'all'; let q = ''; let page = 1;
  let view = []; // sel kalender yang sedang tampil: { d, v, i, o, top, empty }

  // ---------- kerangka ----------
  const stats = h('section', { class: 'tk-stats', 'aria-label': 'Ringkasan token' });
  const heatTitle = h('h2', {}, 'Aktivitas token');
  const yrs = h('div', { class: 'tk-yrs', role: 'group', 'aria-label': 'Pilih tahun' });
  const months = h('div', { class: 'tk-months' });
  const grid = h('div', { class: 'tk-grid', role: 'img' });
  const heat = h('div', { class: 'tk-heat' },
    h('div', { class: 'tk-days' }, h('span'), h('span', {}, 'Sen'), h('span'), h('span', {}, 'Rab'), h('span'), h('span', {}, 'Jum'), h('span')),
    h('div', {}, months, grid));
  const heatNote = h('p', { class: 'tk-note', hidden: true });
  const legend = h('div', { class: 'tk-legend' }, LEVELS.map(([l, k]) => h('div', {}, h('i', { class: 'tk-c', 'data-l': k }), l)));
  const tip = h('div', { class: 'tk-tip', role: 'tooltip' });
  document.body.append(tip);

  const q$ = h('input', { class: 'inp', type: 'search', placeholder: 'Cari nama model', 'aria-label': 'Cari nama model', autocomplete: 'off', oninput: (e) => { q = e.target.value.trim().toLowerCase(); page = 1; drawModels(); } });
  const engSeg = h('div', { class: 'seg', role: 'group', 'aria-label': 'Filter jenis mesin' });
  const statSeg = h('div', { class: 'seg', role: 'group', 'aria-label': 'Filter status model' });
  const list = h('div', { class: 'tk-models' });
  const pg = h('div', { class: 'tk-pg' });

  const body = h('div', { class: 'page-in tk' },
    h('h1', {}, 'Token'),
    h('p', { class: 'lead' }, 'Pantau pemakaian token semua model, termasuk yang sudah dihapus. Angka dicatat dari setiap jawaban NeVa; bila mesin tidak melaporkannya, dipakai perkiraan.'),
    stats,
    h('section', { class: 'card tk-card', 'aria-label': 'Kalender pemakaian' },
      h('div', { class: 'tk-head' }, heatTitle, h('p', {}, 'Warna menyesuaikan jumlah token per hari')),
      h('div', { class: 'tk-hm' }, h('div', { class: 'tk-scroll' }, heat), yrs), heatNote, legend),
    h('section', { class: 'card tk-card', 'aria-label': 'Token per model' },
      h('div', { class: 'tk-head' }, h('h2', {}, 'Per model'), h('p', {}, 'Total dan rata-rata harian tiap model')),
      h('div', { class: 'tk-ctl' }, q$, engSeg, statSeg), list, pg));
  main.replaceChildren(
    h('div', { class: 'topbar' }, h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')), h('h1', {}, '')),
    h('div', { class: 'page' }, body));

  // ---------- data turunan ----------
  const byDay = () => new Map((data?.days || []).map((x) => [x.d, x]));
  const today = () => data?.today || ymd(new Date());
  const years = () => {
    const set = new Set((data?.days || []).map((x) => +x.d.slice(0, 4)));
    set.add(+today().slice(0, 4));
    return [...set].sort((a, b) => b - a);
  };

  function drawStats() {
    const days = data?.days || [];
    const tot = days.reduce((a, x) => a + x.i + x.o, 0);
    const inn = days.reduce((a, x) => a + x.i, 0);
    const act = days.filter((x) => x.i + x.o > 0).length;
    const avg = act ? Math.round(tot / act) : 0;
    const t = byDay().get(today());
    const tv = t ? t.i + t.o : 0;
    const card = (label, big, sub) => h('div', { class: 'tk-stat' }, h('span', {}, label), h('strong', { title: big }, big), h('em', {}, sub));
    stats.replaceChildren(
      card('Total pemakaian', data ? fmt(tot) : '–', !data ? '' : tot ? `≈ ${short(tot)} token sejak ${nice(parse(days[0].d))}` : 'Belum ada pemakaian tercatat'),
      card('Rata-rata harian', data ? fmt(avg) : '–', !data ? '' : act ? `dari ${act} hari aktif` : 'Belum ada hari aktif'),
      card('Hari ini', data ? fmt(tv) : '–', !data ? '' : !tv ? 'Belum ada pemakaian hari ini' : !avg ? '' : tv > avg ? 'di atas rata-rata harian' : 'di bawah rata-rata harian'),
      card('Masuk · keluar', data ? `${short(inn)} · ${short(tot - inn)}` : '–', data && tot ? `${Math.round((inn / tot) * 100)}% token masuk (prompt)` : ''));
  }

  function buildYear(y) {
    const t = parse(today());
    const cur = t.getFullYear() === y;
    const map = byDay();
    let start; let end;
    if (cur) { end = t; start = new Date(t.getTime() - 364 * DAY); } else { start = new Date(y, 0, 1, 12); end = new Date(y, 11, 31, 12); }
    start = new Date(start.getTime() - start.getDay() * DAY); // mulai Minggu
    const out = []; let act = 0;
    for (let d = new Date(start); d <= end || d.getDay() !== 0; d = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1, 12)) {
      const k = ymd(d); const x = map.get(k);
      const inRange = cur ? d <= t && d >= new Date(t.getTime() - 364 * DAY - 12 * 36e5) : d.getFullYear() === y;
      const v = x && inRange ? x.i + x.o : 0;
      if (v > 0) act++;
      out.push({ d: k, v, i: x?.i || 0, o: x?.o || 0, top: x?.top, empty: !inRange });
      if (out.length > 400) break;
    }
    return { cells: out, act, cur };
  }

  function drawYears() {
    const ys = years();
    if (year == null || !ys.includes(year)) year = ys[0];
    yrs.replaceChildren(...ys.map((y) => h('button', { type: 'button', class: y === year ? 'on' : '', 'aria-pressed': String(y === year), onclick: () => { year = y; drawYears(); drawHeat(); } }, y)));
  }

  function drawHeat() {
    const { cells, act, cur } = buildYear(year);
    view = cells;
    heatTitle.textContent = cur ? `${act} hari aktif dalam setahun terakhir` : `${act} hari aktif di ${year}`;
    const W = grid.parentNode.clientWidth; const tw = Math.ceil(view.length / 7);
    let n = tw; const g = W >= 700 ? 4 : 3; let sz;
    for (;;) { sz = (W - (n - 1) * g) / n; if (sz >= 9 || n <= 27) break; n = 27; }
    sz = Math.max(3, Math.min(22, Math.floor(sz * 100) / 100));
    heat.style.setProperty('--s', `${sz}px`); heat.style.setProperty('--g', `${g}px`);
    grid.replaceChildren(); months.replaceChildren();
    const off = (tw - n) * 7; let lastM = -1;
    view.slice(off).forEach((x, j) => {
      grid.append(h('div', { class: `tk-c${x.empty ? ' e' : ''}`, 'data-l': level(x.v), 'data-i': j + off }));
      const dt = parse(x.d); const col = Math.floor(j / 7);
      if (dt.getDay() === 0 && dt.getMonth() !== lastM && dt.getDate() <= 7 && !x.empty) { months.append(h('span', { style: { left: `${col * (sz + g)}px` } }, BLN[dt.getMonth()])); lastM = dt.getMonth(); }
    });
    months.style.width = `${n * (sz + g) - g}px`;
    const tot = view.reduce((a, x) => a + x.v, 0);
    grid.setAttribute('aria-label', `Kalender token ${cur ? 'setahun terakhir' : year}: ${act} hari aktif, total ${fmt(tot)} token`);
    heatNote.hidden = !!(data?.days || []).length;
    heatNote.textContent = 'Belum ada pemakaian tercatat. Token dihitung mulai percakapan berikutnya.';
  }

  const showTip = (e) => {
    const c = e.target.closest?.('.tk-c');
    if (!c || c.classList.contains('e')) { tip.style.opacity = 0; return; }
    const x = view[+c.dataset.i]; if (!x) return;
    const dt = parse(x.d);
    tip.replaceChildren(
      h('b', {}, `${fmt(x.v)} token`),
      `${HARI[dt.getDay()]}, ${nice(dt)}`,
      x.v ? h('span', {}, `masuk ${fmt(x.i)} · keluar ${fmt(x.o)}`) : null,
      x.top && x.v ? h('span', {}, `terbanyak: ${x.top}`) : null);
    const w = tip.offsetWidth || 200;
    tip.style.left = `${Math.max(8, Math.min(e.clientX + 14, innerWidth - w - 8))}px`;
    tip.style.top = `${Math.max(8, e.clientY - tip.offsetHeight - 14)}px`;
    tip.style.opacity = 1;
  };
  grid.addEventListener('mousemove', showTip);
  grid.addEventListener('click', showTip);
  grid.addEventListener('mouseleave', () => { tip.style.opacity = 0; });

  // ---------- per model ----------
  function drawFilters() {
    const ms = data?.models || [];
    const mk = (box, opts, cur, set) => box.replaceChildren(...opts.map(([k, l, n]) => h('button', { type: 'button', class: cur === k ? 'on' : '', 'aria-pressed': String(cur === k), onclick: () => { set(k); page = 1; drawFilters(); drawModels(); } }, l, n != null ? h('em', {}, n) : null)));
    mk(engSeg, [['all', 'Semua'], ['ollama', 'Ollama'], ['llama.cpp', 'llama.cpp'], ['api', 'API']], eng, (k) => { eng = k; });
    mk(statSeg, [['all', 'Semua status', ms.length], ['ada', 'Masih ada', ms.filter((m) => !m.removed).length], ['hapus', 'Sudah dihapus', ms.filter((m) => m.removed).length]], stat, (k) => { stat = k; });
  }

  function drawModels() {
    const all = data?.models || [];
    const max = Math.max(1, ...all.map((m) => m.total)); const sum = all.reduce((a, m) => a + m.total, 0) || 1;
    const rows = all.filter((m) => (eng === 'all' || m.via === eng) && (stat === 'all' || (stat === 'hapus') === !!m.removed) && m.name.toLowerCase().includes(q));
    const pages = Math.max(1, Math.ceil(rows.length / PER)); if (page > pages) page = pages;
    const from = (page - 1) * PER;
    list.replaceChildren(h('div', { class: 'tk-row th' }, h('span', {}, 'Model'), h('span', {}, 'Porsi'), h('span', { class: 'num' }, 'Total'), h('span', { class: 'num' }, 'Rata-rata harian')));
    for (const m of rows.slice(from, from + PER)) {
      const E = ENG[m.via] || ENG['llama.cpp'];
      const end = m.removed ? m.last : today();
      const dd = Math.max(1, diffDays(m.first, end) + 1);
      const tags = [];
      if (m.removed) tags.push(h('span', { class: 'tag bad', title: m.removedAt ? `Terdeteksi sudah tidak ada pada ${nice(new Date(m.removedAt))}` : 'Tidak ada lagi di daftar model' }, 'Sudah dihapus'));
      else if (m.missing) tags.push(h('span', { class: 'tag warn', title: 'Model masih terdaftar, tetapi berkas GGUF-nya tidak ditemukan' }, 'Berkas hilang'));
      const sub = m.removed
        ? `${E.l} · dihapus${m.removedAt ? ` ${nice(new Date(m.removedAt))}` : ''} · terakhir dipakai ${nice(parse(m.last))}`
        : `${E.l} · ${m.calls} jawaban`;
      list.append(h('div', { class: `tk-row${m.removed ? ' gone' : ''}` },
        h('div', { class: 'name' }, h('span', { class: 'nm' }, h('i', { class: 'tk-sw', style: { background: E.c } }), h('span', { class: 'nt' }, m.name), ...tags), h('small', {}, sub)),
        h('div', { class: 'bar', role: 'img', 'aria-label': `${((m.total / sum) * 100).toFixed(1)}% dari total` }, h('i', { style: { width: `${Math.max(1, (m.total / max) * 100).toFixed(1)}%`, background: E.c } })),
        h('div', { class: 'num' }, fmt(m.total), h('small', {}, `${((m.total / sum) * 100).toFixed(1).replace('.', ',')}% dari total`), h('small', {}, `masuk ${short(m.in)} · keluar ${short(m.out)}`)),
        h('div', { class: 'num' }, fmt(Math.round(m.total / dd)), h('small', {}, m.removed ? `selama ${dd} hari` : `sejak ${dd} hari lalu`))));
    }
    if (!rows.length) list.append(h('p', { class: 'tk-empty' }, !all.length ? 'Belum ada model yang memakai token. Mulai percakapan dan angkanya muncul di sini.' : 'Tidak ada model yang cocok. Ubah kata kunci atau filter.'));
    pg.replaceChildren(h('span', {}, rows.length ? `Menampilkan ${from + 1}–${Math.min(from + PER, rows.length)} dari ${rows.length} model` : '0 model'));
    if (pages > 1) {
      const nav = h('div', { class: 'tk-pnav' });
      const add = (txt, p, on, dis, lbl) => nav.append(h('button', { type: 'button', class: on ? 'on' : '', 'aria-current': on ? 'page' : null, 'aria-label': lbl, disabled: !!dis, onclick: () => { page = p; drawModels(); } }, txt));
      add('‹', page - 1, 0, page === 1, 'Halaman sebelumnya');
      for (let p = 1; p <= pages; p++) {
        if (p === 1 || p === pages || Math.abs(p - page) <= 1) add(p, p, p === page, 0, `Halaman ${p}`);
        else if (p === page - 2 || p === page + 2) nav.append(h('span', {}, '…'));
      }
      add('›', page + 1, 0, page === pages, 'Halaman berikutnya');
      pg.append(nav);
    }
  }

  // ---------- jalan ----------
  const all = () => { drawStats(); drawYears(); drawHeat(); drawFilters(); drawModels(); };
  all();
  ro = new ResizeObserver(() => { if (alive) drawHeat(); });
  ro.observe(grid.parentNode);
  get('/api/usage').then((d) => { if (!alive) return; data = d; year = null; all(); }).catch((e) => { toast(`Gagal memuat token: ${e.message}`, 'err'); if (alive) { data = { days: [], models: [] }; all(); } });
  return () => { alive = false; ro?.disconnect(); tip.remove(); };
}
