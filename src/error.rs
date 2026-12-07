//! Galat API: bentuk JSON sama dengan versi Node: { error, code? }.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Map, Value};

pub struct ApiError {
    pub status: StatusCode,
    pub error: String,
    pub code: Option<String>,
    /// Bidang tambahan di badan JSON (mis. `report`, `token` untuk galat UNSAFE).
    /// Dibungkus `Box` supaya `ApiError` kecil (hindari `clippy::result_large_err`); `None` = tidak ada bidang tambahan.
    pub extra: Option<Box<Map<String, Value>>>,
}

impl ApiError {
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        Self { status, error: msg.into(), code: None, extra: None }
    }
    /// 400, seperti `wrap()` di versi Node untuk galat biasa.
    pub fn bad(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    pub fn with_extra(mut self, key: &str, v: Value) -> Self {
        self.extra.get_or_insert_with(Default::default).insert(key.to_string(), v);
        self
    }
    pub fn with_code(mut self, code: &str) -> Self {
        self.code = Some(code.to_string());
        self
    }
}

// ApiError sengaja TIDAK mengimplementasikan Display, supaya impl ini tidak bentrok dengan `From<T> for T`.
impl<E: std::fmt::Display> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError::bad(e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut m = Map::new();
        m.insert("error".into(), Value::String(self.error));
        if let Some(c) = self.code {
            m.insert("code".into(), Value::String(c));
        }
        for (k, v) in self.extra.into_iter().flat_map(|b| *b) {
            m.insert(k, v);
        }
        (self.status, Json(Value::Object(m))).into_response()
    }
}

pub fn json_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}
