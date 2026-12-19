//! Klien API publik OKTZ untuk plugin NSFW.

use oktz_plugin_api::{HttpCall, HttpGet, HttpResponse};
use serde_json::{Value, json};

pub(crate) const BASE: &str = "https://oktzofc.cv/api/v1";

fn kirim(
    http: &dyn HttpGet,
    path: &str,
    body: &Value,
    timeout_ms: u64,
) -> Result<HttpResponse, String> {
    let req = HttpCall::post(format!("{BASE}{path}"))
        .header("accept", "application/json")
        .json(body)
        .terima_semua_status()
        .with_timeout(timeout_ms);
    http.call(&req).map_err(|e| e.message)
}

fn pesan_error(res: &HttpResponse) -> String {
    if let Some(msg) = res
        .json()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|s| !s.trim().is_empty())
    {
        return msg;
    }
    format!("HTTP {}", res.status)
}

pub(crate) fn post_json(http: &dyn HttpGet, path: &str, body: &Value) -> Result<Value, String> {
    let res = kirim(http, path, body, 30_000)?;
    if res.status != 200 {
        return Err(pesan_error(&res));
    }
    let v: Value = serde_json::from_slice(res.body.bytes())
        .map_err(|_| "respons API bukan JSON".to_string())?;
    if v.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(pesan_error(&res));
    }
    Ok(v)
}

pub(crate) fn post_pdf(http: &dyn HttpGet, path: &str, body: &Value) -> Result<Vec<u8>, String> {
    let res = kirim(http, path, body, 180_000)?;
    if res.status != 200 {
        return Err(pesan_error(&res));
    }
    let bytes = res.body.bytes();
    if !bytes.starts_with(b"%PDF") {
        return Err("respons API bukan PDF".to_string());
    }
    Ok(bytes.to_vec())
}

pub(crate) fn cari(
    http: &dyn HttpGet,
    platform: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<Value>, String> {
    let v = post_json(
        http,
        &format!("/search/{platform}"),
        &json!({ "query": query, "limit": limit }),
    )?;
    Ok(v.pointer("/data/results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}
