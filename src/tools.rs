//! Tools bawaan agen (port dari `server/tools/{fs,shell,web,misc}.js`).
//! Tools komputer (`ui`) ada di `computer.rs`; tool MCP dimuat dinamis oleh `agent.rs`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;

use crate::chatstream::wait_abort;
use crate::hf::{pct_decode, pct_encode};
use crate::home::{resolve, s};
use crate::runs::Run;

const MAX_READ: usize = 200_000;
const MAX_OUT: usize = 20_000;
const SKIP: [&str; 12] = ["node_modules", ".git", ".next", "dist", "build", "__pycache__", ".venv", "venv", "target", ".cache", ".svn", ".hg"];
const UA: &str = "Mozilla/5.0 (compatible; NeVaAgents/2.0)";

pub struct ToolDef {
    pub name: &'static str,
    /// read | write | exec | net | meta
    pub risk: &'static str,
    pub description: String,
    pub schema: Value,
}

pub struct ToolCtx {
    pub cwd: PathBuf,
    pub abort: watch::Receiver<bool>,
    pub run: Arc<Run>,
    pub call_id: String,
    pub memory_dir: Option<PathBuf>,
    pub logs_dir: Option<PathBuf>,
    pub vault_dir: Option<PathBuf>,
    pub skills_dir: Option<PathBuf>,
    /// Folder tangkapan layar (`shots`).
    pub shots_dir: Option<PathBuf>,
    /// Berkas gambar yang dihasilkan tool pada panggilan ini; ditampilkan UI lewat `result.images` (seperti `images` di Node).
    pub images: Vec<String>,
}

pub struct ToolOut {
    pub text: String,
    pub is_error: bool,
    pub tasks: Option<Value>,
}

fn ok(text: impl Into<String>) -> Result<ToolOut, String> {
    Ok(ToolOut { text: text.into(), is_error: false, tasks: None })
}

pub fn definitions() -> Vec<ToolDef> {
    let shell_desc = if cfg!(windows) {
        "PowerShell secara bawaan; shell: \"cmd\" atau \"bash\" bisa dipilih"
    } else {
        "bash"
    };
    let mut v = vec![
        ToolDef {
            name: "update_tasks",
            risk: "meta",
            description: "Perbarui daftar tugas yang terlihat pengguna untuk pekerjaan multi-langkah. Kirim SELURUH daftar tiap kali. status: pending | in_progress | completed. Satu saja yang in_progress.".into(),
            schema: json!({ "type": "object", "properties": { "tasks": { "type": "array", "items": { "type": "object", "properties": { "text": { "type": "string" }, "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] } }, "required": ["text", "status"] } } }, "required": ["tasks"] }),
        },
        ToolDef {
            name: "present_files",
            risk: "meta",
            description: "Serahkan berkas hasil kerja ke pengguna: muncul kartu unduh di chat. Panggil setelah berkas selesai dibuat dan diuji (dokumen, laporan, gambar, zip proyek). Berkas atau folder harus ada di folder kerja. Kartu membuka panel samping untuk memeriksa hasil (isi Office, daftar isi zip/folder, kode, gambar). Folder boleh diserahkan langsung.".into(),
            schema: json!({ "type": "object", "properties": { "paths": { "type": "array", "items": { "type": "string" }, "description": "path berkas yang diserahkan (maks. 20)" } }, "required": ["paths"] }),
        },
        ToolDef {
            name: "memory_save",
            risk: "meta",
            description: "Simpan fakta/preferensi pengguna yang tahan lama ke memori bersama (berlaku di semua percakapan). Satu baris ringkas per fakta. Jangan simpan rahasia/kata sandi.".into(),
            schema: json!({ "type": "object", "properties": { "topic": { "type": "string", "description": "mis. profil, preferensi, proyek-x" }, "note": { "type": "string" } }, "required": ["note"] }),
        },
        ToolDef {
            name: "memory_read",
            risk: "meta",
            description: "Baca memori bersama. Tanpa topic = daftar semua topik.".into(),
            schema: json!({ "type": "object", "properties": { "topic": { "type": "string" } } }),
        },
        ToolDef {
            name: "use_skill",
            risk: "meta",
            description: "Muat petunjuk lengkap sebuah skill terpasang. Panggil SEBELUM mengerjakan tugas yang cocok dengan deskripsi skill, lalu ikuti isinya. Berkas pendukung dibaca dengan read_file.".into(),
            schema: json!({ "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] }),
        },
        ToolDef {
            name: "note_save",
            risk: "meta",
            description: "Simpan pengetahuan tahan-lama sebagai catatan di vault Obsidian (folder Pengetahuan). Tulis isi yang berdiri sendiri (fakta, keputusan, cara kerja, ringkasan riset), bukan obrolan. Sebut konsep terkait dengan [[Nama Catatan]] di isi atau lewat links. Beda dengan memory_save: ini untuk pengetahuan/topik; memory_save untuk fakta tentang pengguna.".into(),
            schema: json!({ "type": "object", "properties": { "title": { "type": "string" }, "content": { "type": "string", "description": "Isi Markdown" }, "links": { "type": "array", "items": { "type": "string" } }, "tags": { "type": "array", "items": { "type": "string" } }, "append": { "type": "boolean" } }, "required": ["title", "content"] }),
        },
        ToolDef {
            name: "note_search",
            risk: "meta",
            description: "Cari di seluruh vault Obsidian (percakapan lama, memori, sumber web, berkas, pengetahuan) untuk mengingat apa yang sudah dibahas sebelum menjawab dari nol. Hasil berisi path catatan; baca isinya dengan read_file.".into(),
            schema: json!({ "type": "object", "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } }, "required": ["query"] }),
        },
        ToolDef {
            name: "graph_query",
            risk: "meta",
            description: "Jelajahi graf pengetahuan: nama konsep/catatan → catatan yang terhubung lewat tautan [[wiki]].".into(),
            schema: json!({ "type": "object", "properties": { "question": { "type": "string" } }, "required": ["question"] }),
        },
        ToolDef {
            name: "read_file",
            risk: "read",
            description: "Baca berkas teks. Beri offset/limit (nomor baris) untuk berkas besar. Hasil diberi nomor baris.".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "offset": { "type": "integer", "description": "baris mulai (1)" }, "limit": { "type": "integer", "description": "jumlah baris (maks 2000)" } }, "required": ["path"] }),
        },
        ToolDef {
            name: "write_file",
            risk: "write",
            description: "Tulis (timpa) berkas. Folder induk dibuat otomatis. Untuk perubahan kecil pakai edit_file.".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "content": { "type": "string" } }, "required": ["path", "content"] }),
        },
        ToolDef {
            name: "get_weather",
            risk: "net",
            description: "Cuaca terkini dan prakiraan 5 hari untuk sebuah tempat (Open-Meteo, tanpa kunci API). Hasilnya berisi blok ```weather: tampilkan blok itu apa adanya di jawaban agar muncul sebagai kartu cuaca.".into(),
            schema: json!({ "type": "object", "properties": { "place": { "type": "string", "description": "nama kota/tempat" } }, "required": ["place"] }),
        },
        ToolDef {
            name: "create_office",
            risk: "write",
            description: "Buat berkas Word, Excel, PowerPoint, atau PDF sesuai akhiran path. .docx dan .pdf: isi content (# judul, ## subjudul, - butir, **tebal**, *miring*, tabel | a | b |; PDF memakai Edge/Chrome bila ada, sehingga tabel dan huruf non-Latin tampil). .xlsx: isi sheets (baris pertama menjadi judul kolom; teks berawalan = menjadi rumus). .pptx: isi slides, color opsional (hex 6 digit). Setelah itu tampilkan dengan present_files.".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "content": { "type": "string" }, "sheets": { "type": "array", "items": { "type": "object", "properties": { "name": { "type": "string" }, "rows": { "type": "array", "items": { "type": "array" } } } } }, "color": { "type": "string" }, "slides": { "type": "array", "items": { "type": "object", "properties": { "title": { "type": "string" }, "bullets": { "type": "array", "items": { "type": "string" } } } } } }, "required": ["path"] }),
        },
        ToolDef {
            name: "edit_file",
            risk: "write",
            description: "Ganti teks persis di berkas. old_string harus unik kecuali replace_all=true.".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "old_string": { "type": "string" }, "new_string": { "type": "string" }, "replace_all": { "type": "boolean" } }, "required": ["path", "old_string", "new_string"] }),
        },
        ToolDef {
            name: "list_dir",
            risk: "read",
            description: "Daftar isi folder (folder diberi akhiran /). recursive=true untuk pohon (maks 3 tingkat).".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "recursive": { "type": "boolean" } } }),
        },
        ToolDef {
            name: "search_files",
            risk: "read",
            description: "Cari teks (regex) di dalam berkas pada sebuah folder. Abaikan node_modules/.git. Opsional filter nama dengan `glob` sederhana seperti *.rs.".into(),
            schema: json!({ "type": "object", "properties": { "pattern": { "type": "string" }, "path": { "type": "string" }, "glob": { "type": "string" }, "ignore_case": { "type": "boolean" } }, "required": ["pattern"] }),
        },
        ToolDef {
            name: "run_command",
            risk: "exec",
            description: format!("Jalankan perintah shell di komputer pengguna ({shell_desc}). Beri timeout_s untuk perintah lama. background=true untuk server/proses yang tidak selesai (mengembalikan PID + berkas log). Bila laptop pembantu terhubung, perintah dijalankan di sana; isi on=\"local\" bila harus di laptop ini."),
            schema: json!({ "type": "object", "properties": { "command": { "type": "string" }, "cwd": { "type": "string" }, "shell": { "type": "string", "enum": ["powershell", "cmd", "bash", "sh"] }, "timeout_s": { "type": "integer" }, "background": { "type": "boolean" }, "on": { "type": "string", "enum": ["local"] } }, "required": ["command"] }),
        },
        ToolDef {
            name: "web_search",
            risk: "net",
            description: "Cari di web (DuckDuckGo). Mengembalikan judul, URL, ringkasan. Lanjutkan dengan web_fetch untuk membaca halaman.".into(),
            schema: json!({ "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] }),
        },
        ToolDef {
            name: "web_fetch",
            risk: "net",
            description: "Ambil halaman web dan ubah jadi teks. Untuk API JSON, teks dikembalikan apa adanya.".into(),
            schema: json!({ "type": "object", "properties": { "url": { "type": "string" }, "max_chars": { "type": "integer" } }, "required": ["url"] }),
        },
    ];
    v.extend(crate::computer::tools());
    v
}

/// Format `tools` untuk API OpenAI-compatible.
pub fn specs(defs: &[ToolDef]) -> Value {
    Value::Array(
        defs.iter()
            .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } }))
            .collect(),
    )
}

pub fn describe(name: &str, a: &Value) -> Option<String> {
    match name {
        "write_file" => Some(format!("Tulis {} ({} karakter)", a["path"].as_str().unwrap_or(""), a["content"].as_str().map(|c| c.chars().count()).unwrap_or(0))),
        "sdcpp_generate" => Some(format!("Buat {} dengan model lokal", if a["kind"].as_str() == Some("video") { "video" } else { "gambar" })),
        "get_weather" => Some(format!("Cuaca {}", a["place"].as_str().unwrap_or(""))),
        "create_office" => Some(format!("Buat {}", a["path"].as_str().unwrap_or(""))),
        "edit_file" => Some(format!("Ubah {}", a["path"].as_str().unwrap_or(""))),
        "run_command" => a["command"].as_str().map(String::from),
        "suggest_skills" => Some(format!("Saran skill: {}", a["names"].as_array().map(|n| n.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default())),
        _ => crate::computer::describe(name, a).or_else(|| crate::connectors::describe(name, a)).or_else(|| crate::wslbox::describe(name, a)),
    }
}

pub fn resolve_in(cwd: &Path, p: &str) -> PathBuf {
    let p = p.trim();
    let p = if p.is_empty() { "." } else { p };
    let expanded = if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        let home = dirs::home_dir().unwrap_or_default();
        home.join(p.trim_start_matches('~').trim_start_matches(['/', '\\']))
    } else {
        PathBuf::from(p)
    };
    resolve(cwd.join(expanded))
}

/// Path yang disentuh sebuah tool (untuk pemeriksaan izin).
pub fn paths(name: &str, a: &Value, cwd: &Path) -> Vec<PathBuf> {
    match name {
        "read_file" | "write_file" | "edit_file" | "create_office" => vec![resolve_in(cwd, a["path"].as_str().unwrap_or(""))],
        "list_dir" | "search_files" => vec![resolve_in(cwd, a["path"].as_str().unwrap_or("."))],
        _ => vec![],
    }
}

fn tail(t: &str, n: usize) -> String {
    let count = t.chars().count();
    if count > n {
        let skip = count - n;
        format!("… ({skip} karakter awal dipotong)\n{}", t.chars().skip(skip).collect::<String>())
    } else {
        t.to_string()
    }
}

pub async fn run(name: &str, a: &Value, ctx: &mut ToolCtx) -> Result<ToolOut, String> {
    match name {
        "read_file" => read_file(a, ctx).await,
        "write_file" => write_file(a, ctx).await,
        "edit_file" => edit_file(a, ctx).await,
        "create_office" => create_office(a, ctx).await,
        "get_weather" => get_weather(a).await,
        "list_dir" => list_dir(a, ctx).await,
        "search_files" => search_files(a, ctx).await,
        "run_command" => run_command(a, ctx).await,
        "web_search" => web_search(a).await,
        "web_fetch" => web_fetch(a).await,
        "update_tasks" => update_tasks(a),
        "memory_save" => memory_save(a, ctx),
        "memory_read" => memory_read(a, ctx),
        "use_skill" => use_skill(a, ctx),
        "note_save" => note_save(a, ctx),
        "note_search" => note_search(a, ctx),
        "graph_query" => graph_query(a, ctx),
        n if crate::computer::is_computer_tool(n) => crate::computer::run(n, a, ctx).await,
        other => Err(format!("Tool \"{other}\" tidak ada.")),
    }
}

// ---------------------------------------------------------------- berkas

async fn read_file(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let f = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or(""));
    let md = tokio::fs::metadata(&f).await.map_err(|e| format!("{}: {e}", f.display()))?;
    if md.is_dir() {
        return Err("Ini folder, gunakan list_dir.".into());
    }
    let buf = tokio::fs::read(&f).await.map_err(|e| e.to_string())?;
    if buf.iter().take(4096).any(|&b| b == 0) {
        return ok(format!("(berkas biner, {} byte — tidak ditampilkan)", md.len()));
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let start = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let lim = (a["limit"].as_u64().unwrap_or(2000) as usize).clamp(1, 2000);
    let end = (start - 1 + lim).min(lines.len());
    let mut out = if start - 1 < lines.len() {
        lines[start - 1..end].iter().enumerate().map(|(i, l)| format!("{:>5}  {l}", start + i)).collect::<Vec<_>>().join("\n")
    } else {
        String::new()
    };
    if out.chars().count() > MAX_READ {
        out = out.chars().take(MAX_READ).collect::<String>() + "\n… (dipotong)";
    }
    let more = if end < lines.len() { format!("\n… masih ada {} baris lagi (pakai offset).", lines.len() - end) } else { String::new() };
    ok(format!("{out}{more}"))
}

async fn write_file(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let f = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or(""));
    let content = a["content"].as_str().unwrap_or("");
    let existed = f.exists();
    if let Some(p) = f.parent() {
        tokio::fs::create_dir_all(p).await.map_err(|e| e.to_string())?;
    }
    tokio::fs::write(&f, content).await.map_err(|e| format!("{}: {e}", f.display()))?;
    ok(format!("{} {} ({} karakter)", if existed { "Menimpa" } else { "Membuat" }, f.display(), content.chars().count()))
}

async fn create_office(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let f = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or(""));
    if f.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) {
        if let Some(p) = f.parent() {
            tokio::fs::create_dir_all(p).await.map_err(|e| e.to_string())?;
        }
        if crate::office::pdf_via_browser(&f, a["content"].as_str().unwrap_or("")).await.is_ok() {
            return ok(format!("Membuat {} (PDF penuh: tabel dan huruf apa pun didukung)", f.display()));
        }
    }
    let data = crate::office::build(&f.to_string_lossy(), a)?;
    if let Some(p) = f.parent() {
        tokio::fs::create_dir_all(p).await.map_err(|e| e.to_string())?;
    }
    tokio::fs::write(&f, &data).await.map_err(|e| format!("{}: {e}", f.display()))?;
    ok(format!("Membuat {} ({} byte)", f.display(), data.len()))
}

async fn edit_file(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let f = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or(""));
    let old = a["old_string"].as_str().unwrap_or("");
    let new = a["new_string"].as_str().unwrap_or("");
    if old.is_empty() {
        return Err("old_string kosong.".into());
    }
    let src = tokio::fs::read_to_string(&f).await.map_err(|e| format!("{}: {e}", f.display()))?;
    let n = src.matches(old).count();
    if n == 0 {
        return Err("old_string tidak ditemukan. Baca ulang berkas dan salin persis (termasuk spasi).".into());
    }
    let all = a["replace_all"].as_bool() == Some(true);
    if n > 1 && !all {
        return Err(format!("old_string muncul {n}×; perluas konteksnya atau set replace_all."));
    }
    let next = if all { src.replace(old, new) } else { src.replacen(old, new, 1) };
    tokio::fs::write(&f, next).await.map_err(|e| e.to_string())?;
    ok(format!("Diubah {} ({} penggantian)", f.display(), if all { n } else { 1 }))
}

async fn list_dir(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let root = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or("."));
    let recursive = a["recursive"].as_bool() == Some(true);
    let r2 = root.clone();
    let out = tokio::task::spawn_blocking(move || {
        let mut out: Vec<String> = Vec::new();
        fn walk(dir: &Path, depth: usize, recursive: bool, out: &mut Vec<String>) {
            let rd = match std::fs::read_dir(dir) {
                Ok(r) => r,
                Err(e) => {
                    out.push(format!("{}(tidak bisa dibaca: {e})", "  ".repeat(depth)));
                    return;
                }
            };
            let mut ents: Vec<(String, bool, PathBuf)> = rd
                .flatten()
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false), e.path()))
                .collect();
            ents.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.to_lowercase().cmp(&y.0.to_lowercase())));
            for (name, is_dir, p) in ents {
                if out.len() > 400 {
                    return;
                }
                out.push(format!("{}{}{}", "  ".repeat(depth), name, if is_dir { "/" } else { "" }));
                if recursive && is_dir && depth < 2 && !SKIP.contains(&name.as_str()) {
                    walk(&p, depth + 1, recursive, out);
                }
            }
        }
        walk(&r2, 0, recursive, &mut out);
        out
    })
    .await
    .map_err(|e| e.to_string())?;
    let body = if out.is_empty() { "(kosong)".to_string() } else { out.join("\n") };
    ok(format!("{}\n{}{}", root.display(), body, if out.len() > 400 { "\n… (dipotong)" } else { "" }))
}

async fn search_files(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let root = resolve_in(&ctx.cwd, a["path"].as_str().unwrap_or("."));
    let pat = a["pattern"].as_str().unwrap_or("").to_string();
    let re = Regex::new(&format!("{}{}", if a["ignore_case"].as_bool() == Some(true) { "(?i)" } else { "" }, pat)).map_err(|e| format!("Regex tidak valid: {e}"))?;
    let glob = a["glob"].as_str().filter(|g| !g.is_empty()).map(|g| {
        let mut r = String::from("(?i)^");
        for ch in g.chars() {
            match ch {
                '*' => r.push_str(".*"),
                '?' => r.push('.'),
                c => r.push_str(&regex::escape(&c.to_string())),
            }
        }
        r.push('$');
        r
    });
    let gre = match glob {
        Some(g) => Some(Regex::new(&g).map_err(|e| e.to_string())?),
        None => None,
    };
    let r2 = root.clone();
    let (hits, scanned) = tokio::task::spawn_blocking(move || {
        let mut hits: Vec<String> = Vec::new();
        let mut scanned = 0usize;
        let mut stack = vec![r2.clone()];
        while let Some(dir) = stack.pop() {
            if hits.len() >= 120 || scanned > 8000 {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    if !SKIP.contains(&name.as_str()) {
                        stack.push(p);
                    }
                    continue;
                }
                if let Some(g) = &gre {
                    if !g.is_match(&name) {
                        continue;
                    }
                }
                let Ok(md) = e.metadata() else { continue };
                if md.len() > 2_000_000 {
                    continue;
                }
                scanned += 1;
                let Ok(txt) = std::fs::read_to_string(&p) else { continue };
                if txt.contains('\0') {
                    continue;
                }
                for (i, line) in txt.lines().enumerate() {
                    if hits.len() >= 120 {
                        break;
                    }
                    if re.is_match(line) {
                        let rel = p.strip_prefix(&r2).map(s).unwrap_or_else(|_| s(&p));
                        let snippet: String = line.trim().chars().take(200).collect();
                        hits.push(format!("{rel}:{}: {snippet}", i + 1));
                    }
                }
            }
        }
        (hits, scanned)
    })
    .await
    .map_err(|e| e.to_string())?;
    if hits.is_empty() {
        return ok(format!("Tidak ada yang cocok ({scanned} berkas dipindai)."));
    }
    ok(format!("{}{}", hits.join("\n"), if hits.len() >= 120 { "\n… (dibatasi 120 hasil)" } else { "" }))
}

// ---------------------------------------------------------------- perintah

/// Windows PowerShell 5.1 tidak mengenal `&&`. Ubah `a && b` jadi `a; if ($?) { b }` (di luar tanda kutip); juga jalan di PowerShell 7.
#[allow(dead_code)] // dipakai di cabang Windows
fn ps_chain(command: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let cs: Vec<char> = command.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                cur.push(c);
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    cur.push(c);
                } else if c == '&' && cs.get(i + 1) == Some(&'&') {
                    parts.push(std::mem::take(&mut cur));
                    i += 1;
                } else {
                    cur.push(c);
                }
            }
        }
        i += 1;
    }
    parts.push(cur);
    if parts.len() < 2 || parts.iter().any(|p| p.trim().is_empty()) {
        return command.to_string();
    }
    fn build(p: &[String]) -> String {
        if p.len() == 1 { p[0].trim().to_string() } else { format!("{}; if ($?) {{ {} }}", p[0].trim(), build(&p[1..])) }
    }
    build(&parts)
}

pub(crate) fn shell_for(kind: &str, command: &str) -> (&'static str, Vec<String>) {
    if cfg!(windows) {
        match kind {
            "cmd" => ("cmd.exe", vec!["/d".into(), "/s".into(), "/c".into(), command.into()]),
            "bash" => ("bash.exe", vec!["-lc".into(), command.into()]),
            _ => (
                "powershell.exe",
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-Command".into(),
                    format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {}", ps_chain(command)),
                ],
            ),
        }
    } else if kind == "sh" {
        ("/bin/sh", vec!["-lc".into(), command.into()])
    } else {
        ("/bin/bash", vec!["-lc".into(), command.into()])
    }
}

fn pump(mut r: impl AsyncRead + Unpin + Send + 'static, out: Arc<Mutex<String>>, run: Arc<Run>, call_id: String) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let d = String::from_utf8_lossy(&buf[..n]).into_owned();
            {
                let mut g = out.lock().unwrap();
                g.push_str(&d);
                let len = g.chars().count();
                if len > MAX_OUT * 3 {
                    let skip = len - MAX_OUT * 2;
                    *g = g.chars().skip(skip).collect();
                }
            }
            let last: String = d.chars().rev().take(2000).collect::<Vec<_>>().into_iter().rev().collect();
            run.push(json!({ "type": "tool_output", "callId": call_id, "delta": last }));
        }
    })
}

async fn kill_tree(pid: Option<u32>) {
    #[cfg(windows)]
    {
        if let Some(pid) = pid {
            let pid_s = pid.to_string();
            let _ = Command::new("taskkill").args(["/pid", pid_s.as_str(), "/T", "/F"]).creation_flags(0x0800_0000).status().await;
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(pid) = pid {
            let pid_s = pid.to_string();
            let _ = Command::new("kill").args(["-9", pid_s.as_str()]).status().await;
        }
    }
}

async fn run_command(a: &Value, ctx: &mut ToolCtx) -> Result<ToolOut, String> {
    let command = a["command"].as_str().unwrap_or("").to_string();
    if command.trim().is_empty() {
        return Err("command kosong.".into());
    }
    let cwd = resolve_in(&ctx.cwd, a["cwd"].as_str().unwrap_or("."));
    if !cwd.exists() {
        return Err(format!("Folder tidak ada: {}", cwd.display()));
    }
    let (bin, args) = shell_for(a["shell"].as_str().unwrap_or(""), &command);

    if a["background"].as_bool() == Some(true) {
        let logs = ctx.logs_dir.clone().ok_or("Folder log belum siap.")?;
        std::fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
        let log = logs.join(format!("bg-{}.log", crate::store::now_ms()));
        let f = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let f2 = f.try_clone().map_err(|e| e.to_string())?;
        let mut cmd = std::process::Command::new(bin);
        cmd.args(&args).current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::from(f)).stderr(Stdio::from(f2));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
        }
        let child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan: {e}"))?;
        return ok(format!("Proses latar belakang dimulai. PID {}\nLog: {}", child.id(), log.display()));
    }

    let timeout_s = a["timeout_s"].as_u64().unwrap_or(120).clamp(1, 1800);
    let mut cmd = Command::new(bin);
    cmd.args(&args).current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| format!("Tidak bisa menjalankan {bin}: {e}"))?;
    let pid = child.id();
    let out = Arc::new(Mutex::new(String::new()));
    let mut pumps = Vec::new();
    if let Some(o) = child.stdout.take() {
        pumps.push(pump(o, out.clone(), ctx.run.clone(), ctx.call_id.clone()));
    }
    if let Some(e) = child.stderr.take() {
        pumps.push(pump(e, out.clone(), ctx.run.clone(), ctx.call_id.clone()));
    }

    enum End {
        Exit(Option<i32>),
        Timeout,
        Aborted,
    }
    let end = tokio::select! {
        r = child.wait() => End::Exit(r.ok().and_then(|st| st.code())),
        _ = tokio::time::sleep(Duration::from_secs(timeout_s)) => End::Timeout,
        _ = wait_abort(&mut ctx.abort) => End::Aborted,
    };
    if !matches!(end, End::Exit(_)) {
        kill_tree(pid).await;
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    }
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
    }
    let text = out.lock().unwrap().trim().to_string();
    let (status, is_error) = match end {
        End::Aborted => ("DIBATALKAN".to_string(), true),
        End::Timeout => (format!("TIMEOUT ({timeout_s} dtk)"), true),
        End::Exit(code) => (format!("kode keluar {}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), code != Some(0)),
    };
    let body = if text.is_empty() { "(tanpa keluaran)".to_string() } else { tail(&text, MAX_OUT) };
    Ok(ToolOut { text: format!("{body}\n[{status}]"), is_error, tasks: None })
}

// ---------------------------------------------------------------- web

pub fn html_to_text(html: &str) -> String {
    let mut t = html.to_string();
    let rep = |t: &mut String, pat: &str, with: &str| {
        let next = Regex::new(pat).unwrap().replace_all(t.as_str(), with).into_owned();
        *t = next;
    };
    rep(&mut t, r"(?is)<(script|style|noscript|svg|head)\b.*?</(script|style|noscript|svg|head)>", " ");
    rep(&mut t, r"(?i)<(br|/p|/div|/li|/h[1-6]|/tr)\s*/?>", "\n");
    rep(&mut t, r"(?i)<li[^>]*>", "• ");
    rep(&mut t, r"(?is)<a\s[^>]*href=.([^>]*?).[^>]*>(.*?)</a>", "$2 ($1)");
    rep(&mut t, r"(?s)<[^>]+>", "");
    for (from, to) in [("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'")] {
        t = t.replace(from, to);
    }
    rep(&mut t, r"[ \t]+", " ");
    rep(&mut t, r"\n\s*\n\s*\n+", "\n\n");
    t.trim().to_string()
}

fn strip_tags(s: &str) -> String {
    let t = Regex::new(r"(?s)<[^>]+>").unwrap().replace_all(s, "").into_owned();
    let t = t.replace("&amp;", "&").replace("&#x27;", "'").replace("&#39;", "'").replace("&quot;", "\"");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn web_search(a: &Value) -> Result<ToolOut, String> {
    let q = a["query"].as_str().unwrap_or("").trim().to_string();
    if q.is_empty() {
        return Err("query kosong.".into());
    }
    let client = reqwest::Client::builder().user_agent(UA).timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let r = client
        .post("https://html.duckduckgo.com/html/")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(format!("q={}", pct_encode(&q)))
        .send()
        .await
        .map_err(|e| format!("Pencarian gagal: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Pencarian gagal ({})", r.status().as_u16()));
    }
    let html = r.text().await.map_err(|e| e.to_string())?;
    let re = Regex::new(r#"(?is)<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>.*?(?:class="result__snippet"[^>]*>(.*?)</a>|$)"#).unwrap();
    let mut res: Vec<String> = Vec::new();
    for c in re.captures_iter(&html).take(8) {
        let mut url = c[1].to_string();
        if let Some(i) = url.find("uddg=") {
            let rest = &url[i + 5..];
            let end = rest.find('&').unwrap_or(rest.len());
            url = pct_decode(&rest[..end]);
        }
        if url.starts_with("//") {
            url = format!("https:{url}");
        }
        res.push(format!("{}. {}\n   {}\n   {}", res.len() + 1, strip_tags(&c[2]), url, strip_tags(c.get(3).map(|m| m.as_str()).unwrap_or(""))));
    }
    if res.is_empty() {
        return ok("Tidak ada hasil.");
    }
    ok(res.join("\n\n"))
}

async fn web_fetch(a: &Value) -> Result<ToolOut, String> {
    let url = a["url"].as_str().unwrap_or("").trim().to_string();
    let u = reqwest::Url::parse(&url).map_err(|_| "URL tidak valid.".to_string())?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("Hanya http/https.".into());
    }
    let client = reqwest::Client::builder().user_agent(UA).timeout(Duration::from_secs(25)).build().map_err(|e| e.to_string())?;
    let r = client
        .get(u)
        .header("Accept", "text/html,application/json,text/plain,*/*")
        .send()
        .await
        .map_err(|e| format!("Gagal mengambil halaman: {e}"))?;
    let status = r.status();
    let final_url = r.url().to_string();
    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    let mut body = r.text().await.map_err(|e| e.to_string())?;
    if ct.contains("html") {
        body = html_to_text(&body);
    }
    let max = (a["max_chars"].as_u64().unwrap_or(12000) as usize).min(40000);
    let n = body.chars().count();
    let shown = if n > max { format!("{}\n… (dipotong, {n} karakter)", body.chars().take(max).collect::<String>()) } else { body };
    Ok(ToolOut { text: format!("[{}] {final_url}\n{shown}", status.as_u16()), is_error: !status.is_success(), tasks: None })
}

// ---------------------------------------------------------------- tugas & memori

fn update_tasks(a: &Value) -> Result<ToolOut, String> {
    let tasks: Vec<Value> = a["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, t)| json!({ "id": i + 1, "text": t["text"].as_str().unwrap_or("").chars().take(200).collect::<String>(), "status": t["status"] }))
        .collect();
    let done = tasks.iter().filter(|t| t["status"].as_str() == Some("completed")).count();
    let msg = format!("Daftar tugas diperbarui ({done}/{} selesai).", tasks.len());
    Ok(ToolOut { text: msg, is_error: false, tasks: Some(Value::Array(tasks)) })
}

fn memory_save(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let dir = ctx.memory_dir.clone().ok_or("Folder memori belum siap.")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let f = crate::server::mem_file(&dir, a["topic"].as_str().unwrap_or("umum"));
    let note = a["note"].as_str().unwrap_or("").split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    if note.is_empty() {
        return Err("note kosong.".into());
    }
    use std::io::Write;
    let mut fh = std::fs::OpenOptions::new().create(true).append(true).open(&f).map_err(|e| e.to_string())?;
    writeln!(fh, "- {note}").map_err(|e| e.to_string())?;
    ok(format!("Disimpan di memori/{}", f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

fn memory_read(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let dir = ctx.memory_dir.clone().ok_or("Folder memori belum siap.")?;
    match a["topic"].as_str().filter(|t| !t.is_empty()) {
        None => {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".md")).collect())
                .unwrap_or_default();
            names.sort();
            if names.is_empty() {
                return ok("(memori kosong)");
            }
            ok(names.iter().map(|n| n.trim_end_matches(".md").to_string()).collect::<Vec<_>>().join("\n"))
        }
        Some(t) => {
            let f = crate::server::mem_file(&dir, t);
            ok(std::fs::read_to_string(f).unwrap_or_else(|_| "(topik belum ada)".into()))
        }
    }
}

fn use_skill(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let base = ctx.skills_dir.clone().ok_or_else(|| "Folder skill belum siap.".to_string())?;
    let name = a["name"].as_str().unwrap_or("");
    ok(skill_text(&base, name, usize::MAX)?)
}

/// Teks skill untuk model: isi SKILL.md + daftar berkas pendukung. Dipakai `use_skill`, kartu pilih skill, dan skill yang
/// disematkan pengguna lewat `/`. `cap` = batas karakter isi (`usize::MAX` = tanpa batas); bila terpotong diberi catatan.
pub fn skill_text(base: &Path, name: &str, cap: usize) -> Result<String, String> {
    let sk = crate::skills::read_skill(base, name).ok_or_else(|| format!("Skill \"{name}\" tidak ditemukan."))?;
    // Beda dari Node (yang tetap memuat): skill yang dimatikan pengguna tidak dimuat oleh model.
    if sk["enabled"].as_bool() == Some(false) {
        return Err(format!("Skill \"{name}\" sedang dimatikan oleh pengguna."));
    }
    let sname = sk["name"].as_str().unwrap_or(name).to_string();
    let lim = if cap == usize::MAX { 60 } else { 8 };
    let refs: Vec<&str> = sk["refs"].as_array().into_iter().flatten().filter_map(Value::as_str).take(lim).collect();
    let refs_txt = if refs.is_empty() { String::new() } else { format!("\n\n---\nBerkas pendukung (baca dengan read_file bila perlu):\n{}", refs.join("\n")) };
    let body = sk["body"].as_str().unwrap_or("").trim();
    let cut = body.chars().count() > cap;
    let body: String = if cut { body.chars().take(cap).collect() } else { body.to_string() };
    let cut_txt = if cut { format!("\n\n… (isi dipotong; panggil use_skill \"{sname}\" untuk teks lengkap)") } else { String::new() };
    Ok(format!("# Skill: {sname}\n(folder: {})\n\n{body}{cut_txt}{refs_txt}", sk["dir"].as_str().unwrap_or("")))
}

/// Tool "tanya pengguna skill mana yang dipakai"; hanya ditambahkan bila Pengaturan → skill = "Tanya saya dulu".
pub fn suggest_skills_def() -> ToolDef {
    ToolDef {
        name: "suggest_skills",
        risk: "meta",
        description: "Tanyakan pengguna skill mana yang dipakai. Panggil SEKALI sebelum mengerjakan tugas yang mungkin cocok dengan satu atau lebih skill terpasang; isi names dengan skill yang menurutmu cocok. Pengguna memilih sebagian/semua saranmu dan boleh menambah skill lain; isi skill yang dipilih langsung dikembalikan. Jangan panggil bila tidak ada skill yang cocok.".into(),
        schema: json!({ "type": "object", "properties": { "names": { "type": "array", "items": { "type": "string" }, "description": "nama skill yang disarankan" }, "reason": { "type": "string", "description": "alasan singkat, satu kalimat" } }, "required": ["names"] }),
    }
}

fn vault_of(ctx: &ToolCtx) -> Result<PathBuf, String> {
    ctx.vault_dir.clone().ok_or_else(|| "Vault belum siap.".to_string())
}

fn note_save(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let v = vault_of(ctx)?;
    let strs = |k: &str| -> Vec<String> { a[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect() };
    let (rel, created) = crate::vault::save_note(&v, a["title"].as_str().unwrap_or(""), a["content"].as_str().unwrap_or(""), &strs("links"), &strs("tags"), a["append"].as_bool() == Some(true))?;
    ok(format!("{}: {rel}", if created { "Catatan baru" } else { "Catatan diperbarui" }))
}

fn note_search(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let v = vault_of(ctx)?;
    let limit = (a["limit"].as_u64().unwrap_or(8) as usize).min(15);
    let r = crate::vault::search_notes(&v, a["query"].as_str().unwrap_or(""), limit);
    if r.is_empty() {
        return ok("Tidak ada catatan yang cocok.");
    }
    ok(r.iter().enumerate().map(|(i, x)| format!("{}. {}  [{}]\n   …{}…", i + 1, x["title"].as_str().unwrap_or(""), x["rel"].as_str().unwrap_or(""), x["snippet"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n"))
}

fn graph_query(a: &Value, ctx: &ToolCtx) -> Result<ToolOut, String> {
    let v = vault_of(ctx)?;
    ok(crate::vault::neighbors_text(&v, a["question"].as_str().unwrap_or("")))
}

/// Ringkasan memori bersama untuk prompt sistem.
pub fn memory_index(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".md")).collect())
        .unwrap_or_default();
    names.sort();
    let mut parts: Vec<String> = Vec::new();
    for n in names.iter().take(30) {
        let txt = std::fs::read_to_string(dir.join(n)).unwrap_or_default();
        let cap = if n == crate::journal::FILE { 1800 } else if n == crate::distill::FILE { 2000 } else { 900 }; // catatan otomatis dapat jatah lebih besar
        let body: String = txt.trim().chars().take(cap).collect();
        parts.push(format!("## {}\n{body}", n.trim_end_matches(".md")));
    }
    parts.join("\n\n").chars().take(7500).collect()
}

#[cfg(test)]
mod ps_tests {
    use super::ps_chain;

    #[test]
    fn rantai_dan_dan_diubah() {
        assert_eq!(ps_chain("mkdir a && cd a && dir"), "mkdir a; if ($?) { cd a; if ($?) { dir } }");
        assert_eq!(ps_chain("echo \"a && b\""), "echo \"a && b\"");
        assert_eq!(ps_chain("dir"), "dir");
    }
}

async fn get_weather(a: &Value) -> Result<ToolOut, String> {
    let place = a["place"].as_str().unwrap_or("").trim().to_string();
    if place.is_empty() {
        return Err("place kosong.".into());
    }
    let c = reqwest::Client::builder().user_agent(UA).timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let g: Value = c.get("https://geocoding-api.open-meteo.com/v1/search").query(&[("name", place.as_str()), ("count", "1"), ("language", "id")]).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    let r = &g["results"][0];
    if r.is_null() {
        return Err(format!("Tempat \"{place}\" tidak ditemukan."));
    }
    let (lat, lon) = (r["latitude"].as_f64().unwrap_or(0.0), r["longitude"].as_f64().unwrap_or(0.0));
    let url = format!("https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=5");
    let w: Value = c.get(url).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    let d = &w["daily"];
    let days: Vec<Value> = (0..5).map(|i| json!({ "date": d["time"][i], "max": d["temperature_2m_max"][i], "min": d["temperature_2m_min"][i], "rain": d["precipitation_probability_max"][i], "code": d["weather_code"][i] })).collect();
    let card = json!({ "place": r["name"], "country": r["country"], "now": { "temp": w["current"]["temperature_2m"], "feels": w["current"]["apparent_temperature"], "humidity": w["current"]["relative_humidity_2m"], "wind": w["current"]["wind_speed_10m"], "code": w["current"]["weather_code"] }, "days": days });
    ok(format!("Tampilkan blok berikut apa adanya di jawaban:\n```weather\n{card}\n```"))
}
