// Spanduk pembaruan: memeriksa rilis GitHub sekali saat dibuka dan mengarahkan ke Pengaturan > Pembaruan,
// tempat prosesnya (tahap, berkas, log, galat) terlihat. Juga memberi tahu hasil pembaruan terakhir setelah NeVa terbuka lagi.
(() => {
  const css = 'position:fixed;right:16px;bottom:16px;z-index:99999;max-width:360px;padding:12px 14px;border-radius:12px;background:#1d2b2a;color:#fff;font:13px system-ui;box-shadow:0 6px 24px rgba(0,0,0,.35)';
  const btn = (label, bg, fg) => {
    const b = document.createElement('button');
    b.textContent = label;
    b.style.cssText = `padding:6px 10px;border:0;border-radius:8px;background:${bg};color:${fg};cursor:pointer`;
    return b;
  };
  const banner = (text, actions) => {
    const box = document.createElement('div');
    box.style.cssText = css;
    const msg = document.createElement('div');
    msg.textContent = text;
    const row = document.createElement('div');
    row.style.cssText = 'margin-top:8px;display:flex;gap:8px';
    row.append(...actions(box));
    box.append(msg, row);
    document.body.append(box);
  };
  const open = (box) => { box.remove(); location.hash = '#/pengaturan/pembaruan'; };

  const onUpdateTab = () => location.hash.startsWith('#/pengaturan/pembaruan');
  const available = (u) => onUpdateTab() ? null : banner(`NeVa Agents ${u.latest} tersedia (kamu memakai ${u.current}).`, (box) => {
    const go = btn('Lihat & perbarui', '#7FB5A4', '#10201f');
    go.onclick = () => open(box);
    const no = btn('Nanti', 'transparent', '#cfe');
    no.onclick = () => box.remove();
    window.addEventListener('hashchange', () => { if (onUpdateTab()) box.remove(); });
    return [go, no];
  });

  const finished = (l) => banner(
    l.success ? `NeVa Agents berhasil diperbarui ke ${l.current}.` : `Pembaruan ke ${l.to} tidak selesai; NeVa masih versi ${l.current}.`,
    (box) => {
      const go = btn('Lihat detail', '#7FB5A4', '#10201f');
      go.onclick = () => open(box);
      const no = btn('Tutup', 'transparent', '#cfe');
      no.onclick = async () => { box.remove(); try { await fetch('/api/update/last/dismiss', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' }); } catch { /* abaikan */ } };
      return [go, no];
    });

  setTimeout(async () => {
    try {
      const r = await fetch('/api/update/last');
      const l = r.ok ? await r.json() : null;
      if (l) { finished(l); return; } // hasil pembaruan terakhir lebih penting daripada tawaran baru
    } catch { /* abaikan */ }
    try {
      const r = await fetch('/api/update/check');
      if (!r.ok) return;
      const u = await r.json();
      if (u.available) available(u);
    } catch { /* abaikan */ }
  }, 6000);
})();
