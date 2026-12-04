// piper tiruan: baca teks dari stdin, tulis WAV kecil ke --output_file
import fs from 'node:fs';
const a = process.argv.slice(2); const out = a[a.indexOf('--output_file') + 1];
let t = ''; process.stdin.on('data', (d) => { t += d; }).on('end', () => {
  const pcm = Buffer.alloc(3200); const h = Buffer.alloc(44);
  h.write('RIFF', 0); h.writeUInt32LE(36 + pcm.length, 4); h.write('WAVEfmt ', 8); h.writeUInt32LE(16, 16); h.writeUInt16LE(1, 20); h.writeUInt16LE(1, 22); h.writeUInt32LE(16000, 24); h.writeUInt32LE(32000, 28); h.writeUInt16LE(2, 32); h.writeUInt16LE(16, 34); h.write('data', 36); h.writeUInt32LE(pcm.length, 40);
  fs.writeFileSync(out, Buffer.concat([h, pcm]));
});
