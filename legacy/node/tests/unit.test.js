import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { parseModelInput, detectQuant, groupVariants, suggestName } from '../server/models/hf.js';
import { pickAssets } from '../server/engine/runtime.js';
import { Splitter, parseToolText } from '../server/agent/splitter.js';
import { fitContext, toOpenAI } from '../server/agent/loop.js';
import { catastrophic, isRiskyCommand } from '../server/agent/permissions.js';
import { parseFrontmatter, parseGithub } from '../server/skills/manager.js';
import { parseDuckDuckGo, htmlToText } from '../server/tools/web.js';
import { normalizeInput } from '../server/mcp/manager.js';
import { comfyWorkflow } from '../server/connectors/index.js';
import { buildAppConfig, builtinValues, findApp, publicCatalog, CATEGORIES } from '../server/apps.js';
import { CATALOG } from '../server/catalog.js';

test('hf: tautan dari contoh pengguna (resolve) dikenali', () => {
  const p = parseModelInput('https://huggingface.co/huihui-ai/Huihui-Qwen3.6-35B-A3B-abliterated-MTP-GGUF/resolve/main/Huihui-Qwen3.6-35B-A3B-abliterated-ggml-model-Q4_K.gguf');
  assert.deepEqual(p, { kind: 'file', repo: 'huihui-ai/Huihui-Qwen3.6-35B-A3B-abliterated-MTP-GGUF', rev: 'main', path: 'Huihui-Qwen3.6-35B-A3B-abliterated-ggml-model-Q4_K.gguf' });
  assert.equal(detectQuant('Huihui-Qwen3.6-35B-A3B-abliterated-ggml-model-Q4_K.gguf'), 'Q4_K');
});
test('hf: blob/halaman repo/hf.co:quant/direct', () => {
  assert.equal(parseModelInput('https://huggingface.co/a/b/blob/main/x/y-Q8_0.gguf').path, 'x/y-Q8_0.gguf');
  assert.deepEqual(parseModelInput('https://huggingface.co/a/b'), { kind: 'repo', repo: 'a/b', rev: 'main', quant: null });
  assert.deepEqual(parseModelInput('hf.co/a/b:Q4_K_M'), { kind: 'repo', repo: 'a/b', rev: 'main', quant: 'Q4_K_M' });
  assert.equal(parseModelInput('https://example.com/m/z.gguf').kind, 'direct');
  assert.throws(() => parseModelInput('https://example.com/halaman'), /tidak dikenali/);
  assert.throws(() => parseModelInput('https://huggingface.co/a/b/resolve/main/README.md'), /\.gguf/);
  assert.throws(() => parseModelInput('ftp://x/y.gguf'), /http/);
});
test('hf: deteksi kuantisasi', () => {
  for (const [n, q] of [['m-Q4_K_M.gguf', 'Q4_K_M'], ['m-IQ3_XXS.gguf', 'IQ3_XXS'], ['m-UD-Q2_K_XL.gguf', 'UD-Q2_K_XL'], ['m.BF16.gguf', 'BF16'], ['m-f16.gguf', 'F16'], ['m-Q8_0-00001-of-00003.gguf', 'Q8_0']]) assert.equal(detectQuant(n), q, n);
});
test('hf: berkas pecahan digabung jadi satu varian, mmproj dipisah', () => {
  const g = groupVariants('a/b', 'main', [
    { path: 'Q8/m-Q8_0-00001-of-00002.gguf', size: 10, lfs: { oid: 'x', size: 10 } }, { path: 'Q8/m-Q8_0-00002-of-00002.gguf', size: 5 },
    { path: 'm-Q4_K_M.gguf', size: 7 }, { path: 'mmproj-F16.gguf', size: 1 }, { path: 'Q2/m-Q2_K-00001-of-00003.gguf', size: 2 }]);
  assert.equal(g.variants.length, 3);
  const big = g.variants.find((v) => v.quant === 'Q8_0');
  assert.equal(big.files.length, 2); assert.equal(big.size, 15); assert.ok(big.complete);
  assert.ok(!g.variants.find((v) => v.quant === 'Q2_K').complete, 'pecahan hilang harus ditandai');
  assert.equal(g.mmproj.length, 1);
  assert.ok(suggestName(g.variants[0], 'a/b-GGUF'));
});

const RELEASE = ['llama-b7000-bin-win-cpu-x64.zip', 'llama-b7000-bin-win-cpu-arm64.zip', 'llama-b7000-bin-win-cuda-12.4-x64.zip', 'llama-b7000-bin-win-cuda-13.1-x64.zip', 'cudart-llama-bin-win-cuda-12.4-x64.zip', 'cudart-llama-bin-win-cuda-13.1-x64.zip', 'llama-b7000-bin-win-vulkan-x64.zip', 'llama-b7000-bin-win-hip-radeon-x64.zip', 'llama-b7000-bin-win-sycl-x64.zip', 'llama-b7000-bin-macos-arm64.tar.gz', 'llama-b7000-bin-macos-x64.tar.gz', 'llama-b7000-bin-ubuntu-x64.tar.gz', 'llama-b7000-bin-ubuntu-vulkan-x64.tar.gz', 'llama-b7000-xcframework.zip'].map((name) => ({ name, size: 1, browser_download_url: `u/${name}` }));
test('runtime: pilih build sesuai OS/GPU', () => {
  let r = pickAssets(RELEASE, { platform: 'win32', arch: 'x64', nvidia: true });
  assert.equal(r.main.name, 'llama-b7000-bin-win-cuda-12.4-x64.zip'); assert.equal(r.extra[0].name, 'cudart-llama-bin-win-cuda-12.4-x64.zip'); assert.equal(r.variant, 'cuda');
  r = pickAssets(RELEASE, { platform: 'win32', arch: 'x64', nvidia: false });
  assert.equal(r.main.name, 'llama-b7000-bin-win-vulkan-x64.zip');
  r = pickAssets(RELEASE, { platform: 'darwin', arch: 'arm64', nvidia: false });
  assert.equal(r.main.name, 'llama-b7000-bin-macos-arm64.tar.gz');
  r = pickAssets(RELEASE, { platform: 'linux', arch: 'x64', nvidia: false });
  assert.equal(r.main.name, 'llama-b7000-bin-ubuntu-x64.tar.gz');
  r = pickAssets(RELEASE, { platform: 'linux', arch: 'x64', nvidia: true });
  assert.equal(r.main.name, 'llama-b7000-bin-ubuntu-vulkan-x64.tar.gz');
  assert.equal(pickAssets(RELEASE, { platform: 'win32', arch: 'ia32' }), null);
});

test('splitter: <think> dan <tool_call> terpotong di batas potongan', () => {
  const s = new Splitter(); const out = [];
  for (const c of ['Halo <thi', 'nk>mikir</th', 'ink> jawab <tool_', 'call>{"name":"list_dir","arguments":{"path":"."}}</tool_call> tutup']) out.push(...s.push(c));
  out.push(...s.flush());
  assert.equal(out.filter((o) => o.type === 'thinking').map((o) => o.delta).join(''), 'mikir');
  assert.equal(out.filter((o) => o.type === 'text').map((o) => o.delta).join(''), 'Halo  jawab  tutup');
  assert.deepEqual(parseToolText(s.toolTexts[0]), [{ name: 'list_dir', args: '{"path":"."}' }]);
});
test('splitter: format XML Qwen-coder dan teks biasa yang mengandung "<"', () => {
  assert.deepEqual(parseToolText('<function=run_command><parameter=command>ls -la</parameter><parameter=timeout_s>5</parameter></function>'), [{ name: 'run_command', args: '{"command":"ls -la","timeout_s":5}' }]);
  const s = new Splitter(); const t = [...s.push('a < b dan x<y'), ...s.flush()].map((o) => o.delta).join('');
  assert.equal(t, 'a < b dan x<y');
});

test('konteks: pemangkasan menjaga pasangan tool & pesan pertama pengguna', () => {
  const big = 'x'.repeat(6000);
  const msgs = [{ role: 'system', content: 'sys' }];
  for (let i = 0; i < 8; i++) msgs.push({ role: 'user', content: `u${i}` }, { role: 'assistant', content: null, tool_calls: [{ id: `t${i}`, type: 'function', function: { name: 'read_file', arguments: '{}' } }] }, { role: 'tool', tool_call_id: `t${i}`, content: big }, { role: 'assistant', content: `jawab${i}` });
  const out = fitContext(msgs, 3000);
  assert.ok(out.length < msgs.length);
  assert.equal(out[0].role, 'system');
  assert.equal(out[1].role, 'user');
  const ids = new Set(out.filter((m) => m.tool_calls).flatMap((m) => m.tool_calls.map((c) => c.id)));
  for (const m of out.filter((x) => x.role === 'tool')) assert.ok(ids.has(m.tool_call_id), 'tool yatim');
  assert.equal(out.at(-1).content, 'jawab7');
});
test('toOpenAI: tool tanpa hasil diberi pengganti', () => {
  const o = toOpenAI([{ role: 'user', content: 'a' }, { role: 'assistant', content: '', toolCalls: [{ id: 'x', name: 'list_dir', args: '{}', result: null }] }]);
  assert.equal(o[2].role, 'tool'); assert.match(o[2].content, /dibatalkan/);
});

test('izin: pola perintah katastrofik vs biasa', () => {
  for (const c of ['rm -rf /', 'rm -rf ~', 'sudo rm -rf / --no-preserve-root', 'mkfs.ext4 /dev/sda1', 'dd if=/dev/zero of=/dev/sda', ':(){ :|:& };:', 'format C:', 'Remove-Item -Recurse -Force C:\\', 'rd /s /q C:\\']) assert.ok(catastrophic(c), c);
  for (const c of ['rm -rf node_modules', 'ls -la', 'git status', 'npm test', 'echo format', 'rm file.txt', 'del temp.txt']) assert.ok(!catastrophic(c), c);
  assert.ok(isRiskyCommand('git push --force') && isRiskyCommand('rm a.txt') && !isRiskyCommand('npm test'));
});

test('skill: frontmatter (folded, quoted, tanpa frontmatter) + url GitHub', () => {
  assert.deepEqual(parseFrontmatter('---\nname: "x y"\ndescription: >\n  satu\n  dua\nlicense: MIT\n---\nisi').meta, { name: 'x y', description: 'satu dua', license: 'MIT' });
  assert.equal(parseFrontmatter('# judul').body, '# judul');
  assert.deepEqual(parseGithub('https://github.com/obra/superpowers.git'), { owner: 'obra', repo: 'superpowers', branch: null, subpath: '' });
  assert.deepEqual(parseGithub('https://github.com/vercel-labs/agent-skills/tree/main/skills/react'), { owner: 'vercel-labs', repo: 'agent-skills', branch: 'main', subpath: 'skills/react' });
  assert.equal(parseGithub('mattpocock/skills').repo, 'skills');
  assert.throws(() => parseGithub('https://gitlab.com/a/b'), /GitHub/);
});

test('web: parser DuckDuckGo + html→teks', () => {
  const html = '<a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa&rut=1">Judul <b>A</b></a><a class="result__snippet" href="x">Ringkas &amp; padat</a>';
  assert.deepEqual(parseDuckDuckGo(html), [{ title: 'Judul A', url: 'https://example.com/a', snippet: 'Ringkas & padat' }]);
  assert.equal(htmlToText('<script>x()</script><p>Halo&nbsp;dunia</p><a href="/u">tautan</a>'), 'Halo dunia\ntautan (/u)');
});
test('mcp: terima format Claude Desktop & validasi', () => {
  assert.deepEqual(Object.keys(normalizeInput({ mcpServers: { 'my server': { command: 'npx', args: ['-y', 'x'] }, web: { url: 'http://x/mcp' } } })), ['my_server', 'web']);
  assert.throws(() => normalizeInput({ mcpServers: { a: {} } }), /command/);
});
test('comfy: workflow bawaan memuat prompt dan checkpoint', () => {
  const g = comfyWorkflow({ prompt: 'kucing', checkpoint: 'sdxl.safetensors', width: 512, height: 768 });
  assert.equal(g[6].inputs.text, 'kucing'); assert.equal(g[4].inputs.ckpt_name, 'sdxl.safetensors'); assert.equal(g[5].inputs.height, 768);
});
void path;

test('apps: katalog konsisten (id unik, kategori dikenal, kolom lengkap)', () => {
  const ids = CATALOG.apps.map((a) => a.id);
  assert.equal(new Set(ids).size, ids.length);
  for (const a of CATALOG.apps) {
    assert.ok(CATEGORIES.includes(a.cat), `kategori ${a.cat}`);
    assert.ok(['mcp', 'builtin'].includes(a.kind));
    if (a.kind === 'mcp') {
      assert.ok(a.config.command || a.config.url, a.id);
      const used = JSON.stringify(a.config).match(/\{([A-Z0-9_]+)\}/g) || [];
      for (const k of used.map((x) => x.slice(1, -1))) assert.ok(['NODE', 'CURSOR_SERVER'].includes(k) || a.fields.some((f) => f.key === k), `${a.id}: {${k}} tanpa kolom`);
    }
  }
  assert.ok(!publicCatalog().apps.some((a) => 'config' in a), 'config internal tidak ikut ke klien');
  assert.equal(findApp('cursor').kind, 'mcp');
});
test('apps: buildAppConfig mengisi token, membuang bagian kosong, menolak isian wajib kosong', () => {
  assert.deepEqual(buildAppConfig(findApp('github'), { TOKEN: ' abc ' }), { url: 'https://api.githubcopilot.com/mcp/', headers: { Authorization: 'Bearer abc' } });
  assert.deepEqual(buildAppConfig(findApp('slack'), { TOKEN: 'x', TEAM_ID: 'T1' }).env, { SLACK_BOT_TOKEN: 'x', SLACK_TEAM_ID: 'T1' });
  assert.deepEqual(buildAppConfig(findApp('filesystem'), { FOLDER: 'D:\\Proyek' }).args, ['-y', '@modelcontextprotocol/server-filesystem', 'D:\\Proyek']);
  const cur = buildAppConfig(findApp('cursor'), {}, { command: '/usr/bin/node', env: {} });
  assert.equal(cur.command, '/usr/bin/node'); assert.match(cur.args[0], /cursor\.mjs$/); assert.equal(cur.env, undefined, 'env kosong dibuang');
  assert.equal(buildAppConfig(findApp('cursor'), { CURSOR_COMMAND: 'C:\\c.cmd' }, { command: 'node', env: { ELECTRON_RUN_AS_NODE: '1' } }).env.CURSOR_COMMAND, 'C:\\c.cmd');
  assert.throws(() => buildAppConfig(findApp('github'), {}), /Personal Access Token/);
  assert.throws(() => buildAppConfig(findApp('comfyui'), {}), /Bukan aplikasi MCP/);
});
test('apps: konektor bawaan — rahasia kosong tidak menimpa, isian wajib dicek', () => {
  assert.deepEqual(builtinValues(findApp('anythingllm'), { url: 'http://x', apiKey: '', workspace: 'ws' }), { url: 'http://x', workspace: 'ws' });
  assert.throws(() => builtinValues(findApp('upscayl'), {}), /upscayl-bin/);
});
