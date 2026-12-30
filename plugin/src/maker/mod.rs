pub mod lirikvid;
pub mod lyricam;
pub mod lyricanime;
pub mod lyricmp;
pub mod lyrictk;
pub mod shared;
pub mod vid;

#[cfg(test)]
mod tests {
    use oktz_plugin_api::{Ctx, find};

    #[test]
    fn metadata_and_registry() {
        for (name, alias) in [
            ("lyricanime", "lyanime"),
            ("lyricam", "lyram"),
            ("lyricmp", "lyrmp"),
            ("lyrictk", "lytk"),
        ] {
            let p = find(name).unwrap_or_else(|| panic!("{name} tidak terdaftar"));
            assert_eq!(p.meta.category, "maker");
            assert!(p.meta.alias.iter().any(|a| a == alias));
            assert_eq!(p.meta.cooldown, 30);
            assert_eq!(p.meta.energi, 1);
            assert!(p.meta.is_admin);
            assert!(p.meta.is_premium);
            assert!(find(alias).is_some());
        }
    }

    #[test]
    fn lirikvid_premium_not_admin() {
        // Koreksi user: premium dan atasnya, tidak harus admin.
        let p = find("lirikvid").expect("lirikvid tidak terdaftar");
        assert_eq!(p.meta.category, "maker");
        assert!(p.meta.is_premium);
        assert!(!p.meta.is_admin);
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 1);
        assert!(find("lyricvid").is_some());
        assert!(find("vidlirik").is_some());
    }

    #[test]
    fn empty_command_returns_help() {
        for (name, prefix) in [
            ("lyricanime", "lyricanime"),
            ("lyricam", "lyricam"),
            ("lyricmp", "lyricmp"),
            ("lyrictk", "lyrictk"),
            ("lirikvid", "lirikvid"),
        ] {
            let mut ctx = Ctx::default();
            ctx.text = String::new();
            ctx.prefix = ".".into();
            let r = match name {
                "lyricanime" => super::lyricanime::lyricanime(ctx),
                "lyricam" => super::lyricam::lyricam(ctx),
                "lyrictk" => super::lyrictk::lyrictk(ctx),
                "lirikvid" => super::lirikvid::lirikvid(ctx),
                _ => super::lyricmp::lyricmp(ctx),
            };
            let body = r.text_body().unwrap_or("");
            assert!(body.contains(prefix), "{body}");
        }
    }
}
