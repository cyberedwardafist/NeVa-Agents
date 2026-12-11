//! Endpoint ruang kerja neva-box dan registri repo.

use std::path::PathBuf;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as AxPath, State};
use axum::Json;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::server::AppState;
use crate::{repos, safety, wslbox};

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

pub async fn status(State(st): State<AppState>) -> Res {
    let r = st.store.root();
    let logs = st.store.dir("logs");
    let mut v = wslbox::status(r.as_deref(), logs.as_deref()).await;
    v["settings"] = st.store.load_settings()["box"].clone();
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
    wslbox::start_install(opts).map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn stop(State(_st): State<AppState>) -> Res {
    wslbox::stop().await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove(State(st): State<AppState>, body: Bytes) -> Res {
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
    let r = root(&st)?;
    Ok(Json(wslbox::backup(&wslbox::box_dir(&r)).await.map_err(ApiError::bad)?))
}

pub async fn restore(State(st): State<AppState>, body: Bytes) -> Res {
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
    Ok(Json(json!({ "repos": repos::load(&r), "ready": wslbox::ready(Some(&r)) })))
}

pub async fn repos_add(State(st): State<AppState>, body: Bytes) -> Res {
    let r = need_ready(&st)?;
    let b = parse(&body);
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

pub async fn repos_discard(State(_st): State<AppState>, body: Bytes) -> Res {
    repos::discard(parse(&body)["token"].as_str().unwrap_or("")).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn repos_remove(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    let r = need_ready(&st)?;
    repos::remove(&r, &id).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn repos_strip(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    let r = need_ready(&st)?;
    let n = repos::strip(&r, &id).await.map_err(ApiError::bad)?;
    Ok(Json(json!({ "removed": n })))
}

pub async fn repos_rescan(State(st): State<AppState>, AxPath(id): AxPath<String>) -> Res {
    let r = need_ready(&st)?;
    Ok(Json(repos::rescan(&r, &id).await.map_err(ApiError::bad)?))
}

pub async fn adopt(State(st): State<AppState>) -> Res {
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
