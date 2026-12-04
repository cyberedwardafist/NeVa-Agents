import http from 'node:http';
import crypto from 'node:crypto';

// Server HTTP tiruan yang mendukung Range, bisa memutus koneksi, dan meniru redirect CDN ala Hugging Face.
export function makeData(size, seed = 1) {
  const b = Buffer.alloc(size);
  b.write('GGUF', 0, 'latin1');
  let x = seed;
  for (let i = 4; i < size; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x & 0xff; }
  return b;
}
export const sha256 = (b) => crypto.createHash('sha256').update(b).digest('hex');

export async function startServer(files, { dropAfter = 0, noRange = false, slowMs = 0, trees = {} } = {}) {
  const hits = { requests: 0, ranges: [] };
  let dropped = false;
  const srv = http.createServer(async (req, res) => {
    hits.requests++;
    const u = new URL(req.url, 'http://x');
    const tm = u.pathname.match(/^\/api\/models\/([^/]+\/[^/]+)\/tree\//);
    if (tm) { const t = trees[tm[1]]; if (!t) { res.writeHead(404).end(); return; } res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(t)); return; }
    if (u.pathname.startsWith('/cdn/')) req.url = u.pathname.slice(4);
    const p = new URL(req.url, 'http://x').pathname;
    if (p.includes('/resolve/') && !u.pathname.startsWith('/cdn/')) {
      const f = files[p];
      if (!f) { res.writeHead(404).end(); return; }
      res.writeHead(302, { Location: `/cdn${p}`, 'x-linked-size': String(f.data.length), 'x-linked-etag': `"${f.sha}"` }).end();
      return;
    }
    const f = files[p];
    if (!f) { res.writeHead(404).end('nope'); return; }
    const data = f.data;
    let start = 0, end = data.length - 1, status = 200;
    const rg = req.headers.range;
    if (rg && !noRange) {
      const m = rg.match(/bytes=(\d+)-(\d*)/);
      start = Number(m[1]); if (m[2]) end = Number(m[2]); status = 206;
      hits.ranges.push([start, end]);
    }
    const headers = { 'Content-Length': end - start + 1, 'Accept-Ranges': noRange ? 'none' : 'bytes' };
    if (status === 206) headers['Content-Range'] = `bytes ${start}-${end}/${data.length}`;
    res.writeHead(status, headers);
    const CH = 256 * 1024;
    let pos = start;
    let sent = 0;
    while (pos <= end) {
      const n = Math.min(CH, end - pos + 1);
      if (dropAfter && !dropped && end - start > 1_000_000 && sent > dropAfter) { dropped = true; res.destroy(); return; }
      if (!res.write(data.subarray(pos, pos + n))) await new Promise((r) => res.once('drain', r));
      pos += n; sent += n;
      if (slowMs) await new Promise((r) => setTimeout(r, slowMs));
    }
    res.end();
  });
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  const url = `http://127.0.0.1:${srv.address().port}`;
  return { url, hits, close: () => new Promise((r) => { srv.closeAllConnections?.(); srv.close(r); }) };
}
