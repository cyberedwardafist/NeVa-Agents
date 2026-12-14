//! Endpoint ruang kerja neva-box dan registri repo.

use std::path::PathBuf;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as AxPath, State};
use axum::Json;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::server::AppState;
use crate::{lan_box, repos, safety, wslbox};

type Res = Result<Json<Value>, ApiError>;

fn parse(b: &Bytes) -> Value {
    serde_json::from_slice(b).unwrap_or_else(|_| json!({}))
}

fn root(st: &AppState) -> Result<PathBuf, ApiError> {
    st.store.root().ok_or_else(|| ApiError::bad("Pilih lokasi penyimpanan dulu."))
}

fn need_ready(st: &AppState) -> Result<PathBuf, ApiError> {
    let r = root(st)?;
    if !wslbox::ready(Some(&r)) {
        return Err(ApiError::bad("Ruang kerja belum dipasang. Pasang dulu di Ekstensi → Repo."));
    }
    Ok(r)
}

/// Pesan bila operasi hanya berlaku untuk ruang kerja laptop ini sementara ruang kerja dipindah ke laptop 2.
const ONLY_LOCAL: &str = "Hanya berlaku untuk ruang kerja di laptop ini. Ruang kerja sedang berjalan di laptop 2: ubah dulu ke \"Laptop ini\" di tab Repo.";

async fn refuse_if_remote(st: &AppState) -> Result<(), ApiError> {
    if lan_box::box_target(st).await.is_some() {
        return Err(ApiError::bad(ONLY_LOCAL));
    }
    Ok(())
}

pub async fn status(State(st): State<AppState>) -> Res {
    let want = st.store.load_settings()["lan"]["box"].as_bool() == Some(true);
    // Sakelar menyala dan laptop 2 (v2.5.0+) terhubung: tampilkan status ruang kerja DI SANA, juga saat belum terpasang
    // (supaya pemasangan di laptop 2 bisa diikuti). Registri repo tetap di laptop ini.
    if want {
        if let Some(h) = crate::lan::helper(&st).await.filter(|h| h.caps["v"].as_u64().unwrap_or(0) >= 2) {
            let mut v = lan_box::proxy_status(&h).await.map_err(ApiError::bad)?;
            v["settings"] = st.store.load_settings()["box"].clone();
            v["where"] = json!("helper");
            v["lanBox"] = json!(true);
            v["helperDown"] = json!(false);
            if let Some(r) = st.store.root() {
                v["paths"]["registry"] = json!(crate::home::s(&r.join("repos.json")));
            }
            return Ok(Json(v));
        }
    }
    let r = st.store.root();
    let logs = st.store.dir("logs");
    let mut v = wslbox::status(r.as_deref(), logs.as_deref()).await;
    v["settings"] = st.store.load_settings()["box"].clone();
    v["where"] = json!("local");
    // lan.box menyala tetapi laptop 2 tidak terhubung / belum punya ruang kerja siap: dipakai ruang kerja laptop ini.
    v["lanBox"] = json!(want);
    v["helperDown"] = json!(want);
    Ok(Json(v))
}

pub async fn install(State(st): State<AppState>, body: Bytes) -> Res {
    let r = root(&st)?;
    let b = parse(&body);
    if let Some(o) = b.as_object().filter(|o| !o.is_empty()) {
        let allowed = ["base", "rootfs", "limitRam", "ramGb"];
        let patch: serde_json::Map<String, Value> = o.iter().filter(|(k, _)| allowed.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !patch.is_empty() {
            let _ = st.store.save_settings(&json!({ "box": patch }));
        }
    }
    let cfg = st.store.load_settings()["box"].clone();
    let opts = wslbox::InstallOpts {
        dir: wslbox::box_dir(&r),
        base: cfg["base"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or("Ubuntu-24.04").trim().to_string(),
        rootfs: cfg["rootfs"].as_str().unwrap_or("").to_string(),
        limit_ram: cfg["limitRam"].as_bool() != Some(false),
        ram_gb: cfg["ramGb"].as_u64().unwrap_or(8) as u32,
    };
    // Ruang kerja di laptop 2 yang BELUM terpasang belum punya caps.box, jadi `box_target` bisa kosong padahal lan.box menyala:
    // untuk pemasangan, cukup laptop 2 terdeteksi dan sakelar menyala.
    if st.store.load_settings()["lan"]["box"].as_bool() == Some(true) {
        if let Some(h) = crate::lan::helper(&st).await.filter(|h| h.caps["v"].as_u64().unwrap_or(0) >= 2) {
            lan_box::proxy_install(&h, &cfg).await.map_err(ApiError::bad)?;
            return Ok(Json(json!({ "ok": true, "where": "helper" })));
        }
    }
    wslbox::start_install(opts).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "where": "local" })))
}

pub async fn stop(State(st): State<AppState>) -> Res {
    refuse_if_remote(&st).await?;
    wslbox::stop().await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove(State(st): State<AppState>, body: Bytes) -> Res {
    refuse_if_remote(&st).await?;
    let r = root(&st)?;
    let mut saved = Value::Null;
    if parse(&body)["backup"].as_bool() == Some(true) {
        saved = wslbox::backup(&wslbox::box_dir(&r)).await.map_err(|e| ApiError::bad(format!("Cadangan gagal, ruang kerja TIDAK dihapus: {e}")))?;
    }
    wslbox::remove(&wslbox::box_dir(&r)).await.map_err(ApiError::bad)?;
    let _ = std::fs::remove_file(r.join("repos.json"));
    Ok(Json(json!({ "ok": true, "backup": saved })))
}

pub async fn backups(State(st): State<AppState>) -> Res {
    let r = root(&st)?;
    Ok(Json(json!({ "backups": wslbox::list_backups(&wslbox::box_dir(&r)) })))
}

pub async fn backup(State(st): State<AppState>) -> Res {
    refuse_if_remote(&st).await?;
    let r = root(&st)?;
    Ok(Json(wslbox::backup(&wslbox::box_dir(&r)).await.map_err(ApiError::bad)?))
}

pub async fn restore(State(st): State<AppState>, body: Bytes) -> Res {
    refuse_if_remote(&st).await?;
    let r = root(&st)?;
    let b = parse(&body);
    let safety = wslbox::restore(&wslbox::box_dir(&r), b["name"].as_str().unwrap_or("")).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true, "safety": safety })))
}

pub async fn log(State(st): State<AppState>) -> Res {
    let lines = st.store.dir("logs").map(|d| wslbox::read_log(&d, 300)).unwrap_or_default();
    Ok(Json(json!({ "lines": lines })))
}

pub async fn repos_list(State(st): State<AppState>) -> Res {
    let r = root(&st)?;
    if lan_box::box_target(&st).await.is_some() {
        // box_target hanya ada bila laptop 2 melaporkan ruang kerjanya siap
        return Ok(Json(json!({ "repos": repos::load(&r), "ready": true, "where": "helper" })));
    }
    Ok(Json(json!({ "repos": repos::load(&r), "ready": wslbox::ready(Some(&r)), "where": "local" })))
}

/// Tambah repo ketika ruang kerja ada di laptop 2: ambil/pindai di sana, registri ditulis di sini.
async fn repos_add_remote(st: &AppState, h: &crate::lan::Helper, b: &Value) -> Res {
    let r = root(st)?;
    let force = b["force"].as_bool() == Some(true);
    let (token, report) = match b["token"].as_str().filter(|t| !t.is_empty()) {
        Some(t) => (t.to_string(), lan_box::pending_report(t).ok_or_else(|| ApiError::new(axum::http::StatusCode::GONE, "Pemeriksaan sudah kedaluwarsa. Ulangi menambah repo."))?),
        None => {
            let src = b["source"].as_str().unwrap_or("").trim().to_string();
            if src.is_empty() {
                return Err(ApiError::bad("Isi alamat repo atau lokasi folder/zip."));
            }
            let (tk, report) = lan_box::repo_stage(h, &src).await.map_err(ApiError::bad)?;
            let (st2, tk2) = (st.clone(), tk.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(600)).await;
                if lan_box::pending_report(&tk2).is_some() {
                    if let Some(h) = lan_box::box_target(&st2).await {
                        lan_box::repo_discard(&h, &tk2).await;
                    }
                }
            });
            (tk, report)
        }
    };
    safety::gate(&report, force, Some(&token))?;
    let mut e = lan_box::repo_finalize(&r, h, &token).await.map_err(ApiError::bad)?;
    e["where"] = json!("helper");
    Ok(Json(e))
}

pub async fn repos_add(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    if let Some(h) = lan_box::box_target(&st).await {
        return repos_add_remote(&st, &h, &b).await;
    }
    let r = need_ready(&st)?;
    let force = b["force"].as_bool() == Some(true);
    let staged = match b["token"].as_str().filter(|t| !t.is_empty()) {
        Some(t) => repos::staged_get(t).ok_or_else(|| ApiError::new(axum::http::StatusCode::GONE, "Pemeriksaan sudah kedaluwarsa. Ulangi menambah repo."))?,
        None => {
            let src = b["source"].as_str().unwrap_or("").trim().to_string();
            if src.is_empty() {
                return Err(ApiError::bad("Isi alamat repo atau lokasi folder/zip."));
            }
            let s = repos::stage(&src).await.map_err(ApiError::bad)?;
            let tk = s.token.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(600)).await;
                repos::discard(&tk).await;
            });
            s
        }
    };
    let report = safety::make_report("repo", &staged.source, vec![(staged.name.clone(), staged.findings.clone())]);
    safety::gate(&report, force, Some(&staged.token))?;
    let e = repos::finalize(&r, &staged.token).await.map_err(ApiError::bad)?;
    Ok(Json(e))
}

pub async fn repos_discard(State(st): State<AppState>, body: Bytes) -> Res {
    let b = parse(&body);
    let token = b["token"].as_str().unwrap_or("");
    if lan_box::pending_report(token).is_some() {
        if let Some(h) = lan_box::box_target(&st).await {
            lan_box::repo_discard(&h, token).await;
            return Ok(Json(json!({ "ok": true })));
        }
    }
    repos::discard(token).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn repos_remove(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    if let Some(h) = lan_box::box_target(&st).await {
        lan_box::repo_remove(&root(&st)?, &h, &id).await.map_err(ApiError::bad)?;
        return Ok(Json(json!({ "ok": true })));
    }
    let r = need_ready(&st)?;
    repos::remove(&r, &id).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn repos_strip(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    if let Some(h) = lan_box::box_target(&st).await {
        let n = lan_box::repo_strip(&root(&st)?, &h, &id).await.map_err(ApiError::bad)?;
        return Ok(Json(json!({ "removed": n })));
    }
    let r = need_ready(&st)?;
    let n = repos::strip(&r, &id).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "removed": n })))
}

pub async fn repos_rescan(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    if let Some(h) = lan_box::box_target(&st).await {
        return Ok(Json(lan_box::repo_rescan(&root(&st)?, &h, &id).await.map_err(ApiError::bad)?));
    }
    let r = need_ready(&st)?;
    Ok(Json(repos::rescan(&r, &id).await.map_err(ApiError::bad)?))
}

pub async fn adopt(State(st): State<AppState>) -> Res {
    refuse_if_remote(&st).await?;
    let r = root(&st)?;
    if !wslbox::installed().await {
        return Err(ApiError::bad("Tidak ada ruang kerja neva-box di WSL untuk dipakai."));
    }
    if !wslbox::tools_ok().await {
        // distro ada tetapi alat dasar belum lengkap (pemasangan terputus): lanjutkan pemasangan di latar
        return install(State(st), Bytes::new()).await.map(|_| Json(json!({ "ok": true, "installing": true })));
    }
    wslbox::adopt(&wslbox::box_dir(&r)).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}
