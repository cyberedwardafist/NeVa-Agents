// Penampil tambahan panel samping: model 3D (WebGL tanpa pustaka), OpenDocument, notebook, dan hex untuk berkas biner.
import { h } from './util.js';
import { extOf, fmtBytes } from './fputil.js';
import { parseModel } from './model3d.js';

const MAX = 60e6;
const note = (s) => h('div', { class: 'fp-note' }, s);
async function bytes(url, cap) {
  const r = await fetch(url, cap ? { headers: { Range: `bytes=0-${cap - 1}` } } : undefined);
  if (r.status === 416) return new ArrayBuffer(0);
  if (!r.ok) throw new Error(`Gagal membaca berkas (${r.status})`);
  if (!cap && Number(r.headers.get('content-length')) > MAX) throw new Error(`Berkas lebih dari ${fmtBytes(MAX)}.`);
  return r.arrayBuffer();
}

export async function modelView(t, url, sibling) {
  const buf = await bytes(url);
  if (t.zip && buf.byteLength >= 8e6) throw new Error('Model di dalam ZIP dibatasi 8 MB. Ekstrak dulu.');
  const pos = await parseModel(extOf(t.name), buf, (uri) => bytes(sibling(uri)));
  if (!pos.length) throw new Error('Tidak ada permukaan (mesh) di berkas ini.');
  const cv = h('canvas', { style: { width: '100%', height: '65vh', touchAction: 'none', cursor: 'grab' } });
  const gl = cv.getContext('webgl2');
  if (!gl) throw new Error('WebGL2 tidak tersedia di perangkat ini.');
  const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < pos.length; i++) { const a = i % 3; if (pos[i] < lo[a]) lo[a] = pos[i]; if (pos[i] > hi[a]) hi[a] = pos[i]; }
  const size = hi.map((v, i) => v - lo[i]), k = 2 / (Math.hypot(...size) || 1);
  const prog = gl.createProgram();
  const sh = (type, src) => { const s = gl.createShader(type); gl.shaderSource(s, `#version 300 es\nprecision highp float;\n${src}`); gl.compileShader(s); gl.attachShader(prog, s); };
  sh(gl.VERTEX_SHADER, 'in vec3 p;uniform vec3 c;uniform float k,rx,ry,z,as_,up;out vec3 v;void main(){vec3 q=(p-c)*k;if(up>.5)q=vec3(q.x,q.z,-q.y);q.xz=mat2(cos(ry),sin(ry),-sin(ry),cos(ry))*q.xz;q.yz=mat2(cos(rx),sin(rx),-sin(rx),cos(rx))*q.yz;v=q;gl_Position=vec4(q.x*z/as_,q.y*z,-q.z*.4,1);}');
  sh(gl.FRAGMENT_SHADER, 'in vec3 v;out vec4 o;void main(){vec3 n=normalize(cross(dFdx(v),dFdy(v)));float l=.25+.75*abs(dot(n,normalize(vec3(.4,.6,1))));o=vec4(vec3(.50,.71,.64)*l,1);}');
  gl.linkProgram(prog); gl.useProgram(prog);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, pos, gl.STATIC_DRAW);
  const loc = gl.getAttribLocation(prog, 'p'); gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, 3, gl.FLOAT, false, 0, 0);
  const U = (n) => gl.getUniformLocation(prog, n);
  gl.uniform3fv(U('c'), lo.map((v, i) => v + size[i] / 2)); gl.uniform1f(U('k'), k);
  gl.enable(gl.DEPTH_TEST);
  let rx = 0.45, ry = -0.6, z = 0.9, up = /^(stl|ply|off)$/.test(extOf(t.name)) ? 1 : 0, last = null, shown = false;
  const draw = () => {
    const w = cv.clientWidth * devicePixelRatio, hh = cv.clientHeight * devicePixelRatio;
    if (!w || !hh) return;
    if (cv.width !== (w | 0) || cv.height !== (hh | 0)) { cv.width = w; cv.height = hh; }
    gl.viewport(0, 0, cv.width, cv.height); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    for (const [n, v] of Object.entries({ rx, ry, z, up, as_: w / hh })) gl.uniform1f(U(n), v);
    gl.drawArrays(gl.TRIANGLES, 0, pos.length / 3);
  };
  cv.onpointerdown = (e) => { last = e; cv.setPointerCapture(e.pointerId); };
  cv.onpointerup = cv.onpointercancel = () => { last = null; };
  cv.onpointermove = (e) => { if (!last) return; ry += (e.clientX - last.clientX) * 0.01; rx += (e.clientY - last.clientY) * 0.01; last = e; draw(); };
  cv.addEventListener('wheel', (e) => { e.preventDefault(); z = Math.min(20, Math.max(0.1, z * Math.exp(-e.deltaY * 0.001))); draw(); }, { passive: false });
  const ro = new ResizeObserver(() => {
    if (cv.isConnected) { shown = true; draw(); } else if (shown) { ro.disconnect(); gl.getExtension('WEBGL_lose_context')?.loseContext(); }
  });
  ro.observe(cv);
  return h('div', {}, cv, note(`${(pos.length / 9).toLocaleString('id')} segitiga · ukuran ${size.map((v) => +v.toFixed(2)).join(' × ')} · seret untuk memutar, roda untuk zoom`),
    h('button', { class: 'btn', type: 'button', onclick: () => { up = 1 - up; draw(); } }, 'Ganti sumbu atas (Y/Z)'));
}

/** odt/ods/odp: arsip zip berisi content.xml. */
export async function odfView(xml) {
  const doc = new DOMParser().parseFromString(xml, 'application/xml');
  const out = h('div', { class: 'fp-doc' }, note('Pratinjau teks dan tabel; tata letak tidak ditampilkan.'));
  let budget = 3000;
  const walk = (n) => {
    for (const c of n.children) {
      if (budget <= 0) return;
      if (c.localName === 'table') {
        out.append(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, ...Array.from(c.getElementsByTagNameNS('*', 'table-row')).slice(0, 300).map((r) => { budget--; return h('tr', {}, ...Array.from(r.children).slice(0, 40).map((x) => h('td', {}, x.textContent))); })))));
      } else if (c.localName === 'h' || c.localName === 'p') {
        if (c.textContent.trim()) { budget--; out.append(h(c.localName === 'h' ? 'h4' : 'p', {}, c.textContent)); }
      } else walk(c);
    }
  };
  walk(doc.documentElement);
  return out;
}

export function notebookView(text, code) {
  const nb = JSON.parse(text);
  const join = (s) => [].concat(s || '').join('');
  return h('div', {}, ...(nb.cells || []).map((c) => h('div', { style: { marginBottom: '12px' } },
    c.cell_type === 'code' ? code(join(c.source), 'py') : h('div', { style: { whiteSpace: 'pre-wrap' } }, join(c.source)),
    ...(c.outputs || []).map((o) => (o.data?.['image/png'] ? h('img', { class: 'fp-img', src: `data:image/png;base64,${join(o.data['image/png']).trim()}` })
      : h('pre', { class: 'fp-text' }, join(o.text || o.data?.['text/plain'] || o.evalue)))))));
}

export async function hexView(url) {
  const b = new Uint8Array(await bytes(url, 4096)).subarray(0, 4096);
  let s = '';
  for (let i = 0; i < b.length; i += 16) {
    const row = Array.from(b.subarray(i, i + 16));
    s += `${i.toString(16).padStart(6, '0')}  ${row.map((x) => x.toString(16).padStart(2, '0')).join(' ').padEnd(47)}  ${row.map((x) => (x > 31 && x < 127 ? String.fromCharCode(x) : '.')).join('')}\n`;
  }
  return h('div', {}, note('Format ini belum bisa dirender. Ditampilkan isi mentah (4 KB pertama); unduh untuk membukanya di aplikasi asalnya.'), h('pre', { class: 'fp-text' }, s));
}
