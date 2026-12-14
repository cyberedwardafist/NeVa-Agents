import { h, icon, toast, confirmBox, modal } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { get, post, del } from './api.js';
import { postGuarded } from './safety.js';
import { S, emit } from './store.js';
import { skillMode, setSkillMode } from './skillpick.js';
import { refresh } from './models.js';
import { repoTab, stopRepoPoll } from './repo.js';

let tab = 'skill';

export function mountExt(main, sub) {
  if (['skill', 'mcp', 'konektor', 'repo'].includes(sub)) tab = sub;
  const body = h('div');
  const tabs = h('div', { class: 'tabs' }, [['skill', 'Skill'], ['mcp', 'Server MCP'], ['konektor', 'Konektor'], ['repo', 'Repo']].map(([k, l]) => h('button', { class: tab === k ? 'on' : '', onclick: () => { location.hash = `#/ekstensi/${k}`; } }, l)));
  const root = h('div', { class: 'page' }, h('div', { class: 'page-in' }, h('h1', {}, 'Ekstensi'),
    h('p', { class: 'lead' }, 'Tambahkan kemampuan untuk NeVa: skill (instruksi kerja), server MCP (alat eksternal), konektor (aplikasi yang dihubungkan ke NeVa), dan repo (program orang lain yang dijalankan di ruang kerja terisolasi).'), tabs, body));
  main.replaceChildren(h('div', { class: 'topbar' }, h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')), h('h1', {}, '')), root);
  ({ skill: skillTab, mcp: mcpTab, konektor: connTab, repo: repoTab })[tab](body).catch((e) => body.replaceChildren(h('div', { class: 'callout err' }, e.message)));
  return () => { stopPoll(); stopRepoPoll(); };
}

// ---------- Skill: sumber populer + skill terpasang ----------
let skQ = ''; let skFilter = 'Semua';
const SK_OPEN_KEY = 'neva.skillOpen';
const skOpen = (() => { try { return JSON.parse(localStorage.getItem(SK_OPEN_KEY) || '{}'); } catch { return {}; } })();
const saveSkOpen = () => { try { localStorage.setItem(SK_OPEN_KEY, JSON.stringify(skOpen)); } catch {} };
const SK_AUTO_OPEN = 6; // grup dengan skill lebih banyak dari ini tertutup secara bawaan
const hueOf = (s) => { let x = 0; for (const c of String(s)) x = (x * 31 + c.charCodeAt(0)) >>> 0; return `hsl(${x % 360} 45% 46%)`; };
const srcLabel = (s) => (s === 'lokal' ? 'Lokal' : s.replace('__', ' / '));

/** Dialog pasang skill dari GitHub. done() setelah selesai. */
function openInstallSkill(done) {
  const url = h('input', { class: 'inp mono', placeholder: 'https://github.com/pemilik/repo', spellcheck: 'false' });
  const btn = h('button', { class: 'btn pri' }, 'Pasang');
  const m = modal(h('div', {}, h('h2', {}, 'Pasang skill dari GitHub'), h('p', { class: 'lead' }, 'NeVa mengunduh repo, mencari semua folder yang berisi SKILL.md, lalu memasangnya. Formatnya sama dengan skill Claude.'),
    h('div', { class: 'field' }, h('label', {}, 'Alamat repo'), url, h('span', { class: 'hl' }, 'Bisa juga menunjuk subfolder: github.com/pemilik/repo/tree/main/nama-folder')),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), btn)));
  const go = async () => {
    if (!url.value.trim()) return toast('Isi alamat repo dulu.', 'err');
    btn.disabled = true; btn.textContent = 'Mengunduh…';
    try {
      const r = await postGuarded('/api/skills/install', { url: url.value.trim() });
      if (!r) { btn.disabled = false; btn.textContent = 'Pasang'; return; } // dibatalkan di pemeriksaan keamanan
      m.close(); toast(`${r.count} skill terpasang dari ${srcLabel(r.source)}`, 'ok'); await refresh(); done(); }
    catch (e) { toast(e.message, 'err'); btn.disabled = false; btn.textContent = 'Pasang'; }
  };
  btn.onclick = go; url.addEventListener('keydown', (e) => e.key === 'Enter' && go());
  setTimeout(() => url.focus(), 30);
}

/** Dialog rincian satu skill: isi, berkas pendukung, hapus. */
async function openSkillDetail(sk, reload) {
  const body = h('div', { class: 'small muted' }, 'Memuat…');
  const m = modal(h('div', {}, h('div', { class: 'appmodal-h' }, h('div', { class: 'appav', style: { '--c': hueOf(sk.source) } }, initials(sk.name)), h('div', { style: { minWidth: 0 } }, h('h2', {}, sk.name), h('p', { class: 'lead', style: { margin: 0 } }, srcLabel(sk.source)))),
    h('p', { style: { margin: '14px 0 0' } }, sk.description || 'Tanpa deskripsi.'), h('div', { style: { marginTop: '14px' } }, body),
    h('div', { class: 'foot', style: { justifyContent: 'space-between' } }, h('button', { class: 'btn danger', onclick: async () => {
      if (!(await confirmBox(`Hapus skill ${sk.name}?`, 'Foldernya dihapus dari penyimpanan NeVa.'))) return;
      try { await post('/api/skills/remove', { id: sk.id }); m.close(); toast('Skill dihapus', 'ok'); await refresh(); reload(); } catch (e) { toast(e.message, 'err'); }
    } }, icon('trash'), 'Hapus skill'), h('button', { class: 'btn', onclick: () => m.close() }, 'Tutup'))));
  try {
    const r = await get(`/api/skills/read?id=${encodeURIComponent(sk.id)}`);
    body.replaceChildren(
      h('div', { class: 'small muted', style: { marginBottom: '6px' } }, 'Isi SKILL.md (dimuat model lewat use_skill saat dibutuhkan)'),
      h('pre', { class: 'skbody' }, r.body.trim().slice(0, 6000) + (r.body.length > 6000 ? '\n…(dipotong)' : '')),
      r.refs?.length ? h('div', { style: { marginTop: '12px' } }, h('div', { class: 'small muted', style: { marginBottom: '6px' } }, `${r.refs.length} berkas pendukung`), h('div', { style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } }, r.refs.slice(0, 14).map((f) => h('span', { class: 'tag mono' }, f.replace(/\\/g, '/').split(`/${sk.id}/`).pop())), r.refs.length > 14 ? h('span', { class: 'tag' }, `+${r.refs.length - 14}`) : null)) : null);
  } catch (e) { body.replaceChildren(h('div', { class: 'callout err' }, e.message)); }
}

async function skillTab(box) {
  let data = null;
  const grid = h('div');
  const q = h('input', { class: 'inp', type: 'search', placeholder: 'Cari skill…', value: skQ, oninput: (ev) => { skQ = ev.target.value; paint(); } });
  const chips = h('div', { class: 'apps-cats' });
  const sum = h('span', { class: 'small muted' });
  const paintChips = () => chips.replaceChildren(...['Semua', 'Aktif', 'Nonaktif'].map((c) => h('button', { class: `chip ${skFilter === c ? 'on' : ''}`, onclick: () => { skFilter = c; paintChips(); paint(); } }, c)), h('button', { class: 'chip', style: { marginLeft: 'auto' }, onclick: () => data && setAll(true) }, 'Buka semua'), h('button', { class: 'chip', onclick: () => data && setAll(false) }, 'Tutup semua'));
  function skillRow(s) {
    const open = () => openSkillDetail(s, load);
    return h('div', { class: `skrow ${s.enabled ? '' : 'off'}`, role: 'button', tabindex: 0, onclick: open, onkeydown: (e) => { if (e.key === 'Enter') open(); } },
      h('div', { class: 'appav sm', style: { '--c': hueOf(s.source) } }, initials(s.name)),
      h('div', { class: 'grow', style: { minWidth: 0 } }, h('b', {}, s.name), h('span', {}, s.description || 'Tanpa deskripsi')),
      h('span', { style: { flex: 'none', display: 'flex' }, onclick: (e) => e.stopPropagation() }, toggle(s.enabled, async (v) => { s.enabled = v; await post('/api/skills/toggle', { id: s.id, enabled: v }); paint(); })));
  }
  const isOpen = (src, n) => (skQ.trim() ? true : (src in skOpen ? !!skOpen[src] : n <= SK_AUTO_OPEN));
  const setAll = (v) => { for (const src of new Set(data.skills.map((x) => x.source))) skOpen[src] = v; saveSkOpen(); paint(); };
  function paint() {
    if (!data) return;
    const term = skQ.trim().toLowerCase();
    const all = data.skills;
    const shown = all.filter((s) => (skFilter === 'Semua' || (skFilter === 'Aktif') === s.enabled) && (!term || `${s.name} ${s.description} ${s.source}`.toLowerCase().includes(term)));
    sum.textContent = `${all.length} skill · ${all.filter((s) => s.enabled).length} aktif · ${new Set(all.map((s) => s.source)).size} sumber`;
    const by = new Map(); for (const s of shown) (by.get(s.source) || by.set(s.source, []).get(s.source)).push(s);
    grid.replaceChildren(
      all.length ? null : h('div', { class: 'empty' }, h('b', {}, 'Belum ada skill'), 'Tekan Pasang skill lalu tempel alamat repo GitHub. Skill aktif ditawarkan ke model, dan isinya dimuat saat tugas cocok.'),
      all.length && !shown.length ? h('div', { class: 'empty' }, h('b', {}, 'Tidak ada yang cocok'), 'Coba kata lain atau ubah filter.') : null,
      ...[...by].map(([src, list]) => {
        const total = all.filter((s) => s.source === src);
        const open = isOpen(src, total.length);
        const on = total.filter((s) => s.enabled).length;
        return h('div', { class: 'skgroup' },
          h('div', { class: 'skhead' },
            h('button', { class: 'skhead-t', 'aria-expanded': String(open), title: open ? 'Tutup' : 'Buka', onclick: () => { skOpen[src] = !open; saveSkOpen(); paint(); } },
              icon(open ? 'chevd' : 'chev'), h('b', {}, srcLabel(src)), h('span', { class: 'faint' }, `${total.length} skill`), h('span', { class: 'faint' }, `· ${on} aktif`)),
            src !== 'lokal' ? h('button', { class: 'btn sm danger', onclick: async () => { if (await confirmBox(`Hapus semua skill dari ${srcLabel(src)}?`, `${total.length} skill akan dihapus.`)) { await post('/api/skills/remove', { source: src }); await refresh(); load(); } } }, icon('trash'), 'Hapus sumber') : null),
          open ? h('div', { class: 'sgrid' }, list.map(skillRow)) : null);
      }));
  }
  async function load() {
    try {
      const { skills } = await get('/api/skills');
      data = { skills }; paint();
    } catch (err) { grid.replaceChildren(h('div', { class: 'callout err' }, err.message)); }
  }
  const modeRow = h('div', { class: 'skmode' });
  const paintMode = () => modeRow.replaceChildren(
    h('div', { class: 'grow' }, h('b', {}, 'Cara skill dipakai'), h('span', { class: 'small muted' }, skillMode() === 'tanya'
      ? 'Tanya dulu: NeVa menyarankan skill yang cocok, kamu memilih (boleh lebih dari satu atau semua saran) dan boleh menambah skill lain.'
      : 'Otomatis: NeVa memuat skill yang cocok sendiri. Kamu tetap bisa menyematkan skill ke pesan dengan mengetik / di kotak chat.')),
    h('div', { class: 'seg' }, [['otomatis', 'Otomatis'], ['tanya', 'Tanya dulu']].map(([k, l]) => h('button', { class: `chip ${skillMode() === k ? 'on' : ''}`, onclick: async () => { if (skillMode() === k) return; try { await setSkillMode(k); } catch (e) { toast(e.message, 'err'); } paintMode(); } }, l))));
  paintMode();
  box.replaceChildren(modeRow, h('div', { class: 'apps-bar' }, q, sum, h('span', { class: 'grow' }), h('button', { class: 'btn pri', onclick: () => openInstallSkill(load) }, icon('plus'), 'Pasang skill')), chips, grid);
  paintChips();
  await load();
}

export const toggle = (on, fn) => { const i = h('input', { type: 'checkbox', checked: !!on, onchange: (e) => fn(e.target.checked) }); return h('label', { class: 'switch' }, i, h('i')); };

// ---------- MCP: jalankan di laptop ini atau laptop 2 (LAN) ----------
const RUN_ON_WARN = 'Server yang membaca/menulis berkas di laptop utama (mis. filesystem, Cursor, Blender) tidak cocok dijalankan di laptop 2.';
const getLan = () => get('/api/lan').catch(() => null);
/** Laptop 2 bisa dipilih hanya bila terhubung, mendukung MCP, dan sakelar MCP tidak dimatikan. */
const helperMcpOk = (lan) => !!(lan && lan.helper && lan.helper.mcp === true && lan.mcp !== false);
const helperMcpWhy = (lan) => (!lan?.paired ? 'Sambungkan laptop 2 dulu di Pengaturan.' : !lan.helper ? 'Laptop 2 tidak terhubung.'
  : lan.helper.mcp !== true ? 'NeVa di laptop 2 belum mendukung MCP jarak jauh (perbarui ke 2.5.0).' : lan.mcp === false ? 'Sakelar MCP untuk laptop 2 sedang dimatikan.' : '');
const builtinLocal = (cfg) => (cfg.args || []).includes('--mcp-cursor');

function runOnSelect(value, lan) {
  const sel = h('select', { class: 'inp' }, h('option', { value: 'local' }, 'Laptop ini'), h('option', { value: 'helper', disabled: !helperMcpOk(lan) && value !== 'helper' }, 'Laptop 2 (LAN)'));
  sel.value = value === 'helper' ? 'helper' : 'local';
  return sel;
}

/** Pilihan "Jalankan di" pada baris server. null bila tidak relevan (server URL/bawaan, atau LAN tidak dipakai). */
function rowRunOn(s, lan, done) {
  if (s.config.url || builtinLocal(s.config) || !(lan?.paired || s.runOn === 'helper')) return null;
  const sel = runOnSelect(s.runOn, lan);
  Object.assign(sel.style, { width: 'auto', flex: 'none' });
  sel.title = `Jalankan di. ${helperMcpOk(lan) ? RUN_ON_WARN : helperMcpWhy(lan)}`;
  sel.setAttribute('aria-label', `Jalankan ${s.name} di`);
  sel.onchange = async () => {
    sel.disabled = true;
    // Hanya nama + pilihan yang dikirim; env/token tetap tersimpan di laptop ini.
    try { if (await postGuarded('/api/mcp', { config: { name: s.name, runOn: sel.value } })) toast(`${s.name}: ${sel.value === 'helper' ? 'dijalankan di laptop 2' : 'dijalankan di laptop ini'}`, 'ok'); }
    catch (e) { toast(e.message, 'err'); }
    done();
  };
  return sel;
}

let lastLan = null;
async function mcpTab(box, fresh) {
  const lan = fresh || lastLan;
  const servers = await get('/api/mcp');
  const reload = () => setTimeout(() => mcpTab(box), 600);
  // Status LAN bisa butuh beberapa detik (ping laptop 2): daftar tampil dulu, pilihan menyusul.
  if (!fresh) getLan().then((l) => { const was = lastLan?.paired; lastLan = l; if (l && (l.paired || was) && tab === 'mcp' && box.isConnected) mcpTab(box, l); });
  box.replaceChildren(
    h('div', { class: 'apps-bar' }, h('span', { class: 'small muted' }, `${servers.length} server · ${servers.filter((s) => s.status === 'siap').length} tersambung`), h('span', { class: 'grow' }),
      h('button', { class: 'btn pri', onclick: () => openAddCustom(reload) }, icon('plus'), 'Tambah server')),
    servers.length ? h('div', { class: 'list' }, servers.map((s) => h('div', { class: 'li' },
      h('span', { class: `adot ${STATUS[s.status]?.[0] || ''}` }),
      h('div', { class: 'grow' }, h('b', {}, s.name), s.runOn === 'helper' && s.remote ? h('span', { class: 'tag', style: { marginLeft: '8px' } }, 'di laptop 2') : null, h('span', { class: 'wrap' }, s.error ? `Galat: ${s.error}` : `${s.status} · ${s.tools.length} alat${s.tools.length ? ': ' + s.tools.slice(0, 5).map((t) => t.name).join(', ') + (s.tools.length > 5 ? '…' : '') : ''}`), h('span', {}, s.config.url || `${s.config.command} ${(s.config.args || []).join(' ')}`)),
      rowRunOn(s, lan, () => setTimeout(() => mcpTab(box), 400)),
      h('button', { class: 'ic-btn', title: 'Sambung ulang', onclick: async () => { await post(`/api/mcp/${s.name}/restart`); mcpTab(box); } }, icon('refresh')),
      toggle(s.status !== 'mati', async (v) => { await post(`/api/mcp/${s.name}/toggle`, { disabled: !v }); setTimeout(() => mcpTab(box), 400); }),
      h('button', { class: 'ic-btn', title: 'Hapus', onclick: async () => { if (await confirmBox(`Hapus server ${s.name}?`, 'Konfigurasinya dihapus.')) { await del(`/api/mcp/${s.name}`); mcpTab(box); } } }, icon('trash')))))
      : h('div', { class: 'empty' }, h('b', {}, 'Belum ada server MCP'), 'Tekan Tambah server lalu isi perintah, alamat URL, atau tempel konfigurasi JSON. Untuk aplikasi populer (GitHub, Notion, Cursor, dll.) pakai tab Konektor.'));
}

// ---------- Konektor: galeri aplikasi yang bisa dihubungkan ----------
let appQ = ''; let appCat = 'Semua'; let pollT = null;
const stopPoll = () => { clearTimeout(pollT); pollT = null; };
const initials = (n) => String(n).replace(/[^\p{L}\p{N} ]/gu, '').trim().split(/\s+/).slice(0, 2).map((w) => w[0]).join('').toUpperCase() || '?';
const STATUS = { siap: ['ok', 'Terhubung'], menyambung: ['busy', 'Menyambung…'], galat: ['err', 'Galat'], mati: ['', 'Dimatikan'], terputus: ['err', 'Terputus'], berhenti: ['', 'Berhenti'] };

function splitArgs(s) { return [...String(s).matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)].map((m) => m[1] ?? m[2] ?? m[3]); }
function parseKV(text, sep) { const o = {}; for (const line of String(text).split('\n')) { const i = line.indexOf(sep); if (i > 0 && line.trim()) o[line.slice(0, i).trim()] = line.slice(i + 1).trim(); } return o; }

/** Dialog hubungkan/perbarui satu aplikasi dari katalog. done() dipanggil setelah tersimpan. */
export function openConnect(app, done) {
  const cur = S.state.settings.connectors?.[app.id] || {};
  const inputs = {};
  const fields = (app.fields || []).map((f) => {
    const preset = f.default === '@workspace' ? S.state.settings.workspaces?.[0] : f.default;
    const val = app.kind === 'builtin' && !f.secret ? (cur[f.key] ?? preset ?? '') : (preset ?? '');
    inputs[f.key] = h('input', { class: 'inp', type: f.secret ? 'password' : 'text', value: val, placeholder: f.secret && app.kind === 'builtin' && cur[f.key] ? 'tersimpan — kosongkan bila tidak diubah' : (f.placeholder || ''), autocomplete: 'off', spellcheck: 'false' });
    return h('div', { class: 'field' }, h('label', {}, f.label, f.optional ? h('span', { class: 'faint', style: { fontWeight: 400 } }, ' (opsional)') : null), inputs[f.key], f.hint ? h('span', { class: 'hl' }, f.hint) : null);
  });
  const btn = h('button', { class: 'btn pri' }, app.kind === 'mcp' ? 'Hubungkan' : 'Simpan & aktifkan');
  const m = modal(h('div', {}, h('div', { class: 'appmodal-h' }, h('div', { class: 'appav', style: { '--c': app.color } }, initials(app.name)), h('div', {}, h('h2', {}, app.name), h('p', { class: 'lead', style: { margin: 0 } }, app.desc))),
    app.help ? h('div', { class: 'callout', style: { marginTop: '14px' } }, app.help) : null,
    fields.length ? h('div', { style: { marginTop: '16px' } }, fields) : h('p', { class: 'small muted', style: { marginTop: '14px' } }, 'Tidak ada yang perlu diisi. Tekan Hubungkan.'),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), btn)));
  btn.onclick = async () => {
    const values = Object.fromEntries(Object.entries(inputs).map(([k, i]) => [k, i.value]));
    btn.disabled = true; btn.textContent = 'Menghubungkan…';
    try {
      if (!(await postGuarded(`/api/apps/${app.id}/connect`, { values }))) { btn.disabled = false; btn.textContent = app.kind === 'mcp' ? 'Hubungkan' : 'Simpan & aktifkan'; return; } // dibatalkan di pemeriksaan keamanan
      m.close(); toast(`${app.name} dihubungkan`, 'ok'); await refresh(); done?.();
    }
    catch (e) { toast(e.message, 'err'); btn.disabled = false; btn.textContent = app.kind === 'mcp' ? 'Hubungkan' : 'Simpan & aktifkan'; }
  };
  setTimeout(() => Object.values(inputs)[0]?.focus(), 30);
}

/** Dialog kelola aplikasi yang sudah terhubung. e = { app?, server?, builtinOn? } */
function openManage(e, reload) {
  const app = e.app; const s = e.server;
  const name = app?.name || s.name;
  const [, label] = s ? (STATUS[s.status] || ['', s.status]) : [0, 'Aktif'];
  const act = (fn, msg) => async () => { try { await fn(); if (msg) toast(msg, 'ok'); m.close(); await refresh(); reload(); } catch (err) { toast(err.message, 'err'); } };
  const tools = s?.tools || [];
  const acts = [];
  if (s) {
    acts.push(h('button', { class: 'btn', onclick: act(() => post(`/api/mcp/${s.name}/restart`), 'Menyambung ulang') }, icon('refresh'), 'Sambung ulang'));
    acts.push(h('button', { class: 'btn', onclick: act(() => post(`/api/mcp/${s.name}/toggle`, { disabled: s.status !== 'mati' }), s.status === 'mati' ? 'Dinyalakan' : 'Dimatikan') }, s.status === 'mati' ? 'Nyalakan' : 'Matikan'));
  }
  if (app && (app.fields || []).length) acts.push(h('button', { class: 'btn', onclick: () => { m.close(); openConnect(app, reload); } }, 'Ubah pengaturan'));
  acts.push(h('button', { class: 'btn danger', onclick: async () => {
    if (!(await confirmBox(`Putuskan ${name}?`, app?.kind === 'builtin' ? 'Konektor dinonaktifkan; isian pengaturan tetap tersimpan.' : 'Konfigurasinya dihapus dan alatnya tidak lagi tersedia untuk NeVa.', 'Putuskan'))) return;
    await act(() => (app ? post(`/api/apps/${app.id}/disconnect`) : del(`/api/mcp/${s.name}`)), `${name} diputus`)();
  } }, icon('trash'), 'Putuskan'));
  const m = modal(h('div', {}, h('div', { class: 'appmodal-h' }, h('div', { class: 'appav', style: { '--c': app?.color || '#64748b' } }, initials(name)), h('div', {}, h('h2', {}, name), h('p', { class: 'lead', style: { margin: 0 } }, app?.desc || 'Aplikasi kustom (server MCP).'))),
    h('div', { class: 'card', style: { marginTop: '16px' } },
      h('div', { class: 'inline', style: { margin: 0 } }, h('span', { class: `adot ${s ? (STATUS[s.status]?.[0] || '') : 'ok'}` }), h('b', {}, label)),
      s?.error ? h('div', { class: 'callout err' }, s.error) : null,
      s ? h('div', { class: 'small mono faint', style: { marginTop: '8px', wordBreak: 'break-all' } }, s.config.url || `${s.config.command} ${(s.config.args || []).join(' ')}`) : null,
      tools.length ? h('div', { style: { marginTop: '10px' } }, h('div', { class: 'small muted', style: { marginBottom: '6px' } }, `${tools.length} alat tersedia untuk NeVa`), h('div', { class: 'facts', style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } }, tools.slice(0, 16).map((t) => h('span', { class: 'tag', title: t.description }, t.name)), tools.length > 16 ? h('span', { class: 'tag' }, `+${tools.length - 16}`) : null)) : null),
    h('div', { class: 'foot', style: { justifyContent: 'space-between', flexWrap: 'wrap' } }, h('div', { class: 'inline', style: { margin: 0, flexWrap: 'wrap' } }, acts), h('button', { class: 'btn', onclick: () => m.close() }, 'Tutup'))));
}

/** Dialog tambah aplikasi kustom (server MCP apa pun). */
function openAddCustom(reload) {
  let mode = 'cmd';
  const name = h('input', { class: 'inp', placeholder: 'mis. aplikasi-saya', spellcheck: 'false' });
  const cmd = h('input', { class: 'inp mono', placeholder: 'npx', spellcheck: 'false' });
  const args = h('input', { class: 'inp mono', placeholder: '-y nama-paket-mcp --opsi "nilai dengan spasi"', spellcheck: 'false' });
  const env = h('textarea', { class: 'inp', rows: 3, placeholder: 'API_KEY=isi-di-sini\nOPSI_LAIN=nilai', spellcheck: 'false' });
  const url = h('input', { class: 'inp mono', placeholder: 'https://contoh.com/mcp', spellcheck: 'false' });
  const hdr = h('textarea', { class: 'inp', rows: 2, placeholder: 'Authorization: Bearer isi-token', spellcheck: 'false' });
  const json = h('textarea', { class: 'inp', rows: 9, placeholder: '{\n  "mcpServers": {\n    "nama": { "command": "npx", "args": ["-y", "paket-mcp"] }\n  }\n}', spellcheck: 'false' });
  const f = (label, el, hint) => h('div', { class: 'field' }, h('label', {}, label), el, hint ? h('span', { class: 'hl' }, hint) : null);
  const runOn = runOnSelect('local', null);
  const runOnWhy = h('span', { class: 'hl' }, 'Memeriksa laptop 2…');
  const runOnField = h('div', { class: 'field' }, h('label', {}, 'Jalankan di'), runOn, h('span', { class: 'hl' }, RUN_ON_WARN), runOnWhy);
  getLan().then((lan) => {
    runOn.options[1].disabled = !helperMcpOk(lan);
    runOnWhy.textContent = helperMcpWhy(lan);
  });
  const panes = { cmd: h('div', {}, f('Nama', name), f('Perintah', cmd, 'Program yang menjalankan server, mis. npx, uvx, node, python.'), f('Argumen', args), f('Variabel lingkungan', env, 'Satu per baris: NAMA=nilai. Dipakai untuk API key/token.'), runOnField),
    url: h('div', {}, f('Nama', name.cloneNode(true)), f('Alamat server (URL)', url), f('Header', hdr, 'Satu per baris: Nama: nilai. Dipakai untuk token.')), json: h('div', {}, f('Konfigurasi JSON', json, 'Format sama dengan Claude Desktop / Cursor (mcpServers). Bisa beberapa aplikasi sekaligus.')) };
  const nameUrl = panes.url.querySelector('input');
  const seg = h('div', { class: 'tabs', style: { margin: '14px 0' } }, [['cmd', 'Program lokal'], ['url', 'Alamat URL'], ['json', 'Tempel JSON']].map(([k, l]) => h('button', { class: k === mode ? 'on' : '', onclick: (ev) => { mode = k; seg.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === ev.currentTarget)); for (const [pk, p] of Object.entries(panes)) p.style.display = pk === k ? '' : 'none'; } }, l)));
  for (const [k, p] of Object.entries(panes)) p.style.display = k === 'cmd' ? '' : 'none';
  const go = h('button', { class: 'btn pri' }, 'Tambahkan');
  const m = modal(h('div', {}, h('h2', {}, 'Tambah aplikasi'), h('p', { class: 'lead' }, 'Hubungkan aplikasi atau layanan apa pun yang punya server MCP. Alatnya otomatis tersedia untuk NeVa.'), seg, panes.cmd, panes.url, panes.json,
    h('p', { class: 'small muted' }, 'Mencari server lain? Daftar server MCP komunitas: ', h('a', { href: 'https://github.com/modelcontextprotocol/servers', target: '_blank', rel: 'noopener' }, 'github.com/modelcontextprotocol/servers')),
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), go)));
  go.onclick = async () => {
    try {
      let config;
      if (mode === 'json') { try { config = JSON.parse(json.value); } catch (e) { throw new Error('JSON tidak valid: ' + e.message); } }
      else {
        const nm = (mode === 'cmd' ? name : nameUrl).value.trim();
        if (!nm) throw new Error('Isi nama aplikasi.');
        if (mode === 'cmd') { if (!cmd.value.trim()) throw new Error('Isi perintah.'); config = { mcpServers: { [nm]: { command: cmd.value.trim(), args: splitArgs(args.value), env: parseKV(env.value, '='), runOn: runOn.value } } }; }
        else { if (!url.value.trim()) throw new Error('Isi alamat URL.'); config = { mcpServers: { [nm]: { url: url.value.trim(), headers: parseKV(hdr.value, ':') } } }; }
      }
      go.disabled = true; go.textContent = 'Menambahkan…';
      const r = await postGuarded('/api/mcp', { config });
      if (!r) { go.disabled = false; go.textContent = 'Tambahkan'; return; } // dibatalkan di pemeriksaan keamanan
      m.close(); toast(`Ditambahkan: ${r.added.join(', ')}`, 'ok'); await refresh(); reload();
    } catch (e) { toast(e.message, 'err'); go.disabled = false; go.textContent = 'Tambahkan'; }
  };
}

function appCard(e, reload) {
  const a = e.app; const s = e.server;
  const name = a?.name || s.name;
  const on = !!(s || e.builtinOn);
  const [tone, label] = s ? (STATUS[s.status] || ['', s.status]) : e.builtinOn ? ['ok', 'Aktif'] : [null, null];
  const sub = a?.cat || 'Kustom';
  return h('button', { class: 'appcard', onclick: () => (on ? openManage(e, reload) : openConnect(a, reload)) },
    h('div', { class: 'top' }, h('div', { class: 'appav', style: { '--c': a?.color || '#64748b' } }, initials(name)), h('div', { style: { minWidth: 0 } }, h('b', {}, name), h('div', { class: 'sub' }, sub))),
    h('p', {}, a?.desc || (s.config.url || `${s.config.command} ${(s.config.args || []).join(' ')}`)),
    on ? h('div', { class: 'st' }, h('span', { class: `adot ${tone}` }), label, s?.status === 'siap' ? h('span', { class: 'faint' }, `· ${s.tools.length} alat`) : null, h('span', { class: 'faint', style: { marginLeft: 'auto' } }, 'Kelola'))
      : h('div', { class: 'st' }, h('span', { class: 'btn sm pri' }, icon('plus'), 'Hubungkan')));
}

async function connTab(box) {
  stopPoll();
  let data = null;
  const grid = h('div');
  const q = h('input', { class: 'inp', type: 'search', placeholder: 'Cari aplikasi…', value: appQ, oninput: (ev) => { appQ = ev.target.value; paint(); } });
  const cats = h('div', { class: 'apps-cats' });
  const sum = h('span', { class: 'small muted' });
  const paintCats = () => cats.replaceChildren(...['Semua', ...(data?.categories || [])].map((c) => h('button', { class: `chip ${appCat === c ? 'on' : ''}`, onclick: () => { appCat = c; paintCats(); paint(); } }, c)));
  function entries() {
    const conn = S.state.settings.connectors || {};
    const list = data.apps.map((a) => ({ app: a, server: a.kind === 'mcp' ? data.servers.find((s) => s.name === a.id) : null, builtinOn: a.kind === 'builtin' && !!conn[a.id]?.enabled }));
    const known = new Set(data.apps.map((a) => a.id));
    for (const s of data.servers) if (!known.has(s.name)) list.push({ app: null, server: s });
    return list;
  }
  function paint() {
    if (!data) return;
    const term = appQ.trim().toLowerCase();
    const all = entries();
    const match = (e) => (appCat === 'Semua' || (e.app?.cat || 'Kustom') === appCat) && (!term || `${e.app?.name || e.server.name} ${e.app?.desc || ''} ${e.app?.cat || ''}`.toLowerCase().includes(term));
    const shown = all.filter(match);
    const on = shown.filter((e) => e.server || e.builtinOn); const off = shown.filter((e) => !(e.server || e.builtinOn));
    sum.textContent = `${all.filter((e) => e.server || e.builtinOn).length} terhubung · ${data.apps.length} tersedia`;
    const add = h('button', { class: 'appcard add', onclick: () => openAddCustom(load) }, icon('plus'), h('b', {}, 'Tambah aplikasi lain'), h('span', { class: 'small' }, 'Server MCP apa pun: program lokal, URL, atau JSON'));
    grid.replaceChildren(
      on.length ? h('div', {}, h('div', { class: 'apps-h' }, `TERHUBUNG (${on.length})`), h('div', { class: 'agrid' }, on.map((e) => appCard(e, load)))) : null,
      off.length ? h('div', {}, h('div', { class: 'apps-h' }, on.length ? 'TERSEDIA' : `TERSEDIA (${off.length})`), h('div', { class: 'agrid' }, off.map((e) => appCard(e, load)))) : null,
      !shown.length ? h('div', { class: 'empty' }, h('b', {}, 'Tidak ada yang cocok'), 'Coba kata lain, atau tambahkan aplikasi sendiri.') : null,
      h('div', { class: 'apps-h' }, 'LAINNYA'), h('div', { class: 'agrid' }, add));
  }
  async function load() {
    stopPoll();
    try {
      const [cat, servers] = await Promise.all([get('/api/catalog'), get('/api/mcp')]);
      if (!Array.isArray(cat?.apps)) throw new Error('Server NeVa masih berjalan dengan versi lama (belum punya daftar aplikasi). Tutup NeVa sepenuhnya (jendela dan proses server-nya), lalu jalankan lagi lewat Mulai-NeVa.bat atau mulai-neva.sh.');
      data = { apps: cat.apps, categories: cat.categories || [], servers };
      paintCats(); paint();
      if (servers.some((s) => s.status === 'menyambung')) pollT = setTimeout(() => { if (box.isConnected) load(); }, 1200);
    } catch (err) { grid.replaceChildren(h('div', { class: 'callout err' }, err.message)); }
  }
  box.replaceChildren(h('div', { class: 'apps-bar' }, q, sum, h('span', { class: 'grow' }), h('button', { class: 'btn pri', onclick: () => openAddCustom(load) }, icon('plus'), 'Tambah aplikasi')), cats, grid);
  await load();
}
void emit;
