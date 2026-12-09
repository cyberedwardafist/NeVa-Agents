// Pemilihan skill: menu "/" di kotak chat (sematkan skill ke pesan) dan kartu pilih skill saat NeVa menyarankan skill
// (mode Pengaturan → Skill → "Tanya dulu"). Mode "Otomatis" tidak berubah: model memuat skill sendiri lewat use_skill.
import { h, icon, toast } from './util.js';
import { get, put } from './api.js';
import { S, emit } from './store.js';

let cache = { at: 0, list: [] };
/** Skill aktif (cache 15 detik supaya menu "/" terasa instan). */
export async function enabledSkills(force = false) {
  if (!force && Date.now() - cache.at < 15000 && cache.list.length) return cache.list;
  try {
    const { skills } = await get('/api/skills');
    cache = { at: Date.now(), list: (skills || []).filter((s) => s.enabled) };
  } catch { /* simpan cache lama */ }
  return cache.list;
}

export const skillMode = () => S.state?.settings?.skillMode || 'otomatis';
export async function setSkillMode(m) {
  await put('/api/settings', { skillMode: m });
  if (S.state?.settings) S.state.settings.skillMode = m;
  emit('state');
  toast(m === 'tanya' ? 'Skill: NeVa akan menanyakan skill mana yang dipakai' : 'Skill: NeVa memuat skill yang cocok sendiri', 'ok');
}

const rank = (s, q) => {
  const n = s.name.toLowerCase(), d = (s.description || '').toLowerCase();
  if (n.startsWith(q)) return 0; if (n.includes(q)) return 1; if (d.includes(q)) return 2; return 9;
};

/**
 * Menu "/" pada textarea. `pins` = larik {id, name} yang dibagi dengan pemanggil (diubah di tempat); `onPins` dipanggil
 * setelah berubah; `onAttach` membuka pemilih berkas. Mengembalikan { open, destroy }.
 */
export function createSlash({ ta, host, pins, onPins, onAttach }) {
  let pop = null, items = [], idx = 0, tok = null, seq = 0, emptyMsg = '';
  const RX = /(^|\s)\/([^\s/]*)$/;
  const token = () => {
    if (ta.selectionStart !== ta.selectionEnd) return null;
    const pos = ta.selectionStart; const m = RX.exec(ta.value.slice(0, pos));
    return m ? { q: m[2], start: pos - m[2].length - 1, end: pos } : null;
  };
  const close = () => { pop?.remove(); pop = null; items = []; tok = null; };
  const has = (id) => pins.some((p) => p.id === id);
  function choose(it) {
    if (!it) return;
    const t = tok; close();
    if (t) { ta.value = ta.value.slice(0, t.start) + ta.value.slice(t.end).replace(/^ /, ''); ta.setSelectionRange(t.start, t.start); ta.dispatchEvent(new Event('input')); }
    if (it.kind === 'attach') { onAttach?.(); return; }
    if (it.kind === 'mode') { setSkillMode(skillMode() === 'tanya' ? 'otomatis' : 'tanya').catch((e) => toast(e.message, 'err')); ta.focus(); return; }
    const i = pins.findIndex((p) => p.id === it.skill.id);
    if (i >= 0) pins.splice(i, 1); else pins.push({ id: it.skill.id, name: it.skill.name });
    onPins?.(); ta.focus();
  }
  function paint() {
    if (!pop) return;
    pop.replaceChildren(...items.map((it, i) => {
      let body;
      if (it.kind === 'attach') body = [icon('clip'), h('div', { class: 'grow' }, h('b', {}, 'Lampirkan berkas'))];
      else if (it.kind === 'mode') body = [icon('sliders'), h('div', { class: 'grow' }, h('b', {}, `Cara skill dipakai: ${skillMode() === 'tanya' ? 'Tanya dulu' : 'Otomatis'}`), h('span', {}, skillMode() === 'tanya' ? 'NeVa menyarankan, kamu memilih. Pilih untuk beralih ke Otomatis.' : 'NeVa memuat skill yang cocok sendiri. Pilih untuk beralih ke Tanya dulu.'))];
      else body = [icon('bolt'), h('div', { class: 'grow' }, h('b', {}, it.skill.name), h('span', {}, it.skill.description || 'Tanpa deskripsi')), has(it.skill.id) ? icon('check') : null];
      return h('button', { type: 'button', class: `it${i === idx ? ' on' : ''}${it.kind === 'mode' ? ' foot' : ''}`, role: 'option', 'aria-selected': String(i === idx),
        onmousedown: (e) => e.preventDefault(), onclick: () => choose(it), onmousemove: () => { if (idx !== i) { idx = i; pop.querySelectorAll('.it').forEach((b, j) => b.classList.toggle('on', j === i)); } } }, ...body);
    }));
    if (emptyMsg) pop.prepend(h('div', { class: 'slash-empty' }, emptyMsg));
    pop.querySelector('.it.on')?.scrollIntoView({ block: 'nearest' });
  }
  async function refresh() {
    const t = token();
    if (!t) { close(); return; }
    const my = ++seq; const list = await enabledSkills();
    if (my !== seq || !token()) return;
    tok = token();
    const q = tok.q.toLowerCase();
    const hits = (q ? list.filter((s) => rank(s, q) < 9).sort((a, b) => rank(a, q) - rank(b, q) || a.name.localeCompare(b.name)) : list).slice(0, 60);
    if (q && !hits.length) { close(); return; } // mis. "/home/…": bukan perintah skill, biarkan Enter mengirim pesan
    emptyMsg = hits.length ? '' : 'Belum ada skill aktif. Pasang di Ekstensi → Skill.';
    items = [...(q ? [] : [{ kind: 'attach' }]), ...hits.map((s) => ({ kind: 'skill', skill: s })), { kind: 'mode' }];
    if (!pop) { pop = h('div', { class: 'slash-pop', role: 'listbox', 'aria-label': 'Skill', onmousedown: (e) => e.preventDefault() }); host.append(pop); idx = 0; }
    if (idx >= items.length) idx = 0;
    paint();
  }
  const onKey = (e) => {
    if (!pop || e.isComposing) return;
    const stop = () => { e.preventDefault(); e.stopImmediatePropagation(); };
    if (e.key === 'ArrowDown') { stop(); idx = (idx + 1) % items.length; paint(); }
    else if (e.key === 'ArrowUp') { stop(); idx = (idx - 1 + items.length) % items.length; paint(); }
    else if (e.key === 'Enter' || e.key === 'Tab') { stop(); choose(items[idx]); }
    else if (e.key === 'Escape') { stop(); close(); }
  };
  ta.addEventListener('keydown', onKey, true);
  ta.addEventListener('input', refresh);
  ta.addEventListener('click', refresh);
  ta.addEventListener('blur', () => setTimeout(() => { if (document.activeElement !== ta) close(); }, 150));
  return {
    /** Dari tombol: sisipkan "/" di posisi kursor lalu buka menu. */
    open() {
      ta.focus(); const p = ta.selectionStart; const before = ta.value.slice(0, p);
      const ins = before && !/\s$/.test(before) ? ' /' : '/';
      ta.setRangeText(ins, p, ta.selectionEnd, 'end'); ta.dispatchEvent(new Event('input'));
    },
    destroy() { close(); },
  };
}

/** Deretan chip skill terpilih di atas kotak chat. */
export function renderPins(row, pins, onPins) {
  row.hidden = !pins.length;
  row.replaceChildren(...pins.map((p, i) => h('span', { class: 'att pin', title: 'Skill ini dipakai untuk pesan berikutnya' }, icon('bolt'), p.name,
    h('button', { type: 'button', 'aria-label': `Lepas ${p.name}`, onclick: () => { pins.splice(i, 1); onPins?.(); } }, icon('x')))));
}

/** Chip skill di gelembung pesan pengguna. */
export const skillChips = (skills) => (skills?.length ? h('div', { class: 'skchips' }, skills.map((s) => h('span', { class: 'skchip' }, icon('bolt'), s.name))) : null);

/**
 * Kartu "pilih skill" (event skill_pick). `send(ids)` mengirim jawaban; kartu menyala dengan saran NeVa sudah tercentang,
 * pengguna boleh melepas, memilih semua saran, atau menambah skill lain (cari + centang).
 */
export function skillPickCard(ev, send) {
  const all = ev.skills || [];
  const sug = all.filter((s) => (ev.suggested || []).includes(s.id));
  const rest = all.filter((s) => !(ev.suggested || []).includes(s.id));
  const picked = new Set(sug.map((s) => s.id));
  let q = '', busy = false;
  const box = h('div', { class: 'approve skpick', id: `ap-${ev.callId}` });
  const sugBox = h('div', { class: 'sklist' }), restBox = h('div', { class: 'sklist more' });
  const count = h('span', { class: 'small muted' });
  const useBtn = h('button', { type: 'button', class: 'btn pri' });
  const row = (s) => {
    const cb = h('input', { type: 'checkbox', checked: picked.has(s.id), onchange: () => { cb.checked ? picked.add(s.id) : picked.delete(s.id); sync(); } });
    return h('label', { class: 'skopt' }, cb, h('span', { class: 'grow' }, h('b', {}, s.name), h('span', {}, s.description || 'Tanpa deskripsi')));
  };
  const rid = h('input', { class: 'inp', type: 'search', placeholder: `Cari di ${rest.length} skill lain…`, 'aria-label': 'Cari skill', oninput: (e) => { q = e.target.value.trim().toLowerCase(); paintRest(); } });
  function paintRest() {
    const hits = (q ? rest.filter((s) => `${s.name} ${s.description}`.toLowerCase().includes(q)) : rest).slice(0, 80);
    restBox.replaceChildren(...(hits.length ? hits.map(row) : [h('div', { class: 'slash-empty' }, 'Tidak ada yang cocok.')]));
  }
  function sync() {
    const n = picked.size;
    count.textContent = `${n} skill dipilih`;
    useBtn.textContent = n ? `Pakai ${n} skill` : 'Pilih minimal satu';
    useBtn.disabled = busy || !n;
  }
  const answer = async (ids) => {
    if (busy) return; busy = true; box.querySelectorAll('button,input').forEach((b) => (b.disabled = true));
    try { await send(ids); box.remove(); } catch (e) { busy = false; box.querySelectorAll('button,input').forEach((b) => (b.disabled = false)); sync(); toast(e.message, 'err'); }
  };
  useBtn.addEventListener('click', () => answer([...picked]));
  sugBox.replaceChildren(...sug.map(row));
  paintRest();
  box.append(
    h('h4', {}, icon('bolt'), 'Skill apa yang dipakai?'),
    h('div', { class: 'small muted' }, ev.reason || (sug.length ? 'NeVa menyarankan skill berikut untuk tugas ini.' : 'NeVa ingin memakai skill, tapi tidak yakin yang mana.')),
    sug.length ? h('div', { class: 'skhd' }, h('b', {}, `Disarankan NeVa (${sug.length})`), h('span', { class: 'grow' }),
      h('button', { type: 'button', class: 'btn sm', onclick: () => { sug.forEach((s) => picked.add(s.id)); sugBox.replaceChildren(...sug.map(row)); paintRest(); sync(); } }, 'Pilih semua saran'),
      h('button', { type: 'button', class: 'btn sm', onclick: () => { picked.clear(); sugBox.replaceChildren(...sug.map(row)); paintRest(); sync(); } }, 'Kosongkan')) : null,
    sug.length ? sugBox : null,
    rest.length ? h('details', { class: 'skmore', open: !sug.length }, h('summary', {}, `Tambah skill lain (${rest.length})`), rid, restBox) : null,
    h('div', { class: 'row skfoot' }, useBtn, h('button', { type: 'button', class: 'btn', onclick: () => answer([]) }, 'Lanjut tanpa skill'), h('span', { class: 'grow' }), count));
  sync();
  return box;
}
