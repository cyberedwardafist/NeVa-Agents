#!/usr/bin/env python3
"""Pemindai statis repo untuk NeVa (dijalankan DI DALAM neva-box, hanya membaca; tidak mengeksekusi apa pun dari repo).
Pemakaian: python3 - <folder>   (skrip dikirim lewat stdin)
Keluaran: satu JSON { findings: [...], info: {...} }. Heuristik: lolos bukan jaminan aman, tidak lolos bukan vonis."""
import json, os, re, sys

ROOT = os.path.abspath(sys.argv[1])
MAX_FILES = 6000
MAX_BYTES = 2_000_000
SKIP_DIRS = {".git", "node_modules", "__pycache__", ".venv", "venv", "dist", "build", "target", ".next", ".cache"}
TEXT_EXT = {".py", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".sh", ".bash", ".zsh", ".ps1", ".bat", ".cmd", ".rb", ".pl", ".php",
            ".go", ".rs", ".java", ".kt", ".c", ".h", ".cpp", ".cs", ".lua", ".toml", ".yml", ".yaml", ".json", ".cfg", ".ini", ".txt",
            ".md", ".html", ".htm", ".mk", ".gradle", ""}
SPECIAL = {"Makefile", "Dockerfile", "makefile", "setup.py", "setup.cfg", "pyproject.toml", "package.json", "docker-compose.yml"}

findings = []
seen = set()


def add(level, rel, line, what, why, snippet=None):
    key = (level, rel, what)
    if key in seen:
        return
    seen.add(key)
    f = {"level": level, "where": f"{rel}:{line}" if line else rel, "file": rel, "what": what, "why": why}
    if snippet:
        f["snippet"] = snippet.strip()[:240]
    findings.append(f)


# (regex, level, what, why) — dicari per baris pada berkas teks
RULES = [
    (r"(curl|wget)\b[^|\n]*\|\s*(sudo\s+)?(ba|z|da)?sh\b", "danger", "Mengunduh lalu langsung menjalankan skrip dari internet",
     "Isi skrip yang diunduh tidak bisa diperiksa dulu dan bisa berubah kapan saja."),
    (r"(iwr|Invoke-WebRequest|irm|Invoke-RestMethod)\b[^|\n]*\|\s*(iex|Invoke-Expression)", "danger", "Mengunduh lalu langsung menjalankan skrip PowerShell",
     "Isi yang diunduh dieksekusi tanpa diperiksa."),
    (r"/dev/tcp/|\bnc(at)?\s+(-\w+\s+)*-e\s|bash\s+-i\s*>&|\bmkfifo\b[^\n]*\bnc\b|socket\.socket\([^\n]*\)[\s\S]{0,200}dup2", "danger", "Pola reverse shell",
     "Membuka akses jarak jauh ke mesin ini untuk pihak lain."),
    (r"(exec|eval)\s*\(\s*(base64\.b64decode|codecs\.decode|zlib\.decompress|bytes\.fromhex|atob|Buffer\.from\([^)]*base64)", "danger", "Menjalankan kode yang disamarkan (base64/zlib)",
     "Kode yang disembunyikan biasanya dipakai agar isi sebenarnya tidak terbaca."),
    (r"marshal\.loads|pickle\.loads\s*\(\s*(base64|requests)", "warn", "Memuat objek biner yang dapat mengeksekusi kode",
     "Data dari luar yang di-deserialize bisa menjalankan kode saat dimuat."),
    (r"xmrig|stratum\+tcp|cryptonight|minexmr|nanopool|monero\s*wallet", "danger", "Tanda penambang kripto",
     "Memakai CPU/GPU kamu secara diam-diam untuk menambang."),
    (r"\brm\s+-[a-z]*r[a-z]*f?[a-z]*\s+(/|~|\$HOME)(\s|$|\*)|\bmkfs(\.\w+)?\b|\bdd\s+if=[^\n]*of=/dev/|:\(\)\s*\{\s*:\|:&\s*\}", "danger", "Perintah yang menghapus atau merusak disk",
     "Bisa menghapus data atau merusak sistem berkas."),
    (r"discord(app)?\.com/api/webhooks|api\.telegram\.org/bot|pastebin\.com/raw|transfer\.sh|\.ngrok(-free)?\.(io|app)|webhook\.site", "warn", "Mengirim atau mengambil data lewat layanan pihak ketiga",
     "Sering dipakai untuk mengirim data keluar atau menerima perintah."),
    (r"\.ssh/(id_|authorized)|\.aws/credentials|\.config/gcloud|Login Data|Local State|\bCookies\b[^\n]*sqlite|wallet\.dat|\.kube/config|\.npmrc|\.git-credentials", "warn", "Membaca berkas kredensial",
     "Kunci, sesi browser, atau dompet bisa dicuri bila dikirim keluar."),
    (r"os\.environ\b[^\n]*(requests|urllib|http)|(requests|urllib|http)[^\n]*os\.environ", "warn", "Mengirim variabel lingkungan lewat jaringan",
     "Variabel lingkungan sering berisi token dan kunci."),
    (r"\bsudo\b|\bsu\s+-c\b|chmod\s+(-R\s+)?[0-7]*777|setcap\b", "warn", "Meminta hak istimewa atau membuka izin berkas",
     "Naik hak akses; di dalam neva-box dampaknya terbatas pada ruang kerja."),
    (r"crontab\b|/etc/cron|systemctl\s+enable|\.bashrc|\.profile|rc\.local|schtasks|HKEY_.*\\Run", "warn", "Memasang diri agar jalan otomatis",
     "Tahan lama (persistence) di sistem."),
]
RULES = [(re.compile(p, re.I), lv, w, y) for p, lv, w, y in RULES]

HOOK_KEYS = ("preinstall", "install", "postinstall", "prepare", "prepublish", "preprepare", "postprepare")
manifests = []
exe_files = []
n_files = 0
total = 0
readme = ""
langs = {}

for dp, dns, fns in os.walk(ROOT):
    dns[:] = [d for d in dns if d not in SKIP_DIRS]
    for fn in fns:
        n_files += 1
        if n_files > MAX_FILES:
            break
        p = os.path.join(dp, fn)
        rel = os.path.relpath(p, ROOT)
        try:
            if os.path.islink(p):
                tgt = os.path.realpath(p)
                if not tgt.startswith(ROOT):
                    add("warn", rel, 0, "Tautan simbolik menunjuk ke luar repo", f"Menunjuk ke {tgt}.")
                continue
            sz = os.path.getsize(p)
        except OSError:
            continue
        total += sz
        ext = os.path.splitext(fn)[1].lower()
        langs[ext or fn] = langs.get(ext or fn, 0) + 1
        try:
            with open(p, "rb") as fh:
                head = fh.read(4)
        except OSError:
            continue
        if head[:2] == b"MZ" or head[:4] == b"\x7fELF" or head[:4] in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"):
            exe_files.append(rel)
            add("warn", rel, 0, "Berkas program biner di dalam repo", "Biner tidak bisa dibaca sebagai kode sumber; asal dan isinya tidak bisa dipastikan.")
            continue
        if ext in (".exe", ".dll", ".so", ".dylib", ".msi", ".scr", ".jar", ".apk") and head:
            add("warn", rel, 0, f"Berkas {ext} di dalam repo", "Berkas jadi yang tidak bisa diperiksa isinya.")
            continue
        if fn in ("README.md", "README", "readme.md", "README.rst") and not readme and dp == ROOT:
            try:
                readme = open(p, "r", errors="replace").read(1800)
            except OSError:
                pass
        if fn in ("package.json", "requirements.txt", "pyproject.toml", "setup.py", "Cargo.toml", "go.mod", "Makefile", "Dockerfile",
                  "docker-compose.yml", "composer.json", "Gemfile", "pom.xml", "build.gradle") and dp == ROOT:
            manifests.append(fn)
        if sz > MAX_BYTES or (ext not in TEXT_EXT and fn not in SPECIAL):
            continue
        try:
            text = open(p, "r", errors="replace").read()
        except OSError:
            continue

        if fn == "package.json" and dp == ROOT:
            try:
                scripts = json.loads(text).get("scripts", {}) or {}
                for k in HOOK_KEYS:
                    if k in scripts:
                        add("warn", rel, 0, f"npm menjalankan skrip otomatis saat install ({k})", "Skrip ini jalan sendiri begitu `npm install`.", f'"{k}": "{scripts[k]}"')
            except Exception:
                pass
        if fn == "setup.py":
            for m in re.finditer(r"os\.system|subprocess\.|urllib|requests\.|exec\(|eval\(", text):
                add("warn", rel, text[: m.start()].count("\n") + 1, "setup.py menjalankan perintah atau mengakses jaringan saat dipasang", "Kode ini jalan otomatis ketika `pip install`.", text[m.start(): m.start() + 120])
                break
        if fn.lower().startswith("docker") or fn == "docker-compose.yml":
            if re.search(r"privileged:\s*true|--privileged|network_mode:\s*host|/var/run/docker\.sock", text):
                add("warn", rel, 0, "Container meminta hak istimewa/akses host", "Memberi container akses luas ke mesin penampung.")

        # blob base64 panjang (kemungkinan muatan tersembunyi)
        m = re.search(r"[A-Za-z0-9+/]{2000,}={0,2}", text)
        if m and ext not in (".md", ".txt", ".json", ".svg", ".html", ".htm"):
            add("warn", rel, text[: m.start()].count("\n") + 1, "Blob teks sangat panjang (kemungkinan data tersembunyi)", "Muatan yang disamarkan sering ditaruh di string panjang.")

        for i, line in enumerate(text.split("\n"), 1):
            if len(line) > 4000:
                line = line[:4000]
            for rx, lv, what, why in RULES:
                if rx.search(line):
                    if ext == ".md" and lv == "warn":
                        continue
                    # dokumentasi yang hanya menyebut perintah (README) diturunkan satu tingkat
                    lvl = "warn" if (ext in (".md", ".txt", ".rst") and lv == "danger") else lv
                    add(lvl, rel, i, what, why, line)
    if n_files > MAX_FILES:
        add("warn", ".", 0, f"Repo sangat besar (> {MAX_FILES} berkas, sebagian tidak diperiksa)", "Pemindaian tidak mencakup semua berkas.")
        break

if total > 300 * 1024 * 1024:
    add("warn", ".", 0, "Ukuran repo lebih dari 300 MB", "Besar dan lama dipasang; periksa apakah ada berkas tak terduga.")

stack = []
if "package.json" in manifests: stack.append("node")
if any(m in manifests for m in ("requirements.txt", "pyproject.toml", "setup.py")): stack.append("python")
if "Cargo.toml" in manifests: stack.append("rust")
if "go.mod" in manifests: stack.append("go")
if "composer.json" in manifests: stack.append("php")
if "Dockerfile" in manifests or "docker-compose.yml" in manifests: stack.append("docker")

print(json.dumps({"findings": findings, "info": {"files": n_files, "bytes": total, "manifests": manifests, "stack": stack,
                                                 "readme": readme, "binaries": exe_files[:20]}}))
