// Spanduk pembaruan: memeriksa rilis GitHub sekali saat dibuka; tombol memasang dan memulai ulang otomatis.
(() => {
  const css = 'position:fixed;right:16px;bottom:16px;z-index:99999;max-width:340px;padding:12px 14px;border-radius:12px;background:#1d2b2a;color:#fff;font:13px system-ui;box-shadow:0 6px 24px rgba(0,0,0,.35)';
  const show = (u) => {
    const box = document.createElement('div');
    box.style.cssText = css;
    const msg = document.createElement('div');
    msg.textContent = `NeVa Agents ${u.latest} tersedia (kamu memakai ${u.current}).`;
    const row = document.createElement('div');
    row.style.cssText = 'margin-top:8px;display:flex;gap:8px';
    const go = document.createElement('button');
    go.textContent = 'Perbarui sekarang';
    go.style.cssText = 'padding:6px 10px;border:0;border-radius:8px;background:#7FB5A4;color:#10201f;cursor:pointer';
    const no = document.createElement('button');
    no.textContent = 'Nanti';
    no.style.cssText = 'padding:6px 10px;border:0;border-radius:8px;background:transparent;color:#cfe;cursor:pointer';
    no.onclick = () => box.remove();
    go.onclick = async () => {
      go.disabled = true; no.disabled = true;
      msg.textContent = 'Mengunduh pembaruan… aplikasi akan menutup dan terbuka lagi sendiri.';
      try {
        const r = await fetch('/api/update/apply', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
        const j = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(j.error || 'Gagal memperbarui.');
      } catch (e) { msg.textContent = String(e.message || e); go.disabled = false; no.disabled = false; }
    };
    row.append(go, no); box.append(msg, row); document.body.append(box);
  };
  setTimeout(async () => {
    try {
      const r = await fetch('/api/update/check');
      if (!r.ok) return;
      const u = await r.json();
      if (u.available) show(u);
    } catch {}
  }, 6000);
})();
