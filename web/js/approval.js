// Kartu izin / pertanyaan: panel yang menempel di atas kotak tulis (bukan di tengah chat).
// Susunan: judul + chevron (lipat), catatan, kotak kode yang bisa digulir, tombol Tolak (Esc) dan
// Izinkan sekali (Ctrl+Enter), serta kotak "Balas" untuk menolak sambil memberi arahan lain.
import { h, icon } from './util.js';

const MAC = /Mac|iPhone|iPad/.test(navigator.platform || '');
const MOD = MAC ? '⌘' : 'Ctrl';

/**
 * o: { title, reason, detail, danger, canAlways }
 * onAnswer(decision): 'allow' | 'always' | 'deny' | `deny:${teks balasan}`
 * opts: { compact, index, total }
 * Mengembalikan { el, focusReply, destroy }.
 */
export function approvalPanel(o, onAnswer, opts = {}) {
  const { compact = false, index = 0, total = 1 } = opts;
  let done = false;
  const answer = (d) => {
    if (done) return;
    done = true;
    root.classList.add('busy');
    root.querySelectorAll('button,input').forEach((b) => { b.disabled = true; });
    destroy();
    Promise.resolve(onAnswer(d)).catch(() => {});
  };

  const body = h('div', { class: 'apv-body' });
  const chev = h('span', { class: 'apv-chev' }, icon('chevd'));
  const head = h('button', { type: 'button', class: 'apv-head', 'aria-expanded': 'true', onclick: () => {
    const open = root.classList.toggle('closed') === false;
    head.setAttribute('aria-expanded', String(open));
  } },
    h('span', { class: 'apv-ic' }, icon(o.danger ? 'warn' : 'shield')),
    h('span', { class: 'apv-title' }, o.title),
    total > 1 ? h('span', { class: 'apv-count' }, `${index + 1} dari ${total}`) : null,
    chev);

  if (o.reason) body.append(h('div', { class: 'apv-note' }, o.reason));
  if (o.detail && !compact) body.append(h('pre', { class: 'apv-code', tabindex: 0 }, String(o.detail)));
  const kbd = (t) => h('kbd', {}, t);
  const deny = h('button', { type: 'button', class: 'apv-btn deny', onclick: () => answer('deny') }, 'Tolak', compact ? null : kbd('Esc'));
  const allow = h('button', { type: 'button', class: `apv-btn allow ${o.danger ? 'danger' : ''}`, onclick: () => answer('allow') }, 'Izinkan sekali', compact ? null : kbd(`${MOD} ⏎`));
  body.append(h('div', { class: 'apv-act' }, deny, allow));
  if (o.canAlways && !compact) {
    body.append(h('button', { type: 'button', class: 'apv-always', onclick: () => answer('always') }, 'Selalu izinkan alat ini'));
  }

  const root = h('div', { class: `apv ${o.danger ? 'danger' : ''} ${compact ? 'compact' : ''}`, role: 'alertdialog', 'aria-label': o.title }, head, body);

  let reply = null;
  if (!compact) {
    reply = h('input', { type: 'text', class: 'apv-reply-in', placeholder: 'Balas — tolak dan beri arahan lain…', 'aria-label': 'Balas', autocomplete: 'off' });
    const send = () => { const t = reply.value.trim(); if (t) answer(`deny:${t}`); };
    reply.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.ctrlKey && !e.metaKey && !e.isComposing) { e.preventDefault(); send(); }
    });
    root.append(h('div', { class: 'apv-reply' }, reply,
      h('button', { type: 'button', class: 'apv-send', title: 'Kirim balasan (tolak)', 'aria-label': 'Kirim balasan', onclick: send }, icon('send'))));
  }

  const key = (e) => {
    if (done) return;
    if (e.key === 'Escape') { e.preventDefault(); answer('deny'); }
    else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); answer('allow'); }
  };
  if (!compact) document.addEventListener('keydown', key, true);
  function destroy() { document.removeEventListener('keydown', key, true); }

  return { el: root, focusReply: () => reply?.focus(), destroy };
}
