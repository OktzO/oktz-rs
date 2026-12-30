use std::path::Path;

pub const LASERIF: &str = "LASerif";
pub const LABEBAS: &str = "LABebas";
pub const LAANTON: &str = "LAAnton";
pub const LAPOP: &str = "LAPop";
pub const LAHAND: &str = "LAHand";
pub const AMSANS: &str = "AMSans";
pub const AMHAND: &str = "AMHand";
pub const MPHAND: &str = "MPHand";
pub const MPTALL: &str = "MPTall";
pub const MPBOLD: &str = "MPBold";
pub const MPCLEAN: &str = "MPClean";
/// lyrictk: Arimo bold di JS; aset yang sama dengan AMSans (Arimo variable).
pub const TKSANS: &str = "TKSans";
/// lyrictk: Bebas Neue di JS; aset yang sama dengan MPTall.
pub const TKTALL: &str = "TKTall";
/// lirikvid: Fira Sans SemiBold, font.ttf persis dari NimzzAI/fitur.
pub const VIDSANS: &str = "VidSans";

static LASERIF_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/LASerif.ttf");
static LABEBAS_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/LABebas.ttf");
static LAANTON_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/LAAnton.ttf");
static LAPOP_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/LAPop.ttf");
static LAHAND_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/LAHand.ttf");
static AMSANS_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/AMSans.ttf");
static AMHAND_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/AMHand.ttf");
static MPHAND_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/MPHand.ttf");
static MPTALL_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/MPTall.ttf");
static MPBOLD_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/MPBold.ttf");
static MPCLEAN_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/MPClean.ttf");
static VIDSANS_BYTES: &[u8] = include_bytes!("../../assets/fonts/lyric/VidSans.ttf");

pub fn font_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        LASERIF => LASERIF_BYTES,
        LABEBAS => LABEBAS_BYTES,
        LAANTON => LAANTON_BYTES,
        LAPOP => LAPOP_BYTES,
        LAHAND => LAHAND_BYTES,
        AMSANS => AMSANS_BYTES,
        AMHAND => AMHAND_BYTES,
        MPHAND => MPHAND_BYTES,
        MPTALL => MPTALL_BYTES,
        MPBOLD => MPBOLD_BYTES,
        MPCLEAN => MPCLEAN_BYTES,
        TKSANS => AMSANS_BYTES,
        TKTALL => MPTALL_BYTES,
        VIDSANS => VIDSANS_BYTES,
        _ => return None,
    })
}

pub fn cjk_font_bytes() -> Result<Vec<u8>, String> {
    if let Ok(path) = std::env::var("LYRIC_CJK_FONT") {
        if !path.trim().is_empty() {
            let p = Path::new(&path);
            return std::fs::read(p)
                .map_err(|e| format!("baca LYRIC_CJK_FONT {}: {e}", p.display()));
        }
    }
    let candidates = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for c in candidates {
        if Path::new(c).is_file() {
            return std::fs::read(c).map_err(|e| format!("baca font CJK {}: {e}", c));
        }
    }
    Err("Font CJK sistem tidak ditemukan. Pasang fonts-noto-cjk atau set LYRIC_CJK_FONT.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_fonts_are_readable_and_valid() {
        for name in [
            LASERIF, LABEBAS, LAANTON, LAPOP, LAHAND, AMSANS, AMHAND, MPHAND, MPTALL, MPBOLD,
            MPCLEAN, TKSANS, TKTALL, VIDSANS,
        ] {
            let bytes = font_bytes(name).unwrap();
            assert!(bytes.len() > 1000, "{name}");
            assert!(
                ab_glyph::FontVec::try_from_vec(bytes.to_vec()).is_ok(),
                "{name} parse"
            );
        }
        assert!(font_bytes("none").is_none());
    }
}
