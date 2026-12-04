// Penyimpanan chat: satu berkas JSON per percakapan, di <HOME>/chats.
import fs from 'node:fs';
import path from 'node:path';
import { DIRS, atomicWrite, readJson, uid } from './config.js';

// Pengait: vault Obsidian mendaftar di sini supaya tiap perubahan percakapan ikut ditulis sebagai catatan.
export const hooks = { save: [], remove: [] };
const fire = (list, arg) => { for (const f of list) { try { f(arg); } catch (e) { console.error('[store-hook]', e.message); } } };

const file = (id) => path.join(DIRS.chats, `${id.replace(/[^a-z0-9_-]/gi, '')}.json`);

export function createChat({ title = 'Percakapan baru', modelId = null, cwd = null } = {}) {
  const now = Date.now();
  const chat = { id: uid('c_'), title, modelId, cwd, createdAt: now, updatedAt: now, pinned: false, messages: [], tasks: [], pending: null };
  save(chat);
  return chat;
}

export function getChat(id) {
  if (!id) return null;
  return readJson(file(id), null);
}

export function save(chat) {
  chat.updatedAt = Date.now();
  atomicWrite(file(chat.id), JSON.stringify(chat));
  fire(hooks.save, chat);
  return chat;
}

export function listChats() {
  let names = [];
  try { names = fs.readdirSync(DIRS.chats).filter((n) => n.endsWith('.json')); } catch {}
  const out = [];
  for (const n of names) {
    const c = readJson(path.join(DIRS.chats, n), null);
    if (!c) continue;
    out.push({ id: c.id, title: c.title, updatedAt: c.updatedAt, createdAt: c.createdAt, pinned: !!c.pinned, modelId: c.modelId, pending: !!c.pending, count: c.messages.length });
  }
  out.sort((a, b) => (b.pinned - a.pinned) || (b.updatedAt - a.updatedAt));
  return out;
}

export function deleteChat(id) {
  try { fs.unlinkSync(file(id)); fire(hooks.remove, id); return true; } catch { return false; }
}

export function searchChats(q) {
  const needle = String(q || '').toLowerCase().trim();
  if (!needle) return [];
  const res = [];
  for (const meta of listChats()) {
    const c = getChat(meta.id);
    if (!c) continue;
    let hit = c.title.toLowerCase().includes(needle) ? c.title : null;
    if (!hit) {
      for (const m of c.messages) {
        const t = typeof m.content === 'string' ? m.content : '';
        const i = t.toLowerCase().indexOf(needle);
        if (i >= 0) { hit = t.slice(Math.max(0, i - 40), i + 80).replace(/\s+/g, ' '); break; }
      }
    }
    if (hit) res.push({ id: c.id, title: c.title, snippet: hit, updatedAt: c.updatedAt });
  }
  return res.slice(0, 30);
}
