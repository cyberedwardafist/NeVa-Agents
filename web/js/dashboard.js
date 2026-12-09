// Beranda NeVa: satu kotak tanya di tengah, lalu strip tile kaca kecil. Mode suara, pengaturan, dan menu lain ada di sidebar.
import { h, icon, menu, modal, bytes, eta, ago, toast } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { put } from './api.js';
import { S, on, activeModel } from './store.js';
import { jobProgress, openAddModel, refresh } from './models.js';
import { dictationButton, modePicker } from './modes.js';

const MODES = [
  ['sandbox', 'Ruang aman', 'Bekerja di staging, lalu minta persetujuanmu lewat laporan.'],
  ['tanya', 'Tanya dulu', 'Setiap tindakan menulis atau menjalankan sesuatu meminta izinmu.'],
  ['auto-edit', 'Edit otomatis', 'Berkas di folder kerja boleh diubah tanpa tanya.'],
  ['penuh', 'Akses penuh', 'Tidak bertanya sama sekali. Pakai dengan sadar.'],
];
const SUGGEST = [
  ['folder', 'Rapikan folder', 'Lihat isi folder Unduhan saya dan usulkan cara merapikannya menurut jenis berkas. Jangan pindahkan apa pun sebelum saya setuju.'],
  ['globe', 'Riset web', 'Cari informasi terbaru tentang model GGUF yang bagus untuk laptop RAM 24 GB, lalu ringkas dengan sumbernya.'],
  ['file', 'Buat website', 'Buat website landing page sederhana (HTML, CSS, JS) di folder kerja, lalu jelaskan cara membukanya.'],
  ['term', 'Periksa komputer', 'Periksa penggunaan disk dan memori komputer ini, lalu beri tahu apa yang paling memakan sumber daya.'],
];
const RUNNING = ['queued', 'downloading', 'verifying', 'preparing', 'loading', 'paused'];
const go = (hash) => () => { location.hash = hash; };
const base = (p) => String(p || '').split(/[\\/]/).filter(Boolean).pop() || p;

export function mountDashboard(main) {
  const offs = [];
  const live = (el, events, fn) => { const draw = () => el.replaceChildren(...[fn()].flat()); draw(); for (const ev of events) offs.push(on(ev, draw)); return el; };
  const box = (cls, ...kids) => h('section', { class: `bt ${cls}` }, ...kids);
  const head = (title, right) => h('header', { class: 'bt-h' }, h('h3', {}, title), right || null);

  // ---------- kotak tanya ----------
  const ta = h('textarea', { rows: 1, placeholder: 'Tulis perintah untuk NeVa…', 'aria-label': 'Perintah untuk NeVa' });
  const files = []; let pendingCwd = '';
  const send = h('button', { class: 'send', title: 'Kirim', 'aria-label': 'Kirim', disabled: true, onclick: () => ask() }, icon('send'));
  const attachRow = h('div', { class: 'attach-row', hidden: true });
  const upd = () => { send.disabled = !ta.value.trim() && !files.length; };
  const drawAttach = () => {
    attachRow.hidden = !files.length;
    attachRow.replaceChildren(...files.map((f, i) => h('span', { class: 'att' }, icon('file'), f.name, h('span', { class: 'faint' }, bytes(f.size)), h('button', { type: 'button', 'aria-label': `Hapus ${f.name}`, onclick: () => { files.splice(i, 1); drawAttach(); upd(); } }, icon('x')))));
  };
  const attach = async (list) => {
    for (const f of list) {
      try {
        const r = await fetch(`/api/upload?name=${encodeURIComponent(f.name || 'tempelan.png')}`, { method: 'POST', body: f, headers: { 'Content-Type': 'application/octet-stream' } });
        const j = await r.json(); if (!r.ok) throw new Error(j.error);
        files.push(j);
      } catch (e) { toast(`Gagal mengunggah ${f.name}: ${e.message}`, 'err'); }
    }
    drawAttach(); upd();
  };
  const fileIn = h('input', { type: 'file', multiple: true, hidden: true, onchange: async (e) => { await attach([...e.target.files]); e.target.value = ''; } });
  const ask = () => { const t = ta.value.trim(); if (!t && !files.length) return; S.pendingPrompt = t; S.pendingFiles = files.slice(); S.pendingCwd = pendingCwd; location.hash = '#/baru'; };
  ta.addEventListener('input', () => { upd(); ta.style.height = 'auto'; ta.style.height = `${Math.min(240, ta.scrollHeight)}px`; });
  ta.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); ask(); } });
  ta.addEventListener('paste', (e) => { const f = [...(e.clipboardData?.files || [])]; if (f.length) { e.preventDefault(); attach(f); } });
  const dirPill = h('button', { class: 'pill', title: 'Folder kerja', onclick: () => pickDir() });
  const pickDir = () => {
    const cur = pendingCwd || S.state.settings.workspaces[0] || '';
    const inp = h('input', { class: 'inp mono', value: cur });
    const m = modal(h('div', {}, h('h2', {}, 'Folder kerja'), h('p', { class: 'lead' }, 'Tempat NeVa membaca dan menulis berkas untuk percakapan ini. Folder di luar daftar yang diizinkan (Pengaturan → Izin) akan selalu meminta persetujuan.'), inp,
      h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), h('button', { class: 'btn pri', onclick: async () => {
        const v = inp.value.trim(); if (!v) return;
        try { if (!S.state.settings.workspaces.includes(v)) { await put('/api/settings', { workspaces: [...S.state.settings.workspaces, v] }); await refresh(); } } catch (e) { toast(e.message, 'err'); }
        pendingCwd = v; drawPills(); m.close();
      } }, 'Simpan'))));
    setTimeout(() => inp.select(), 30);
  };
  const setPerm = async (k) => { try { await put('/api/settings', { permissionMode: k }); await refresh(); } catch (e) { toast(e.message, 'err'); } };
  const modelPill = h('button', { class: 'pill', 'aria-haspopup': 'menu' });
  const permPill = h('button', { class: 'pill', 'aria-haspopup': 'menu' });
  modelPill.onclick = () => {
    const s = S.state; const cur = activeModel();
    menu(modelPill, [
      ...s.models.map((m) => ({ label: m.name, sub: `${m.source === 'local' ? bytes(m.size) : m.source}${m.quant ? ' · ' + m.quant : ''}`, sel: m.id === cur?.id, run: async () => { await put('/api/settings', { activeModel: m.id }); await refresh(); } })),
      s.models.length ? '-' : null,
      { label: 'Model lokal…', sub: 'Tempel tautan GGUF Hugging Face', icon: 'plus', run: () => openAddModel({}) },
      { label: 'Kelola model', icon: 'box', run: go('#/model') },
    ].filter(Boolean));
  };
  permPill.onclick = () => menu(permPill, MODES.map(([k, l, d]) => ({ label: l, sub: d, sel: S.state.settings.permissionMode === k, run: () => setPerm(k) })));
  const drawPills = () => {
    const m = activeModel();
    modelPill.replaceChildren(h('i', { class: `led ${m?.loaded ? 'on' : ''}` }), h('span', {}, m ? m.name : 'Pilih model'), icon('chevd'));
    { const cwd = pendingCwd || S.state.settings.workspaces[0] || ''; dirPill.replaceChildren(icon('folder'), h('span', {}, base(cwd) || 'Folder kerja')); }
    permPill.replaceChildren(icon('shield'), h('span', {}, MODES.find((x) => x[0] === S.state.settings.permissionMode)?.[1] || 'Izin'), icon('chevd'));
  };
  drawPills(); offs.push(on('state', drawPills));
  const hero = h('div', { class: 'ask' },
    h('h1', {}, 'Mau mengerjakan apa?'),
    h('div', { class: 'composer' }, attachRow, ta,
      h('div', { class: 'cbar' },
        h('button', { class: 'ic-btn', type: 'button', title: 'Lampirkan berkas', 'aria-label': 'Lampirkan berkas', onclick: () => fileIn.click() }, icon('clip')), fileIn,
        dirPill, permPill, h('span', { class: 'sp' }), modelPill, modePicker(), dictationButton(ta), send)),
    h('div', { class: 'chips' }, SUGGEST.map(([ic, t, text]) => h('button', { class: 'chip-s', onclick: () => { ta.value = text; ta.dispatchEvent(new Event('input')); ta.focus(); } }, icon(ic, ''), t))));

  // ---------- strip ringkas (satu baris, tiap tile bisa diklik) ----------
  const stat = (label, big, sub, run, led) => h('button', { class: 'bt st', onclick: run }, h('span', { class: 'k' }, label), h('b', { title: String(big) }, big), h('span', { class: 'sub' }, led ? h('i', { class: `led ${led}` }) : null, sub));
  const strip = h('div', { class: 'strip' });
  live(strip, ['state', 'engine'], () => {
    const s = S.state; const m = activeModel(); const e = s.engine || {};
    const sk = s.skills || []; const mcp = s.mcp || [];
    return [
      m ? stat('Model aktif', m.name, m.missing ? 'Berkas tidak ditemukan' : m.via === 'api' ? 'Online lewat API' : m.loaded ? 'Aktif di memori' : 'Dimuat saat dipakai', go('#/model'), m.missing ? 'warn' : m.loaded ? 'on' : '')
        : stat('Model aktif', 'Belum ada', 'Pasang model lokal', () => openAddModel({})),
      (m?.via === 'api' ? stat('Mesin', 'API', `${m.apiHost || 'server online'} · tidak memakai memori komputer`, go('#/pengaturan/mesin')) : stat('Mesin', m?.via === 'ollama' || (!m && e.kind === 'ollama') ? 'Ollama' : 'llama.cpp', `${e.nvidia ? 'NVIDIA' : 'CPU'} · ${e.disk != null ? bytes(e.disk) : '—'} kosong`, go('#/pengaturan/mesin'))),
      stat('Skill', sk.filter((x) => x.enabled).length, sk.length ? `aktif dari ${sk.length}` : 'Belum ada terpasang', go('#/ekstensi/skill')),
      stat('Server MCP', mcp.filter((x) => x.status === 'siap').length, mcp.length ? `siap dari ${mcp.length}` : 'Belum ada server', go('#/ekstensi/mcp')),
      stat('Izin', MODES.find((x) => x[0] === s.settings.permissionMode)?.[1] || '—', `${(s.settings.workspaces || []).length} folder dipercaya`, go('#/pengaturan/izin')),
    ];
  });

  // ---------- terbaru + unduhan/folder ----------
  const recent = box('recent');
  live(recent, ['chatlist', 'runmark'], () => {
    const items = [...S.chats].sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0)).slice(0, 5);
    const run = new Set([...S.running, ...(S.state.runs || []).map((r) => r.chatId)]);
    return [head('Percakapan terbaru'), items.length
      ? h('div', { class: 'rows' }, items.map((c) => h('button', { class: 'row', onclick: go(`#/c/${c.id}`) },
        run.has(c.id) || c.pending ? h('i', { class: 'dot' }) : icon('chat'), h('span', { class: 't' }, c.title || 'Tanpa judul'), h('span', { class: 'm' }, c.updatedAt ? ago(c.updatedAt) : ''))))
      : h('p', { class: 'none' }, 'Belum ada percakapan')];
  });
  const side = h('div', { class: 'stack' });
  live(side, ['state', 'job'], () => {
    const jobs = (S.state.jobs || []).filter((j) => RUNNING.includes(j.state));
    const ws = S.state.settings.workspaces || [];
    return [
      box('', head('Unduhan'), jobs.length
        ? h('div', { class: 'jobs' }, jobs.slice(0, 2).map((j) => { const p = jobProgress(j);
          return h('button', { class: 'job-m', onclick: go('#/model') }, h('b', {}, j.name), h('div', { class: `bar ${p == null && j.state !== 'paused' ? 'indet' : ''}` }, h('i', { style: { width: `${Math.round((p || 0) * 100)}%` } })),
            h('span', {}, j.state === 'downloading' ? `${Math.round((p || 0) * 100)}% · ${bytes(j.speed)}/dtk · ${eta(j.eta)}` : j.state === 'paused' ? 'Dijeda' : j.note || j.state)); }))
        : h('p', { class: 'none' }, 'Tidak ada unduhan berjalan')),
      box('', head('Folder kerja', h('button', { class: 'ic-btn', title: 'Atur folder', 'aria-label': 'Atur folder', onclick: go('#/pengaturan/izin') }, icon('chev'))),
        ws.length ? h('div', { class: 'rows' }, ws.slice(0, 3).map((w) => h('div', { class: 'row static', title: w }, icon('folder'), h('span', { class: 't' }, base(w)), h('span', { class: 'm mono' }, w.length > 28 ? `…${w.slice(-26)}` : w))))
          : h('p', { class: 'none' }, 'Belum ada folder dipercaya')),
    ];
  });

  main.replaceChildren(
    h('div', { class: 'topbar mini' }, h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu'))),
    h('div', { class: 'page' }, h('div', { class: 'home' }, hero, strip, h('div', { class: 'lower' }, recent, side))));
  setTimeout(() => ta.focus(), 60);
  return () => offs.forEach((f) => f());
}
