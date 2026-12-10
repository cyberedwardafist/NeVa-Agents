// Pembaca model 3D -> Float32Array posisi segitiga (tanpa DOM). Format: STL, OBJ, OFF, PLY (ASCII), glTF/GLB.
export const PLAIN = [0.5, 0.71, 0.64];
const srgb = (c) => c.slice(0, 3).map((x) => x ** (1 / 2.2));

/** Kumpulkan titik per tekstur; hasil: posisi dengan .colors, .uv, .groups. */
export function builder() {
  const groups = new Map();
  return {
    add(key, p, c, uv) {
      if (!groups.has(key)) groups.set(key, { pos: [], col: [], uv: [] });
      const g = groups.get(key);
      g.pos.push(p[0], p[1], p[2]); g.col.push(...(c || (key === '' ? PLAIN : [1, 1, 1]))); g.uv.push(uv?.[0] || 0, uv?.[1] || 0);
    },
    async build(image) {
      const join = (k) => { const out = new Float32Array([...groups.values()].reduce((n, g) => n + g[k].length, 0)); let o = 0; for (const g of groups.values()) for (const x of g[k]) out[o++] = x; return out; };
      const pos = join('pos');
      pos.colors = join('col'); pos.uv = join('uv'); pos.groups = [];
      let first = 0;
      for (const [key, g] of groups) {
        const count = g.pos.length / 3;
        let tex = null;
        if (key !== '') { try { tex = await createImageBitmap(await image(key)); } catch { /* tekstur hilang: pakai warna */ } }
        pos.groups.push({ first, count, tex });
        first += count;
      }
      return pos;
    },
  };
}

const txt = (b) => new TextDecoder().decode(b);
const nums = (s) => s.trim().split(/\s+/).map(Number);
const fan = (out, verts, face) => { for (let i = 2; i < face.length; i++) for (const j of [face[0], face[i - 1], face[i]]) { if (!verts[j]) throw new Error('Indeks titik di luar batas.'); out.push(...verts[j]); } };

function stl(buf) {
  const dv = new DataView(buf), n = buf.byteLength >= 84 ? dv.getUint32(80, true) : 0;
  if (n && 84 + n * 50 === buf.byteLength) {
    const out = new Float32Array(n * 9);
    for (let i = 0; i < n; i++) for (let j = 0; j < 9; j++) out[i * 9 + j] = dv.getFloat32(96 + i * 50 + j * 4, true);
    return out;
  }
  return Float32Array.from([...txt(buf).matchAll(/vertex\s+(\S+)\s+(\S+)\s+(\S+)/g)].flatMap((m) => [+m[1], +m[2], +m[3]]));
}

async function obj(buf, load) {
  const lines = txt(buf).split('\n').map((l) => l.trim());
  const mats = new Map();
  for (const lib of lines.filter((l) => l.startsWith('mtllib '))) {
    try {
      let m = null;
      for (const l of txt(await load(lib.slice(7).trim())).split('\n').map((x) => x.trim())) {
        if (l.startsWith('newmtl ')) mats.set(l.slice(7).trim(), (m = { color: null, map: '' }));
        else if (m && l.startsWith('Kd ')) m.color = nums(l.slice(3));
        else if (m && l.startsWith('map_Kd ')) m.map = l.startsWith('map_Kd -') ? l.split(/\s+/).pop() : l.slice(7).trim();
      }
    } catch { /* tanpa MTL: satu warna */ }
  }
  const v = [], vc = [], vt = [], b = builder();
  let mat = null;
  for (const l of lines) {
    if (l.startsWith('v ')) { const n = nums(l.slice(2)); v.push(n.slice(0, 3)); vc.push(n.length >= 6 ? n.slice(3, 6) : null); }
    else if (l.startsWith('vt ')) { const [x, y] = nums(l.slice(3)); vt.push([x, 1 - y]); }
    else if (l.startsWith('usemtl ')) mat = mats.get(l.slice(7).trim());
    else if (l.startsWith('f ')) {
      const face = l.slice(2).trim().split(/\s+/).map((s) => s.split('/').slice(0, 2).map((x, k) => { const i = parseInt(x, 10); return i < 0 ? (k ? vt : v).length + i : i - 1; }));
      for (let i = 2; i < face.length; i++) {
        for (const [p, t] of [face[0], face[i - 1], face[i]]) {
          if (!v[p]) throw new Error('Indeks titik di luar batas.');
          b.add(mat?.map || '', v[p], vc[p] || (mat?.map ? null : mat?.color), vt[t]);
        }
      }
    }
  }
  return b.build(async (name) => new Blob([await load(name)]));
}

function offPly(buf, ply) {
  const s = txt(buf);
  let lines, nv, nf;
  if (ply) {
    if (!/format ascii/.test(s.slice(0, 300))) throw new Error('PLY biner belum didukung (hanya ASCII).');
    nv = +/element vertex (\d+)/.exec(s)?.[1]; nf = +/element face (\d+)/.exec(s)?.[1] || 0;
    lines = s.slice(s.indexOf('end_header') + 10).trim().split('\n');
  } else {
    lines = s.replace(/#.*/g, '').replace(/^\s*OFF/, '').trim().split('\n').filter((l) => l.trim());
    [nv, nf] = nums(lines.shift());
  }
  const v = lines.slice(0, nv).map((l) => nums(l).slice(0, 3)), out = [];
  for (const l of lines.slice(nv, nv + nf)) { const a = nums(l); fan(out, v, a.slice(1, 1 + a[0])); }
  return Float32Array.from(out);
}

const mul = (a, b) => a.map((_, i) => [0, 1, 2, 3].reduce((s, k) => s + a[k * 4 + (i % 4)] * b[(i >> 2) * 4 + k], 0));
const I = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
function local(n) {
  if (n.matrix) return n.matrix;
  const [x, y, z, w] = n.rotation || [0, 0, 0, 1], [a, b, c] = n.scale || [1, 1, 1], t = n.translation || [0, 0, 0];
  return [(1 - 2 * (y * y + z * z)) * a, 2 * (x * y + z * w) * a, 2 * (x * z - y * w) * a, 0,
    2 * (x * y - z * w) * b, (1 - 2 * (x * x + z * z)) * b, 2 * (y * z + x * w) * b, 0,
    2 * (x * z + y * w) * c, 2 * (y * z - x * w) * c, (1 - 2 * (x * x + y * y)) * c, 0, t[0], t[1], t[2], 1];
}

async function gltf(buf, load) {
  let json, bin = null;
  const dv = new DataView(buf);
  if (buf.byteLength > 20 && dv.getUint32(0, true) === 0x46546c67) {
    const len = dv.getUint32(12, true);
    json = JSON.parse(txt(buf.slice(20, 20 + len)));
    if (buf.byteLength > 28 + len) bin = buf.slice(28 + len);
  } else json = JSON.parse(txt(buf));
  if (json.extensionsRequired?.some((e) => /draco|meshopt/i.test(e))) throw new Error('glTF terkompresi (Draco/meshopt) belum didukung.');
  const bufs = await Promise.all((json.buffers || []).map(async (b) => (!b.uri ? bin : b.uri.startsWith('data:') ? (await fetch(b.uri)).arrayBuffer() : load(decodeURIComponent(b.uri)))));
  const read = (i) => {
    const a = json.accessors[i], bv = json.bufferViews[a.bufferView], d = new DataView(bufs[bv.buffer]);
    const n = { VEC2: 2, VEC3: 3, VEC4: 4 }[a.type] || 1;
    const norm = a.normalized ? { 5121: 255, 5123: 65535 }[a.componentType] || 1 : 1;
    const [sz, get] = { 5121: [1, 'getUint8'], 5123: [2, 'getUint16'], 5125: [4, 'getUint32'], 5126: [4, 'getFloat32'] }[a.componentType];
    const start = (bv.byteOffset || 0) + (a.byteOffset || 0), step = bv.byteStride || sz * n;
    return Array.from({ length: a.count }, (_, k) => Array.from({ length: n }, (__, c) => d[get](start + k * step + c * sz, true) / norm));
  };
  const b = builder();
  const walk = (id, parent, depth) => {
    const node = json.nodes[id], m = mul(parent, local(node));
    for (const p of json.meshes?.[node.mesh]?.primitives || []) {
      if ((p.mode ?? 4) !== 4) continue;
      const v = read(p.attributes.POSITION).map(([x, y, z]) => [0, 1, 2].map((r) => m[r] * x + m[4 + r] * y + m[8 + r] * z + m[12 + r]));
      const idx = p.indices != null ? read(p.indices) : v.map((_, i) => [i]);
      const pbr = json.materials?.[p.material]?.pbrMetallicRoughness || {};
      const tex = json.textures?.[pbr.baseColorTexture?.index]?.source;
      const uv = tex != null && p.attributes.TEXCOORD_0 != null ? read(p.attributes.TEXCOORD_0) : null;
      const col = p.attributes.COLOR_0 != null ? read(p.attributes.COLOR_0) : null;
      const factor = pbr.baseColorFactor || (json.materials?.[p.material] || col || uv ? [1, 1, 1] : null);
      for (const [i] of idx) b.add(uv ? tex : '', v[i], factor && srgb(factor.map((f, k) => f * (col?.[i]?.[k] ?? 1))), uv?.[i]);
    }
    if (depth < 64) for (const c of node.children || []) walk(c, m, depth + 1);
  };
  for (const id of json.scenes?.[json.scene || 0]?.nodes || []) walk(id, I, 0);
  return b.build(async (i) => {
    const img = json.images[i];
    if (img.bufferView == null) return new Blob([img.uri.startsWith('data:') ? await (await fetch(img.uri)).arrayBuffer() : await load(decodeURIComponent(img.uri))]);
    const bv = json.bufferViews[img.bufferView];
    return new Blob([new Uint8Array(bufs[bv.buffer], bv.byteOffset || 0, bv.byteLength)], { type: img.mimeType });
  });
}

export async function parseModel(ext, buf, load) {
  if (ext === 'stl') return stl(buf);
  if (ext === 'obj') return obj(buf, load);
  if (ext === 'off' || ext === 'ply') return offPly(buf, ext === 'ply');
  return gltf(buf, load);
}
