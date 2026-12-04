// Klien MCP: sambungkan server MCP (stdio / HTTP) dan sediakan toolnya ke agen.
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { SSEClientTransport } from '@modelcontextprotocol/sdk/client/sse.js';
import { DIRS, atomicWrite, readJson } from '../config.js';

const cfgFile = () => path.join(DIRS.mcp, 'servers.json');
export const events = new EventEmitter();
const live = new Map(); // name -> { client, transport, status, tools, error }

export const safeName = (s) => String(s).replace(/[^a-zA-Z0-9_-]/g, '_').slice(0, 24);

export function readConfig() { return readJson(cfgFile(), { servers: {} }).servers || {}; }
function writeConfig(servers) { atomicWrite(cfgFile(), JSON.stringify({ servers }, null, 2)); }

/** Terima format Claude Desktop/Cursor ({"mcpServers":{...}}) atau {name, command, args}. */
export function normalizeInput(obj) {
  const src = obj.mcpServers || obj.servers || (obj.command || obj.url ? { [obj.name || 'server']: obj } : obj);
  const out = {};
  for (const [name, c] of Object.entries(src)) {
    if (!c || typeof c !== 'object') continue;
    if (!c.command && !c.url) throw new Error(`Server "${name}" perlu "command" (stdio) atau "url" (HTTP).`);
    out[safeName(name)] = { command: c.command, args: c.args || [], env: c.env || {}, cwd: c.cwd, url: c.url, headers: c.headers, disabled: !!c.disabled };
  }
  if (!Object.keys(out).length) throw new Error('Tidak ada server di JSON itu.');
  return out;
}

const maskUrlAuth = (s) => String(s).replace(/(\w+:\/\/[^:/\s@]+:)[^@\s]+@/, '$1•••@');
const mask = (o) => (o ? Object.fromEntries(Object.keys(o).map((k) => [k, '•••'])) : undefined);

export function status() {
  const cfg = readConfig();
  return Object.entries(cfg).map(([name, c]) => {
    const l = live.get(name);
    return { name, config: { ...c, args: c.args?.map(maskUrlAuth), url: c.url && maskUrlAuth(c.url), env: c.env ? mask(c.env) : {}, headers: mask(c.headers) }, status: c.disabled ? 'mati' : l?.status || 'berhenti', error: l?.error || null, tools: (l?.tools || []).map((t) => ({ name: t.name, description: t.description || '' })) };
  });
}

export async function connect(name) {
  const cfg = readConfig()[name];
  if (!cfg || cfg.disabled) return;
  await disconnect(name);
  const entry = { status: 'menyambung', tools: [], error: null };
  live.set(name, entry);
  events.emit('change');
  try {
    let transport;
    if (cfg.url) {
      const opts = cfg.headers ? { requestInit: { headers: cfg.headers } } : undefined;
      transport = new StreamableHTTPClientTransport(new URL(cfg.url), opts);
    } else {
      transport = new StdioClientTransport({ command: cfg.command, args: cfg.args || [], env: { ...process.env, ...(cfg.env || {}) }, cwd: cfg.cwd || undefined, stderr: 'ignore' });
    }
    const client = new Client({ name: 'neva-agents', version: '0.1.0' }, { capabilities: {} });
    await Promise.race([client.connect(transport), new Promise((_, rej) => setTimeout(() => rej(new Error('Waktu habis saat menyambung (60 dtk). Untuk `npx`, unduhan pertama bisa lama.')), 60000))]);
    const { tools } = await client.listTools();
    Object.assign(entry, { client, transport, tools, status: 'siap' });
    transport.onclose = () => { if (live.get(name) === entry && entry.status === 'siap') { entry.status = 'terputus'; events.emit('change'); } };
  } catch (e) {
    entry.status = 'galat'; entry.error = e.message || String(e);
  }
  events.emit('change');
}

export async function disconnect(name) {
  const l = live.get(name);
  if (!l) return;
  live.delete(name);
  try { await l.client?.close(); } catch {}
  try { await l.transport?.close(); } catch {}
}

export async function connectAll() {
  await Promise.all(Object.keys(readConfig()).map((n) => connect(n)));
}

export async function saveServers(incoming, { replace = false } = {}) {
  const cur = replace ? {} : readConfig();
  const next = { ...cur, ...incoming };
  writeConfig(next);
  await Promise.all(Object.keys(incoming).map((n) => connect(n)));
  return Object.keys(incoming);
}

export async function removeServer(name) {
  const cfg = readConfig();
  delete cfg[name];
  writeConfig(cfg);
  await disconnect(name);
  events.emit('change');
}

export async function setDisabled(name, disabled) {
  const cfg = readConfig();
  if (!cfg[name]) return;
  cfg[name].disabled = disabled;
  writeConfig(cfg);
  if (disabled) await disconnect(name); else await connect(name);
  events.emit('change');
}

export function mcpTools() {
  const out = [];
  for (const [server, l] of live) {
    if (l.status !== 'siap') continue;
    for (const t of l.tools) {
      const name = `mcp__${safeName(server)}__${String(t.name).replace(/[^a-zA-Z0-9_-]/g, '_')}`.slice(0, 64);
      out.push({
        name, risk: t.annotations?.readOnlyHint ? 'read' : 'mcp', mcp: { server, tool: t.name },
        description: `[MCP · ${server}] ${t.description || t.name}`.slice(0, 900),
        schema: t.inputSchema && t.inputSchema.type === 'object' ? t.inputSchema : { type: 'object', properties: {} },
        describe: () => `${server} → ${t.name}`,
        async run(args, ctx) {
          const cur = live.get(server);
          if (!cur?.client) throw new Error(`Server MCP "${server}" tidak tersambung.`);
          const res = await cur.client.callTool({ name: t.name, arguments: args || {} }, undefined, { signal: ctx.signal, timeout: 5 * 60 * 1000 });
          const parts = [];
          const images = [];
          for (const c of res.content || []) {
            if (c.type === 'text') parts.push(c.text);
            else if (c.type === 'image') parts.push(`[gambar ${c.mimeType || ''}]`);
            else if (c.type === 'resource') parts.push(c.resource?.text || `[resource ${c.resource?.uri}]`);
            else parts.push(`[${c.type}]`);
          }
          if (res.structuredContent && !parts.length) parts.push(JSON.stringify(res.structuredContent));
          void images;
          return { text: parts.join('\n') || '(kosong)', isError: !!res.isError };
        },
      });
    }
  }
  return out;
}

export async function shutdown() { await Promise.all([...live.keys()].map(disconnect)); }
