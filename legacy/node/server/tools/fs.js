import fs from 'node:fs';
import path from 'node:path';

const MAX_READ = 200_000;
const SKIP = new Set(['node_modules', '.git', '.next', 'dist', 'build', '__pycache__', '.venv', 'venv', 'target', '.cache']);

const resolveIn = (cwd, p) => path.resolve(cwd, String(p || '.').replace(/^~(?=$|[\\/])/, process.env.HOME || process.env.USERPROFILE || '~'));

export const fsTools = [
  {
    name: 'read_file', risk: 'read',
    description: 'Baca berkas teks. Beri offset/limit (nomor baris) untuk berkas besar. Hasil diberi nomor baris.',
    schema: { type: 'object', properties: { path: { type: 'string' }, offset: { type: 'integer', description: 'baris mulai (1)' }, limit: { type: 'integer', description: 'jumlah baris (maks 2000)' } }, required: ['path'] },
    paths: (a, ctx) => [resolveIn(ctx?.cwd || process.cwd(), a.path)],
    async run(a, ctx) {
      const f = resolveIn(ctx.cwd, a.path);
      const st = fs.statSync(f);
      if (st.isDirectory()) throw new Error('Ini folder, gunakan list_dir.');
      const buf = fs.readFileSync(f);
      if (buf.subarray(0, 4096).includes(0)) return { text: `(berkas biner, ${st.size} byte — tidak ditampilkan)` };
      const lines = buf.toString('utf8').split(/\r?\n/);
      const start = Math.max(1, a.offset || 1);
      const lim = Math.min(2000, a.limit || 2000);
      let out = lines.slice(start - 1, start - 1 + lim).map((l, i) => `${String(start + i).padStart(5)}  ${l}`).join('\n');
      if (out.length > MAX_READ) out = out.slice(0, MAX_READ) + '\n… (dipotong)';
      const more = start - 1 + lim < lines.length ? `\n… masih ada ${lines.length - (start - 1 + lim)} baris lagi (pakai offset).` : '';
      return { text: out + more };
    },
  },
  {
    name: 'write_file', risk: 'write',
    description: 'Tulis (timpa) berkas. Folder induk dibuat otomatis. Untuk perubahan kecil pakai edit_file.',
    schema: { type: 'object', properties: { path: { type: 'string' }, content: { type: 'string' } }, required: ['path', 'content'] },
    paths: (a, ctx) => [resolveIn(ctx?.cwd || process.cwd(), a.path)],
    describe: (a) => `Tulis ${a.path} (${(a.content || '').length} karakter)`,
    async run(a, ctx) {
      const f = resolveIn(ctx.cwd, a.path);
      const existed = fs.existsSync(f);
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, a.content);
      return { text: `${existed ? 'Menimpa' : 'Membuat'} ${f} (${a.content.length} karakter)`, file: f };
    },
  },
  {
    name: 'edit_file', risk: 'write',
    description: 'Ganti teks persis di berkas. old_string harus unik kecuali replace_all=true.',
    schema: { type: 'object', properties: { path: { type: 'string' }, old_string: { type: 'string' }, new_string: { type: 'string' }, replace_all: { type: 'boolean' } }, required: ['path', 'old_string', 'new_string'] },
    paths: (a, ctx) => [resolveIn(ctx?.cwd || process.cwd(), a.path)],
    describe: (a) => `Ubah ${a.path}`,
    async run(a, ctx) {
      const f = resolveIn(ctx.cwd, a.path);
      const src = fs.readFileSync(f, 'utf8');
      if (!a.old_string) throw new Error('old_string kosong.');
      const n = src.split(a.old_string).length - 1;
      if (n === 0) throw new Error('old_string tidak ditemukan. Baca ulang berkas dan salin persis (termasuk spasi).');
      if (n > 1 && !a.replace_all) throw new Error(`old_string muncul ${n}×; perluas konteksnya atau set replace_all.`);
      fs.writeFileSync(f, a.replace_all ? src.split(a.old_string).join(a.new_string) : src.replace(a.old_string, () => a.new_string));
      return { text: `Diubah ${f} (${a.replace_all ? n : 1} penggantian)`, file: f };
    },
  },
  {
    name: 'list_dir', risk: 'read',
    description: 'Daftar isi folder (folder diberi akhiran /). recursive=true untuk pohon (maks 3 tingkat).',
    schema: { type: 'object', properties: { path: { type: 'string' }, recursive: { type: 'boolean' } } },
    paths: (a, ctx) => [resolveIn(ctx?.cwd || process.cwd(), a.path || '.')],
    async run(a, ctx) {
      const root = resolveIn(ctx.cwd, a.path || '.');
      const out = [];
      const walk = (dir, depth) => {
        let ents = [];
        try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch (e) { out.push(`${'  '.repeat(depth)}(tidak bisa dibaca: ${e.code})`); return; }
        ents.sort((x, y) => (y.isDirectory() - x.isDirectory()) || x.name.localeCompare(y.name));
        for (const e of ents) {
          if (out.length > 400) return;
          out.push(`${'  '.repeat(depth)}${e.name}${e.isDirectory() ? '/' : ''}`);
          if (a.recursive && e.isDirectory() && depth < 2 && !SKIP.has(e.name)) walk(path.join(dir, e.name), depth + 1);
        }
      };
      walk(root, 0);
      return { text: `${root}\n${out.join('\n') || '(kosong)'}${out.length > 400 ? '\n… (dipotong)' : ''}` };
    },
  },
  {
    name: 'search_files', risk: 'read',
    description: 'Cari teks (regex) di dalam berkas pada sebuah folder. Abaikan node_modules/.git. Opsional filter ekstensi/nama dengan `glob` sederhana seperti *.js.',
    schema: { type: 'object', properties: { pattern: { type: 'string' }, path: { type: 'string' }, glob: { type: 'string' }, ignore_case: { type: 'boolean' } }, required: ['pattern'] },
    paths: (a, ctx) => [resolveIn(ctx?.cwd || process.cwd(), a.path || '.')],
    async run(a, ctx) {
      const root = resolveIn(ctx.cwd, a.path || '.');
      let re;
      try { re = new RegExp(a.pattern, a.ignore_case ? 'i' : ''); } catch (e) { throw new Error(`Regex tidak valid: ${e.message}`); }
      const g = a.glob ? new RegExp('^' + a.glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.') + '$', 'i') : null;
      const hits = [];
      let scanned = 0;
      const walk = (dir) => {
        if (hits.length >= 120 || scanned > 8000) return;
        let ents = [];
        try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
        for (const e of ents) {
          const p = path.join(dir, e.name);
          if (e.isDirectory()) { if (!SKIP.has(e.name)) walk(p); continue; }
          if (g && !g.test(e.name)) continue;
          let st; try { st = fs.statSync(p); } catch { continue; }
          if (st.size > 2_000_000) continue;
          scanned++;
          let txt; try { txt = fs.readFileSync(p, 'utf8'); } catch { continue; }
          if (txt.includes('\0')) continue;
          const lines = txt.split(/\r?\n/);
          for (let i = 0; i < lines.length && hits.length < 120; i++) if (re.test(lines[i])) hits.push(`${path.relative(root, p)}:${i + 1}: ${lines[i].trim().slice(0, 200)}`);
        }
      };
      walk(root);
      return { text: hits.length ? hits.join('\n') + (hits.length >= 120 ? '\n… (dibatasi 120 hasil)' : '') : `Tidak ada yang cocok (${scanned} berkas dipindai).` };
    },
  },
];
