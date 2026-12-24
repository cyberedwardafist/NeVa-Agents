//! Inti jaringan LAN (v2.5.0, Bagian 3): deteksi adaptor kabel/WiFi, siaran penemuan per adaptor, firewall,
//! uji kecepatan, kesiapan laptop 2, dan pemasangan kelengkapan dari laptop utama.
//!
//! Sisi laptop 2 (di belakang `guard` di `lan.rs`): `/lan/net/speed`, `/lan/net/info`, `/lan/prov/*`.
//! Sisi laptop utama: fungsi `api_*` yang dipasang di `lan::routes()` (`/api/lan/net`, `/api/lan/net/speed`,
//! `/api/lan/helper/provision`). Model AI tidak lewat LAN; kabel hanya membuat tugas laptop 2 stabil dan cepat.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{json_error, ApiError};
use crate::lan;
use crate::server::AppState;

type Res = Result<Json<Value>, ApiError>;

/// Batas muatan uji kecepatan (MB). Dipakai di kedua sisi.
pub const MAX_SPEED_MB: u64 = 64;
const ADAPTER_TTL: Duration = Duration::from_secs(10);
const READY_TTL: Duration = Duration::from_secs(10);
const RULE_NAME: &str = "NeVa LAN";
/// Pasangan IP yang disarankan untuk kabel langsung (tanpa router).
const CABLE_MAIN_IP: &str = "192.168.1.10";
const CABLE_HELPER_IP: &str = "192.168.1.20";
const CABLE_MASK: &str = "255.255.255.0";

// ================================================================ adaptor

/// Satu alamat IPv4 pada satu adaptor jaringan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    pub name: String,
    /// `"kabel"` | `"wifi"` | `"lain"` (virtual, VPN, Hyper-V, WSL, Bluetooth, dst.).
    pub kind: String,
    pub ip: String,
    pub prefix: u8,
    #[serde(rename = "linkLocal")]
    pub link_local: bool,
    pub up: bool,
}

impl Adapter {
    pub fn v4(&self) -> Option<Ipv4Addr> {
        self.ip.parse().ok()
    }
}

fn mk_adapter(name: &str, kind: &str, ip: Ipv4Addr, prefix: u8, up: bool) -> Adapter {
    Adapter { name: name.to_string(), kind: kind.to_string(), ip: ip.to_string(), prefix: prefix.min(32), link_local: ip.is_link_local(), up }
}

#[cfg_attr(not(windows), allow(dead_code))] // dipakai tes di semua OS; di kode hanya jalur Windows
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Klasifikasi adaptor dari nama, deskripsi, jenis media (`PhysicalMediaType`) dan `NdisPhysicalMedium`.
/// `hw` = `HardwareInterface` (false = adaptor virtual).
#[cfg_attr(not(windows), allow(dead_code))] // dipakai tes di semua OS; di kode hanya jalur Windows
pub(crate) fn classify(name: &str, desc: &str, media: &str, medium: &str, hw: Option<bool>) -> &'static str {
    let text = format!("{name} {desc}").to_lowercase();
    let media = media.to_lowercase();
    const VIRTUAL: [&str; 20] = [
        "vethernet", "hyper-v", "virtualbox", "vmware", "wsl", "loopback", "tap-windows", "tap-", "wintun", "tailscale",
        "zerotier", "vpn", "bluetooth", "npcap", "docker", "virtual", "wireguard", "openvpn", "teredo", "tunnel",
    ];
    if hw == Some(false) || VIRTUAL.iter().any(|v| text.contains(v)) || media.contains("bluetooth") {
        return "lain";
    }
    // WiFi diperiksa sebelum kabel: "Wireless LAN" memuat kata "lan".
    if media.contains("802.11") || media.contains("wireless") || medium == "9" || ["wi-fi", "wifi", "wlan", "wireless", "nirkabel"].iter().any(|w| text.contains(w)) {
        return "wifi";
    }
    if media.contains("802.3") || medium == "14" || ["ethernet", "gbe", "local area", "area lokal"].iter().any(|w| text.contains(w)) {
        return "kabel";
    }
    "lain"
}

#[cfg_attr(not(windows), allow(dead_code))] // dipakai tes di semua OS; di kode hanya jalur Windows
fn is_up(status: &str) -> bool {
    matches!(status.trim().to_lowercase().as_str(), "up" | "aktif" | "connected" | "tersambung" | "1")
}

/// Baca keluaran JSON skrip PowerShell (objek tunggal atau larik). Salah format = daftar kosong.
#[cfg_attr(not(windows), allow(dead_code))] // dipakai tes di semua OS; di kode hanya jalur Windows
pub(crate) fn parse_adapters(json_text: &str) -> Vec<Adapter> {
    let t = json_text.trim().trim_start_matches('\u{feff}');
    let Ok(v) = serde_json::from_str::<Value>(t) else { return Vec::new() };
    let items: Vec<Value> = match v {
        Value::Array(a) => a,
        o @ Value::Object(_) => vec![o],
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for it in &items {
        let Ok(ip) = text_of(&it["IP"]).parse::<Ipv4Addr>() else { continue };
        let name = text_of(&it["Name"]);
        let kind = classify(&name, &text_of(&it["Desc"]), &text_of(&it["Media"]), &text_of(&it["Medium"]), it["Hw"].as_bool());
        let prefix = text_of(&it["Prefix"]).parse::<u32>().unwrap_or(24).min(32) as u8;
        out.push(mk_adapter(if name.is_empty() { "Adaptor" } else { &name }, kind, ip, prefix, is_up(&text_of(&it["Status"]))));
    }
    out
}

/// Keluaran `ip -o -4 addr show` (dev/Linux): `2: eth0    inet 10.0.0.5/24 brd ... scope global eth0`.
pub(crate) fn parse_ip_addr(text: &str) -> Vec<Adapter> {
    let mut out = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let (Some(name), Some(i)) = (parts.get(1).map(|n| n.trim_end_matches(':')), parts.iter().position(|p| *p == "inet")) else { continue };
        let Some((ip, pre)) = parts.get(i + 1).and_then(|c| c.split_once('/')) else { continue };
        let (Ok(ip), Ok(pre)) = (ip.parse::<Ipv4Addr>(), pre.parse::<u8>()) else { continue };
        if ip.is_loopback() {
            continue;
        }
        let kind = if name.starts_with("wl") {
            "wifi"
        } else if name.starts_with("en") || name.starts_with("eth") {
            "kabel"
        } else {
            "lain"
        };
        out.push(mk_adapter(name, kind, ip, pre, true));
    }
    out
}

/// Jalankan program, ambil stdout. `None` bila gagal, kode keluar bukan 0, atau lewat batas waktu (proses dimatikan).
pub(crate) fn run_capture(program: &str, args: &[&str], secs: u64) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let Some(mut out) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    // Pembaca di thread sendiri; hasilnya lewat kanal supaya cucu proses yang masih memegang pipa
    // tidak membuat kita menunggu selamanya setelah proses utama dimatikan.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let buf = rx.recv_timeout(Duration::from_secs(2)).ok()?;
    ok.then(|| decode(&buf))
}

/// Keluaran Windows bisa UTF-16 (ada byte NUL) atau UTF-8 dengan BOM.
fn decode(b: &[u8]) -> String {
    if b.contains(&0) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u).trim_start_matches('\u{feff}').to_string()
    } else {
        String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_string()
    }
}

#[cfg(windows)]
fn powershell(script: &str, secs: u64) -> Option<String> {
    run_capture("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script], secs)
}

/// Skrip memakai kutip tunggal saja supaya aman dikirim sebagai satu argumen.
#[cfg(windows)]
const ADAPTER_SCRIPT: &str = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $ErrorActionPreference='SilentlyContinue'; \
$ips=@(Get-NetIPAddress -AddressFamily IPv4); $out=@(); \
foreach($a in @(Get-NetAdapter)){ foreach($i in @($ips | Where-Object { $_.InterfaceIndex -eq $a.ifIndex })){ \
$out += [pscustomobject]@{ Name=[string]$a.Name; Desc=[string]$a.InterfaceDescription; Media=[string]$a.PhysicalMediaType; \
Medium=[string]$a.NdisPhysicalMedium; Status=[string]$a.Status; Hw=[bool]$a.HardwareInterface; IP=[string]$i.IPAddress; Prefix=[int]$i.PrefixLength } } }; \
if($out.Count -eq 0){'[]'}else{ConvertTo-Json -InputObject $out -Compress}";

#[cfg(windows)]
const PROFILE_SCRIPT: &str = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $ErrorActionPreference='SilentlyContinue'; \
$o=@(Get-NetConnectionProfile | ForEach-Object { [pscustomobject]@{ Alias=[string]$_.InterfaceAlias; Category=[string]$_.NetworkCategory } }); \
if($o.Count -eq 0){'[]'}else{ConvertTo-Json -InputObject $o -Compress}";

#[cfg(windows)]
fn detect_native() -> Option<Vec<Adapter>> {
    let v = parse_adapters(&powershell(ADAPTER_SCRIPT, 4)?);
    (!v.is_empty()).then_some(v)
}

#[cfg(not(windows))]
fn detect_native() -> Option<Vec<Adapter>> {
    let v = parse_ip_addr(&run_capture("ip", &["-o", "-4", "addr", "show"], 2)?);
    (!v.is_empty()).then_some(v)
}

/// IP yang dipilih sistem untuk lalu lintas keluar. UDP `connect` tidak mengirim paket.
pub(crate) fn default_ip() -> Option<Ipv4Addr> {
    for probe in ["192.168.1.1:53", "10.0.0.1:53", "8.8.8.8:53"] {
        let got = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
            s.connect(probe)?;
            s.local_addr()
        });
        if let Ok(a) = got {
            if let IpAddr::V4(v) = a.ip() {
                if lan::private_ip(a.ip()) && !v.is_loopback() {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Cadangan bila PowerShell/`ip` tidak ada: cara lama (soket UDP) ditambah alamat 169.254.x.x dari `ipconfig`.
fn fallback_adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    for probe in ["192.168.1.1:53", "10.0.0.1:53", "8.8.8.8:53"] {
        let got = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
            s.connect(probe)?;
            s.local_addr()
        });
        if let Ok(a) = got {
            if let IpAddr::V4(v) = a.ip() {
                if lan::private_ip(a.ip()) && !v.is_loopback() && !out.iter().any(|x: &Adapter| x.ip == v.to_string()) {
                    out.push(mk_adapter("Adaptor jaringan", "lain", v, 24, true));
                }
            }
        }
    }
    #[cfg(windows)]
    if let Some(txt) = run_capture("ipconfig", &[], 3) {
        if let Ok(re) = regex::Regex::new(r"169\.254\.\d{1,3}\.\d{1,3}") {
            for m in re.find_iter(&txt) {
                if let Ok(v) = m.as_str().parse::<Ipv4Addr>() {
                    if !out.iter().any(|x| x.ip == v.to_string()) {
                        out.push(mk_adapter("Kabel LAN (alamat otomatis)", "kabel", v, 16, true));
                    }
                }
            }
        }
    }
    out
}

fn detect() -> Vec<Adapter> {
    detect_native().unwrap_or_else(fallback_adapters)
}

static CACHE: Mutex<Option<(Instant, Vec<Adapter>)>> = Mutex::new(None);
static GATE: Mutex<()> = Mutex::new(());

fn cached() -> Option<Vec<Adapter>> {
    let g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().filter(|(at, _)| at.elapsed() < ADAPTER_TTL).map(|(_, v)| v.clone())
}

/// Semua alamat IPv4 laptop ini beserta jenis adaptornya. Disimpan 10 detik; memblokir (PowerShell ≤ 4 dtk)
/// saat cache kosong, jadi dari kode async panggil lewat `spawn_blocking`.
pub fn adapters() -> Vec<Adapter> {
    if let Some(v) = cached() {
        return v;
    }
    let _one = GATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = cached() {
        return v;
    }
    let v = detect();
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
    v
}

/// Abaikan cache (tombol "Periksa ulang").
pub fn adapters_fresh() -> Vec<Adapter> {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    adapters()
}

/// `"kabel"` (bawaan) atau `"auto"`.
pub(crate) fn prefer_of(settings: &Value) -> &'static str {
    if settings["lan"]["prefer"].as_str() == Some("auto") {
        "auto"
    } else {
        "kabel"
    }
}

fn rank(kind: &str) -> u8 {
    match kind {
        "kabel" => 0,
        "wifi" => 1,
        _ => 2,
    }
}

/// Hanya adaptor `up` dengan IPv4 pribadi/link-local, tanpa duplikat. `kabel`: kabel → wifi → lain.
/// `auto`: IP yang dipilih sistem lebih dulu, sisanya urutan yang sama.
pub(crate) fn order_adapters(list: Vec<Adapter>, prefer: &str, default: Option<Ipv4Addr>) -> Vec<Adapter> {
    let mut out: Vec<Adapter> = Vec::new();
    for a in list {
        let Some(ip) = a.v4() else { continue };
        if !a.up || ip.is_loopback() || !(lan::private_ip(IpAddr::V4(ip)) || ip.is_link_local()) || out.iter().any(|x| x.ip == a.ip) {
            continue;
        }
        out.push(a);
    }
    out.sort_by_key(|a| {
        let first = prefer == "auto" && default.is_some_and(|d| a.v4() == Some(d));
        (if first { 0u8 } else { 1u8 }, rank(&a.kind))
    });
    out
}

/// Alamat siaran subnet (mis. 192.168.1.20/24 → 192.168.1.255). `None` untuk /31, /32, dan /0.
pub(crate) fn broadcast_addr(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if prefix == 0 || prefix >= 31 {
        return None;
    }
    let mask = u32::MAX << (32 - u32::from(prefix));
    Some(Ipv4Addr::from(u32::from(ip) | !mask))
}

pub(crate) fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, prefix: u8) -> bool {
    if prefix == 0 || prefix > 32 {
        return false;
    }
    let mask = u32::MAX << (32 - u32::from(prefix));
    u32::from(a) & mask == u32::from(b) & mask
}

/// Adaptor lokal (yang `up`) yang satu subnet dengan `peer`: menunjukkan sambungan lewat kabel atau WiFi.
pub(crate) fn adapter_for_peer(list: &[Adapter], peer: IpAddr) -> Option<&Adapter> {
    let IpAddr::V4(p) = peer else { return None };
    list.iter().filter(|a| a.up).filter(|a| a.v4().is_some_and(|ip| same_subnet(ip, p, a.prefix))).min_by_key(|a| rank(&a.kind))
}

/// Pasangan (IP adaptor untuk mengikat soket, alamat siaran) untuk penemuan UDP: kabel dulu.
pub(crate) fn broadcast_targets(list: Vec<Adapter>) -> Vec<(Ipv4Addr, Ipv4Addr)> {
    order_adapters(list, "kabel", None).iter().filter_map(|a| Some((a.v4()?, broadcast_addr(a.v4()?, a.prefix)?))).collect()
}

// ================================================================ profil jaringan & firewall

/// (nama antarmuka, kategori) dari `Get-NetConnectionProfile`.
#[cfg_attr(not(windows), allow(dead_code))] // dipakai tes di semua OS; di kode hanya jalur Windows
pub(crate) fn parse_profiles(json_text: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<Value>(json_text.trim().trim_start_matches('\u{feff}')) else { return Vec::new() };
    let items = match v {
        Value::Array(a) => a,
        o @ Value::Object(_) => vec![o],
        _ => Vec::new(),
    };
    items.iter().map(|i| (text_of(&i["Alias"]), text_of(&i["Category"]))).filter(|(a, _)| !a.is_empty()).collect()
}

/// Nama adaptor kabel yang jaringannya bertipe Public (Windows lebih ketat di jaringan Public).
pub(crate) fn public_cable_nets(list: &[Adapter], profiles: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in list.iter().filter(|a| a.kind == "kabel" && a.up) {
        let public = profiles.iter().any(|(alias, cat)| alias == &a.name && matches!(cat.to_lowercase().as_str(), "public" | "0"));
        if public && !out.contains(&a.name) {
            out.push(a.name.clone());
        }
    }
    out
}

#[cfg(windows)]
fn connection_profiles() -> Vec<(String, String)> {
    powershell(PROFILE_SCRIPT, 4).map(|t| parse_profiles(&t)).unwrap_or_default()
}

#[cfg(not(windows))]
fn connection_profiles() -> Vec<(String, String)> {
    Vec::new()
}

/// Nama adaptor aman untuk disisipkan di perintah yang akan disalin pengguna (tanpa tanda kutip/`$`/backtick).
pub(crate) fn safe_adapter_name(name: &str) -> String {
    let ok = !name.trim().is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')'));
    if ok { name.trim().to_string() } else { "Ethernet".to_string() }
}

/// Perintah (Administrator) untuk memberi IP manual pada kabel, tanpa gateway dan DNS.
pub(crate) fn netsh_ip_command(adapter: &str, ip: &str, mask: &str) -> String {
    format!("netsh interface ipv4 set address name=\"{}\" static {ip} {mask}", safe_adapter_name(adapter))
}

/// Kembali ke alamat otomatis (DHCP).
pub(crate) fn netsh_dhcp_command(adapter: &str) -> String {
    format!("netsh interface ipv4 set address name=\"{}\" source=dhcp", safe_adapter_name(adapter))
}

/// Argumen `netsh` untuk satu aturan masuk (dipakai langsung tanpa shell, jadi tidak perlu kutip).
/// Hanya subnet sendiri + rentang Tailscale/CGNAT, jadi port tidak terbuka untuk jaringan lain.
const REMOTE_IPS: &str = "localsubnet,100.64.0.0/10";

pub(crate) fn netsh_rule_args(proto: &str, port: u16, exe: &str) -> Vec<String> {
    let mut a: Vec<String> = ["advfirewall", "firewall", "add", "rule"].iter().map(|s| s.to_string()).collect();
    a.push(format!("name={RULE_NAME}"));
    a.extend(["dir=in", "action=allow"].iter().map(|s| s.to_string()));
    a.push(format!("protocol={proto}"));
    a.push(format!("localport={port}"));
    a.push("profile=any".to_string());
    a.push(format!("remoteip={REMOTE_IPS}"));
    if !exe.is_empty() {
        a.push(format!("program={exe}"));
    }
    a
}

/// Perintah yang bisa disalin ke PowerShell Administrator bila NeVa tidak bisa membuat aturan sendiri.
pub(crate) fn firewall_command(port: u16, exe: &str) -> String {
    let add = ["TCP", "UDP"]
        .iter()
        .map(|p| {
            let prog = if exe.is_empty() { String::new() } else { format!(" program=\"{exe}\"") };
            format!("netsh advfirewall firewall add rule name=\"{RULE_NAME}\" dir=in action=allow protocol={p} localport={port} profile=any remoteip={REMOTE_IPS}{prog}")
        })
        .collect::<Vec<_>>()
        .join("; ");
    // Aturan lama yang lebih longgar dibuang dulu.
    format!("netsh advfirewall firewall delete rule name=\"{RULE_NAME}\"; {add}")
}

pub(crate) fn private_profile_command(adapter: &str) -> String {
    format!("Set-NetConnectionProfile -InterfaceAlias \"{}\" -NetworkCategory Private", safe_adapter_name(adapter))
}

/// Keluaran `netsh ... show rule` sudah memuat aturan TCP dan UDP untuk port dan program ini?
/// (Label `netsh` bisa berbahasa lain, jadi hanya port, jalur program, dan kata TCP/UDP yang dicocokkan.)
pub(crate) fn rule_ok(show_output: &str, port: u16, exe: &str) -> bool {
    let t = show_output.to_lowercase();
    let port_ok = regex::Regex::new(&format!(r"\b{port}\b")).map(|re| re.is_match(&t)).unwrap_or(false);
    let exe_ok = exe.is_empty() || t.matches(&exe.to_lowercase()).count() >= 2;
    port_ok && exe_ok && t.contains("100.64.0.0") && t.contains("tcp") && t.contains("udp")
}

static FIREWALL: Mutex<&'static str> = Mutex::new("unknown");

/// `"ok"` (aturan ada), `"manual"` (butuh Administrator: tampilkan perintah), `"unknown"` (belum dicek / bukan Windows).
pub fn firewall_state() -> &'static str {
    *FIREWALL.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_firewall(s: &'static str) -> &'static str {
    *FIREWALL.lock().unwrap_or_else(|e| e.into_inner()) = s;
    s
}

pub(crate) fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Pastikan aturan masuk firewall ada untuk port ini. Tidak pernah galat: tanpa hak Administrator hasilnya `"manual"`.
/// Memblokir (memanggil `netsh`), jadi panggil lewat `spawn_blocking`.
pub fn ensure_firewall(port: u16) -> &'static str {
    if !cfg!(windows) {
        return set_firewall("unknown");
    }
    let exe = exe_path();
    if let Some(out) = run_capture("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={RULE_NAME}"), "verbose"], 6) {
        if rule_ok(&out, port, &exe) {
            return set_firewall("ok");
        }
    }
    // Aturan lama (port/program lain) dibuang dulu; tanpa Administrator ini gagal dan tidak apa-apa.
    let _ = run_capture("netsh", &["advfirewall", "firewall", "delete", "rule", &format!("name={RULE_NAME}")], 6);
    let added = ["TCP", "UDP"].iter().all(|p| {
        let args = netsh_rule_args(p, port, &exe);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_capture("netsh", &refs, 8).is_some()
    });
    set_firewall(if added { "ok" } else { "manual" })
}

// ================================================================ kesiapan laptop 2

fn wsl_present() -> bool {
    static C: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    if !crate::wslbox::supported() {
        return false;
    }
    if let Some((at, v)) = *C.lock().unwrap_or_else(|e| e.into_inner()) {
        if at.elapsed() < Duration::from_secs(60) {
            return v;
        }
    }
    let prog = std::env::var("NEVA_WSL").unwrap_or_else(|_| "wsl.exe".to_string());
    let v = run_capture(&prog, &["--status"], 3).is_some();
    *C.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
    v
}

/// Komponen yang sudah ada di laptop ini (dibaca dari berkas, tanpa menjalankan apa pun kecuali `wsl --status`).
pub(crate) fn readiness(st: &AppState) -> Value {
    let has = |id: &str| crate::provision::have(st, id).is_some();
    json!({
        "python": has("python"), "node": has("node"), "uv": has("uv"), "git": has("git"),
        "wsl": wsl_present(), "box": has("box"), "ollama": has("ollama"), "llama": has("llama"),
        "suara": has("suara"), "comfyui": has("comfyui"),
    })
}

/// Seperti `readiness`, disimpan 10 detik karena `caps()` dipanggil tiap ping. Memblokir ringan.
pub(crate) fn readiness_cached(st: &AppState) -> Value {
    static C: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
    if let Some((at, v)) = C.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < READY_TTL {
            return v.clone();
        }
    }
    let v = readiness(st);
    *C.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
    v
}

// ================================================================ uji kecepatan

struct Gate(&'static AtomicBool);

impl Gate {
    fn take(flag: &'static AtomicBool) -> Option<Gate> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok().then_some(Gate(flag))
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Isi balasan uji: `{"pad":"<mb MB teks acak>","ok":true,"bytes":N,"ms":M}`. `pad` dulu supaya `ms`
/// (waktu membuat muatan) bisa ditulis di ujung tanpa menyalin muatan.
fn speed_body(mb: u64) -> Vec<u8> {
    const ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let t0 = Instant::now();
    let n = (mb.clamp(1, MAX_SPEED_MB) * 1024 * 1024) as usize;
    let head = b"{\"pad\":\"";
    let mut out = Vec::with_capacity(head.len() + n + 64);
    out.extend_from_slice(head);
    out.resize(head.len() + n, 0);
    let pad = &mut out[head.len()..];
    rand::thread_rng().fill_bytes(pad);
    for b in pad.iter_mut() {
        *b = ALPHA[(*b & 63) as usize];
    }
    out.extend_from_slice(format!("\",\"ok\":true,\"bytes\":{n},\"ms\":{}}}", t0.elapsed().as_millis()).as_bytes());
    out
}

/// Ambil `ms` dari ujung balasan uji tanpa mengurai seluruh muatan.
pub(crate) fn speed_tail(data: &[u8]) -> Option<(u64, u64)> {
    let tail = String::from_utf8_lossy(&data[data.len().saturating_sub(96)..]).into_owned();
    if !tail.contains("\"ok\":true") {
        return None;
    }
    let num = |key: &str| -> Option<u64> {
        let i = tail.rfind(key)? + key.len();
        tail[i..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
    };
    Some((num("\"bytes\":")?, num("\"ms\":")?))
}

pub(crate) fn mbps(bytes: u64, secs: f64) -> f64 {
    if secs <= 0.0 {
        return 0.0;
    }
    bytes as f64 * 8.0 / secs / 1_000_000.0
}

/// (tingkat, pesan) dari kecepatan terukur.
pub(crate) fn speed_message(mbps: f64) -> (&'static str, String) {
    let n = mbps.round() as u64;
    if mbps >= 700.0 {
        ("gigabit", format!("≈ {n} Mbps (kabel Gigabit)"))
    } else if mbps >= 100.0 {
        ("cepat", format!("≈ {n} Mbps"))
    } else {
        ("lambat", format!("≈ {n} Mbps — mungkin lewat WiFi atau kabel 100 Mbps"))
    }
}

/// Laptop 2 → laptop utama: bagian uji yang diukur laptop utama. Waktu diambil dari header sampai badan selesai
/// (laptop 2 baru mengirim setelah muatan dibuat dan ditandatangani), jadi yang terukur hanya jalur jaringan.
pub(crate) async fn speed_test(st: &AppState, mb: u64) -> Result<Value, String> {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let mb = mb.clamp(1, MAX_SPEED_MB);
    let h = lan::helper(st).await.ok_or("Laptop 2 tidak terhubung.")?;
    if h.caps["v"].as_u64().unwrap_or(1) < 2 {
        return Err("Laptop 2 memakai NeVa versi lama. Perbarui ke 2.5.0 untuk uji kecepatan.".into());
    }
    let _one = Gate::take(&RUNNING).ok_or("Uji kecepatan lain sedang berjalan.")?;
    let body = serde_json::to_vec(&json!({ "mb": mb })).map_err(|e| e.to_string())?;
    let (data, xfer) = lan::call_timed(h.addr, &h.key, reqwest::Method::POST, "/lan/net/speed", body, Duration::from_secs(90)).await?;
    let (claimed, _gen_ms) = speed_tail(&data).ok_or("Balasan uji kecepatan tidak dikenal.")?;
    let bytes = data.len() as u64;
    if bytes < claimed {
        return Err("Balasan uji kecepatan terpotong.".into());
    }
    let secs = xfer.as_secs_f64().max(0.001);
    let rate = mbps(bytes, secs);
    let (grade, message) = speed_message(rate);
    let ads = tokio::task::spawn_blocking(adapters).await.unwrap_or_default();
    let via = adapter_for_peer(&ads, h.addr.ip()).map(|a| a.kind.clone());
    Ok(json!({
        "ok": true, "mb": mb, "bytes": bytes, "secs": (secs * 1000.0).round() / 1000.0, "mbps": rate.round() as u64,
        "latencyMs": h.ms, "grade": grade, "message": message, "via": via,
    }))
}

// ================================================================ sisi laptop 2: rute /lan/net/* dan /lan/prov/*

/// Rute sisi laptop 2 (`/lan/net/*`, `/lan/prov/*`). Masuk ke router mode pembantu di belakang `guard`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/lan/net/speed", post(h_speed))
        .route("/lan/net/info", post(h_info))
        .route("/lan/prov/start", post(h_prov_start))
        .route("/lan/prov/status", post(h_prov_status))
        .route("/lan/prov/cancel", post(h_prov_cancel))
}

fn json_ok(mut v: Value) -> Response {
    if let Value::Object(m) = &mut v {
        m.insert("ok".into(), Value::Bool(true));
    }
    Json(v).into_response()
}

async fn h_speed(body: Bytes) -> Response {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let Some(mb) = b["mb"].as_u64().filter(|m| (1..=MAX_SPEED_MB).contains(m)) else {
        return json_error(StatusCode::BAD_REQUEST, "Isi mb: angka 1 sampai 64.");
    };
    let Some(_one) = Gate::take(&RUNNING) else {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "Uji kecepatan lain sedang berjalan.");
    };
    let mut job = lan::Job::begin("uji kecepatan");
    match tokio::task::spawn_blocking(move || speed_body(mb)).await {
        Ok(data) => {
            job.ok = true;
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], data).into_response()
        }
        Err(_) => {
            job.note = Some("Gagal membuat muatan uji.".into());
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "Gagal membuat muatan uji.")
        }
    }
}

/// Isi laporan jaringan (adaptor, firewall, jaringan Public) untuk laptop ini.
async fn local_report(port: u16, fresh: bool) -> (Vec<Adapter>, Value) {
    let (ads, profiles) = tokio::task::spawn_blocking(move || (if fresh { adapters_fresh() } else { adapters() }, connection_profiles())).await.unwrap_or_default();
    let exe = exe_path();
    let public = public_cable_nets(&ads, &profiles);
    let report = json!({
        "firewall": firewall_state(),
        "firewallCmd": firewall_command(port, &exe),
        "publicNets": public,
        "privateCmd": public.first().map(|n| private_profile_command(n)),
    });
    (ads, report)
}

async fn h_info(State(st): State<AppState>) -> Response {
    let port = lan::port_of(&st.store.load_settings());
    let (ads, mut report) = local_report(port, false).await;
    if let Value::Object(m) = &mut report {
        m.insert("adapters".into(), serde_json::to_value(&ads).unwrap_or(Value::Null));
    }
    json_ok(report)
}

fn chosen_items(b: &Value) -> Vec<String> {
    b["items"].as_array().map(|a| a.iter().filter_map(Value::as_str).take(16).map(String::from).collect()).unwrap_or_default()
}

async fn h_prov_start(State(st): State<AppState>, body: Bytes) -> Response {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut chosen = chosen_items(&b);
    if chosen.is_empty() {
        chosen = crate::provision::wanted_for_helper().iter().map(|s| s.to_string()).collect();
    }
    match crate::provision::start(&st, &chosen) {
        Ok(v) => {
            lan::log_note("info", "Pemasangan kelengkapan dimulai dari laptop utama");
            json_ok(v)
        }
        Err(e) => json_error(e.status, &e.error),
    }
}

async fn h_prov_status(State(st): State<AppState>) -> Response {
    let st2 = st.clone();
    match tokio::task::spawn_blocking(move || crate::provision::snapshot(&st2, true)).await {
        Ok(v) => json_ok(v),
        Err(_) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "Gagal membaca status pemasangan."),
    }
}

async fn h_prov_cancel() -> Response {
    lan::log_note("info", "Pemasangan kelengkapan dibatalkan dari laptop utama");
    json_ok(crate::provision::cancel())
}

// ================================================================ sisi laptop utama: /api/lan/net, /api/lan/net/speed, /api/lan/helper/provision

fn safe_name_or(list: &[Adapter], kind: &str) -> String {
    list.iter().find(|a| a.kind == kind && a.up).map(|a| safe_adapter_name(&a.name)).unwrap_or_else(|| "Ethernet".to_string())
}

/// Ringkasan jaringan untuk wizard kabel dan panel adaptor.
pub(crate) async fn api_net(State(st): State<AppState>, Query(q): Query<std::collections::HashMap<String, String>>) -> Res {
    let s = st.store.load_settings();
    let share = s["lan"]["share"].as_bool() == Some(true);
    let (ads, local) = local_report(lan::port_of(&s), q.get("fresh").is_some_and(|v| v == "1")).await;
    let h = lan::helper(&st).await;

    // Adaptor dan firewall laptop 2 (hanya bila terhubung dan protokolnya v2).
    let (mut h_ads, mut h_info, mut h_note) = (Vec::<Adapter>::new(), Value::Null, Value::Null);
    if let Some(h) = &h {
        if h.caps["v"].as_u64().unwrap_or(1) >= 2 {
            match lan::call(h.addr, &h.key, reqwest::Method::POST, "/lan/net/info", b"{}".to_vec(), Duration::from_secs(10)).await {
                Ok(d) => {
                    let j: Value = serde_json::from_slice(&d).unwrap_or(Value::Null);
                    h_ads = serde_json::from_value(j["adapters"].clone()).unwrap_or_default();
                    h_info = j;
                }
                Err(e) => h_note = Value::String(e),
            }
        } else {
            h_note = Value::String("Laptop 2 memakai NeVa versi lama; perbarui ke 2.5.0.".into());
        }
    }

    // Kode tersimpan memakai IP WiFi padahal kabel tersedia?
    let saved_ip = s["lan"]["helper"].as_str().and_then(|c| c.split_once('#')).and_then(|(a, _)| a.parse::<std::net::SocketAddr>().map(|x| x.ip()).or_else(|_| a.parse::<IpAddr>()).ok());
    let code_kind = saved_ip.and_then(|ip| adapter_for_peer(&ads, ip)).map(|a| a.kind.clone());
    let cable_up = ads.iter().any(|a| a.kind == "kabel" && a.up);
    let warn_wifi = code_kind.as_deref() == Some("wifi") && cable_up;

    let role = if share { "helper" } else { "main" };
    let (this_ip, other_ip) = if share { (CABLE_HELPER_IP, CABLE_MAIN_IP) } else { (CABLE_MAIN_IP, CABLE_HELPER_IP) };
    let (this_name, other_name) = (safe_name_or(&ads, "kabel"), safe_name_or(&h_ads, "kabel"));
    Ok(Json(json!({
        "adapters": ads,
        "helperAdapters": h_ads,
        "helperConnected": h.is_some(),
        "helperNote": h_note,
        "firewall": local["firewall"], "firewallCmd": local["firewallCmd"],
        "publicNets": local["publicNets"], "privateCmd": local["privateCmd"],
        "helperFirewall": h_info["firewall"], "helperFirewallCmd": h_info["firewallCmd"],
        "helperPublicNets": h_info["publicNets"], "helperPrivateCmd": h_info["privateCmd"],
        "prefer": prefer_of(&s),
        "codeKind": code_kind, "warnWifi": warn_wifi,
        "setup": {
            "role": role, "mask": CABLE_MASK, "thisIp": this_ip, "otherIp": other_ip,
            "thisAdapter": this_name, "otherAdapter": other_name,
            "cmdThis": netsh_ip_command(&this_name, this_ip, CABLE_MASK),
            "cmdOther": netsh_ip_command(&other_name, other_ip, CABLE_MASK),
            "cmdUndo": netsh_dhcp_command(&this_name),
        },
    })))
}

pub(crate) async fn api_speed(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mb = b["mb"].as_u64().unwrap_or(32);
    speed_test(&st, mb).await.map(Json).map_err(ApiError::bad)
}

/// Teruskan ke laptop 2 (harus terhubung dan v2). Galat jaringan menjadi pesan Indonesia.
async fn to_helper(st: &AppState, path: &str, body: Value, secs: u64) -> Res {
    let h = lan::helper(st).await.ok_or_else(|| ApiError::bad("Laptop 2 tidak terhubung."))?;
    if h.caps["v"].as_u64().unwrap_or(1) < 2 {
        return Err(ApiError::bad("Laptop 2 memakai NeVa versi lama. Perbarui ke 2.5.0 untuk memasang kelengkapan dari sini."));
    }
    let d = lan::call(h.addr, &h.key, reqwest::Method::POST, path, serde_json::to_vec(&body).unwrap_or_default(), Duration::from_secs(secs)).await.map_err(ApiError::bad)?;
    Ok(Json(serde_json::from_slice(&d).unwrap_or(Value::Null)))
}

pub(crate) async fn api_prov_status(State(st): State<AppState>) -> Res {
    to_helper(&st, "/lan/prov/status", json!({}), 15).await
}

pub(crate) async fn api_prov_start(State(st): State<AppState>, body: Bytes) -> Res {
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    to_helper(&st, "/lan/prov/start", json!({ "items": chosen_items(&b) }), 30).await
}

pub(crate) async fn api_prov_cancel(State(st): State<AppState>) -> Res {
    to_helper(&st, "/lan/prov/cancel", json!({}), 15).await
}

// ================================================================ tes

#[cfg(test)]
mod tests {
    use super::*;

    const WIN_EN: &str = r#"[
      {"Name":"Ethernet","Desc":"Realtek PCIe GbE Family Controller","Media":"802.3","Medium":"14","Status":"Up","Hw":true,"IP":"192.168.1.20","Prefix":24},
      {"Name":"Wi-Fi","Desc":"Intel(R) Wi-Fi 6 AX201 160MHz","Media":"Native 802.11","Medium":"9","Status":"Up","Hw":true,"IP":"192.168.0.15","Prefix":24},
      {"Name":"vEthernet (WSL)","Desc":"Hyper-V Virtual Ethernet Adapter","Media":"Unspecified","Medium":"0","Status":"Up","Hw":false,"IP":"172.28.16.1","Prefix":20},
      {"Name":"Bluetooth Network Connection","Desc":"Bluetooth Device (Personal Area Network)","Media":"Unspecified","Medium":"0","Status":"Disconnected","Hw":true,"IP":"169.254.9.9","Prefix":16}
    ]"#;

    // Windows berbahasa Indonesia: nama adaptor dan status bisa berbeda; objek tunggal (bukan larik) juga mungkin.
    const WIN_ID: &str = "\u{feff}{\"Name\":\"Koneksi Area Lokal\",\"Desc\":\"Adaptor Jaringan\",\"Media\":\"Unspecified\",\"Medium\":14,\"Status\":\"Aktif\",\"Hw\":true,\"IP\":\"169.254.33.7\",\"Prefix\":16}";

    #[test]
    fn parser_adaptor_inggris_dan_klasifikasi() {
        let v = parse_adapters(WIN_EN);
        assert_eq!(v.len(), 4);
        let kinds: Vec<&str> = v.iter().map(|a| a.kind.as_str()).collect();
        assert_eq!(kinds, ["kabel", "wifi", "lain", "lain"]);
        assert!(v[0].up && v[1].up && !v[3].up);
        assert_eq!((v[0].ip.as_str(), v[0].prefix), ("192.168.1.20", 24));
        assert!(v[3].link_local && !v[0].link_local);
    }

    #[test]
    fn parser_adaptor_indonesia_objek_tunggal_dan_sampah() {
        let v = parse_adapters(WIN_ID);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, "kabel", "medium 14 (angka) = 802.3");
        assert!(v[0].up && v[0].link_local);
        for bad in ["", "bukan json", "null", "42", "[{\"Name\":\"x\",\"IP\":\"bukan-ip\"}]"] {
            assert!(parse_adapters(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn klasifikasi_virtual_dan_wifi_lebih_dulu_dari_kabel() {
        assert_eq!(classify("Wi-Fi", "Wireless LAN adapter", "Native 802.11", "9", Some(true)), "wifi");
        assert_eq!(classify("Ethernet 2", "TAP-Windows Adapter V9", "802.3", "14", Some(true)), "lain");
        assert_eq!(classify("Ethernet", "Intel Ethernet", "802.3", "14", Some(false)), "lain");
        assert_eq!(classify("Tailscale", "Tailscale Tunnel", "Unspecified", "0", Some(true)), "lain");
        assert_eq!(classify("Jaringan Nirkabel", "Adapter", "Unspecified", "0", None), "wifi");
        assert_eq!(classify("Entah", "Entah", "Unspecified", "0", None), "lain");
    }

    #[test]
    fn parser_ip_addr_linux() {
        let t = "1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 10.0.0.5/24 brd 10.0.0.255 scope global eth0\n3: wlan0    inet 192.168.0.9/24 brd 192.168.0.255 scope global wlan0\n4: docker0    inet 172.17.0.1/16 scope global docker0\n";
        let v = parse_ip_addr(t);
        assert_eq!(v.iter().map(|a| (a.name.as_str(), a.kind.as_str())).collect::<Vec<_>>(), [("eth0", "kabel"), ("wlan0", "wifi"), ("docker0", "lain")]);
    }

    fn ad(name: &str, kind: &str, ip: &str, prefix: u8, up: bool) -> Adapter {
        mk_adapter(name, kind, ip.parse().unwrap(), prefix, up)
    }

    #[test]
    fn urutan_kabel_dulu_dan_penyaringan() {
        let list = vec![
            ad("Wi-Fi", "wifi", "192.168.0.15", 24, true),
            ad("vEthernet", "lain", "172.28.16.1", 20, true),
            ad("Ethernet", "kabel", "192.168.1.20", 24, true),
            ad("Mati", "kabel", "192.168.5.5", 24, false),
            ad("Publik", "wifi", "8.8.4.4", 24, true),
            ad("Sama", "lain", "192.168.1.20", 24, true),
            ad("Otomatis", "kabel", "169.254.1.2", 16, true),
        ];
        let o = order_adapters(list.clone(), "kabel", None);
        assert_eq!(o.iter().map(|a| a.ip.as_str()).collect::<Vec<_>>(), ["192.168.1.20", "169.254.1.2", "192.168.0.15", "172.28.16.1"]);
        // auto: IP pilihan sistem (WiFi) dulu, sisanya kabel → wifi → lain
        let o = order_adapters(list, "auto", Some("192.168.0.15".parse().unwrap()));
        assert_eq!(o[0].ip, "192.168.0.15");
        assert_eq!(o[1].kind, "kabel");
    }

    #[test]
    fn preferensi_bawaan_kabel() {
        assert_eq!(prefer_of(&json!({})), "kabel");
        assert_eq!(prefer_of(&json!({ "lan": { "prefer": "auto" } })), "auto");
        assert_eq!(prefer_of(&json!({ "lan": { "prefer": "ngawur" } })), "kabel");
    }

    #[test]
    fn alamat_siaran_dari_ip_dan_prefix() {
        let b = |ip: &str, p| broadcast_addr(ip.parse().unwrap(), p).map(|a| a.to_string());
        assert_eq!(b("192.168.1.20", 24).as_deref(), Some("192.168.1.255"));
        assert_eq!(b("192.168.1.20", 16).as_deref(), Some("192.168.255.255"));
        assert_eq!(b("10.1.2.3", 8).as_deref(), Some("10.255.255.255"));
        assert_eq!(b("172.28.16.1", 20).as_deref(), Some("172.28.31.255"));
        assert_eq!(b("169.254.9.9", 16).as_deref(), Some("169.254.255.255"));
        assert_eq!(b("192.168.1.20", 32), None);
        assert_eq!(b("192.168.1.20", 31), None);
        assert_eq!(b("192.168.1.20", 0), None);
    }

    #[test]
    fn target_siaran_per_adaptor_kabel_dulu() {
        let list = vec![ad("Wi-Fi", "wifi", "192.168.0.15", 24, true), ad("Ethernet", "kabel", "192.168.1.20", 24, true)];
        let t = broadcast_targets(list);
        assert_eq!(t[0], ("192.168.1.20".parse().unwrap(), "192.168.1.255".parse().unwrap()));
        assert_eq!(t[1].1, "192.168.0.255".parse::<Ipv4Addr>().unwrap());
    }

    #[test]
    fn jalur_sambungan_dari_subnet() {
        let list = vec![ad("Wi-Fi", "wifi", "192.168.0.15", 24, true), ad("Ethernet", "kabel", "192.168.1.10", 24, true)];
        let kind = |ip: &str| adapter_for_peer(&list, ip.parse().unwrap()).map(|a| a.kind.as_str());
        assert_eq!(kind("192.168.1.20"), Some("kabel"));
        assert_eq!(kind("192.168.0.99"), Some("wifi"));
        assert_eq!(kind("10.9.9.9"), None);
        assert_eq!(kind("::1"), None);
        assert!(same_subnet("169.254.1.1".parse().unwrap(), "169.254.200.2".parse().unwrap(), 16));
        assert!(!same_subnet("192.168.1.1".parse().unwrap(), "192.168.2.1".parse().unwrap(), 24));
    }

    #[test]
    fn profil_jaringan_public_pada_kabel() {
        let p = parse_profiles("[{\"Alias\":\"Ethernet\",\"Category\":\"Public\"},{\"Alias\":\"Wi-Fi\",\"Category\":\"Private\"}]");
        let list = vec![ad("Ethernet", "kabel", "192.168.1.20", 24, true), ad("Wi-Fi", "wifi", "192.168.0.15", 24, true)];
        assert_eq!(public_cable_nets(&list, &p), ["Ethernet"]);
        assert!(public_cable_nets(&list, &parse_profiles("[{\"Alias\":\"Ethernet\",\"Category\":1}]")).is_empty());
        assert_eq!(parse_profiles("{\"Alias\":\"X\",\"Category\":0}"), [("X".to_string(), "0".to_string())]);
    }

    #[test]
    fn perintah_netsh_tanpa_dijalankan() {
        assert_eq!(netsh_ip_command("Ethernet", "192.168.1.10", "255.255.255.0"), "netsh interface ipv4 set address name=\"Ethernet\" static 192.168.1.10 255.255.255.0");
        // nama berbahaya (kutip, $, backtick) tidak boleh masuk ke perintah yang akan disalin
        for bad in ["Eth\"; calc; \"", "x$(calc)", "a`b", ""] {
            assert_eq!(safe_adapter_name(bad), "Ethernet", "{bad}");
        }
        assert_eq!(safe_adapter_name("Ethernet 2"), "Ethernet 2");
        assert!(netsh_dhcp_command("Ethernet").ends_with("source=dhcp"));
        let a = netsh_rule_args("TCP", 8899, "C:\\Neva Agents\\neva-agents.exe");
        assert_eq!(&a[..5], ["advfirewall", "firewall", "add", "rule", "name=NeVa LAN"]);
        assert!(a.contains(&"protocol=TCP".to_string()) && a.contains(&"localport=8899".to_string()) && a.contains(&"profile=any".to_string()));
        assert_eq!(a.last().unwrap(), "program=C:\\Neva Agents\\neva-agents.exe");
        let c = firewall_command(8899, "C:\\Neva Agents\\neva-agents.exe");
        assert_eq!(c.matches("netsh advfirewall").count(), 3);
        assert_eq!(c.matches("remoteip=localsubnet,100.64.0.0/10").count(), 2);
        assert!(c.contains("protocol=UDP") && c.contains("program=\"C:\\Neva Agents\\neva-agents.exe\""));
        assert!(!netsh_rule_args("UDP", 8899, "").iter().any(|x| x.starts_with("program=")));
        assert!(private_profile_command("Ethernet").contains("-NetworkCategory Private"));
    }

    #[test]
    fn aturan_firewall_dikenali_dari_keluaran_netsh() {
        let exe = "C:\\Neva\\neva-agents.exe";
        let out = "Rule Name: NeVa LAN\nProtocol: TCP\nLocalPort: 8899\nRemoteIP: LocalSubnet,100.64.0.0/10\nProgram: C:\\Neva\\neva-agents.exe\n\nRule Name: NeVa LAN\nProtocol: UDP\nLocalPort: 8899\nRemoteIP: LocalSubnet,100.64.0.0/10\nProgram: c:\\neva\\NEVA-AGENTS.exe\n";
        assert!(rule_ok(out, 8899, exe));
        assert!(!rule_ok(&out.replace("LocalSubnet,100.64.0.0/10", "Any"), 8899, exe), "aturan lama yang longgar diganti");
        assert!(!rule_ok(out, 9000, exe), "port lain");
        assert!(!rule_ok(out, 8899, "D:\\lain.exe"), "program lain");
        assert!(!rule_ok("No rules match the specified criteria.", 8899, exe));
    }

    #[test]
    fn hitung_mbps_dan_pesan() {
        assert_eq!(mbps(125_000_000, 1.0).round() as u64, 1000);
        assert_eq!(mbps(10, 0.0), 0.0);
        assert_eq!(speed_message(940.4).0, "gigabit");
        assert_eq!(speed_message(940.4).1, "≈ 940 Mbps (kabel Gigabit)");
        assert_eq!(speed_message(300.0).0, "cepat");
        let (g, m) = speed_message(87.0);
        assert_eq!(g, "lambat");
        assert!(m.contains("WiFi") && m.contains("100 Mbps"));
    }

    #[test]
    fn badan_uji_kecepatan_batas_dan_ujung() {
        let b = speed_body(1);
        assert!(b.len() > 1024 * 1024 && b.len() < 1024 * 1024 + 128);
        let v: Value = serde_json::from_slice(&b).expect("harus JSON sah");
        assert_eq!(v["ok"], json!(true));
        assert_eq!(v["bytes"], json!(1024 * 1024));
        assert_eq!(v["pad"].as_str().unwrap().len(), 1024 * 1024);
        let (bytes, _ms) = speed_tail(&b).unwrap();
        assert_eq!(bytes, 1024 * 1024);
        assert!(speed_tail(b"{\"ok\":false}").is_none());
        // di luar batas tetap dijepit, bukan membuat muatan raksasa
        assert!(speed_body(0).len() < 2 * 1024 * 1024);
        assert!(speed_body(1000).len() < (MAX_SPEED_MB as usize + 1) * 1024 * 1024);
    }

    #[test]
    fn gerbang_satu_uji_sekaligus() {
        static F: AtomicBool = AtomicBool::new(false);
        let a = Gate::take(&F).expect("pertama boleh");
        assert!(Gate::take(&F).is_none(), "kedua ditolak");
        drop(a);
        assert!(Gate::take(&F).is_some(), "setelah selesai boleh lagi");
    }

    #[test]
    fn deteksi_tidak_panik_dan_cache_konsisten() {
        let a = adapters_fresh();
        let b = adapters();
        assert_eq!(a, b);
        for x in &a {
            assert!(x.prefix <= 32 && x.v4().is_some(), "{x:?}");
        }
    }

    #[test]
    fn run_capture_batas_waktu_dan_kode_keluar() {
        if cfg!(unix) {
            assert_eq!(run_capture("sh", &["-c", "echo halo"], 2).as_deref().map(str::trim), Some("halo"));
            assert!(run_capture("sh", &["-c", "exit 3"], 2).is_none());
            let t0 = Instant::now();
            assert!(run_capture("sh", &["-c", "sleep 5"], 1).is_none());
            assert!(t0.elapsed() < Duration::from_secs(4), "harus dimatikan saat batas waktu");
        }
        assert!(run_capture("program-yang-tidak-ada-neva", &[], 1).is_none());
    }
}
