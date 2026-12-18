// Pengaturan → Sumber daya. Atur batas RAM, VRAM (per GPU), dan SSD; lihat rencana muat model sebelum dipakai.
// Konsepnya mengikuti Magnitude: batas maksimum + cadangan untuk aplikasi lain, dan bobot yang tak muat boleh mengalir dari RAM/SSD.
import { h, toast, bytes } from './util.js';
import { get, put, post } from './api.js';
import { S } from './store.js';
import { toggle } from './ext.js';

const GB = 1024 ** 3;
const num = (v) => { const n = parseFloat(String(v).replace(',', '.')); return Number.isFinite(n) && n > 0 ? n : 0; };
const MODE_LABEL = {
  gpu: ['Semua di GPU', 'ok'], 'gpu+ram': ['GPU + RAM', 'mid'], 'gpu+ram+ssd': ['GPU + RAM + SSD', 'slow'],
  ram: ['Hanya RAM (CPU)', 'mid'], 'ram+ssd': ['RAM + SSD (CPU)', 'slow'], 'tidak-muat': ['Tidak muat', 'bad'],
};
const SPEED = { cepat: 'Cepat', sedang: 'Sedang', lambat: 'Lambat' };

export async function mountResource(box) {
  const data = await get('/api/resources');
  let cfg = structuredClone(data.config);
  const hw = data.hw;
  let timer = 0;

  const numInput = (get_, set_, ph = 'Otomatis') => {
    const i = h('input', { class: 'inp rs-num', type: 'number', min: 0, step: 0.5, placeholder: ph, value: get_() || '' });
    i.addEventListener('input', () => { set_(num(i.value)); changed(); });
    return i;
  };
  const row = (label, input, hint) => h('label', { class: 'rs-row' }, h('span', { class: 'rs-l' }, label, hint ? h('em', {}, hint) : null), input, h('span', { class: 'rs-u' }, 'GB'));

  // Meter bertumpuk: [dipakai aplikasi lain][anggaran NeVa][sisa/cadangan]
  const meter = (total, free, budget, label) => {
    const used = Math.max(0, total - free);
    const pct = (b) => `${Math.max(0, Math.min(100, (b / (total || 1)) * 100))}%`;
    return h('div', { class: 'rs-meter-wrap' },
      h('div', { class: 'rs-meter', role: 'img', 'aria-label': `${label}: total ${bytes(total)}, terpakai ${bytes(used)}, anggaran NeVa ${bytes(budget)}` },
        h('i', { class: 'used', style: { width: pct(used) }, title: `Terpakai sekarang · ${bytes(used)}` }),
        h('b', { class: 'cap', style: { left: pct(budget) }, title: `Batas NeVa · ${bytes(budget)}` })),
      h('div', { class: 'rs-legend' }, h('span', {}, h('i', { class: 'd used' }), `Terpakai ${bytes(used)}`), h('span', {}, h('i', { class: 'd cap' }), `Batas NeVa ${bytes(budget)}`), h('span', { class: 'muted' }, `Total ${bytes(total)}`)));
  };

  // ---------- Hero ----------
  const master = toggle(cfg.enabled, (v) => { cfg.enabled = v; changed(); });
  const problems = (hw.problems || []).map((p) => h('div', { class: 'callout warn' }, p));
  const recheck = h('button', { class: 'btn sm rs-recheck', onclick: () => mountResource(box) }, 'Periksa ulang perangkat');
  const hero = h('section', { class: 'tile w12 rs-hero' },
    h('div', { class: 'rs-hero-t' }, h('span', { class: 'st-eyebrow' }, 'Sumber daya'), h('h3', {}, 'Atur RAM, VRAM, dan SSD yang boleh dipakai NeVa'),
      h('p', { class: 'eng-intro' }, 'NeVa menghitung berapa layer model masuk GPU, berapa yang ke RAM, dan apakah perlu mengalir dari SSD, lalu mengirimnya ke llama-server saat model dimuat. Bila mati, NeVa tetap memakai pengaturan lama.')),
    h('label', { class: 'rs-master' }, master, h('span', {}, 'Aktifkan pengaturan ini')), ...problems, recheck);

  // ---------- RAM ----------
  const ramTile = h('section', { class: 'tile w4 rs-card' }, h('h3', {}, 'RAM'),
    hw.ramTotal ? meter(hw.ramTotal, hw.ramFree, hw.ramBudget, 'RAM') : h('p', { class: 'hl' }, 'Ukuran RAM tidak terbaca di sistem ini.'),
    row('Batas maksimum', numInput(() => cfg.ram.maxGb, (v) => { cfg.ram.maxGb = v; }), 'Paling banyak RAM yang boleh dipakai model'),
    row('Sisakan untuk aplikasi lain', numInput(() => cfg.ram.reserveGb, (v) => { cfg.ram.reserveGb = v; }, `Otomatis ≈ ${(hw.ramAutoReserve / GB).toFixed(1)}`)));

  // ---------- VRAM ----------
  const gpuRows = hw.gpus.length
    ? hw.gpus.map((g) => {
      const gc = (cfg.gpus[g.id] ||= { enabled: true, maxGb: 0, reserveGb: 0 });
      return h('div', { class: 'rs-gpu' },
        h('div', { class: 'rs-gpu-h' }, h('b', {}, g.name), h('label', { class: 'rs-use' }, toggle(gc.enabled !== false, (v) => { gc.enabled = v; changed(); }), h('span', {}, 'Pakai'))),
        meter(g.total, g.free, g.budget ?? g.total, g.name),
        h('div', { class: 'rs-pair' }, row('Batas', numInput(() => gc.maxGb, (v) => { gc.maxGb = v; })), row('Sisakan', numInput(() => gc.reserveGb, (v) => { gc.reserveGb = v; }, 'Otomatis'))));
    })
    : [h('p', { class: 'hl' }, 'Tidak ada GPU dengan VRAM sendiri yang terdeteksi (NVIDIA lewat nvidia-smi; AMD lewat driver Windows/Linux). GPU terintegrasi memakai RAM, jadi diatur lewat batas RAM. Kalau GPU-mu sebenarnya ada, isi ukuran VRAM-nya di bawah.')];
  const vramTile = h('section', { class: 'tile w4 rs-card' }, h('h3', {}, 'VRAM (GPU)'), ...gpuRows,
    hw.gpus.length && !hw.nvidia ? h('p', { class: 'hl' }, 'Ukuran VRAM dibaca dari driver. Sisa VRAM tidak bisa diukur untuk GPU non-NVIDIA, jadi tutup dulu aplikasi lain yang memakai GPU.') : null,
    h('details', { class: 'rs-adv', open: !hw.gpus.length },
      h('summary', {}, 'Batas untuk semua GPU'),
      row('Batas maksimum', numInput(() => cfg.vram.maxGb, (v) => { cfg.vram.maxGb = v; }), 'Dipakai bila GPU tidak punya batas sendiri'),
      row('Sisakan', numInput(() => cfg.vram.reserveGb, (v) => { cfg.vram.reserveGb = v; }, `Otomatis ≈ ${(hw.vramAutoReserve / GB).toFixed(1)}`)),
      hw.nvidia ? null : row('Ukuran VRAM manual', numInput(() => cfg.vram.manualTotalGb, (v) => { cfg.vram.manualTotalGb = v; }, 'mis. 8'), 'Hanya bila GPU tidak terdeteksi')));

  // ---------- SSD ----------
  const ssdStream = toggle(cfg.ssd.stream, (v) => { cfg.ssd.stream = v; changed(); });
  const ssdTile = h('section', { class: 'tile w4 rs-card' }, h('h3', {}, 'SSD'),
    hw.diskTotal ? meter(hw.diskTotal, hw.diskFree ?? 0, Math.max(0, (hw.diskFree ?? 0) - cfg.ssd.reserveGb * GB), 'SSD') : h('p', { class: 'hl' }, 'Ukuran disk tidak terbaca.'),
    hw.diskAt ? h('p', { class: 'hl mono' }, hw.diskAt) : null,
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Izinkan bobot mengalir dari SSD', h('em', {}, 'Model lebih besar dari RAM+VRAM tetap bisa jalan, tapi jauh lebih lambat. Mati = hanya yang muat di RAM/VRAM.')), ssdStream),
    row('Sisakan ruang SSD saat mengunduh', numInput(() => cfg.ssd.reserveGb, (v) => { cfg.ssd.reserveGb = v; }, 'Tanpa'), 'Unduhan model ditolak bila ruang tersisa kurang dari ini'));

  const shrink = toggle(cfg.shrinkCtx, (v) => { cfg.shrinkCtx = v; changed(); });
  const extra = h('section', { class: 'tile w12 rs-card rs-extra' },
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Kecilkan konteks otomatis bila tidak muat', h('em', {}, 'Konteks dibagi dua sampai muat (paling kecil 4.096 token), supaya model tetap bisa dimuat.')), shrink));

  // ---------- Rencana ----------
  const models = (S.state.models || []).filter((m) => m.via !== 'api' && !m.missing);
  const modelSel = h('select', { class: 'inp' }, models.length ? models.map((m) => h('option', { value: m.id, selected: m.id === S.state.settings.activeModel }, `${m.name}${m.size ? ` · ${bytes(m.size)}` : ''}`)) : [h('option', { value: '' }, 'Belum ada model lokal')]);
  const ctxSel = h('select', { class: 'inp' }, [4096, 8192, 16384, 32768, 65536, 131072, 262144].map((n) => h('option', { value: n, selected: n === 8192 }, `${n.toLocaleString('id-ID')} token`)));
  modelSel.addEventListener('change', () => { const m = models.find((x) => x.id === modelSel.value); if (m?.ctx) ctxSel.value = String(m.ctx); preview(); });
  ctxSel.addEventListener('change', preview);
  { const m = models.find((x) => x.id === modelSel.value); if (m?.ctx && [...ctxSel.options].some((o) => o.value === String(m.ctx))) ctxSel.value = String(m.ctx); }
  const out = h('div', { class: 'rs-out' });
  const planTile = h('section', { class: 'tile w12 rs-card rs-plan' }, h('h3', {}, 'Rencana muat model'),
    h('p', { class: 'hl' }, 'Pratinjau memakai angka di atas (belum perlu disimpan). Perkiraan: bobot dari ukuran berkas, KV-cache dari metadata GGUF.'),
    h('div', { class: 'rs-plan-in' }, h('div', { class: 'field' }, h('label', {}, 'Model'), modelSel), h('div', { class: 'field' }, h('label', {}, 'Ukuran konteks'), ctxSel)), out);

  function seg(label, value, total, cls) {
    if (!value) return null;
    return h('i', { class: `seg ${cls}`, style: { width: `${Math.max(2, (value / (total || 1)) * 100)}%` }, title: `${label} · ${bytes(value)}` });
  }
  function chip(t) { return h('code', { class: 'rs-chip' }, t); }
  function showPlan(r) {
    const p = r.plan; const [lab, tone] = MODE_LABEL[p.mode] || [p.mode, 'mid'];
    const all = (p.vramUse || 0) + (p.ramUse || 0) + (p.ssdUse || 0);
    const args = [];
    if (p.fits) {
      args.push(`-c ${p.ctx}`);
      if (p.ngl != null) args.push(`-ngl ${p.ngl}`);
      if (p.nCpuMoe) args.push(`--n-cpu-moe ${p.nCpuMoe}`);
      if (p.noMmap) args.push('--no-mmap');
      if (p.tensorSplit?.length > 1) args.push(`--tensor-split ${p.tensorSplit.join(',')}`);
      if (p.cudaDevices != null) args.push(`CUDA_VISIBLE_DEVICES=${p.cudaDevices}`);
    }
    const info = h('div', { class: 'rs-facts' },
      h('span', {}, 'Bobot ', h('b', {}, bytes(r.model.bytes))),
      r.model.layers ? h('span', {}, 'Layer ', h('b', {}, r.model.layers)) : null,
      r.model.moe ? h('span', {}, 'MoE ', h('b', {}, `${r.model.moe.used}/${r.model.moe.experts} expert`)) : null,
      p.fits ? h('span', {}, 'KV-cache ', h('b', {}, bytes(p.kvBytes))) : null);
    out.replaceChildren(
      h('div', { class: 'rs-verdict' }, h('span', { class: `rs-badge ${tone}` }, lab), p.fits ? h('span', { class: 'rs-speed' }, `Kecepatan: ${SPEED[p.speed] || p.speed}`) : null,
        p.fits ? h('span', { class: 'rs-speed' }, `Konteks ${p.ctx.toLocaleString('id-ID')} token`) : null),
      info,
      p.fits ? h('div', { class: 'rs-stack' }, h('div', { class: 'rs-meter' }, seg('VRAM', p.vramUse, all, 'v'), seg('RAM', p.ramUse, all, 'r'), seg('SSD', p.ssdUse, all, 's')),
        h('div', { class: 'rs-legend' }, h('span', {}, h('i', { class: 'd v' }), `VRAM ${bytes(p.vramUse)} / ${bytes(p.vramBudget)}`), h('span', {}, h('i', { class: 'd r' }), `RAM ${bytes(p.ramUse)} / ${bytes(p.ramBudget)}`), p.ssdUse ? h('span', {}, h('i', { class: 'd s' }), `SSD ${bytes(p.ssdUse)}`) : null)) : null,
      args.length ? h('div', { class: 'rs-args' }, h('span', { class: 'muted' }, 'Argumen yang dikirim: '), ...args.map(chip)) : null,
      ...(p.notes || []).map((n) => h('div', { class: `callout ${p.fits ? '' : 'warn'}` }, n)));
  }
  async function preview() {
    if (!modelSel.value) { out.replaceChildren(h('p', { class: 'hl' }, 'Tambahkan model GGUF lokal dulu untuk melihat rencana.')); return; }
    try { showPlan(await post('/api/resources/plan', { modelId: modelSel.value, ctx: Number(ctxSel.value), config: cfg })); }
    catch (e) { out.replaceChildren(h('div', { class: 'callout warn' }, e.message)); }
  }
  function changed() { dirty(true); clearTimeout(timer); timer = setTimeout(preview, 350); }

  // ---------- Simpan ----------
  const hint = h('span', { class: 'hl' }, 'Berlaku saat model dimuat berikutnya.');
  const saveBtn = h('button', { class: 'btn pri', disabled: true, onclick: async () => {
    try {
      const r = await put('/api/resources', cfg); cfg = structuredClone(r.config); dirty(false); toast('Tersimpan. Berlaku saat model dimuat berikutnya.', 'ok');
    } catch (e) { toast(e.message, 'err'); }
  } }, 'Simpan');
  const resetBtn = h('button', { class: 'btn', onclick: async () => {
    try { await put('/api/resources', { enabled: false, ram: { maxGb: 0, reserveGb: 0 }, vram: { maxGb: 0, reserveGb: 0, manualTotalGb: 0 }, gpus: Object.fromEntries(hw.gpus.map((g) => [g.id, { enabled: true, maxGb: 0, reserveGb: 0 }])), ssd: { stream: true, reserveGb: 0 }, shrinkCtx: true }); toast('Dikembalikan ke otomatis', 'ok'); await mountResource(box); }
    catch (e) { toast(e.message, 'err'); }
  } }, 'Kembalikan ke otomatis');
  function dirty(v) { saveBtn.disabled = !v; hint.textContent = v ? 'Ada perubahan yang belum disimpan.' : 'Berlaku saat model dimuat berikutnya.'; }

  box.replaceChildren(h('div', { class: 'bento rs' }, hero, ramTile, vramTile, ssdTile, extra, planTile, h('div', { class: 'eng-save' }, hint, resetBtn, saveBtn)));
  preview();
}
