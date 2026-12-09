//! InnerTube player YouTube — pilih format langsung tanpa aggregator.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::Value;

const KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";
const UA: &str = "Mozilla/5.0";
const CLIENT: &str = "ANDROID_VR";
const VERSI: &str = "1.62.27";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    pub itag: u32,
    pub url: String,
    pub mime: String,
    pub codec: String,
    pub height: u32,
    pub content_length: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pilihan {
    pub muxed: Option<Format>,
    pub video: Format,
    pub audio: Option<Format>,
    pub height: u32,
}

fn galat(pesan: &str) -> HttpError {
    HttpError {
        message: pesan.to_string(),
    }
}

fn teks(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

fn format_dari(v: &Value) -> Option<Format> {
    let itag = v.get("itag")?.as_u64()? as u32;
    let url = v.get("url")?.as_str()?.to_string();
    let mime = teks(v.get("mimeType"));
    let height = v.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    let codec = mime
        .split("codecs=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("")
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let content_length = v.get("contentLength").and_then(|c| match c {
        Value::String(s) => s.parse::<u64>().ok(),
        c => c.as_u64(),
    });
    Some(Format {
        itag,
        url,
        mime,
        codec,
        height,
        content_length,
    })
}

fn peringkat(f: &Format) -> u8 {
    let av01 = f.codec.contains("av01");
    let vp9 = f.codec.contains("vp9");
    let avc1 = f.codec.contains("avc1");
    if f.height <= 1080 {
        match (avc1, av01, vp9) {
            (true, _, _) => 0,
            (_, true, _) => 1,
            (_, _, true) => 2,
            _ => 3,
        }
    } else {
        match (av01, vp9, avc1) {
            (true, _, _) => 0,
            (_, true, _) => 1,
            (_, _, true) => 2,
            _ => 3,
        }
    }
}

/// Pilih format dari response player. `target: None` = tertinggi yang ada.
pub fn parse_player(data: &Value, target: Option<u32>) -> Result<Pilihan, HttpError> {
    let status = data
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status != "OK" {
        return Err(galat(&format!("YouTube: playabilityStatus {status}")));
    }
    let streaming = data
        .get("streamingData")
        .ok_or_else(|| galat("streamingData kosong"))?;
    let adaptive = streaming.get("adaptiveFormats").and_then(Value::as_array);
    let mut calon: Vec<Format> = adaptive
        .into_iter()
        .flatten()
        .filter_map(format_dari)
        .filter(|f| f.height > 0 && !f.mime.starts_with("audio/"))
        .collect();
    if let Some(t) = target {
        calon.retain(|f| f.height <= t);
    }
    calon.sort_by(|a, b| {
        peringkat(a)
            .cmp(&peringkat(b))
            .then_with(|| b.height.cmp(&a.height))
    });

    if let Some(video) = calon.first().cloned() {
        let audio_semua: Vec<Format> = adaptive
            .into_iter()
            .flatten()
            .filter_map(format_dari)
            .filter(|f| f.mime.starts_with("audio/"))
            .collect();
        let diinginkan = if video.mime.contains("mp4") {
            "audio/mp4"
        } else {
            "audio/webm"
        };
        let audio = audio_semua
            .iter()
            .find(|f| f.mime.contains(diinginkan))
            .or_else(|| audio_semua.first())
            .cloned();
        return Ok(Pilihan {
            muxed: None,
            height: video.height,
            video,
            audio,
        });
    }

    let muxed = streaming
        .get("formats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(format_dari)
        .find(|f| f.height > 0);
    let video = muxed
        .clone()
        .ok_or_else(|| galat("Format video tidak tersedia"))?;
    Ok(Pilihan {
        height: video.height,
        muxed,
        video,
        audio: None,
    })
}

fn player(http: &dyn HttpGet, video_id: &str) -> Result<Value, HttpError> {
    let badan = serde_json::json!({
        "context": {"client": {
            "clientName": CLIENT,
            "clientVersion": VERSI,
            "androidSdkVersion": 32,
            "osName": "Android",
            "osVersion": "12",
            "deviceMake": "Oculus",
            "deviceModel": "Quest 3",
            "hl": "en",
            "gl": "US"
        }},
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let res = http.call(
        &HttpCall::post(format!(
            "https://www.youtube.com/youtubei/v1/player?key={KEY}"
        ))
        .header("content-type", "application/json")
        .header("user-agent", UA)
        .json(&badan),
    )?;
    if !(200..300).contains(&res.status) {
        return Err(galat(&format!("YouTube player HTTP {}", res.status)));
    }
    Ok(res.json().unwrap_or(Value::Null))
}

/// Ambil response player `ANDROID_VR` untuk `video_id`.
pub fn resolve(
    http: &dyn HttpGet,
    video_id: &str,
    target: Option<u32>,
) -> Result<Pilihan, HttpError> {
    parse_player(&player(http, video_id)?, target)
}

/// Pilih satu format audio langsung, utamakan `audio/mp4`.
pub fn resolve_audio(http: &dyn HttpGet, video_id: &str) -> Result<Format, HttpError> {
    let data = player(http, video_id)?;
    let status = data
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status != "OK" {
        return Err(galat(&format!("YouTube: playabilityStatus {status}")));
    }
    let mut calon: Vec<Format> = data
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(format_dari)
        .filter(|f| f.mime.starts_with("audio/") && !f.url.is_empty())
        .collect();
    calon.sort_by_key(|f| if f.mime.contains("audio/mp4") { 0 } else { 1 });
    calon
        .into_iter()
        .next()
        .ok_or_else(|| galat("Format audio tidak tersedia"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use serde_json::{Value, json};

    fn adaptive(itag: u32, height: u32, mime: &str, len: &str) -> Value {
        json!({
            "itag": itag,
            "height": height,
            "mimeType": mime,
            "contentLength": len,
            "url": format!("https://rr1---sn.example.googlevideo.com/videoplayback?itag={itag}")
        })
    }

    fn fixture() -> Value {
        json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "formats": [{
                    "itag": 18,
                    "height": 360,
                    "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                    "url": "https://rr1---sn.example.googlevideo.com/videoplayback?itag=18"
                }],
                "adaptiveFormats": [
                    adaptive(136, 720, "video/mp4; codecs=\"avc1.4d401f\"", "26455880"),
                    adaptive(137, 1080, "video/mp4; codecs=\"avc1.640028\"", "80911999"),
                    adaptive(140, 0, "audio/mp4; codecs=\"mp4a.40.2\"", "3449447"),
                    adaptive(251, 0, "audio/webm; codecs=\"opus\"", "3433755"),
                    adaptive(248, 1080, "video/webm; codecs=\"vp9\"", "30846580"),
                    adaptive(271, 1440, "video/webm; codecs=\"vp9\"", "151103346"),
                    adaptive(313, 2160, "video/webm; codecs=\"vp9\"", "358608461"),
                    adaptive(398, 720, "video/mp4; codecs=\"av01.0.05M.08\"", "17593076"),
                    adaptive(399, 1080, "video/mp4; codecs=\"av01.0.08M.08\"", "30415996"),
                    adaptive(400, 1440, "video/mp4; codecs=\"av01.0.12M.08\"", "122168277"),
                    adaptive(401, 2160, "video/mp4; codecs=\"av01.0.13M.08\"", "240334643")
                ]
            }
        })
    }

    fn muxed_only() -> Value {
        json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "formats": [{
                    "itag": 18,
                    "height": 360,
                    "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                    "url": "https://rr1---sn.example.googlevideo.com/videoplayback?itag=18"
                }],
                "adaptiveFormats": []
            }
        })
    }

    #[test]
    fn target_1080_memilih_avc1_dan_audio_m4a() {
        let p = parse_player(&fixture(), Some(1080)).unwrap();
        assert_eq!(p.video.itag, 137);
        assert_eq!(p.audio.unwrap().itag, 140);
        assert_eq!(p.height, 1080);
    }

    #[test]
    fn target_2160_memilih_av1_mp4() {
        let p = parse_player(&fixture(), Some(2160)).unwrap();
        assert_eq!(p.video.itag, 401);
        assert!(p.video.mime.contains("mp4"));
    }

    #[test]
    fn tanpa_target_memilih_tertinggi() {
        assert_eq!(parse_player(&fixture(), None).unwrap().height, 2160);
    }

    #[test]
    fn hanya_muxed_tersedia_menjadi_muxed() {
        let p = parse_player(&muxed_only(), Some(720)).unwrap();
        assert_eq!(p.muxed.unwrap().itag, 18);
        assert!(p.audio.is_none());
    }

    #[test]
    fn status_bukan_ok_menjadi_error() {
        let mut data = fixture();
        data["playabilityStatus"]["status"] = "LOGIN_REQUIRED".into();
        assert!(parse_player(&data, Some(720)).is_err());
    }

    #[test]
    fn content_length_hilang_tetap_ok() {
        let mut data = fixture();
        let arr = data["streamingData"]["adaptiveFormats"]
            .as_array_mut()
            .unwrap();
        let f = arr.iter_mut().find(|f| f["itag"] == 137).unwrap();
        f.as_object_mut().unwrap().remove("contentLength");
        let p = parse_player(&data, Some(1080)).unwrap();
        assert_eq!(p.video.content_length, None);
    }

    #[derive(Debug)]
    struct Stub {
        data: Value,
    }

    impl HttpGet for Stub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            Err(galat("stub tanpa GET"))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: std::sync::Arc::from(self.data.to_string().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            Err(galat("stub tanpa post_form"))
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            Err(galat("stub tanpa multipart"))
        }
    }

    #[test]
    fn audio_mp4_dipilih_dari_adaptive() {
        let http = Stub { data: fixture() };
        let f = resolve_audio(&http, "dQw4w9WgXcQ").unwrap();
        assert_eq!(f.itag, 140);
        assert!(f.mime.contains("audio/mp4"));
    }

    #[test]
    fn tanpa_audio_menjadi_error() {
        let mut data = fixture();
        let arr = data["streamingData"]["adaptiveFormats"]
            .as_array_mut()
            .unwrap();
        arr.retain(|f| {
            f["mimeType"]
                .as_str()
                .is_some_and(|m| m.starts_with("video/"))
        });
        let http = Stub { data };
        assert!(resolve_audio(&http, "dQw4w9WgXcQ").is_err());
    }

    #[test]
    fn status_bukan_ok_tanpa_audio() {
        let mut data = fixture();
        data["playabilityStatus"]["status"] = "LOGIN_REQUIRED".into();
        let http = Stub { data };
        assert!(resolve_audio(&http, "dQw4w9WgXcQ").is_err());
    }
}
