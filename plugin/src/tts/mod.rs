#[allow(clippy::module_inception)]
pub mod tts;

// Ditambahkan.
pub mod ttselon;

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
