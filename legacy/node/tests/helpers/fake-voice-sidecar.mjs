// Sidecar suara tiruan untuk tes: meniru neva_voice.py (serve): /health /prep /stt /warm /tts
import http from 'node:http';
import fs from 'node:fs';
const a = process.argv.slice(2); const port = Number(a[a.indexOf('--port') + 1]);
const slow = Number(process.env.FAKE_VOICE_SLOW || 0);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const body = (req) => new Promise((res) => { const c = []; req.on('data', (d) => c.push(d)); req.on('end', () => res(Buffer.concat(c))); });
let ttsLoaded = false;
http.createServer(async (req, res) => {
  const u = new URL(req.url, 'http://x'); const b = await body(req);
  const json = (o, code = 200) => { res.writeHead(code, { 'content-type': 'application/json' }); res.end(JSON.stringify(o)); };
  if (u.pathname === '/health') return json({ ok: true, stt: { loaded: false }, tts: { loaded: ttsLoaded } });
  if (u.pathname === '/prep') { await wait(slow); fs.writeFileSync(u.searchParams.get('out'), Buffer.concat([Buffer.from('RIFF....WAVEfmt '), Buffer.alloc(3000)])); return json({ seconds: 9.5, original_seconds: 31.2, trimmed: true, peak_before: 0.4 }); }
  if (u.pathname === '/stt') { await wait(slow); return json({ text: `halo ini rekaman (${u.searchParams.get('model')}|${u.searchParams.get('lang')}) ${b.length > 800 ? 'ok' : 'kecil'}`, ms: 12 }); }
  if (u.pathname === '/warm') { await wait(slow); ttsLoaded = true; return json({ ok: true, ms: 1500 }); }
  if (u.pathname === '/tts') {
    const r = JSON.parse(b); if (!fs.existsSync(r.ref_audio)) return json({ error: 'Berkas suara referensi hilang.' }, 500);
    await wait(slow); res.writeHead(200, { 'content-type': 'audio/wav', 'x-neva-ms': '1234', 'x-neva-audio-sec': '2.50' }); return res.end(Buffer.from(`RIFFxxxxWAVE|${r.preset}|${r.ref_text}|${r.text}`));
  }
  json({ error: 'tidak ada' }, 404);
}).listen(port, '127.0.0.1', () => console.log(JSON.stringify({ phase: 'siap', port })));
