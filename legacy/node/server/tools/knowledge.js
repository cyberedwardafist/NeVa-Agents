// Alat pengetahuan: agen menyimpan dan mencari catatan di vault Obsidian, dan menjelajah graf (graphify bila ada).
import * as vault from '../vault/index.js';
import * as graphify from '../vault/graphify.js';

export const knowledgeTools = [
  {
    name: 'note_save', risk: 'meta',
    description: 'Simpan pengetahuan tahan-lama sebagai catatan di vault Obsidian (folder Pengetahuan). Tulis isi yang berdiri sendiri (fakta, keputusan, cara kerja, ringkasan riset), bukan obrolan. Sebut konsep terkait dengan [[Nama Catatan]] di dalam isi atau lewat links, supaya terhubung di graf. Beda dengan memory_save: ini untuk pengetahuan/topik, memory_save untuk fakta tentang pengguna.',
    schema: { type: 'object', properties: { title: { type: 'string', description: 'Judul catatan, singkat dan spesifik' }, content: { type: 'string', description: 'Isi Markdown' }, links: { type: 'array', items: { type: 'string' }, description: 'Nama catatan lain yang terkait (tanpa kurung siku)' }, tags: { type: 'array', items: { type: 'string' } }, append: { type: 'boolean', description: 'true = tambahkan ke catatan yang sudah ada dengan judul sama' } }, required: ['title', 'content'] },
    describe: (a) => `Simpan catatan “${a.title}”`,
    async run(a) {
      const r = vault.saveNote({ title: a.title, content: a.content, links: a.links || [], tags: a.tags || [], append: !!a.append });
      return { text: `${r.created ? 'Catatan baru' : 'Catatan diperbarui'}: ${r.rel}` };
    },
  },
  {
    name: 'note_search', risk: 'meta',
    description: 'Cari di seluruh vault Obsidian (percakapan lama, memori, sumber web, berkas, pengetahuan). Dipakai untuk mengingat apa yang sudah pernah dibahas atau dipelajari sebelum menjawab dari nol. Hasil berisi path catatan; baca isinya dengan read_file.',
    schema: { type: 'object', properties: { query: { type: 'string' }, limit: { type: 'integer' } }, required: ['query'] },
    async run(a) {
      const r = vault.searchNotes(a.query, Math.min(15, a.limit || 8));
      if (!r.length) return { text: 'Tidak ada catatan yang cocok.' };
      return { text: r.map((x, i) => `${i + 1}. ${x.title}  [${x.rel}]\n   …${x.snippet}…`).join('\n') };
    },
  },
  {
    name: 'graph_query', risk: 'meta',
    description: 'Jelajahi graf pengetahuan: pertanyaan atau nama konsep → simpul dan hubungan terkait. Memakai graphify bila sudah dibangun (hubungan semantik antar konsep), selain itu memakai tautan [[wiki]] antar catatan.',
    schema: { type: 'object', properties: { question: { type: 'string', description: 'Pertanyaan atau nama konsep/catatan' } }, required: ['question'] },
    async run(a) {
      const g = await graphify.query(a.question);
      if (g) return { text: `[graphify]\n${g.slice(0, 6000)}` };
      const n = vault.neighbors(a.question);
      if (!n) return { text: 'Tidak ada simpul yang cocok. Coba note_search untuk pencarian teks.' };
      return { text: `[tautan vault] ${n.start.label}${n.start.rel ? `  (${n.start.rel})` : ''}\n${n.items.length ? n.items.map((i) => `${i.dir} ${i.kind}: ${i.node?.label}${i.node?.rel ? `  [${i.node.rel}]` : ''}`).join('\n') : '(belum ada tautan)'}` };
    },
  },
];
