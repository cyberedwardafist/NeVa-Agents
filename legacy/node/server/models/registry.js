// Daftar model terpasang: <HOME>/models/registry.json
import fs from 'node:fs';
import path from 'node:path';
import { DIRS, atomicWrite, readJson, uid, isManaged } from '../config.js';

const file = () => path.join(DIRS.models, 'registry.json');
const read = () => readJson(file(), { models: [] }).models;
const write = (models) => atomicWrite(file(), JSON.stringify({ models }, null, 2), 0o600);

export const listModels = () => read().map(withAbs);
export const getModel = (id) => listModels().find((m) => m.id === id) || null;

export function withAbs(m) {
  if (m.source !== 'local') return m;
  return { ...m, paths: m.files.map((f) => path.resolve(DIRS.models, f)), mmprojPath: m.mmproj ? path.resolve(DIRS.models, m.mmproj) : null };
}

export function slug(name) {
  return String(name).toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 48) || 'model';
}

export function addModel(entry) {
  const models = read();
  let id = entry.id || slug(entry.name);
  while (models.some((m) => m.id === id)) id = `${slug(entry.name)}-${uid().slice(0, 4)}`;
  const m = { ctx: 8192, gpuLayers: null, extraArgs: '', addedAt: Date.now(), ...entry, id };
  models.push(m);
  write(models);
  return withAbs(m);
}

export function updateModel(id, patch) {
  const models = read();
  const i = models.findIndex((m) => m.id === id);
  if (i < 0) return null;
  models[i] = { ...models[i], ...patch, id };
  write(models);
  return withAbs(models[i]);
}

export function removeModel(id, { deleteFiles = true } = {}) {
  const models = read();
  const m = models.find((x) => x.id === id);
  if (!m) return false;
  write(models.filter((x) => x.id !== id));
  if (deleteFiles && m.source === 'local') {
    for (const f of [...m.files, m.mmproj].filter(Boolean)) {
      const abs = path.resolve(DIRS.models, f);
      if (!isManaged(abs)) continue; // model "dipakai di tempat": berkas asli milik pengguna, tidak pernah dihapus
      try { fs.rmSync(abs, { force: true }); } catch {}
    }
  }
  return true;
}
