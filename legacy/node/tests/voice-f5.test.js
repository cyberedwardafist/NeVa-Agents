import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { startApp } from './helpers/app.js';
import { torchIndexFor, pipDetail, findSystemPython } from '../server/voice/f5.js';

test('f5: pilih indeks PyTorch dan ringkas keluaran pip', () => {
  assert.equal(torchIndexFor('| NVIDIA-SMI 551.23   Driver Version: 551.23   CUDA Version: 12.4 |'), 'https://download.pytorch.org/whl/cu124');
  assert.equal(torchIndexFor('CUDA Version: 12.8'), 'https://download.pytorch.org/whl/cu126');
  assert.equal(torchIndexFor('CUDA Version: 11.8'), null);
  assert.equal(torchIndexFor(null), null);
  assert.equal(pipDetail('Collecting f5-tts>=1.1'), 'Mengambil f5-tts');
  assert.match(pipDetail('Downloading torch-2.5.1-cp312-cp312-win_amd64.whl (2.4 GB)'), /^Mengunduh torch .*2\.4 GB/);
  assert.equal(pipDetail('Installing collected packages: a, b'), 'Memasang paket…');
  assert.equal(pipDetail('   '), null);
  const p = findSystemPython(); assert.ok(p === null || /^3\.(10|11|12|13)$/.test(p.version));
});

test('f5: unggah rekaman → pekerjaan berlangkah → suara siap → uji TTS & STT', async () => {
  const bin = fs.mkdtempSync(path.join(os.tmpdir(), 'f5bin-'));
  const py = path.join(bin, 'python'); fs.writeFileSync(py, `#!/bin/sh\nexec node ${JSON.stringify(path.resolve('tests/helpers/fake-voice-sidecar.mjs'))} "$@"\n`, { mode: 0o755 });
  const app = await startApp({ env: { NEVA_VOICE_PYTHON: py, NEVA_VOICE_SCRIPT: path.resolve('server/voice/py/neva_voice.py'), FAKE_VOICE_SLOW: '250' } });
  const raw = (p, body, method = 'POST', ct = 'application/octet-stream') => fetch(`${app.base}${p}`, { method, body, headers: { 'Content-Type': ct, Cookie: `neva_token=${app.token}` } });
  try {
    let st = (await app.api('GET', '/api/voice/f5')).json;
    assert.equal(st.installed, true); assert.deepEqual(st.voices, []); assert.equal(st.preset, 'indof5'); assert.equal(st.sttModel, 'distil-large-v3');
    assert.equal(st.englishOnlyWarning, true); // bahasa id + model distil (hanya Inggris)

    // rekaman terlalu kecil ditolak
    assert.equal((await raw('/api/voice/f5/voices?name=x', Buffer.alloc(100))).status, 400);

    const audio = Buffer.concat([Buffer.from('RIFF....WAVEfmt '), Buffer.alloc(6000)]);
    const r0 = await raw('/api/voice/f5/voices?name=Suara%20Uji&filename=rekam.wav', audio); assert.equal(r0.status, 200); let job = await r0.json();
    assert.equal(job.state, 'running'); assert.deepEqual(job.steps.map((s) => s.key), ['simpan', 'baca', 'transkrip', 'model', 'contoh']);
    // sedang berjalan → rekaman kedua ditolak
    assert.equal((await raw('/api/voice/f5/voices?name=lain', audio)).status, 409);
    const seen = new Set();
    for (let i = 0; i < 60 && job.state === 'running'; i++) { await new Promise((r) => setTimeout(r, 120)); job = (await app.api('GET', `/api/voice/f5/jobs/${job.id}`)).json; for (const s of job.steps) if (s.state === 'run') seen.add(s.key); }
    assert.equal(job.state, 'done', JSON.stringify(job));
    assert.ok(seen.size >= 2, 'langkah harus terlihat berjalan satu per satu: ' + [...seen]);
    assert.ok(job.steps.every((s) => s.state === 'ok'), JSON.stringify(job.steps));
    assert.match(job.steps[1].detail, /9\.5 dtk dipakai dari 31\.2 dtk/);
    assert.match(job.steps[2].detail, /distil-large-v3\|id/); // transkrip otomatis lewat model pendengaran terpilih

    st = (await app.api('GET', '/api/voice/f5')).json; assert.equal(st.voices.length, 1);
    const v = st.voices[0]; assert.equal(v.name, 'Suara Uji'); assert.equal(v.hasSample, true); assert.equal(v.needsReview, true); // distil=Inggris, preset Indonesia
    assert.equal(st.activeVoice, v.id); // suara pertama otomatis dipakai
    assert.equal((await fetch(`${app.base}/api/voice/f5/voices/${v.id}/audio/ref`, { headers: { Cookie: `neva_token=${app.token}` } })).status, 200);
    const smp = await fetch(`${app.base}/api/voice/f5/voices/${v.id}/audio/contoh`, { headers: { Cookie: `neva_token=${app.token}` } });
    assert.match(Buffer.from(await smp.arrayBuffer()).toString(), /Halo, aku NeVa/);

    // uji TTS tanpa mengaktifkan F5 (engine paksa) → audio + angka waktu
    const t1 = await fetch(`${app.base}/api/voice/tts`, { method: 'POST', body: JSON.stringify({ text: 'selamat pagi', voiceId: v.id, engine: 'f5tts' }), headers: { 'Content-Type': 'application/json', Cookie: `neva_token=${app.token}` } });
    assert.equal(t1.status, 200); assert.equal(t1.headers.get('x-neva-ms'), '1234'); assert.equal(t1.headers.get('x-neva-audio-sec'), '2.5');
    assert.match(Buffer.from(await t1.arrayBuffer()).toString(), /\|indof5\|halo ini rekaman .*\|selamat pagi$/);
    assert.equal((await app.api('POST', '/api/voice/tts', { text: 'halo' })).status, 501); // tts.kind masih browser

    // aktifkan F5-TTS + distil-whisper
    await app.api('PUT', '/api/settings', { voice: { tts: { kind: 'f5tts' }, stt: { kind: 'distil-whisper', lang: 'en' } } });
    st = (await app.api('GET', '/api/voice/status')).json; assert.equal(st.tts.kind, 'f5tts'); assert.equal(st.tts.ready, true); assert.equal(st.stt.kind, 'distil-whisper'); assert.equal(st.stt.ready, true);
    assert.equal((await app.api('POST', '/api/voice/tts', { text: 'halo dunia' })).status, 200);
    const wav = Buffer.concat([Buffer.from('RIFF....WAVEfmt '), Buffer.alloc(4000)]);
    const s1 = await (await raw('/api/voice/stt', wav, 'POST', 'audio/wav')).json(); assert.equal(s1.engine, 'distil-whisper'); assert.match(s1.text, /distil-large-v3\|en\) ok$/);

    // sunting teks rekaman: contoh lama dibuang, needsReview hilang; ganti nama
    const u = await app.api('PUT', `/api/voice/f5/voices/${v.id}`, { refText: 'Teks yang benar.', name: 'Baru' });
    assert.equal(u.json.refText, 'Teks yang benar.'); assert.equal(u.json.needsReview, false); assert.equal(u.json.hasSample, false); assert.equal(u.json.name, 'Baru');
    const t2 = await fetch(`${app.base}/api/voice/tts`, { method: 'POST', body: JSON.stringify({ text: 'cek' }), headers: { 'Content-Type': 'application/json', Cookie: `neva_token=${app.token}` } });
    assert.match(Buffer.from(await t2.arrayBuffer()).toString(), /\|Teks yang benar\.\|cek$/);

    // hapus → suara aktif dikosongkan, berkas hilang
    await app.api('DELETE', `/api/voice/f5/voices/${v.id}`);
    st = (await app.api('GET', '/api/voice/f5')).json; assert.deepEqual(st.voices, []); assert.equal(st.activeVoice, '');
    assert.equal((await app.api('POST', '/api/voice/tts', { text: 'x', engine: 'f5tts' })).status, 502); // tak ada suara → pesan jelas
    assert.doesNotMatch((await app.api('GET', '/api/state')).text, /rahasia/);
  } finally { await app.stop(); }
});

test('f5: tanpa mesin terpasang → 501 yang jelas, tidak ada proses menggantung', async () => {
  const app = await startApp();
  try {
    const st = (await app.api('GET', '/api/voice/f5')).json; assert.equal(st.installed, false); assert.equal(st.install.state, 'idle');
    const r = await fetch(`${app.base}/api/voice/f5/voices?name=x`, { method: 'POST', body: Buffer.alloc(5000), headers: { 'Content-Type': 'application/octet-stream', Cookie: `neva_token=${app.token}` } });
    assert.equal(r.status, 501); assert.match((await r.json()).error, /Pasang mesin suara/);
    assert.equal((await app.api('POST', '/api/voice/tts', { text: 'halo', engine: 'f5tts' })).status, 501);
  } finally { await app.stop(); }
});

test('f5 + penyimpanan: folder “Suara” dipindah → suara kloning ikut pindah dan tetap dipakai', async () => {
  const bin = fs.mkdtempSync(path.join(os.tmpdir(), 'f5bin-'));
  const py = path.join(bin, 'python'); fs.writeFileSync(py, `#!/bin/sh\nexec node ${JSON.stringify(path.resolve('tests/helpers/fake-voice-sidecar.mjs'))} "$@"\n`, { mode: 0o755 });
  const app = await startApp({ noHome: true, env: { NEVA_VOICE_PYTHON: py, NEVA_VOICE_SCRIPT: path.resolve('server/voice/py/neva_voice.py') } });
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'f5root-'));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  try {
    assert.equal((await app.api('POST', '/api/setup/storage', { root })).status, 200);
    const audio = Buffer.concat([Buffer.from('RIFF....WAVEfmt '), Buffer.alloc(6000)]);
    const r0 = await fetch(`${app.base}/api/voice/f5/voices?name=Pindah&text=teks%20rekaman`, { method: 'POST', body: audio, headers: { 'Content-Type': 'application/octet-stream', Cookie: `neva_token=${app.token}` } });
    let job = await r0.json();
    for (let i = 0; i < 80 && job.state === 'running'; i++) { await sleep(100); job = (await app.api('GET', `/api/voice/f5/jobs/${job.id}`)).json; }
    assert.equal(job.state, 'done', JSON.stringify(job));
    assert.ok(fs.existsSync(path.join(root, 'suara', 'referensi', job.voiceId, 'ref.wav')), 'rekaman ada di folder Suara pilihan');

    const target = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'f5to-')), 'SuaraBaru');
    assert.equal((await app.api('POST', '/api/storage/apply', { dirs: { voice: target }, mode: 'move' })).status, 202);
    let j; for (let i = 0; i < 100; i++) { j = (await app.api('GET', '/api/storage/job')).json; if (j && j.state !== 'running') break; await sleep(100); }
    assert.equal(j.state, 'done', JSON.stringify(j));
    assert.ok(fs.existsSync(path.join(target, 'referensi', job.voiceId, 'ref.wav')), 'rekaman ikut pindah');
    assert.ok(!fs.existsSync(path.join(root, 'suara', 'referensi')), 'sumber dibersihkan');

    const st = (await app.api('GET', '/api/voice/f5')).json; assert.equal(st.voices.length, 1); assert.equal(st.voices[0].name, 'Pindah');
    const t = await fetch(`${app.base}/api/voice/tts`, { method: 'POST', body: JSON.stringify({ text: 'setelah pindah', engine: 'f5tts' }), headers: { 'Content-Type': 'application/json', Cookie: `neva_token=${app.token}` } });
    assert.equal(t.status, 200); assert.match(Buffer.from(await t.arrayBuffer()).toString(), /\|teks rekaman\|setelah pindah$/);
  } finally { await app.stop(); }
});
