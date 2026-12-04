const UA = 'Mozilla/5.0 (compatible; NeVaAgents/0.1)';

export function htmlToText(html) {
  return html
    .replace(/<(script|style|noscript|svg|head)[\s\S]*?<\/\1>/gi, ' ')
    .replace(/<(br|\/p|\/div|\/li|\/h[1-6]|\/tr)\s*\/?>/gi, '\n')
    .replace(/<li[^>]*>/gi, '• ')
    .replace(/<a\s[^>]*href="([^"#][^"]*)"[^>]*>([\s\S]*?)<\/a>/gi, (m, href, t) => `${t.replace(/<[^>]+>/g, '')} (${href})`)
    .replace(/<[^>]+>/g, '')
    .replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'")
    .replace(/[ \t]+/g, ' ').replace(/\n\s*\n\s*\n+/g, '\n\n').trim();
}

export function parseDuckDuckGo(html) {
  const out = [];
  const re = /<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>([\s\S]*?)<\/a>[\s\S]*?(?:class="result__snippet"[^>]*>([\s\S]*?)<\/a>|$)/gi;
  let m;
  while ((m = re.exec(html)) && out.length < 8) {
    let url = m[1];
    const u = url.match(/[?&]uddg=([^&]+)/);
    if (u) url = decodeURIComponent(u[1]);
    if (url.startsWith('//')) url = 'https:' + url;
    const strip = (s) => (s || '').replace(/<[^>]+>/g, '').replace(/&amp;/g, '&').replace(/&#x27;|&#39;/g, "'").replace(/&quot;/g, '"').replace(/\s+/g, ' ').trim();
    out.push({ title: strip(m[2]), url, snippet: strip(m[3]) });
  }
  return out;
}

export const webTools = [
  {
    name: 'web_search', risk: 'net',
    description: 'Cari di web (DuckDuckGo). Mengembalikan judul, URL, ringkasan. Lanjutkan dengan web_fetch untuk membaca halaman.',
    schema: { type: 'object', properties: { query: { type: 'string' } }, required: ['query'] },
    async run(a, ctx) {
      const r = await fetch('https://html.duckduckgo.com/html/', { method: 'POST', headers: { 'User-Agent': UA, 'Content-Type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams({ q: a.query }), signal: ctx.signal || AbortSignal.timeout(20000) });
      if (!r.ok) throw new Error(`Pencarian gagal (${r.status})`);
      const res = parseDuckDuckGo(await r.text());
      if (!res.length) return { text: 'Tidak ada hasil.' };
      return { text: res.map((x, i) => `${i + 1}. ${x.title}\n   ${x.url}\n   ${x.snippet}`).join('\n\n') };
    },
  },
  {
    name: 'web_fetch', risk: 'net',
    description: 'Ambil halaman web dan ubah jadi teks. Untuk API JSON, teks dikembalikan apa adanya.',
    schema: { type: 'object', properties: { url: { type: 'string' }, max_chars: { type: 'integer' } }, required: ['url'] },
    async run(a, ctx) {
      const u = new URL(a.url);
      if (!/^https?:$/.test(u.protocol)) throw new Error('Hanya http/https.');
      const r = await fetch(u, { headers: { 'User-Agent': UA, Accept: 'text/html,application/json,text/plain,*/*' }, redirect: 'follow', signal: ctx.signal || AbortSignal.timeout(25000) });
      const ct = r.headers.get('content-type') || '';
      let body = await r.text();
      if (/html/i.test(ct)) body = htmlToText(body);
      const max = Math.min(40000, a.max_chars || 12000);
      return { text: `[${r.status}] ${r.url}\n${body.length > max ? body.slice(0, max) + `\n… (dipotong, ${body.length} karakter)` : body}`, isError: !r.ok };
    },
  },
];
