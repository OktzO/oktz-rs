// Modul plugin kategori `sticker`.
//
// `ttp.rs` dideklarasikan di sini karena kategori `maker` tidak punya folder
// modul sendiri, sementara `PluginMeta::category` tetap `"maker"`.
//
// `bratgreen`/`bratanime`/`bratcewek` ada di `bratstatic.rs`;
// `bratvid2`/`bratlocal` ada di `bratvid.rs`.
pub mod attp;
pub mod attp2;
pub mod brat;
pub mod bratextra;
pub mod bratstatic;
pub mod bratvid;
pub mod emojimix;
pub mod linesticker;
pub mod pinpack;
pub mod qc;
pub mod saudio;
pub mod smeme;
pub mod smemevid;
// Modul `sticker` di dalam folder `sticker/` sengaja bernama sama dengan folder
// induknya.
#[allow(clippy::module_inception)]
pub mod sticker;
pub mod stickerly;
pub mod stickerpack;
pub mod swm;
pub mod ttp;

// Nama berkasnya memakai tanda hubung,
// jadi modul perlu `#[path]` agar Rust mencarinya dengan nama itu.
#[path = "smeme-animated.rs"]
pub mod smeme_animated;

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
