//! Perintah instan OpenHand tanpa model: idenya dari `instant.py` di Freefall (MIT), dijalankan lewat DeskDive.
use serde_json::{json, Value};

pub fn parse(input: &str) -> Option<Value> {
    let mut t = input.trim().trim_end_matches(['.', '!', '?']);
    for p in ["hai neva", "hey neva", "neva", "tolong"] {
        if t.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)) {
            t = t[p.len()..].trim_start_matches([' ', ',']);
        }
    }
    let low = t.to_lowercase();
    for p in ["ketik ", "type "] {
        if low.starts_with(p) {
            return Some(json!({ "text": t.get(p.len()..)? }));
        }
    }
    let key = |k: &[&str]| Some(json!({ "key": { "chord": k } }));
    let scroll = |d: i32| Some(json!({ "scroll": { "target": { "point": { "x": 0.5, "y": 0.5 } }, "delta": d } }));
    match low.as_str() {
        "scroll down" | "scroll ke bawah" | "scroll bawah" | "gulir ke bawah" => scroll(-8),
        "scroll up" | "scroll ke atas" | "scroll atas" | "gulir ke atas" => scroll(8),
        "scroll down a bit" | "scroll ke bawah sedikit" => scroll(-3),
        "scroll up a bit" | "scroll ke atas sedikit" => scroll(3),
        "enter" | "tekan enter" | "press enter" => key(&["enter"]),
        "tab baru" | "new tab" | "buka tab baru" => key(&["ctrl", "t"]),
        "tab berikutnya" | "next tab" => key(&["ctrl", "tab"]),
        "tab sebelumnya" | "previous tab" => key(&["ctrl", "shift", "tab"]),
        "perbesar" | "zoom in" => key(&["ctrl", "="]),
        "perkecil" | "zoom out" => key(&["ctrl", "-"]),
        "kembali" | "go back" => key(&["alt", "left"]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn perintah_instan() {
        assert_eq!(super::parse("Hai Neva, scroll ke bawah.").unwrap()["scroll"]["delta"], -8);
        assert_eq!(super::parse("ketik Halo Dunia").unwrap()["text"], "Halo Dunia");
        assert!(super::parse("scroll ke bawah sampai ketemu harga").is_none());
        assert!(super::parse("é").is_none());
    }
}
