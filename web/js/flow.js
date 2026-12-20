// Layar pemasangan satu halaman (tanpa pop-up).
// Alur: isi form -> proses (mengambil, mengekstrak, memeriksa, menyusun catatan) -> catatan temuan -> Setujui / Tolak.
// Berhasil atau ditolak: kembali ke awal. Panah di kiri atas = kembali (ditahan selama proses berjalan).
import { h, icon, toast } from './util.js';

const LEVEL = { danger: 'Berisiko tinggi', warn: 'Perlu perhatian' };
const SUBJECT = {
  skill: (r) => `Skill dari ${r.title}`, mcp: (r) => (r.items.length > 1 ? 'Server MCP ini' : `Server MCP “${r.title}”`),
  connector: (r) => `Konektor ${r.title}`, repo: (r) => `Repo ${r.title}`, api: (r) => `Alamat API ${r.title}`,
};

const finding = (f) => h('li', { class: `sfind ${f.level}` },
  h('div', { class: 'sf-top' }, h('span', { class: 'sf-tag' }, LEVEL[f.level] || f.level), h('code', { class: 'sf-where' }, f.where)),
  h('div', { class: 'sf-what' }, f.what),
  f.snippet ? h('pre', { class: 'sf-snip' }, f.snippet) : null,
  h('div', { class: 'sf-why' }, h('b', {}, 'Kenapa: '), f.why));

const counts = (r) => [r.danger ? `${r.danger} berisiko tinggi` : '', r.warn ? `${r.warn} perlu perhatian` : ''].filter(Boolean).join(' · ');
export const subjectOf = (r) => SUBJECT[r.kind]?.(r) || r.title;

/** Isi catatan: ringkasan + temuan per bagian. */
export function reportView(report) {
  const bad = report.danger > 0;
  return h('section', { class: 'flow-card flow-report' },
    h('div', { class: `flow-report-h ${bad ? 'danger' : ''}` }, icon('warn'),
      h('div', {}, h('b', {}, 'Catatan pemeriksaan keamanan'),
        h('p', {}, `${subjectOf(report)} tidak lolos pemeriksaan otomatis (${counts(report)}). Baca temuan di bawah, lalu putuskan. Pemeriksaan ini berupa perkiraan otomatis, jadi bisa saja salah baca.`))),
    ...report.items.map((it) => h('section', { class: 'sgroup' },
      report.items.length > 1 || it.name !== report.title ? h('h3', {}, it.name) : null,
      h('ul', { class: 'sflist' }, it.findings.map(finding)))));
}

const stepIc = () => h('span', { class: 'fs-ic' }, icon('check', 'ok'), icon('x', 'no'), icon('warn', 'wn'));
function stepList(labels) {
  const rows = labels.map((l) => { const sub = h('span', {}, ''); const li = h('li', { class: 'pend' }, stepIc(), h('div', { class: 'fs-t' }, h('b', {}, l), sub)); return { li, sub }; });
  const ul = h('ol', { class: 'flow-steps' }, rows.map((r) => r.li));
  const set = (i, state, note) => { const r = rows[i]; if (!r) return; r.li.className = state; if (note != null) r.sub.textContent = note; };
  const add = (label) => { const sub = h('span', {}, ''); const li = h('li', { class: 'pend' }, stepIc(), h('div', { class: 'fs-t' }, h('b', {}, label), sub)); ul.append(li); rows.push({ li, sub }); return rows.length - 1; };
  return { ul, set, add, rows };
}

const topBar = (title, sub, onBack) => {
  const back = h('button', { class: 'flow-back', type: 'button', title: 'Kembali', 'aria-label': 'Kembali', onclick: onBack }, icon('back'));
  return { back, el: h('div', { class: 'flow-top' }, back, h('h2', {}, title, sub ? h('span', { class: 'fl-sub' }, sub) : null)) };
};

/**
 * Layar pemasangan di dalam `host` (isi host diganti sementara).
 * cfg: { title, lead, form (Node), focus (Node), submitLabel, steps (array | fn), validate(), prepare?(note)->Promise,
 *        request(extra)->Promise (melempar e.code==='UNSAFE' bila perlu keputusan), discard(token), doneMsg(r), onDone?(r), onExit() }
 */
export function installFlow(host, cfg) {
  const page = host.closest?.('.page');
  page?.classList.add('in-flow');
  let busy = false; let finished = false;
  const view = h('div', { class: 'flow' });
  const leave = () => { if (finished) return; finished = true; document.removeEventListener('keydown', onKey); page?.classList.remove('in-flow'); cfg.onExit?.(); };
  const onKey = (e) => { if (e.key === 'Escape' && !busy && host.isConnected && !document.querySelector('.selmenu, .flow-takeover')) { e.preventDefault(); back(); } };
  document.addEventListener('keydown', onKey);
  let back = leave;

  // ---------- fase 1: form ----------
  function showForm(errText) {
    back = leave; busy = false;
    const bar = topBar(cfg.title, null, () => back());
    const go = h('button', { class: 'btn pri', type: 'button' }, cfg.submitLabel || 'Pasang');
    go.onclick = () => submit();
    view.replaceChildren(bar.el, cfg.lead ? h('p', { class: 'lead' }, cfg.lead) : null,
      h('div', { class: 'flow-card' }, errText ? h('div', { class: 'callout err flow-err' }, errText) : null, cfg.form),
      h('div', { class: 'flow-bar' }, h('button', { class: 'btn', type: 'button', onclick: () => back() }, 'Batal'), go));
    host.replaceChildren(view);
    setTimeout(() => cfg.focus?.focus?.(), 40);
  }

  // ---------- fase 2: proses ----------
  async function submit() {
    const bad = cfg.validate?.(); if (bad) return toast(bad, 'err');
    const labels = [...(typeof cfg.steps === 'function' ? cfg.steps() : cfg.steps)];
    const hasPrep = !!cfg.prepare; const checkIdx = labels.length - 1;
    const all = [...labels, 'Menyusun catatan'];
    busy = true; back = () => {};
    const bar = topBar(cfg.title, 'Sedang diproses…', () => {}); bar.back.disabled = true;
    const sl = stepList(all);
    const bottom = h('div', { class: 'flow-bar' }, h('span', { class: 'grow' }, 'Mohon tunggu. Tombol kembali aktif lagi setelah proses selesai.'));
    view.replaceChildren(bar.el, h('div', { class: 'flow-card' }, sl.ul), bottom);
    // Server memproses unduh, ekstrak, dan periksa dalam satu permintaan, jadi langkah maju sesuai perkiraan waktu
    // dan langkah terakhir (memeriksa) hanya selesai setelah server benar-benar menjawab.
    let cur = 0; sl.set(0, 'act');
    const tick = setInterval(() => { if (cur < checkIdx) { sl.set(cur, 'done'); cur += 1; sl.set(cur, 'act'); } }, 1100);
    const settle = (note) => { clearInterval(tick); for (let i = 0; i < all.length - 1; i += 1) sl.set(i, 'done'); sl.set(all.length - 1, 'act'); return new Promise((r) => setTimeout(r, 450)).then(() => { if (note) sl.set(all.length - 1, 'done', note); }); };
    try {
      if (hasPrep) await cfg.prepare((n) => sl.set(0, 'act', n));
      const res = await cfg.request({});
      await settle('Tidak ada temuan: semua lolos.'); sl.set(all.length - 1, 'done', 'Tidak ada temuan: semua lolos.');
      await finish(res);
    } catch (e) {
      if (e.code === 'UNSAFE' && e.data?.report) {
        await settle(null);
        const rep = e.data.report;
        sl.set(all.length - 1, rep.danger ? 'fail' : 'warn', `${counts(rep)}. Catatan ada di bawah.`);
        return review(rep, e.data.token, sl, bar, all);
      }
      clearInterval(tick);
      sl.set(cur, 'fail', e.message);
      fail(e.message, sl);
    }
  }

  async function finish(res) {
    toast(cfg.doneMsg ? cfg.doneMsg(res) : 'Selesai', 'ok');
    try { await cfg.onDone?.(res); } catch { /* segarkan daftar saja gagal: tidak mengubah hasil */ }
    busy = false; leave();
  }

  function fail(msg, sl) {
    busy = false; back = () => showForm();
    const bar = view.querySelector('.flow-top');
    view.querySelector('.flow-back').disabled = false; view.querySelector('.flow-back').onclick = () => showForm();
    bar.querySelector('.fl-sub')?.remove();
    const bottom = view.querySelector('.flow-bar');
    bottom.replaceChildren(h('span', { class: 'grow' }, 'Tidak ada yang berubah.'), h('button', { class: 'btn', type: 'button', onclick: () => leave() }, 'Kembali ke daftar'), h('button', { class: 'btn pri', type: 'button', onclick: () => showForm() }, 'Ubah dan coba lagi'));
    void sl; void msg;
  }

  // ---------- fase 3: catatan + keputusan ----------
  function review(report, token, sl, bar) {
    busy = false;
    const reject = () => { if (token) cfg.discard?.(token); toast('Ditolak. Tidak ada yang dipasang atau diubah.'); leave(); };
    back = reject;
    const bk = view.querySelector('.flow-back'); bk.disabled = false; bk.onclick = reject;
    bar.el.querySelector('.fl-sub')?.remove();
    const approve = h('button', { class: `btn pri ${report.danger ? 'danger' : ''}`, type: 'button' }, 'Setujui dan pasang');
    const no = h('button', { class: 'btn', type: 'button', onclick: reject }, 'Tolak');
    const bottom = h('div', { class: 'flow-bar' }, h('span', { class: 'grow' }, 'Setujui: tetap dipasang. Tolak: tidak ada yang dipasang atau diubah.'), no, approve);
    view.querySelector('.flow-bar').replaceWith(bottom);
    view.querySelector('.flow-card').after(reportView(report));
    view.querySelector('.flow-report').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    setTimeout(() => no.focus(), 40); // fokus awal di Tolak agar Enter tidak sengaja menyetujui
    approve.onclick = async () => {
      busy = true; back = () => {}; bk.disabled = true; approve.disabled = true; no.disabled = true;
      const last = sl.add(cfg.installLabel || 'Memasang'); sl.set(last, 'act');
      try {
        const res = await cfg.request({ token, force: true });
        sl.set(last, 'done', 'Terpasang.'); await new Promise((r) => setTimeout(r, 450)); await finish(res);
      } catch (e) {
        sl.set(last, 'fail', e.message); busy = false; bk.disabled = false; no.disabled = false;
        back = leave; bk.onclick = leave; no.textContent = 'Kembali ke daftar'; no.onclick = leave; approve.remove();
      }
    };
  }

  showForm();
  return { close: leave, submit: () => { if (!busy) submit(); } };
}

/** Layar penuh untuk pemeriksaan keamanan di luar halaman Ekstensi. Resolve true = Setujui, false = Tolak. */
export function safetyScreen(report) {
  return new Promise((res) => {
    const main = document.getElementById('main');
    const hidden = [...main.children].map((c) => [c, c.style.display]); hidden.forEach(([c]) => { c.style.display = 'none'; });
    let done = false;
    const finish = (v) => { if (done) return; done = true; document.removeEventListener('keydown', key); view.remove(); hidden.forEach(([c, d]) => { c.style.display = d; }); res(v); };
    const key = (e) => { if (e.key === 'Escape') finish(false); };
    document.addEventListener('keydown', key);
    const bar = topBar('Pemeriksaan keamanan', null, () => finish(false));
    const no = h('button', { class: 'btn', type: 'button', onclick: () => finish(false) }, 'Tolak');
    const yes = h('button', { class: `btn pri ${report.danger ? 'danger' : ''}`, type: 'button', onclick: () => finish(true) }, 'Setujui dan lanjutkan');
    const view = h('div', { class: 'flow flow-takeover' }, bar.el, reportView(report),
      h('div', { class: 'flow-bar' }, h('span', { class: 'grow' }, 'Setujui: tetap dipasang seperti biasa. Tolak: tidak ada yang dipasang atau diubah.'), no, yes));
    main.append(view);
    setTimeout(() => no.focus(), 40);
  });
}
