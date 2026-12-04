// Pengaturan tampilan (disimpan di peramban). Diterapkan sebagai atribut/variabel CSS di <html>.
const KEY = 'neva.look';
export const DEF = { accent: 'teal', blur: 18, bg: 'color', dens: 'cozy', fs: 15, col: 780, sbw: 256 };
export const ACCENTS = [['teal', 'Teal', '#2E6B6A'], ['sage', 'Sage', '#4C7F5F'], ['biru', 'Biru', '#4057A5'], ['tanah', 'Tanah liat', '#B05A3C'], ['ambar', 'Ambar', '#A8700F']];
export const loadLook = () => { try { return { ...DEF, ...JSON.parse(localStorage.getItem(KEY) || '{}') }; } catch { return { ...DEF }; } };
export function applyLook(l = loadLook()) {
  const r = document.documentElement;
  if (l.accent && l.accent !== 'teal') r.dataset.accent = l.accent; else delete r.dataset.accent;
  r.dataset.bg = l.bg; r.dataset.dens = l.dens;
  r.style.setProperty('--bamt', `${l.blur}px`); r.style.setProperty('--fs', `${l.fs}px`);
  r.style.setProperty('--col', `${l.col}px`); r.style.setProperty('--sbw', `${l.sbw}px`);
}
export function saveLook(patch) {
  const l = { ...loadLook(), ...patch };
  try { localStorage.setItem(KEY, JSON.stringify(l)); } catch {}
  applyLook(l); return l;
}
export function resetLook() { try { localStorage.removeItem(KEY); } catch {} applyLook({ ...DEF }); }
export function isDark() { const t = document.documentElement.dataset.theme; return t ? t === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches; }
export function setTheme(k) { try { localStorage.setItem('neva.theme', k); } catch {} if (k === 'auto') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = k; }
export const toggleTheme = () => setTheme(isDark() ? 'light' : 'dark');
