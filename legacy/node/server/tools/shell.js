import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { IS_WIN, IS_MAC, DIRS } from '../config.js';

const MAX_OUT = 20_000;

export function shellFor(kind) {
  if (IS_WIN) {
    if (kind === 'cmd') return { bin: 'cmd.exe', args: (c) => ['/d', '/s', '/c', c] };
    if (kind === 'bash') return { bin: 'bash.exe', args: (c) => ['-lc', c] };
    return { bin: 'powershell.exe', args: (c) => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', `[Console]::OutputEncoding=[Text.Encoding]::UTF8; ${c}`] };
  }
  return { bin: kind === 'bash' || !kind ? '/bin/bash' : '/bin/sh', args: (c) => ['-lc', c] };
}

export function killTree(p) {
  try {
    if (IS_WIN) spawnSync('taskkill', ['/pid', String(p.pid), '/T', '/F']);
    else { try { process.kill(-p.pid, 'SIGKILL'); } catch { p.kill('SIGKILL'); } }
  } catch {}
}

export function runProcess(bin, args, { cwd, timeoutMs = 60_000, signal, env, input, onData } = {}) {
  return new Promise((resolve) => {
    const p = spawn(bin, args, { cwd, env: { ...process.env, ...env }, windowsHide: true, detached: !IS_WIN, stdio: [input ? 'pipe' : 'ignore', 'pipe', 'pipe'] });
    let out = ''; let timedOut = false; let aborted = false;
    const add = (d) => { out += d.toString(); if (out.length > MAX_OUT * 3) out = out.slice(-MAX_OUT * 2); onData?.(d.toString()); };
    p.stdout.on('data', add); p.stderr.on('data', add);
    if (input) { p.stdin.end(input); }
    const t = setTimeout(() => { timedOut = true; killTree(p); }, timeoutMs);
    const onAbort = () => { aborted = true; killTree(p); };
    signal?.addEventListener('abort', onAbort, { once: true });
    p.on('error', (e) => { clearTimeout(t); resolve({ code: -1, out: `${out}\n${e.message}`, timedOut, aborted }); });
    p.on('close', (code) => { clearTimeout(t); signal?.removeEventListener('abort', onAbort); resolve({ code, out, timedOut, aborted }); });
  });
}

const tail = (s, n = MAX_OUT) => (s.length > n ? `… (${s.length - n} karakter awal dipotong)\n${s.slice(-n)}` : s);

export const shellTools = [
  {
    name: 'run_command', risk: 'exec',
    description: `Jalankan perintah shell di komputer pengguna (${IS_WIN ? 'PowerShell secara bawaan; shell: "cmd" atau "bash" bisa dipilih' : 'bash'}). Beri timeout_s untuk perintah lama. background=true untuk server/proses yang tidak selesai (mengembalikan PID + berkas log).`,
    schema: { type: 'object', properties: { command: { type: 'string' }, cwd: { type: 'string' }, shell: { type: 'string', enum: ['powershell', 'cmd', 'bash', 'sh'] }, timeout_s: { type: 'integer' }, background: { type: 'boolean' } }, required: ['command'] },
    describe: (a) => a.command,
    async run(a, ctx) {
      const cwd = path.resolve(ctx.cwd, a.cwd || '.');
      if (!fs.existsSync(cwd)) throw new Error(`Folder tidak ada: ${cwd}`);
      const sh = shellFor(a.shell);
      if (a.background) {
        fs.mkdirSync(DIRS.logs, { recursive: true });
        const log = path.join(DIRS.logs, `bg-${Date.now()}.log`);
        const fd = fs.openSync(log, 'a');
        const p = spawn(sh.bin, sh.args(a.command), { cwd, detached: true, stdio: ['ignore', fd, fd], windowsHide: true });
        p.unref();
        return { text: `Proses latar belakang dimulai. PID ${p.pid}\nLog: ${log}` };
      }
      const r = await runProcess(sh.bin, sh.args(a.command), { cwd, timeoutMs: Math.min(1800, a.timeout_s || 120) * 1000, signal: ctx.signal, onData: (d) => ctx.stream?.(d) });
      const status = r.aborted ? 'DIBATALKAN' : r.timedOut ? `TIMEOUT (${a.timeout_s || 120} dtk)` : `kode keluar ${r.code}`;
      return { text: `${tail(r.out.trim()) || '(tanpa keluaran)'}\n[${status}]`, isError: r.code !== 0 };
    },
  },
];
