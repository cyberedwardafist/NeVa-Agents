// Buka/tutup sidebar. Desktop: kelas sb-collapsed di <html> (diingat di peramban). Layar sempit: laci sb-open.
const KEY = 'neva.sbHidden';
const root = document.documentElement;
const narrow = () => matchMedia('(max-width:820px)').matches;
export const isCollapsed = () => root.classList.contains('sb-collapsed');
export function setCollapsed(v) {
  root.classList.toggle('sb-collapsed', v);
  try { localStorage.setItem(KEY, v ? '1' : '0'); } catch {}
  document.querySelectorAll('.sb-toggle,.burger').forEach((b) => b.setAttribute('aria-expanded', String(!v)));
}
export function toggleSidebar() {
  if (narrow()) document.body.classList.toggle('sb-open');
  else setCollapsed(!isCollapsed());
}
