pub(crate) fn present(v: Option<&serde_json::Value>) -> bool {
    use serde_json::Value;
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

pub mod benefitpartner;
#[path = "bluearchive-char.rs"]
pub mod bluearchive_char;
pub mod fiturpremium;
pub mod gag;
pub mod gagwatch;
pub mod gempa;
pub mod harilibur;
pub mod howmuchenergy;
pub mod jadwalbola;
pub mod livescore;
pub mod whatrolethis;

// Ditambahkan.

// Ditambahkan.
pub mod berita;

// Ditambahkan.
pub mod gag2;
pub mod infotourney;
