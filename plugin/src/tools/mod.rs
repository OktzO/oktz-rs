pub mod carbon;
pub mod cjstoesm;
pub mod delpp;
pub mod esmtocjs;
pub mod kalkulatormbg;
pub mod phisingataubukan;
pub mod ptv;
pub mod readmore;
pub mod rvo;
pub mod setbio;
pub mod setname;
pub mod setpp;
pub mod toimg;

// Ditambahkan.

// Ditambahkan.
pub mod caribug;
pub mod getpaste;
pub mod ghwatch;
pub mod hd;
pub mod hitungwrmlbb;
pub mod izen;
pub mod nikparser;
pub mod nulis;
pub mod tovn;
pub mod txt2qr;
pub mod videotranscribe;

// Ditambahkan.
pub mod ipwho;
pub mod tovideo;

// Ditambahkan.
pub mod am_data;
pub mod cekxl;
pub mod emojitoanimasi;
pub mod emojitoimage;
pub mod hdvid;
pub mod imgtoprompt;
pub mod invoicemaker;
pub mod lookup;
pub mod sendngl;
pub mod spamngl;
pub mod ssweb;
pub mod tempmail;
pub mod wink;

// Ditambahkan.
pub mod dafont;

// Ditambahkan.
pub mod styleteks;

// Ditambahkan.
pub mod removebg;
pub mod richaudio;

pub mod bandingkan_hp;
pub mod cekidch;
pub mod cekkartu;
pub mod converter;
pub mod crm;
pub mod hd2;
pub mod hd3;
pub mod musikapaini;
pub mod ocr;
pub mod qrcustom;
pub mod qwa;
pub mod swhd;
pub mod toaudio;
pub mod tourl;
pub mod transkrip;

// Ditambahkan.
pub mod rch;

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
