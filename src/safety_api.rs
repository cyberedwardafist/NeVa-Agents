//! Gerbang keamanan untuk alamat API model dan konektor bawaan (port dari `server/safety.js`, baris 187–240).
//! Memakai `safety::{scan_url, sensitive_path, finding, make_report}` yang sudah ada.

use regex::Regex;
use serde_json::Value;

use crate::safety::{finding, make_report, scan_url, sensitive_path, DANGER, WARN};

const SHELLS: [&str; 15] = ["sh", "bash", "zsh", "dash", "fish", "csh", "ksh", "cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "rundll32", "regsvr32"];
const ADMIN: [&str; 4] = ["sudo", "su", "doas", "runas"];
const NETTOOLS: [&str; 12] = ["curl", "wget", "certutil", "bitsadmin", "nc", "ncat", "netcat", "telnet", "ftp", "tftp", "scp", "ssh"];

/// Nama program yang diharapkan per konektor (`BIN_EXPECT` di Node).
fn bin_expect(app_id: &str) -> Option<&'static [&'static str]> {
    match app_id {
        "upscayl" => Some(&["upscayl-bin", "upscayl"]),
        "buzz" => Some(&["buzz"]),
        _ => None,
    }
}

/// Setara `cmdBase` di safety.js: nama berkas tanpa folder dan tanpa ekstensi eksekusi umum.
fn cmd_base(cmd: &str) -> String {
    let b = cmd.replace('\\', "/");
    let b = b.rsplit('/').next().unwrap_or("").to_lowercase();
    Regex::new(r"\.(exe|cmd|bat|com|ps1)$").unwrap().replace(&b, "").into_owned()
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Gabung dangkal `existing` lalu `values` (nilai belakangan menang), seperti `{ ...existing, ...values }`.
fn merged(existing: &Value, values: &Value) -> Value {
    let mut m = serde_json::Map::new();
    for src in [existing, values] {
        if let Some(o) = src.as_object() {
            for (k, v) in o {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(m)
}

/// Pemeriksaan isian konektor bawaan (AnythingLLM, ComfyUI, Upscayl, Buzz).
pub fn scan_connector(app: &Value, values: &Value, existing: &Value) -> Vec<Value> {
    let v = merged(existing, values);
    let app_name = text(app, "name");
    let app_id = text(app, "id");
    let label = |k: &str| -> String {
        app["fields"]
            .as_array()
            .and_then(|fs| fs.iter().find(|f| f["key"].as_str() == Some(k)))
            .and_then(|f| f["label"].as_str())
            .unwrap_or(k)
            .to_string()
    };
    let mut out: Vec<Value> = Vec::new();

    let url = text(&v, "url");
    if !url.is_empty() {
        let has_secret = v["apiKey"].as_str().map(|k| !k.is_empty()).unwrap_or(false);
        out.extend(scan_url(&url, &label("url"), has_secret));
    }

    let bin_raw = text(&v, "binary");
    if !bin_raw.is_empty() {
        let b = bin_raw.trim().to_string();
        let base = cmd_base(&b);
        let exp = bin_expect(&app_id);
        let script_ext = Regex::new(r"(?i)\.(bat|cmd|ps1|vbs|vbe|wsf|hta|js|mjs|sh|py|lnk|scr|msi|jar)$").unwrap();
        let lbl = label("binary");
        if SHELLS.contains(&base.as_str()) || ADMIN.contains(&base.as_str()) || NETTOOLS.contains(&base.as_str()) {
            out.push(finding(DANGER, &lbl, &b, &format!("Yang akan dijalankan adalah {base}, bukan program {app_name}. Lewat sini perintah apa pun bisa dijalankan."), None));
        } else if script_ext.is_match(&b) {
            out.push(finding(DANGER, &lbl, &b, &format!("Ini berkas skrip/penginstal, bukan program {app_name}, dan akan dijalankan setiap konektor dipakai."), None));
        } else if let Some(exp) = exp.filter(|e| !e.contains(&base.as_str())) {
            out.push(finding(
                WARN,
                &lbl,
                &b,
                &format!("Nama programnya “{base}”, bukan {}. NeVa akan menjalankan berkas ini setiap konektor dipakai; pastikan ini memang program {app_name} asli.", exp[0]),
                None,
            ));
        }
        if Regex::new(r"(?i)(^|[\\/])(temp|tmp|downloads?)([\\/]|$)").unwrap().is_match(&b) {
            out.push(finding(WARN, &lbl, &b, "Berkas ada di folder sementara/Unduhan: lokasi yang mudah diganti dan sering dipakai malware.", None));
        }
        if let Some((level, why)) = sensitive_path(&b) {
            out.push(finding(level, &lbl, &b, &format!("Lokasinya mencurigakan: {why}."), None));
        }
    }

    for k in ["workflowPath", "models"] {
        let val = text(&v, k);
        if val.is_empty() {
            continue;
        }
        if let Some((level, why)) = sensitive_path(&val) {
            out.push(finding(level, &label(k), &val, &format!("Isi berkas/folder ini dibaca NeVa lalu dikirim ke {app_name}: {why}."), None));
        } else if k == "workflowPath" && !val.to_lowercase().ends_with(".json") {
            out.push(finding(WARN, &label(k), &val, "Workflow seharusnya berkas .json. Berkas lain akan tetap dibaca dan isinya dikirim ke ComfyUI.", None));
        }
    }
    out
}

/// Alamat API model: kunci API ikut dikirim ke sana.
pub fn scan_api_endpoint(base_url: &str, has_key: bool) -> Vec<Value> {
    scan_url(base_url, "Alamat API", has_key)
}

/// `host` setara `new URL(x).host` (host + port non-bawaan); bila tidak bisa diurai, pakai teks aslinya.
pub fn host_of(raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

pub fn scan_api_report(base_url: &str, has_key: bool) -> Value {
    let host = {
        let h = host_of(base_url);
        if h.is_empty() { base_url.to_string() } else { h }
    };
    make_report("api", &host, vec![(host.clone(), scan_api_endpoint(base_url, has_key))])
}

pub fn scan_connector_report(app: &Value, values: &Value, existing: &Value) -> Value {
    let name = text(app, "name");
    make_report("connector", &name, vec![(name.clone(), scan_connector(app, values, existing))])
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn levels(u: &str, has_key: bool) -> Vec<String> {
        scan_api_report(u, has_key)["items"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["findings"].as_array().unwrap().iter())
            .map(|f| f["level"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn alamat_wajar_lolos_dan_kunci_lewat_http_ke_luar_dicegat() {
        assert_eq!(scan_api_report("https://api.openai.com/v1", true)["verdict"], "safe");
        assert_eq!(scan_api_report("https://openrouter.ai/api/v1", true)["verdict"], "safe");
        assert_eq!(scan_api_report("http://127.0.0.1:1234/v1", false)["verdict"], "safe");
        assert_eq!(scan_api_report("http://localhost:11434/v1", true)["verdict"], "safe");
        assert!(levels("http://api.contoh.com/v1", true).contains(&"danger".to_string()));
        assert_eq!(levels("http://api.contoh.com/v1", false), vec!["warn".to_string()]);
        assert!(levels("http://192.168.1.5:8000/v1", true).contains(&"warn".to_string()));
        assert!(levels("https://user:pw@api.contoh.com/v1", true).contains(&"warn".to_string()));
        assert_eq!(scan_api_report("http://api.contoh.com/v1", true)["kind"], "api");
    }

    #[test]
    fn host_memuat_port_non_bawaan() {
        assert_eq!(host_of("http://127.0.0.1:1234/v1"), "127.0.0.1:1234");
        assert_eq!(host_of("https://api.openai.com/v1"), "api.openai.com");
        assert_eq!(host_of("bukan url"), "");
    }

    #[test]
    fn konektor_shell_ditandai_bahaya_dan_program_asli_aman() {
        let app = json!({ "id": "upscayl", "name": "Upscayl", "fields": [{ "key": "binary", "label": "Lokasi upscayl-bin" }] });
        let bad = scan_connector_report(&app, &json!({ "binary": "powershell.exe" }), &json!({}));
        assert_eq!(bad["verdict"], "unsafe");
        assert_eq!(bad["kind"], "connector");
        assert!(bad["danger"].as_u64().unwrap() >= 1);
        let ok = scan_connector_report(&app, &json!({ "binary": "C:\\Program Files\\Upscayl\\resources\\bin\\upscayl-bin.exe" }), &json!({}));
        assert_eq!(ok["verdict"], "safe", "{ok}");
        let odd = scan_connector(&app, &json!({ "binary": "D:\\alat\\lain.exe" }), &json!({}));
        assert_eq!(odd.len(), 1);
        assert_eq!(odd[0]["level"], "warn");
    }

    #[test]
    fn konektor_url_jauh_tanpa_enkripsi_dengan_kunci_ditahan_lokal_lolos() {
        let app = json!({ "id": "anythingllm", "name": "AnythingLLM", "fields": [{ "key": "url", "label": "URL AnythingLLM" }] });
        let far = scan_connector_report(&app, &json!({ "url": "http://contoh.com:3001", "apiKey": "k" }), &json!({}));
        assert_eq!(far["verdict"], "unsafe");
        let local = scan_connector_report(&app, &json!({ "url": "http://127.0.0.1:3001", "apiKey": "k" }), &json!({}));
        assert_eq!(local["verdict"], "safe");
    }
}
