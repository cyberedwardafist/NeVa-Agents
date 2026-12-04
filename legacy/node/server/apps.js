// Aplikasi yang bisa dihubungkan ke NeVa: daftar katalog + pembuat konfigurasi server MCP dari isian pengguna.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { CATALOG } from './catalog.js';

export const CURSOR_SERVER = path.join(path.dirname(fileURLToPath(import.meta.url)), 'mcp', 'servers', 'cursor.mjs');
export const CATEGORIES = ['Pengembangan', 'Produktivitas', 'Data', 'Web & Pencarian', 'Desain & Media'];

export const findApp = (id) => CATALOG.apps.find((a) => a.id === id) || null;

/** Perintah untuk menjalankan skrip Node bawaan: di Electron pakai ELECTRON_RUN_AS_NODE. */
export function nodeRunner() {
  return { command: process.execPath, env: process.versions.electron ? { ELECTRON_RUN_AS_NODE: '1' } : {} };
}

const fill = (str, vars) => String(str).replace(/\{([A-Z0-9_]+)\}/g, (m, k) => (k in vars ? vars[k] : m));

function cleanValues(app, values) {
  const out = {};
  for (const f of app.fields || []) {
    const v = String(values?.[f.key] ?? '').trim();
    if (!v && !f.optional) throw new Error(`Isi dulu: ${f.label}`);
    out[f.key] = v;
  }
  return out;
}

/** Bangun konfigurasi server MCP dari katalog + isian. Bagian kosong (arg/env/header) dibuang. */
export function buildAppConfig(app, values, runner = nodeRunner()) {
  if (!app || app.kind !== 'mcp') throw new Error('Bukan aplikasi MCP.');
  const vars = { ...cleanValues(app, values), NODE: runner.command, CURSOR_SERVER };
  const c = app.config;
  const cfg = {};
  if (c.command) cfg.command = fill(c.command, vars);
  if (c.args) cfg.args = c.args.map((a) => fill(a, vars)).filter((a) => a !== '');
  if (c.url) cfg.url = fill(c.url, vars);
  const map = (o) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, fill(v, vars)]).filter(([, v]) => v !== ''));
  const env = { ...(c.env ? map(c.env) : {}), ...(app.id === 'cursor' ? runner.env : {}) };
  if (Object.keys(env).length) cfg.env = env;
  if (c.headers) { const h = map(c.headers); if (Object.keys(h).length) cfg.headers = h; }
  return cfg;
}

/** Nilai untuk konektor bawaan (pengaturan.connectors[id]). Rahasia kosong = tidak diubah. */
export function builtinValues(app, values) {
  const out = {};
  for (const f of app.fields || []) {
    const v = String(values?.[f.key] ?? '').trim();
    if (f.secret && !v) continue;
    out[f.key] = v;
  }
  for (const f of app.fields || []) if (!f.optional && !f.secret && !out[f.key]) throw new Error(`Isi dulu: ${f.label}`);
  return out;
}

/** Katalog untuk klien: tanpa rincian internal config. */
export function publicCatalog() {
  return {
    skills: CATALOG.skills,
    categories: CATEGORIES,
    apps: CATALOG.apps.map(({ config, ...a }) => ({ ...a, cmd: config ? (config.url || [config.command === '{NODE}' ? 'node' : config.command, ...(config.args || []).map((x) => (x === '{CURSOR_SERVER}' ? 'cursor.mjs' : x))].join(' ')) : null })),
  };
}
