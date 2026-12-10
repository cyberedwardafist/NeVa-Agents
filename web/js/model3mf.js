import { builder, PLAIN } from './model3d.js';
// 3MF (zip berisi XML mesh): geometri, warna, dan tekstur. Zip dibuka di browser.
const all = (e, n) => Array.from(e.getElementsByTagNameNS('*', n));
const attr = (e, n) => Array.from(e.attributes).find((a) => a.localName === n)?.value;
const matrix = (e) => attr(e, 'transform')?.trim().split(/\s+/).map(Number);
const move = (p, m) => (m ? [0, 1, 2].map((i) => p[0] * m[i] + p[1] * m[3 + i] + p[2] * m[6 + i] + m[9 + i]) : p);
const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
// Kode cat slicer untuk segitiga utuh: filamen 1..16. Segitiga yang dicat sebagian memakai warna dasar.
const PAINT = ['4', '8', '0C', '1C', '2C', '3C', '4C', '5C', '6C', '7C', '8C', '9C', 'AC', 'BC', 'CC', 'DC'];

function unzip(buf) {
  const d = new DataView(buf);
  let end = buf.byteLength - 22;
  while (end >= 0 && d.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw new Error('3MF tidak valid atau terpotong.');
  const files = new Map();
  let p = d.getUint32(end + 16, true);
  for (let i = d.getUint16(end + 10, true); i > 0; i--) {
    const len = d.getUint16(p + 28, true), at = d.getUint32(p + 42, true);
    const name = new TextDecoder().decode(new Uint8Array(buf, p + 46, len));
    const start = at + 30 + d.getUint16(at + 26, true) + d.getUint16(at + 28, true);
    files.set(name, { method: d.getUint16(p + 10, true), data: new Uint8Array(buf, start, d.getUint32(p + 20, true)) });
    p += 46 + len + d.getUint16(p + 30, true) + d.getUint16(p + 32, true);
  }
  return async (name) => {
    const f = files.get(name.replace(/^\//, ''));
    if (!f) throw new Error(`Isi 3MF tidak lengkap: ${name}`);
    const blob = new Blob([f.data]);
    return f.method === 0 ? blob : new Response(blob.stream().pipeThrough(new DecompressionStream('deflate-raw'))).blob();
  };
}

/** Hasil: posisi segitiga, dengan .colors, .uv, dan .groups [{first, count, tex}]. */
export async function parse3mf(buf) {
  const entry = unzip(buf);
  const xml = async (name) => new DOMParser().parseFromString(await (await entry(name)).text(), 'application/xml');
  const rel = all(await xml('_rels/.rels'), 'Relationship').find((r) => r.getAttribute('Type').endsWith('/3dmodel'));
  const main = rel?.getAttribute('Target') || '3D/3dmodel.model';
  const cache = new Map();
  const read = async (name) => {
    const doc = await xml(name);
    const byId = (tag) => new Map(all(doc, tag).map((e) => [attr(e, 'id'), e]));
    const textures = byId('texture2d'), props = new Map();
    for (const [id, g] of byId('basematerials')) props.set(id, all(g, 'base').map((b) => ({ color: rgb(attr(b, 'displaycolor')) })));
    for (const [id, g] of byId('colorgroup')) props.set(id, all(g, 'color').map((c) => ({ color: rgb(attr(c, 'color')) })));
    for (const [id, g] of byId('texture2dgroup')) {
      const tex = attr(textures.get(attr(g, 'texid')), 'path');
      props.set(id, all(g, 'tex2coord').map((c) => ({ tex, uv: [Number(attr(c, 'u')), 1 - Number(attr(c, 'v'))] })));
    }
    return { doc, objects: byId('object'), props };
  };
  const load = (name) => { if (!cache.has(name)) cache.set(name, read(name)); return cache.get(name); };
  let filament = [];
  try { filament = JSON.parse(await (await entry('Metadata/project_settings.config')).text()).filament_colour || []; } catch { /* bukan Bambu/Orca */ }
  if (!filament.length) {
    try { filament = /extruder_colour\s*=\s*(.+)/.exec(await (await entry('Metadata/Slic3r_PE.config')).text())[1].trim().split(';'); } catch { /* bukan PrusaSlicer */ }
  }
  const b = builder();
  let total = 0;
  const add = async (file, id, chain, depth) => {
    const model = await load(file), object = model.objects.get(id);
    if (!object || depth > 16) return;
    const v = all(object, 'vertex').map((x) => ['x', 'y', 'z'].map((k) => Number(attr(x, k))));
    for (const t of all(object, 'triangle')) {
      const list = model.props.get(attr(t, 'pid') ?? attr(object, 'pid'));
      const p1 = attr(t, 'p1') ?? attr(object, 'pindex') ?? 0;
      const corner = [p1, attr(t, 'p2') ?? p1, attr(t, 'p3') ?? p1].map((i) => list?.[Number(i)]);
      const code = attr(t, 'paint_color') ?? attr(t, 'mmu_segmentation');
      const paint = filament[PAINT.indexOf(code)];
      const key = paint ? '' : corner[0]?.tex || '';
      ['v1', 'v2', 'v3'].forEach((k, n) => {
        let p = v[Number(attr(t, k))];
        if (!p) throw new Error('Indeks titik 3MF di luar batas.');
        for (const m of chain) p = move(p, m);
        b.add(key, p, paint ? rgb(paint) : corner[n]?.color || (key ? null : PLAIN), corner[n]?.uv);
      });
      if (++total > 2e6) throw new Error('Model lebih dari 2 juta segitiga.');
    }
    for (const c of all(object, 'component')) await add(attr(c, 'path') || file, attr(c, 'objectid'), [matrix(c), ...chain], depth + 1);
  };
  for (const item of all((await load(main)).doc, 'item')) await add(attr(item, 'path') || main, attr(item, 'objectid'), [matrix(item)], 0);
  const pos = await b.build(entry);
  return pos;
}
