//! Enhance gambar menjadi HD dengan AI (V3).

use oktz_plugin_api::registry::MultipartPart;
use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};
use serde_json::Value;

const IZUKA: &str = "https://my.izuka-api.xyz/api/tools/imglarger";
const CEK_PERCOBAAN: usize = 8;
const CEK_JEDA_MS: u64 = 3_000;

fn cara_pakai(prefix: &str) -> String {
    format!(
        "✨ *FITUR HD ENHANCE V2*\n\n\
         Tingkatkan resolusi gambar kamu menjadi jauh lebih HD dan tajam menggunakan AI!\n\n\
         *Cara Penggunaan:*\n\
         - Kirim gambar dan tambahkan pesan *{prefix}hd2*\n\
         - Atau balas (reply) gambar yang sudah terkirim dengan perintah *{prefix}hd2*\n\n\
         _Proses rendering mungkin memerlukan waktu beberapa detik hingga satu menit._"
    )
}

fn gagal_unduh() -> &'static str {
    "Maaf, sistem gagal mengunduh gambar yang kamu berikan. Silakan coba kirim ulang gambarnya!"
}

fn gagal_proses() -> &'static str {
    "Maaf, AI gagal memproses gambarmu kali ini. Silakan coba lagi dalam beberapa saat!"
}

/// `normalize` di JS menolak amplop yang menandai gagal/belum selesai:
/// `status: false` (izuka) dan `status: "waiting"` (CheckStatus imglarger).
fn status_boleh_dikirim(bentuk: &Value) -> bool {
    match bentuk.get("status") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("success"),
        Some(_) => true,
    }
}

/// URL hasil harus menunjuk berkas, bukan halaman host. `CheckStatus` imglarger
/// mengisi `downloadUrls: ["https://photoai.imglarger.com/"]` selama masih
/// `waiting`; URL itu membalas HTML, jadi dokumen "jpg" yang terkirim tidak
/// pernah bisa dibuka penerima.
fn url_berkas(url: &str) -> bool {
    let sisa = url.split_once("://").map(|(_, s)| s).unwrap_or(url);
    let tanpa_query = sisa.split(['?', '#']).next().unwrap_or(sisa);
    let path = tanpa_query
        .find('/')
        .map(|i| &tanpa_query[i..])
        .unwrap_or("");
    path.len() > 1
}

/// Kandidat URL hasil — `kandidat()`.
pub(crate) fn kandidat(isi: &Value, keluar: &mut Vec<String>) {
    if let Some(s) = isi.as_str() {
        keluar.push(s.to_string());
        return;
    }
    let Some(obj) = isi.as_object() else {
        return;
    };
    for kunci in ["url", "img_url", "download_url", "res_url"] {
        if let Some(Value::String(s)) = obj.get(kunci) {
            keluar.push(s.clone());
        }
    }
    for kunci in ["downloadUrls", "output_url"] {
        if let Some(Value::Array(a)) = obj.get(kunci)
            && let Some(Value::String(s)) = a.first()
        {
            keluar.push(s.clone());
        }
    }
}

/// `urlHasil()` — satu level amplop lebih dulu.
pub(crate) fn url_hasil(bentuk: &Value) -> String {
    if !status_boleh_dikirim(bentuk) {
        return String::new();
    }
    let mut keluar = Vec::new();
    kandidat(bentuk, &mut keluar);
    if let Some(r) = bentuk.get("result") {
        kandidat(r, &mut keluar);
    }
    if let Some(d) = bentuk.get("data") {
        kandidat(d, &mut keluar);
    }
    for url in keluar {
        let url = url.trim();
        if (url.starts_with("http://") || url.starts_with("https://")) && url_berkas(url) {
            return url.to_string();
        }
    }
    String::new()
}

/// MIME gambar dari magic number; `None` kalau isinya bukan gambar yang
/// dikenali. Beda dengan `unggah::mime_gambar` yang jatuh ke JPEG: di sini
/// tebakan salah berarti media rusak terkirim sebagai gambar.
pub(crate) fn mime_gambar(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.len() > 11 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// Hasil API adalah URL host pihak ketiga. Unduh dulu supaya yang dikirim
/// benar-benar byte gambar: URL yang membalas HTML tetap "terkirim" tapi tidak
/// bisa dibuka penerima. Kalau unduhan gagal, URL diteruskan apa adanya.
pub(crate) fn sumber_hasil(ctx: &Ctx, url: &str) -> MediaSource {
    match ambil_gambar(ctx, url) {
        Some((data, mime)) => MediaSource::bytes(data).with_mimetype(mime),
        None => MediaSource::url(url).with_mimetype("image/jpeg"),
    }
}

/// Byte gambar dari URL hasil, hanya kalau isinya benar-benar gambar.
pub(crate) fn ambil_gambar(ctx: &Ctx, url: &str) -> Option<(Vec<u8>, &'static str)> {
    let res = ctx.http.get(url).ok()?;
    let data = res.body.bytes().to_vec();
    let mime = mime_gambar(&data)?;
    Some((data, mime))
}

/// Backend lokal — `photoai.imglarger.com`. `CheckStatus` awalnya menjawab
/// `status: "waiting"`, jadi hasil dibaca ulang sampai selesai seperti
/// `waitForResult` di JS, bukan sekali lalu percaya `downloadUrls`.
fn lewat_photoai(ctx: &Ctx, path: &str) -> Option<String> {
    let unggahan = oktz_scraper::hd::upload(ctx.http.as_ref(), path).ok()?;
    let code = unggahan
        .get("code")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if code.is_empty() {
        return None;
    }
    for percobaan in 0..CEK_PERCOBAAN {
        let hasil = oktz_scraper::hd::get(ctx.http.as_ref(), &code).ok()?;
        let url = url_hasil(&hasil);
        if !url.is_empty() {
            return Some(url);
        }
        let status = hasil
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if status == "failed" || status == "error" || percobaan + 1 == CEK_PERCOBAAN {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(CEK_JEDA_MS));
    }
    None
}

/// Batas waktu route AI: render gambar 15-40 detik, jauh di atas timeout
/// global 20 detik, jadi tanpa ini request sehat diputus di tengah.
const TIMEOUT_AI_MS: u64 = 90_000;

/// Backend agregator — `my.izuka-api.xyz`.
pub(crate) fn lewat_izuka(ctx: &Ctx, gambar: &[u8]) -> Option<String> {
    let (nama, mime) = match mime_gambar(gambar) {
        Some("image/png") => ("image.png", "image/png"),
        Some("image/webp") => ("image.webp", "image/webp"),
        Some("image/gif") => ("image.gif", "image/gif"),
        _ => ("image.jpg", "image/jpeg"),
    };
    let req = HttpCall::post(IZUKA)
        .with_timeout(TIMEOUT_AI_MS)
        .multipart(vec![
            MultipartPart::file("image", nama, gambar.to_vec()).with_mimetype(mime),
            MultipartPart::field("type", "upscale"),
            MultipartPart::field("scale", "2"),
        ]);
    let res = ctx.http.call(&req).ok()?;
    if res.status >= 400 {
        return None;
    }
    let body = res.json()?;
    if body.get("status").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let url = url_hasil(&body);
    if url.is_empty() { None } else { Some(url) }
}

#[plugin(
    name = "hd2",
    alias = ["enhance2", "upscale2", "aienhancer"],
    category = "tools",
    description = "Enhance gambar menjadi HD dengan AI (V3)",
    usage = ".hd2 (reply gambar)",
    example = ".hd2",
    cooldown = 30,
    energi = 2,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hd2(ctx: Ctx) -> Reply {
    let is_image = ctx
        .media
        .as_ref()
        .is_some_and(|m| m.kind == oktz_plugin_api::IncomingKind::Image)
        || ctx.quoted().is_some_and(|q| q.kind.is_image());

    if !is_image {
        return Reply::text(cara_pakai(&ctx.prefix));
    }

    let quoted_is_media = ctx.quoted().is_some_and(|q| q.is_media());
    let bytes = if quoted_is_media {
        ctx.download_quoted_media()
    } else {
        ctx.download_media()
    };
    let bytes = match bytes {
        Ok(b) if !b.is_empty() => b,
        _ => {
            return Reply::text(gagal_unduh()).with_reaction("❌");
        }
    };

    // Backend lokal butuh path file di disk.
    let temp_dir = "tmp";
    let _ = ctx.berkas().buat_folder(temp_dir);
    let path = format!("{temp_dir}/hd-{}.jpg", crate::common::now_ms());
    if ctx.berkas().tulis(&path, &bytes).is_err() {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    }

    // Agregator lebih dulu: satu request dan biasanya langsung berisi URL.
    // Backend lokal butuh render puluhan detik, jadi hanya dipakai kalau
    // agregator gagal.
    let url = lewat_izuka(&ctx, &bytes).or_else(|| lewat_photoai(&ctx, &path));
    let _ = ctx.berkas().hapus(&path);

    let Some(url) = url else {
        return Reply::text(gagal_proses()).with_reaction("❌");
    };

    let nama_berkas = format!("HD_BY_{}.jpg", ctx.config().bot.name);
    Reply::document(sumber_hasil(&ctx, &url), nama_berkas).with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{Ctx, Reply as R};
    use serde_json::json;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx_kosong() -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "hd2".into(),
            ..Ctx::default()
        }
    }

    fn body(r: &R) -> String {
        r.text_body().expect("harus ada teks").to_string()
    }

    #[test]
    fn output_sama_dengan_js_bukan_gambar() {
        let r = hd2(ctx_kosong());
        assert_eq!(
            body(&r),
            "✨ *FITUR HD ENHANCE V2*\n\n\
             Tingkatkan resolusi gambar kamu menjadi jauh lebih HD dan tajam menggunakan AI!\n\n\
             *Cara Penggunaan:*\n\
             - Kirim gambar dan tambahkan pesan *.hd2*\n\
             - Atau balas (reply) gambar yang sudah terkirim dengan perintah *.hd2*\n\n\
             _Proses rendering mungkin memerlukan waktu beberapa detik hingga satu menit._"
        );
    }

    #[test]
    fn output_sama_dengan_js_gagal_unduh() {
        assert_eq!(
            gagal_unduh(),
            "Maaf, sistem gagal mengunduh gambar yang kamu berikan. Silakan coba kirim ulang gambarnya!"
        );
        assert_eq!(
            gagal_proses(),
            "Maaf, AI gagal memproses gambarmu kali ini. Silakan coba lagi dalam beberapa saat!"
        );
    }

    #[test]
    fn url_hasil_sama_dengan_js() {
        assert_eq!(
            url_hasil(&json!({ "status": "success", "downloadUrls": ["https://x/1.jpg"] })),
            "https://x/1.jpg"
        );
        assert_eq!(
            url_hasil(&json!({ "status": true, "result": "https://x/2.jpg" })),
            "https://x/2.jpg"
        );
        assert_eq!(
            url_hasil(&json!({ "status": true, "result": { "output_url": ["https://x/3.jpg"] } })),
            "https://x/3.jpg"
        );
        assert_eq!(url_hasil(&json!({ "status": "waiting" })), "");
    }

    #[test]
    fn url_hasil_menolak_status_belum_selesai_dan_halaman_host() {
        // Bentuk nyata CheckStatus imglarger selagi render: status waiting dan
        // downloadUrls berisi halaman depan host, bukan berkas hasil.
        assert_eq!(
            url_hasil(&json!({
                "status": "waiting",
                "downloadUrls": ["https://photoai.imglarger.com/"]
            })),
            ""
        );
        assert_eq!(
            url_hasil(&json!({
                "status": "success",
                "downloadUrls": ["https://photoai.imglarger.com/"]
            })),
            ""
        );
        assert_eq!(
            url_hasil(&json!({ "status": false, "result": "https://x/4.jpg" })),
            ""
        );
        assert_eq!(
            url_hasil(&json!({ "status": "success", "downloadUrls": ["https://x/5.jpg"] })),
            "https://x/5.jpg"
        );
    }

    #[test]
    fn mime_gambar_hanya_untuk_magic_yang_dikenal() {
        assert_eq!(mime_gambar(&[0xFF, 0xD8, 0xFF, 0xD9]), Some("image/jpeg"));
        assert_eq!(mime_gambar(&[0x89, b'P', b'N', b'G', 1]), Some("image/png"));
        assert_eq!(mime_gambar(b"<html>halaman</html>"), None);
        assert_eq!(mime_gambar(b""), None);
    }
}
