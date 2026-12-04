// Server MCP bawaan NeVa untuk Cursor (stdio). Dijalankan sebagai proses terpisah oleh klien MCP NeVa.
//   cursor_open  : buka folder/berkas di editor Cursor (bisa ke baris tertentu)
//   cursor_agent : serahkan tugas ke agen Cursor (CLI `cursor-agent`, non-interaktif)
// Lokasi perintah bisa diisi lewat env CURSOR_COMMAND / CURSOR_AGENT_COMMAND; kosong = cari otomatis.
// Hanya memakai modul bawaan Node + SDK MCP, supaya bisa dijalankan sendiri.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { ListToolsRequestSchema, CallToolRequestSchema } from '@modelcontextprotocol/sdk/types.js';

const IS_WIN = process.platform === 'win32';
const IS_MAC = process.platform === 'darwin';
const HOME = process.env.HOME || process.env.USERPROFILE || '';

function whichOnPath(name) {
  const exts = IS_WIN ? (process.env.PATHEXT || '.EXE;.CMD').split(';') : [''];
  for (const dir of (process.env.PATH || '').split(path.delimiter)) {
    if (!dir) continue;
    for (const e of exts) {
      const f = path.join(dir, name + (IS_WIN ? e.toLowerCase() : ''));
      try { if (fs.statSync(f).isFile()) return f; } catch {}
    }
  }
  return null;
}

/** Cari perintah Cursor. kind: 'editor' (cursor) atau 'agent' (cursor-agent). */
export function findCursor(kind = 'editor', env = process.env) {
  const custom = kind === 'editor' ? env.CURSOR_COMMAND : env.CURSOR_AGENT_COMMAND;
  if (custom && fs.existsSync(custom)) return custom;
  const names = kind === 'editor' ? ['cursor'] : ['cursor-agent', 'agent'];
  for (const n of names) { const f = whichOnPath(n); if (f) return f; }
  const c = [];
  if (IS_WIN) {
    const la = env.LOCALAPPDATA || '';
    if (kind === 'editor') c.push(path.join(la, 'Programs', 'cursor', 'resources', 'app', 'bin', 'cursor.cmd'), path.join(la, 'Programs', 'Cursor', 'resources', 'app', 'bin', 'cursor.cmd'));
    else c.push(path.join(la, 'cursor-agent', 'cursor-agent.cmd'), path.join(HOME, '.local', 'bin', 'cursor-agent.exe'));
  } else if (IS_MAC) {
    c.push(kind === 'editor' ? '/Applications/Cursor.app/Contents/Resources/app/bin/cursor' : path.join(HOME, '.local', 'bin', 'cursor-agent'));
  } else {
    c.push(path.join(HOME, '.local', 'bin', kind === 'editor' ? 'cursor' : 'cursor-agent'), '/usr/bin/cursor');
  }
  return c.find((f) => fs.existsSync(f)) || null;
}

function run(bin, args, { cwd, timeoutMs }) {
  const viaCmd = IS_WIN && /\.(cmd|bat)$/i.test(bin);
  const [cmd, argv] = viaCmd ? ['cmd.exe', ['/d', '/s', '/c', `"${bin}"`, ...args]] : [bin, args];
  return new Promise((resolve) => {
    let out = ''; let timedOut = false;
    const p = spawn(cmd, argv, { cwd, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'], windowsVerbatimArguments: viaCmd });
    const add = (d) => { out += d.toString(); if (out.length > 200_000) out = out.slice(-100_000); };
    p.stdout.on('data', add); p.stderr.on('data', add);
    const t = setTimeout(() => { timedOut = true; p.kill(); }, timeoutMs);
    p.on('error', (e) => { clearTimeout(t); resolve({ code: -1, out: `${out}\n${e.message}`, timedOut }); });
    p.on('close', (code) => { clearTimeout(t); resolve({ code, out, timedOut }); });
  });
}

const TOOLS = [
  {
    name: 'cursor_open',
    description: 'Buka folder proyek atau berkas di aplikasi Cursor milik pengguna. Bisa menuju baris tertentu.',
    inputSchema: { type: 'object', properties: { path: { type: 'string', description: 'folder atau berkas' }, line: { type: 'integer' }, new_window: { type: 'boolean' } }, required: ['path'] },
    async call(a) {
      const bin = findCursor('editor');
      if (!bin) throw new Error('Cursor tidak ditemukan. Isi lokasi perintah `cursor` di Ekstensi → Konektor → Cursor, atau pasang lewat Cursor: Ctrl+Shift+P → "Shell Command: Install cursor command".');
      const p = path.resolve(process.cwd(), a.path);
      const args = a.line ? ['--goto', `${p}:${a.line}`] : [p];
      if (!a.new_window) args.unshift('--reuse-window');
      const r = await run(bin, args, { cwd: process.cwd(), timeoutMs: 15_000 });
      const ok = r.code === 0 || r.timedOut;
      return { text: ok ? `Dibuka di Cursor: ${p}${a.line ? `:${a.line}` : ''}` : `Cursor gagal: ${r.out}`, isError: !ok };
    },
  },
  {
    name: 'cursor_agent',
    description: 'Serahkan tugas pengkodean ke agen Cursor (CLI `cursor-agent`, mode non-interaktif) pada sebuah proyek. Mengembalikan hasil teksnya. allow_changes=true mengizinkan agen mengubah berkas dan menjalankan perintah.',
    inputSchema: { type: 'object', properties: { prompt: { type: 'string' }, cwd: { type: 'string' }, model: { type: 'string' }, allow_changes: { type: 'boolean' }, timeout_s: { type: 'integer' } }, required: ['prompt'] },
    async call(a) {
      const bin = findCursor('agent');
      if (!bin) throw new Error('cursor-agent tidak ditemukan. Pasang Cursor CLI (cursor.com/cli), login dengan `cursor-agent login`, atau isi path-nya di Ekstensi → Konektor → Cursor.');
      const cwd = path.resolve(process.cwd(), a.cwd || '.');
      const args = ['-p', a.prompt, '--output-format', 'text'];
      if (a.model) args.push('--model', a.model);
      if (a.allow_changes) args.push('--force');
      const r = await run(bin, args, { cwd, timeoutMs: Math.min(3600, a.timeout_s || 900) * 1000 });
      const out = r.out.trim();
      return { text: `${out.length > 20000 ? out.slice(-20000) : out || '(tanpa keluaran)'}\n[${r.timedOut ? 'TIMEOUT' : `kode keluar ${r.code}`}]`, isError: r.code !== 0 };
    },
  },
];

export async function main() {
  const server = new Server({ name: 'cursor', version: '1.0.0' }, { capabilities: { tools: {} } });
  server.setRequestHandler(ListToolsRequestSchema, async () => ({ tools: TOOLS.map(({ call, ...t }) => t) }));
  server.setRequestHandler(CallToolRequestSchema, async (req) => {
    const t = TOOLS.find((x) => x.name === req.params.name);
    if (!t) return { content: [{ type: 'text', text: `Alat tidak dikenal: ${req.params.name}` }], isError: true };
    try {
      const r = await t.call(req.params.arguments || {});
      return { content: [{ type: 'text', text: r.text }], isError: !!r.isError };
    } catch (e) {
      return { content: [{ type: 'text', text: e.message || String(e) }], isError: true };
    }
  });
  await server.connect(new StdioServerTransport());
}

// Jalankan hanya bila dipanggil langsung (bukan saat di-import oleh tes).
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
