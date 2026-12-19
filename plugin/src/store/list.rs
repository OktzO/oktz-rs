use oktz_plugin_api::registry::MediaSource;
use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

const EMPTY: &str = "📋 *Belum Ada Informasi Toko*\n\nSaat ini belum ada informasi yang ditambahkan oleh admin 😔\n\nSilakan cek kembali nanti atau hubungi admin untuk informasi lebih lanjut.\n\n_Terima kasih atas ketertarikan Anda_ 🙏";
const FOOTER: &str = "💡 _Ketik `";
const FOOTER_TAIL: &str = "` untuk membaca detail informasi_";

/// `l.image ? "🖼️": l.video ? "🎬": "📝"` —.
fn media_icon(item: &Value) -> &'static str {
    if has_media_field(item, "image") {
        "🖼️"
    } else if has_media_field(item, "video") {
        "🎬"
    } else {
        "📝"
    }
}

/// Nilai media dianggap ada bila bukan `null`, `false`, `0`, atau string kosong.
fn has_media_field(item: &Value, key: &str) -> bool {
    match item.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

#[plugin(
    name = "list",
    alias = ["liststore", "daftar", "info"],
    category = "store",
    description = "📋 Lihat daftar informasi toko",
    usage = ".list atau .list <nomor>",
    example = ".list 1",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn list(ctx: Ctx) -> Reply {
    let lists = ctx.setting_list("storeLists");

    if lists.is_empty() {
        return Reply::text(EMPTY);
    }

    if let Some(idx) = ctx
        .text
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .filter(|idx| *idx < lists.len())
    {
        let item = &lists[idx];
        let txt = item
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("-")
            .to_string();
        return match (item.get("image"), item.get("video")) {
            (Some(Value::String(url)), _) if !url.is_empty() => {
                Reply::image(MediaSource::url(url), txt)
            }
            _ => Reply::text(txt),
        };
    }

    let mut txt = ctx.tr("plugins.list.kc0b52d4e75").to_string();
    txt.push_str(&ctx.tr("plugins.list.kd9246b9572"));
    txt.push_str(&ctx.tr_fill(
        "plugins.list.k6694bb0a31",
        &[("p0", &ctx.prefix.to_string())],
    ));
    for (i, item) in lists.iter().enumerate() {
        txt.push_str(&format!(
            "*{}.* {} *{}*\n",
            i + 1,
            media_icon(item),
            item.get("name").and_then(Value::as_str).unwrap_or("-")
        ));
    }
    txt.push('\n');
    txt.push_str(&ctx.tr_fill(
        "plugins.list.k2c517a2a18",
        &[
            ("p0", FOOTER),
            ("p1", &ctx.prefix.to_string()),
            ("p2", FOOTER_TAIL),
        ],
    ));
    Reply::text(txt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(settings: serde_json::Value, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "list".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find("list").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("list").unwrap();
        assert_eq!(p.meta.name, "list");
        assert_eq!(p.meta.alias, ["liststore", "daftar", "info"]);
        assert_eq!(p.meta.category, "store");
        assert_eq!(p.meta.description, "📋 Lihat daftar informasi toko");
        assert_eq!(p.meta.usage, ".list atau .list <nomor>");
        assert_eq!(p.meta.example, ".list 1");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn aliases_resolve() {
        for a in ["liststore", "info"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "list");
        }
        // `commands` atas `aliases`, jadi `daftar` memang milik plugin itu.
        assert_eq!(oktz_plugin_api::find("daftar").unwrap().meta.name, "daftar");
    }

    #[test]
    fn an_absent_setting_shows_the_empty_branch() {
        assert_eq!(text_of(&run(serde_json::json!({}), "")), EMPTY);
    }

    #[test]
    fn a_present_but_empty_list_shows_the_same_empty_branch() {
        assert_eq!(
            text_of(&run(serde_json::json!({"storeLists": []}), "")),
            EMPTY
        );
    }

    #[test]
    fn the_listing_numbers_every_item_with_its_media_icon() {
        let r = run(
            serde_json::json!({"storeLists": [
                {"name": "S&K", "content": "isi"},
                {"name": "Order", "content": "isi", "image": "https://x/a.png"},
                {"name": "Promo", "content": "isi", "video": "https://x/b.mp4"}
            ]}),
            "",
        );
        assert_eq!(
            text_of(&r),
            concat!(
                "📋 *DAFTAR INFORMASI TOKO*\n\n",
                "Berikut informasi yang tersedia saat ini 📝\n",
                "Ketik `.list <nomor>` untuk melihat detail.\n\n",
                "*1.* 📝 *S&K*\n",
                "*2.* 🖼️ *Order*\n",
                "*3.* 🎬 *Promo*\n",
                "\n",
                "💡 _Ketik `.list <nomor>` untuk membaca detail informasi_"
            )
        );
    }

    #[test]
    fn picking_a_number_sends_that_item_content_as_plain_text() {
        let r = run(
            serde_json::json!({"storeLists": [{"name": "A", "content": "baris 1\nbaris 2"}, {"name": "B", "content": "b"}]}),
            "1",
        );
        assert_eq!(text_of(&r), "baris 1\nbaris 2");
        assert!(!r.has_media());
    }

    #[test]
    fn picking_an_item_with_an_image_replies_with_an_image_reply() {
        let r = run(
            serde_json::json!({"storeLists": [{"name": "A", "content": "caption", "image": "https://x/a.png"}]}),
            "1",
        );
        assert!(r.has_media(), "harus jadi Reply::Image");
        assert_eq!(
            r.media_source().map(|m| m.label()).as_deref(),
            Some("url"),
            "sumber harus URL, bukan Path"
        );
        assert_eq!(text_of(&r), "caption");
    }

    // Cabang `idx` di luar jangkauan jatuh ke daftar, bukan error.
    #[test]
    fn out_of_range_and_non_numeric_fall_back_to_the_listing() {
        let settings = serde_json::json!({"storeLists": [{"name": "A", "content": "x"}]});
        for bad in ["0", "2", "abc", "", "-1"] {
            let r = run(settings.clone(), bad);
            assert!(
                text_of(&r).starts_with("📋 *DAFTAR INFORMASI TOKO*"),
                "input {bad:?} harus jatuh ke daftar"
            );
        }
    }

    #[test]
    fn numeric_index_requires_the_whole_argument_to_be_a_number() {
        let settings = serde_json::json!({"storeLists": [
            {"name": "A", "content": "satu"},
            {"name": "B", "content": "dua"}
        ]});
        assert_eq!(text_of(&run(settings.clone(), " 2 ")), "dua");
        for bad in ["2abc", "2.9", "1e3", "-1", "abc", ""] {
            assert!(
                text_of(&run(settings.clone(), bad)).starts_with("📋 *DAFTAR INFORMASI TOKO*"),
                "input {bad:?} harus jatuh ke daftar"
            );
        }
    }
}
