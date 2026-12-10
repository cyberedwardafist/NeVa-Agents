// Pratinjau Office bergaya (docx, xlsx, pptx) langsung dari XML di dalam zip.
import { h } from './util.js';
import { colIndex, colName, normZipPath } from './fputil.js';

const all = (e, n) => (e ? Array.from(e.getElementsByTagNameNS('*', n)) : []);
const one = (e, n) => all(e, n)[0];
const kids = (e, n) => (e ? Array.from(e.children).filter((c) => !n || c.localName === n) : []);
const kid = (e, n) => kids(e, n)[0];
const at = (e, n) => (e ? Array.from(e.attributes).find((a) => a.localName === n)?.value : undefined);
const note = (s) => h('div', { class: 'fp-note' }, s);
const css = (el, o) => { Object.assign(el.style, o); return el; };
const on = (pr, n) => { const e = kid(pr, n); return !!e && !['0', 'false', 'none'].includes(at(e, 'val')); };

function pkg(path) {
  const url = (e) => `/api/preview/zipentry?path=${encodeURIComponent(path)}&entry=${encodeURIComponent(e)}&cap=8000000`;
  const xml = async (e) => { const r = await fetch(url(e)); return r.ok ? new DOMParser().parseFromString(await r.text(), 'application/xml') : null; };
  const rels = async (part) => {
    const i = part.lastIndexOf('/'), dir = part.slice(0, i);
    const d = await xml(`${dir}/_rels/${part.slice(i + 1)}.rels`);
    return new Map(all(d, 'Relationship').map((r) => [r.getAttribute('Id'), { type: r.getAttribute('Type'), to: normZipPath(dir, r.getAttribute('Target')) }]));
  };
  return { url, xml, rels };
}

// ---------------- Word
async function docx(p) {
  const [doc, styles, rel] = await Promise.all([p.xml('word/document.xml'), p.xml('word/styles.xml'), p.rels('word/document.xml')]);
  if (!doc) throw new Error('Bukan berkas Word yang valid.');
  const byId = new Map(all(styles, 'style').map((s) => [at(s, 'styleId'), s]));
  const apply = (el, r) => {
    if (!r) return;
    const s = el.style, sz = at(kid(r, 'sz'), 'val'), c = at(kid(r, 'color'), 'val'), f = at(kid(r, 'rFonts'), 'ascii');
    if (kid(r, 'b')) s.fontWeight = on(r, 'b') ? '700' : '400';
    if (on(r, 'i')) s.fontStyle = 'italic';
    if (on(r, 'u')) s.textDecoration = 'underline';
    if (sz) s.fontSize = `${sz / 2}pt`;
    if (c && c !== 'auto') s.color = `#${c}`;
    if (f) s.fontFamily = `"${f}", sans-serif`;
    if (kid(r, 'highlight')) s.background = at(kid(r, 'highlight'), 'val');
  };
  const para = (x) => {
    const el = css(h('p'), { margin: '0 0 8px', whiteSpace: 'pre-wrap', minHeight: '1em' });
    const pr = kid(x, 'pPr');
    const st = byId.get(at(kid(pr, 'pStyle'), 'val'));
    apply(el, kid(st, 'rPr'));
    const jc = at(kid(pr, 'jc') || kid(kid(st, 'pPr'), 'jc'), 'val');
    if (jc) el.style.textAlign = { both: 'justify', end: 'right', start: 'left' }[jc] || jc;
    if (kid(pr, 'numPr')) { el.style.paddingLeft = `${24 * (1 + Number(at(kid(kid(pr, 'numPr'), 'ilvl'), 'val') || 0))}px`; el.append('• '); }
    for (const r of all(x, 'r')) {
      const span = h('span'); apply(span, kid(r, 'rPr'));
      for (const c of r.children) {
        if (c.localName === 't') span.append(c.textContent);
        else if (c.localName === 'tab') span.append('\t');
        else if (c.localName === 'br') span.append('\n');
        else if (c.localName === 'drawing') {
          const img = rel.get(at(one(c, 'blip'), 'embed')), ext = one(c, 'extent');
          if (img) span.append(h('img', { src: p.url(img.to), style: { maxWidth: '100%', width: `${at(ext, 'cx') / 9525}px` } }));
        }
      }
      el.append(span);
    }
    return el;
  };
  const block = (n) => {
    if (n.localName === 'p') return para(n);
    if (n.localName !== 'tbl') return null;
    return h('table', { style: { borderCollapse: 'collapse', width: '100%', marginBottom: '10px' } }, h('tbody', {}, ...kids(n, 'tr').map((tr) => h('tr', {}, ...kids(tr, 'tc').map((tc) => {
      const pr = kid(tc, 'tcPr'), fill = at(kid(pr, 'shd'), 'fill');
      const td = css(h('td', {}, ...kids(tc).map(block).filter(Boolean)), { border: '1px solid #999', padding: '4px 6px', verticalAlign: 'top' });
      td.colSpan = Number(at(kid(pr, 'gridSpan'), 'val') || 1);
      if (fill && fill !== 'auto') td.style.background = `#${fill}`;
      return td;
    })))));
  };
  return css(h('div', {}, ...kids(one(doc, 'body')).slice(0, 3000).map(block).filter(Boolean)), { background: '#fff', color: '#111', padding: '32px', fontSize: '11pt', fontFamily: 'Calibri, sans-serif' });
}

// ---------------- Excel
async function xlsx(p) {
  const [wb, rel, sst, st] = await Promise.all([p.xml('xl/workbook.xml'), p.rels('xl/workbook.xml'), p.xml('xl/sharedStrings.xml'), p.xml('xl/styles.xml')]);
  if (!wb) throw new Error('Bukan berkas Excel yang valid.');
  const shared = all(sst, 'si').map((s) => all(s, 't').map((t) => t.textContent).join(''));
  const fonts = kids(one(st, 'fonts')), fills = kids(one(st, 'fills')), xfs = kids(one(st, 'cellXfs'));
  const fmts = new Map(all(one(st, 'numFmts'), 'numFmt').map((f) => [at(f, 'numFmtId'), at(f, 'formatCode')]));
  const rgb = (e) => { const v = at(e, 'rgb'); return v ? `#${v.slice(-6)}` : ''; };
  const format = (v, id) => {
    const code = fmts.get(String(id)) || '', n = Number(v);
    if (v === '' || Number.isNaN(n)) return v;
    if ((id >= 14 && id <= 22) || /[dy]/i.test(code.replace(/\[.*?\]|".*?"/g, ''))) return new Date(Math.round((n - 25569) * 864e5)).toLocaleDateString('id', { timeZone: 'UTC' });
    if (id === 9 || id === 10 || code.includes('%')) return `${+(n * 100).toFixed(2)}%`;
    if (id === 3 || id === 4 || code.includes('#,##')) return n.toLocaleString('id', { maximumFractionDigits: 2 });
    return String(+n.toFixed(10));
  };
  const view = h('div'), tabs = h('div', { class: 'fp-tabs' });
  const show = async (sheet) => {
    const sx = await p.xml(rel.get(at(sheet, 'id'))?.to);
    const skip = new Set(), span = new Map();
    for (const m of all(sx, 'mergeCell')) {
      const [a, b] = at(m, 'ref').split(':'), r1 = +a.replace(/\D/g, ''), r2 = Math.min(+b.replace(/\D/g, ''), 300), c1 = colIndex(a), c2 = Math.min(colIndex(b), 39);
      span.set(`${r1}:${c1}`, [r2 - r1 + 1, c2 - c1 + 1]);
      for (let r = r1; r <= r2; r++) for (let c = c1; c <= c2; c++) if (r !== r1 || c !== c1) skip.add(`${r}:${c}`);
    }
    const rows = new Map(); let maxR = 0, maxC = 0;
    for (const c of all(sx, 'c')) {
      const ref = at(c, 'r'), r = +ref.replace(/\D/g, ''), ci = colIndex(ref);
      if (r > 300 || ci > 39) continue;
      rows.set(`${r}:${ci}`, c); maxR = Math.max(maxR, r); maxC = Math.max(maxC, ci + 1);
    }
    const widths = Array.from({ length: maxC }, (_, i) => { const col = all(sx, 'col').find((x) => i + 1 >= +at(x, 'min') && i + 1 <= +at(x, 'max')); return col ? +at(col, 'width') * 7 : 70; });
    const body = [h('tr', {}, h('th'), ...widths.map((w, i) => h('th', { style: { minWidth: `${w}px` } }, colName(i))))];
    for (let r = 1; r <= maxR; r++) {
      const tr = h('tr', {}, h('th', {}, r));
      for (let ci = 0; ci < maxC; ci++) {
        const k = `${r}:${ci}`; if (skip.has(k)) continue;
        const c = rows.get(k), xf = xfs[+at(c, 's') || 0], type = at(c, 't'), raw = kid(c, 'v')?.textContent ?? '';
        const val = type === 's' ? shared[+raw] : type === 'inlineStr' ? all(c, 't').map((t) => t.textContent).join('') : type && type !== 'n' ? raw : format(raw, +at(xf, 'numFmtId') || 0);
        const td = h('td', {}, val ?? '');
        if (span.has(k)) [td.rowSpan, td.colSpan] = span.get(k);
        const font = fonts[+at(xf, 'fontId')], al = at(kid(xf, 'alignment'), 'horizontal');
        const bg = rgb(kid(kid(fills[+at(xf, 'fillId')], 'patternFill'), 'fgColor'));
        css(td, { fontWeight: kid(font, 'b') ? '700' : '', fontStyle: kid(font, 'i') ? 'italic' : '', color: rgb(kid(font, 'color')) || (bg ? '#111' : ''), background: bg, textAlign: al || ((!type || type === 'n') && raw ? 'right' : '') });
        tr.append(td);
      }
      body.push(tr);
    }
    view.replaceChildren(h('div', { class: 'fp-scroll' }, h('table', { class: 'fp-table' }, h('tbody', {}, ...body))));
  };
  const sheets = all(wb, 'sheet');
  sheets.forEach((s) => tabs.append(h('button', { class: 'fp-tab', onclick: () => show(s) }, at(s, 'name'))));
  await show(sheets[0]);
  return h('div', {}, tabs, view);
}

// ---------------- PowerPoint
async function pptx(p) {
  const [pres, rel, theme] = await Promise.all([p.xml('ppt/presentation.xml'), p.rels('ppt/presentation.xml'), p.xml('ppt/theme/theme1.xml')]);
  if (!pres) throw new Error('Bukan berkas PowerPoint yang valid.');
  const W = +at(one(pres, 'sldSz'), 'cx'), H = +at(one(pres, 'sldSz'), 'cy');
  const scheme = new Map(kids(one(theme, 'clrScheme')).map((c) => [c.localName, at(c.firstElementChild, 'lastClr') || at(c.firstElementChild, 'val')]));
  const color = (fill) => {
    const c = fill?.firstElementChild; if (!c) return '';
    const v = at(c, 'val');
    const hex = c.localName === 'srgbClr' ? v : scheme.get({ tx1: 'dk1', bg1: 'lt1', tx2: 'dk2', bg2: 'lt2' }[v] || v);
    return hex ? `#${hex}` : '';
  };
  const pct = (v, of) => `${(v / of) * 100}%`;
  const ph = (sp) => one(sp, 'ph');
  const slides = all(pres, 'sldId').slice(0, 80).map((s) => rel.get(s.getAttributeNS('http://schemas.openxmlformats.org/officeDocument/2006/relationships', 'id')).to);
  const out = h('div');
  for (const [i, part] of slides.entries()) {
    const [sx, sr] = await Promise.all([p.xml(part), p.rels(part)]);
    const layoutPart = [...sr.values()].find((r) => r.type.endsWith('/slideLayout'))?.to;
    const layout = layoutPart ? await p.xml(layoutPart) : null;
    const masterPart = layoutPart ? [...(await p.rels(layoutPart)).values()].find((r) => r.type.endsWith('/slideMaster'))?.to : null;
    const master = masterPart ? await p.xml(masterPart) : null;
    const inherit = (sp) => {
      const me = ph(sp); if (!me) return null;
      for (const d of [layout, master]) {
        const m = all(d, 'sp').find((x) => ph(x) && (at(ph(x), 'idx') === at(me, 'idx') && at(me, 'idx') || (at(ph(x), 'type') || 'body') === (at(me, 'type') || 'body').replace('ctrTitle', d === master ? 'title' : 'ctrTitle')));
        if (one(m, 'xfrm')) return one(m, 'xfrm');
      }
      return null;
    };
    const bg = [sx, layout, master].map((d) => color(kid(one(d, 'bgPr'), 'solidFill'))).find(Boolean) || '#fff';
    const page = css(h('div'), { position: 'relative', aspectRatio: `${W}/${H}`, background: bg, color: '#111', overflow: 'hidden', containerType: 'inline-size', marginBottom: '4px', border: '1px solid #8884' });
    const font = (pt) => `${(pt * 12700 / W) * 100}cqw`;
    for (const sp of all(one(sx, 'spTree'), '*').filter((e) => /^(sp|pic|graphicFrame)$/.test(e.localName))) {
      const xf = one(sp, 'xfrm') || inherit(sp), off = kid(xf, 'off'), ext = kid(xf, 'ext');
      if (!off || !ext) continue;
      const pr = kid(sp, 'spPr');
      const box = css(h('div'), { position: 'absolute', left: pct(at(off, 'x'), W), top: pct(at(off, 'y'), H), width: pct(at(ext, 'cx'), W), height: pct(at(ext, 'cy'), H), background: color(kid(pr, 'solidFill')), whiteSpace: 'pre-wrap' });
      const img = sr.get(at(one(sp, 'blip'), 'embed'));
      const type = at(ph(sp), 'type');
      const base = /title/i.test(type) ? 40 : 18;
      if (img) box.append(h('img', { src: p.url(img.to), style: { width: '100%', height: '100%' } }));
      else if (one(sp, 'tbl')) box.append(h('table', { style: { width: '100%', borderCollapse: 'collapse', fontSize: font(14) } }, h('tbody', {}, ...all(sp, 'tr').map((tr) => h('tr', {}, ...kids(tr, 'tc').map((tc) => h('td', { style: { border: '1px solid #999' } }, all(tc, 't').map((t) => t.textContent).join(''))))))));
      else for (const para of all(sp, 'p')) {
        const line = css(h('div'), { fontSize: font(base), lineHeight: '1.2', minHeight: '1em', textAlign: { ctr: 'center', r: 'right' }[at(kid(para, 'pPr'), 'algn')] || (type === 'ctrTitle' ? 'center' : '') });
        for (const r of kids(para, 'r')) {
          const rp = kid(r, 'rPr'), sz = at(rp, 'sz');
          line.append(css(h('span', {}, kid(r, 't')?.textContent || ''), { fontSize: sz ? font(sz / 100) : '', fontWeight: at(rp, 'b') === '1' ? '700' : '', fontStyle: at(rp, 'i') === '1' ? 'italic' : '', color: color(kid(rp, 'solidFill')) }));
        }
        box.append(line);
      }
      page.append(box);
    }
    out.append(page, note(`Slide ${i + 1}`));
  }
  return out;
}

export async function officeView(path, kind) {
  const node = await { docx, xlsx, pptx }[kind](pkg(path));
  return h('div', {}, note('Pratinjau mendekati asli. Grafik, SmartArt, dan sebagian efek belum tampil.'), node);
}
