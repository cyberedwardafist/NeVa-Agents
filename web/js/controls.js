// Mengganti kontrol bawaan browser (angka, pilihan) dengan versi NeVa yang berbahasa CSS sendiri.
// Berjalan otomatis untuk semua elemen, termasuk yang dibuat belakangan oleh h().
const NS = 'http://www.w3.org/2000/svg';
const svg = (d, cls) => { const s = document.createElementNS(NS, 'svg'); s.setAttribute('viewBox', '0 0 24 24'); if (cls) s.setAttribute('class', cls); const p = document.createElementNS(NS, 'path'); p.setAttribute('d', d); s.append(p); return s; };
const el = (tag, cls, txt) => { const e = document.createElement(tag); if (cls) e.className = cls; if (txt != null) e.textContent = txt; return e; };

// ---------- angka ----------
function enhanceNumber(inp) {
  if (inp.dataset.nb || !inp.parentNode) return;
  inp.dataset.nb = '1';
  const wrap = el('span', 'numbox');
  // ukuran/posisi yang diberikan pemanggil pindah ke pembungkus
  for (const k of ['width', 'maxWidth', 'minWidth', 'flex', 'flexGrow', 'flexShrink', 'flexBasis', 'alignSelf', 'margin']) { if (inp.style[k]) { wrap.style[k] = inp.style[k]; inp.style[k] = ''; } }
  if (inp.style.width === '' && wrap.style.width) inp.style.width = '100%';
  inp.parentNode.insertBefore(wrap, inp); wrap.append(inp);
  const mk = (dir) => {
    const b = el('button', 'nb-b'); b.type = 'button'; b.tabIndex = -1;
    b.setAttribute('aria-label', dir > 0 ? 'Naikkan' : 'Turunkan');
    b.append(svg(dir > 0 ? 'M6 15l6-6 6 6' : 'M6 9l6 6 6-6'));
    let t = null; let rep = null;
    const step = () => {
      if (inp.disabled || inp.readOnly) return;
      const before = inp.value;
      try { dir > 0 ? inp.stepUp() : inp.stepDown(); } catch { /* di luar batas */ }
      if (before === '' && inp.value === '' ) inp.value = dir > 0 ? (inp.min || '1') : (inp.min || '0');
      inp.dispatchEvent(new Event('input', { bubbles: true })); inp.dispatchEvent(new Event('change', { bubbles: true }));
    };
    b.addEventListener('mousedown', (e) => { e.preventDefault(); step(); t = setTimeout(() => { rep = setInterval(step, 70); }, 380); });
    const stop = () => { clearTimeout(t); clearInterval(rep); };
    for (const ev of ['mouseup', 'mouseleave', 'blur']) b.addEventListener(ev, stop);
    return b;
  };
  const ctl = el('span', 'nb-ctl'); ctl.append(mk(1), mk(-1)); wrap.append(ctl);
  const sync = () => wrap.classList.toggle('off', inp.disabled || inp.readOnly);
  sync(); new MutationObserver(sync).observe(inp, { attributes: true, attributeFilter: ['disabled', 'readonly'] });
  inp.addEventListener('keydown', (e) => { if (e.key === 'ArrowUp' || e.key === 'ArrowDown') { /* bawaan sudah menaikkan/menurunkan */ } });
}

// ---------- pilihan ----------
let openMenu = null;
const closeMenu = () => { if (openMenu) { openMenu.close(); openMenu = null; } };

function optionsOf(sel) {
  const out = [];
  for (const n of sel.children) {
    if (n.tagName === 'OPTGROUP') { out.push({ group: n.label }); for (const o of n.children) out.push({ o }); } else if (n.tagName === 'OPTION') out.push({ o: n });
  }
  return out;
}

function enhanceSelect(sel) {
  if (sel.dataset.sb || !sel.parentNode || sel.multiple || sel.size > 1) return;
  sel.dataset.sb = '1'; sel.classList.add('sel-native');
  const btn = el('button', `${sel.className.replace('sel-native', '').trim()} sel-btn`);
  btn.type = 'button'; btn.setAttribute('aria-haspopup', 'listbox'); btn.setAttribute('aria-expanded', 'false');
  const txt = el('span', 'sel-t'); btn.append(txt, svg('M6 9l6 6 6-6', 'sel-c'));
  sel.after(btn);
  const mirror = () => {
    btn.style.cssText = sel.style.cssText; btn.disabled = sel.disabled; btn.title = sel.title || '';
    const al = sel.getAttribute('aria-label'); if (al) btn.setAttribute('aria-label', al);
    btn.className = `${sel.className.replace('sel-native', '').trim()} sel-btn`;
  };
  const paint = () => {
    const o = sel.options[sel.selectedIndex];
    txt.textContent = o ? o.textContent : ''; txt.classList.toggle('ph', !o || o.value === '');
  };
  mirror(); paint();
  const mo = new MutationObserver(() => { mirror(); paint(); });
  mo.observe(sel, { attributes: true, childList: true, subtree: true, characterData: true });
  sel.addEventListener('change', paint); sel.addEventListener('nb-sync', paint);
  sel.focus = () => btn.focus();

  btn.addEventListener('click', () => { if (openMenu && openMenu.btn === btn) return closeMenu(); show(); });
  btn.addEventListener('keydown', (e) => { if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) { e.preventDefault(); show(); } });

  function show() {
    closeMenu();
    if (btn.disabled) return;
    const menu = el('div', 'selmenu'); menu.setAttribute('role', 'listbox');
    const items = [];
    for (const it of optionsOf(sel)) {
      if (it.group != null) { menu.append(el('div', 'sg', it.group)); continue; }
      const b = el('button', `so${it.o.selected ? ' on' : ''}`); b.type = 'button'; b.disabled = it.o.disabled; b.setAttribute('role', 'option');
      b.append(el('span', 't', it.o.textContent), svg('M5 12l5 5 9-10'));
      b.addEventListener('click', () => { if (sel.value !== it.o.value) { sel.value = it.o.value; sel.dispatchEvent(new Event('input', { bubbles: true })); sel.dispatchEvent(new Event('change', { bubbles: true })); } paint(); closeMenu(); btn.focus(); });
      menu.append(b); items.push(b);
    }
    document.body.append(menu);
    const r = btn.getBoundingClientRect();
    menu.style.minWidth = `${r.width}px`; menu.style.maxWidth = `${Math.max(r.width, 360)}px`;
    const mh = Math.min(menu.scrollHeight, 320); menu.style.maxHeight = '320px';
    const below = window.innerHeight - r.bottom - 10; const up = below < mh && r.top > below;
    menu.style.top = up ? `${Math.max(8, r.top - mh - 6)}px` : `${r.bottom + 6}px`;
    menu.style.left = `${Math.min(r.left, window.innerWidth - menu.offsetWidth - 8)}px`;
    btn.setAttribute('aria-expanded', 'true');
    let hi = Math.max(0, items.findIndex((b) => b.classList.contains('on')));
    const mark = () => { items.forEach((b, i) => b.classList.toggle('hi', i === hi)); items[hi]?.scrollIntoView({ block: 'nearest' }); };
    mark();
    const key = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeMenu(); btn.focus(); }
      else if (e.key === 'ArrowDown') { e.preventDefault(); do { hi = (hi + 1) % items.length; } while (items[hi].disabled && items.some((b) => !b.disabled)); mark(); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); do { hi = (hi - 1 + items.length) % items.length; } while (items[hi].disabled && items.some((b) => !b.disabled)); mark(); }
      else if (e.key === 'Enter') { e.preventDefault(); items[hi]?.click(); }
      else if (e.key.length === 1) { const k = e.key.toLowerCase(); const n = items.findIndex((b, i) => i > hi && b.textContent.toLowerCase().startsWith(k)); const m = n >= 0 ? n : items.findIndex((b) => b.textContent.toLowerCase().startsWith(k)); if (m >= 0) { hi = m; mark(); } }
    };
    const off = (e) => { if (!menu.contains(e.target) && !btn.contains(e.target)) closeMenu(); };
    const far = () => closeMenu();
    document.addEventListener('keydown', key, true); document.addEventListener('mousedown', off, true);
    window.addEventListener('resize', far); window.addEventListener('blur', far); document.addEventListener('scroll', (e) => { if (!menu.contains(e.target)) closeMenu(); }, true);
    openMenu = { btn, close: () => { menu.remove(); btn.setAttribute('aria-expanded', 'false'); document.removeEventListener('keydown', key, true); document.removeEventListener('mousedown', off, true); window.removeEventListener('resize', far); window.removeEventListener('blur', far); } };
  }
}

// perubahan lewat kode (sel.value = ..., sel.selectedIndex = ...) ikut menyegarkan tampilan
for (const prop of ['value', 'selectedIndex']) {
  const d = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, prop);
  if (d && d.set) Object.defineProperty(HTMLSelectElement.prototype, prop, { ...d, set(v) { d.set.call(this, v); if (this.dataset.sb) this.dispatchEvent(new Event('nb-sync')); } });
}

// ---------- slider: isi lintasan mengikuti nilai ----------
function enhanceRange(r) {
  if (r.dataset.rg) return; r.dataset.rg = '1';
  const f = () => { const min = Number(r.min || 0); const max = Number(r.max || 100); const p = max > min ? ((Number(r.value) - min) / (max - min)) * 100 : 0; r.style.setProperty('--p', `${Math.max(0, Math.min(100, p))}%`); };
  f(); r.addEventListener('input', f); r.addEventListener('change', f);
}

function scan(root) {
  if (!root.querySelectorAll) return;
  const test = (n) => {
    if (n.tagName === 'SELECT') enhanceSelect(n);
    else if (n.tagName === 'INPUT') { if (n.type === 'number') enhanceNumber(n); else if (n.type === 'range') enhanceRange(n); }
  };
  test(root); root.querySelectorAll('select,input[type=number],input[type=range]').forEach(test);
}

export function initControls() {
  scan(document.body);
  new MutationObserver((muts) => { for (const m of muts) for (const n of m.addedNodes) if (n.nodeType === 1) scan(n); }).observe(document.body, { childList: true, subtree: true });
}
initControls();
