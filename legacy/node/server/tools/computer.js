// Akses komputer pengguna: buka berkas/URL/aplikasi, tangkapan layar, kirim tombol.
import fs from 'node:fs';
import path from 'node:path';
import { IS_WIN, IS_MAC, DIRS } from '../config.js';
import { runProcess } from './shell.js';
import { whichOnPath } from '../engine/runtime.js';

const ps = (script) => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', script];
const psq = (s) => `'${String(s).replace(/'/g, "''")}'`;

export async function openTarget(target) {
  if (IS_WIN) return runProcess('powershell.exe', ps(`Start-Process -FilePath ${psq(target)}`), { timeoutMs: 15000 });
  if (IS_MAC) return runProcess('open', [target], { timeoutMs: 15000 });
  return runProcess('xdg-open', [target], { timeoutMs: 15000 });
}

export async function takeScreenshot(file) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  if (IS_WIN) {
    const script = `Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); $bmp.Save(${psq(file)},[System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()`;
    return runProcess('powershell.exe', ps(script), { timeoutMs: 20000 });
  }
  if (IS_MAC) return runProcess('screencapture', ['-x', file], { timeoutMs: 20000 });
  for (const [bin, args] of [['gnome-screenshot', ['-f', file]], ['scrot', ['-o', file]], ['import', ['-window', 'root', file]], ['grim', [file]]]) {
    if (whichOnPath(bin)) return runProcess(bin, args, { timeoutMs: 20000 });
  }
  return { code: 1, out: 'Tidak ada alat tangkapan layar (pasang gnome-screenshot/scrot/grim).' };
}

export const computerTools = [
  {
    name: 'open_path', risk: 'ui',
    description: 'Buka berkas, folder, atau URL dengan aplikasi bawaan sistem.',
    schema: { type: 'object', properties: { target: { type: 'string', description: 'path atau URL' } }, required: ['target'] },
    describe: (a) => `Buka ${a.target}`,
    async run(a, ctx) {
      const t = /^[a-z]+:\/\//i.test(a.target) ? a.target : path.resolve(ctx.cwd, a.target);
      const r = await openTarget(t);
      return { text: r.code === 0 ? `Dibuka: ${t}` : `Gagal: ${r.out}`, isError: r.code !== 0 };
    },
  },
  {
    name: 'launch_app', risk: 'ui',
    description: 'Jalankan aplikasi berdasarkan nama/path (mis. "notepad", "code", "chrome"), dengan argumen opsional.',
    schema: { type: 'object', properties: { app: { type: 'string' }, args: { type: 'array', items: { type: 'string' } } }, required: ['app'] },
    describe: (a) => `Jalankan ${a.app} ${(a.args || []).join(' ')}`,
    async run(a) {
      const args = a.args || [];
      let r;
      if (IS_WIN) r = await runProcess('powershell.exe', ps(`Start-Process -FilePath ${psq(a.app)}${args.length ? ` -ArgumentList ${args.map(psq).join(',')}` : ''}`), { timeoutMs: 15000 });
      else if (IS_MAC) r = await runProcess('open', ['-a', a.app, ...(args.length ? ['--args', ...args] : [])], { timeoutMs: 15000 });
      else r = await runProcess(a.app, args, { timeoutMs: 3000 });
      return { text: r.code === 0 || r.timedOut ? `Dijalankan: ${a.app}` : `Gagal: ${r.out}`, isError: !(r.code === 0 || r.timedOut) };
    },
  },
  {
    name: 'screenshot', risk: 'ui',
    description: 'Ambil tangkapan layar seluruh layar dan simpan sebagai PNG. Hasil ditampilkan ke pengguna.',
    schema: { type: 'object', properties: {} },
    async run() {
      const file = path.join(DIRS.shots, `layar-${new Date().toISOString().replace(/[:.]/g, '-')}.png`);
      const r = await takeScreenshot(file);
      if (!fs.existsSync(file)) return { text: `Gagal mengambil tangkapan layar. ${r.out}`, isError: true };
      return { text: `Tangkapan layar disimpan: ${file}`, images: [file] };
    },
  },
  {
    name: 'send_keys', risk: 'ui',
    description: 'Ketik teks / kirim tombol ke jendela yang sedang aktif (Windows: format SendKeys, mis. "^s" = Ctrl+S, "{ENTER}"; macOS: teks biasa).',
    schema: { type: 'object', properties: { keys: { type: 'string' } }, required: ['keys'] },
    describe: (a) => `Kirim tombol: ${a.keys}`,
    async run(a) {
      let r;
      if (IS_WIN) r = await runProcess('powershell.exe', ps(`Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait(${psq(a.keys)})`), { timeoutMs: 10000 });
      else if (IS_MAC) r = await runProcess('osascript', ['-e', `tell application "System Events" to keystroke "${a.keys.replace(/"/g, '\\"')}"`], { timeoutMs: 10000 });
      else if (whichOnPath('xdotool')) r = await runProcess('xdotool', ['type', '--delay', '20', a.keys], { timeoutMs: 10000 });
      else return { text: 'Butuh xdotool di Linux.', isError: true };
      return { text: r.code === 0 ? 'Terkirim.' : `Gagal: ${r.out}`, isError: r.code !== 0 };
    },
  },
];
