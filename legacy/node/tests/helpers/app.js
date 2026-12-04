import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
export const FAKE_LLAMA = path.join(root, 'tests', 'helpers', 'fake-llama-server.mjs');

/** noHome: tanpa NEVA_HOME (lokasi dipilih lewat API, penunjuk ditulis ke folder instalasi tiruan). */
export async function startApp({ env = {}, noHome = false } = {}) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'neva-home-'));
  const fakeHome = fs.mkdtempSync(path.join(os.tmpdir(), 'neva-uh-'));
  const homeEnv = noHome ? { NEVA_APP_ROOT: home, HOME: fakeHome, USERPROFILE: fakeHome } : { NEVA_HOME: home };
  const penv = { ...process.env }; if (noHome) delete penv.NEVA_HOME;
  const proc = spawn(process.execPath, [path.join(root, 'server', 'index.js')], { env: { ...penv, ...homeEnv, NEVA_PORT: String(20000 + Math.floor(Math.random() * 20000)), ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  const url = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('server tidak mulai: ' + out)), 15000);
    proc.stdout.on('data', (d) => { out += d; const m = out.match(/Buka\s+:\s+(http\S+)/); if (m) { clearTimeout(t); resolve(m[1]); } });
    proc.stderr.on('data', (d) => { out += d; });
    proc.on('exit', (c) => reject(new Error(`server berhenti ${c}: ${out}`)));
  });
  const u = new URL(url);
  const token = u.searchParams.get('t');
  const base = `${u.protocol}//${u.host}`;
  const headers = { Cookie: `neva_token=${token}`, 'Content-Type': 'application/json' };
  const api = async (method, p, body) => {
    const r = await fetch(base + p, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
    const text = await r.text();
    let j = null; try { j = JSON.parse(text); } catch {}
    return { status: r.status, json: j, text };
  };
  // Baca SSE chat sampai predikat terpenuhi.
  const watch = async (chatId, until, { last = 0, timeout = 20000 } = {}) => {
    const ctl = new AbortController();
    const t = setTimeout(() => ctl.abort(), timeout);
    const events = [];
    try {
      const r = await fetch(`${base}/api/chats/${chatId}/events?last=${last}`, { headers: { Cookie: headers.Cookie }, signal: ctl.signal });
      let buf = '';
      for await (const chunk of r.body) {
        buf += Buffer.from(chunk).toString();
        let i;
        while ((i = buf.indexOf('\n\n')) >= 0) {
          const block = buf.slice(0, i); buf = buf.slice(i + 2);
          const d = block.split('\n').find((l) => l.startsWith('data:'));
          if (!d) continue;
          const ev = JSON.parse(d.slice(5));
          if (!ev.type) continue;
          events.push(ev);
          const r2 = await until(ev, events);
          if (r2) { ctl.abort(); clearTimeout(t); return events; }
        }
      }
    } catch (e) { if (e.name !== 'AbortError') throw e; }
    clearTimeout(t);
    return events;
  };
  return { home, base, token, headers, api, watch, url, log: () => out, stop: async () => { proc.kill('SIGTERM'); await new Promise((r) => { proc.once('exit', r); setTimeout(r, 3000); }); } };
}
