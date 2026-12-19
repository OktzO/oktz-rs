pub mod applemusic;
pub mod google;
pub mod gsmarena;

// Ditambahkan.
pub mod android1;
#[path = "android1-get.rs"]
pub mod android1_get;
pub mod animeapaini;
pub mod apkmod;
#[path = "apkmod-get.rs"]
pub mod apkmod_get;
pub mod bingimage;
pub mod carigrup;
pub mod carisinyal;
pub mod chords;
pub mod comparation;
pub mod film;
pub mod filmget;
pub mod lyrics;
pub mod mangatoon;
pub mod mcpedl;
pub mod melolo;
pub mod movieku;
pub mod nerdfont;
#[path = "nerdfont-ambil.rs"]
pub mod nerdfont_ambil;
pub mod npm;
pub mod pap;
pub mod pddikti;
pub mod pin;
pub mod pinvid;
pub mod pixiv;
#[path = "pixivdl.rs"]
pub mod pixivdl;
pub mod play;
pub mod play2;
pub mod playcall;
pub mod playch;
pub mod playsoundcloud;
pub mod playtiktok;
pub mod playvid;
pub mod ptvsearch;
pub mod resep;
pub mod searchthatsong;
pub mod soundcloud;
pub mod spotify;
pub mod spotplay;
pub mod tiktokfoto;
pub mod wikipedia;
pub mod ytmusic;
pub mod ytplay;
pub mod yts;
pub mod ytsearch;

// Port batch perilaku: ttsearch.
pub mod ttsearch;

pub(crate) fn nilai_terisi(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub(crate) fn nilai_terisi_ref(v: &serde_json::Value) -> bool {
    nilai_terisi(Some(v))
}
