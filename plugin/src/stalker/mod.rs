pub mod countrystalk;
pub mod githubstalk;
pub mod npmstalk;
pub mod pintereststalk;
pub mod tiktokstalk;
pub mod ytstalk;

// Ditambahkan.

// Ditambahkan.
pub mod genshinstalk;
pub mod robloxplayer;

// Ditambahkan.
pub mod igstalk;
pub mod stalkml;

// Ditambahkan.
pub mod discordstalk;
pub mod ffstalk;
pub mod robloxstalk;

// Profil Discord via dclookup.id. Alias `discordstalk` dimiliki plugin
// bernama `discordstalk`.
pub mod stalkdc;

// Profil WhatsApp.
pub mod wastalk;

pub(crate) fn bernilai(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && f.is_finite()),
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub(crate) fn bernilai_ref(v: &serde_json::Value) -> bool {
    bernilai(Some(v))
}

pub(crate) fn tidak_bernilai(v: Option<&serde_json::Value>) -> bool {
    !bernilai(v)
}
