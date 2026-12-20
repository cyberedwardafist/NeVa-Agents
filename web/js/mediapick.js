// Kartu di chat: "Buat gambar/video dengan apa?" — muncul saat model chat (mis. Gemma) diminta membuat gambar atau video
// dan pengguna memilih "Tanya aku dulu" di Model → Gambar & video. Pilihan: model gambar/video yang sudah ditambahkan
// (yang terpilih paling atas), model chat itu sendiri (khusus gambar, hanya bila TERBUKTI bisa: laporan server atau uji nyata),
// atau gambar vektor SVG yang ditulis model chat (selalu jadi pilihan untuk gambar; hasil ujinya ditampilkan).
import { h, icon, toast } from './util.js';

const VIA = { sdcpp: 'Bawaan NeVa', comfy: 'ComfyUI', ollama: 'Ollama', api: 'API' };

/** ev: { callId, kind, prompt, chatModel, allowChat, chatWhy, allowSvg, svgNote, models:[{id,name,via,active}] }. send({choice, remember}) → Promise. */
export function mediaPickCard(ev, send) {
  const video = ev.kind === 'video';
  const opts = (ev.models || []).map((m) => ({ id: m.id, title: m.name, sub: `${m.active ? 'Terpilih di Model · ' : ''}${VIA[m.via] || VIA.sdcpp}`, tag: m.active ? 'Terpilih' : '' }));
  if (ev.allowChat) opts.push({ id: 'chat', title: `${ev.chatModel} sendiri`, sub: `Memakai kemampuan gambar bawaan model ini (lewat server API-nya)${ev.chatWhy ? ` · terbukti: ${ev.chatWhy}` : ''}`, tag: 'Terbukti' });
  if (ev.allowSvg) opts.push({ id: 'svg', title: `${ev.chatModel} lewat SVG`, sub: `Gambar vektor (bukan foto) yang ditulis model chat sebagai kode · ${ev.svgNote || ''}`, tag: ev.svgOk === true ? 'Lolos uji' : '' });
  let sel = (opts.find((o) => o.tag === 'Terpilih') || opts[0]).id, busy = false;
  const name = `mp-${ev.callId}`;
  const remember = h('input', { type: 'checkbox', id: `${name}-r` });
  const go = h('button', { type: 'button', class: 'btn pri' }, 'Lanjut');
  const box = h('div', { class: 'approve mpick', id: `ap-${ev.callId}`, role: 'group', 'aria-label': video ? 'Pilih model video' : 'Pilih model gambar' });
  const rows = opts.map((o) => {
    const r = h('input', { type: 'radio', name, value: o.id, checked: o.id === sel, onchange: () => { sel = o.id; sync(); } });
    return h('label', { class: 'mp-opt' }, r, h('span', { class: 'grow' }, h('b', {}, o.title, o.tag ? h('em', { class: 'mp-tag' }, o.tag) : null), h('span', { class: 'sub' }, o.sub)));
  });
  // "Jangan tanya lagi" hanya masuk akal untuk model gambar/video: pilihan "model chat sendiri" dan SVG tidak bisa jadi bawaan.
  function sync() { const fixed = sel === 'chat' || sel === 'svg'; remember.disabled = busy || fixed; if (fixed) remember.checked = false; }
  const answer = async () => {
    if (busy) return; busy = true;
    box.querySelectorAll('button,input').forEach((b) => (b.disabled = true));
    try { await send({ choice: sel, remember: remember.checked }); box.remove(); }
    catch (e) { busy = false; box.querySelectorAll('button,input').forEach((b) => (b.disabled = false)); sync(); toast(e.message, 'err'); }
  };
  go.addEventListener('click', answer);
  sync();
  box.append(
    h('h4', {}, icon(video ? 'play' : 'image'), `Buat ${video ? 'video' : 'gambar'} dengan apa?`),
    ev.prompt ? h('div', { class: 'small muted mp-prompt' }, `“${ev.prompt}”`) : null,
    h('div', { class: 'mp-opts' }, rows),
    h('label', { class: 'mp-rem' }, remember, h('span', {}, 'Jangan tanya lagi, selalu pakai model ini ', h('small', {}, '(bisa diubah di Model → Gambar & video)'))),
    h('div', { class: 'row' }, go));
  return box;
}
