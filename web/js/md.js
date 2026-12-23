import { h, icon } from './util.js';
const { marked, DOMPurify, hljs } = window.NV;
marked.setOptions({ gfm: true, breaks: false });
import { rich, mathExt } from './rich.js';
marked.use({ extensions: mathExt });
const renderer = new marked.Renderer();
renderer.code = ({ text, lang }) => {
  const l = (lang || '').split(/\s/)[0];
  let html;
  try { html = l && hljs.getLanguage(l) ? hljs.highlight(text, { language: l }).value : hljs.highlightAuto(text).value; } catch { html = text.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c])); }
  return `<pre data-lang="${DOMPurify.sanitize(l)}"><div class="codehead"><span>${DOMPurify.sanitize(l || 'teks')}</span><button class="copy" data-copy>Salin</button></div><code class="hljs">${html}</code></pre>`;
};
marked.use({ renderer });
DOMPurify.addHook('afterSanitizeAttributes', (n) => { if (n.tagName === 'A') { n.setAttribute('target', '_blank'); n.setAttribute('rel', 'noopener noreferrer'); } });

export function renderMd(el, text) {
  el.classList.add('md');
  el._md = text || ''; // teks mentah, dipakai panel obrolan Standby
  el.innerHTML = DOMPurify.sanitize(marked.parse(text || ''), { ADD_ATTR: ['data-copy', 'data-lang', 'target'] });
  rich(el);
}
document.addEventListener('click', (e) => {
  const b = e.target.closest?.('[data-copy]');
  if (!b) return;
  const code = b.closest('pre')?.querySelector('code')?.innerText || '';
  navigator.clipboard?.writeText(code).then(() => { b.textContent = 'Tersalin ✓'; setTimeout(() => (b.textContent = 'Salin'), 1400); });
});
void h; void icon;
