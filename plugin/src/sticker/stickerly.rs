//! Cari dan unduh sticker pack Sticker.ly.
//!
//! Pack dikirim lewat `Reply::sticker_pack` (maksimal 20 sticker) atau
//! `Reply::sequence` per sticker; jawaban angka/batal ditangani
//! `answer_handler` dengan mutasi sesi pengguna.

use oktz_plugin_api::{Ctx, MediaSource, Mutation, Reply, plugin};
use serde_json::{Value, json};

use crate::common::{error_template, now_ms};
use crate::sticker::nilai_terisi;
use crate::tools::phisingataubukan::encode_uri_component;

/// `SESSION_TIMEOUT` — 5 menit.
const SESSION_TIMEOUT_MS: i64 = 5 * 60 * 1000;
/// Batas jumlah hasil pencarian.
const MAX_PENCARIAN: usize = 10;
/// Batas jumlah sticker per pack.
const MAX_STIKER: usize = 20;

/// Endpoint pencarian.
fn url_pencarian(query: &str) -> String {
    format!(
        "https://my.izuka-api.xyz/api/search/stickerly-search?query={}",
        encode_uri_component(query.trim())
    )
}

/// Endpoint detail pack.
fn url_pack(pack: &str) -> String {
    format!(
        "https://my.izuka-api.xyz/api/search/stickerly-pack?url={}",
        encode_uri_component(pack)
    )
}

/// Nilai JSON untuk ditampilkan; field hilang menjadi `-`.
fn teks_nilai(nilai: Option<&Value>) -> String {
    match nilai {
        None => "-".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// Direktori URL tray, selalu diakhiri `/`.
fn prefix_stiker(tray: &str) -> String {
    match tray.rfind('/') {
        Some(i) => format!("{}/", &tray[..i]),
        None => "/".to_string(),
    }
}

/// `user.stickerly_session =...; db.save()`
/// `delete...; db.save()` dengan `Value::Null`.
fn mutasi_sesi(ctx: &Ctx, sesi: Value) -> Mutation {
    Mutation::SetUser {
        jid: ctx.sender.clone(),
        data: json!({ "stickerly_session": sesi }),
    }
}

/// Sesi kedaluwarsa bila `time` berupa angka dan umurnya melewati batas.
fn kedaluwarsa(sesi: &Value, sekarang: i64) -> bool {
    sesi.get("time")
        .and_then(Value::as_i64)
        .is_some_and(|t| sekarang - t > SESSION_TIMEOUT_MS)
}

fn unduh_pack(ctx: &Ctx, pack: &str) -> Reply {
    // Laporan proses mengunduh.
    let mengunduh = Reply::text("> Sedang mendownload sticker pack... ⏳");
    let gagal_ambil = || {
        Reply::sequence(vec![
            mengunduh.clone(),
            Reply::text(ctx.tr("plugins.stickerly.k13fae8cb59").to_string()),
        ])
    };
    let rusak = || Reply::sequence(vec![mengunduh.clone(), Reply::text(error_template(ctx))]);

    let Ok(res) = ctx.http.get(&url_pack(pack)) else {
        return rusak();
    };
    let data = res.json().unwrap_or(Value::Null);

    if !nilai_terisi(data.get("status")) {
        return gagal_ambil();
    }
    let Some(stiker) = data
        .get("result")
        .and_then(|r| r.get("stickers"))
        .and_then(Value::as_array)
        .filter(|s| !s.is_empty())
    else {
        return gagal_ambil();
    };
    let Some(info) = stiker[0].get("stickerPack") else {
        return rusak();
    };
    let Some(tray) = info.get("trayResourceUrl").and_then(Value::as_str) else {
        return rusak();
    };
    let prefix = prefix_stiker(tray);

    let urls: Vec<String> = stiker
        .iter()
        .take(MAX_STIKER)
        .map(|s| format!("{prefix}{}", teks_nilai(s.get("fileName"))))
        .collect();

    // Pack tanpa sticker.
    if urls.is_empty() {
        return Reply::sequence(vec![
            mengunduh,
            Reply::text(ctx.tr("plugins.stickerly.k125a47d1d1").to_string()),
        ]);
    }

    // Kirim sebagai satu sticker pack dengan metadata nama/author.
    let packname = info
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Sticker.ly Pack");
    let author = info
        .get("authorName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let dari_config = ctx.config().sticker.author.as_str();
            if dari_config.is_empty() {
                "Bot".to_string()
            } else {
                dari_config.to_string()
            }
        });

    let sumber: Vec<MediaSource> = urls.into_iter().map(MediaSource::url).collect();
    Reply::sequence(vec![
        mengunduh,
        Reply::sticker_pack(
            sumber,
            packname,
            author,
            "Sticker pack dari Sticker.ly",
            vec!["✨".to_string()],
        ),
    ])
}

#[plugin(
    name = "stickerly",
    alias = ["stikerly", "stickerlysearch"],
    category = "sticker",
    description = "Cari dan download sticker pack dari Sticker.ly",
    usage = ".stickerly <query / url>",
    example = ".stickerly anime",
    cooldown = 10,
    energi = 2,
    is_group = false,
    is_private = false
)]
pub fn stickerly(ctx: Ctx) -> Reply {
    let teks = ctx.text.as_str();

    if teks.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.stickerly.k19f74f0934",
            &[
                ("p0", &ctx.prefix.to_string()),
                ("p1", &ctx.command.to_string()),
            ],
        ));
    }

    if teks.contains("sticker.ly/s/") {
        return unduh_pack(&ctx, teks);
    }

    let Ok(res) = ctx.http.get(&url_pencarian(teks)) else {
        return Reply::text(error_template(&ctx)).with_reaction("☢");
    };
    let data = res.json().unwrap_or(Value::Null);
    let tidak_ditemukan = || {
        Reply::text(ctx.tr_fill("plugins.stickerly.kf2f792095f", &[("p0", teks)]))
            .with_reaction("❌")
    };

    if !nilai_terisi(data.get("status")) {
        return tidak_ditemukan();
    }
    let Some(hasil) = data
        .get("result")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    else {
        return tidak_ditemukan();
    };

    let mut daftar = ctx.tr_fill(
        "plugins.stickerly.k1ea64954d0",
        &[("p0", &teks.to_uppercase().to_string())],
    );
    let mut sesi = Vec::new();
    for (i, item) in hasil.iter().take(MAX_PENCARIAN).enumerate() {
        daftar.push_str(&format!(
            "*{}.* {} by {}\n",
            i + 1,
            teks_nilai(item.get("name")),
            teks_nilai(item.get("authorName"))
        ));
        sesi.push(json!({
            "name": item.get("name").cloned().unwrap_or(Value::Null),
            "url": item.get("shareUrl").cloned().unwrap_or(Value::Null),
            "author": item.get("authorName").cloned().unwrap_or(Value::Null),
        }));
    }
    daftar.push_str(
        "\n> 💡 *Kirim angka (contoh: 1)* untuk mendownload pack, atau ketik `batal` \
         untuk membatalkan pencarian.",
    );

    Reply::text(daftar)
        .with_reaction("✅")
        .with_mutation(mutasi_sesi(
            &ctx,
            json!({ "results": sesi, "time": now_ms() }),
        ))
}

/// Jawaban angka/batal untuk pencarian Sticker.ly yang sedang aktif.
#[oktz_plugin_api::answer_handler]
pub fn stickerly_answer(ctx: &Ctx) -> Option<Reply> {
    if ctx.text.trim().is_empty() {
        return None;
    }

    let sesi = ctx.user_field("stickerly_session").cloned()?;
    if !nilai_terisi(Some(&sesi)) {
        return None;
    }

    if kedaluwarsa(&sesi, now_ms()) {
        return Some(
            Reply::text(
                "⏰ *SESI KEDALUWARSA*\n\nSesi pencarian stickerly sudah berakhir karena \
                 lebih dari 5 menit. Silakan ulangi perintah.",
            )
            .with_mutation(mutasi_sesi(ctx, Value::Null)),
        );
    }

    let teks = ctx.text.trim().to_lowercase();

    if teks == "batal" || teks == "cancel" {
        return Some(
            Reply::text(ctx.tr("plugins.stickerly.ke8de74d792").to_string())
                .with_mutation(mutasi_sesi(ctx, Value::Null)),
        );
    }

    let pilihan: usize = teks.parse().ok()?;
    let hasil = sesi.get("results").and_then(Value::as_array)?;
    if pilihan == 0 || pilihan > hasil.len() {
        return None;
    }

    let url = teks_nilai(hasil[pilihan - 1].get("url"));

    Some(unduh_pack(ctx, &url).with_mutation(mutasi_sesi(ctx, Value::Null)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    /// Antrean balasan; habis = error jaringan.
    #[derive(Debug)]
    struct Stub {
        antrean: Mutex<Vec<String>>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn baru(balasan: Vec<Value>) -> Arc<Stub> {
            Arc::new(Stub {
                antrean: Mutex::new(balasan.into_iter().map(|b| b.to_string()).collect()),
                seen: Mutex::new(Vec::new()),
            })
        }

        fn offline() -> Arc<Stub> {
            Self::baru(Vec::new())
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let berikutnya = {
                let mut q = self.antrean.lock().unwrap();
                if q.is_empty() {
                    None
                } else {
                    Some(q.remove(0))
                }
            };
            match berikutnya {
                Some(b) => Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(b.into_bytes()),
                        mimetype: None,
                    },
                    headers: Vec::new(),
                }),
                None => Err(HttpError {
                    message: "offline".into(),
                }),
            }
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
    }

    fn ctx_command(http: Arc<Stub>, teks: &str) -> Ctx {
        Ctx {
            text: teks.to_string(),
            args: teks.split_whitespace().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "stickerly".into(),
            http,
            ..Ctx::default()
        }
    }

    fn jalankan(http: Arc<Stub>, teks: &str) -> Reply {
        stickerly(ctx_command(http, teks))
    }

    fn ctx_jawaban(http: Arc<Stub>, teks: &str, sesi: Value) -> Ctx {
        Ctx {
            text: teks.to_string(),
            sender: ME.into(),
            chat: ME.into(),
            user_data: json!({ "stickerly_session": sesi }),
            http,
            ..Ctx::default()
        }
    }

    fn teks_dari(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn teks_terakhir(r: &Reply) -> String {
        match r.without_mutations() {
            Reply::Sequence(list) => list
                .iter()
                .rev()
                .find_map(Reply::text_body)
                .unwrap_or("")
                .to_string(),
            lain => lain.text_body().unwrap_or("").to_string(),
        }
    }

    /// Isi `Reply::sticker_pack` di dalam `Sequence` yang dikembalikan
    /// `unduh_pack`.
    fn pack_dari(list: &[Reply]) -> (&[Option<MediaSource>], &str, &str, &str, &[String]) {
        list.iter()
            .find_map(|item| match item {
                Reply::StickerPack {
                    stickers,
                    name,
                    publisher,
                    description,
                    emojis,
                } => Some((
                    stickers.as_slice(),
                    name.as_str(),
                    publisher.as_str(),
                    description.as_str(),
                    emojis.as_slice(),
                )),
                _ => None,
            })
            .expect("harus ada Reply::StickerPack")
    }

    fn url_dari_pack(stickers: &[Option<MediaSource>]) -> Vec<&str> {
        stickers
            .iter()
            .filter_map(|s| match s {
                Some(MediaSource::Url { url, .. }) => Some(url.as_str()),
                _ => None,
            })
            .collect()
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    /// `stickerly_session` yang ditulis mutasi SetUser.
    fn sesi_tertulis(r: &Reply) -> Value {
        let mutasi = r.mutations();
        assert_eq!(mutasi.len(), 1, "harus tepat satu mutasi SetUser");
        match &mutasi[0] {
            Mutation::SetUser { jid, data } => {
                assert_eq!(jid, ME);
                data["stickerly_session"].clone()
            }
            other => panic!("harus SetUser, dapat {other:?}"),
        }
    }

    fn hasil_pencarian(n: usize) -> Value {
        let hasil: Vec<Value> = (1..=n)
            .map(|i| {
                json!({
                    "name": format!("Pack {i}"),
                    "shareUrl": format!("https://sticker.ly/s/AAA{i}"),
                    "authorName": format!("Penulis {i}"),
                })
            })
            .collect();
        json!({ "status": true, "result": hasil })
    }

    fn isi_pack(n: usize) -> Value {
        let stiker: Vec<Value> = (1..=n)
            .map(|i| {
                json!({
                    "fileName": format!("{i}.webp"),
                    "stickerPack": {
                        "trayResourceUrl": "https://cdn.stickerly/tray.png",
                        "name": "Pack Lucu",
                        "authorName": "Penulis Pack",
                    },
                })
            })
            .collect();
        json!({ "status": true, "result": { "stickers": stiker } })
    }

    #[test]
    fn plugin_metadata_and_aliases() {
        let p = oktz_plugin_api::find("stickerly").unwrap();
        assert_eq!(p.meta.name, "stickerly");
        assert_eq!(p.meta.alias, ["stikerly", "stickerlysearch"]);
        assert_eq!(p.meta.category, "sticker");
        assert_eq!(
            p.meta.description,
            "Cari dan download sticker pack dari Sticker.ly"
        );
        assert_eq!(p.meta.usage, ".stickerly <query / url>");
        assert_eq!(p.meta.example, ".stickerly anime");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 2);
        // Flag permission default false.
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn url_api_ter_encode_mirip_encodeuricomponent() {
        assert_eq!(
            url_pencarian("  anime lucu "),
            "https://my.izuka-api.xyz/api/search/stickerly-search?query=anime%20lucu"
        );
        assert_eq!(
            url_pack("https://sticker.ly/s/AAA"),
            "https://my.izuka-api.xyz/api/search/stickerly-pack?url=https%3A%2F%2Fsticker.ly%2Fs%2FAAA"
        );
    }

    #[test]
    fn prefix_stiker_mirip_split_slice_join() {
        assert_eq!(prefix_stiker("https://cdn/tray.png"), "https://cdn/");
        assert_eq!(prefix_stiker("https://cdn/dir/"), "https://cdn/dir/");
        assert_eq!(prefix_stiker("tray.png"), "/");
    }

    #[test]
    fn teks_nilai_menangani_field_hilang_dan_null() {
        assert_eq!(teks_nilai(None), "-");
        assert_eq!(teks_nilai(Some(&Value::Null)), "null");
        assert_eq!(teks_nilai(Some(&json!("x"))), "x");
        assert_eq!(teks_nilai(Some(&json!(7))), "7");
    }

    #[test]
    fn teks_kosong_membalas_kartu_pakai() {
        let http = Stub::offline();
        let r = jalankan(http.clone(), "");
        assert_eq!(
            teks_dari(&r),
            "⚠️ Harap masukkan kata kunci pencarian atau URL Sticker.ly!\n\
             Contoh: `.stickerly anime`"
        );
        assert_eq!(reaksi(&r), None);
        assert!(r.mutations().is_empty());
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn pencarian_sukses_menyimpan_sesi_dan_menyusun_daftar() {
        let http = Stub::baru(vec![hasil_pencarian(12)]);
        let r = jalankan(http.clone(), "anime");

        let t = teks_dari(&r);
        assert!(
            t.starts_with("🎨 *HASIL PENCARIAN STICKER.LY: ANIME*"),
            "{t}"
        );
        assert!(
            t.contains("Ditemukan beberapa pack, pilih salah satu ya:"),
            "{t}"
        );
        assert!(t.contains("*1.* Pack 1 by Penulis 1\n"), "{t}");
        assert!(t.contains("*10.* Pack 10 by Penulis 10\n"), "{t}");
        assert!(!t.contains("*11.*"), "maks 10 hasil: {t}");
        assert!(
            t.contains(
                "> 💡 *Kirim angka (contoh: 1)* untuk mendownload pack, atau ketik \
                 `batal` untuk membatalkan pencarian."
            ),
            "{t}"
        );
        assert_eq!(reaksi(&r), Some("✅"));

        let sesi = sesi_tertulis(&r);
        assert_eq!(sesi["results"].as_array().unwrap().len(), 10);
        assert_eq!(sesi["results"][0]["name"], json!("Pack 1"));
        assert_eq!(
            sesi["results"][0]["url"],
            json!("https://sticker.ly/s/AAA1")
        );
        assert_eq!(sesi["results"][0]["author"], json!("Penulis 1"));
        assert!(sesi["time"].as_i64().unwrap() > 0);

        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            &["https://my.izuka-api.xyz/api/search/stickerly-search?query=anime"]
        );
    }

    #[test]
    fn pencarian_tanpa_hasil_atau_status_salah() {
        for body in [
            json!({}),
            json!({ "status": true }),
            json!({ "status": true, "result": [] }),
            json!({
                "status": false,
                "result": [{ "name": "x", "shareUrl": "u", "authorName": "a" }],
            }),
            Value::Null,
        ] {
            let r = jalankan(Stub::baru(vec![body.clone()]), "anime");
            assert_eq!(reaksi(&r), Some("❌"), "{body}");
            assert_eq!(
                teks_dari(&r),
                "Maaf, sticker pack untuk \"anime\" tidak ditemukan. Coba kata kunci lain.",
                "{body}"
            );
            assert!(r.mutations().is_empty(), "{body}");
        }
    }

    #[test]
    fn kegagalan_jaringan_membalas_error_template() {
        let r = jalankan(Stub::offline(), "anime");
        assert_eq!(
            teks_dari(&r),
            "☢ Ehhh~ command `.stickerly` lagi ada kendala, User\n\
             B-bukan karena kamu salah kok... coba lagi nanti ya (˃̣̣̥ᯅ˂̣̣̥)\n\n\
             _Jika masalah berlanjut, hubungi owner bot_"
        );
        assert_eq!(reaksi(&r), Some("☢"));
    }

    #[test]
    fn url_pack_di_teks_langsung_mengirim_stiker() {
        let http = Stub::baru(vec![isi_pack(3)]);
        let r = jalankan(http.clone(), "https://sticker.ly/s/AAA");

        assert_eq!(reaksi(&r), None, "Sequence tidak bisa dibarengi reaksi");
        let Reply::Sequence(list) = r.without_mutations() else {
            panic!("harus Sequence, dapat {:?}", r.without_mutations());
        };
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0].text_body(),
            Some("> Sedang mendownload sticker pack... ⏳")
        );
        let (stickers, name, publisher, description, emojis) = pack_dari(list);
        assert_eq!(
            url_dari_pack(stickers),
            vec![
                "https://cdn.stickerly/1.webp",
                "https://cdn.stickerly/2.webp",
                "https://cdn.stickerly/3.webp",
            ]
        );
        assert_eq!(name, "Pack Lucu");
        assert_eq!(publisher, "Penulis Pack");
        assert_eq!(description, "Sticker pack dari Sticker.ly");
        assert_eq!(emojis, ["✨"]);
        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            &[
                "https://my.izuka-api.xyz/api/search/stickerly-pack?url=https%3A%2F%2Fsticker.ly%2Fs%2FAAA"
            ]
        );
    }

    #[test]
    fn lebih_dari_dua_puluh_stiker_dipotong() {
        let r = jalankan(Stub::baru(vec![isi_pack(25)]), "https://sticker.ly/s/AAA");
        let Reply::Sequence(list) = r.without_mutations() else {
            panic!("harus Sequence, dapat {:?}", r.without_mutations());
        };
        assert_eq!(list.len(), 2);
        let (stickers, ..) = pack_dari(list);
        let urls = url_dari_pack(stickers);
        assert_eq!(urls.len(), 20);
        assert_eq!(urls[19], "https://cdn.stickerly/20.webp");
    }

    #[test]
    fn status_pack_salah_atau_tanpa_stiker_dibalas_gagal() {
        for body in [
            json!({}),
            json!({ "status": true, "result": {} }),
            json!({ "status": true, "result": { "stickers": [] } }),
            Value::Null,
        ] {
            let r = jalankan(Stub::baru(vec![body.clone()]), "https://sticker.ly/s/AAA");
            assert_eq!(reaksi(&r), None, "{body}");
            assert_eq!(
                teks_terakhir(&r),
                "❌ Gagal mengambil detail pack.",
                "{body}"
            );
            assert!(r.mutations().is_empty(), "{body}");
        }
    }

    #[test]
    fn pack_tanpa_tray_atau_stickerpack_ikut_jalur_catch_luar() {
        for body in [
            json!({ "status": true, "result": { "stickers": [{ "fileName": "a.webp" }] } }),
            json!({
                "status": true,
                "result": { "stickers": [{ "fileName": "a.webp", "stickerPack": { "name": "X" } }] },
            }),
            json!({ "status": true, "result": { "stickers": ["bukan objek"] } }),
        ] {
            let r = jalankan(Stub::baru(vec![body.clone()]), "https://sticker.ly/s/AAA");
            assert_eq!(reaksi(&r), None, "{body}");
            assert!(teks_terakhir(&r).contains("lagi ada kendala"), "{body}");
        }
    }

    #[test]
    fn batas_kedaluwarsa_lima_menit() {
        let t = 1_000_000;
        assert!(!kedaluwarsa(&json!({ "time": t }), t + SESSION_TIMEOUT_MS));
        assert!(kedaluwarsa(
            &json!({ "time": t }),
            t + SESSION_TIMEOUT_MS + 1
        ));
        // Tanpa `time`, sesi tidak dianggap kedaluwarsa.
        assert!(!kedaluwarsa(
            &json!({ "results": [] }),
            t + SESSION_TIMEOUT_MS + 1
        ));
        assert!(!kedaluwarsa(
            &json!({ "time": "x" }),
            t + SESSION_TIMEOUT_MS + 1
        ));
    }

    #[test]
    fn jawaban_tanpa_sesi_diabaikan() {
        assert!(stickerly_answer(&ctx_jawaban(Stub::offline(), "1", Value::Null)).is_none());
        assert!(stickerly_answer(&ctx_jawaban(Stub::offline(), "   ", Value::Null)).is_none());
        assert!(stickerly_answer(&ctx_jawaban(Stub::offline(), "", Value::Null)).is_none());
        // `user_data` Null (user belum pernah ada di store) — `db.getUser` miss.
        let ctx = Ctx {
            text: "1".into(),
            sender: ME.into(),
            chat: ME.into(),
            http: Stub::offline(),
            ..Ctx::default()
        };
        assert!(stickerly_answer(&ctx).is_none());
    }

    #[test]
    fn jawaban_batal_menghapus_sesi() {
        let sesi = json!({
            "results": [{ "name": "Pack", "url": "https://sticker.ly/s/AAA", "author": "A" }],
            "time": now_ms(),
        });
        for kata in ["batal", "CANCEL", "  Batal  "] {
            let r = stickerly_answer(&ctx_jawaban(Stub::offline(), kata, sesi.clone()))
                .expect("harus menjawab");
            assert_eq!(teks_dari(&r), "🚪 Pencarian stickerly dibatalkan.");
            assert_eq!(reaksi(&r), None);
            assert_eq!(sesi_tertulis(&r), Value::Null);
        }
    }

    #[test]
    fn jawaban_angka_di_luar_rentang_atau_bukan_angka_diabaikan() {
        let sesi = json!({
            "results": [{ "url": "u" }, { "url": "u2" }],
            "time": now_ms(),
        });
        for teks in ["0", "3", "abc", "-1"] {
            assert!(
                stickerly_answer(&ctx_jawaban(Stub::offline(), teks, sesi.clone())).is_none(),
                "{teks}"
            );
        }
        // Input dengan sisa karakter non-digit ditolak sebagai pilihan tidak valid.
        assert!(stickerly_answer(&ctx_jawaban(Stub::offline(), "2abc", sesi.clone())).is_none());
        // Session tanpa daftar hasil diabaikan.
        let tanpa_hasil = json!({ "time": now_ms() });
        assert!(stickerly_answer(&ctx_jawaban(Stub::offline(), "1", tanpa_hasil)).is_none());
    }

    #[test]
    fn jawaban_angka_mengunduh_pack_dan_menghapus_sesi() {
        let http = Stub::baru(vec![isi_pack(2)]);
        let sesi = json!({
            "results": [
                { "name": "Pack 1", "url": "https://sticker.ly/s/AAA1", "author": "A" },
                { "name": "Pack 2", "url": "https://sticker.ly/s/AAA2", "author": "B" },
            ],
            "time": now_ms(),
        });
        let r = stickerly_answer(&ctx_jawaban(http.clone(), "2", sesi)).expect("harus menjawab");

        assert_eq!(reaksi(&r), None, "Sequence tidak bisa dibarengi reaksi");
        let Reply::Sequence(list) = r.without_mutations() else {
            panic!("harus Sequence, dapat {:?}", r.without_mutations());
        };
        assert_eq!(list.len(), 2);
        let (stickers, ..) = pack_dari(list);
        assert_eq!(
            url_dari_pack(stickers),
            vec![
                "https://cdn.stickerly/1.webp",
                "https://cdn.stickerly/2.webp",
            ]
        );
        assert_eq!(sesi_tertulis(&r), Value::Null);
        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            &[
                "https://my.izuka-api.xyz/api/search/stickerly-pack?url=https%3A%2F%2Fsticker.ly%2Fs%2FAAA2"
            ]
        );
    }

    #[test]
    fn jawaban_sesi_kedaluwarsa_dihapus_dan_diberi_tahu() {
        let http = Stub::offline();
        let sesi = json!({
            "results": [{ "name": "Pack", "url": "https://sticker.ly/s/AAA", "author": "A" }],
            "time": now_ms() - SESSION_TIMEOUT_MS - 1,
        });
        let r = stickerly_answer(&ctx_jawaban(http.clone(), "1", sesi)).expect("harus menjawab");

        assert!(
            teks_dari(&r).contains("⏰ *SESI KEDALUWARSA*"),
            "{}",
            teks_dari(&r)
        );
        assert_eq!(reaksi(&r), None);
        assert_eq!(sesi_tertulis(&r), Value::Null);
        assert!(
            http.seen.lock().unwrap().is_empty(),
            "tidak ada HTTP saat kedaluwarsa"
        );
    }
}
