// Instalasi tahap 2: alat dasar (Python, Node.js + npm, uv, Git) WAJIB, ditambah mesin & model yang tercentang
// bawaan tetapi boleh dilepas. Yang dilepas tidak dijalankan dan tetap dipasang manual seperti biasa.
import { h, icon, brandLockup, bytes, toast } from './util.js';
import { get, post } from './api.js';

const GROUP = { mesin: 'Mesin model', suara: 'Suara', media: 'Gambar & video', ruang: 'Ruang kerja' };
const clock = (ms) => { const s = Math.round((ms || 0) / 1000); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };

// `remote: true` = memasang di laptop 2 lewat laptop utama (rute /api/lan/helper/provision); layar dan alurnya sama.
export function runProvision(state, { manual = false, remote = false } = {}) {
  const API = remote
    ? { status: '/api/lan/helper/provision', start: '/api/lan/helper/provision', cancel: '/api/lan/helper/provision/cancel', skip: null }
    : { status: '/api/provision', start: '/api/provision/start', cancel: '/api/provision/cancel', skip: '/api/provision/skip' };
  return new Promise(async (resolve) => {
    let info;
    try { info = await get(API.status); } catch (e) { toast(e.message, 'err'); resolve(); return; }
    const byId = Object.fromEntries(info.items.map((i) => [i.id, i]));
    const sel = new Set(info.items.filter((i) => i.available && (i.required || i.checked)).map((i) => i.id));
    let phase = info.run?.running ? 'run' : 'pick';
    let timer = null;

    const card = h('div', { class: 'setup-card prov-card' });
    const scrim = h('div', { class: 'setup-scrim' }, card);
    const close = () => { clearInterval(timer); scrim.remove(); resolve(); };
    const skip = async () => { if (API.skip) { try { await post(API.skip); } catch { /* tetap lanjut */ } } close(); };

    const poll = () => {
      clearInterval(timer);
      timer = setInterval(async () => {
        try {
          info = await get(API.status);
          if (!info.run.running) { clearInterval(timer); phase = 'done'; }
          draw();
        } catch { /* sambungan sesaat putus: coba lagi di putaran berikut */ }
      }, 1000);
    };

    const start = async () => {
      try { info.run = (await post(API.start, { items: [...sel] })); phase = 'run'; draw(); poll(); }
      catch (e) { toast(e.message, 'err'); }
    };

    const head = (title, lead) => [
      h('div', { class: 'setup-brand' }, brandLockup('lg')),
      h('h2', {}, title),
      h('p', { class: 'lead' }, lead),
    ];

    // ---------------------------------------------------------------- pilih
    const rowPick = (it) => {
      // Sudah terpasang: tanda centang hijau saja, tanpa kotak pilihan.
      if (it.installed) {
        return h('div', { class: 'prov-row installed' }, h('span', { class: 'pg ok' }, icon('check')),
          h('div', { class: 'prov-main' }, h('div', { class: 'prov-name' }, h('b', {}, it.label), h('span', { class: 'tag ok' }, 'sudah terpasang')),
            h('div', { class: 'small muted' }, it.installed)));
      }
      const locked = it.required || !it.available || !!it.installed;
      const cb = h('input', { type: 'checkbox', checked: sel.has(it.id), disabled: locked, onchange: (e) => { if (e.target.checked) sel.add(it.id); else sel.delete(it.id); draw(); } });
      return h('label', { class: `prov-row ${locked ? 'locked' : ''} ${sel.has(it.id) ? 'on' : ''}` }, cb,
        h('div', { class: 'prov-main' },
          h('div', { class: 'prov-name' }, h('b', {}, it.label),
            it.required ? h('span', { class: 'tag' }, 'wajib') : (GROUP[it.group] ? h('span', { class: 'tag' }, GROUP[it.group]) : null),
            !it.available ? h('span', { class: 'tag' }, 'tidak tersedia di sistem ini') : null),
          h('div', { class: 'small muted' }, it.desc)),
        h('span', { class: 'prov-size' }, it.size));
    };

    const drawPick = () => {
      const need = [...sel].reduce((n, id) => n + (byId[id].installed ? 0 : byId[id].bytes), 0);
      const free = info.free;
      const tight = free != null && need > free * 0.95;
      const req = info.items.filter((i) => i.required);
      const opt = info.items.filter((i) => !i.required);
      const optOn = opt.filter((i) => i.available && !i.installed);
      const count = [...sel].filter((id) => !byId[id].installed).length;
      const have = info.items.filter((i) => i.available && i.installed).length;
      const miss = info.items.filter((i) => i.available && !i.installed).length;
      card.replaceChildren(
        ...head(remote ? 'Pasang kelengkapan di laptop 2' : have ? 'Lengkapi yang belum terpasang' : 'Instalasi tahap 2: siapkan semuanya', remote ? `Kelengkapan dipasang di laptop 2 (folder NeVa di sana), dikerjakan oleh NeVa laptop 2 sementara kamu memantau progresnya dari sini. Alat dasar wajib ikut. Model AI tetap di laptop ini, jadi llama.cpp dan Ollama tidak dicentang.${have ? ` Sudah terpasang: ${have}, belum: ${miss}.` : ''}` : `Supaya NeVa langsung siap pakai tanpa pasang ini-itu satu per satu, kelengkapan dipasang sekarang ke folder NeVa. Alat dasar wajib ikut dan sudah dicek. Mesin dan model yang belum terpasang tercentang; lepas yang tidak kamu perlukan, nanti bisa dipasang manual dari Pengaturan.${have ? ` Sudah terpasang: ${have}, belum: ${miss}.` : ''}`),
        h('div', { class: `prov-disk ${tight ? 'warn' : ''}` }, icon('hdd'),
          h('div', {}, h('b', {}, `Perkiraan unduhan & ruang: ${bytes(need)}`), h('div', { class: 'small muted' }, `${info.dir || '—'}${free != null ? ` · ${bytes(free)} kosong` : ''}`),
            tight ? h('div', { class: 'small' }, 'Ruang kosong mungkin tidak cukup. Lepas beberapa mesin besar atau pindahkan lokasi data.') : null)),
        h('div', { class: 'prov-sec' }, h('h3', {}, 'Alat dasar'), h('span', { class: 'small muted' }, 'Wajib, tidak bisa dilepas')),
        h('div', { class: 'prov-list' }, req.map(rowPick)),
        h('div', { class: 'prov-sec' }, h('h3', {}, 'Mesin & model'),
          h('span', { class: 'prov-bulk' },
            h('button', { class: 'btn sm', onclick: () => { optOn.forEach((i) => sel.add(i.id)); draw(); } }, 'Centang semua'),
            h('button', { class: 'btn sm', onclick: () => { optOn.forEach((i) => sel.delete(i.id)); draw(); } }, 'Lepas semua'))),
        h('div', { class: 'prov-list' }, opt.map(rowPick)),
        h('p', { class: 'small muted prov-note' }, 'Unduhan besar bisa makan waktu. Satu komponen yang gagal tidak menghentikan yang lain, dan kamu bisa mengulanginya.'),
        h('div', { class: 'foot prov-foot' },
          h('button', { class: 'btn', onclick: manual ? close : skip }, manual ? 'Tutup' : 'Lewati, pasang manual nanti'),
          h('button', { class: 'btn pri', onclick: count ? start : (manual ? close : skip) }, count ? `Pasang ${count} komponen & mulai` : 'Lanjut tanpa memasang')));
    };

    // ---------------------------------------------------------------- berjalan / selesai
    const glyph = (st) => {
      if (st === 'ok') return h('span', { class: 'pg ok' }, icon('check'));
      if (st === 'err') return h('span', { class: 'pg err' }, icon('x'));
      if (st === 'run') return h('span', { class: 'pg run' });
      return h('span', { class: 'pg' });
    };

    const rowRun = (r) => {
      const it = byId[r.id] || { label: r.id };
      const bar = h('div', { class: `bar ${r.state === 'run' && r.pct == null ? 'indet' : ''}` }, h('i', { style: { width: `${r.state === 'ok' ? 100 : r.pct ?? 0}%` } }));
      return h('div', { class: `prov-run ${r.state}` }, glyph(r.state),
        h('div', { class: 'prov-main' }, h('b', {}, it.label),
          h('div', { class: `small ${r.state === 'err' ? 'prov-err' : 'muted'}` }, r.detail || (r.state === 'wait' ? 'Menunggu giliran' : '')),
          r.state === 'run' ? bar : null));
    };

    const drawRun = () => {
      const run = info.run;
      const rows = run.rows || [];
      const failed = rows.filter((r) => r.state === 'err');
      const done = !run.running;
      const allOk = done && !run.cancelled && !failed.length;
      const title = !done ? (remote ? 'Memasang di laptop 2…' : 'Memasang kelengkapan…') : run.cancelled ? 'Instalasi dibatalkan' : allOk ? 'Semuanya siap' : 'Selesai dengan beberapa kegagalan';
      const lead = !done ? 'Biarkan NeVa terbuka. Jika tertutup di tengah jalan, pemasangan dilanjutkan saat NeVa dibuka lagi (yang sudah terpasang dilewati).'
        : allOk ? 'Semua kelengkapan terpasang di folder NeVa. Kamu tidak perlu memasang apa pun lagi.'
        : run.cancelled ? 'Yang belum terpasang bisa dilanjutkan sekarang atau dipasang manual dari Pengaturan.'
        : `${failed.length} komponen gagal. Coba lagi sekarang, atau lanjut dan pasang manual nanti dari Pengaturan.`;
      const foot = !done
        ? h('div', { class: 'foot prov-foot' }, h('span', { class: 'small muted' }, `Berjalan ${clock(run.elapsed)}`),
            h('button', { class: 'btn', onclick: async () => { try { info.run = await post(API.cancel); draw(); } catch (e) { toast(e.message, 'err'); } } }, 'Batalkan'))
        : h('div', { class: 'foot prov-foot' },
            !allOk ? h('button', { class: 'btn', onclick: () => { phase = 'run'; start(); } }, run.cancelled ? 'Lanjutkan pemasangan' : 'Coba lagi yang gagal') : null,
            h('button', { class: 'btn pri', onclick: () => (run.cancelled && !remote ? skip() : close()) }, remote ? 'Selesai' : allOk ? 'Masuk ke NeVa' : 'Lanjut ke NeVa'));
      card.replaceChildren(...head(title, lead), h('div', { class: 'prov-list' }, rows.map(rowRun)), foot);
    };

    function draw() { if (phase === 'pick') drawPick(); else drawRun(); }

    draw();
    document.body.append(scrim);
    if (phase === 'run') poll();
  });
}
