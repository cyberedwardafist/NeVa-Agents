// Tampilan kaya di chat: rumus (KaTeX), diagram (Mermaid), grafik, quiz, dan peta (Leaflet).
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

const math = (name, level, re, display) => ({
  name, level,
  start: (s) => { const i = s.search(/\$|\\[([]/); return i < 0 ? undefined : i; },
  tokenizer(s) { const m = re.exec(s); if (m) return { type: name, raw: m[0], tex: m[1] ?? m[2] }; },
  renderer: (t) => {
    try { return window.katex.renderToString(t.tex.trim(), { displayMode: display, throwOnError: false, output: 'html' }); }
    catch { return esc(t.raw); }
  },
});
export const mathExt = [
  math('mathBlock', 'block', /^(?:\$\$([\s\S]+?)\$\$|\\\[([\s\S]+?)\\\])/, true),
  // "$5 dan $10" bukan rumus: tidak boleh diawali/diakhiri spasi, dan $ penutup tidak diikuti angka.
  math('mathInline', 'inline', /^(?:\$(?!\s)((?:\\.|[^$\\\n])+?)(?<!\s)\$(?!\d)|\\\(([\s\S]+?)\\\))/, false),
];

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };

function chart({ type = 'bar', labels = [], values = [] }) {
  const v = values.map(Number), max = Math.max(0, ...v), min = Math.min(0, ...v), span = max - min || 1;
  const W = 600, H = 260, step = W / (v.length || 1), y = (n) => 20 + (max - n) / span * 200;
  const x = (i) => step * i + step / 2;
  const marks = type === 'line'
    ? `<polyline points="${v.map((n, i) => `${x(i)},${y(n)}`).join(' ')}"/>` + v.map((n, i) => `<circle cx="${x(i)}" cy="${y(n)}" r="4"/>`).join('')
    : v.map((n, i) => `<rect x="${x(i) - step * .3}" y="${Math.min(y(n), y(0))}" width="${step * .6}" height="${Math.abs(y(n) - y(0))}" rx="3"/>`).join('');
  const texts = v.map((n, i) => `<text x="${x(i)}" y="${y(Math.max(n, 0)) - 6}">${esc(n)}</text><text x="${x(i)}" y="250">${esc(labels[i] ?? '')}</text>`).join('');
  const box = el('div', 'rich-chart');
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}">${marks}${texts}</svg>`;
  return box;
}

function quiz(list) {
  const box = el('div', 'rich-quiz');
  let score = 0, done = 0;
  const total = el('p');
  list.forEach((s, i) => {
    const card = el('div', 'q'), why = el('p', 'why');
    card.append(el('b', '', `${i + 1}. ${s.q}`));
    const btns = s.options.map((o, j) => {
      const b = el('button', '', o);
      b.type = 'button';
      b.onclick = () => {
        btns.forEach((x, k) => { x.disabled = true; if (k === s.answer) x.classList.add('ok'); });
        if (j === s.answer) score++; else b.classList.add('no');
        why.textContent = s.why || '';
        if (++done === list.length) total.textContent = `Skor: ${score}/${list.length}`;
      };
      return b;
    });
    card.append(...btns, why);
    box.append(card);
  });
  box.append(total);
  return box;
}

function map(points) {
  const box = el('div', 'rich-map');
  requestAnimationFrame(() => {
    const L = window.L, m = L.map(box);
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', { attribution: '© OpenStreetMap', referrerPolicy: 'origin' }).addTo(m);
    const at = points.map((p) => [p.lat, p.lng]);
    points.forEach((p, i) => L.circleMarker(at[i], { radius: 8 }).bindPopup(esc(p.name || '')).addTo(m));
    if (at.length > 1) m.fitBounds(at, { padding: [30, 30] }); else m.setView(at[0], 14);
  });
  return box;
}

let seq = 0;
function diagram(src) {
  const box = el('div', 'rich-diagram');
  window.mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: 'neutral' });
  window.mermaid.render(`mmd${++seq}`, src).then((r) => { box.innerHTML = r.svg; }).catch(() => { box.textContent = src; });
  return box;
}

function flashcards(list) {
  const box = el('div', 'rich-flash');
  list.forEach((c) => {
    const card = el('button', 'card', c.front);
    card.type = 'button';
    let back = false;
    card.onclick = () => { back = !back; card.textContent = back ? c.back : c.front; card.classList.toggle('back', back); };
    box.append(card);
  });
  return box;
}

function choices(list) {
  const box = el('div', 'rich-choices');
  list.forEach((t) => {
    const b = el('button', '', t);
    b.type = 'button';
    b.onclick = () => { box.querySelectorAll('button').forEach((x) => { x.disabled = true; }); document.dispatchEvent(new CustomEvent('neva-send', { detail: t })); };
    box.append(b);
  });
  return box;
}

function timeline(list) {
  const ol = el('ol', 'rich-timeline');
  list.forEach((s) => { const li = el('li'); li.append(el('b', '', s.time || s.title || ''), el('span', '', s.text || s.desc || '')); ol.append(li); });
  return ol;
}

const WX = (c) => c === 0 ? ['☀️', 'Cerah'] : c <= 2 ? ['⛅', 'Cerah berawan'] : c === 3 ? ['☁️', 'Berawan'] : c <= 48 ? ['🌫️', 'Berkabut'] : c <= 57 ? ['🌦️', 'Gerimis'] : c <= 67 ? ['🌧️', 'Hujan'] : c <= 77 ? ['❄️', 'Salju'] : c <= 82 ? ['🌧️', 'Hujan lebat'] : c <= 86 ? ['❄️', 'Salju lebat'] : ['⛈️', 'Badai petir'];

function weather(w) {
  const box = el('div', 'rich-weather'), [ic, txt] = WX(w.now.code);
  const top = el('div', 'now');
  top.append(el('span', 'ic', ic), el('b', '', `${Math.round(w.now.temp)}°C`), el('span', '', `${w.place}${w.country ? ', ' + w.country : ''} · ${txt}`),
    el('small', '', `Terasa ${Math.round(w.now.feels)}° · Lembap ${w.now.humidity}% · Angin ${w.now.wind} km/j`));
  const row = el('div', 'days');
  w.days.forEach((d) => {
    const c = el('div', 'day');
    c.append(el('small', '', new Date(d.date).toLocaleDateString('id-ID', { weekday: 'short', day: 'numeric' })), el('span', 'ic', WX(d.code)[0]), el('b', '', `${Math.round(d.max)}°`), el('small', '', `${Math.round(d.min)}° · ${d.rain ?? 0}%`));
    row.append(c);
  });
  box.append(top, row);
  return box;
}

function widget(src) {
  const f = el('iframe', 'rich-widget');
  f.setAttribute('sandbox', 'allow-scripts');
  fetch('/api/widget', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ html: src }) })
    .then((r) => r.json()).then((j) => { f.src = `/widget/${j.id}`; }).catch(() => { f.replaceWith(el('pre', '', src)); });
  return f;
}

function sortable(root) {
  for (const th of root.querySelectorAll('table th')) {
    if (th.dataset.sort) continue;
    th.dataset.sort = '1';
    th.style.cursor = 'pointer';
    th.title = 'Klik untuk mengurutkan';
    th.onclick = () => {
      const tb = th.closest('table'), i = th.cellIndex, dir = th.dataset.dir === 'asc' ? -1 : 1;
      th.dataset.dir = dir === 1 ? 'asc' : 'desc';
      const rows = [...tb.tBodies[0].rows];
      const val = (r) => r.cells[i].textContent.trim().replace(/,/g, '');
      rows.sort((a, b) => (isNaN(val(a)) || isNaN(val(b)) ? val(a).localeCompare(val(b)) : val(a) - val(b)) * dir);
      tb.tBodies[0].append(...rows);
    };
  }
}

export function rich(root) {
  sortable(root);
  for (const pre of root.querySelectorAll('pre[data-lang]')) {
    const lang = pre.dataset.lang, src = pre.querySelector('code').textContent;
    try {
      if (lang === 'mermaid') pre.replaceWith(diagram(src));
      else if (lang === 'chart') pre.replaceWith(chart(JSON.parse(src)));
      else if (lang === 'quiz') pre.replaceWith(quiz(JSON.parse(src)));
      else if (lang === 'flashcards') pre.replaceWith(flashcards(JSON.parse(src)));
      else if (lang === 'choices') pre.replaceWith(choices(JSON.parse(src)));
      else if (lang === 'timeline') pre.replaceWith(timeline(JSON.parse(src)));
      else if (lang === 'weather') pre.replaceWith(weather(JSON.parse(src)));
      else if (lang === 'widget' && /<\/\w+>\s*$/.test(src)) pre.replaceWith(widget(src));
      else if (lang === 'map') pre.replaceWith(map(JSON.parse(src)));
    } catch { /* JSON belum lengkap (masih mengalir): biarkan sebagai kode */ }
  }
}
