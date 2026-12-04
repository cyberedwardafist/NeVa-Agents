// Memisahkan aliran teks model menjadi: teks biasa, <think>…</think>, dan <tool_call>…</tool_call> (cadangan bila mesin tak mengurai tool-call sendiri).
const TAGS = { text: ['<think>', '<tool_call>'], think: ['</think>'], tool: ['</tool_call>'] };

export class Splitter {
  constructor() { this.mode = 'text'; this.buf = ''; this.toolBuf = ''; this.toolTexts = []; }

  #emit(text, out) {
    if (!text) return;
    if (this.mode === 'text') out.push({ type: 'text', delta: text });
    else if (this.mode === 'think') out.push({ type: 'thinking', delta: text });
    else this.toolBuf += text;
  }

  push(chunk) {
    this.buf += chunk;
    const out = [];
    for (;;) {
      const tags = TAGS[this.mode];
      let idx = -1; let tag = null;
      for (const t of tags) { const i = this.buf.indexOf(t); if (i >= 0 && (idx < 0 || i < idx)) { idx = i; tag = t; } }
      if (idx >= 0) {
        this.#emit(this.buf.slice(0, idx), out);
        this.buf = this.buf.slice(idx + tag.length);
        if (tag === '<think>') this.mode = 'think';
        else if (tag === '</think>') this.mode = 'text';
        else if (tag === '<tool_call>') { this.mode = 'tool'; this.toolBuf = ''; }
        else { this.toolTexts.push(this.toolBuf); this.toolBuf = ''; this.mode = 'text'; }
        continue;
      }
      let keep = 0;
      for (const t of tags) for (let k = Math.min(t.length - 1, this.buf.length); k > 0; k--) if (this.buf.endsWith(t.slice(0, k))) { keep = Math.max(keep, k); break; }
      this.#emit(this.buf.slice(0, this.buf.length - keep), out);
      this.buf = this.buf.slice(this.buf.length - keep);
      break;
    }
    return out;
  }

  flush() {
    const out = [];
    this.#emit(this.buf, out);
    this.buf = '';
    if (this.mode === 'tool' && this.toolBuf.trim()) this.toolTexts.push(this.toolBuf);
    this.mode = 'text';
    return out;
  }
}

// Format: {"name":"x","arguments":{…}}  atau  <function=x><parameter=k>v</parameter></function>
export function parseToolText(t) {
  const s = t.trim();
  try {
    const j = JSON.parse(s);
    const c = Array.isArray(j) ? j : [j];
    return c.filter((x) => x && x.name).map((x) => ({ name: x.name, args: typeof x.arguments === 'string' ? x.arguments : JSON.stringify(x.arguments ?? x.parameters ?? {}) }));
  } catch {}
  const m = s.match(/<function=([\w.-]+)>([\s\S]*?)<\/function>/);
  if (m) {
    const args = {};
    for (const p of m[2].matchAll(/<parameter=([\w.-]+)>\s*([\s\S]*?)\s*<\/parameter>/g)) {
      let v = p[2];
      try { v = JSON.parse(v); } catch {}
      args[p[1]] = v;
    }
    return [{ name: m[1], args: JSON.stringify(args) }];
  }
  return [];
}
