// Pengaturan → Perangkat: mode dua laptop lewat LAN.
import { h, toast, confirmBox } from './util.js';
import { get, post, put, del } from './api.js';
import { toggle } from './ext.js';

const tile = (w, title, ...kids) => h('section', { class: `tile w${w}`, style: { display: 'block' } }, h('h3', {}, title), ...kids);
const sw = (on, label, fn) => h('label', { class: 'row', style: { gap: '10px', alignItems: 'center', marginTop: '8px' } }, toggle(on, fn), h('span', {}, label));

export async function mountLan(box) {
  const run = async (fn) => { try { await fn(); } catch (e) { toast(e.message, 'err'); } };
  const reload = async () => draw(await get('/api/lan'));
  const draw = (v) => {
    const copy = (text) => run(async () => { await navigator.clipboard.writeText(text); toast('Kode disalin', 'ok'); });
    const part = (key, label) => sw(v[key], label, (on) => run(async () => { await put('/api/settings', { lan: { [key]: on } }); await reload(); }));

    const host = tile(6, 'Ini laptop 2 (pembantu)',
      h('p', { class: 'tile-lead' }, 'Nyalakan HANYA di laptop pembantu. Laptop utama yang punya kode bisa menjalankan perintah di laptop ini, jadi jangan bagikan kodenya.'),
      sw(v.share, v.share ? (v.running ? `Menyala di port ${v.port}` : 'Gagal menyala, matikan lalu nyalakan lagi') : 'Mati', (on) => run(async () => draw(await post('/api/lan', { share: on })))),
      v.share && !v.codes.length ? h('div', { class: 'callout err' }, 'Alamat LAN tidak ditemukan. Sambungkan ke Wi-Fi atau kabel.') : null,
      ...v.codes.map((c) => h('div', { class: 'row', style: { gap: '8px', alignItems: 'center', marginTop: '8px' } },
        h('span', { class: 'mono small' }, `${c.ip}:${v.port}#••••••`), h('button', { class: 'btn', onclick: () => copy(c.code) }, 'Salin kode'))),
      v.share ? h('button', { class: 'btn', style: { marginTop: '8px' }, onclick: async () => {
        if (await confirmBox('Ganti kunci?', 'Laptop utama harus menempel kode baru.', 'Ganti')) run(async () => draw(await post('/api/lan/reset-key')));
      } }, 'Ganti kunci') : null);

    const input = h('input', { class: 'inp', type: 'password', placeholder: '192.168.x.x:8899#kunci…', autocomplete: 'off' });
    const caps = v.helper ? ['perintah', v.helper.comfy ? 'gambar/video' : null, v.helper.stt ? 'STT' : null, v.helper.tts ? 'TTS' : null].filter(Boolean).join(', ') : '';
    const client = tile(6, 'Ini laptop utama',
      h('div', { class: `callout ${v.paired && v.mode === 1 ? 'err' : ''}` }, v.mode === 2 ? `Mode 2: dibantu laptop 2 (${v.helper.address}). Siap: ${caps}.` : `Mode 1: semua di laptop ini.${v.paired ? ' Laptop 2 tidak terdeteksi.' : ''}`),
      h('div', { class: 'field' }, h('label', {}, v.paired ? 'Ganti kode sambungan' : 'Kode sambungan dari laptop 2'), input),
      h('div', { class: 'row', style: { gap: '8px' } },
        h('button', { class: 'btn pri', onclick: () => run(async () => draw(await post('/api/lan/helper', { code: input.value }))) }, 'Sambungkan'),
        h('button', { class: 'btn', onclick: () => run(reload) }, 'Cek lagi'),
        v.paired ? h('button', { class: 'btn', onclick: () => run(async () => draw(await del('/api/lan/helper'))) }, 'Lepas') : null),
      h('p', { class: 'hl' }, 'Yang dikirim ke laptop 2 saat mode 2:'),
      part('exec', 'Perintah, build, skrip agen'), part('media', 'Gambar & video (ComfyUI)'), part('voice', 'Suara (STT & TTS)'));

    box.replaceChildren(h('div', { class: 'bento' }, client, host));
  };
  await reload();
}
