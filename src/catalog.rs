//! Katalog bawaan: sumber skill (5) dan aplikasi yang bisa dihubungkan (20) — isi identik dengan `server/catalog.js`.
//! Satu-satunya perbedaan: server MCP Cursor dijalankan lewat biner ini sendiri (`neva-agents --mcp-cursor`), bukan `node cursor.mjs`.

use std::sync::OnceLock;

use serde_json::Value;

static CATALOG: OnceLock<Value> = OnceLock::new();

pub fn catalog() -> &'static Value {
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("catalog.json")).expect("catalog.json rusak"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isi_katalog_lengkap() {
        let c = catalog();
        assert_eq!(c["skills"].as_array().unwrap().len(), 5);
        assert_eq!(c["apps"].as_array().unwrap().len(), 20);
        let cur = c["apps"].as_array().unwrap().iter().find(|a| a["id"] == "cursor").unwrap();
        assert_eq!(cur["config"]["args"][0], "--mcp-cursor");
    }
}
