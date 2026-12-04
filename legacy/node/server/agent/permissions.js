// Izin agen: apa yang jalan sendiri, apa yang harus ditanyakan, apa yang tidak pernah boleh.
import path from 'node:path';
import { loadSettings, DIRS } from '../config.js';

// Perintah yang hampir pasti bencana — ditolak di semua mode (kecuali pengguna menjalankannya sendiri).
const CATASTROPHIC = [
  /\brm\s+(-[a-z]*\s+)*-[a-z]*[rf][a-z]*\s+(--no-preserve-root\s+)?(\/|~|\$HOME|\*)(\s|$)/i,
  /\brm\s+-rf\s+\/(\s|$)/i,
  /\bmkfs(\.\w+)?\b/i,
  /\bdd\s+[^|;]*\bof=\/dev\/(sd|nvme|hd|disk)/i,
  /:\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:/,
  /\bformat(\.com)?\s+[a-z]:/i,
  /\b(del|erase)\s+(\/[a-z]\s+)*[a-z]:\\\s*$/i,
  /\bRemove-Item\b[^|;]*\s-Recurse\b[^|;]*\s[a-z]:\\?(\s|$)/i,
  /\brd\s+\/s\s+\/q\s+[a-z]:\\?(\s|$)/i,
  /\bdiskpart\b/i,
  /\bbcdedit\b[^|;]*\/(delete|set)/i,
  /\breg\s+delete\s+HK(LM|EY_LOCAL_MACHINE)/i,
  /\bchmod\s+-R\s+(0?777|000)\s+\/(\s|$)/i,
];

export function catastrophic(command) {
  return CATASTROPHIC.some((r) => r.test(command));
}

const RISKY = /(\brm\b|\bdel\b|\berase\b|Remove-Item|\brmdir\b|\brd\s|\bformat\b|\bshutdown\b|\bchmod\b|\bchown\b|\bsudo\b|\bnpm\s+publish\b|\bgit\s+push\b|\bgit\s+reset\s+--hard\b|\bcurl\b[^|]*\|\s*(sh|bash)|\biwr\b[^|]*\|\s*iex|Invoke-Expression|\bkill(all)?\b|taskkill|Stop-Process|\breg\s+(add|delete)\b)/i;
export const isRiskyCommand = (c) => RISKY.test(c);

export function inWorkspace(p, extra = []) {
  const abs = path.resolve(p);
  const roots = [...loadSettings().workspaces, ...extra].map((r) => path.resolve(r));
  const lower = (s) => (process.platform === 'win32' || process.platform === 'darwin' ? s.toLowerCase() : s);
  return roots.some((r) => { const rel = path.relative(lower(r), lower(abs)); return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel)); });
}

export const READ_ROOTS = () => [DIRS.skills, DIRS.vault, DIRS.shots];

/**
 * → { decision: 'allow'|'ask'|'deny', reason?, danger? }
 * tool: { name, risk: 'read'|'write'|'exec'|'net'|'ui'|'mcp'|'meta' }
 */
export function decide(tool, args, ctx = {}) {
  const s = loadSettings();
  const mode = s.permissionMode;

  if (tool.name === 'run_command' && catastrophic(String(args.command || ''))) {
    return { decision: 'deny', reason: 'Perintah ini berpotensi menghancurkan sistem/data dan diblokir di semua mode.' };
  }
  if (tool.risk === 'meta') return { decision: 'allow' };
  if (s.alwaysAllow.includes(tool.name) && !(tool.name === 'run_command' && isRiskyCommand(String(args.command || '')))) return { decision: 'allow' };

  const paths = tool.paths ? tool.paths(args, ctx) : [];
  const outside = paths.filter((p) => !inWorkspace(p, tool.risk === 'read' ? READ_ROOTS() : []));

  if (mode === 'penuh') {
    return { decision: 'allow' };
  }
  switch (tool.risk) {
    case 'read':
      return outside.length ? { decision: 'ask', reason: `Membaca di luar folder kerja: ${outside[0]}` } : { decision: 'allow' };
    case 'write':
      if (outside.length) return { decision: 'ask', reason: `Menulis di luar folder kerja: ${outside[0]}` };
      return mode === 'auto-edit' ? { decision: 'allow' } : { decision: 'ask', reason: 'Mengubah berkas' };
    case 'exec':
      return { decision: 'ask', reason: 'Menjalankan perintah di komputer', danger: isRiskyCommand(String(args.command || '')) };
    case 'net':
      return tool.name === 'web_search' || tool.name === 'web_fetch' ? { decision: 'allow' } : { decision: 'ask', reason: 'Akses jaringan' };
    case 'ui':
      return { decision: 'ask', reason: 'Mengendalikan komputer / membuka aplikasi' };
    case 'mcp':
      return { decision: 'ask', reason: 'Alat dari server MCP' };
    default:
      return { decision: 'ask' };
  }
}
