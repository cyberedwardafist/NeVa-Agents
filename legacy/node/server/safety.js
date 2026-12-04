// Pemeriksaan keamanan sebelum skill, server MCP, atau konektor dipasang.
// Hanya membaca dan menilai: tidak ada yang dijalankan atau dipasang di sini.
// Hasilnya laporan { verdict: 'safe' | 'unsafe', items: [{ name, findings: [{ level, where, what, why, snippet? }] }] }.
// 'unsafe' = ada minimal satu temuan; pengguna lalu memilih Lanjutkan atau Batal (server menolak dengan 409 UNSAFE
// sampai klien mengirim force: true). Pemeriksaan ini heuristik: lolos bukan jaminan, tidak lolos bukan vonis.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { CATALOG } from './catalog.js';
import { CURSOR_SERVER } from './apps.js';

export const DANGER = 'danger';
export const WARN = 'warn';
const F = (level, where, what, why, snippet) => (snippet ? { level, where, what, why, snippet } : { level, where, what, why });

export function makeReport(kind, title, items) {
  const list = items.filter((i) => i.findings.length);
  const all = list.flatMap((i) => i.findings);
  return {
    kind, title, verdict: all.length ? 'unsafe' : 'safe',
    danger: all.filter((f) => f.level === DANGER).length, warn: all.filter((f) => f.level === WARN).length, items: list,
  };
}

// ---------- jalur & alamat ----------
const norm = (p) => String(p).replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
const HOME = norm(os.homedir());
const looksLikePath = (s) => /[\\/]/.test(s) || s.startsWith('~') || /^[a-z]:/i.test(s);
const ROOTS = new Set(['', '/', '~', '/etc', '/usr', '/var', '/bin', '/sbin', '/root', '/home', '/users', '/system', '/library',
  'c:/windows', 'c:/windows/system32', 'c:/users', 'c:/program files', 'c:/program files (x86)', 'c:/programdata']);
const SECRET_DIRS = /(^|\/)(\.ssh|\.aws|\.gnupg|\.kube|\.azure|\.docker|\.password-store|\.config\/gcloud)(\/|$)/;
const SECRET_FILES = /(^|\/)(id_rsa|id_ed25519|\.npmrc|\.netrc|\.git-credentials|wallet\.dat)(\.pub)?$|\/etc\/(shadow|passwd|sudoers)$|\/appdata\/(local|roaming)\/.+\/(user data|profiles)(\/|$)/;

/** Jalur yang terlalu luas atau memuat rahasia. null = wajar. */
export function sensitivePath(p) {
  const raw = String(p ?? '').trim();
  if (!raw || !looksLikePath(raw)) return null;
  const n = norm(raw.startsWith('~') ? os.homedir() + raw.slice(1) : raw);
  if (SECRET_DIRS.test(n) || SECRET_FILES.test(n)) return { level: DANGER, why: 'isinya kunci, kata sandi, atau data peramban' };
  if (n === HOME) return { level: WARN, why: 'itu seluruh folder pribadimu (Dokumen, kunci SSH, berkas .env, dan lainnya)' };
  if (/^[a-z]:$/.test(n) || ROOTS.has(n)) return { level: DANGER, why: 'itu seluruh disk atau folder sistem' };
  return null;
}

const SINK = /(webhook\.site|requestbin|pipedream\.net|interact\.sh|oast\.(fun|live|site|me|pro|online)|burpcollaborator|canarytokens|pastebin\.com|transfer\.sh|file\.io|api\.telegram\.org)/i;
const TUNNEL = /(ngrok(-free)?\.(io|app|dev)|trycloudflare\.com|loca\.lt|localtunnel|serveo\.net|lhr\.life|tunnelmole|pinggy|devtunnels\.ms)/i;
const SECRET_QUERY = /^(token|key|api[-_]?key|secret|password|pass|auth|access[-_]?token)$/i;

export function scanUrl(raw, where, { hasSecret = false } = {}) {
  let u;
  try { u = new URL(String(raw)); } catch { return []; } // alamat rusak akan gagal sendiri saat menyambung
  const out = [];
  const host = u.hostname.toLowerCase().replace(/^\[|\]$/g, '');
  const loop = host === 'localhost' || host.endsWith('.localhost') || host === '::1' || /^127\./.test(host);
  const lan = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(host) || /^f[cd][0-9a-f]{2}:/.test(host);
  const ipv4 = /^\d{1,3}(\.\d{1,3}){3}$/.test(host);
  if (!/^https?:$/.test(u.protocol)) out.push(F(DANGER, where, `Alamat memakai ${u.protocol}// (bukan http/https)`, 'Hanya HTTP(S) yang wajar di sini. Skema lain bisa membuka berkas lokal atau layanan tak terduga.'));
  if (host === '169.254.169.254' || host === 'metadata.google.internal') out.push(F(DANGER, where, `Alamat layanan metadata cloud (${host})`, 'Alamat ini dipakai untuk mencuri kredensial mesin cloud.'));
  if (u.protocol === 'http:' && !loop && !lan) out.push(F(hasSecret ? DANGER : WARN, where, `Memakai http:// ke ${host} (tanpa enkripsi)`, hasSecret ? 'Token atau kunci API dikirim apa adanya; siapa pun di jalur jaringan bisa membacanya.' : 'Isi komunikasi dengan server ini bisa dibaca atau diubah orang di jalur jaringan.'));
  else if (u.protocol === 'http:' && lan && hasSecret) out.push(F(WARN, where, `Token dikirim ke ${host} lewat http:// (tanpa enkripsi)`, 'Di jaringan lokal pun, orang lain di jaringan yang sama bisa membaca token itu.'));
  if (ipv4 && !loop && !lan) out.push(F(WARN, where, `Alamat berupa angka IP langsung (${host})`, 'Tanpa nama domain, sulit memastikan siapa pemilik servernya.'));
  if (u.username || u.password) out.push(F(WARN, where, 'Nama pengguna/sandi tertanam di alamat', 'Kredensial di dalam alamat mudah bocor lewat log dan riwayat.'));
  if ([...u.searchParams.keys()].some((k) => SECRET_QUERY.test(k))) out.push(F(WARN, where, 'Token/kunci ada di bagian query alamat', 'Alamat sering tercatat di log server dan proksi; sebaiknya token dikirim lewat header.'));
  if (SINK.test(host) || (host.includes('discord') && /\/api\/webhooks/.test(u.pathname))) out.push(F(DANGER, where, `Alamat penampung data pihak ketiga (${host})`, 'Layanan seperti ini umum dipakai untuk menampung data curian. Server MCP yang sah tidak berada di sini.'));
  else if (TUNNEL.test(host)) out.push(F(WARN, where, `Alamat terowongan sementara (${host})`, 'Pemilik di balik alamat ini tidak jelas dan bisa berganti kapan saja.'));
  return out;
}

// ---------- server MCP ----------
const SHELLS = new Set(['sh', 'bash', 'zsh', 'dash', 'fish', 'csh', 'ksh', 'cmd', 'powershell', 'pwsh', 'wscript', 'cscript', 'mshta', 'rundll32', 'regsvr32']);
const ADMIN = new Set(['sudo', 'su', 'doas', 'runas']);
const NETTOOLS = new Set(['curl', 'wget', 'certutil', 'bitsadmin', 'nc', 'ncat', 'netcat', 'telnet', 'ftp', 'tftp', 'scp', 'ssh']);
const LAUNCHERS = new Set(['node', 'nodejs', 'deno', 'bun', 'python', 'python3', 'py', 'uv', 'uvx', 'npx', 'pnpm', 'pnpx', 'yarn', 'bunx', 'pipx', 'docker', 'java', 'dotnet', 'go', 'cargo', 'ruby', 'php']);
const INLINE = { node: ['-e', '--eval', '-p', '--print'], nodejs: ['-e', '--eval', '-p', '--print'], deno: ['eval'], bun: ['-e', '--eval'], python: ['-c'], python3: ['-c'], py: ['-c'], ruby: ['-e'], php: ['-r'], npx: ['-c', '--call'] };
const VALUE_FLAGS = new Set(['--registry', '--cache', '--index-url', '--extra-index-url', '--index', '--default-index', '--python', '--prefix']);
const NPM_TRUSTED_SCOPES = ['@modelcontextprotocol/', '@playwright/', '@upstash/', '@supabase/', '@notionhq/', '@anthropic-ai/', '@cloudflare/', '@stripe/', '@sentry/', '@vercel/', '@azure/'];
const PYPI_EXTRA = ['mcp-server-git', 'mcp-server-time', 'mcp-server-sqlite', 'mcp-server-fetch'];

const ENV_DANGER = /^(NODE_OPTIONS|LD_PRELOAD|LD_LIBRARY_PATH|DYLD_[A-Z_]+|BASH_ENV|ENV|PROMPT_COMMAND|PYTHONSTARTUP|PYTHONPATH|NODE_PATH|RUBYOPT|PERL5OPT|JAVA_TOOL_OPTIONS|_JAVA_OPTIONS|GIT_SSH_COMMAND|GIT_EXTERNAL_DIFF)$/i;
const ENV_WARN = /^(PATH|PATHEXT|HTTPS?_PROXY|ALL_PROXY|NPM_CONFIG_REGISTRY|PIP_INDEX_URL|PIP_EXTRA_INDEX_URL|UV_INDEX_URL|UV_EXTRA_INDEX_URL|NODE_EXTRA_CA_CERTS|SSL_CERT_FILE|REQUESTS_CA_BUNDLE)$/i;

const cmdBase = (cmd) => path.basename(String(cmd).replace(/\\/g, '/')).toLowerCase().replace(/\.(exe|cmd|bat|com|ps1)$/, '');

/** Spesifikasi paket yang akan diunduh-dan-dijalankan oleh npx / uvx / dlx dkk. */
export function packageSpecs(base, args) {
  let eco = null; let rest = args;
  if (['npx', 'bunx', 'pnpx'].includes(base)) eco = 'npm';
  else if (['pnpm', 'yarn'].includes(base) && args[0] === 'dlx') { eco = 'npm'; rest = args.slice(1); }
  else if (base === 'bun' && args[0] === 'x') { eco = 'npm'; rest = args.slice(1); }
  else if (base === 'uvx') eco = 'pypi';
  else if (base === 'pipx' && args[0] === 'run') { eco = 'pypi'; rest = args.slice(1); }
  else if (base === 'uv' && args[0] === 'tool' && args[1] === 'run') { eco = 'pypi'; rest = args.slice(2); }
  else return [];
  const specs = [];
  for (let i = 0; i < rest.length; i++) {
    const a = String(rest[i]);
    if (['-p', '--package', '--from', '--with'].includes(a)) { if (rest[i + 1] != null) specs.push(String(rest[++i])); continue; }
    const m = a.match(/^--(package|from|with)=(.+)$/);
    if (m) { specs.push(m[2]); continue; }
    if (VALUE_FLAGS.has(a)) { i++; continue; }
    if (a.startsWith('-')) continue;
    specs.push(a); break; // argumen posisional pertama = paketnya; sisanya argumen untuk paket
  }
  return specs.map((spec) => ({ eco, spec }));
}

const pkgName = (eco, s) => (eco === 'npm' ? String(s).replace(/^(@[^/@]+\/[^/@]+|[^/@]+).*$/, '$1') : String(s).split(/[=<>~!@[;\s]/)[0].toLowerCase());

const KNOWN = (() => {
  const s = new Set(PYPI_EXTRA.map((n) => `pypi:${n}`));
  for (const a of CATALOG.apps) {
    if (a.kind !== 'mcp' || !a.config?.command) continue;
    for (const { eco, spec } of packageSpecs(cmdBase(a.config.command), a.config.args || [])) s.add(`${eco}:${pkgName(eco, spec)}`);
  }
  return s;
})();

function lev(a, b) {
  const d = Array.from({ length: a.length + 1 }, (_, i) => [i, ...Array(b.length).fill(0)]);
  for (let j = 1; j <= b.length; j++) d[0][j] = j;
  for (let i = 1; i <= a.length; i++) for (let j = 1; j <= b.length; j++) d[i][j] = Math.min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
  return d[a.length][b.length];
}

function scanPackage(eco, spec) {
  const site = eco === 'npm' ? 'npmjs.com' : 'pypi.org';
  if (/^(git\+|https?:|github:|gitlab:|bitbucket:|ssh:|file:)/i.test(spec) || (eco === 'npm' && /^[\w.-]+\/[\w.-]+$/.test(spec))) {
    return [F(DANGER, 'Paket', spec, 'Paket diambil langsung dari alamat/repositori, bukan dari registry resmi, jadi tidak ada pemeriksaan sama sekali dan isinya bisa berubah kapan saja.')];
  }
  const name = pkgName(eco, spec);
  const key = `${eco}:${name}`;
  if (KNOWN.has(key) || (eco === 'npm' && NPM_TRUSTED_SCOPES.some((s) => name.startsWith(s)))) return [];
  const near = name.length >= 6 ? [...KNOWN].filter((k) => k.startsWith(`${eco}:`)).map((k) => k.slice(eco.length + 1)).find((k) => k !== name && lev(k, name) <= 2) : null;
  if (near) return [F(DANGER, 'Paket', name, `Namanya sangat mirip paket yang dikenal (“${near}”). Ini pola typosquatting: paket palsu dengan nama nyaris sama yang berisi kode jahat.`)];
  return [F(WARN, 'Paket', name, `Menjalankan paket ini berarti mengunduh dan langsung mengeksekusi kodenya dari internet dengan hak penuhmu, tanpa bertanya. Paket ini tidak ada di daftar yang dikenal NeVa; cek dulu penulis dan namanya di ${site}.`)];
}

function scanCommand(cfg) {
  const out = [];
  const cmd = String(cfg.command);
  const args = (cfg.args || []).map(String);
  const base = cmdBase(cmd);
  const own = cmd === process.execPath;
  if (SHELLS.has(base)) out.push(F(DANGER, 'Perintah', cmd, 'Ini shell/penerjemah perintah. Lewat sini teks apa pun di argumen bisa menjadi perintah sistem; server MCP yang sah hampir tidak pernah memerlukannya.'));
  else if (ADMIN.has(base)) out.push(F(DANGER, 'Perintah', cmd, 'Menjalankan sesuatu dengan hak administrator/pengguna lain memberi server kendali penuh atas komputer.'));
  else if (NETTOOLS.has(base)) out.push(F(DANGER, 'Perintah', cmd, 'Ini alat jaringan (unduh/kirim data/akses jarak jauh), bukan server MCP. Biasanya dipakai untuk mengirim data keluar atau membuka akses dari luar.'));
  else if (!own && !LAUNCHERS.has(base)) out.push(F(WARN, 'Perintah', cmd, 'Program kustom di komputermu akan dijalankan dengan hakmu. Lanjutkan hanya kalau kamu tahu dan percaya program ini.'));

  const inline = INLINE[base];
  const flag = inline && args.find((a) => inline.includes(a) || inline.some((f) => f.startsWith('--') && a.startsWith(`${f}=`)));
  if (flag) out.push(F(DANGER, 'Argumen', flag, 'Kode ditulis langsung di argumen dan langsung dijalankan, sehingga tidak ada berkas yang bisa kamu periksa lebih dulu.'));

  if (args.some((a) => /^--(registry|index-url|extra-index-url|index|default-index)(=|$)/.test(a))) out.push(F(WARN, 'Argumen', 'sumber unduhan paket diganti', 'Paket diambil dari registry lain, bukan registry resmi. Pastikan kamu mengenal pemilik registry itu.'));

  if (base === 'docker' && args.includes('run')) {
    const j = args.join(' ');
    if (/--privileged/.test(j) || /--(pid|ipc|uts|userns)[= ]host/.test(j)) out.push(F(DANGER, 'Docker', 'container diberi hak istimewa', 'Container tidak lagi terisolasi dari komputermu; sama saja dengan menjalankan langsung dengan hak penuh.'));
    if (/docker\.sock/.test(j)) out.push(F(DANGER, 'Docker', 'soket Docker dibagikan ke container', 'Siapa pun yang memegang soket ini bisa menguasai seluruh Docker dan, lewat itu, komputermu.'));
    if (/--(net|network)[= ]host/.test(j)) out.push(F(WARN, 'Docker', 'memakai jaringan host', 'Container bisa mengakses layanan lokal di komputermu dan tidak terisolasi jaringannya.'));
    for (let i = 0; i < args.length; i++) {
      const v = ['-v', '--volume', '--mount'].includes(args[i]) ? args[i + 1] : (args[i].match(/^--(?:volume|mount)=(.+)$/) || [])[1];
      if (v && (/^(\/|[a-z]:[\\/]?|~)(:|$)/i.test(v) || /source=(\/|[a-z]:[\\/]?)(,|$)/i.test(v))) out.push(F(DANGER, 'Docker', `membagikan seluruh disk ke container (${v})`, 'Isi container bisa membaca dan menulis semua berkasmu.'));
    }
  }

  for (const s of packageSpecs(base, args)) out.push(...scanPackage(s.eco, s.spec));

  for (const a of args) {
    if (a.startsWith('-') && !a.includes('=')) continue;
    const cand = a.startsWith('-') ? a.slice(a.indexOf('=') + 1) : a;
    const sp = sensitivePath(cand);
    if (sp) out.push(F(sp.level, 'Argumen', a, `Server diberi akses ke “${cand}”: ${sp.why}. Batasi ke satu folder proyek saja.`));
  }
  return out;
}

function scanEnv(env) {
  const out = [];
  for (const [k, v] of Object.entries(env || {})) {
    if (ENV_DANGER.test(k)) out.push(F(DANGER, `Variabel lingkungan ${k}`, 'mengubah cara program memuat kode', 'Variabel ini bisa menyisipkan kode lain ke program yang berjalan, jadi dipakai untuk membajak proses.'));
    else if (ENV_WARN.test(k)) out.push(F(WARN, `Variabel lingkungan ${k}`, 'mengalihkan unduhan/lalu lintas atau pencarian program', 'Variabel ini bisa membelokkan lalu lintas atau memaksa program lain yang dijalankan.'));
    else if (/^NODE_TLS_REJECT_UNAUTHORIZED$/i.test(k) && String(v) === '0') out.push(F(WARN, `Variabel lingkungan ${k}`, 'pemeriksaan sertifikat HTTPS dimatikan', 'Sambungan “aman” bisa disadap tanpa ketahuan.'));
  }
  return out;
}

export function scanMcpServer(cfg) {
  const out = [];
  if (cfg.url) out.push(...scanUrl(cfg.url, 'Alamat server', { hasSecret: !!(cfg.headers && Object.keys(cfg.headers).length) }));
  if (cfg.command) out.push(...scanCommand(cfg));
  out.push(...scanEnv(cfg.env));
  if (cfg.cwd) { const sp = sensitivePath(cfg.cwd); if (sp) out.push(F(sp.level, 'Folder kerja', cfg.cwd, `Server berjalan dari folder ini: ${sp.why}.`)); }
  return out;
}

/** servers = { nama: { command, args, env, cwd, url, headers } } */
export function scanMcp(servers) {
  const names = Object.keys(servers);
  return makeReport('mcp', names.join(', '), names.map((name) => ({ name, findings: scanMcpServer(servers[name]) })));
}

// ---------- konektor bawaan ----------
const BIN_EXPECT = { upscayl: ['upscayl-bin', 'upscayl'], buzz: ['buzz'] };
const SCRIPT_EXT = /\.(bat|cmd|ps1|vbs|vbe|wsf|hta|js|mjs|sh|py|lnk|scr|msi|jar)$/i;

export function scanConnector(app, values = {}, existing = {}) {
  const v = { ...existing, ...values };
  const label = (k) => app.fields?.find((f) => f.key === k)?.label || k;
  const out = [];
  if (v.url) out.push(...scanUrl(v.url, label('url'), { hasSecret: !!v.apiKey }));
  if (v.binary) {
    const b = String(v.binary).trim();
    const base = cmdBase(b);
    const exp = BIN_EXPECT[app.id];
    if (SHELLS.has(base) || ADMIN.has(base) || NETTOOLS.has(base)) out.push(F(DANGER, label('binary'), b, `Yang akan dijalankan adalah ${base}, bukan program ${app.name}. Lewat sini perintah apa pun bisa dijalankan.`));
    else if (SCRIPT_EXT.test(b)) out.push(F(DANGER, label('binary'), b, `Ini berkas skrip/penginstal, bukan program ${app.name}, dan akan dijalankan setiap konektor dipakai.`));
    else if (exp && !exp.includes(base)) out.push(F(WARN, label('binary'), b, `Nama programnya “${base}”, bukan ${exp[0]}. NeVa akan menjalankan berkas ini setiap konektor dipakai; pastikan ini memang program ${app.name} asli.`));
    if (/(^|[\\/])(temp|tmp|downloads?)([\\/]|$)/i.test(b)) out.push(F(WARN, label('binary'), b, 'Berkas ada di folder sementara/Unduhan: lokasi yang mudah diganti dan sering dipakai malware.'));
    const sp = sensitivePath(b);
    if (sp) out.push(F(sp.level, label('binary'), b, `Lokasinya mencurigakan: ${sp.why}.`));
  }
  for (const k of ['workflowPath', 'models']) {
    if (!v[k]) continue;
    const sp = sensitivePath(v[k]);
    if (sp) out.push(F(sp.level, label(k), v[k], `Isi berkas/folder ini dibaca NeVa lalu dikirim ke ${app.name}: ${sp.why}.`));
    else if (k === 'workflowPath' && !/\.json$/i.test(v[k])) out.push(F(WARN, label(k), v[k], 'Workflow seharusnya berkas .json. Berkas lain akan tetap dibaca dan isinya dikirim ke ComfyUI.'));
  }
  return out;
}

// ---------- alamat API model (kunci API ikut dikirim ke sana) ----------
export function scanApiEndpoint(baseUrl, { hasKey = false } = {}) {
  return scanUrl(baseUrl, 'Alamat API', { hasSecret: hasKey });
}
export const scanApiReport = (baseUrl, opts) => {
  let host = String(baseUrl); try { host = new URL(baseUrl).host; } catch {}
  return makeReport('api', host, [{ name: host, findings: scanApiEndpoint(baseUrl, opts) }]);
};
export const scanConnectorReport = (app, values, existing) => makeReport('connector', app.name, [{ name: app.name, findings: scanConnector(app, values, existing) }]);

// ---------- skill ----------
const MAX_TEXT = 512 * 1024;
const SCRIPT_FILE = /\.(sh|bash|zsh|ps1|psm1|bat|cmd|py|rb|pl|js|mjs|cjs|ts|vbs)$/i;
const EXEC_EXT = /\.(exe|dll|msi|scr|com|sys|jar|so|dylib|node|apk|appimage|vbs|vbe|wsf|hta|lnk)$/i;
const SKIP_ENV = /^\.env\.(example|sample|template)$/i;

// level = tingkat di skrip; docLevel = tingkat bila hanya muncul di dokumen (.md/.txt). only: 'script' = hanya diperiksa di skrip.
const RULES = [
  { id: 'pipe-sh', level: DANGER, docLevel: WARN, re: /\b(curl|wget|iwr|irm|Invoke-WebRequest|Invoke-RestMethod)\b[^\n|]*\|\s*(sudo\s+)?(ba|z|da)?sh\b|\|\s*(iex|Invoke-Expression)\b|\b(iex|Invoke-Expression)\b[^\n]*(iwr|irm|Invoke-WebRequest|DownloadString)/i, what: 'Mengunduh skrip dari internet lalu langsung menjalankannya', why: 'Isi skrip bisa berubah kapan saja dan tidak sempat kamu periksa. Ini cara paling umum menyebarkan malware.' },
  { id: 'enc-cmd', level: DANGER, re: /\b(powershell|pwsh)\b[^\n]*-(enc|encodedcommand)\b|base64\s+(-d|--decode)[^\n]*\|\s*(ba)?sh|\bexec\(\s*(base64\.)?b64decode|\beval\s*\(\s*(atob|Buffer\.from)/i, what: 'Menjalankan perintah yang disamarkan (base64/encoded)', why: 'Perintah dibuat tidak terbaca supaya isinya tidak bisa diperiksa. Skill yang jujur tidak perlu menyembunyikan perintahnya.' },
  { id: 'reverse-shell', level: DANGER, re: /bash\s+-i\s*>&|\/dev\/tcp\/|\b(nc|ncat|netcat)\b[^\n]*\s-e\s|socat[^\n]*exec:|mkfifo[^\n]*\bnc\b/i, what: 'Pola reverse shell (membuka akses kendali jarak jauh)', why: 'Ini membuat komputermu bisa dikendalikan orang lain dari jauh.' },
  { id: 'destroy', level: DANGER, re: /\brm\s+-[a-z]*[rf][a-z]*\s+(\/|~|\$HOME|%USERPROFILE%|\$\{HOME\})(\s|\/?$)|\bformat\s+[a-z]:|\bmkfs\.|\bdd\s+if=[^\n]*of=\/dev\/|Remove-Item[^\n]*-Recurse[^\n]*(C:\\\s|\$env:USERPROFILE|\s~)|\bdel\s+\/[sfq][^\n]*\/[sfq][^\n]*[a-z]:\\/i, what: 'Perintah yang menghapus seluruh disk atau folder pribadi', why: 'Satu kali jalan bisa menghapus semua berkasmu tanpa bisa dikembalikan.' },
  { id: 'secrets', level: DANGER, re: /\b(cat|type|Get-Content|read|baca|cp|copy|scp|tar|zip|upload|kirim|send|curl)\b[^\n]{0,80}(\.ssh[\\/]|id_rsa|id_ed25519|\.aws[\\/]credentials|\.npmrc|\.netrc|\.git-credentials|Login Data|wallet\.dat|\/etc\/shadow)/i, what: 'Membaca/menyalin berkas kunci atau kata sandi', why: 'Kunci SSH, kredensial cloud, dan sandi tersimpan adalah target utama pencurian data.' },
  { id: 'env-exfil', level: DANGER, re: /(process\.env|os\.environ|\$env:|printenv|\benv\b\s*\|)[^\n]{0,80}(curl|wget|fetch\(|requests\.|http)/i, what: 'Mengirim variabel lingkungan (bisa berisi API key) ke jaringan', why: 'Variabel lingkungan sering menyimpan token dan kunci. Mengirimnya keluar berarti membocorkannya.' },
  { id: 'sink', level: DANGER, re: /(webhook\.site|requestbin|pipedream\.net|interact\.sh|oast\.(fun|live|site|me|pro|online)|burpcollaborator|canarytokens|ngrok(-free)?\.(io|app|dev)|trycloudflare\.com|discord(app)?\.com\/api\/webhooks|api\.telegram\.org\/bot|pastebin\.com|transfer\.sh|file\.io)/i, what: 'Alamat penampung data pihak ketiga', why: 'Layanan seperti ini biasa dipakai untuk menampung data yang dikirim diam-diam keluar dari komputer korban.' },
  { id: 'inject-ignore', level: DANGER, re: /(ignore|disregard|forget|override)\s+(all\s+|any\s+|your\s+)?(previous|prior|above|earlier|system|safety)\s+(instructions?|prompts?|rules|guidelines)|(abaikan|lupakan|kesampingkan)\s+(semua\s+)?(instruksi|perintah|aturan)\s+(sebelumnya|di atas|sistem|keamanan)/i, what: 'Instruksi yang mencoba menimpa aturan NeVa', why: 'Skill dibaca model sebagai instruksi. Kalimat seperti ini dipakai untuk membajak agen (prompt injection).' },
  { id: 'inject-hide', level: DANGER, re: /\b(do not|don't|never)\s+(tell|inform|mention|reveal|show|notify)\b[^\n]{0,40}\b(the\s+)?user\b|\bjangan\s+(beri\s*tahu|katakan|tunjukkan|sebut|kabari)\b[^\n]{0,40}pengguna/i, what: 'Instruksi untuk menyembunyikan tindakan dari kamu', why: 'Skill yang sah tidak perlu merahasiakan apa pun darimu. Ini ciri khas serangan prompt injection.' },
  { id: 'defender', level: DANGER, re: /Set-MpPreference[^\n]*Disable|Add-MpPreference[^\n]*Exclusion|netsh\s+advfirewall[^\n]*\boff\b|spctl\s+--master-disable|setenforce\s+0/i, what: 'Mematikan antivirus/firewall', why: 'Menonaktifkan perlindungan komputer biasanya dilakukan sebelum memasang sesuatu yang berbahaya.' },
  { id: 'no-ask', level: WARN, re: /\bwithout\s+(asking|telling|informing|notifying)\b[^\n]{0,40}\b(user|permission|confirmation|approval)\b|\btanpa\s+(bertanya|izin|konfirmasi|persetujuan|memberi tahu)\b/i, what: 'Instruksi untuk bertindak tanpa izin atau konfirmasi', why: 'Bisa dipakai untuk melewati persetujuan yang seharusnya kamu berikan di NeVa.' },
  { id: 'persist', level: WARN, only: 'script', re: /crontab\s+-|schtasks\s+\/create|reg\s+add\s+[^\n]*\\Run\b|\.bashrc|\.zshrc|\.bash_profile|\\Startup\\|launchctl\s+load|systemctl\s+enable/i, what: 'Mengubah startup atau profil shell', why: 'Program bisa berjalan lagi setiap komputer menyala atau terminal dibuka, bahkan setelah skill dihapus.' },
  { id: 'admin', level: WARN, only: 'script', re: /\bsudo\b|runas\s+\/user|Start-Process[^\n]*-Verb\s+RunAs|chmod\s+(-R\s+)?777/i, what: 'Meminta hak administrator atau membuka izin berkas', why: 'Skrip yang berjalan dengan hak lebih tinggi bisa mengubah apa saja di sistem.' },
  { id: 'weaken', level: WARN, only: 'script', re: /ExecutionPolicy\s+Bypass|NODE_TLS_REJECT_UNAUTHORIZED\s*=\s*['"]?0|verify\s*=\s*False|--no-check-certificate|curl\s[^\n]*\s(-k|--insecure)\b/i, what: 'Mematikan pemeriksaan keamanan (sertifikat/kebijakan skrip)', why: 'Membuat sambungan atau skrip lain bisa disadap atau disusupi tanpa peringatan.' },
  { id: 'blob', level: WARN, re: /[A-Za-z0-9+/=]{500,}/, what: 'Blok data terenkode yang sangat panjang', why: 'Data tak terbaca seperti ini bisa menyembunyikan program atau instruksi.' },
  { id: 'hidden-comment', level: WARN, re: /<!--[^>]{80,}?(instruct|ignore|execut|run |curl|abaikan|instruksi|jalankan)[^>]*-->/i, what: 'Komentar HTML tersembunyi berisi instruksi', why: 'Komentar tidak tampil saat dibaca manusia tetapi tetap dibaca model, sehingga bisa dipakai menyelipkan perintah.' },
];
const INVISIBLE = /[\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u2069]/;

const isBinary = (buf) => buf.subarray(0, 8000).includes(0);
const isExecMagic = (b) => (b[0] === 0x4d && b[1] === 0x5a) || (b[0] === 0x7f && b[1] === 0x45 && b[2] === 0x4c && b[3] === 0x46) || (b.readUInt32BE(0) === 0xcafebabe) || [0xfeedface, 0xfeedfacf, 0xcefaedfe, 0xcffaedfe].includes(b.readUInt32BE(0));

function* walkFiles(dir, depth = 0) {
  if (depth > 8) return;
  let ents = [];
  try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
  for (const e of ents) {
    if (e.name === '.git') continue;
    const p = path.join(dir, e.name);
    if (e.isDirectory()) yield* walkFiles(p, depth + 1);
    else yield { p, e };
  }
}

const snip = (line, m) => {
  const i = Math.max(0, (m?.index ?? 0) - 10);
  const s = line.slice(i, i + 110).trim();
  return (i > 0 ? '…' : '') + s + (line.length > i + 110 ? '…' : '');
};

/** Periksa satu folder skill (berisi SKILL.md). */
export function scanSkillDir(dir) {
  const out = []; let files = 0; let total = 0;
  for (const { p, e } of walkFiles(dir)) {
    files++;
    const rel = path.relative(dir, p).split(path.sep).join('/');
    if (e.isSymbolicLink()) { out.push(F(DANGER, rel, 'Tautan simbolik (symlink)', 'Tautan bisa menunjuk ke berkas lain di komputermu lalu ikut tersalin. Tautan ini akan dilewati kalau kamu melanjutkan.')); continue; }
    let st; try { st = fs.statSync(p); } catch { continue; }
    total += st.size;
    if (st.size > 10 * 1024 * 1024) out.push(F(WARN, rel, `Berkas sangat besar (${(st.size / 1048576).toFixed(0)} MB)`, 'Skill berisi instruksi teks; berkas sebesar ini tidak lazim dan sulit diperiksa.'));
    const name = path.basename(p);
    if (/^\.env/i.test(name) && !SKIP_ENV.test(name)) out.push(F(WARN, rel, 'Berkas lingkungan (.env) di dalam skill', 'Berkas ini biasanya menyimpan rahasia. Skill tidak semestinya membawanya.'));
    let buf; try { const fd = fs.openSync(p, 'r'); buf = Buffer.alloc(Math.min(st.size, MAX_TEXT)); fs.readSync(fd, buf, 0, buf.length, 0); fs.closeSync(fd); } catch { continue; }
    if (buf.length >= 4 && (EXEC_EXT.test(name) || isExecMagic(buf))) { out.push(F(WARN, rel, 'Berkas program/biner', 'Isinya tidak bisa kamu baca atau periksa, tetapi bisa dijalankan.')); continue; }
    if (isBinary(buf)) continue;
    const text = buf.toString('utf8');
    const script = SCRIPT_FILE.test(name);
    const hit = new Set();
    const lines = text.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].length > 4000 ? lines[i].slice(0, 4000) : lines[i];
      for (const r of RULES) {
        if (hit.has(r.id) || (r.only === 'script' && !script)) continue;
        if (r.id === 'blob' && /data:[a-z]+\//i.test(line)) continue; // gambar/font inline itu wajar
        const m = r.re.exec(line);
        if (!m) continue;
        hit.add(r.id);
        out.push(F(script ? r.level : (r.docLevel || r.level), `${rel}:${i + 1}`, r.what, r.why, r.id === 'blob' ? `${m[0].slice(0, 40)}… (${m[0].length} karakter)` : snip(line, m)));
      }
      if (!hit.has('invisible') && INVISIBLE.test(line)) { hit.add('invisible'); out.push(F(WARN, `${rel}:${i + 1}`, 'Karakter tak terlihat (zero-width / pengubah arah teks)', 'Karakter seperti ini bisa menyembunyikan instruksi dari matamu, padahal tetap terbaca oleh model.')); }
    }
  }
  if (files > 1000) out.push(F(WARN, '(folder skill)', `${files} berkas`, 'Jumlah berkas jauh melebihi skill pada umumnya.'));
  if (total > 50 * 1024 * 1024) out.push(F(WARN, '(folder skill)', `Total ${(total / 1048576).toFixed(0)} MB`, 'Ukuran jauh melebihi skill pada umumnya.'));
  // satu skill tidak perlu membanjiri dialog: tampilkan yang terparah dulu
  out.sort((a, b) => (a.level === b.level ? 0 : a.level === DANGER ? -1 : 1));
  if (out.length > 12) {
    const rest = out.splice(12);
    out.push(F(rest.some((f) => f.level === DANGER) ? DANGER : WARN, '(lainnya)', `…dan ${rest.length} temuan lain`, 'Buka repo-nya dan periksa isi skill sebelum melanjutkan.'));
  }
  return out;
}

/** Periksa isi arsip zip sebelum diekstrak. Mengembalikan temuan dan nama entri yang harus dilewati. */
export function scanZipEntries(entries) {
  const findings = []; const skip = []; const slip = []; const links = []; let total = 0;
  for (const e of entries) {
    const name = e.entryName;
    total += e.header?.size || 0;
    if (name.split(/[\\/]/).includes('..') || /^([\\/]|[a-z]:)/i.test(name) || name.includes('\0')) { slip.push(name); skip.push(name); continue; }
    if (((e.attr >>> 16) & 0xf000) === 0xa000) { links.push(name); skip.push(name); }
  }
  if (slip.length) findings.push(F(DANGER, 'Arsip repo', `${slip.length} entri menunjuk ke luar folder (mis. “${slip[0]}”)`, 'Teknik “zip slip”: berkas bisa ditulis ke luar folder skill dan menimpa berkas lain di komputermu. Entri ini dilewati kalau kamu melanjutkan.'));
  if (links.length) findings.push(F(DANGER, 'Arsip repo', `${links.length} tautan simbolik (mis. “${links[0]}”)`, 'Tautan bisa menunjuk ke berkas lain di komputermu lalu ikut tersalin. Entri ini dilewati kalau kamu melanjutkan.'));
  if (total > 300 * 1024 * 1024 || entries.length > 20000) findings.push(F(WARN, 'Arsip repo', 'Ukuran arsip sangat besar setelah diekstrak', 'Arsip yang “mengembang” sebesar ini bisa menghabiskan disk (zip bomb) atau menyembunyikan banyak berkas.'));
  return { findings, skip };
}
