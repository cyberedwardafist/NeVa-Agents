// Membaca tautan Hugging Face (berkas langsung, halaman repo, atau "hf.co/user/repo:Q4_K_M").
export const hfBase = () => (process.env.NEVA_HF_BASE || 'https://huggingface.co').replace(/\/+$/, '');

const SHARD = /^(.*)-(\d{5})-of-(\d{5})\.gguf$/i;
const QUANT = /(UD-)?(IQ\d(?:_[A-Z0-9]+)*|MXFP4(?:_MOE)?|Q\d(?:_K(?:_[A-Z]+)?|_\d|_[A-Z]+)?|BF16|F16|F32)(?![A-Za-z0-9])/i;

export function detectQuant(name) {
  const base = name.replace(/\.gguf$/i, '').replace(/-\d{5}-of-\d{5}$/i, '');
  const m = base.match(QUANT);
  return m ? (m[1] || '') + m[2].toUpperCase() : null;
}

export function prettySize(n) {
  if (!Number.isFinite(n) || n <= 0) return '—';
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(n >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
}

// → { kind: 'file'|'repo'|'direct', repo?, rev?, path?, quant?, url? }
export function parseModelInput(raw) {
  let s = String(raw || '').trim().replace(/^["']|["']$/g, '');
  if (!s) throw new Error('Tautan kosong.');
  // ollama-style: hf.co/user/repo:Q4_K_M  atau  user/repo:Q4_K_M
  let m = s.match(/^(?:https?:\/\/)?(?:hf\.co|huggingface\.co)\/([^/\s]+)\/([^/\s:?#]+)(?::([A-Za-z0-9_.-]+))?\/?$/i);
  if (m) return { kind: 'repo', repo: `${m[1]}/${m[2]}`, rev: 'main', quant: m[3] || null };
  m = s.match(/^([A-Za-z0-9][\w.-]*)\/([\w.-]+)(?::([A-Za-z0-9_.-]+))?$/);
  if (m && !/^https?:/i.test(s) && !s.includes('.gguf')) return { kind: 'repo', repo: `${m[1]}/${m[2]}`, rev: 'main', quant: m[3] || null };

  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(s) && !/^https?:\/\//i.test(s)) throw new Error('Hanya tautan http/https.');
  let u;
  try { u = new URL(/^https?:\/\//i.test(s) ? s : `https://${s}`); } catch { throw new Error('Tautan tidak valid.'); }
  if (!/^https?:$/.test(u.protocol)) throw new Error('Hanya tautan http/https.');
  const host = u.hostname.toLowerCase();
  const isHf = host === 'huggingface.co' || host === 'hf.co' || host.endsWith('.huggingface.co') || host === new URL(hfBase()).hostname;
  const parts = u.pathname.split('/').filter(Boolean).map(decodeURIComponent);
  if (isHf && parts.length >= 4 && (parts[2] === 'resolve' || parts[2] === 'blob' || parts[2] === 'raw')) {
    const repo = `${parts[0]}/${parts[1]}`;
    const rev = parts[3];
    const path = parts.slice(4).join('/');
    if (!/\.gguf$/i.test(path)) throw new Error('Tautan ini bukan berkas .gguf.');
    return { kind: 'file', repo, rev, path };
  }
  if (isHf && parts.length >= 2) {
    const rev = parts[2] === 'tree' && parts[3] ? parts[3] : 'main';
    return { kind: 'repo', repo: `${parts[0]}/${parts[1]}`, rev, quant: null };
  }
  if (/\.gguf$/i.test(u.pathname)) return { kind: 'direct', url: u.toString(), path: parts[parts.length - 1] };
  throw new Error('Tautan tidak dikenali. Tempel tautan berkas .gguf dari Hugging Face.');
}

export const resolveUrl = (repo, rev, path) =>
  `${hfBase()}/${repo}/resolve/${encodeURIComponent(rev || 'main')}/${path.split('/').map(encodeURIComponent).join('/')}`;

const authHeaders = (token) => (token ? { Authorization: `Bearer ${token}` } : {});

export async function listRepoGguf(repo, rev = 'main', token = '') {
  const url = `${hfBase()}/api/models/${repo}/tree/${encodeURIComponent(rev)}?recursive=1`;
  const r = await fetch(url, { headers: authHeaders(token), signal: AbortSignal.timeout(20000) });
  if (r.status === 401 || r.status === 403) throw new Error('Repo ini butuh login/izin. Isi token Hugging Face di Pengaturan.');
  if (r.status === 404) throw new Error('Repo tidak ditemukan di Hugging Face.');
  if (!r.ok) throw new Error(`Hugging Face membalas ${r.status}.`);
  const tree = await r.json();
  return groupVariants(repo, rev, tree.filter((e) => e.type === 'file' && /\.gguf$/i.test(e.path)));
}

// Satukan berkas pecahan (-00001-of-00003) jadi satu varian; pisahkan mmproj.
export function groupVariants(repo, rev, files) {
  const groups = new Map();
  const mmproj = [];
  for (const f of files) {
    const size = f.lfs?.size ?? f.size ?? 0;
    const sha = f.lfs?.oid || null;
    const base = f.path.split('/').pop();
    if (/mmproj/i.test(base)) { mmproj.push({ path: f.path, size, sha256: sha }); continue; }
    const sh = base.match(SHARD);
    const dir = f.path.includes('/') ? f.path.slice(0, f.path.lastIndexOf('/') + 1) : '';
    const key = sh ? `${dir}${sh[1]}` : f.path;
    if (!groups.has(key)) groups.set(key, { key, parts: [], total: sh ? Number(sh[3]) : 1 });
    groups.get(key).parts.push({ path: f.path, size, sha256: sha, index: sh ? Number(sh[2]) : 1 });
  }
  const out = [];
  for (const g of groups.values()) {
    g.parts.sort((a, b) => a.index - b.index);
    const complete = g.parts.length === g.total;
    const first = g.parts[0].path.split('/').pop();
    out.push({
      key: g.key,
      name: g.key.split('/').pop().replace(/\.gguf$/i, ''),
      quant: detectQuant(first),
      size: g.parts.reduce((s, p) => s + p.size, 0),
      complete,
      files: g.parts.map((p) => ({ ...p, url: resolveUrl(repo, rev, p.path) })),
    });
  }
  out.sort((a, b) => a.size - b.size);
  return { repo, rev, variants: out, mmproj };
}

// HEAD/GET kecil untuk tahu ukuran, dukungan Range, dan sha256 (LFS).
export async function probe(url, token = '') {
  const headers = { ...authHeaders(token), Range: 'bytes=0-0' };
  const r = await fetch(url, { headers, redirect: 'follow', signal: AbortSignal.timeout(20000) });
  if (r.status === 401 || r.status === 403) throw new Error('Akses ditolak (butuh token Hugging Face atau menyetujui lisensi model).');
  if (r.status === 404) throw new Error('Berkas tidak ditemukan (404). Periksa tautannya.');
  if (!r.ok && r.status !== 206) throw new Error(`Server membalas ${r.status}.`);
  try { await r.body?.cancel(); } catch {}
  let size = 0;
  const cr = r.headers.get('content-range');
  if (r.status === 206 && cr) size = Number(cr.split('/')[1]) || 0;
  else size = Number(r.headers.get('content-length')) || 0;
  const linked = r.headers.get('x-linked-size');
  if (linked && Number(linked) > size) size = Number(linked);
  const etag = (r.headers.get('x-linked-etag') || r.headers.get('etag') || '').replace(/^W\//, '').replace(/"/g, '');
  const sha256 = /^[a-f0-9]{64}$/i.test(etag) ? etag.toLowerCase() : null;
  return { size, ranges: r.status === 206, sha256, finalUrl: r.url };
}

// Bangun rencana unduhan dari masukan pengguna.
export async function planFromInput(raw, { token = '', quantPick = null } = {}) {
  const p = parseModelInput(raw);
  if (p.kind === 'repo') {
    const info = await listRepoGguf(p.repo, p.rev || 'main', token);
    if (!info.variants.length) throw new Error('Repo ini tidak punya berkas .gguf.');
    const want = p.quant || quantPick;
    let chosen = null;
    if (want) chosen = info.variants.find((v) => v.quant && v.quant.toUpperCase() === want.toUpperCase());
    return { source: 'repo', repo: p.repo, rev: info.rev, variants: info.variants, mmproj: info.mmproj, chosen: chosen || null, needsPick: !chosen };
  }
  if (p.kind === 'file') {
    const url = resolveUrl(p.repo, p.rev, p.path);
    const base = p.path.split('/').pop();
    const sh = base.match(SHARD);
    if (sh) {
      // Pecahan: ambil seluruh pecahan dari daftar repo.
      const info = await listRepoGguf(p.repo, p.rev, token);
      const dir = p.path.includes('/') ? p.path.slice(0, p.path.lastIndexOf('/') + 1) : '';
      const v = info.variants.find((x) => x.key === `${dir}${sh[1]}`);
      if (v) return { source: 'repo', repo: p.repo, rev: p.rev, variants: [v], mmproj: info.mmproj, chosen: v, needsPick: false };
    }
    const pr = await probe(url, token);
    const v = { key: p.path, name: base.replace(/\.gguf$/i, ''), quant: detectQuant(base), size: pr.size, complete: true, files: [{ path: p.path, size: pr.size, sha256: pr.sha256, url }] };
    return { source: 'file', repo: p.repo, rev: p.rev, variants: [v], mmproj: [], chosen: v, needsPick: false };
  }
  const pr = await probe(p.url, token);
  const v = { key: p.path, name: p.path.replace(/\.gguf$/i, ''), quant: detectQuant(p.path), size: pr.size, complete: true, files: [{ path: p.path, size: pr.size, sha256: pr.sha256, url: p.url }] };
  return { source: 'direct', repo: null, rev: null, variants: [v], mmproj: [], chosen: v, needsPick: false };
}

export function suggestName(variant, repo) {
  const base = variant.name.replace(/[-_.]?(ggml-model|model)[-_.]?/ig, '-').replace(/-+/g, '-').replace(/^-|-$/g, '') || variant.name;
  const short = repo ? repo.split('/')[1].replace(/[-_]?GGUF$/i, '') : '';
  const picked = short && !base.toLowerCase().includes(short.toLowerCase().slice(0, 8)) ? `${short} ${variant.quant || ''}` : base;
  return picked.trim();
}
