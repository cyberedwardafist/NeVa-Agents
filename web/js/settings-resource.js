// Pengaturan → Sumber daya. Atur batas RAM, VRAM (per GPU), dan disk; lihat rencana muat model sebelum dipakai.
// Konsepnya mengikuti Magnitude: batas maksimum + cadangan untuk aplikasi lain, dan bobot yang tak muat boleh mengalir dari RAM/SSD.
// Batas yang sama diterjemahkan untuk tiap mesin (llama.cpp, Ollama, gambar & video, ComfyUI), dan lokasi model
// (SSD internal, HDD, hard disk eksternal) dikenali supaya model di disk eksternal dimuat dengan aman.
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
const IMAGE_MODES = [['auto', 'Otomatis (hemat VRAM bila perlu)'], ['hemat', 'Selalu hemat VRAM'], ['cepat', 'Tanpa penghematan (tercepat)']];
const COMFY_MODES = [['auto', 'Otomatis menurut VRAM'], ['normal', 'Normal'], ['low', 'VRAM rendah (--lowvram)'], ['none', 'Tanpa VRAM (--novram)'], ['cpu', 'CPU saja']];
const VOICE_MODES = [['auto', 'Otomatis (GPU bila ada)'], ['cpu', 'Paksa CPU (hemat VRAM)']];
const DEFAULTS = {
  enabled: false, ram: { maxGb: 0, reserveGb: 0 }, vram: { maxGb: 0, reserveGb: 0, manualTotalGb: 0 }, ssd: { stream: true, reserveGb: 0 }, shrinkCtx: true,
  engines: { llama: { follow: true }, ollama: { follow: true }, image: { follow: true, mode: 'auto' }, video: { follow: true, mode: 'auto' }, comfy: { follow: true, mode: 'auto' }, voice: { follow: true, mode: 'auto' } },
  external: { allowStream: false, copyToRam: true },
};
// Nada lencana lokasi disk: hijau = SSD internal, kuning = eksternal tapi cukup cepat, oranye = lambat, merah = tidak terhubung.
const tone = (v) => (!v.connected ? 'bad' : v.slow ? 'slow' : v.external ? 'mid' : 'ok');

export async function mountResource(box) {
  const [data, det, comfy] = await Promise.all([
    get('/api/resources'),
    get('/api/engines/detect').catch(() => null),
    get('/api/comfy').catch(() => null),
  ]);
  let cfg = structuredClone(data.config);
  cfg.engines ||= structuredClone(DEFAULTS.engines);
  cfg.external ||= structuredClone(DEFAULTS.external);
  const hw = data.hw;
  const volumes = data.volumes || [];
  const locs = data.modelLocations || {};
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
  const master = toggle(cfg.enabled, (v) => { cfg.enabled = v; engTile.classList.toggle('rs-off', !v); changed(); });
  const problems = (hw.problems || []).map((p) => h('div', { class: 'callout warn' }, p));
  const recheck = h('button', { class: 'btn sm rs-recheck', onclick: () => mountResource(box) }, 'Periksa ulang perangkat');
  const hero = h('section', { class: 'tile w12 rs-hero' },
    h('div', { class: 'rs-hero-t' }, h('span', { class: 'st-eyebrow' }, 'Sumber daya'), h('h3', {}, 'Atur RAM, VRAM, dan disk yang boleh dipakai NeVa'),
      h('p', { class: 'eng-intro' }, 'NeVa menghitung berapa layer model masuk GPU, berapa yang ke RAM, dan apakah perlu mengalir dari disk, lalu mengirimnya ke llama-server saat model dimuat. Batas yang sama dipakai Ollama, mesin gambar & video, dan ComfyUI (atur di bagian Mesin). Bila mati, semua mesin tetap memakai pengaturan lama.')),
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
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Izinkan bobot mengalir dari SSD', h('em', {}, 'Model lebih besar dari RAM+VRAM tetap bisa jalan, tapi jauh lebih lambat. Mati = hanya yang muat di RAM/VRAM. Model di hard disk eksternal punya izin sendiri di Lokasi model.')), ssdStream),
    row('Sisakan ruang SSD saat mengunduh', numInput(() => cfg.ssd.reserveGb, (v) => { cfg.ssd.reserveGb = v; }, 'Tanpa'), 'Unduhan model ditolak bila ruang tersisa kurang dari ini'));

  // ---------- Lokasi model (SSD internal, HDD, disk eksternal) ----------
  const volRow = (v) => {
    const used = v.total ? Math.max(0, v.total - (v.free ?? 0)) : 0;
    const what = [v.modelsDir ? 'Folder model NeVa' : null, v.models ? `${v.models} model${v.bytes ? ` · ${bytes(v.bytes)}` : ''}` : null].filter(Boolean).join(' · ') || 'Belum ada model';
    return h('div', { class: `rs-vol${v.connected ? '' : ' off'}` },
      h('div', { class: 'rs-vol-t' }, h('b', {}, v.title, v.label ? ` · ${v.label}` : ''), h('span', {}, what)),
      v.connected && v.total
        ? h('div', { class: 'rs-vol-m' }, h('div', { class: 'rs-meter' }, h('i', { class: 'used', style: { width: `${Math.min(100, (used / v.total) * 100)}%` } })), h('span', { class: 'muted' }, `Sisa ${bytes(v.free ?? 0)} dari ${bytes(v.total)}`))
        : h('span', { class: 'muted' }, v.connected ? 'Ukuran tidak terbaca' : 'Colokkan disknya lagi untuk memakai model di sini'),
      h('span', { class: `rs-badge ${tone(v)}` }, !v.connected ? 'Tidak terhubung' : v.slow ? 'Lambat' : v.external ? 'Eksternal' : 'Cepat'));
  };
  const copyRam = toggle(cfg.external.copyToRam !== false, (v) => { cfg.external.copyToRam = v; changed(); });
  const extStream = toggle(!!cfg.external.allowStream, (v) => { cfg.external.allowStream = v; changed(); });
  const anyExternal = volumes.some((v) => v.external || v.slow);
  const volTile = h('section', { class: 'tile w12 rs-card' }, h('h3', {}, 'Lokasi model'),
    h('p', { class: 'rs-sub' }, 'File GGUF boleh disimpan di disk mana pun, termasuk hard disk eksternal. NeVa mengenali jenis disknya dan menyesuaikan cara memuat model. Model gambar dan video ikut dihitung ke disk tempatnya. Untuk memakai model dari disk eksternal tanpa menyalinnya, tambahkan model dari berkas GGUF dan biarkan tetap di lokasinya.'),
    volumes.length ? h('div', { class: 'rs-vols' }, ...volumes.map(volRow)) : h('p', { class: 'hl' }, 'Daftar disk belum tersedia. Pilih lokasi penyimpanan NeVa dulu.'),
    anyExternal ? null : h('p', { class: 'hl' }, 'Belum ada model di disk eksternal. Pengaturan di bawah baru berlaku setelah ada.'),
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Baca model dari disk eksternal ke memori saat dimuat', h('em', {}, 'Model yang muat di RAM/VRAM dibaca sekali di awal (--no-mmap). Disk boleh dicabut setelah model siap, dan tidak ada akses disk lambat saat model berjalan.')), copyRam),
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Izinkan bobot mengalir dari HDD atau disk eksternal', h('em', {}, 'Hanya untuk model yang tidak muat di RAM+VRAM. Sangat lambat, kira-kira secepat diskmu (sekitar 100 MB/s untuk HDD). Mati = model sebesar itu ditolak dengan saran, bukan jalan pelan-pelan.')), extStream));

  // ---------- Mesin ----------
  const modeSel = (cur, list, set) => {
    const sel = h('select', { class: 'inp' }, list.map(([v, l]) => h('option', { value: v, selected: v === cur }, l)));
    sel.addEventListener('change', () => { set(sel.value); changed(); });
    return h('label', { class: 'rs-mode' }, h('span', {}, 'Mode'), sel);
  };
  const engRow = (key, name, status, applies, extra) => {
    const e = cfg.engines[key] ||= { follow: true };
    return h('div', { class: 'rs-eng' },
      h('div', { class: 'rs-eng-t' },
        h('div', { class: 'rs-eng-h' }, h('i', { class: `led ${status.on ? 'on' : ''}` }), h('b', {}, name), h('span', { class: `tag${status.on ? ' ok' : ''}` }, status.text)),
        h('p', { class: 'rs-sub' }, applies), extra || null),
      h('label', { class: 'rs-use' }, toggle(e.follow !== false, (v) => { e.follow = v; changed(); }), h('span', {}, 'Ikuti batas')));
  };
  const ol = det?.ollama || {};
  const oa = det?.openai || {};
  // Mesin di luar kendali NeVa: tampil lengkap dengan statusnya, tanpa sakelar.
  const infoRow = (name, status, badge, text, extra) => h('div', { class: 'rs-eng' },
    h('div', { class: 'rs-eng-t' },
      h('div', { class: 'rs-eng-h' }, h('i', { class: `led ${status.on ? 'on' : ''}` }), h('b', {}, name), h('span', { class: `tag${status.on ? ' ok' : ''}` }, status.text)),
      h('p', { class: 'rs-sub' }, text), extra || null),
    h('span', { class: 'tag' }, badge));
  // Angka siap pakai untuk LM Studio, dihitung dari anggaran NeVa saat ini.
  const lmSuggest = () => {
    const g = hw.gpus.find((x) => x.enabled !== false);
    const items = [
      g ? `VRAM model maksimal ${bytes(g.budget ?? g.total)}` : 'Tidak ada GPU berdedikasi: pakai CPU (GPU Offload 0)',
      hw.ramTotal ? `RAM model maksimal ${bytes(hw.ramBudget)}` : null,
    ].filter(Boolean);
    return h('div', { class: 'rs-facts' }, ...items.map((x) => h('span', {}, h('b', {}, x))),
      h('span', {}, 'Naikkan GPU Offload sampai VRAM terpakai mendekati angka itu, jangan lebih.'));
  };
  const engTile = h('section', { class: `tile w12 rs-card rs-engs${cfg.enabled ? '' : ' rs-off'}` }, h('h3', {}, 'Mesin yang mengikuti batas ini'),
    h('p', { class: 'rs-sub' }, 'Tiap mesin menerjemahkan batas RAM, VRAM, dan disk di atas dengan caranya sendiri. Matikan "Ikuti batas" untuk membiarkan satu mesin jalan seperti biasa. Perubahan di mesin yang sedang berjalan berlaku setelah mesin itu dijalankan ulang atau model dimuat ulang.'),
    h('p', { class: 'hl rs-offnote' }, 'Aktifkan pengaturan ini di bagian atas supaya batas berlaku untuk semua mesin.'),
    engRow('llama', 'llama.cpp', det ? (det.llama?.binary ? { on: true, text: 'Siap' } : { on: false, text: 'Belum terpasang' }) : { on: false, text: 'Status tidak terbaca' },
      'Model GGUF: jumlah layer di GPU, RAM, atau disk, ukuran konteks, pembagian antar GPU, dan --no-mmap. Berlaku tiap model dimuat.'),
    engRow('ollama', 'Ollama', det ? (ol.running ? { on: true, text: 'Berjalan' } : ol.cli ? { on: false, text: 'Terpasang, belum jalan' } : { on: false, text: 'Belum terpasang' }) : { on: false, text: 'Status tidak terbaca' },
      'GPU yang dipakai, VRAM yang disisakan per GPU, dan satu model dimuat sekaligus. Hanya untuk Ollama yang dijalankan NeVa, dan berlaku saat Ollama dijalankan ulang.'),
    engRow('image', 'Gambar & foto (stable-diffusion.cpp)', { on: true, text: 'Dipasang otomatis' },
      'Menghemat VRAM hanya bila model tidak muat: bobot disimpan di RAM, VAE diproses per potongan, dan encoder teks dipindah ke CPU. Juga memilih GPU yang dipakai.',
      modeSel(cfg.engines.image?.mode || 'auto', IMAGE_MODES, (v) => { cfg.engines.image.mode = v; })),
    engRow('video', 'Video & animasi (stable-diffusion.cpp)', { on: true, text: 'Dipasang otomatis' },
      'Video menyimpan banyak frame sekaligus sehingga jauh lebih boros memori: ambang hemat VRAM lebih ketat dan VAE selalu diproses per potongan. Diatur terpisah dari gambar.',
      modeSel(cfg.engines.video?.mode || 'auto', IMAGE_MODES, (v) => { cfg.engines.video.mode = v; })),
    engRow('comfy', 'ComfyUI (gambar, foto, video, animasi)', comfy ? (comfy.running ? { on: true, text: 'Berjalan' } : comfy.installed ? { on: false, text: 'Terpasang, belum jalan' } : { on: false, text: 'Belum terpasang' }) : { on: false, text: 'Status tidak terbaca' },
      'Mode VRAM (normal, rendah, tanpa VRAM, atau CPU), VRAM yang disisakan, dan GPU yang dipakai. Berlaku saat ComfyUI dijalankan ulang oleh NeVa, untuk semua alur kerjanya termasuk video.',
      modeSel(cfg.engines.comfy?.mode || 'auto', COMFY_MODES, (v) => { cfg.engines.comfy.mode = v; })),
    engRow('voice', 'Suara (F5-TTS, Whisper)', { on: true, text: 'Bawaan NeVa' },
      'Pilihan GPU, batas VRAM untuk proses suara (F5-TTS dan Whisper), atau paksa CPU supaya VRAM penuh untuk model chat. whisper.cpp ikut pindah ke CPU. Piper selalu CPU. Berlaku saat mesin suara dijalankan ulang.',
      modeSel(cfg.engines.voice?.mode || 'auto', VOICE_MODES, (v) => { cfg.engines.voice.mode = v; })),
    infoRow('LM Studio (OpenAI-compatible)', oa.reachable ? { on: true, text: `Terdeteksi, ${oa.models} model` } : { on: false, text: 'Tidak terdeteksi' }, 'Dikelola aplikasinya sendiri',
      'LM Studio berjalan di luar NeVa, jadi NeVa tidak bisa membatasi memorinya. Pakai angka ini di LM Studio (Model Settings → GPU Offload dan Context Length):', lmSuggest()),
    infoRow('Model API (penyedia online)', { on: true, text: 'Tanpa sumber daya lokal' }, 'Tidak perlu diatur',
      'Model API berjalan di server penyedianya, jadi tidak memakai RAM, VRAM, atau disk komputer ini. Batas di atas tidak relevan untuknya.'));

  const shrink = toggle(cfg.shrinkCtx, (v) => { cfg.shrinkCtx = v; changed(); });
  const extra = h('section', { class: 'tile w12 rs-card rs-extra' },
    h('label', { class: 'rs-row rs-sw' }, h('span', { class: 'rs-l' }, 'Kecilkan konteks otomatis bila tidak muat', h('em', {}, 'Konteks dibagi dua sampai muat (paling kecil 4.096 token), supaya model tetap bisa dimuat.')), shrink));

  // ---------- Rencana ----------
  // Model di disk eksternal yang sedang dicabut tetap tampil (nonaktif) supaya jelas kenapa tidak bisa dipilih.
  const models = (S.state.models || []).filter((m) => m.via !== 'api');
  const usable = (m) => !m.missing && locs[m.id]?.present !== false;
  const firstOk = models.find(usable);
  const pickId = models.find((m) => m.id === S.state.settings.activeModel && usable(m))?.id ?? firstOk?.id;
  const where = (m) => { const l = locs[m.id]; return l && (l.external || l.slow || !usable(m)) ? ` · ${l.title}${usable(m) ? '' : ', tidak terhubung'}` : ''; };
  const modelSel = h('select', { class: 'inp' }, models.length ? models.map((m) => h('option', { value: m.id, selected: m.id === pickId, disabled: !usable(m) }, `${m.name}${m.size ? ` · ${bytes(m.size)}` : ''}${where(m)}`)) : [h('option', { value: '' }, 'Belum ada model lokal')]);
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
      r.source?.root ? h('div', { class: 'rs-facts' }, h('span', {}, 'Berkas di ', h('b', {}, r.source.title), r.source.external && !r.source.connected ? ' (tidak terhubung)' : '')) : null,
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
    try { await put('/api/resources', { ...structuredClone(DEFAULTS), gpus: Object.fromEntries(hw.gpus.map((g) => [g.id, { enabled: true, maxGb: 0, reserveGb: 0 }])) }); toast('Dikembalikan ke otomatis', 'ok'); await mountResource(box); }
    catch (e) { toast(e.message, 'err'); }
  } }, 'Kembalikan ke otomatis');
  function dirty(v) { saveBtn.disabled = !v; hint.textContent = v ? 'Ada perubahan yang belum disimpan.' : 'Berlaku saat model dimuat berikutnya.'; }

  box.replaceChildren(h('div', { class: 'bento rs' }, hero, ramTile, vramTile, ssdTile, volTile, engTile, extra, planTile, h('div', { class: 'eng-save' }, hint, resetBtn, saveBtn)));
  preview();
}
