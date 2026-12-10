// Pembaca model 3D -> Float32Array posisi segitiga (tanpa DOM). Format: STL, OBJ, OFF, PLY (ASCII), glTF/GLB.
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

function obj(buf) {
  const v = [], out = [];
  for (const l of txt(buf).split('\n')) {
    if (l.startsWith('v ')) v.push(nums(l.slice(2)).slice(0, 3));
    else if (l.startsWith('f ')) fan(out, v, l.slice(2).trim().split(/\s+/).map((s) => { const i = parseInt(s, 10); return i < 0 ? v.length + i : i - 1; }));
  }
  return Float32Array.from(out);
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
    const n = a.type === 'VEC3' ? 3 : 1;
    const [sz, get] = { 5121: [1, 'getUint8'], 5123: [2, 'getUint16'], 5125: [4, 'getUint32'], 5126: [4, 'getFloat32'] }[a.componentType];
    const start = (bv.byteOffset || 0) + (a.byteOffset || 0), step = bv.byteStride || sz * n;
    return Array.from({ length: a.count }, (_, k) => Array.from({ length: n }, (__, c) => d[get](start + k * step + c * sz, true)));
  };
  const out = [];
  const walk = (id, parent, depth) => {
    const node = json.nodes[id], m = mul(parent, local(node));
    for (const p of json.meshes?.[node.mesh]?.primitives || []) {
      if ((p.mode ?? 4) !== 4) continue;
      const v = read(p.attributes.POSITION).map(([x, y, z]) => [0, 1, 2].map((r) => m[r] * x + m[4 + r] * y + m[8 + r] * z + m[12 + r]));
      const idx = p.indices != null ? read(p.indices) : v.map((_, i) => [i]);
      for (const [i] of idx) out.push(...v[i]);
    }
    if (depth < 64) for (const c of node.children || []) walk(c, m, depth + 1);
  };
  for (const id of json.scenes?.[json.scene || 0]?.nodes || []) walk(id, I, 0);
  return Float32Array.from(out);
}

export async function parseModel(ext, buf, load) {
  if (ext === 'stl') return stl(buf);
  if (ext === 'obj') return obj(buf);
  if (ext === 'off' || ext === 'ply') return offPly(buf, ext === 'ply');
  return gltf(buf, load);
}
