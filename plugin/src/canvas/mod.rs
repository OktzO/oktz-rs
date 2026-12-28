pub mod balogo;
pub mod fakebankjago;
pub mod fakedana;
pub mod fakegopay;
pub mod fakeovo;
pub mod iqc;
pub mod iqc2;
pub mod pakustad;
pub mod watercolortext;

// Ditambahkan.

// Ditambahkan.
pub mod buatquotes;
pub mod facepalm;
pub mod sroast;
pub mod starboy;

// Ditambahkan.
pub mod musiccard;

// Ditambahkan.
pub mod applemusic;
pub mod fakecall;
pub mod tiktokchat;

// Ditambahkan.
pub mod fakeml;
pub mod profileig;

// Ditambahkan.
pub mod fakedev7;
pub mod iqcpink;

// Port batch perilaku canvas (fakestory1-4, gura, topixel).
pub mod fakestory;
pub mod fakestory2;
pub mod fakestory3;
pub mod fakestory4;
pub mod gura;
pub mod topixel;

// Port batch canvas: igstory/igstoryimg (render terblokir), kalender, ttqc.
pub mod igstory;
pub mod igstoryimg;
pub mod kalender;
pub mod ttqc;

pub mod igpreview;
pub mod quotewarp;
pub mod typography;
pub mod typography_jj;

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
