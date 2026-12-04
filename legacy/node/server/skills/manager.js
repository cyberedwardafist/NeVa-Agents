// Skill = folder berisi SKILL.md (format yang sama dengan skill Claude: frontmatter name + description).
// Bisa dipasang dari repo GitHub mana pun (obra/superpowers, mattpocock/skills, vercel-labs/agent-skills, dst.)
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import crypto from 'node:crypto';
import AdmZip from 'adm-zip';
import { DIRS, atomicWrite, readJson } from '../config.js';
import { makeReport, scanSkillDir, scanZipEntries } from '../safety.js';

const stateFile = () => path.join(DIRS.skills, '_status.json');
const sourcesFile = () => path.join(DIRS.skills, '_sumber.json');
export const codeloadBase = () => (process.env.NEVA_GH_CODELOAD || 'https://codeload.github.com').replace(/\/+$/, '');
export const ghApiBase = () => (process.env.NEVA_GH_API || 'https://api.github.com').replace(/\/+$/, '');

export function parseFrontmatter(text) {
  const m = text.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/);
  if (!m) return { meta: {}, body: text };
  const meta = {};
  const lines = m[1].split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const kv = lines[i].match(/^([A-Za-z0-9_-]+):\s*(.*)$/);
    if (!kv) continue;
    let v = kv[2].trim();
    if (/^[>|][+-]?$/.test(v)) {
      const buf = [];
      while (i + 1 < lines.length && (/^\s+/.test(lines[i + 1]) || lines[i + 1] === '')) buf.push(lines[++i].trim());
      v = buf.join(v.startsWith('>') ? ' ' : '\n').trim();
    } else if (v === '' && i + 1 < lines.length && /^\s+\S/.test(lines[i + 1])) {
      const buf = [];
      while (i + 1 < lines.length && /^\s+/.test(lines[i + 1])) buf.push(lines[++i].trim());
      v = buf.join(' ');
    }
    v = v.replace(/^(["'])([\s\S]*)\1$/, '$2');
    meta[kv[1]] = v;
  }
  return { meta, body: m[2] };
}

function walkSkillDirs(root, depth = 0, out = []) {
  if (depth > 7) return out;
  let ents = [];
  try { ents = fs.readdirSync(root, { withFileTypes: true }); } catch { return out; }
  if (ents.some((e) => e.isFile() && /^SKILL\.md$/i.test(e.name))) { out.push(root); return out; } // skill tidak bersarang di skill
  for (const e of ents) if (e.isDirectory() && !['node_modules', '.git', '.github'].includes(e.name)) walkSkillDirs(path.join(root, e.name), depth + 1, out);
  return out;
}

export function listSkills() {
  const disabled = new Set(readJson(stateFile(), { disabled: [] }).disabled);
  const out = [];
  for (const dir of walkSkillDirs(DIRS.skills)) {
    const file = fs.readdirSync(dir).find((n) => /^SKILL\.md$/i.test(n));
    let txt = '';
    try { txt = fs.readFileSync(path.join(dir, file), 'utf8'); } catch { continue; }
    const { meta, body } = parseFrontmatter(txt);
    const rel = path.relative(DIRS.skills, dir).split(path.sep).join('/');
    const name = (meta.name || path.basename(dir)).trim();
    out.push({
      id: rel, name, description: (meta.description || body.trim().split('\n').find((l) => l.trim() && !l.startsWith('#')) || '').trim().slice(0, 600),
      source: rel.includes('/') ? rel.split('/')[0] : 'lokal', dir, enabled: !disabled.has(rel), files: fs.readdirSync(dir).filter((n) => !/^SKILL\.md$/i.test(n)).length,
    });
  }
  out.sort((a, b) => a.source.localeCompare(b.source) || a.name.localeCompare(b.name));
  return out;
}

export function getSkill(nameOrId) {
  const all = listSkills();
  return all.find((s) => s.id === nameOrId) || all.find((s) => s.name.toLowerCase() === String(nameOrId).toLowerCase() && s.enabled) || all.find((s) => s.name.toLowerCase() === String(nameOrId).toLowerCase()) || null;
}

export function readSkill(nameOrId) {
  const s = getSkill(nameOrId);
  if (!s) return null;
  const file = fs.readdirSync(s.dir).find((n) => /^SKILL\.md$/i.test(n));
  const { body } = parseFrontmatter(fs.readFileSync(path.join(s.dir, file), 'utf8'));
  const refs = [];
  const walk = (d, depth) => { if (depth > 2) return; for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p, depth + 1); else if (!/^SKILL\.md$/i.test(e.name)) refs.push(p); } };
  walk(s.dir, 0);
  return { ...s, body, refs: refs.slice(0, 60) };
}

export function setEnabled(id, enabled) {
  const st = readJson(stateFile(), { disabled: [] });
  const set = new Set(st.disabled);
  if (enabled) set.delete(id); else set.add(id);
  atomicWrite(stateFile(), JSON.stringify({ disabled: [...set] }));
}

export function removeSkill(id) {
  const s = listSkills().find((x) => x.id === id);
  if (!s) return false;
  fs.rmSync(s.dir, { recursive: true, force: true });
  return true;
}

export function removeSource(source) {
  const dir = path.join(DIRS.skills, source.replace(/[\\/]/g, ''));
  if (!fs.existsSync(dir)) return false;
  fs.rmSync(dir, { recursive: true, force: true });
  const src = readJson(sourcesFile(), {});
  delete src[source];
  atomicWrite(sourcesFile(), JSON.stringify(src, null, 2));
  return true;
}

export const listSources = () => readJson(sourcesFile(), {});

export function parseGithub(input) {
  const s = String(input || '').trim().replace(/\.git$/i, '');
  let m = s.match(/^(?:https?:\/\/)?(?:www\.)?github\.com\/([^/\s]+)\/([^/\s#?]+)(?:\/tree\/([^/\s#?]+)(?:\/(.+?))?)?\/?(?:[#?].*)?$/i);
  if (!m) m = s.match(/^([A-Za-z0-9][\w.-]*)\/([\w.-]+)()()$/);
  if (!m) throw new Error('Bukan tautan GitHub yang dikenali. Contoh: https://github.com/obra/superpowers');
  return { owner: m[1], repo: m[2], branch: m[3] || null, subpath: (m[4] || '').replace(/\/+$/, '') };
}

async function fetchZip(owner, repo, branch, headers = {}) {
  const tries = branch ? [branch] : ['HEAD', 'main', 'master'];
  let last = null;
  for (const b of tries) {
    const ref = b === 'HEAD' ? 'HEAD' : `refs/heads/${b}`;
    const r = await fetch(`${codeloadBase()}/${owner}/${repo}/zip/${ref}`, { headers: { 'User-Agent': 'NeVaAgents', ...headers }, redirect: 'follow', signal: AbortSignal.timeout(120000) });
    if (r.ok) return { buf: Buffer.from(await r.arrayBuffer()), branch: b };
    last = r.status;
    if (r.status === 404 && branch) break;
  }
  throw new Error(last === 404 ? `Repo ${owner}/${repo} tidak ditemukan (atau privat).` : `GitHub membalas ${last}.`);
}

function copyDir(src, dst) {
  fs.mkdirSync(dst, { recursive: true });
  for (const e of fs.readdirSync(src, { withFileTypes: true })) {
    if (e.name === '.git' || e.isSymbolicLink()) continue; // tautan simbolik tidak diikuti (bisa menunjuk ke berkas di luar skill)
    const s = path.join(src, e.name); const d = path.join(dst, e.name);
    if (e.isDirectory()) copyDir(s, d); else fs.copyFileSync(s, d);
  }
}

// ---------- pemasangan dua tahap: unduh + periksa (stage), lalu pasang ----------
// Yang diperiksa persis yang dipasang: hasil unduhan disimpan sementara dan dipasang dari salinan itu, bukan diunduh ulang.
const stages = new Map(); // token -> { tmp, root, report, meta, timer }
const STAGE_TTL = 10 * 60 * 1000;

export function discardStage(token) {
  const s = stages.get(token);
  if (!s) return;
  clearTimeout(s.timer);
  stages.delete(token);
  fs.rmSync(s.tmp, { recursive: true, force: true });
}
export const stageReport = (token) => stages.get(token)?.report || null;

/** Unduh repo, ekstrak ke folder sementara, dan periksa keamanannya. Belum memasang apa pun. */
export async function stageGithub(input, { headers } = {}) {
  const { owner, repo, branch, subpath } = parseGithub(input);
  const { buf, branch: used } = await fetchZip(owner, repo, branch, headers);
  const zip = new AdmZip(buf);
  const zf = scanZipEntries(zip.getEntries());
  for (const n of zf.skip) { try { zip.deleteFile(n); } catch {} } // entri berbahaya tidak pernah diekstrak
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'neva-skill-'));
  try {
    zip.extractAllTo(tmp, true);
    const top = fs.readdirSync(tmp).find((n) => fs.statSync(path.join(tmp, n)).isDirectory());
    let root = path.join(tmp, top);
    if (subpath) root = path.join(root, subpath);
    if (!fs.existsSync(root)) throw new Error(`Subfolder "${subpath}" tidak ada di repo.`);
    const dirs = walkSkillDirs(root);
    if (!dirs.length) {
      const e = new Error('Repo ini tidak berisi skill (tidak ada SKILL.md). Kalau ini sebuah aplikasi/alat, cari di tab Konektor.');
      e.code = 'NO_SKILLS';
      throw e;
    }
    const items = [{ name: `${owner}/${repo} (arsip)`, findings: zf.findings }];
    for (const d of dirs) items.push({ name: path.relative(root, d).split(path.sep).join('/') || path.basename(root), findings: scanSkillDir(d) });
    const report = makeReport('skill', `${owner}/${repo}`, items);
    const token = crypto.randomUUID();
    const timer = setTimeout(() => discardStage(token), STAGE_TTL);
    timer.unref?.();
    stages.set(token, { tmp, root, report, meta: { url: `https://github.com/${owner}/${repo}`, branch: used, subpath, source: `${owner}__${repo}` }, timer });
    return { token, report };
  } catch (e) { fs.rmSync(tmp, { recursive: true, force: true }); throw e; }
}

/** Pasang hasil stageGithub. Pemanggil bertanggung jawab atas keputusan lanjut/batal. */
export function installStaged(token) {
  const s = stages.get(token);
  if (!s) { const e = new Error('Pemeriksaan sudah kedaluwarsa. Ulangi pemasangan.'); e.status = 410; throw e; }
  try {
    const { source, ...meta } = s.meta;
    return installFromDir(s.root, source, meta);
  } finally { discardStage(token); }
}

/** Pasang tanpa gerbang keamanan (untuk kode internal/tes). Rute HTTP memakai stageGithub + installStaged. */
export async function installFromGithub(input, opts) {
  const { token } = await stageGithub(input, opts);
  return installStaged(token);
}

export function installFromDir(root, sourceName, meta = {}) {
  const found = walkSkillDirs(root);
  if (!found.length) {
    const e = new Error('Repo ini tidak berisi skill (tidak ada SKILL.md). Kalau ini sebuah aplikasi/alat, cari di tab Konektor.');
    e.code = 'NO_SKILLS';
    throw e;
  }
  const dest = path.join(DIRS.skills, sourceName);
  fs.rmSync(dest, { recursive: true, force: true });
  const names = [];
  for (const d of found) {
    const rel = path.relative(root, d);
    const name = rel ? rel.split(path.sep).join('__') : path.basename(root);
    copyDir(d, path.join(dest, name));
    names.push(name);
  }
  const src = readJson(sourcesFile(), {});
  src[sourceName] = { ...meta, installedAt: Date.now(), count: found.length };
  atomicWrite(sourcesFile(), JSON.stringify(src, null, 2));
  return { source: sourceName, count: found.length, names };
}

export function skillsPrompt() {
  const on = listSkills().filter((s) => s.enabled);
  if (!on.length) return '';
  const lines = on.slice(0, 80).map((s) => `- ${s.name}: ${s.description.replace(/\s+/g, ' ').slice(0, 220)}`);
  return `Skill tersedia (panggil use_skill dengan namanya begitu tugas cocok dengan deskripsinya, SEBELUM mengerjakan):\n${lines.join('\n')}${on.length > 80 ? `\n… dan ${on.length - 80} lainnya (use_skill menerima nama apa pun).` : ''}`;
}
