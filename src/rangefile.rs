//! Melayani berkas dengan dukungan header `Range` (206 Partial Content), seperti `res.sendFile` di Express.
//! Dibutuhkan supaya audio/video besar bisa diputar dan di-seek (`/api/file`, audio suara kloning).

use std::io;
use std::path::Path;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

#[derive(Debug, PartialEq, Eq)]
pub enum RangeSel {
    /// Tidak ada header Range, atau tidak bisa dipahami: layani seluruh berkas (200).
    Full,
    /// Rentang byte inklusif `(awal, akhir)` yang valid.
    Part(u64, u64),
    /// Rentang di luar ukuran berkas (416).
    Unsatisfiable,
}

/// Urai nilai header `Range` untuk berkas berukuran `size`.
/// Mendukung `bytes=a-b`, `bytes=a-`, dan `bytes=-n`. Beberapa rentang sekaligus tidak dilayani (dianggap 200 penuh).
pub fn parse_range(h: &str, size: u64) -> RangeSel {
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return RangeSel::Full };
    if spec.contains(',') {
        return RangeSel::Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return RangeSel::Full };
    let (a, b) = (a.trim(), b.trim());
    if size == 0 {
        return RangeSel::Unsatisfiable;
    }
    if a.is_empty() {
        // akhiran: n byte terakhir
        let Ok(n) = b.parse::<u64>() else { return RangeSel::Full };
        if n == 0 {
            return RangeSel::Unsatisfiable;
        }
        return RangeSel::Part(size.saturating_sub(n), size - 1);
    }
    let Ok(start) = a.parse::<u64>() else { return RangeSel::Full };
    let end = if b.is_empty() {
        size - 1
    } else {
        match b.parse::<u64>() {
            Ok(e) => e.min(size - 1),
            Err(_) => return RangeSel::Full,
        }
    };
    if start >= size {
        return RangeSel::Unsatisfiable;
    }
    if start > end {
        return RangeSel::Full;
    }
    RangeSel::Part(start, end)
}

fn stream_body(file: tokio::fs::File, remaining: u64) -> Body {
    let s = futures_util::stream::unfold((file, remaining), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let n = rem.min(64 * 1024) as usize;
        let mut buf = vec![0u8; n];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(k) => {
                buf.truncate(k);
                Some((Ok::<Bytes, io::Error>(Bytes::from(buf)), (f, rem - k as u64)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });
    Body::from_stream(s)
}

/// Layani `path` dengan tipe `mime`. Memakai header Range dari permintaan bila ada.
pub async fn serve(path: &Path, req: &HeaderMap, mime: &str) -> io::Result<Response> {
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    let sel = match req.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(h) => parse_range(h, size),
        None => RangeSel::Full,
    };
    let ct = HeaderValue::from_str(mime).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let mut res = Response::new(Body::empty());
    {
        let h = res.headers_mut();
        h.insert(header::CONTENT_TYPE, ct);
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    match sel {
        RangeSel::Unsatisfiable => {
            *res.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{size}")) {
                res.headers_mut().insert(header::CONTENT_RANGE, v);
            }
        }
        RangeSel::Part(a, b) => {
            file.seek(io::SeekFrom::Start(a)).await?;
            let len = b - a + 1;
            *res.status_mut() = StatusCode::PARTIAL_CONTENT;
            let h = res.headers_mut();
            if let Ok(v) = HeaderValue::from_str(&format!("bytes {a}-{b}/{size}")) {
                h.insert(header::CONTENT_RANGE, v);
            }
            h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            *res.body_mut() = stream_body(file, len);
        }
        RangeSel::Full => {
            res.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(size));
            *res.body_mut() = stream_body(file, size);
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_dasar() {
        assert_eq!(parse_range("bytes=0-99", 1000), RangeSel::Part(0, 99));
        assert_eq!(parse_range("bytes=900-", 1000), RangeSel::Part(900, 999));
        assert_eq!(parse_range("bytes=-100", 1000), RangeSel::Part(900, 999));
        assert_eq!(parse_range("bytes=0-", 1000), RangeSel::Part(0, 999));
    }

    #[test]
    fn range_dijepit_dan_ditolak() {
        assert_eq!(parse_range("bytes=500-5000", 1000), RangeSel::Part(500, 999));
        assert_eq!(parse_range("bytes=-5000", 1000), RangeSel::Part(0, 999));
        assert_eq!(parse_range("bytes=1000-", 1000), RangeSel::Unsatisfiable);
        assert_eq!(parse_range("bytes=2000-3000", 1000), RangeSel::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 1000), RangeSel::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-1", 0), RangeSel::Unsatisfiable);
    }

    #[test]
    fn range_tak_dipahami_jadi_penuh() {
        assert_eq!(parse_range("items=0-1", 1000), RangeSel::Full);
        assert_eq!(parse_range("bytes=abc", 1000), RangeSel::Full);
        assert_eq!(parse_range("bytes=0-1,5-9", 1000), RangeSel::Full);
        assert_eq!(parse_range("bytes=9-3", 1000), RangeSel::Full);
        assert_eq!(parse_range("bytes=x-3", 1000), RangeSel::Full);
    }
}
