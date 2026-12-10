// Dialog pemeriksaan keamanan: tampil hanya bila server menemukan sesuatu (409 UNSAFE).
// Lanjutkan = dikirim ulang apa adanya (force); Batal = tidak ada yang dipasang atau diubah.
import { h, icon, modal } from './util.js';
import { api, post } from './api.js';

const LEVEL = { danger: 'Berisiko tinggi', warn: 'Perlu perhatian' };
const SUBJECT = { skill: (r) => `Skill dari ${r.title}`, mcp: (r) => (r.items.length > 1 ? 'Server MCP ini' : `Server MCP “${r.title}”`), connector: (r) => `Konektor ${r.title}`, repo: (r) => `Repo ${r.title}`, api: (r) => `Alamat API ${r.title}` };

function finding(f) {
  return h('li', { class: `sfind ${f.level}` },
    h('div', { class: 'sf-top' }, h('span', { class: 'sf-tag' }, LEVEL[f.level] || f.level), h('code', { class: 'sf-where' }, f.where)),
    h('div', { class: 'sf-what' }, f.what),
    f.snippet ? h('pre', { class: 'sf-snip' }, f.snippet) : null,
    h('div', { class: 'sf-why' }, h('b', {}, 'Kenapa: '), f.why));
}

/** Tampilkan laporan; resolve true = Lanjutkan, false = Batal. */
export function safetyDialog(report) {
  return new Promise((res) => {
    let done = false;
    const finish = (v) => { if (done) return; done = true; m.close(); res(v); };
    const hasDanger = report.danger > 0;
    const counts = [report.danger ? `${report.danger} berisiko tinggi` : '', report.warn ? `${report.warn} perlu perhatian` : ''].filter(Boolean).join(' · ');
    const groups = report.items.map((it) => h('section', { class: 'sgroup' },
      report.items.length > 1 || it.name !== report.title ? h('h3', {}, it.name) : null,
      h('ul', { class: 'sflist' }, it.findings.map(finding))));
    const cancel = h('button', { class: 'btn', onclick: () => finish(false) }, 'Batal');
    const go = h('button', { class: `btn ${hasDanger ? 'danger' : 'pri'}`, onclick: () => finish(true) }, 'Lanjutkan');
    const m = modal(h('div', { class: 'safety' },
      h('div', { class: 'safety-h' }, icon('warn'), h('div', {}, h('h2', {}, 'Pemeriksaan keamanan'), h('p', { class: 'lead', style: { margin: 0 } }, `${SUBJECT[report.kind]?.(report) || report.title} tidak lolos pemeriksaan otomatis (${counts}). Baca bagian di bawah, lalu putuskan.`))),
      h('div', { class: 'sbody' }, groups),
      h('div', { class: 'callout' }, 'Lanjutkan: tetap dipasang seperti biasa. Batal: tidak ada yang dipasang atau diubah. Pemeriksaan ini berupa perkiraan otomatis, jadi bisa saja salah baca.'),
      h('div', { class: 'foot' }, cancel, go)), { onClose: () => finish(false) });
    setTimeout(() => cancel.focus(), 30); // fokus awal di Batal: Enter tidak sengaja melanjutkan
  });
}

/**
 * POST yang melewati pemeriksaan keamanan. Aman → langsung jalan seperti biasa.
 * Tidak aman → dialog; Lanjutkan mengirim ulang dengan force. Batal mengembalikan null (tidak ada yang berubah).
 */
export const postGuarded = (path, body = {}) => sendGuarded('POST', path, body);
export const patchGuarded = (path, body = {}) => sendGuarded('PATCH', path, body);
export const putGuarded = (path, body = {}) => sendGuarded('PUT', path, body);
async function sendGuarded(method, path, body) {
  try { return await api(method, path, body); } catch (e) {
    if (e.code !== 'UNSAFE' || !e.data?.report) throw e;
    const { report, token } = e.data;
    if (!(await safetyDialog(report))) {
      if (token) post(path.startsWith('/api/repos') ? '/api/repos/discard' : '/api/skills/discard', { token }).catch(() => {});
      return null;
    }
    return api(method, path, { ...body, token, force: true });
  }
}
