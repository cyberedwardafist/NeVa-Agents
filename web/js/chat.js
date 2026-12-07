import { h, icon, markSvg, menu, modal, toast, bytes } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { get, post, patch, put } from './api.js';
import { S, on, emit, activeModel } from './store.js';
import { renderMd } from './md.js';
import { openAddModel } from './models.js';
import { modePicker, dictationButton } from './modes.js';
import { openTarget, closePanel } from './filepanel.js';
import { extOf, fmtBytes } from './fputil.js';

const TOOL_LABEL = {
  read_file: 'Baca berkas', write_file: 'Tulis berkas', edit_file: 'Ubah berkas', list_dir: 'Lihat folder', search_files: 'Cari di berkas',
  run_command: 'Jalankan perintah', web_search: 'Cari di web', web_fetch: 'Buka halaman', open_path: 'Buka', launch_app: 'Jalankan aplikasi',
  screenshot: 'Tangkapan layar', send_keys: 'Kirim tombol', use_skill: 'Pakai skill',
  update_tasks: 'Perbarui tugas', present_files: 'Serahkan berkas', memory_save: 'Simpan memori', memory_read: 'Baca memori', anythingllm_ask: 'Tanya AnythingLLM',
  comfyui_generate: 'Buat gambar (ComfyUI)', upscayl_run: 'Upscayl', buzz_transcribe: 'Transkripsi (Buzz)',
};
const TOOL_ICON = { read_file: 'file', write_file: 'file', edit_file: 'edit', search_files: 'search', run_command: 'term', web_search: 'globe', web_fetch: 'globe', screenshot: 'image', comfyui_generate: 'image', upscayl_run: 'image', list_dir: 'folder', use_skill: 'bolt', update_tasks: 'menu', present_files: 'download' };
const MODE_LABEL = { tanya: 'Tanya dulu', 'auto-edit': 'Edit otomatis', penuh: 'Akses penuh' };
const toolLabel = (n) => TOOL_LABEL[n] || (n.startsWith('mcp__') ? n.split('__').slice(1).join(' · ') : n);
const argSummary = (name, a = {}) => a.command || a.path || a.query || a.url || a.target || a.app || a.prompt || a.question || a.name || a.keys || (a.tasks ? `${a.tasks.length} tugas` : '') || '';

let V = null; // tampilan aktif

// Jembatan untuk mode Voice/Live/Standby: pantau aliran jawaban & kirim pesan lewat kode.
const subs = new Set();
export const chatBus = { on: (f) => { subs.add(f); return () => subs.delete(f); }, emit: (ev) => subs.forEach((f) => { try { f(ev); } catch (e) { console.error(e); } }) };
export const isBusy = () => !!V?.busy;
export const hasChat = () => !!V;
export const voiceHost = () => V?.composer || null;
export const stopAnswer = () => stop();
export const currentChatId = () => V?.chat?.id || null;

/** Kirim pesan dari mode suara. images: dataURL[]; mode: 'voice' | 'live' | 'standby'. */
export async function ask(text, { images = [], mode = 'chat' } = {}) {
  if (!V || V.busy) return false;
  try {
    if (!V.chat) {
      const c = await post('/api/chats', { modelId: V.modelId, cwd: V.pendingCwd });
      V.chat = c; V.id = c.id; renderTop(); emit('chats'); history.replaceState(null, '', `#/c/${c.id}`); S.route = { page: 'chat', id: c.id };
    }
    if (V.list.querySelector('.hero2')) V.list.replaceChildren();
    V.list.append(userBubble(text, images)); scrollEnd(true);
    if (!S.state.models.length) { openAddModel({ continuation: { chatId: V.chat.id, text } }); return true; }
    try { await post(`/api/chats/${V.chat.id}/run`, { text, modelId: V.modelId, images, mode }); }
    catch (e) { if (e.code === 'NO_MODEL') { openAddModel({ continuation: { chatId: V.chat.id, text } }); return true; } throw e; }
    subscribe(); emit('chats'); return true;
  } catch (e) { toast(e.message, 'err'); setBusy(false); return false; }
}
const userBubble = (text, images = []) => h('div', { class: 'msg user' }, h('div', { class: 'bubble' },
  ...images.map((src) => h('img', { class: 'shot', style: { maxHeight: '140px', display: 'block', marginBottom: '6px' }, src: /^data:/.test(src) ? src : `/api/file?path=${encodeURIComponent(src)}`, alt: 'gambar dibagikan' })), text));

export function mountChat(main, id) {
  teardown();
  V = { id, chat: null, refs: new Map(), es: null, busy: false, files: [], lastAssistant: null, statusEl: null, stick: true, modelId: null };
  const root = h('div', { class: 'chatroot', style: { display: 'flex', flexDirection: 'column', height: '100%', minHeight: 0 } });
  V.shell = h('div', { class: 'chatshell' }, root);
  main.replaceChildren(V.shell);
  V.root = root;
  V.top = h('div', { class: 'topbar' });
  V.scroll = h('div', { class: 'scroll' });
  V.scroll.addEventListener('scroll', () => { V.stick = V.scroll.scrollHeight - V.scroll.scrollTop - V.scroll.clientHeight < 80; });
  V.list = h('div', { class: 'col' });
  V.tasksBox = h('div');
  V.composer = buildComposer();
  root.append(V.top, V.scroll, V.tasksBox, V.composer);
  V.scroll.append(V.list);
  if (id) load(id); else { renderTop(); renderHero(); }
  setTimeout(() => V.ta?.focus(), 50);
  if (!id && (S.pendingPrompt || S.pendingFiles?.length)) { // dikirim dari kotak tanya di Beranda
    V.ta.value = S.pendingPrompt || ''; S.pendingPrompt = null;
    if (S.pendingFiles?.length) { V.files = S.pendingFiles; renderAttach(); }
    if (S.pendingCwd) V.pendingCwd = S.pendingCwd;
    S.pendingFiles = null; S.pendingCwd = null; autosize(); updateSend(); submit();
  }
  return teardown;
}

export function teardown() {
  closePanel();
  if (V?.es) V.es.close();
  V = null;
}

async function load(id) {
  let chat;
  try { chat = await get(`/api/chats/${id}`); } catch { toast('Percakapan tidak ditemukan', 'err'); location.hash = '#/'; return; }
  if (!V || V.id !== id) return;
  V.chat = chat;
  V.modelId = chat.modelId;
  let msgs = chat.messages;
  if (chat.run) { // run masih berjalan: kejadiannya diputar ulang dari awal, buang pesan setelah pesan pengguna terakhir
    let i = msgs.length; while (i > 0 && msgs[i - 1].role !== 'user') i--;
    msgs = msgs.slice(0, i);
  }
  renderTop();
  renderAll(msgs, chat.pending);
  renderTasks(chat.tasks);
  if (chat.run) subscribe();
  scrollEnd(true);
}

function renderTop() {
  const chat = V.chat;
  V.top.replaceChildren(
    h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')),
    chat ? h('input', { class: 'title-edit', value: chat.title, onchange: async (e) => { const t = e.target.value.trim() || chat.title; chat.title = t; await patch(`/api/chats/${chat.id}`, { title: t }); emit('chats'); }, 'aria-label': 'Judul percakapan' }) : h('h1', {}, ''),
    chat ? h('button', { class: 'ic-btn', title: 'Hapus percakapan', onclick: async () => { if (!confirm('Hapus percakapan ini?')) return; await fetch(`/api/chats/${chat.id}`, { method: 'DELETE' }); emit('chats'); location.hash = '#/'; } }, icon('trash')) : null,
  );
}

function renderHero() {
  const none = !S.state.models.length;
  const sug = (ic, t, text) => h('button', { class: 'chip-s', onclick: () => { V.ta.value = text; V.ta.focus(); autosize(); updateSend(); } }, icon(ic), t);
  V.list.replaceChildren(h('div', { class: 'hero2' },
    h('h2', {}, 'Mau mengerjakan apa?'),
    none ? h('p', {}, 'Belum ada model lokal. Tempel tautan GGUF dari Hugging Face untuk memulai.') : null,
    none ? h('button', { class: 'btn pri', onclick: () => openAddModel({}) }, icon('plus'), 'Model lokal') : null,
    h('div', { class: 'chips' },
      sug('folder', 'Rapikan folder', 'Lihat isi folder Unduhan saya dan usulkan cara merapikannya menurut jenis berkas. Jangan pindahkan apa pun sebelum saya setuju.'),
      sug('globe', 'Riset web', 'Cari informasi terbaru tentang model GGUF yang bagus untuk laptop RAM 24 GB, lalu ringkas dengan sumbernya.'),
      sug('file', 'Buat website', 'Buat website landing page sederhana (HTML, CSS, JS) di folder kerja, lalu jelaskan cara membukanya.'),
      sug('term', 'Periksa komputer', 'Periksa penggunaan disk dan memori komputer ini, lalu beri tahu apa yang paling memakan sumber daya.'))));
}

function renderAll(msgs, pending) {
  V.list.replaceChildren();
  V.refs.clear();
  if (!msgs.length && !pending) { renderHero(); return; }
  for (const m of msgs) appendMsg(m);
  if (pending) V.list.append(pendingBubble(pending.text));
}

const pendingBubble = (text) => h('div', { class: 'pendwrap' }, h('div', { class: 'msg user' }, h('div', { class: 'bubble pend' }, text)),
  h('div', { class: 'pend-note' }, h('span', { class: 'spin' }), 'Menunggu model selesai dipasang — perintah ini dijalankan otomatis.'));

function appendMsg(m) {
  if (m.role === 'user') { V.list.append(userBubble(m.content, m.images || [])); return; }
  const refs = { think: null, tools: h('div'), text: h('div', { class: 'md' }), root: null, calls: new Map(), msg: m };
  const root = h('div', { class: 'msg ai' }, h('div', { class: 'body' }, refs.text, refs.tools));
  refs.root = root;
  if (m.thinking) { refs.think = makeThink(m.thinking, false); root.querySelector('.body').prepend(refs.think.el); }
  renderMd(refs.text, m.content);
  if (!m.content) refs.text.hidden = true;
  for (const c of m.toolCalls || []) addCall(refs, { callId: c.id, name: c.name, args: safeJson(c.args), desc: c.desc, status: c.status, result: c.result });
  if (m.error) refs.root.append(h('div', { class: 'callout err' }, m.error));
  addMeta(refs, m.stats);
  V.refs.set(m.id, refs);
  V.list.append(root);
}

function safeJson(s) { if (typeof s !== 'string') return s || {}; try { return JSON.parse(s); } catch { return { _: s }; } }

function makeThink(text, live) {
  const tx = h('div', { class: 'tx' }, text);
  const label = h('span', {}, live ? 'Berpikir…' : 'Proses berpikir');
  const sp = live ? h('span', { class: 'spin' }) : icon('brain');
  const el = h('details', { class: 'think' }, h('summary', {}, sp, label, icon('chevd')), tx);
  return { el, tx, label, sp, finish() { label.textContent = 'Proses berpikir'; sp.replaceWith(icon('brain')); } };
}

function statusIcon(st) {
  if (st === 'done') return h('span', { class: 'st-ic ok' }, icon('check'));
  if (st === 'error' || st === 'denied') return h('span', { class: 'st-ic err' }, icon('x'));
  if (st === 'waiting') return h('span', { class: 'st-ic wait' }, icon('shield'));
  return h('span', { class: 'st-ic' }, h('span', { class: 'spin' }));
}

function addCall(refs, c) {
  const nm = toolLabel(c.name);
  const desc = c.desc || argSummary(c.name, c.args);
  const out = h('pre', { hidden: true });
  const resBox = h('div');
  const det = h('div', { class: 'det' }, h('div', { class: 'lbl' }, 'Argumen'), h('pre', {}, JSON.stringify(c.args, null, 2)), resBox);
  const sum = h('summary', {}, statusIcon(c.status || 'running'), icon(TOOL_ICON[c.name] || 'bolt'), h('span', { class: 'nm' }, nm), h('span', { class: 'ds' }, desc));
  if (['write_file', 'edit_file', 'read_file'].includes(c.name) && typeof c.args?.path === 'string') {
    const p = absPath(c.args.path);
    sum.append(h('button', { class: 'ic-btn', title: 'Lihat di panel samping', onclick: (e) => { e.preventDefault(); e.stopPropagation(); openFile({ path: p, name: p.split(/[\\/]/).pop() }); } }, icon('file')));
  }
  const el = h('details', { class: 'tool' }, sum, det);
  const ref = { el, sum, resBox, out, name: c.name };
  refs.calls.set(c.callId, ref);
  V.callIndex ||= new Map(); V.callIndex.set(c.callId, ref);
  refs.tools.append(el);
  if (c.result) fillResult(ref, c.status, c.result);
}

const openFile = (f) => { if (V?.shell) openTarget(V.shell, { path: f.path, name: f.name, dir: !!f.dir }); };
const fileCard = (f) => h('div', { class: 'filecard', role: 'button', tabindex: 0, title: f.path, onclick: () => openFile(f), onkeydown: (e) => { if (e.key === 'Enter') openFile(f); } },
  icon(f.dir ? 'folder' : 'file'), h('span', { class: 'fn' }, f.name),
  h('span', { class: 'faint small' }, f.dir ? 'Folder' : `${extOf(f.name).toUpperCase() || 'Berkas'} · ${fmtBytes(f.size || 0)}`),
  f.dir ? null : h('a', { class: 'ic-btn', href: `/api/download?path=${encodeURIComponent(f.path)}`, download: f.name, title: 'Unduh', onclick: (e) => e.stopPropagation() }, icon('download')));

/** Path mutlak dari argumen tool (relatif terhadap folder kerja percakapan). */
const absPath = (p) => {
  if (!p) return '';
  if (/^[A-Za-z]:[\\/]/.test(p) || p.startsWith('/') || p.startsWith('\\\\')) return p;
  const cwd = V?.chat?.cwd || S.state.settings.workspaces?.[0] || '';
  return cwd ? `${cwd.replace(/[\\/]+$/, '')}/${p.replace(/^\.?[\\/]/, '')}` : p;
};

function fillResult(ref, status, r) {
  ref.sum.firstChild.replaceWith(statusIcon(status));
  ref.resBox.replaceChildren(h('div', { class: 'lbl' }, status === 'done' ? 'Hasil' : 'Hasil / galat'), h('pre', {}, r.text || '(kosong)'));
  for (const f of r.files || []) ref.resBox.append(fileCard(f));
  if (r.files?.length) ref.el.open = true;
  for (const f of r.images || []) ref.resBox.append(h('img', { class: 'shot', src: `/api/file?path=${encodeURIComponent(f)}`, alt: 'gambar hasil' }));
  if (r.ms != null) ref.sum.append(h('span', { class: 'faint small' }, r.ms < 1000 ? `${r.ms} ms` : `${(r.ms / 1000).toFixed(1)} dtk`));
}

function addMeta(refs, stats) {
  refs.root.querySelector('.meta')?.remove();
  refs.root.querySelector('.acts')?.remove();
  if (!stats) return;
  const m = refs.msg;
  if (m.content) {
    refs.root.append(
      h('div', { class: 'acts' },
        h('button', { class: 'ic-btn', title: 'Salin', onclick: () => { navigator.clipboard.writeText(m.content); toast('Tersalin', 'ok'); } }, icon('copy')),
        h('button', { class: 'ic-btn', title: 'Ulangi jawaban', onclick: retry }, icon('retry'))),
      h('div', { class: 'meta' }, h('span', {}, `${stats.tokens ?? '?'} token`), h('span', {}, stats.ms ? `${(stats.tokens && stats.ms ? (stats.tokens / (stats.ms / 1000)).toFixed(1) : '?')} tok/dtk` : ''), refs.msg.model ? h('span', {}, refs.msg.model) : null));
  }
}

async function retry() {
  if (!V?.chat || V.busy) return;
  try { await post(`/api/chats/${V.chat.id}/retry`, { modelId: V.modelId }); await load(V.chat.id); } catch (e) { toast(e.message, 'err'); }
}

// ---------- langganan kejadian ----------
function subscribe() {
  if (V.es) V.es.close();
  setBusy(true);
  const es = new EventSource(`/api/chats/${V.chat.id}/events?last=0`);
  V.es = es;
  es.addEventListener('ev', (e) => handle(JSON.parse(e.data)));
  es.addEventListener('none', () => { es.close(); setBusy(false); });
  es.onerror = () => { /* EventSource menyambung ulang sendiri dengan Last-Event-ID */ };
}

function setStatus(text) {
  V.statusEl?.remove(); V.statusEl = null;
  if (text) { V.statusEl = h('div', { class: 'status-line' }, h('span', { class: 'spin' }), text); V.list.append(V.statusEl); scrollEnd(); }
}

let raf = 0;
function schedule(refs) { if (refs._d) return; refs._d = true; requestAnimationFrame(() => { refs._d = false; renderMd(refs.text, refs.msg.content); refs.text.classList.add('cursor'); scrollEnd(); }); }

function handle(ev) {
  if (!V) return;
  switch (ev.type) {
    case 'status': setStatus(ev.text); break;
    case 'assistant_start': {
      setStatus(null);
      const m = { id: ev.id, role: 'assistant', content: '', thinking: '', toolCalls: [] };
      const refs = { think: null, tools: h('div'), text: h('div', { class: 'md' }), calls: new Map(), msg: m };
      refs.text.hidden = true;
      const root = h('div', { class: 'msg ai' }, h('div', { class: 'body' }, refs.text, refs.tools));
      refs.root = root; V.refs.set(ev.id, refs); V.lastAssistant = ev.id;
      V.list.append(root); scrollEnd();
      break;
    }
    case 'text': { const r = V.refs.get(ev.id); if (!r) break; r.msg.content += ev.delta; r.text.hidden = false; r.think?.finish?.(); schedule(r); chatBus.emit({ type: 'text', id: ev.id, full: r.msg.content }); break; }
    case 'thinking': {
      const r = V.refs.get(ev.id); if (!r) break;
      if (!r.think) { r.think = makeThink('', true); r.root.querySelector('.body').prepend(r.think.el); r.think.el.open = true; }
      r.msg.thinking += ev.delta; r.think.tx.textContent = r.msg.thinking; scrollEnd(); break;
    }
    case 'assistant_end': {
      const r = V.refs.get(ev.id); if (!r) break;
      r.text.classList.remove('cursor'); if (r.msg.content) renderMd(r.text, r.msg.content);
      if (r.think) { r.think.finish(); r.think.el.open = false; }
      r.msg.stats = ev.stats; addMeta(r, ev.stats); chatBus.emit({ type: 'assistant_end', id: ev.id, full: r.msg.content }); break;
    }
    case 'tool_call': chatBus.emit({ type: 'tool', label: toolLabel(ev.name) }); { const r = V.refs.get(V.lastAssistant); if (r) addCall(r, { callId: ev.callId, name: ev.name, args: ev.args, desc: ev.desc, status: 'running' }); scrollEnd(); break; }
    case 'approval': showApproval(ev); chatBus.emit({ type: 'approval', label: toolLabel(ev.name), danger: !!ev.danger, detail: argSummary(ev.name, ev.args), answer: (d) => post(`/api/chats/${V.chat.id}/approve`, { id: ev.id, decision: d }).then(() => document.getElementById('ap-' + ev.callId)?.remove()) }); break;
    case 'tool_waiting': { const c = V.callIndex?.get(ev.callId); if (c) c.sum.firstChild.replaceWith(statusIcon('waiting')); break; }
    case 'tool_running': { const c = V.callIndex?.get(ev.callId); if (c) c.sum.firstChild.replaceWith(statusIcon('running')); break; }
    case 'tool_output': { const c = V.callIndex?.get(ev.callId); if (c) { c.el.open = true; if (!c.live) { c.live = h('pre', {}); c.resBox.append(h('div', { class: 'lbl' }, 'Keluaran langsung'), c.live); } c.live.textContent = (c.live.textContent + ev.delta).slice(-6000); } break; }
    case 'tool_result': { const c = V.callIndex?.get(ev.callId); if (c) { fillResult(c, ev.status, ev.result); if (ev.result.images?.length) c.el.open = true; if (ev.result.files?.length) openFile(ev.result.files[0]); } document.getElementById('ap-' + ev.callId)?.remove(); break; }
    case 'tasks': renderTasks(ev.tasks); break;
    case 'done': {
      setStatus(null); V.es?.close(); V.es = null; setBusy(false);
      chatBus.emit({ type: 'done', error: ev.error || null, outcome: ev.outcome, fulls: Object.fromEntries([...V.refs].map(([k, r]) => [k, r.msg.content || ''])) });
      if (ev.error) V.list.append(h('div', { class: 'callout err' }, ev.error));
      else if (ev.outcome === 'max_steps') V.list.append(h('div', { class: 'callout warn' }, 'Berhenti: batas langkah tercapai. Tulis "lanjutkan" untuk meneruskan.'));
      else if (ev.outcome === 'length') V.list.append(h('div', { class: 'callout warn' }, 'Jawaban terpotong karena batas konteks. Naikkan ukuran konteks model di halaman Model.'));
      emit('chats'); get(`/api/chats/${V.chat.id}`).then((c) => { if (V && V.chat?.id === c.id) { V.chat.title = c.title; renderTop(); } });
      break;
    }
  }
}

function showApproval(ev) {
  const r = V.refs.get(V.lastAssistant);
  const box = h('div', { class: `approve ${ev.danger ? 'danger' : ''}`, id: 'ap-' + ev.callId });
  const answer = async (d) => { box.querySelectorAll('button').forEach((b) => (b.disabled = true)); await post(`/api/chats/${V.chat.id}/approve`, { id: ev.id, decision: d }).catch((e) => toast(e.message, 'err')); box.remove(); };
  const detail = ev.name === 'run_command' ? ev.args.command : ev.name === 'write_file' ? `${ev.args.path}\n— ${String(ev.args.content || '').length} karakter —\n${String(ev.args.content || '').slice(0, 600)}` : JSON.stringify(ev.args, null, 2);
  box.append(
    h('h4', {}, icon(ev.danger ? 'warn' : 'shield'), `${toolLabel(ev.name)} — butuh izinmu`),
    h('div', { class: 'small muted' }, ev.reason || 'NeVa ingin menjalankan tindakan ini.'),
    h('pre', {}, detail),
    h('div', { class: 'row' },
      h('button', { class: 'btn pri', onclick: () => answer('allow') }, 'Izinkan'),
      ev.danger || ev.name === 'run_command' ? null : h('button', { class: 'btn', onclick: () => answer('always') }, 'Selalu izinkan alat ini'),
      h('button', { class: 'btn danger', onclick: () => answer('deny') }, 'Tolak')));
  const host = V.callIndex?.get(ev.callId)?.el;
  if (host) host.after(box); else (r?.root || V.list).append(box);
  scrollEnd();
}

function renderTasks(tasks) {
  V.tasksBox.replaceChildren();
  if (!tasks?.length) return;
  const done = tasks.filter((t) => t.status === 'completed').length;
  V.tasksBox.append(h('div', { style: { padding: '0 22px' } }, h('details', { class: 'tasks', open: true },
    h('summary', {}, h('span', {}, 'Daftar tugas'), h('span', { class: 'muted' }, `${done}/${tasks.length}`)),
    h('ul', {}, tasks.map((t) => h('li', { class: t.status === 'completed' ? 'done' : t.status === 'in_progress' ? 'doing' : '' }, h('span', { class: 'cb' }, t.status === 'completed' ? icon('check') : null), t.text))))));
}

function scrollEnd(force) { if (!V) return; if (force || V.stick) requestAnimationFrame(() => { V.scroll.scrollTop = V.scroll.scrollHeight; }); }

// ---------- penulis pesan ----------
function buildComposer() {
  V.ta = h('textarea', { rows: 1, placeholder: 'Tulis perintah untuk NeVa…', 'aria-label': 'Pesan', onkeydown: (e) => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); submit(); } }, oninput: () => { autosize(); updateSend(); } });
  V.attachRow = h('div', { class: 'attach-row', hidden: true });
  V.modelPill = h('button', { class: 'pill', onclick: (e) => pickModel(e.currentTarget) });
  V.modePill = h('button', { class: 'pill', onclick: (e) => pickMode(e.currentTarget) });
  V.dirPill = h('button', { class: 'pill', title: 'Folder kerja', onclick: pickDir });
  V.sendBtn = h('button', { class: 'send', title: 'Kirim', onclick: () => (V.busy ? stop() : submit()) }, icon('send'));
  const fileIn = h('input', { type: 'file', multiple: true, hidden: true, onchange: async (e) => { await attach([...e.target.files]); e.target.value = ''; } });
  const wrap = h('div', { class: 'composer-wrap' }, h('div', { class: 'composer' },
    V.attachRow, V.ta,
    h('div', { class: 'cbar' },
      h('button', { class: 'ic-btn', title: 'Lampirkan berkas', onclick: () => fileIn.click() }, icon('clip')), fileIn,
      V.dirPill, V.modePill, h('span', { class: 'sp' }), V.modelPill, modePicker(),
      dictationButton(V.ta), V.sendBtn)),
    h('div', { class: 'hint' }, 'NeVa berjalan lokal dan bisa keliru. Periksa tindakan penting sebelum mengizinkan.'));
  wrap.addEventListener('dragover', (e) => e.preventDefault());
  wrap.addEventListener('drop', (e) => { e.preventDefault(); attach([...e.dataTransfer.files]); });
  V.ta.addEventListener('paste', (e) => { const f = [...(e.clipboardData?.files || [])]; if (f.length) { e.preventDefault(); attach(f); } });
  refreshPills(); updateSend();
  return wrap;
}

function autosize() { V.ta.style.height = 'auto'; V.ta.style.height = `${Math.min(240, V.ta.scrollHeight)}px`; }
function updateSend() { if (!V) return; V.sendBtn.disabled = !V.busy && !V.ta.value.trim() && !V.files.length; }
function setBusy(b) {
  if (!V) return; V.busy = b;
  if (V.chat) { b ? S.running.add(V.chat.id) : S.running.delete(V.chat.id); emit('runmark'); }
  V.sendBtn.replaceChildren(icon(b ? 'stop' : 'send')); V.sendBtn.classList.toggle('stop', b); V.sendBtn.title = b ? 'Hentikan' : 'Kirim';
  updateSend();
}

export function refreshPills() {
  if (!V?.modelPill) return;
  const s = S.state;
  const cur = s.models.find((m) => m.id === (V.modelId || s.settings.activeModel)) || activeModel();
  const loaded = !!(cur && cur.loaded);
  V.modelPill.replaceChildren(h('span', { class: `chip led ${loaded ? 'on' : ''}`, style: { padding: 0, border: 0, width: '8px', height: '8px', borderRadius: '50%', background: loaded ? 'var(--ok)' : 'var(--faint)' } }), h('span', {}, cur ? cur.name : 'Pilih model'), icon('chevd'));
  V.modePill.replaceChildren(icon('shield'), h('span', {}, MODE_LABEL[s.settings.permissionMode]));
  const cwd = V.chat?.cwd || s.settings.workspaces[0] || '';
  V.dirPill.replaceChildren(icon('folder'), h('span', {}, cwd.split(/[\\/]/).filter(Boolean).pop() || cwd));
}

function pickModel(anchor) {
  const s = S.state; const cur = V.modelId || s.settings.activeModel;
  menu(anchor, [
    ...s.models.map((m) => ({ label: m.name, sub: `${m.source === 'local' ? bytes(m.size) : m.source}${m.quant ? ' · ' + m.quant : ''}`, sel: m.id === cur, run: async () => { V.modelId = m.id; await put('/api/settings', { activeModel: m.id }); if (V.chat) await patch(`/api/chats/${V.chat.id}`, { modelId: m.id }); emit('state'); } })),
    s.models.length ? '-' : null,
    { label: 'Model lokal…', sub: 'Tempel tautan GGUF Hugging Face', icon: 'plus', run: () => openAddModel({}) },
    { label: 'Kelola model', icon: 'box', run: () => { location.hash = '#/model'; } },
  ].filter(Boolean), { up: true, align: 'right' });
}
function pickMode(anchor) {
  const cur = S.state.settings.permissionMode;
  menu(anchor, [
    { label: 'Tanya dulu', sub: 'Membaca otomatis; mengubah/menjalankan butuh izin', sel: cur === 'tanya', icon: 'shield', run: () => setMode('tanya') },
    { label: 'Edit otomatis', sub: 'Berkas di folder kerja otomatis; perintah tetap ditanya', sel: cur === 'auto-edit', icon: 'edit', run: () => setMode('auto-edit') },
    { label: 'Akses penuh', sub: 'Tanpa tanya (perintah merusak tetap diblokir)', sel: cur === 'penuh', icon: 'bolt', run: () => setMode('penuh') },
  ], { up: true });
}
async function setMode(m) { await put('/api/settings', { permissionMode: m }); emit('state'); toast(`Mode izin: ${MODE_LABEL[m]}`, 'ok'); }
function pickDir() {
  const cur = V.chat?.cwd || S.state.settings.workspaces[0] || '';
  const inp = h('input', { class: 'inp mono', value: cur });
  const m = modal(h('div', {}, h('h2', {}, 'Folder kerja'), h('p', { class: 'lead' }, 'Tempat NeVa membaca dan menulis berkas untuk percakapan ini. Folder di luar daftar yang diizinkan (Pengaturan → Izin) akan selalu meminta persetujuan.'), inp,
    h('div', { class: 'foot' }, h('button', { class: 'btn', onclick: () => m.close() }, 'Batal'), h('button', { class: 'btn pri', onclick: async () => {
      const v = inp.value.trim(); if (!v) return;
      if (!S.state.settings.workspaces.includes(v)) await put('/api/settings', { workspaces: [...S.state.settings.workspaces, v] });
      if (V.chat) { await patch(`/api/chats/${V.chat.id}`, { cwd: v }); V.chat.cwd = v; } else V.pendingCwd = v;
      emit('state'); m.close();
    } }, 'Simpan'))));
  setTimeout(() => inp.select(), 30);
}

async function attach(files) {
  for (const f of files) {
    try {
      const r = await fetch(`/api/upload?name=${encodeURIComponent(f.name || 'tempelan.png')}`, { method: 'POST', body: f, headers: { 'Content-Type': 'application/octet-stream' } });
      const j = await r.json(); if (!r.ok) throw new Error(j.error);
      V.files.push(j);
    } catch (e) { toast(`Gagal mengunggah ${f.name}: ${e.message}`, 'err'); }
  }
  renderAttach(); updateSend();
}
function renderAttach() {
  V.attachRow.hidden = !V.files.length;
  V.attachRow.replaceChildren(...V.files.map((f, i) => h('span', { class: 'att' }, icon('file'), f.name, h('span', { class: 'faint' }, bytes(f.size)), h('button', { onclick: () => { V.files.splice(i, 1); renderAttach(); updateSend(); } }, icon('x')))));
}

async function submit() {
  if (V.busy) return;
  let text = V.ta.value.trim();
  if (!text && !V.files.length) return;
  if (V.files.length) text += `\n\n${V.files.map((f) => `[Lampiran: ${f.path}]`).join('\n')}`;
  try {
    if (!V.chat) {
      const c = await post('/api/chats', { modelId: V.modelId, cwd: V.pendingCwd });
      V.chat = c; V.id = c.id; renderTop(); emit('chats');
      history.replaceState(null, '', `#/c/${c.id}`);
      S.route = { page: 'chat', id: c.id };
    }
    const models = S.state.models;
    const shown = V.ta.value.trim();
    V.ta.value = ''; autosize(); const sentFiles = V.files; V.files = []; renderAttach();
    if (V.list.querySelector('.hero2')) V.list.replaceChildren();
    V.list.append(h('div', { class: 'msg user' }, h('div', { class: 'bubble' }, text)));
    scrollEnd(true);
    if (!models.length) { // belum ada model → pasang dulu, perintah ini otomatis jalan setelahnya
      V.list.append(pendingBubble('').lastChild);
      openAddModel({ continuation: { chatId: V.chat.id, text } });
      return;
    }
    try { await post(`/api/chats/${V.chat.id}/run`, { text, modelId: V.modelId }); } catch (e) {
      if (e.code === 'NO_MODEL') { openAddModel({ continuation: { chatId: V.chat.id, text } }); return; }
      V.ta.value = shown; V.files = sentFiles; renderAttach(); throw e;
    }
    subscribe(); emit('chats');
  } catch (e) { toast(e.message, 'err'); setBusy(false); }
  updateSend();
}

async function stop() { if (V?.chat) await post(`/api/chats/${V.chat.id}/stop`).catch(() => {}); }

// Perintah tertunda: begitu model selesai dipasang, server menjalankannya → tampilkan.
on('job', (j) => {
  if (!V?.chat || j.state !== 'ready' || j.continuation?.chatId !== V.chat.id) return;
  setTimeout(() => V && load(V.chat.id), 400);
});
on('state', () => refreshPills());
