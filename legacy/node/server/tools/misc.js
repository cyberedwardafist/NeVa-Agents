import fs from 'node:fs';
import path from 'node:path';
import { DIRS } from '../config.js';
import { readSkill } from '../skills/manager.js';

const topicFile = (t) => path.join(DIRS.memory, `${String(t || 'umum').toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-|-$/g, '') || 'umum'}.md`);

export function memoryIndex() {
  let files = [];
  try { files = fs.readdirSync(DIRS.memory).filter((n) => n.endsWith('.md')); } catch {}
  if (!files.length) return '';
  const lines = [];
  for (const f of files.slice(0, 30)) {
    const txt = fs.readFileSync(path.join(DIRS.memory, f), 'utf8');
    lines.push(`## ${f.replace(/\.md$/, '')}\n${txt.trim().slice(0, 900)}`);
  }
  return lines.join('\n\n').slice(0, 6000);
}

export const miscTools = [
  {
    name: 'use_skill', risk: 'meta',
    description: 'Muat instruksi lengkap sebuah skill (lihat daftar skill di prompt sistem). Panggil ini dulu bila tugas cocok dengan sebuah skill, lalu ikuti isinya. Berkas pendukung skill bisa dibaca dengan read_file.',
    schema: { type: 'object', properties: { name: { type: 'string' } }, required: ['name'] },
    async run(a) {
      const s = readSkill(a.name);
      if (!s) throw new Error(`Skill "${a.name}" tidak ditemukan.`);
      return { text: `# Skill: ${s.name}\n(folder: ${s.dir})\n\n${s.body.trim()}${s.refs.length ? `\n\n---\nBerkas pendukung (baca dengan read_file bila perlu):\n${s.refs.join('\n')}` : ''}` };
    },
  },
  {
    name: 'update_tasks', risk: 'meta',
    description: 'Perbarui daftar tugas yang terlihat pengguna untuk pekerjaan multi-langkah. Kirim SELURUH daftar tiap kali. status: pending | in_progress | completed. Satu saja yang in_progress.',
    schema: { type: 'object', properties: { tasks: { type: 'array', items: { type: 'object', properties: { text: { type: 'string' }, status: { type: 'string', enum: ['pending', 'in_progress', 'completed'] } }, required: ['text', 'status'] } } }, required: ['tasks'] },
    async run(a, ctx) {
      ctx.chat.tasks = (a.tasks || []).map((t, i) => ({ id: i + 1, text: String(t.text).slice(0, 200), status: t.status }));
      ctx.emit?.({ type: 'tasks', tasks: ctx.chat.tasks });
      return { text: `Daftar tugas diperbarui (${ctx.chat.tasks.filter((t) => t.status === 'completed').length}/${ctx.chat.tasks.length} selesai).` };
    },
  },
  {
    name: 'memory_save', risk: 'meta',
    description: 'Simpan fakta/preferensi pengguna yang tahan lama ke memori bersama (berlaku di semua percakapan). Satu baris ringkas per fakta. Jangan simpan rahasia/kata sandi.',
    schema: { type: 'object', properties: { topic: { type: 'string', description: 'mis. profil, preferensi, proyek-x' }, note: { type: 'string' } }, required: ['note'] },
    async run(a) {
      const f = topicFile(a.topic);
      fs.mkdirSync(DIRS.memory, { recursive: true });
      fs.appendFileSync(f, `- ${String(a.note).replace(/\n+/g, ' ').trim()}\n`);
      return { text: `Disimpan di memori/${path.basename(f)}` };
    },
  },
  {
    name: 'memory_read', risk: 'meta',
    description: 'Baca memori bersama. Tanpa topic = daftar semua topik.',
    schema: { type: 'object', properties: { topic: { type: 'string' } } },
    async run(a) {
      if (!a.topic) { const l = fs.existsSync(DIRS.memory) ? fs.readdirSync(DIRS.memory).filter((n) => n.endsWith('.md')) : []; return { text: l.length ? l.map((n) => n.replace(/\.md$/, '')).join('\n') : '(memori kosong)' }; }
      const f = topicFile(a.topic);
      return { text: fs.existsSync(f) ? fs.readFileSync(f, 'utf8') : '(topik belum ada)' };
    },
  },
];
