import { h, icon, markSvg, menu, modal, toast, bytes, confirmBox } from './util.js';
import { toggleSidebar } from './sidebar.js';
import { get, post, patch, put } from './api.js';
import { S, on, emit, activeModel } from './store.js';
import { renderMd } from './md.js';
import { openAddModel } from './models.js';
import { modePicker, dictationButton } from './modes.js';
import { openTarget, closePanel, setPanelHome } from './filepanel.js';
import { extOf, fmtBytes } from './fputil.js';
import { createSlash, renderPins, skillChips, skillPickCard } from './skillpick.js';
import { mediaPickCard } from './mediapick.js';
import { approvalPanel } from './approval.js';
import { parseAttachments, withMarkers, paintAttachRow, sentRow } from './attach.js';
import { createStage, mediaKind } from './genstage.js';

const TOOL_LABEL = {
  read_file: 'Baca berkas', write_file: 'Tulis berkas', edit_file: 'Ubah berkas', list_dir: 'Lihat folder', search_files: 'Cari di berkas',
  run_command: 'Jalankan perintah', web_search: 'Cari di web', web_fetch: 'Buka halaman', open_path: 'Buka', launch_app: 'Jalankan aplikasi',
  screenshot: 'Tangkapan layar', send_keys: 'Kirim tombol', use_skill: 'Pakai skill', suggest_skills: 'Saran skill',
  update_tasks: 'Perbarui tugas', present_files: 'Serahkan berkas', memory_save: 'Simpan memori', memory_read: 'Baca memori', anythingllm_ask: 'Tanya AnythingLLM',
  comfyui_generate: 'Buat gambar/video (ComfyUI)', sdcpp_generate: 'Buat gambar/video', upscayl_run: 'Upscayl', buzz_transcribe: 'Transkripsi (Buzz)',
};
const TOOL_ICON = { read_file: 'file', write_file: 'file', edit_file: 'edit', search_files: 'search', run_command: 'term', web_search: 'globe', web_fetch: 'globe', screenshot: 'image', comfyui_generate: 'image', sdcpp_generate: 'image', upscayl_run: 'image', list_dir: 'folder', use_skill: 'bolt', suggest_skills: 'bolt', update_tasks: 'menu', present_files: 'download' };
const MODE_LABEL = { sandbox: 'Ruang aman', tanya: 'Tanya dulu', 'auto-edit': 'Edit otomatis', penuh: 'Akses penuh' };
const toolLabel = (n) => TOOL_LABEL[n] || (n.startsWith('mcp__') ? n.split('__').slice(1).join(' · ') : n);
const argSummary = (name, a = {}) => a.command || a.path || a.query || a.url || a.target || a.app || a.prompt || a.question || a.name || a.keys || (a.tasks ? `${a.tasks.length} tugas` : '') || '';

let V = null; // tampilan aktif

// Jembatan untuk mode Voice/Live/Standby: pantau aliran jawaban & kirim pesan lewat kode.
const subs = new Set();
export const chatBus = { on: (f) => { subs.add(f); return () => subs.delete(f); }, emit: (ev) => subs.forEach((f) => { try { f(ev); } catch (e) { console.error(e); } }) };
export const isBusy = () => !!V?.busy;
/** Model yang benar-benar dipakai percakapan ini: pilihan chat (V.modelId) lebih dulu, baru model aktif umum. Sama dengan yang dikirim ke server. */
export const currentModel = () => { const s = S.state; if (!s) return null; return s.models.find((m) => m.id === (V?.modelId || s.settings.activeModel)) || activeModel(); };
let swSeq = 0, swChain = Promise.resolve();
/** Ganti model chat (dipakai pemilih model di chat DAN dock Voice/Live). Tampilan berubah seketika; tulis ke server diurutkan supaya
 *  ganti cepat A→B→C tidak berakhir di model yang salah. Bila gagal dan belum ada penggantian lebih baru, dikembalikan seperti semula. */
export function switchModel(m) {
  const s = S.state; if (!s || !m) return Promise.resolve();
  const my = ++swSeq, prev = { v: V?.modelId, a: s.settings.activeModel, c: V?.chat };
  if (V) V.modelId = m.id;
  s.settings.activeModel = m.id; emit('state');
  swChain = swChain.catch(() => {}).then(async () => {
    try { await put('/api/settings', { activeModel: m.id }); if (V?.chat) await patch(`/api/chats/${V.chat.id}`, { modelId: m.id }); }
    catch (e) { if (my === swSeq) { if (V) V.modelId = prev.v; s.settings.activeModel = prev.a; emit('state'); } throw e; }
  });
  return swChain;
}
export const hasChat = () => !!V;
export const voiceHost = () => V?.composer || null;
export const stopAnswer = () => stop();
/** Isi percakapan yang sedang terbuka (teks saja), untuk panel obrolan Standby. */
export function transcript(limit = 30) {
  if (!V) return [];
  const out = [];
  for (const el of V.list.children) {
    if (el.matches('.msg.user')) { const p = parseAttachments(el._text); out.push({ role: 'user', text: [p.text, ...p.files.map((x) => `Lampiran: ${x.name}`)].filter(Boolean).join('\n') }); }
    else if (el.matches('.msg.ai')) { const text = [...el.querySelectorAll('.md')].filter((m) => !m.closest('details')).map((m) => m._md || '').join('\n\n').trim(); if (text) out.push({ role: 'ai', text }); }
    else if (el.matches('.callout.err')) out.push({ role: 'err', text: el.firstChild?.textContent || '' });
  }
  return out.slice(-limit);
}
export const currentChatId = () => V?.chat?.id || null;

/** Kirim pesan dari mode suara. images: dataURL[]; mode: 'voice' | 'live' | 'standby'. */
export async function voiceAttach(files) { if (!V) { toast('Buka sebuah chat dulu untuk melampirkan berkas', 'err'); return; } await attach(files); }
/** Baris lampiran milik dock Voice/Live (ikut dilukis bersama baris lampiran komposer). null = lepas. */
export function bindVoiceAttach(row, unbind) { if (!V) return; if (unbind) { if (V.voiceRow === row) V.voiceRow = null; return; } V.voiceRow = row; renderAttach(); }

export async function ask(text, { images = [], mode = 'chat', source = '' } = {}) {
  if (!V || V.busy) return false;
  let sent = null;
  try {
    if (V.files.length) { sent = V.files; text += `\n\n${sent.map((f) => `[Lampiran: ${f.path}]`).join('\n')}`; V.files = []; renderAttach(); }   // berkas yang dilampirkan di dock ikut terkirim bersama ucapan
    if (!V.chat) {
      const c = await post('/api/chats', { modelId: V.modelId, cwd: V.pendingCwd });
      V.chat = c; V.id = c.id; renderTop(); emit('chats'); history.replaceState(null, '', `#/c/${c.id}`); S.route = { page: 'chat', id: c.id };
    }
    if (V.list.querySelector('.hero2')) V.list.replaceChildren();
    const ub = userBubble(text, [], Date.now()); if (images.length) addSeen(ub, source); V.list.append(ub);   // gambar kamera/layar tidak dipajang; cukup label kecil
    if (S.state.models.length) showActivity(); scrollEnd(true);
    if (!S.state.models.length) { openAddModel({ continuation: { chatId: V.chat.id, text } }); return true; }
    try {
      const r = await post(`/api/chats/${V.chat.id}/run`, { text, modelId: V.modelId, images, mode, source });
      if (images.length && r && r.vision === false && !V.noVisionWarned) { V.noVisionWarned = true; toast('Model ini tidak bisa melihat gambar, jadi kamera/layar tidak dipakai. Pilih model dengan kemampuan vision (punya mmproj).', 'err'); }
    }
    catch (e) { if (e.code === 'NO_MODEL') { hideActivity(); openAddModel({ continuation: { chatId: V.chat.id, text } }); return true; } throw e; }
    subscribe(); emit('chats'); return true;
  } catch (e) { hideActivity(); toast(e.message, 'err'); setBusy(false); if (sent) { V.files = sent; renderAttach(); } return false; }
}
/** Label kecil "Kamera dilihat" pada pesan Live yang disertai gambar (gambarnya sendiri tidak ditampilkan). */
const addSeen = (el, kind) => { const chip = h('div', { class: 'seen-row' }, icon(kind === 'screen' ? 'screen' : 'cam'), kind === 'record' ? 'Rekaman dilihat' : kind === 'screen' ? 'Layar dilihat' : 'Kamera dilihat'); const b = el.querySelector('.bubble'); b ? b.after(chip) : el.querySelector('.ubox')?.prepend(chip); };
const userBubble = (text, images = [], ts = Date.now(), mid = '', ver = null, skills = []) => {
  const pa = parseAttachments(text);
  const imgs = images.map((src) => h('img', { class: 'shot', style: { maxHeight: '140px', display: 'block', marginBottom: '6px' }, src: /^data:/.test(src) ? src : `/api/file?path=${encodeURIComponent(src)}`, alt: 'gambar dibagikan' }));
  const bubble = pa.text || imgs.length || (skills && skills.length) ? h('div', { class: 'bubble' }, skillChips(skills), ...imgs, pa.text) : null;
  const el = h('div', { class: 'msg user' }, h('div', { class: 'ubox' }, sentRow(pa.files, { onOpen: (f) => openFile(f) }), bubble, userActs(pa.text || text, ts, ver)));
  el._text = text; if (mid) el.dataset.mid = mid;
  return el;
};

/** Baris aksi di bawah pesan pengguna: versi (‹ 1/2 ›), waktu, kirim ulang, edit, salin. Kelasnya sengaja bukan .acts (yang dibersihkan finalize). */
function userActs(text, ts, ver) {
  const btn = (ic, title, fn) => h('button', { class: 'ic-btn', title, 'aria-label': title, onclick: (e) => fn(e.currentTarget.closest('.msg.user')) }, icon(ic));
  const nav = ver && ver.n > 1 ? h('span', { class: 'vernav' },
    h('button', { class: 'ic-btn', title: 'Versi sebelumnya', 'aria-label': 'Versi sebelumnya', disabled: ver.i <= 0, onclick: (e) => switchVer(e.currentTarget.closest('.msg.user'), ver.i - 1) }, icon('back')),
    h('span', { class: 'faint small' }, `${ver.i + 1}/${ver.n}`),
    h('button', { class: 'ic-btn', title: 'Versi berikutnya', 'aria-label': 'Versi berikutnya', disabled: ver.i >= ver.n - 1, onclick: (e) => switchVer(e.currentTarget.closest('.msg.user'), ver.i + 1) }, icon('chev'))) : null;
  return h('div', { class: 'uacts' },
    nav,
    h('span', { class: 'faint small rel', 'data-ts': ts, title: new Date(ts).toLocaleString('id-ID') }, rel(ts)),
    btn('retry', 'Kirim ulang', resendUser),
    btn('edit', 'Edit pesan', editUser),
    btn('copy', 'Salin', () => { navigator.clipboard.writeText(text); toast('Tersalin', 'ok'); }));
}

function canAct() {
  if (!V?.chat) return false;
  if (V.busy) { toast('Tunggu jawaban selesai dulu', 'err'); return false; }
  return true;
}

/** Id pesan di server. Pesan yang baru dikirim belum punya id di layar, jadi dicari lewat urutannya. */
async function userMid(el) {
  if (el.dataset.mid) return el.dataset.mid;
  const users = [...V.list.querySelectorAll('.msg.user')].filter((e) => !e.closest('.pendwrap'));
  const n = users.indexOf(el);
  const c = await get(`/api/chats/${V.chat.id}`);
  const id = c.messages.filter((m) => m.role === 'user')[n]?.id;
  if (!id) throw new Error('Pesan belum tersimpan, coba lagi sebentar.');
  el.dataset.mid = id; return id;
}

async function switchVer(el, to) {
  if (!canAct()) return;
  try {
    const messageId = await userMid(el);
    await post(`/api/chats/${V.chat.id}/version`, { messageId, to });
    await load(V.chat.id);
  } catch (e) { toast(e.message, 'err'); }
}

async function resendUser(el) {
  if (!canAct()) return;
  try {
    const messageId = await userMid(el);
    showActivity();
    await post(`/api/chats/${V.chat.id}/retry`, { modelId: V.modelId, messageId });
    await load(V.chat.id); emit('chats');
  } catch (e) { hideActivity(); toast(e.message, 'err'); }
}

function editUser(el) {
  if (!canAct() || el.classList.contains('editing')) return;
  const ubox = el.querySelector('.ubox');
  const pa = parseAttachments(el._text);
  const ta = h('textarea', { class: 'uedit', value: pa.text, rows: 1, 'aria-label': 'Edit pesan' });
  const fit = () => { ta.style.height = 'auto'; ta.style.height = `${Math.min(ta.scrollHeight, 320)}px`; };
  const cancel = () => { el.classList.remove('editing'); el.replaceChildren(ubox); };
  const save = async () => {
    const t = ta.value.trim();
    if (!t) return;
    if (t === pa.text) { cancel(); return; }
    if (!canAct()) return;
    try {
      const messageId = await userMid(el);
      showActivity();
      await post(`/api/chats/${V.chat.id}/edit`, { messageId, text: withMarkers(t, pa.files), modelId: V.modelId });
      await load(V.chat.id); emit('chats');
    } catch (e) { hideActivity(); toast(e.message, 'err'); }
  };
  ta.addEventListener('input', fit);
  ta.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape') { ev.preventDefault(); cancel(); }
    else if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) { ev.preventDefault(); save(); }
  });
  el.classList.add('editing');
  el.replaceChildren(h('div', { class: 'ubox editbox' }, ta, h('div', { class: 'uedit-row' },
    h('button', { class: 'btn', onclick: cancel }, 'Batal'), h('button', { class: 'btn pri', onclick: save }, 'Kirim'))));
  fit(); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length);
}

export function mountChat(main, id) {
  teardown();
  V = { id, chat: null, refs: new Map(), es: null, busy: false, files: [], lastAssistant: null, act: null, stick: true, modelId: null };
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
  V.dock = h('div', { class: 'ap-dock' });
  V.aps = [];
  root.append(V.top, V.scroll, V.tasksBox, V.dock, V.composer);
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
  hideActivity();
  if (V?.es) V.es.close();
  clearApprovals();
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
  renderTasks(chat.run || allDone(chat.tasks) ? chat.tasks : []); // tugas yang terhenti tidak ditampilkan saat tidak ada pekerjaan berjalan
  finalize(msgs);
  if (chat.run) subscribe(); else { hideActivity(); showReview(chat.review); }
  scrollEnd(true);
}

function renderTop() {
  const chat = V.chat;
  V.top.replaceChildren(
    h('button', { class: 'ic-btn burger', onclick: toggleSidebar, 'aria-label': 'Buka/tutup sidebar', title: 'Buka/tutup sidebar (Ctrl B)' }, icon('menu')),
    chat ? h('input', { class: 'title-edit', value: chat.title, onchange: async (e) => { const t = e.target.value.trim() || chat.title; chat.title = t; await patch(`/api/chats/${chat.id}`, { title: t }); emit('chats'); }, 'aria-label': 'Judul percakapan' }) : h('h1', {}, ''),
    chat ? h('button', { class: 'ic-btn', title: 'Hapus percakapan', onclick: async () => { if (!(await confirmBox('Hapus percakapan ini?', 'Percakapan dihapus permanen.'))) return; await fetch(`/api/chats/${chat.id}`, { method: 'DELETE' }); emit('chats'); location.hash = '#/'; } }, icon('trash')) : null,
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
  if (m.role === 'user') { const ub = userBubble(m.content, [], m.ts || Date.now(), m.id, m.ver || null, m.skills || []); if (m.seen || (m.images && m.images.length)) addSeen(ub, m.seen); V.list.append(ub); return; }
  const refs = { think: null, tools: h('div'), text: h('div', { class: 'md' }), root: null, calls: new Map(), msg: m };
  const root = h('div', { class: 'msg ai' }, h('div', { class: 'body' }, refs.text, refs.tools));
  refs.root = root;
  if (m.thinking) { refs.think = makeThink(m.thinking, false); root.querySelector('.body').prepend(refs.think.el); }
  renderMd(refs.text, m.content);
  if (!m.content) refs.text.hidden = true;
  for (const c of m.toolCalls || []) addCall(refs, { callId: c.id, name: c.name, args: safeJson(c.args), desc: c.desc, status: c.status, result: c.result });
  if (m.error) refs.root.append(h('div', { class: 'callout err' }, m.error));
  V.refs.set(m.id, refs);
  V.list.append(root);
}

function safeJson(s) { if (typeof s !== 'string') return s || {}; try { return JSON.parse(s); } catch { return { _: s }; } }

/** Judul singkat blok berpikir: kalimat pertama, dipotong. */
function thinkTitle(t) {
  const line = String(t || '').split('\n').map((x) => x.replace(/[*_`#>]/g, '').trim()).find(Boolean) || '';
  const sent = (line.match(/^.{12,}?[.!?:](\s|$)/) || [line])[0].trim();
  return sent ? (sent.length > 80 ? `${sent.slice(0, 77).trimEnd()}…` : sent) : 'Proses berpikir';
}

function makeThink(text, live) {
  const tx = h('div', { class: 'tx' }, text);
  const label = h('span', {}, live ? 'Berpikir…' : thinkTitle(text));
  const dur = h('span', { class: 'faint small' });
  const sp = live ? h('span', { class: 'spin' }) : icon('brain');
  const el = h('details', { class: 'think' }, h('summary', {}, sp, label, dur, icon('chevd')), tx);
  const t0 = Date.now();
  let done = !live;
  return {
    el, tx, label, sp,
    finish() {
      if (done) return;
      done = true;
      label.textContent = thinkTitle(tx.textContent);
      dur.textContent = `· ${Math.max(1, Math.round((Date.now() - t0) / 1000))} dtk`;
      sp.replaceWith(icon('brain'));
    },
  };
}

function statusIcon(st) {
  if (st === 'done') return h('span', { class: 'st-ic ok' }, icon('check'));
  if (st === 'error' || st === 'denied') return h('span', { class: 'st-ic err' }, icon('x'));
  if (st === 'waiting') return h('span', { class: 'st-ic wait' }, icon('shield'));
  return h('span', { class: 'st-ic' }, h('span', { class: 'spin' }));
}

const IMG_RE = /\.(png|jpe?g|gif|webp|bmp|avif)$/i;
const imgUrl = (p) => `/api/file?path=${encodeURIComponent(p)}`;
const baseName = (p) => String(p).split(/[\\/]/).pop();

let pop = null;
const hidePop = () => { pop?.remove(); pop = null; };
/** Pratinjau besar saat kursor di atas thumbnail: gambar + nama berkas. */
function showPop(anchor, src, name) {
  hidePop();
  const img = h('img', { src: imgUrl(src), alt: name });
  pop = h('div', { class: 'thumb-pop', role: 'tooltip' }, img, h('div', { class: 'cap' }, name));
  document.body.append(pop);
  const r = anchor.getBoundingClientRect();
  const w = Math.min(440, window.innerWidth - 24);
  pop.style.width = `${w}px`;
  pop.style.left = `${Math.max(12, Math.min(window.innerWidth - w - 12, r.right - w))}px`;
  const place = () => { const hgt = pop?.offsetHeight || 0; pop && (pop.style.top = `${r.top - hgt - 10 < 8 ? r.bottom + 10 : r.top - hgt - 10}px`); };
  place(); img.onload = place;
}

/** Layar penuh: klik di luar gambar, tombol ×, atau Esc untuk menutup. */
function lightbox(src, name) {
  hidePop();
  const close = () => { box.remove(); document.removeEventListener('keydown', onKey); };
  const onKey = (e) => { if (e.key === 'Escape') close(); };
  const box = h('div', { class: 'lightbox', role: 'dialog', 'aria-label': name, onclick: (e) => { if (e.target === box) close(); } },
    h('button', { class: 'lb-x', title: 'Tutup (Esc)', 'aria-label': 'Tutup', onclick: close }, icon('x')),
    h('img', { src: imgUrl(src), alt: name }), h('div', { class: 'lb-cap' }, name));
  document.body.append(box); document.addEventListener('keydown', onKey);
}

function thumbOf(src, name = baseName(src)) {
  const t = h('img', { class: 'thumb', src: imgUrl(src), alt: name, loading: 'lazy', onclick: (e) => { e.preventDefault(); e.stopPropagation(); lightbox(src, name); } });
  t.addEventListener('mouseenter', () => showPop(t, src, name));
  t.addEventListener('mouseleave', hidePop);
  t.addEventListener('error', () => t.remove());
  return t;
}

/** Gambar yang terkait satu pemanggilan alat: berkas gambar yang dibaca/ditulis, gambar hasil, atau berkas gambar yang diserahkan. */
function imagesOf(name, args, result) {
  const out = [];
  if (['read_file', 'write_file', 'edit_file'].includes(name) && typeof args?.path === 'string' && IMG_RE.test(args.path)) out.push(absPath(args.path));
  for (const f of result?.images || []) out.push(f);
  for (const f of result?.files || []) if (!f.dir && IMG_RE.test(f.name || f.path || '')) out.push(f.path);
  return [...new Set(out)].filter((p) => IMG_RE.test(p)); // video hasil tidak bisa dijadikan thumbnail
}

const CAT = { run_command: 'run', read_file: 'read', list_dir: 'read', search_files: 'read', write_file: 'write', edit_file: 'write', web_search: 'web', web_fetch: 'web', present_files: 'share' };
const CAT_TXT = { run: (n) => `menjalankan ${n} perintah`, read: (n) => `membaca ${n} berkas`, write: (n) => `menulis ${n} berkas`, web: (n) => `membuka ${n} sumber web`, share: () => 'membagikan berkas' };

/** Ringkasan satu baris untuk semua alat yang dipakai satu pesan, mis. "Menjalankan 18 perintah, membaca 3 berkas dan 2 alat lain". */
function summarize(calls) {
  const n = {};
  for (const c of calls) { const k = CAT[c.name] || 'other'; n[k] = (n[k] || 0) + 1; }
  const parts = ['run', 'read', 'write', 'web', 'share'].filter((k) => n[k]).map((k) => CAT_TXT[k](n[k]));
  if (n.other) parts.push(`${n.other} alat lain`);
  let t = parts.length > 1 ? `${parts.slice(0, -1).join(', ')} dan ${parts.at(-1)}` : parts[0] || '';
  t = t.charAt(0).toUpperCase() + t.slice(1);
  const bad = calls.filter((c) => c.status === 'error' || c.status === 'denied').length;
  return bad ? `${t} · ${bad} gagal` : t;
}

function makeGroup() {
  const sp = h('span', { class: 'ag-i' }), label = h('span', { class: 'ag-t' }), ds = h('span', { class: 'ag-d' });
  const list = h('div', { class: 'ag-list' });
  const thumbs = h('span', { class: 'thumbs' });
  const el = h('details', { class: 'agroup' }, h('summary', {}, sp, label, ds, icon('chevd'), thumbs), list);
  return { el, sp, label, ds, list, thumbs };
}

function groupOf(refs) {
  if (refs.group) return refs.group;
  if (refs.turn) { // semua langkah satu giliran masuk satu kelompok yang sama, bukan satu kelompok per pesan
    const t = refs.turn;
    if (!t.group) { t.group = makeGroup(); refs.tools.append(t.group.el); if (refs.think) t.group.list.prepend(refs.think.el); }
    refs.group = t.group;
    return t.group;
  }
  refs.group = makeGroup();
  refs.tools.append(refs.group.el);
  return refs.group;
}

/**
 * Satu giliran bisa berisi beberapa pesan asisten (langkah antara + jawaban akhir). Setelah selesai, semua langkah antara
 * (judul berpikir, narasi, alat) digabung jadi satu kelompok yang bisa dibuka di atas jawaban akhir, seperti di Claude.
 */
function consolidate() {
  if (!V) return;
  const byRoot = new Map([...V.refs.values()].map((r) => [r.root, r]));
  const turns = []; let cur = [];
  for (const el of [...V.list.children]) {
    if (el.classList.contains('ai') && byRoot.has(el)) cur.push(byRoot.get(el));
    else if (el.classList.contains('user') || el.classList.contains('pendwrap')) { if (cur.length) turns.push(cur); cur = []; }
  }
  if (cur.length) turns.push(cur);
  for (const turn of turns) {
    if (turn.length < 2 || turn.some((r) => r.shared)) continue;
    const last = turn.at(-1);
    const hasFinal = !!last.msg.content && last.calls.size === 0;
    const inter = hasFinal ? turn.slice(0, -1) : turn;
    const host = hasFinal ? last : turn.at(-1);
    const g = makeGroup();
    const mrefs = { calls: new Map(), group: g };
    const stages = turn.flatMap((r) => [...r.root.querySelectorAll('.gen')]); // jangan ikut terbuang bersama pesan antara
    for (const r of inter) {
      if (r.think) g.list.append(r.think.el);
      if (r.msg.content) { r.text.classList.remove('cursor'); g.list.append(h('div', { class: 'narr' }, r.text)); }
      if (r.group) for (const row of [...r.group.list.children]) g.list.append(row);
      for (const [id, c] of r.calls) { c.refs = mrefs; mrefs.calls.set(id, c); }
      if (r !== host) r.root.remove();
      else { r.think = null; r.text = h('div', { class: 'md' }); r.text.hidden = true; r.tools.replaceChildren(); r.group = null; }
    }
    updateGroup(mrefs);
    if (g.list.querySelector('img.shot')) g.el.open = true;
    host.root.querySelector('.body').prepend(g.el);
    g.el.after(...stages);
  }
}

/** Baris ringkas: saat ada alat berjalan tampil alat itu (dengan putaran), selesai tampil ringkasan semua alat. */
function updateGroup(refs) {
  const g = refs.group;
  if (!g) return;
  const calls = [...refs.calls.values()];
  const imgs = [...new Set(calls.flatMap((c) => c.imgs || []))].slice(-3);
  if (imgs.join() !== g.imgKey) { g.imgKey = imgs.join(); g.thumbs.replaceChildren(...imgs.map((p) => thumbOf(p))); }
  const live = calls.filter((c) => c.status === 'running' || c.status === 'waiting');
  if (live.length) {
    const c = live.at(-1);
    g.sp.replaceChildren(h('span', { class: 'spin' }));
    g.label.textContent = c.status === 'waiting' ? `${toolLabel(c.name)}: menunggu izinmu` : `${toolLabel(c.name)}…`;
    g.ds.textContent = c.desc || '';
    if (c.status === 'waiting' && !g.el.open) { g.el.open = true; g.auto = true; }
  } else {
    if (g.auto) { g.el.open = false; g.auto = false; } // dibuka otomatis untuk izin: tutup lagi setelah selesai
    const bad = calls.some((c) => c.status === 'error' || c.status === 'denied');
    g.sp.replaceChildren(icon(bad ? 'warn' : 'check'));
    g.label.textContent = summarize(calls);
    g.ds.textContent = '';
  }
}

/** Pasang thumbnail di baris alat (sebelum durasi) dan ingat daftarnya untuk baris ringkas. */
function setImgs(ref, list) {
  if (!list.length || list.join() === ref.imgs.join()) return;
  ref.imgs = list;
  ref.thumbs?.remove();
  ref.thumbs = h('span', { class: 'thumbs' }, list.slice(0, 3).map((p) => thumbOf(p)));
  ref.sum.append(ref.thumbs);
}

function addCall(refs, c) {
  const nm = toolLabel(c.name);
  const desc = c.desc || argSummary(c.name, c.args);
  const out = h('pre', { hidden: true });
  const resBox = h('div');
  const isCmd = c.name === 'run_command' && typeof c.args?.command === 'string';
  const det = h('div', { class: 'det' }, h('div', { class: 'lbl' }, isCmd ? 'Perintah' : 'Argumen'), h('pre', {}, isCmd ? c.args.command : JSON.stringify(c.args, null, 2)), resBox);
  const sum = h('summary', {}, statusIcon(c.status || 'running'), icon(TOOL_ICON[c.name] || 'bolt'), h('span', { class: 'nm' }, nm), h('span', { class: 'ds' }, desc));
  if (['write_file', 'edit_file', 'read_file'].includes(c.name) && typeof c.args?.path === 'string') {
    const p = absPath(c.args.path);
    sum.append(h('button', { class: 'ic-btn', title: 'Lihat di panel samping', onclick: (e) => { e.preventDefault(); e.stopPropagation(); openFile({ path: p, name: p.split(/[\\/]/).pop() }); } }, icon('file')));
  }
  const el = h('details', { class: 'tool' }, sum, det);
  const ref = { el, sum, resBox, out, name: c.name, status: c.status || 'running', desc, refs, args: c.args, imgs: [] };
  setImgs(ref, imagesOf(c.name, c.args, null));
  refs.calls.set(c.callId, ref);
  V.callIndex ||= new Map(); V.callIndex.set(c.callId, ref);
  groupOf(refs).list.append(el);
  const kind = mediaKind(c.name, c.args);
  if (kind) { // di luar kelompok alat, supaya animasi dan hasilnya langsung terlihat
    ref.stage = createStage(kind, c.args, { live: !c.result, fileUrl: imgUrl, open: (p) => lightbox(p, baseName(p)) });
    refs.root.querySelector('.body').append(ref.stage.el);
    if (c.status === 'waiting') ref.stage.wait();
  }
  if (c.result) fillResult(ref, c.status, c.result);
  updateGroup(refs);
}

setPanelHome(() => V?.chat?.cwd || S.state.settings.workspaces?.[0] || '');
const openFile = (f) => { if (V?.shell) openTarget(V.shell, { path: f.path, name: f.name, dir: !!f.dir }); };
const fileCard = (f) => h('div', { class: 'filecard', role: 'button', tabindex: 0, title: f.path, onclick: () => openFile(f), onkeydown: (e) => { if (e.key === 'Enter') openFile(f); } },
  !f.dir && IMG_RE.test(f.name || '') ? thumbOf(f.path, f.name) : icon(f.dir ? 'folder' : 'file'), h('span', { class: 'fn' }, f.name),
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
  ref.status = status;
  ref.sum.firstChild.replaceWith(statusIcon(status));
  ref.resBox.replaceChildren(h('div', { class: 'lbl' }, status === 'done' ? 'Hasil' : 'Hasil / galat'), h('pre', {}, r.text || '(kosong)'));
  // Berkas yang diserahkan tampil sebagai kartu di akhir jawaban (lihat showShared), bukan di dalam alat.
  if (ref.name !== 'present_files') for (const f of r.files || []) ref.resBox.append(fileCard(f));
  ref.stage?.finish(status, r);
  if (!ref.stage) for (const f of r.images || []) ref.resBox.append(h('img', { class: 'shot', src: imgUrl(f), alt: 'gambar hasil', style: { cursor: 'zoom-in' }, onclick: () => lightbox(f, baseName(f)) }));
  setImgs(ref, imagesOf(ref.name, ref.args, r));
  if (r.ms != null) ref.sum.querySelector(':scope > .faint')?.remove();
  if (r.images?.length && !ref.stage) { ref.el.open = true; if (ref.refs?.group) ref.refs.group.el.open = true; }
  if (r.ms != null) ref.sum.append(h('span', { class: 'faint small' }, r.ms < 1000 ? `${r.ms} ms` : `${(r.ms / 1000).toFixed(1)} dtk`));
  if (ref.refs) updateGroup(ref.refs);
}

const rel = (ts) => {
  const d = Math.max(0, Date.now() - ts) / 1000;
  if (d < 45) return 'baru saja';
  if (d < 3600) return `${Math.round(d / 60)} menit lalu`;
  if (d < 86400) return `${Math.round(d / 3600)} jam lalu`;
  return new Date(ts).toLocaleDateString('id-ID', { day: 'numeric', month: 'short' });
};

/** Tombol aksi hanya di jawaban akhir tiap giliran (pesan yang tidak diikuti pesan asisten lain), bukan di langkah antara. */
function finalize(msgs) {
  if (!V) return;
  consolidate();
  for (const c of V.callIndex?.values() || []) c.stage?.finish('stopped'); // yang sudah selesai tidak terpengaruh
  V.list.querySelectorAll('.acts, .shared-files').forEach((e) => e.remove());
  const byRoot = new Map([...V.refs.values()].map((r) => [r.root, r]));
  const roots = [...V.list.children].filter((e) => e.classList.contains('msg'));
  roots.forEach((el, i) => {
    const r = byRoot.get(el);
    if (!r) return;
    const next = roots[i + 1];
    if (next && next.classList.contains('ai')) return;
    addActs(r);
  });
  // Berkas yang diserahkan sejak pesan pengguna terakhir: dari jalannya saat ini, atau dari pesan tersimpan.
  let files = V.runFiles || [];
  if (msgs) {
    let i = msgs.length; while (i > 0 && msgs[i - 1].role !== 'user') i--;
    files = msgs.slice(i).flatMap((m) => (m.toolCalls || []).filter((c) => c.name === 'present_files').flatMap((c) => c.result?.files || []));
  }
  showShared(files);
}

/** Laporan hasil kerja (ruang aman): daftar berkas baru/diubah, tombol Setujui, dan Tolak dengan alasan. */
function showReview(rv) {
  if (!V) return;
  V.list.querySelectorAll('.review-card').forEach((e) => e.remove());
  if (!rv || rv.status !== 'pending' || V.busy) return;
  const files = rv.files || [];
  const total = rv.total || files.length;
  const nNew = files.filter((f) => f.status === 'baru').length;
  const nMod = files.length - nNew;
  const root = String(rv.staging || '').replace(/[\\/]+$/, '');
  const id = V.chat.id;
  const rows = files.map((f) => h('button', { class: 'rv-file', title: 'Lihat berkas di panel samping', onclick: () => openFile({ path: `${root}/${f.path}`, name: f.path.split('/').pop() }) },
    h('span', { class: `rv-chip ${f.status === 'baru' ? 'new' : 'mod'}` }, f.status === 'baru' ? 'Baru' : 'Diubah'),
    h('span', { class: 'rv-name mono' }, f.path),
    h('span', { class: 'faint small' }, f.lines != null ? `${f.lines} baris` : fmtBytes(f.size || 0))));
  let mode = 'fix';
  const note = h('textarea', { rows: 3, 'aria-label': 'Alasan menolak', placeholder: 'Contoh: tombol hadiah belum menampilkan hujan, dan warna pantainya terlalu gelap.' });
  const seg = h('div', { class: 'seg' }, [['fix', 'Perbaiki yang sudah ada'], ['redo', 'Ulangi dari awal']].map(([k, l]) => h('button', { type: 'button', class: k === mode ? 'on' : '', onclick: (e) => { mode = k; seg.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === e.currentTarget)); } }, l)));
  const card = h('section', { class: 'review-card', role: 'group', 'aria-label': 'Laporan hasil kerja' });
  const lock = (on) => card.querySelectorAll('button, textarea').forEach((b) => { b.disabled = on; });
  const approve = async () => {
    lock(true);
    try { const r = await post(`/api/chats/${id}/review/approve`); toast(`${r.applied} berkas diterapkan`, 'ok'); await load(id); } catch (e) { toast(e.message, 'err'); lock(false); }
  };
  const reject = async () => {
    lock(true);
    try { await post(`/api/chats/${id}/review/reject`, { note: note.value.trim(), mode, modelId: V.modelId }); emit('chats'); await load(id); } catch (e) { toast(e.message, 'err'); lock(false); }
  };
  const form = h('div', { class: 'rv-reject', hidden: true },
    h('label', {}, 'Kenapa kamu menolak? Apa yang perlu diperbaiki?'), note, seg,
    h('div', { class: 'rv-row' }, h('button', { class: 'btn danger', onclick: reject }, 'Kirim alasan ke NeVa'), h('button', { class: 'btn', onclick: () => { form.hidden = true; actions.hidden = false; } }, 'Batal')));
  const actions = h('div', { class: 'rv-row' },
    h('button', { class: 'btn pri', onclick: approve }, icon('check'), 'Setujui & terapkan'),
    h('button', { class: 'btn danger', onclick: () => { form.hidden = false; actions.hidden = true; note.focus(); } }, 'Tolak…'),
    h('span', { class: 'faint small' }, 'Berkas lama yang tertimpa dicadangkan otomatis.'));
  card.append(
    h('div', { class: 'rv-head' }, icon('shield'), h('div', { class: 'grow' }, h('b', {}, rv.round > 1 ? `Laporan hasil kerja · revisi ${rv.round}` : 'Laporan hasil kerja'),
      h('span', { class: 'small muted' }, `${total} berkas · ${nNew} baru · ${nMod} diubah · akan diterapkan ke ${rv.target}`))),
    h('div', { class: 'rv-files' }, rows, rv.more ? h('div', { class: 'faint small rv-more' }, `+${rv.more} berkas lain`) : null),
    actions, form);
  V.list.append(card);
  scrollEnd();
}

function showShared(files) {
  const seen = new Set();
  const list = (files || []).filter((f) => f?.path && !seen.has(f.path) && seen.add(f.path));
  if (!list.length) return;
  const roots = [...V.list.querySelectorAll('.msg.ai')];
  const last = roots.at(-1);
  if (!last) return;
  const box = h('div', { class: 'shared-files' }, list.map(fileCard));
  const acts = last.querySelector('.acts');
  if (acts) acts.before(box); else last.append(box);
}

function addActs(refs) {
  const m = refs.msg;
  refs.root.querySelector('.acts')?.remove();
  if (!m.content) return;
  const s = m.stats || {};
  const key = `neva.fb.${m.id}`;
  let fb = ''; try { fb = localStorage.getItem(key) || ''; } catch { /* abaikan */ }
  const mk = (ic, title, fn, on) => h('button', { class: `ic-btn${on ? ' on' : ''}`, title, 'aria-label': title, onclick: fn }, icon(ic));
  const up = mk('thumbup', 'Jawaban membantu', () => vote('up'), fb === 'up');
  const dn = mk('thumbdn', 'Jawaban kurang tepat', () => vote('down'), fb === 'down');
  function vote(v) {
    const now = up.classList.contains('on') ? 'up' : dn.classList.contains('on') ? 'down' : '';
    const nv = now === v ? '' : v;
    up.classList.toggle('on', nv === 'up'); dn.classList.toggle('on', nv === 'down');
    try { if (nv) localStorage.setItem(key, nv); else localStorage.removeItem(key); } catch { /* abaikan */ }
    if (nv) toast('Penilaian disimpan di perangkat ini', 'ok');
  }
  const speak = mk('speaker', 'Bacakan jawaban', () => {
    const ss = window.speechSynthesis;
    if (!ss) { toast('Peramban ini tidak mendukung pembacaan suara', 'err'); return; }
    if (ss.speaking) { ss.cancel(); speak.classList.remove('on'); return; }
    const u = new SpeechSynthesisUtterance(refs.text.innerText);
    u.lang = 'id-ID'; u.onend = u.onerror = () => speak.classList.remove('on');
    speak.classList.add('on'); ss.speak(u);
  });
  const stat = [s.tokens != null ? `${s.tokens} token` : '', s.tokens && s.ms ? `${(s.tokens / (s.ms / 1000)).toFixed(1)} tok/dtk` : '', m.model || ''].filter(Boolean).join(' · ');
  refs.root.append(h('div', { class: 'acts' },
    mk('copy', 'Salin', () => { navigator.clipboard.writeText(m.content); toast('Tersalin', 'ok'); }),
    speak, up, dn, mk('retry', 'Ulangi jawaban', retry),
    m.ts ? h('span', { class: 'faint small rel', 'data-ts': m.ts, title: new Date(m.ts).toLocaleString('id-ID') }, rel(m.ts)) : null,
    stat ? h('span', { class: 'faint small' }, stat) : null));
}

// Segarkan "x menit lalu" tiap 30 dtk.
setInterval(() => { if (V) V.list.querySelectorAll('.rel[data-ts]').forEach((e) => { e.textContent = rel(+e.dataset.ts); }); }, 30000);

async function retry() {
  if (!V?.chat || V.busy) return;
  try { showActivity(); await post(`/api/chats/${V.chat.id}/retry`, { modelId: V.modelId }); await load(V.chat.id); } catch (e) { hideActivity(); toast(e.message, 'err'); }
}

// ---------- langganan kejadian ----------
function subscribe() {
  if (V.es) V.es.close();
  V.runFiles = [];
  V.turn = { calls: new Map(), group: null };
  setBusy(true);
  const es = new EventSource(`/api/chats/${V.chat.id}/events?last=0`);
  V.es = es;
  showActivity();
  es.addEventListener('ev', (e) => handle(JSON.parse(e.data)));
  es.addEventListener('none', () => { es.close(); hideActivity(); setBusy(false); });
  es.onerror = () => { /* EventSource menyambung ulang sendiri dengan Last-Event-ID */ };
}

// ---------- indikator kerja: selalu terlihat di bawah percakapan selama NeVa bekerja ----------
const ACT_SVG = `<svg viewBox="0 0 32 32" width="28" height="28" fill="none" stroke="var(--accent)" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
<path d="M8 24V8L24 24V8" stroke-width="3" opacity=".18"/>
<path d="M8 24V8L24 24V8" stroke-width="3" pathLength="100" stroke-dasharray="45 55"><animate attributeName="stroke-dashoffset" from="100" to="0" dur="1.4s" repeatCount="indefinite"/></path></svg>`;
function actMark() {
  const el = h('span', { class: 'act-mark' });
  el.innerHTML = ACT_SVG;
  if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) el.firstChild.pauseAnimations();
  return el;
}
function showActivity() {
  if (V.act) return; // sudah tampil sejak pesan dikirim: jangan mulai dari nol
  const label = h('span', { class: 'act-t' }), time = h('span', { class: 'act-s' });
  const peek = h('pre', { class: 'act-peek', hidden: true });
  const el = h('div', { class: 'col actwrap', role: 'status', 'aria-live': 'polite' },
    h('div', { class: 'act-row' }, actMark(), label, time), peek);
  const t0 = Date.now();
  const a = { el, label, time, peek, t0, last: Date.now(), timer: 0 };
  a.timer = setInterval(() => {
    const sec = Math.floor((Date.now() - a.t0) / 1000), idle = Math.floor((Date.now() - a.last) / 1000);
    time.textContent = `${sec < 60 ? `${sec} dtk` : `${Math.floor(sec / 60)} mnt ${sec % 60} dtk`}${idle >= 20 ? ` · belum ada data baru ${idle} dtk, masih menunggu` : ''}`;
  }, 1000);
  V.act = a;
  V.scroll.append(el);
  setActivity('Mengirim ke model…');
}
/** Ganti teks tahap; `preview` = potongan yang sedang ditulis model. */
function setActivity(text, preview = '') {
  const a = V?.act;
  if (!a) return;
  a.last = Date.now();
  a.el.hidden = false;
  if (a.label.textContent !== text) a.label.textContent = text;
  a.peek.hidden = !preview;
  a.peek.textContent = preview;
  if (preview) a.peek.scrollTop = a.peek.scrollHeight;
  scrollEnd();
}
/** Sembunyikan sementara: tampilan proses bawaan (berpikir, alat, jawaban) sudah terlihat, jangan dobel. */
function quietActivity() { if (V?.act) { V.act.last = Date.now(); V.act.el.hidden = true; } }
function hideActivity() {
  if (!V?.act) return;
  clearInterval(V.act.timer);
  V.act.el.remove();
  V.act = null;
}
const DRAFT_VERB = { write_file: 'Menulis berkas', edit_file: 'Mengubah berkas', run_command: 'Menyusun perintah', update_tasks: 'Menyusun daftar tugas', present_files: 'Menyiapkan berkas untukmu' };
const unesc = (s) => String(s || '').replace(/\\n/g, '\n').replace(/\\t/g, '  ').replace(/\\(["\\])/g, '$1');
function draftActivity(ev) {
  const verb = DRAFT_VERB[ev.name] || `Menyiapkan: ${toolLabel(ev.name)}`;
  setActivity(`${verb}… · ${Number(ev.chars || 0).toLocaleString('id-ID')} karakter`, unesc(ev.tail));
}

let raf = 0;
function schedule(refs) { if (refs._d) return; refs._d = true; requestAnimationFrame(() => { refs._d = false; renderMd(refs.text, refs.msg.content); refs.text.classList.add('cursor'); scrollEnd(); }); }

function handle(ev) {
  if (!V) return;
  switch (ev.type) {
    case 'status': setActivity(ev.text || 'Menunggu balasan model…'); break;
    case 'tool_draft': draftActivity(ev); break;
    case 'assistant_start': {
      setActivity('Menunggu balasan model…');
      const m = { id: ev.id, role: 'assistant', content: '', thinking: '', toolCalls: [], ts: Date.now() };
      V.turn ||= { calls: new Map(), group: null };
      const refs = { think: null, tools: h('div'), text: h('div', { class: 'md' }), calls: V.turn.calls, msg: m, turn: V.turn, shared: true };
      refs.text.hidden = true;
      const root = h('div', { class: 'msg ai' }, h('div', { class: 'body' }, refs.text, refs.tools));
      refs.root = root; V.refs.set(ev.id, refs); V.lastAssistant = ev.id;
      V.list.append(root); scrollEnd();
      break;
    }
    case 'text': { const r = V.refs.get(ev.id); if (!r) break; quietActivity(); r.msg.content += ev.delta; r.text.hidden = false; r.think?.finish?.(); schedule(r); chatBus.emit({ type: 'text', id: ev.id, full: r.msg.content }); break; }
    case 'thinking': {
      const r = V.refs.get(ev.id); if (!r) break;
      quietActivity();
      if (!r.think) { r.think = makeThink('', true); const tg = r.turn?.group; if (tg) tg.list.append(r.think.el); else r.root.querySelector('.body').prepend(r.think.el); r.think.el.open = true; }
      r.msg.thinking += ev.delta; r.think.tx.textContent = r.msg.thinking; scrollEnd(); break;
    }
    case 'assistant_end': {
      const r = V.refs.get(ev.id); if (!r) break;
      quietActivity();
      r.text.classList.remove('cursor'); if (r.msg.content) renderMd(r.text, r.msg.content);
      if (r.think) { r.think.finish(); r.think.el.open = false; }
      r.msg.stats = ev.stats; chatBus.emit({ type: 'assistant_end', id: ev.id, full: r.msg.content }); break;
    }
    case 'tool_call': quietActivity(); chatBus.emit({ type: 'tool', label: toolLabel(ev.name) }); { const r = V.refs.get(V.lastAssistant); if (r) addCall(r, { callId: ev.callId, name: ev.name, args: ev.args, desc: ev.desc, status: 'running' }); scrollEnd(); break; }
    case 'approval': quietActivity(); showApproval(ev); chatBus.emit({ type: 'approval', label: toolLabel(ev.name), danger: !!ev.danger, detail: argSummary(ev.name, ev.args), answer: (d) => post(`/api/chats/${V.chat.id}/approve`, { id: ev.id, decision: d }).then(() => dropApproval(ev.callId)) }); break;
    case 'skill_pick': showSkillPick(ev); break;
    case 'media_pick': showMediaPick(ev); break;
    case 'tool_waiting': { const c = V.callIndex?.get(ev.callId); if (c) { c.status = 'waiting'; c.sum.firstChild.replaceWith(statusIcon('waiting')); c.stage?.wait(); updateGroup(c.refs); } break; }
    case 'tool_running': { const c = V.callIndex?.get(ev.callId); if (c) { quietActivity(); c.status = 'running'; c.sum.firstChild.replaceWith(statusIcon('running')); c.stage?.run(); updateGroup(c.refs); } break; }
    case 'tool_output': { quietActivity(); const c = V.callIndex?.get(ev.callId); if (c) { if (!c.live) { c.live = h('pre', {}); c.resBox.append(h('div', { class: 'lbl' }, 'Keluaran langsung'), c.live); } c.live.textContent = (c.live.textContent + ev.delta).slice(-6000); } break; }
    case 'tool_result': { const c = V.callIndex?.get(ev.callId); if (c) { fillResult(c, ev.status, ev.result); setActivity('Menunggu langkah berikutnya…'); if (ev.result.files?.length) { if (c.name === 'present_files') V.runFiles.push(...ev.result.files); openFile(ev.result.files[0]); } } dropApproval(ev.callId); break; }
    case 'tasks': renderTasks(ev.tasks); break;
    case 'review': V.review = ev.review; break;
    case 'done': {
      hideActivity(); V.es?.close(); V.es = null; setBusy(false);
      if (V.tasks?.length && !allDone(V.tasks)) renderTasks([]); // pekerjaan berhenti → daftar berputar disembunyikan (tersimpan, kembali bila diminta lanjut)
      clearApprovals();
      finalize();
      if (!ev.error) showReview(V.review);
      V.review = null;
      chatBus.emit({ type: 'done', error: ev.error || null, outcome: ev.outcome, fulls: Object.fromEntries([...V.refs].map(([k, r]) => [k, r.msg.content || ''])) });
      if (ev.error) V.list.append(h('div', { class: 'callout err' }, h('div', {}, ev.error), h('button', { class: 'btn sm', style: { marginTop: '8px' }, onclick: (e) => { e.currentTarget.closest('.callout').remove(); ask('lanjutkan'); } }, 'Lanjutkan')));
      else if (ev.outcome === 'max_steps') V.list.append(h('div', { class: 'callout warn' }, 'Berhenti: batas langkah tercapai. Tulis "lanjutkan" untuk meneruskan.'));
      else if (ev.outcome === 'length') V.list.append(h('div', { class: 'callout warn' }, 'Jawaban terpotong karena batas konteks. Naikkan ukuran konteks model di halaman Model.'));
      emit('chats'); get(`/api/chats/${V.chat.id}`).then((c) => { if (V && V.chat?.id === c.id) { V.chat.title = c.title; renderTop(); } });
      break;
    }
  }
}

function showSkillPick(ev) {
  const r = V.refs.get(V.lastAssistant);
  const box = skillPickCard(ev, (ids) => post(`/api/chats/${V.chat.id}/approve`, { id: ev.id, decision: JSON.stringify(ids) }));
  const host = V.callIndex?.get(ev.callId)?.el;
  if (host) { host.after(box); host.closest('details.agroup')?.setAttribute('open', ''); } else (r?.root || V.list).append(box);
  scrollEnd();
}

function showMediaPick(ev) {
  const r = V.refs.get(V.lastAssistant);
  const box = mediaPickCard(ev, (a) => post(`/api/chats/${V.chat.id}/approve`, { id: ev.id, decision: JSON.stringify(a) }));
  const host = V.callIndex?.get(ev.callId)?.el;
  if (host) { host.after(box); host.closest('details.agroup')?.setAttribute('open', ''); } else (r?.root || V.list).append(box);
  scrollEnd();
}

const APPROVE_TITLE = {
  run_command: 'NeVa ingin menjalankan perintah', write_file: 'NeVa ingin menulis berkas', edit_file: 'NeVa ingin mengubah berkas',
  read_file: 'NeVa ingin membaca berkas', list_dir: 'NeVa ingin melihat isi folder', search_files: 'NeVa ingin mencari di berkas',
  web_fetch: 'NeVa ingin membuka halaman web', web_search: 'NeVa ingin mencari di web', launch_app: 'NeVa ingin menjalankan aplikasi',
  open_path: 'NeVa ingin membuka sesuatu', screenshot: 'NeVa ingin mengambil tangkapan layar', send_keys: 'NeVa ingin mengirim tombol',
  box_exec: 'NeVa ingin menjalankan perintah di ruang kerja', box_import: 'NeVa ingin memindahkan berkas ke ruang kerja', box_export: 'NeVa ingin mengeluarkan berkas dari ruang kerja',
};

// Izin tampil sebagai panel di atas kotak tulis (antrean bila ada beberapa); di alur chat tinggal penanda kecil.
function showApproval(ev) {
  const r = V.refs.get(V.lastAssistant);
  const detail = ev.name === 'run_command' ? ev.args.command : ev.name === 'write_file' ? `${ev.args.path}\n— ${String(ev.args.content || '').length} karakter —\n${String(ev.args.content || '').slice(0, 600)}` : JSON.stringify(ev.args, null, 2);
  const item = { callId: ev.callId, ev, detail, pill: null, panel: null };
  item.pill = h('button', { type: 'button', class: 'ap-pill', id: 'ap-' + ev.callId, onclick: () => { V.dock.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); item.panel?.focusReply(); } }, h('i'), 'Butuh masukanmu');
  const host = V.callIndex?.get(ev.callId)?.el;
  if (host) { host.after(item.pill); host.closest('details.agroup')?.setAttribute('open', ''); } else (r?.root || V.list).append(item.pill);
  V.aps.push(item);
  renderDock();
  scrollEnd();
}

function renderDock() {
  if (!V?.dock) return;
  V.aps[0]?.panel?.destroy();
  V.dock.replaceChildren();
  const item = V.aps[0];
  if (!item) return;
  const { ev } = item;
  const o = { title: APPROVE_TITLE[ev.name] || `NeVa ingin memakai: ${toolLabel(ev.name)}`, reason: ev.reason || 'NeVa ingin menjalankan tindakan ini.', detail: item.detail, danger: !!ev.danger, canAlways: !(ev.danger || ev.name === 'run_command') };
  const chat = V.chat;
  item.panel = approvalPanel(o, async (d) => {
    await post(`/api/chats/${chat.id}/approve`, { id: ev.id, decision: d }).catch((e) => toast(e.message, 'err'));
    dropApproval(ev.callId);
    V?.ta?.focus();
  }, { index: 0, total: V.aps.length });
  V.dock.append(item.panel.el);
}

function dropApproval(callId) {
  document.getElementById('ap-' + callId)?.remove();
  if (!V?.aps) return;
  const i = V.aps.findIndex((x) => x.callId === callId);
  if (i < 0) return;
  V.aps[i].panel?.destroy();
  V.aps.splice(i, 1);
  renderDock();
}

function clearApprovals() {
  if (!V?.aps) return;
  V.aps.forEach((x) => { x.panel?.destroy(); document.getElementById('ap-' + x.callId)?.remove(); });
  V.aps = [];
  V.dock?.replaceChildren();
}

// Sama persis dengan taskpark::is_continue di Rust (pesan pendek: kata lanjut di mana saja; panjang: di 6 kata pertama).
function isContinue(text) {
  const t = String(text || '').trim().toLowerCase();
  if (!t) return false;
  const all = t.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const w = [...t].length <= 60 ? all : all.slice(0, 6);
  const ONE = ['lanjut', 'lanjutkan', 'lanjutin', 'teruskan', 'terusin', 'continue', 'resume', 'retry', 'ulangi', 'gas', 'lanjutkeun'];
  if (w.some((x, i) => ONE.includes(x) && w[i + 1] !== 'usia')) return true;
  return w.some((x, i) => [['coba', 'lagi'], ['go', 'on'], ['kerjakan', 'lagi'], ['terus', 'kerjakan']].some(([a, b]) => x === a && w[i + 1] === b));
}
const allDone = (tasks) => !!tasks?.length && tasks.every((t) => t.status === 'completed');

function renderTasks(tasks) {
  V.tasks = tasks;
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
  V.attachRow = h('div', { class: 'attach-row ac', hidden: true });
  V.pins = []; V.pinRow = h('div', { class: 'attach-row', hidden: true }); V.paintPins = () => renderPins(V.pinRow, V.pins, V.paintPins);
  V.modelPill = h('button', { class: 'pill', onclick: (e) => pickModel(e.currentTarget) });
  V.modePill = h('button', { class: 'pill', onclick: (e) => pickMode(e.currentTarget) });
  V.dirPill = h('button', { class: 'pill', title: 'Folder kerja', onclick: pickDir });
  V.sendBtn = h('button', { class: 'send', title: 'Kirim', onclick: () => (V.busy ? stop() : submit()) }, icon('send'));
  const fileIn = h('input', { type: 'file', multiple: true, hidden: true, onchange: async (e) => { await attach([...e.target.files]); e.target.value = ''; } });
  const composer = h('div', { class: 'composer' },
    V.pinRow, V.attachRow, V.ta,
    h('div', { class: 'cbar' },
      h('button', { class: 'ic-btn', title: 'Lampirkan berkas', onclick: () => fileIn.click() }, icon('clip')), fileIn,
      h('button', { class: 'ic-btn', title: 'Pilih skill (atau ketik /)', 'aria-label': 'Pilih skill', onclick: () => V.slash?.open() }, icon('bolt')),
      V.dirPill, V.modePill, h('span', { class: 'sp' }), modePicker(),
      dictationButton(V.ta), V.sendBtn));
  const wrap = h('div', { class: 'composer-wrap' }, composer,
    h('div', { class: 'hint' }, 'NeVa berjalan lokal dan bisa keliru. Periksa tindakan penting sebelum mengizinkan.'));
  V.slash = createSlash({ ta: V.ta, host: composer, pins: V.pins, onPins: () => V.paintPins(), onAttach: () => fileIn.click() });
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

// Model gambar/video dari Model → Tambah model: ikut di state pengaturan (kunci API sudah dibuang server).
const mediaList = (s) => s.mediaModels || s.settings?.media?.models || [];

export function refreshPills() {
  if (!V?.modelPill) return;
  const s = S.state;
  const cur = s.models.find((m) => m.id === (V.modelId || s.settings.activeModel)) || mediaList(s).find((m) => m.id === V.modelId) || activeModel();
  const loaded = !!(cur && cur.loaded);
  V.modelPill.replaceChildren(h('span', { class: `chip led ${loaded ? 'on' : ''}`, style: { padding: 0, border: 0, width: '8px', height: '8px', borderRadius: '50%', background: loaded ? 'var(--ok)' : 'var(--faint)' } }), h('span', {}, cur ? cur.name : 'Pilih model'), icon('chevd'));
  V.modePill.replaceChildren(icon('shield'), h('span', {}, MODE_LABEL[s.settings.permissionMode]));
  const cwd = V.chat?.cwd || s.settings.workspaces[0] || '';
  V.dirPill.replaceChildren(icon('folder'), h('span', {}, cwd.split(/[\\/]/).filter(Boolean).pop() || cwd));
}

/** Isi menu model untuk tombol gabungan Mode+Model: daftar (bisa digulir) + baris tetap di bawahnya. */
export function modelMenu() {
  const s = S.state; const cur = V?.modelId || s.settings.activeModel;
  const list = [
    ...s.models.map((m) => ({ label: m.name, sub: `${m.source === 'local' ? bytes(m.size) : m.source}${m.quant ? ' · ' + m.quant : ''}`, sel: m.id === cur, run: () => switchModel(m).catch((e) => toast(e.message, 'err')) })),
    ...(V ? mediaList(s) : []).map((m) => ({ label: m.name, sub: `${m.kind === 'video' ? 'Video' : 'Gambar'} · ${m.via === 'ollama' ? 'Ollama' : m.via === 'api' ? 'API' : 'Bawaan NeVa'}`, sel: m.id === cur, run: async () => { V.modelId = m.id; if (V.chat) await patch(`/api/chats/${V.chat.id}`, { modelId: m.id }); emit('state'); } })),
  ];
  const foot = [
    { label: 'Model lokal…', sub: 'Tempel tautan GGUF Hugging Face', icon: 'plus', run: () => openAddModel({}) },
    { label: 'Kelola model', icon: 'box', run: () => { location.hash = '#/model'; } },
  ];
  return { list: list.length ? list : [{ label: 'Belum ada model', sub: 'Tambahkan lewat Model lokal…' }], foot };
}
function pickModel(anchor) { const m = modelMenu(); menu(anchor, [...m.list, '-', ...m.foot], { up: true, align: 'right' }); }
function pickMode(anchor) {
  const cur = S.state.settings.permissionMode;
  menu(anchor, [
    { label: 'Ruang aman', sub: 'Kerja otomatis di staging; kamu menyetujui laporannya', sel: cur === 'sandbox', icon: 'shield', run: () => setMode('sandbox') },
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
  const o = { onOpen: (f) => openFile(f) }, again = () => { updateSend(); renderAttach(); };   // hapus di satu baris → baris lain ikut segar
  paintAttachRow(V.attachRow, V.files, again, o);
  if (V.voiceRow) paintAttachRow(V.voiceRow, V.files, again, o);
}

document.addEventListener('neva-send', (e) => { V.ta.value = e.detail; submit(); });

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
    const sentPins = V.pins.splice(0); V.paintPins();
    if (V.list.querySelector('.hero2')) V.list.replaceChildren();
    V.list.append(userBubble(text, [], Date.now(), '', null, sentPins));
    if (V.tasks?.length && !allDone(V.tasks) && !isContinue(text)) renderTasks([]); // pesan baru yang tidak berhubungan tidak membawa tugas lama
    const doneTasks = allDone(V.tasks) ? V.tasks : null;
    if (doneTasks) renderTasks([]); // tugas lama sudah selesai; daftar baru muncul kalau model membuatnya
    if (models.length) showActivity();
    scrollEnd(true);
    if (!models.length) { // belum ada model → pasang dulu, perintah ini otomatis jalan setelahnya
      V.list.append(pendingBubble('').lastChild);
      openAddModel({ continuation: { chatId: V.chat.id, text } });
      return;
    }
    try { await post(`/api/chats/${V.chat.id}/run`, { text, modelId: V.modelId, skills: sentPins.map((p) => p.id) }); } catch (e) {
      if (e.code === 'NO_MODEL') { hideActivity(); openAddModel({ continuation: { chatId: V.chat.id, text } }); return; }
      if (doneTasks) renderTasks(doneTasks);
      V.ta.value = shown; V.files = sentFiles; renderAttach(); V.pins.push(...sentPins); V.paintPins(); throw e;
    }
    subscribe(); emit('chats');
  } catch (e) { hideActivity(); toast(e.message, 'err'); setBusy(false); }
  updateSend();
}

async function stop() { if (V?.chat) await post(`/api/chats/${V.chat.id}/stop`).catch(() => {}); }

// Perintah tertunda: begitu model selesai dipasang, server menjalankannya → tampilkan.
on('job', (j) => {
  if (!V?.chat || j.state !== 'ready' || j.continuation?.chatId !== V.chat.id) return;
  setTimeout(() => V && load(V.chat.id), 400);
});
on('state', () => refreshPills());
