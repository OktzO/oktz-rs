pub mod capcutdl;
pub mod cocofundl;
pub mod dailymotiondl;
pub mod douyindl;
pub mod facebookdl;
pub mod githubdl;
pub mod instagramdl;
pub mod likeedl;
pub mod mediafiredl;
pub mod pindl;
pub mod pixeldraindl;
pub mod rednotedl;
pub mod sfiledl;
pub mod shopeedl;
pub mod snackvideodl;
pub mod spotifydl;
pub mod terabox;
pub mod threaddl;
pub mod twitterdl;
pub mod videy;
pub mod ytmp3;
pub mod ytmp4;

// Ditambahkan.

// Ditambahkan.

// Ditambahkan.
pub mod aio;
pub mod alightmotion;

// Ditambahkan.
pub mod tiktok;
pub mod tiktokdl2;
pub mod ttmp3;

#[cfg(test)]
pub(crate) mod live_test;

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
