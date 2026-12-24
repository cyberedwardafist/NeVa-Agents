// Deteksi buatan pengguna: nama sendiri untuk benda yang sudah dikenali mesin. Logika murni, tanpa DOM.
import { LABEL_ID } from './detect-core.js';

export const CLASSES = Object.entries(LABEL_ID).filter(([k]) => k !== 'person');

/** Kelas yang disebut dalam teks (nama Indonesia atau Inggris, kata utuh). */
export function matchClasses(text) {
  const t = ` ${String(text).toLowerCase().replace(/[^a-z0-9]+/g, ' ')} `;
  return CLASSES.filter(([en, id]) => t.includes(` ${en} `) || t.includes(` ${id.toLowerCase()} `)).map(([en]) => en);
}

/** Ganti label kotak sesuai aturan; mengembalikan nama aturan yang sedang terlihat. */
export function applyRules(items, rules) {
  const seen = new Set();
  for (const it of items) {
    const r = it.kind === 'object' && rules.find((x) => x.classes?.includes(it.cls));
    if (r) { it.label = r.name; seen.add(r.name); }
  }
  return [...seen];
}
