// State global sederhana + pemancar kejadian.
export const S = { state: null, chats: [], route: { page: 'chat', id: null }, view: null, running: new Set() };
const subs = new Map();
export const on = (ev, fn) => { (subs.get(ev) || subs.set(ev, new Set()).get(ev)).add(fn); return () => subs.get(ev).delete(fn); };
export const emit = (ev, data) => { for (const f of subs.get(ev) || []) { try { f(data); } catch (e) { console.error(e); } } };
export const activeModel = () => { const s = S.state; if (!s) return null; return s.models.find((m) => m.id === s.settings.activeModel) || s.models[0] || null; };
