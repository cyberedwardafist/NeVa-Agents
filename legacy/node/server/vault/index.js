// Vault Obsidian: semua percakapan, memori, sumber web, berkas yang disentuh, dan pengetahuan ditulis sebagai catatan Markdown
// di satu folder yang bisa dibuka langsung di Obsidian. Dari catatan-catatan itu dibangun graf (tautan [[wiki]], tag, folder)
// yang ditampilkan sebagai neuron 3D di halaman Pengetahuan, dan digabung dengan graf graphify bila ada.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { DIRS, atomicWrite } from '../config.js';
import { getModel } from '../models/registry.js';

export const FOLDERS = { chat: 'Percakapan', mem: 'Memori', src: 'Sumber', file: 'Berkas', model: 'Model', know: 'Pengetahuan' };
export const TYPES = {
  Percakapan: { key: 'percakapan', label: 'Percakapan', color: '#5EC4B6' },
  Memori: { key: 'memori', label: 'Memori', color: '#F2B84B' },
  Sumber: { key: 'sumber', label: 'Sumber web', color: '#6AA9FF' },
  Berkas: { key: 'berkas', label: 'Berkas', color: '#B68CFF' },
  Model: { key: 'model', label: 'Model', color: '#FF7A90' },
  Pengetahuan: { key: 'pengetahuan', label: 'Pengetahuan', color: '#7BE495' },
};
/** Peta jenis → warna/label, berkunci `key` (dipakai tampilan neuron). */
export const typeMap = () => Object.fromEntries([...Object.values(TYPES), ...Object.values(EXTRA_TYPES)].map((t) => [t.key, t]));
export const EXTRA_TYPES = { konsep: { key: 'konsep', label: 'Konsep (graphify)', color: '#FFFFFF' }, lain: { key: 'lain', label: 'Catatan lain', color: '#9AA5B1' }, hub: { key: 'hub', label: 'Pusat', color: '#E8F1F8' }, tag: { key: 'tag', label: 'Tag', color: '#8FA3B5' }, hilang: { key: 'hilang', label: 'Tautan belum ada', color: '#566070' } };

const vault = () => DIRS.vault;
const safeName = (s, max = 60) => String(s || '').replace(/[\\/:*?"<>|#^\[\]\r\n\t]+/g, ' ').replace(/\s+/g, ' ').trim().slice(0, max).replace(/[. ]+$/, '') || 'tanpa-judul';
const yml = (v) => (Array.isArray(v) ? `[${v.map((x) => JSON.stringify(String(x))).join(', ')}]` : typeof v === 'number' || typeof v === 'boolean' ? String(v) : JSON.stringify(String(v ?? '')));
const fm = (obj) => `---\n${Object.entries(obj).filter(([, v]) => v != null && v !== '').map(([k, v]) => `${k}: ${yml(v)}`).join('\n')}\n---\n`;
const hex = (c) => parseInt(c.slice(1), 16);
const rel = (abs) => path.relative(vault(), abs).split(path.sep).join('/');
const insideVault = (abs) => { const r = path.relative(vault(), path.resolve(abs)); return !!r && !r.startsWith('..') && !path.isAbsolute(r); };
const write = (abs, text) => { atomicWrite(abs, text); };
const writeOnce = (abs, text) => { if (!fs.existsSync(abs)) { fs.mkdirSync(path.dirname(abs), { recursive: true }); fs.writeFileSync(abs, text); return true; } return false; };

export function initVault() {
  const v = vault(); if (!v) return;
  for (const f of Object.values(FOLDERS)) fs.mkdirSync(path.join(v, f), { recursive: true });
  const ob = path.join(v, '.obsidian');
  fs.mkdirSync(ob, { recursive: true });
  writeOnce(path.join(ob, 'app.json'), JSON.stringify({ alwaysUpdateLinks: true, newFileLocation: 'folder', newFileFolderPath: FOLDERS.know, showFrontmatter: true }, null, 2));
  writeOnce(path.join(ob, 'graph.json'), JSON.stringify({
    'collapse-filter': false, search: '', showTags: false, showAttachments: false, hideUnresolved: false, showOrphans: true,
    'collapse-color-groups': false,
    colorGroups: Object.entries(TYPES).map(([folder, t]) => ({ query: `path:${folder}`, color: { a: 1, rgb: hex(t.color) } })),
    'collapse-display': false, showArrow: false, textFadeMultiplier: -0.5, nodeSizeMultiplier: 1.1, lineSizeMultiplier: 0.8,
    'collapse-forces': false, centerStrength: 0.4, repelStrength: 12, linkStrength: 1, linkDistance: 220, scale: 0.9, close: false,
  }, null, 2));
  writeOnce(path.join(v, '.graphifyignore'), '.obsidian/\n.neva/\nPengetahuan/GRAPH_REPORT.md\n');
  writeOnce(path.join(v, 'NeVa.md'), `${fm({ tags: ['neva', 'beranda'] })}# Vault NeVa Agents

Folder ini ditulis otomatis oleh NeVa Agents dan bisa dibuka langsung sebagai vault di Obsidian (*Open folder as vault*).
Tampilan graf Obsidian sudah diwarnai per jenis catatan. Di NeVa, halaman **Pengetahuan** menampilkan graf yang sama sebagai neuron 3D.

| Folder | Isi |
|---|---|
| \`${FOLDERS.chat}/\` | satu catatan per percakapan (pesan, hasil alat, tautan ke sumber dan berkas) |
| \`${FOLDERS.mem}/\` | memori bersama tentang pengguna (dipakai di semua percakapan) |
| \`${FOLDERS.src}/\` | halaman web dan hasil pencarian yang dibaca agen |
| \`${FOLDERS.file}/\` | satu catatan per berkas yang dibaca atau diubah agen |
| \`${FOLDERS.model}/\` | model yang dipakai menjawab |
| \`${FOLDERS.know}/\` | pengetahuan yang disimpan agen (\`note_save\`) dan laporan graphify |

Catatan percakapan ditulis ulang tiap kali percakapan berubah. Tulis catatanmu sendiri di folder lain atau di \`${FOLDERS.know}/\`; NeVa tidak menimpanya.
`);
  // pindahkan memori lama (<root>/memory) ke vault/Memori sekali saja
  try {
    const old = path.join(DIRS.home, 'memory');
    if (path.resolve(old) !== path.resolve(DIRS.memory) && fs.existsSync(old)) {
      fs.mkdirSync(DIRS.memory, { recursive: true });
      for (const n of fs.readdirSync(old).filter((x) => x.endsWith('.md'))) { const to = path.join(DIRS.memory, n); if (!fs.existsSync(to)) fs.renameSync(path.join(old, n), to); }
      try { fs.rmdirSync(old); } catch {}
    }
  } catch {}
}

// ---------- catatan percakapan ----------
const chatIndex = new Map(); // chatId -> nama berkas relatif
let indexed = null;
function indexChats() {
  if (indexed === vault()) return;
  chatIndex.clear(); indexed = vault();
  try { for (const n of fs.readdirSync(path.join(vault(), FOLDERS.chat))) { const m = /\((c_[a-f0-9]+)\)\.md$/.exec(n); if (m) chatIndex.set(m[1], n); } } catch {}
}
const dateOf = (ts) => new Date(ts).toISOString().slice(0, 10);
const timeOf = (ts) => new Date(ts).toLocaleTimeString('id-ID', { hour: '2-digit', minute: '2-digit' });
const callout = (kind, title, body, folded = true) => `> [!${kind}]${folded ? '-' : ''} ${title}\n${String(body).split('\n').map((l) => `> ${l}`).join('\n')}\n`;
const clip = (s, n) => { s = String(s ?? ''); return s.length > n ? `${s.slice(0, n)}\n… (dipotong, ${s.length} karakter)` : s; };
const host = (u) => { try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return 'web'; } };
const fileNote = (p) => `${safeName(path.basename(p), 40)} (${crypto.createHash('md5').update(path.resolve(p).toLowerCase()).digest('hex').slice(0, 4)})`;

/** Kumpulkan tautan + buat catatan pendukung (berkas, sumber, model, memori) dari isi percakapan. */
function collect(chat) {
  const links = { file: new Set(), src: new Set(), mem: new Set(), model: new Set() };
  const make = (folder, name, content) => { writeOnce(path.join(vault(), folder, `${name}.md`), content); };
  for (const m of chat.messages) {
    if (m.role !== 'assistant') continue;
    if (m.model) { const mo = getModel(m.model); const nm = safeName(mo?.name || m.model, 50); links.model.add(nm); make(FOLDERS.model, nm, `${fm({ tags: ['neva', 'model'], model_id: m.model, sumber: mo?.source, kuantisasi: mo?.quant })}# ${mo?.name || m.model}\n\nModel yang dipakai NeVa menjawab. Lihat tautan balik (*backlinks*) untuk percakapan yang memakainya.\n`); }
    for (const c of m.toolCalls || []) {
      let a = c.args; if (typeof a === 'string') { try { a = JSON.parse(a); } catch { a = {}; } } a = a || {};
      const res = c.result?.text || '';
      if (['read_file', 'write_file', 'edit_file'].includes(c.name) && a.path && !insideVault(path.resolve(chat.cwd || '.', a.path))) {
        const abs = path.resolve(chat.cwd || '.', String(a.path)); const nm = fileNote(abs); links.file.add(nm);
        make(FOLDERS.file, nm, `${fm({ tags: ['neva', 'berkas'], path: abs, pertama_disentuh: new Date().toISOString() })}# ${path.basename(abs)}\n\n\`${abs}\`\n\nBerkas ini dibaca atau diubah agen NeVa. Lihat tautan balik untuk percakapan terkait.\n`);
      } else if (c.name === 'web_fetch' && a.url) {
        const nm = safeName(`${host(a.url)} ${new URL(a.url, 'http://x').pathname.split('/').filter(Boolean).slice(-2).join(' ')}`, 70); links.src.add(nm);
        make(FOLDERS.src, nm, `${fm({ tags: ['neva', 'sumber'], url: a.url, diambil: new Date().toISOString() })}# ${nm}\n\n<${a.url}>\n\n## Cuplikan\n\n${clip(res, 3500)}\n`);
      } else if (c.name === 'web_search' && a.query) {
        const nm = safeName(`Pencarian ${a.query}`, 70); links.src.add(nm);
        make(FOLDERS.src, nm, `${fm({ tags: ['neva', 'sumber', 'pencarian'], kueri: a.query, dicari: new Date().toISOString() })}# ${nm}\n\n${clip(res, 3500)}\n`);
      } else if (c.name === 'memory_save') {
        const t = safeName(String(a.topic || 'umum').toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-|-$/g, '') || 'umum'); links.mem.add(t);
      }
    }
  }
  return links;
}

export function renderChat(chat) {
  const links = collect(chat);
  const body = [];
  for (const m of chat.messages) {
    if (m.role === 'user') {
      body.push(callout('question', `Kamu · ${timeOf(m.ts)}`, `${m.content || '(gambar)'}${m.images?.length ? `\n\n(${m.images.length} gambar terlampir)` : ''}`, false));
    } else if (m.role === 'assistant') {
      const head = `**NeVa** · ${timeOf(m.ts)}${m.model ? ` · ${getModel(m.model)?.name || m.model}` : ''}`;
      let s = `${head}\n\n${(m.content || '').trim() || (m.error ? `*(galat: ${m.error})*` : '')}\n`;
      for (const c of m.toolCalls || []) {
        const icon = c.status === 'done' ? 'success' : c.status === 'denied' ? 'warning' : 'failure';
        const args = typeof c.args === 'string' ? c.args : JSON.stringify(c.args || {});
        s += `\n${callout(icon === 'success' ? 'abstract' : icon, `\`${c.name}\`${c.desc ? ` · ${String(c.desc).replace(/\n/g, ' ').slice(0, 90)}` : ''}`, `Argumen: \`${clip(args, 240).replace(/`/g, "'").replace(/\n/g, ' ')}\`\n\n\`\`\`\n${clip(c.result?.text || '(tanpa hasil)', 700)}\n\`\`\``)}`;
      }
      body.push(s);
    }
  }
  const related = [];
  const add = (label, folder, set) => { if (set.size) related.push(`- **${label}:** ${[...set].map((n) => `[[${folder}/${n}]]`).join(' · ')}`); };
  add('Model', FOLDERS.model, links.model); add('Sumber', FOLDERS.src, links.src); add('Berkas', FOLDERS.file, links.file); add('Memori', FOLDERS.mem, links.mem);
  const tasks = (chat.tasks || []).length ? `\n## Tugas\n${chat.tasks.map((t) => `- [${t.status === 'completed' ? 'x' : ' '}] ${t.text}`).join('\n')}\n` : '';
  return `${fm({ neva_id: chat.id, judul: chat.title, dibuat: new Date(chat.createdAt).toISOString(), diperbarui: new Date(chat.updatedAt).toISOString(), pesan: chat.messages.length, tags: ['neva', 'percakapan'] })}# ${chat.title}\n\n${related.length ? `## Terkait\n${related.join('\n')}\n` : ''}${tasks}\n## Percakapan\n\n${body.join('\n\n')}\n`;
}

export function syncChat(chat) {
  if (!vault() || !chat?.id) return null;
  try {
    indexChats();
    const nm = `${dateOf(chat.createdAt)} ${safeName(chat.title)} (${chat.id}).md`;
    const dir = path.join(vault(), FOLDERS.chat);
    fs.mkdirSync(dir, { recursive: true });
    const old = chatIndex.get(chat.id);
    if (old && old !== nm) { try { fs.renameSync(path.join(dir, old), path.join(dir, nm)); } catch {} }
    write(path.join(dir, nm), renderChat(chat));
    chatIndex.set(chat.id, nm);
    return nm;
  } catch (e) { console.error('[vault]', e.message); return null; }
}
export function removeChat(id) {
  try { indexChats(); const n = chatIndex.get(id); if (n) { fs.rmSync(path.join(vault(), FOLDERS.chat, n), { force: true }); chatIndex.delete(id); } } catch {}
}

// penulisan tertunda: store.save() dipanggil sering selama menjawab
const pending = new Map(); let timer = null;
export function scheduleChat(chat) {
  if (!vault()) return;
  pending.set(chat.id, chat);
  if (!timer) timer = setTimeout(flush, 1500);
  timer.unref?.();
}
export function flush() {
  clearTimeout(timer); timer = null;
  for (const c of pending.values()) syncChat(c);
  pending.clear();
}
export function resetIndex() { indexed = null; chatIndex.clear(); }

// ---------- catatan pengetahuan (dipakai alat note_save) ----------
export function saveNote({ title, content, links = [], tags = [], append = false }) {
  initVault();
  const nm = safeName(title, 80);
  const abs = path.join(vault(), FOLDERS.know, `${nm}.md`);
  const rel2 = (l) => (/[\\/]/.test(l) ? l : l);
  const linkLine = (links || []).map((l) => `[[${rel2(String(l).replace(/^\[\[|\]\]$/g, ''))}]]`).join(' · ');
  const tagLine = (tags || []).map((t) => `#${String(t).replace(/^#/, '').replace(/\s+/g, '-')}`).join(' ');
  if (append && fs.existsSync(abs)) {
    fs.appendFileSync(abs, `\n\n---\n*${new Date().toLocaleString('id-ID')}*\n\n${String(content).trim()}\n${linkLine ? `\nTerkait: ${linkLine}\n` : ''}${tagLine ? `\n${tagLine}\n` : ''}`);
    return { rel: rel(abs), created: false };
  }
  const exists = fs.existsSync(abs);
  write(abs, `${fm({ tags: ['neva', 'pengetahuan', ...(tags || []).map((t) => String(t).replace(/^#/, ''))], dibuat: new Date().toISOString() })}# ${title}\n\n${String(content).trim()}\n${linkLine ? `\n## Terkait\n${linkLine}\n` : ''}`);
  return { rel: rel(abs), created: !exists };
}

// ---------- membaca & mencari ----------
function* walk(dir, base = dir) {
  let ents; try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
  for (const e of ents) {
    if (e.name.startsWith('.')) continue;
    const p = path.join(dir, e.name);
    if (e.isDirectory()) yield* walk(p, base);
    else if (e.isFile() && /\.md$/i.test(e.name)) yield p;
  }
}
const stripCode = (t) => t.replace(/```[\s\S]*?```/g, ' ').replace(/`[^`\n]*`/g, ' ');
const stripFm = (t) => t.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n?/, '');
function parseFm(t) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---/.exec(t); const o = {}; if (!m) return o;
  const lines = m[1].split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const kv = /^([A-Za-z0-9_-]+):\s*(.*)$/.exec(lines[i]); if (!kv) continue;
    let v = kv[2].trim();
    if (v === '' ) { const arr = []; while (lines[i + 1] && /^\s*-\s+/.test(lines[i + 1])) arr.push(lines[++i].replace(/^\s*-\s+/, '').replace(/^["']|["']$/g, '')); o[kv[1]] = arr; continue; }
    if (v.startsWith('[') && v.endsWith(']')) { try { o[kv[1]] = JSON.parse(v); } catch { o[kv[1]] = v.slice(1, -1).split(',').map((x) => x.trim().replace(/^["']|["']$/g, '')).filter(Boolean); } continue; }
    try { o[kv[1]] = JSON.parse(v); } catch { o[kv[1]] = v.replace(/^["']|["']$/g, ''); }
  }
  return o;
}

const cacheNotes = new Map(); // abs -> {mtime,size,data}
export function scanNotes() {
  const notes = []; const seen = new Set();
  for (const abs of walk(vault())) {
    let st; try { st = fs.statSync(abs); } catch { continue; }
    seen.add(abs);
    const hit = cacheNotes.get(abs);
    if (hit && hit.mtime === st.mtimeMs && hit.size === st.size) { notes.push(hit.data); continue; }
    let text = ''; try { text = fs.readFileSync(abs, 'utf8'); } catch { continue; }
    const front = parseFm(text); const body = stripFm(text); const plain = stripCode(body);
    const r = rel(abs);
    const links = [...plain.matchAll(/\[\[([^\]\n]+?)\]\]/g)].map((m) => m[1].split('|')[0].split('#')[0].trim()).filter(Boolean);
    const tags = new Set((Array.isArray(front.tags) ? front.tags : []).map(String));
    for (const m of plain.matchAll(/(?:^|[\s(])#([\p{L}\p{N}_/-]*\p{L}[\p{L}\p{N}_/-]*)/gu)) tags.add(m[1]);
    const top = r.includes('/') ? r.split('/')[0] : '';
    const heading = /^#\s+(.+)$/m.exec(body)?.[1]?.trim();
    const data = {
      rel: r, name: path.basename(abs, '.md'), title: front.judul || heading || path.basename(abs, '.md'), folder: top, mtime: st.mtimeMs, size: st.size,
      links: [...new Set(links)], tags: [...tags], chatId: front.neva_id || null,
      snippet: body.replace(/^#.*$/gm, '').replace(/[>*_`\[\]]/g, '').replace(/\s+/g, ' ').trim().slice(0, 220),
      text: body.slice(0, 6000),
    };
    cacheNotes.set(abs, { mtime: st.mtimeMs, size: st.size, data }); notes.push(data);
  }
  for (const k of cacheNotes.keys()) if (!seen.has(k)) cacheNotes.delete(k);
  return notes;
}

export function searchNotes(query, limit = 8) {
  const terms = String(query || '').toLowerCase().split(/\s+/).filter((t) => t.length > 1);
  if (!terms.length) return [];
  const out = [];
  for (const n of scanNotes()) {
    const hay = `${n.title}\n${n.text}`.toLowerCase(); let score = 0;
    for (const t of terms) { if (n.title.toLowerCase().includes(t)) score += 5; const c = hay.split(t).length - 1; score += Math.min(c, 6); if (n.tags.some((x) => x.toLowerCase().includes(t))) score += 3; }
    if (score > 0) { const i = hay.indexOf(terms[0]); out.push({ rel: n.rel, title: n.title, score, snippet: i >= 0 ? n.text.slice(Math.max(0, i - 60), i + 160).replace(/\s+/g, ' ') : n.snippet }); }
  }
  return out.sort((a, b) => b.score - a.score).slice(0, limit);
}

export function readNote(r) {
  const abs = path.resolve(vault(), String(r || ''));
  if (!insideVault(abs) || !/\.md$/i.test(abs)) throw new Error('Catatan di luar vault.');
  if (!fs.existsSync(abs)) throw new Error('Catatan tidak ditemukan.');
  return { rel: rel(abs), text: fs.readFileSync(abs, 'utf8').slice(0, 24000) };
}

export const countNotes = () => { let n = 0; for (const _ of walk(vault())) n++; return n; };

// ---------- graf ----------
let graphCache = { sig: '', graph: null };
export function buildGraph({ graphify = null } = {}) {
  const notes = scanNotes();
  const sig = `${notes.map((n) => `${n.rel}:${n.mtime}`).join('|')}#${graphify?.sig || ''}`;
  if (graphCache.sig === sig) return graphCache.graph;
  const nodes = []; const links = []; const idOf = new Map(); // kunci pencarian → id
  const add = (n) => { nodes.push(n); return n.id; };
  const hubId = (f) => `hub:${f || 'lain'}`;
  add({ id: 'hub:neva', label: 'NeVa', type: 'hub', hub: true });
  const folders = new Set(notes.map((n) => n.folder || ''));
  for (const f of Object.values(FOLDERS)) folders.add(f);
  for (const f of folders) {
    const t = TYPES[f] || EXTRA_TYPES.lain;
    add({ id: hubId(f), label: f || 'Akar vault', type: t.key, hub: true });
    links.push({ source: 'hub:neva', target: hubId(f), kind: 'folder' });
  }
  for (const n of notes) {
    const t = TYPES[n.folder] || EXTRA_TYPES.lain;
    const id = `n:${n.rel}`;
    add({ id, label: n.title.length > 46 ? `${n.title.slice(0, 44)}…` : n.title, type: t.key, rel: n.rel, mtime: n.mtime, size: n.size, snippet: n.snippet, chatId: n.chatId || undefined, tags: n.tags.slice(0, 6) });
    idOf.set(n.rel.replace(/\.md$/i, '').toLowerCase(), id);
    if (!idOf.has(n.name.toLowerCase())) idOf.set(n.name.toLowerCase(), id);
    links.push({ source: id, target: hubId(n.folder), kind: 'folder' });
  }
  const ghosts = new Map(); const seenL = new Set();
  const tagIds = new Map();
  for (const n of notes) {
    const id = `n:${n.rel}`;
    for (const l of n.links) {
      const key = l.replace(/\.md$/i, '').toLowerCase();
      let to = idOf.get(key) || idOf.get(path.basename(key));
      if (!to) { if (ghosts.size > 400) continue; to = ghosts.get(key); if (!to) { to = `g:${key}`; ghosts.set(key, to); add({ id: to, label: path.basename(l), type: 'hilang', ghost: true }); } }
      if (to === id) continue; const k = `${id}>${to}`; if (seenL.has(k)) continue; seenL.add(k);
      links.push({ source: id, target: to, kind: 'tautan' });
    }
    for (const tg of n.tags) {
      if (['neva'].includes(tg)) continue;
      let tid = tagIds.get(tg); if (!tid) { tid = `t:${tg}`; tagIds.set(tg, tid); add({ id: tid, label: `#${tg}`, type: 'tag', tag: true }); }
      links.push({ source: id, target: tid, kind: 'tag' });
    }
  }
  // tag yang hanya dipakai satu catatan tidak menghubungkan apa pun: buang agar graf tidak ramai
  const useCount = new Map(); for (const l of links) if (l.kind === 'tag') useCount.set(l.target, (useCount.get(l.target) || 0) + 1);
  const dropTag = new Set([...useCount].filter(([, c]) => c < 2).map(([t]) => t));
  let gNodes = nodes.filter((n) => !dropTag.has(n.id)); let gLinks = links.filter((l) => !dropTag.has(l.target));
  let gstats = null;
  if (graphify?.graph) {
    const g = graphify.graph; const keep = new Map();
    const deg = new Map(); for (const l of g.links || []) { deg.set(l.source, (deg.get(l.source) || 0) + 1); deg.set(l.target, (deg.get(l.target) || 0) + 1); }
    const ranked = [...(g.nodes || [])].sort((a, b) => (deg.get(b.id) || 0) - (deg.get(a.id) || 0)).slice(0, 1800);
    for (const n of ranked) {
      const id = `g:${n.id}`; keep.set(n.id, id);
      gNodes.push({ id, label: String(n.label || n.id).slice(0, 46), type: 'konsep', community: n.community, file: n.source_file, graphify: true });
      const src = n.source_file ? idOf.get(String(n.source_file).replace(/\\/g, '/').replace(/\.md$/i, '').toLowerCase()) : null;
      if (src) gLinks.push({ source: id, target: src, kind: 'sumber' });
    }
    for (const l of g.links || []) { const a = keep.get(l.source), b = keep.get(l.target); if (a && b) gLinks.push({ source: a, target: b, kind: 'graphify', label: l.relation, conf: l.confidence }); }
    gstats = { nodes: keep.size, links: (g.links || []).length, builtAt: graphify.builtAt || null };
  }
  const degree = new Map(); for (const l of gLinks) { degree.set(l.source, (degree.get(l.source) || 0) + 1); degree.set(l.target, (degree.get(l.target) || 0) + 1); }
  for (const n of gNodes) n.degree = degree.get(n.id) || 0;
  const graph = { nodes: gNodes, links: gLinks, stats: { notes: notes.length, links: gLinks.filter((l) => l.kind === 'tautan').length, ghosts: ghosts.size, graphify: gstats } };
  graphCache = { sig, graph };
  return graph;
}

/** Tetangga satu node dalam graf asli (tautan + tag), dipakai alat graph_query saat graphify belum ada. */
export function neighbors(query, limit = 20) {
  const g = buildGraph(); const q = String(query || '').toLowerCase();
  const start = g.nodes.find((n) => !n.hub && !n.tag && (n.label.toLowerCase() === q || n.rel?.toLowerCase().endsWith(`${q}.md`))) || g.nodes.find((n) => !n.hub && !n.tag && n.label.toLowerCase().includes(q));
  if (!start) return null;
  const byId = new Map(g.nodes.map((n) => [n.id, n]));
  const out = []; for (const l of g.links) { if (l.kind === 'folder') continue; if (l.source === start.id) out.push({ dir: '→', kind: l.kind, node: byId.get(l.target) }); else if (l.target === start.id) out.push({ dir: '←', kind: l.kind, node: byId.get(l.source) }); }
  return { start, items: out.slice(0, limit) };
}
