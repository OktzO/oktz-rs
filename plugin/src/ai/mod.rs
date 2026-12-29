//! Plugin `plugins/ai/`.

#[allow(clippy::module_inception)]
pub mod ai;
pub mod aiassist;
#[path = "anime-gen.rs"]
pub mod anime_gen;
pub mod bananagen2;
pub mod claudehaiku;
pub mod deepseek;
pub mod dolphin;
pub mod duckai;
pub mod feelbetter;
pub mod gita;
pub mod gpt5;
#[path = "jokowi-ai.rs"]
pub mod jokowi_ai;
#[path = "kobo-ai.rs"]
pub mod kobo_ai;
pub mod matematika;
pub mod muslimai;
pub mod nanobanana;
pub mod oktzbanana;
pub mod oktzimagine;
#[path = "prabowo-ai.rs"]
pub mod prabowo_ai;
pub mod quillbot;
pub mod qwen3;
pub mod simi;
pub mod sologo;
pub mod text2img;
pub mod text2img2;
pub mod txt2img2;
#[path = "waguri-ai.rs"]
pub mod waguri_ai;
pub mod wormgpt;

// Ditambahkan.

// Ditambahkan.
pub mod efek;
pub mod toanime;
pub mod tofigure;
pub mod tohijab;
pub mod tojapanese;
pub mod tooilpainting;

// Ditambahkan.
pub mod toblack;
pub mod toisland;
pub mod txt2img;

// Ditambahkan.
pub mod bananagen;
pub mod betabanana;
pub mod musicmaker;
pub mod to3d;
pub mod tocartoon;
pub mod tochibi;
pub mod tofigurine;
pub mod tomanga;

// Ditambahkan.
pub mod toemotebatu;
pub mod tofigurev2;
pub mod toghibli;
pub mod tomekah;

// Ditambahkan.
pub mod tocermin;

// Ditambahkan.
pub mod dpsteai;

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
