//! Kirim source code plugin dari repositori GitHub `OktzO/oktz-rs`.

use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};
use serde_json::Value;

use super::addplugin::push_name;

/// Repositori sumber plugin.
pub(crate) const REPO: &str = "OktzO/oktz-rs";
/// Cabang yang dibaca.
pub(crate) const CABANG: &str = "main";

/// Akar pohon plugin Rust.
const AKAR: [(&str, &str); 1] = [("plugin/src", "rs")];

/// Teks bantuan.
pub(crate) fn bantuan(nama: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.getplugin.kf5bc316def",
        &[("p0", &format!("{}", nama))],
    )
}

/// Nama plugin tidak valid.
pub(crate) const NAMA_INVALID: &str = "❌ Nama plugin tidak valid.";

/// Plugin tidak ditemukan + daftar serupa.
pub(crate) fn tidak_ditemukan(nama: &str, push: &str, mirip: &[String]) -> String {
    let mut out = crate::common::i18n_tr_fill(
        "plugins.getplugin.k698007ee0f",
        &[("p0", &format!("{}", push)), ("p1", &format!("{}", nama))],
    );
    if !mirip.is_empty() {
        out.push_str(&crate::common::i18n_tr("plugins.getplugin.kcfea6a133e"));
        for s in mirip {
            out.push_str(&format!("- {s}\n"));
        }
    }
    out
}

/// `^[\\w-]+$` untuk kategori dan `^[\\w.-]+$` untuk nama berkas.
fn nama_valid(kategori: &str, berkas: &str) -> bool {
    let kategori_ok = kategori
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let berkas_ok = berkas
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
    kategori_ok && berkas_ok && !kategori.is_empty() && !berkas.is_empty()
}

/// URL raw GitHub untuk jalur relatif di dalam repo.
pub(crate) fn raw_url(jalur: &str) -> String {
    format!("https://raw.githubusercontent.com/{REPO}/{CABANG}/{jalur}")
}

/// URL API tree GitHub (satu permintaan untuk seluruh pohon repo).
pub(crate) fn tree_url() -> String {
    format!("https://api.github.com/repos/{REPO}/git/trees/{CABANG}?recursive=1")
}

/// Satu hasil pencarian: `(kategori, nama_berkas, jalur_lengkap)`.
struct Hasil {
    kategori: String,
    berkas: String,
    jalur: String,
}

/// Ambil daftar jalur `.rs` di bawah `plugin/src` dari GitHub.
fn daftar_github(ctx: &Ctx) -> Result<Vec<String>, String> {
    let req = HttpCall::get(tree_url())
        .header("User-Agent", "oktz-rs-bot")
        .header("Accept", "application/vnd.github+json")
        .terima_semua_status()
        .with_timeout(15_000);
    let res = ctx.http.call(&req).map_err(|e| e.message)?;
    if res.status != 200 {
        return Err(format!("HTTP {}", res.status));
    }
    let data = res.json().ok_or_else(|| "respons bukan JSON".to_string())?;
    Ok(daftar_dari_tree(&data))
}

/// Ekstrak jalur `plugin/src/<kategori>/<berkas>.rs` dari respons tree GitHub.
pub(crate) fn daftar_dari_tree(data: &Value) -> Vec<String> {
    let Some(tree) = data.get("tree").and_then(Value::as_array) else {
        return Vec::new();
    };
    tree.iter()
        .filter_map(|item| item.get("path").and_then(Value::as_str))
        .filter(|p| p.starts_with("plugin/src/") && p.ends_with(".rs"))
        .map(str::to_string)
        .collect()
}

/// Cari berkas plugin berdasarkan nama berkas (tanpa `.rs`) di daftar jalur.
fn cari_di_daftar(daftar: &[String], nama: &str) -> Option<Hasil> {
    let target = nama.to_lowercase();
    for jalur in daftar {
        let Some(sisa) = jalur.strip_prefix("plugin/src/") else {
            continue;
        };
        let Some((kategori, berkas)) = sisa.split_once('/') else {
            continue;
        };
        let base = berkas.strip_suffix(".rs").unwrap_or(berkas);
        if base.to_lowercase() == target {
            return Some(Hasil {
                kategori: kategori.to_string(),
                berkas: berkas.to_string(),
                jalur: jalur.clone(),
            });
        }
    }
    None
}

/// Nama plugin mirip berdasarkan daftar jalur, maksimal 5.
fn mirip_dari_daftar(daftar: &[String], nama: &str) -> Vec<String> {
    let target = nama.to_lowercase();
    let mut hasil = Vec::new();
    for jalur in daftar {
        let Some(sisa) = jalur.strip_prefix("plugin/src/") else {
            continue;
        };
        let Some((kategori, berkas)) = sisa.split_once('/') else {
            continue;
        };
        let base = berkas.strip_suffix(".rs").unwrap_or(berkas).to_lowercase();
        if base.contains(&target) || target.contains(&base) {
            hasil.push(format!("{kategori}/{berkas}"));
        }
    }
    hasil.truncate(5);
    hasil
}

/// Unduh isi berkas mentah dari GitHub.
fn ambil_raw(ctx: &Ctx, jalur: &str) -> Result<Vec<u8>, String> {
    let req = HttpCall::get(raw_url(jalur))
        .header("User-Agent", "oktz-rs-bot")
        .terima_semua_status()
        .with_timeout(15_000);
    let res = ctx.http.call(&req).map_err(|e| e.message)?;
    if res.status != 200 {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(res.body.bytes().to_vec())
}

/// Caption dokumen.
pub(crate) fn caption(kategori: &str, berkas: &str, ukuran: usize) -> String {
    crate::common::i18n_tr_fill(
        "plugins.getplugin.kc316864d5f",
        &[
            ("p0", &format!("{}", kategori)),
            ("p1", &format!("{}", berkas)),
            ("p2", &format!("{}", ukuran)),
        ],
    )
}

#[plugin(
    name = "getplugin",
    alias = ["gp", "getcode", "plugincode", "sourcecode"],
    category = "owner",
    description = "Dapatkan source code plugin dari GitHub",
    usage = ".getplugin <nama plugin>",
    example = ".getplugin menu",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn getplugin(ctx: Ctx) -> Reply {
    if !ctx.is_owner {
        return Reply::text(ctx.tr("plugins.getplugin.k813f6db72b").to_string());
    }

    let plugin_name = ctx
        .args
        .first()
        .map(|a| a.trim().to_string())
        .unwrap_or_default();

    if plugin_name.is_empty() {
        return Reply::text(bantuan(push_name(&ctx)));
    }

    // Jalur eksplisit: `kategori/berkas`.
    if plugin_name.contains('/') {
        let mut bagian = plugin_name.splitn(2, '/');
        let kategori = bagian.next().unwrap_or_default().to_string();
        let berkas = bagian.next().unwrap_or_default().to_string();
        if !nama_valid(&kategori, &berkas) {
            return Reply::text(NAMA_INVALID);
        }
        let berkas = if berkas.ends_with(".rs") {
            berkas
        } else {
            format!("{berkas}.rs")
        };
        let jalur = format!("plugin/src/{kategori}/{berkas}");
        return match ambil_raw(&ctx, &jalur) {
            Ok(byte) => kirim_bytes(&kategori, &berkas, byte),
            Err(e) => Reply::text(ctx.tr_fill("plugins.getplugin.github_gagal", &[("p0", &e)])),
        };
    }

    // Nama saja: cari di pohon repo GitHub.
    let daftar = match daftar_github(&ctx) {
        Ok(d) => d,
        Err(e) => {
            return Reply::text(ctx.tr_fill("plugins.getplugin.github_gagal", &[("p0", &e)]));
        }
    };

    if let Some(hasil) = cari_di_daftar(&daftar, &plugin_name) {
        return match ambil_raw(&ctx, &hasil.jalur) {
            Ok(byte) => kirim_bytes(&hasil.kategori, &hasil.berkas, byte),
            Err(e) => Reply::text(ctx.tr_fill("plugins.getplugin.github_gagal", &[("p0", &e)])),
        };
    }

    let mirip = mirip_dari_daftar(&daftar, &plugin_name);
    Reply::text(tidak_ditemukan(&plugin_name, push_name(&ctx), &mirip))
}

/// Bungkus byte jadi dokumen.
fn kirim_bytes(kategori: &str, berkas: &str, byte: Vec<u8>) -> Reply {
    Reply::document(
        MediaSource::bytes(byte.clone()).with_mimetype("text/plain"),
        berkas.to_string(),
    )
    .with_caption(caption(kategori, berkas, byte.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::berkas::BerkasPalsu;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        tree: Option<String>,
        file: Option<String>,
        panggilan: Mutex<Vec<String>>,
    }

    impl Stub {
        fn baru() -> Arc<Stub> {
            Arc::new(Stub::default())
        }
        fn dengan_tree(tree: Value) -> Arc<Stub> {
            Arc::new(Stub {
                tree: Some(tree.to_string()),
                file: Some("fn main() {}".into()),
                ..Default::default()
            })
        }
        fn dengan_file(isi: &str) -> Arc<Stub> {
            Arc::new(Stub {
                file: Some(isi.to_string()),
                ..Default::default()
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.panggilan.lock().unwrap().push(url.to_string());
            let body = if url.contains("api.github.com") {
                self.tree.clone()
            } else {
                self.file.clone()
            };
            match body {
                Some(b) => Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(b.into_bytes()),
                        mimetype: None,
                    },
                    headers: Vec::new(),
                }),
                None => Ok(HttpResponse {
                    status: 404,
                    body: HttpBody::Bytes {
                        data: Arc::from(Vec::<u8>::new()),
                        mimetype: None,
                    },
                    headers: Vec::new(),
                }),
            }
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.get(&req.url)
        }
    }

    fn ctx_dengan(http: Arc<dyn HttpGet>) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "getplugin".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            push_name: "Fauzan".into(),
            text: String::new(),
            args: Vec::new(),
            is_owner: true,
            berkas: Arc::new(BerkasPalsu::baru()),
            http,
            ..Default::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn meta_dan_alias_sesuai() {
        let p = oktz_plugin_api::find("getplugin").unwrap();
        assert_eq!(p.meta.name, "getplugin");
        assert_eq!(p.meta.alias, ["gp", "getcode", "plugincode", "sourcecode"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(
            p.meta.description,
            "Dapatkan source code plugin dari GitHub"
        );
        assert_eq!(p.meta.usage, ".getplugin <nama plugin>");
        assert_eq!(p.meta.example, ".getplugin menu");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
    }

    #[test]
    fn alias_gp_menunjuk_getplugin() {
        assert_eq!(oktz_plugin_api::find("gp").unwrap().meta.name, "getplugin");
    }

    #[test]
    fn bukan_owner_menolak() {
        let mut ctx = ctx_dengan(Stub::baru());
        ctx.is_owner = false;
        let r = getplugin(ctx);
        assert_eq!(teks(&r), "❌ *Owner Only!*");
    }

    #[test]
    fn tanpa_nama_menampilkan_bantuan() {
        let r = getplugin(ctx_dengan(Stub::baru()));
        assert!(teks(&r).contains("Halo *Fauzan*"));
        assert!(teks(&r).contains(".getplugin <nama plugin>"));
    }

    #[test]
    fn nama_dengan_slash_ambil_langsung_dari_raw_github() {
        let http = Stub::dengan_file("fn main() {}\n");
        let mut ctx = ctx_dengan(http.clone());
        ctx.args = vec!["owner/menu".into()];
        let r = getplugin(ctx);
        match r.without_mutations() {
            Reply::Document {
                caption, file_name, ..
            } => {
                assert_eq!(file_name, "menu.rs");
                assert!(caption.contains("owner/menu.rs"), "{caption}");
            }
            other => panic!("harus Document, dapat {other:?}"),
        }
        let p = http.panggilan.lock().unwrap().clone();
        assert_eq!(
            p,
            ["https://raw.githubusercontent.com/OktzO/oktz-rs/main/plugin/src/owner/menu.rs"]
        );
    }

    #[test]
    fn nama_saja_cari_di_tree_github_lalu_unduh_raw() {
        let tree = serde_json::json!({
            "tree": [
                {"path": "plugin/src/owner/menu.rs"},
                {"path": "plugin/src/owner/menu_lain.rs"},
                {"path": "plugin/src/menu/bukan.rs"}
            ]
        });
        let http = Stub::dengan_tree(tree);
        let mut ctx = ctx_dengan(http.clone());
        ctx.args = vec!["menu".into()];
        let r = getplugin(ctx);
        match r.without_mutations() {
            Reply::Document {
                file_name, caption, ..
            } => {
                assert_eq!(file_name, "menu.rs");
                assert!(caption.contains("owner/menu.rs"), "{caption}");
            }
            other => panic!("harus Document, dapat {other:?}"),
        }
        let p = http.panggilan.lock().unwrap().clone();
        assert_eq!(p.len(), 2);
        assert!(p[0].contains("api.github.com"));
        assert!(p[1].ends_with("plugin/src/owner/menu.rs"));
    }

    #[test]
    fn tidak_ada_menampilkan_mirip_dari_tree() {
        let tree = serde_json::json!({
            "tree": [{"path": "plugin/src/owner/menu2.rs"}]
        });
        let mut ctx = ctx_dengan(Stub::dengan_tree(tree));
        ctx.args = vec!["menu".into()];
        let r = getplugin(ctx);
        let t = teks(&r);
        assert!(
            t.starts_with("Maaf ya *Fauzan*, plugin dengan nama *menu*"),
            "{t}"
        );
        assert!(t.contains("owner/menu2.rs"), "{t}");
    }

    #[test]
    fn nama_dengan_slash_divalidasi() {
        let mut ctx = ctx_dengan(Stub::baru());
        ctx.args = vec!["../rahasia/file".into()];
        let r = getplugin(ctx);
        assert_eq!(teks(&r), NAMA_INVALID);
    }

    #[test]
    fn tree_gagal_menampilkan_error_github() {
        let mut ctx = ctx_dengan(Stub::baru());
        ctx.args = vec!["menu".into()];
        let r = getplugin(ctx);
        assert!(teks(&r).contains("GitHub"), "{}", teks(&r));
        assert!(teks(&r).contains("404"), "{}", teks(&r));
    }

    #[test]
    fn caption_pola() {
        assert_eq!(
            caption("owner", "menu.js", 1234),
            "📁 *owner/menu.js*\n1234 bytes"
        );
    }

    #[test]
    fn daftar_dari_tree_filter_rs() {
        let data = serde_json::json!({
            "tree": [
                {"path": "plugin/src/owner/menu.rs"},
                {"path": "plugin/src/owner/menu.js"},
                {"path": "lib/oktz-core/x.rs"}
            ]
        });
        assert_eq!(daftar_dari_tree(&data), ["plugin/src/owner/menu.rs"]);
    }
}
