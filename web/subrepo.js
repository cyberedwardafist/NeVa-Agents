// Sub-jendela repo: menampilkan data repo dan memperbaruinya tiap 5 detik.
const q = (new URLSearchParams(location.search).get('q') || '').toLowerCase();
const el = (tag, text) => { const e = document.createElement(tag); if (text != null) e.textContent = text; return e; };
async function paint() {
  const list = document.getElementById('list');
  try {
    const data = await (await fetch('/api/repos')).json();
    const all = data.repos || [];
    const hit = all.filter((r) => JSON.stringify([r.id, r.name, r.source]).toLowerCase().includes(q));
    const shown = hit.length ? hit : all;
    document.getElementById('t').textContent = q && hit.length ? `Repo: ${q}` : 'Semua repo';
    list.replaceChildren(...(shown.length ? shown.map((r) => {
      const dl = el('dl');
      for (const [k, v] of Object.entries(r)) dl.append(el('dt', k), el('dd', typeof v === 'object' ? JSON.stringify(v) : String(v)));
      const s = el('section'); s.append(el('b', r.name || r.id), dl); return s;
    }) : [el('p', 'Belum ada repo. Tambahkan lewat tab Repo.')]));
  } catch (e) { list.textContent = `Gagal memuat: ${e.message}`; }
  setTimeout(paint, 5000);
}
paint();
