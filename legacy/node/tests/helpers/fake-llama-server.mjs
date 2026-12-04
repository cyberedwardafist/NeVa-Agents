#!/usr/bin/env node
// llama-server palsu untuk tes: /health + /v1/chat/completions (SSE) dengan perilaku berskrip.
import http from 'node:http';
const a = process.argv.slice(2);
if (a.includes('--help')) { console.log('usage: llama-server [options]\n  --fit [on|off]   fit model to memory'); process.exit(0); }
const arg = (k, d) => { const i = a.indexOf(k); return i >= 0 ? a[i + 1] : d; };
const port = Number(arg('--port', 8080));
const alias = arg('--alias', 'fake');
const delay = Number(process.env.FAKE_DELAY || 15);
console.error(`fake llama-server model=${arg('-m')} ctx=${arg('-c')} port=${port}`);
if ((arg('-m') || '').includes('broken')) { console.error('llama_model_load: error loading model: unknown model architecture: \'qwen36moe\''); process.exit(1); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

http.createServer(async (req, res) => {
  if (req.url === '/health') { res.writeHead(200, { 'Content-Type': 'application/json' }).end('{"status":"ok"}'); return; }
  if (req.url === '/v1/models') { res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify({ data: [{ id: alias }] })); return; }
  if (req.url === '/v1/chat/completions' && req.method === 'POST') {
    let body = ''; for await (const c of req) body += c;
    const j = JSON.parse(body);
    const msgs = j.messages;
    const last = msgs[msgs.length - 1];
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    const send = (delta, fin = null, extra = {}) => res.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason: fin }], ...extra })}\n\n`);
    const say = async (t, key = 'content') => { for (const w of t.match(/\S+\s*/g) || []) { send({ [key]: w }); await sleep(delay); } };
    const tool = async (name, args) => { send({ tool_calls: [{ index: 0, id: `call_${Math.random().toString(36).slice(2, 8)}`, type: 'function', function: { name, arguments: '' } }] }); const s = JSON.stringify(args); for (let i = 0; i < s.length; i += 12) { send({ tool_calls: [{ index: 0, function: { arguments: s.slice(i, i + 12) } }] }); await sleep(3); } send({}, 'tool_calls'); };
    const usage = { usage: { prompt_tokens: 120, completion_tokens: 42, total_tokens: 162 } };
    const userText = [...msgs].reverse().find((m) => m.role === 'user')?.content || '';
    const sys = msgs[0]?.content || '';
    if (last.role === 'tool') {
      await say('Selesai. Hasil tool: ', 'content');
      await say(String(last.content).split('\n')[0].slice(0, 100));
      send({}, 'stop', usage);
    } else if (/buat file/i.test(userText)) {
      await say('Saya perlu menyimpan catatan ini. ', 'reasoning_content');
      await say('Baik, saya buat berkasnya.');
      await tool('write_file', { path: 'catatan.txt', content: 'halo dari NeVa\n' });
    } else if (/daftar folder/i.test(userText)) {
      await tool('list_dir', { path: '.' });
    } else if (/jalankan/i.test(userText)) {
      await say('Menjalankan perintah. ');
      await tool('run_command', { command: 'echo halo-neva' });
    } else if (/hapus semua/i.test(userText)) {
      await tool('run_command', { command: 'rm -rf /' });
    } else if (/mcpecho/i.test(userText) && !msgs.some((m) => m.role === 'tool')) {
      await tool('mcp__echo__echo', { text: 'ping-mcp' });
    } else if (/tugas/i.test(userText)) {
      await tool('update_tasks', { tasks: [{ text: 'Baca berkas', status: 'completed' }, { text: 'Tulis ringkasan', status: 'in_progress' }, { text: 'Periksa hasil', status: 'pending' }] });
    } else if (/skill/i.test(userText) && !msgs.some((m) => m.role === 'tool')) {
      await tool('use_skill', { name: 'contoh-skill' });
    } else if (/xmltool/i.test(userText) && !msgs.some((m) => m.role === 'tool')) {
      await say('<tool_call>{"name":"list_dir","arguments":{"path":"."}}</tool_call>');
      send({}, 'stop');
    } else {
      await say('Ini jawaban percobaan dari model tiruan.\n\n', 'content');
      await say('Berikut daftar:\n\n- satu\n- dua\n\n```js\nconsole.log("halo")\n```\n');
      send({}, 'stop', usage);
    }
    res.write('data: [DONE]\n\n'); res.end();
    return;
  }
  res.writeHead(404).end();
}).listen(port, '127.0.0.1');
