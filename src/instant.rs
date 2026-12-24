//! Perintah instan OpenHand tanpa model. Tata perintah diadaptasi dari `instant.py` dan cara gerbang izinnya
//! dari Freefall (MIT, github.com/walidboulanouar/freefall). Mata dan tangan: DeskDive. Aturan: izin NeVa.
use serde_json::{json, Value};

/// Hidup hanya setelah tombol OpenHand diklik; mati saat keluar Standby atau aplikasi ditutup.
pub static HAND_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, PartialEq)]
pub enum Instant {
    /// Aksi `desktop_act`. `safe` = hanya navigasi (tidak mengubah atau mengirim apa pun).
    Act { action: Value, safe: bool },
    /// Buka aplikasi lewat peluncur NeVa.
    Open(String),
    /// Buka alamat di peramban bawaan. Hanya alamat dari daftar di `web` (teks ucapan selalu disandikan).
    Url(String),
    /// Tombol media Windows (putar/jeda, lagu berikutnya, volume).
    Media(u8),
    /// Putar video pertama hasil pencarian YouTube (isi: kata pencarian tersandi).
    Play(String),
}

/// "putar musik", "lagu berikutnya", "putar lagu X di youtube". Spotify dengan judul diserahkan ke model.
fn music(low: &str) -> Option<Instant> {
    let media = |k: u8| Some(Instant::Media(k));
    match low {
        "putar musik" | "putar lagu" | "mulai musik" | "mainkan musik" | "play music" | "lanjutkan musik" | "jeda musik" | "pause musik" | "pause" | "jeda" | "stop musik" => return media(179),
        "lagu berikutnya" | "next lagu" | "ganti lagu" | "skip" => return media(176),
        "lagu sebelumnya" => return media(177),
        "volume naik" | "besarkan volume" | "keraskan" => return media(175),
        "volume turun" | "kecilkan volume" | "pelankan" => return media(174),
        "senyapkan" | "mute" => return media(173),
        _ => {}
    }
    let q = ["putar ", "mainkan ", "play "].iter().find_map(|p| low.strip_prefix(p))?;
    if q.split_whitespace().any(|w| ["spotify", "lalu", "terus", "kemudian", "file", "berkas", "folder"].contains(&w)) {
        return None;
    }
    let q = q.strip_suffix(" di youtube").unwrap_or(q);
    let q = q.strip_prefix("lagu ").or_else(|| q.strip_prefix("musik ")).unwrap_or(q).trim();
    if q.is_empty() { None } else { Some(Instant::Play(encode(q))) }
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// "telfon 0812…" membuka penelepon (Phone Link), "wa 0812…" membuka obrolannya. Nama kontak diserahkan ke model.
fn phone(low: &str) -> Option<Instant> {
    let (rest, wa) = if let Some(r) = ["telfon ", "telepon ", "telpon "].iter().find_map(|p| low.strip_prefix(p)) {
        (r, false)
    } else {
        (low.strip_prefix("wa ").or_else(|| low.strip_prefix("chat wa "))?, true)
    };
    if !rest.chars().all(|c| c.is_ascii_digit() || "+ -".contains(c)) {
        return None;
    }
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 8 || digits.len() > 15 {
        return None;
    }
    let intl = digits.strip_prefix('0').map(|d| format!("62{d}")).unwrap_or(digits);
    Some(Instant::Url(if wa { format!("whatsapp://send?phone={intl}") } else { format!("tel:+{intl}") }))
}

/// "buka gmaps", "cari X di internet", "rute ke X".
fn web(low: &str) -> Option<Instant> {
    let url = |u: String| Some(Instant::Url(u));
    if let Some(site) = low.strip_prefix("buka ").or_else(|| low.strip_prefix("open ")) {
        let u = match site {
            "google" => "https://www.google.com",
            "gmaps" | "google maps" | "maps" => "https://maps.google.com",
            "youtube" => "https://www.youtube.com",
            "gmail" => "https://mail.google.com",
            "google drive" => "https://drive.google.com",
            "translate" | "google translate" => "https://translate.google.com",
            "github" => "https://github.com",
            "whatsapp web" | "wa web" => "https://web.whatsapp.com",
            "instagram" => "https://www.instagram.com",
            "tiktok" => "https://www.tiktok.com",
            "shopee" => "https://shopee.co.id",
            "tokopedia" => "https://www.tokopedia.com",
            "tradingview" => "https://www.tradingview.com",
            _ => return None,
        };
        return url(u.to_string());
    }
    if let Some(place) = low.strip_prefix("rute ke ") {
        return url(format!("https://www.google.com/maps/dir/?api=1&destination={}", encode(place.trim())));
    }
    let q = low.strip_prefix("cari ").or_else(|| low.strip_prefix("search "))?;
    // Perintah lanjutan atau pencarian di komputer/WhatsApp adalah tugas untuk model.
    if q.split_whitespace().any(|w| ["lalu", "terus", "kemudian", "file", "berkas", "folder", "komputer", "laptop", "kontak", "wa", "whatsapp", "repo", "pesan", "chat", "email"].contains(&w)) {
        return None;
    }
    let places = [
        (" di youtube", "https://www.youtube.com/results?search_query="),
        (" di google maps", "https://www.google.com/maps/search/?api=1&query="),
        (" di gmaps", "https://www.google.com/maps/search/?api=1&query="),
        (" di maps", "https://www.google.com/maps/search/?api=1&query="),
        (" di shopee", "https://shopee.co.id/search?keyword="),
        (" di tokopedia", "https://www.tokopedia.com/search?q="),
        (" di internet", "https://www.google.com/search?q="),
        (" di google", "https://www.google.com/search?q="),
    ];
    let (q, base) = places.iter().find_map(|(end, base)| q.strip_suffix(end).map(|q| (q, *base))).unwrap_or((q, "https://www.google.com/search?q="));
    let q = q.trim();
    if q.is_empty() { None } else { url(format!("{base}{}", encode(q))) }
}

/// Tombol yang akibatnya sulit dibatalkan: tidak pernah diklik tanpa model dan kartu izin.
fn risky_label(l: &str) -> bool {
    ["hapus", "delete", "remove", "buang", "kirim", "send", "bayar", "pay", "beli", "buy", "transfer", "order", "pesan sekarang", "checkout", "format", "uninstall", "reset", "submit", "publish", "posting"]
        .iter().any(|w| l.contains(w))
}

/// "klik X", "klik dua kali X", "klik kanan X": DeskDive mencari elemen bernama X di layar.
fn click(low: &str) -> Option<Instant> {
    let rest = low.strip_prefix("klik ").or_else(|| low.strip_prefix("click "))?;
    let (label, button, count) = if let Some(r) = rest.strip_prefix("dua kali ") {
        (r, "left", 2)
    } else if let Some(r) = rest.strip_prefix("kanan ") {
        (r, "right", 1)
    } else {
        (rest, "left", 1)
    };
    let label = label.strip_prefix("tombol ").unwrap_or(label).trim();
    if label.is_empty() || label.split_whitespace().count() > 4 || risky_label(label) {
        return None;
    }
    Some(Instant::Act { action: json!({ "click": { "target": { "query": label }, "button": button, "count": count } }), safe: false })
}

fn open_name(n: &str) -> Option<Instant> {
    let n = n.strip_prefix("aplikasi ").unwrap_or(n).trim();
    // Kalimat yang lebih dari nama aplikasi adalah tugas untuk model.
    let tasky = n.split_whitespace().any(|w| ["dan", "lalu", "terus", "di", "ke", "and", "then", "in", "to", "tab", "file", "berkas", "folder"].contains(&w));
    if n.is_empty() || n.split_whitespace().count() > 3 || tasky || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
        return None;
    }
    let app = match n {
        "google chrome" => "chrome",
        "kalkulator" | "calculator" => "calc",
        "file explorer" => "explorer",
        "edge" => "msedge",
        other => other,
    };
    Some(Instant::Open(app.to_string()))
}

pub fn parse(input: &str) -> Option<Instant> {
    let mut t = input.trim().trim_end_matches(['.', '!', '?']);
    for p in ["hai neva", "hey neva", "neva", "tolong", "coba"] {
        if t.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)) {
            t = t[p.len()..].trim_start_matches([' ', ',']);
        }
    }
    let low = t.to_lowercase();
    for p in ["ketik ", "type "] {
        if low.starts_with(p) {
            return Some(Instant::Act { action: json!({ "text": t.get(p.len()..)? }), safe: false });
        }
    }
    let key = |k: &[&str], safe: bool| Some(Instant::Act { action: json!({ "key": { "chord": k } }), safe });
    let scroll = |d: i32| Some(Instant::Act { action: json!({ "scroll": { "target": { "point": { "x": 0.5, "y": 0.5 } }, "delta": d } }), safe: true });
    if let Some(w) = phone(&low).or_else(|| music(&low)).or_else(|| web(&low)) {
        return Some(w);
    }
    match low.as_str() {
        "scroll down" | "scroll ke bawah" | "scroll bawah" | "gulir ke bawah" => scroll(-8),
        "scroll up" | "scroll ke atas" | "scroll atas" | "gulir ke atas" => scroll(8),
        "scroll down a bit" | "scroll ke bawah sedikit" => scroll(-3),
        "scroll up a bit" | "scroll ke atas sedikit" => scroll(3),
        "page down" | "halaman bawah" => key(&["pagedown"], true),
        "page up" | "halaman atas" => key(&["pageup"], true),
        "enter" | "tekan enter" | "klik enter" | "press enter" => key(&["enter"], false),
        "spasi" | "klik spasi" | "tekan spasi" => key(&["space"], false),
        "klik backspace" | "tekan backspace" => key(&["backspace"], false),
        "undo" | "urungkan" => key(&["ctrl", "z"], false),
        "tab baru" | "new tab" | "buka tab baru" => key(&["ctrl", "t"], true),
        "tab berikutnya" | "next tab" => key(&["ctrl", "tab"], true),
        "tab sebelumnya" | "previous tab" => key(&["ctrl", "shift", "tab"], true),
        "perbesar" | "zoom in" => key(&["ctrl", "="], true),
        "perkecil" | "zoom out" => key(&["ctrl", "-"], true),
        "escape" | "tekan escape" | "klik escape" | "tutup menu" | "batal" => key(&["escape"], true),
        "tab" | "tekan tab" => key(&["tab"], true),
        "panah atas" => key(&["up"], true),
        "panah bawah" => key(&["down"], true),
        "panah kiri" => key(&["left"], true),
        "panah kanan" => key(&["right"], true),
        "ganti jendela" | "pindah jendela" | "switch window" => key(&["alt", "tab"], true),
        "tampilkan desktop" | "show desktop" => key(&["win", "d"], true),
        "perkecil jendela" | "minimize" => key(&["win", "down"], true),
        "perbesar jendela" | "maximize" => key(&["win", "up"], true),
        "pilih semua" | "select all" => key(&["ctrl", "a"], true),
        "salin" | "copy" => key(&["ctrl", "c"], true),
        "tempel" | "paste" => key(&["ctrl", "v"], false),
        "simpan" | "save" => key(&["ctrl", "s"], false),
        "tutup tab" | "close tab" => key(&["ctrl", "w"], false),
        "tutup jendela" | "tutup aplikasi" | "close window" => key(&["alt", "f4"], false),
        "muat ulang" | "refresh" | "reload" => key(&["ctrl", "r"], true),
        "kembali" | "go back" => key(&["alt", "left"], true),
        "maju" | "go forward" => key(&["alt", "right"], true),
        s if s.starts_with("klik ") || s.starts_with("click ") => click(s),
        s => ["buka ", "bukakan ", "bukain ", "open ", "jalankan "].iter().find_map(|p| s.strip_prefix(p)).and_then(open_name),
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, Instant};
    #[test]
    fn perintah_instan() {
        assert!(matches!(parse("Hai Neva, scroll ke bawah."), Some(Instant::Act { safe: true, .. })));
        assert!(matches!(parse("ketik Halo Dunia"), Some(Instant::Act { safe: false, .. })));
        assert_eq!(parse("Hai Neva, buka Google Chrome"), Some(Instant::Open("chrome".into())));
        assert!(parse("buka chrome lalu cari harga emas").is_none());
        assert!(parse("buka calc; del x").is_none());
        assert!(parse("scroll ke bawah sampai ketemu harga").is_none());
        assert!(matches!(parse("klik kanan Unduhan"), Some(Instant::Act { safe: false, .. })));
        assert!(parse("klik tombol Kirim").is_none());
        assert!(matches!(parse("tutup jendela"), Some(Instant::Act { safe: false, .. })));
        assert!(matches!(parse("klik spasi"), Some(Instant::Act { safe: false, .. })));
        assert!(matches!(parse("klik enter"), Some(Instant::Act { safe: false, .. })));
        assert_eq!(parse("Hai Neva, buka gmaps"), Some(Instant::Url("https://maps.google.com".into())));
        assert_eq!(parse("cari harga emas di internet"), Some(Instant::Url("https://www.google.com/search?q=harga%20emas".into())));
        assert_eq!(parse("cari kopi & roti di gmaps"), Some(Instant::Url("https://www.google.com/maps/search/?api=1&query=kopi%20%26%20roti".into())));
        assert!(parse("cari berkas laporan").is_none());
        assert!(parse("cari lagu lalu putar").is_none());
        assert_eq!(parse("mulai musik"), Some(Instant::Media(179)));
        assert_eq!(parse("putar lagu sial di youtube"), Some(Instant::Play("sial".into())));
        assert!(parse("putar lagu sial di spotify").is_none());
        assert_eq!(parse("telfon 0812-3456-7890"), Some(Instant::Url("tel:+6281234567890".into())));
        assert_eq!(parse("wa 081234567890"), Some(Instant::Url("whatsapp://send?phone=6281234567890".into())));
        assert!(parse("telfon budi").is_none());
        assert!(parse("é").is_none());
    }
}
