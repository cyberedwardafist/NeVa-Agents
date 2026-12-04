import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { cleanForSpeech, SentenceStream, wakeMatch, Vad, encodeWav, SENS } from '../web/js/voice-core.js';
import { toOpenAI, fitContext } from '../server/agent/loop.js';

test('kata panggil: toleran salah dengar, mengambil perintah setelahnya', () => {
  for (const t of ['Hai Neva, buka folder', 'hei nefa buka folder', 'Halo Nepa buka folder']) {
    const m = wakeMatch(t, 'neva'); assert.equal(m.matched, true, t); assert.equal(m.command, 'buka folder');
  }
  assert.equal(wakeMatch('halo dunia, apa kabar', 'neva').matched, false);
  assert.equal(wakeMatch('neva buka file', 'neva', { requireGreeting: true }).matched, false);
  assert.equal(wakeMatch('hai komputer nyalakan lampu', ['komputer']).command, 'nyalakan lampu');
});

test('pembersih ucapan: kode tidak dibacakan, markdown & tautan dibuang', () => {
  const t = cleanForSpeech('# Judul\n**Tebal** lihat https://contoh.id/x dan `kode`.\n```js\nconsole.log(1)\n```\n- satu\n- dua', { final: true });
  assert.doesNotMatch(t, /console|https|\*\*|#/); assert.match(t, /Kodenya kutampilkan di layar/);
});

test('pemecah kalimat streaming: kalimat lengkap keluar lebih dulu, singkatan tidak memotong', () => {
  const s = new SentenceStream(); const out = [];
  out.push(...s.feed('Halo, dr. Budi sedang datang. Kalimat kedua belum', false));
  assert.deepEqual(out, ['Halo, dr. Budi sedang datang.']);
  out.push(...s.finish('Halo, dr. Budi sedang datang. Kalimat kedua belum selesai.'));
  assert.equal(out.at(-1), 'Kalimat kedua belum selesai.');
});

test('VAD: mendeteksi mulai & akhir ucapan, mengabaikan derau', () => {
  const v = new Vad(Object.assign({}, SENS.normal)); let now = 0; const ev = [];
  const run = (lvl, ms) => { for (let t = 0; t < ms; t += 43) { now += 43; const e = v.step(lvl, now, false); if (e) ev.push(e); } };
  run(0.004, 800); run(0.2, 900); run(0.004, 1800);
  assert.deepEqual(ev, ['start', 'end']);
  const v2 = new Vad(Object.assign({}, SENS.normal)); now = 0; const ev2 = [];
  for (let t = 0; t < 3000; t += 43) { now += 43; const e = v2.step(0.006 + 0.001 * Math.sin(t), now, false); if (e) ev2.push(e); }
  assert.deepEqual(ev2, []);
});

test('encodeWav: WAV 16 kHz mono valid', () => {
  const w = encodeWav([new Float32Array(48000).fill(0.5)], 48000, 16000);
  const dv = new DataView(w.buffer);
  assert.equal(String.fromCharCode(...new Uint8Array(w.buffer, 0, 4)), 'RIFF'); assert.equal(dv.getUint32(24, true), 16000); assert.equal(w.samples, 16000);
});

test('toOpenAI: hanya gambar terbaru dikirim (jika model mendukung); lainnya catatan teks', () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'img-')); const a = path.join(d, 'a.jpg'), b = path.join(d, 'b.jpg'); fs.writeFileSync(a, 'AAA'); fs.writeFileSync(b, 'BBB');
  const msgs = [{ role: 'user', content: 'lama', images: [a] }, { role: 'assistant', content: 'ok' }, { role: 'user', content: 'baru', images: [b] }];
  const o = toOpenAI(msgs, { vision: true });
  assert.equal(typeof o[0].content, 'string'); assert.match(o[0].content, /1 gambar/);
  assert.equal(o[2].content[1].type, 'image_url'); assert.match(o[2].content[1].image_url.url, /^data:image\/jpeg;base64,/);
  assert.equal(typeof toOpenAI(msgs, { vision: false })[2].content, 'string');
  // gambar tidak membuat konteks "meledak": dihitung tetap
  assert.equal(fitContext([{ role: 'system', content: 's' }, ...o], 5000).length, 4);
});
