//! Operasi klien WhatsApp untuk plugin.
//!
//! Selain mengirim balasan, plugin memerlukan operasi seperti cek nomor
//! terdaftar, ambil foto profil, baca metadata grup, ubah admin, keluar dari
//! grup, dan set foto profil bot.
//!
//! Kontrak sengaja memakai `serde_json::Value` untuk bentuk kompleks
//! (metadata grup) agar nama kunci wire tetap apa adanya. Implementasi nyata
//! ada di crate `oktz-wa`; di sini hanya kontrak supaya plugin bisa diuji
//! dengan stub, sama seperti [`HttpGet`](crate::HttpGet).

use std::fmt;

use serde_json::Value;

/// Kegagalan pemanggilan operasi `sock`.
///
/// Permintaan yang ditolak WhatsApp menjadi `Err`; hasil kosong yang sah
/// seperti foto profil tidak ada dikembalikan sebagai `Ok(None)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SockError {
    /// Pesan yang bisa ditampilkan ke pengguna.
    pub pesan: String,
}

impl SockError {
    pub fn baru(pesan: impl Into<String>) -> Self {
        Self {
            pesan: pesan.into(),
        }
    }
}

impl fmt::Display for SockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.pesan)
    }
}

impl std::error::Error for SockError {}

/// Satu entri hasil cek nomor WhatsApp: `{ jid, exists }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdaWhatsapp {
    pub jid: String,
    pub ada: bool,
}

/// Satu saluran (newsletter) yang diikuti bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saluran {
    /// JID saluran (`...@newsletter`).
    pub jid: String,
    /// Nama saluran.
    pub nama: String,
    /// Jumlah pengikut; `0` berarti server tidak mengirim angkanya.
    pub member: u64,
}

/// Satu target pesan privat di dalam grup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TargetGrup {
    /// JID peserta grup (bentuk wire, bisa `@lid` atau `@s.whatsapp.net`).
    pub jid: String,
    /// Teks atau caption privat.
    pub teks: String,
    /// JID untuk `contextInfo.mentionedJid`.
    pub mentions: Vec<String>,
    /// Gambar opsional untuk pesan `imageMessage` personal.
    pub gambar: Option<Vec<u8>>,
}

/// Hasil kirim pesan target grup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HasilTargetGrup {
    /// Jumlah node `<to><enc>` yang berhasil dienkripsi.
    pub perangkat: usize,
}

/// Perubahan keanggotaan grup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AksiPeserta {
    Tambah,
    Keluar,
    Naikkan,  // promote
    Turunkan, // demote
}

impl AksiPeserta {
    /// Kata wire untuk aksi peserta: `"add"`, `"remove"`, `"promote"`, `"demote"`.
    pub fn kata(&self) -> &'static str {
        match self {
            Self::Tambah => "add",
            Self::Keluar => "remove",
            Self::Naikkan => "promote",
            Self::Turunkan => "demote",
        }
    }
}

/// Kontrak operasi klien WhatsApp. Sinkron, sama seperti
/// [`HttpGet`](crate::HttpGet): implementasi yang memakai klien asinkron
/// menunggu di dalam (lihat jembatan `oktz-wa::bridge`).
pub trait Sock: Send + Sync + std::fmt::Debug {
    /// Cek daftar nomor: hasil `[(nomor, ada)]` dengan `jid` yang sudah
    /// dinormalkan.
    fn ada_whatsapp(&self, nomor: &[String]) -> Result<Vec<AdaWhatsapp>, SockError>;

    /// URL foto profil untuk tipe `"image"` atau `"preview"`.
    /// `Ok(None)` = nomor/grup tidak punya foto.
    fn foto_profil(&self, jid: &str, tipe: &str) -> Result<Option<String>, SockError>;

    /// Metadata grup sebagai `Value` dengan kunci wire (`subject`,
    /// `participants`, `id`, ...).
    fn metadata_grup(&self, jid: &str) -> Result<Value, SockError>;

    /// Peta `jid -> metadata` untuk semua grup yang diikuti bot.
    fn semua_grup(&self) -> Result<Value, SockError>;

    /// Ubah keanggotaan peserta grup.
    fn ubah_peserta(
        &self,
        jid: &str,
        peserta: &[String],
        aksi: AksiPeserta,
    ) -> Result<(), SockError>;

    /// Perbarui foto profil untuk `jid`.
    fn set_foto_profil(&self, jid: &str, isi: &[u8]) -> Result<(), SockError>;

    /// Keluar dari grup.
    fn keluar_grup(&self, jid: &str) -> Result<(), SockError>;

    /// Kode undangan grup.
    fn kode_undangan(&self, jid: &str) -> Result<String, SockError>;

    /// Info undangan dari kode.
    fn info_undangan(&self, kode: &str) -> Result<Value, SockError>;

    /// Buat grup baru; hasilnya metadata grup.
    fn buat_grup(&self, subjek: &str, peserta: &[String]) -> Result<Value, SockError>;

    /// Terima undangan grup.
    fn terima_undangan(&self, kode: &str) -> Result<String, SockError>;

    /// Tandai pesan dibaca; tiap entri `{ remoteJid, id, participant }`.
    fn tandai_dibaca(&self, pesan: &[Value]) -> Result<(), SockError>;

    /// Kirim status presence ke `jid`.
    fn presence(&self, jenis: &str, jid: &str) -> Result<(), SockError>;

    /// Status teks `{ status, setAt }` kontak.
    fn status_teks(&self, jid: &str) -> Result<Value, SockError>;

    /// Nama kontak tersimpan.
    fn nama_kontak(&self, jid: &str) -> Result<String, SockError>;

    /// Profil bisnis, atau `None` bila bukan akun bisnis.
    fn profil_bisnis(&self, jid: &str) -> Result<Option<Value>, SockError>;

    /// Perbarui bio/status teks bot.
    fn set_bio(&self, status: &str) -> Result<(), SockError>;

    /// Perbarui nama tampilan bot.
    fn set_nama(&self, nama: &str) -> Result<(), SockError>;

    /// Hapus foto profil bot.
    fn hapus_foto_bot(&self) -> Result<(), SockError>;

    /// Blokir atau buka blokir `jid`.
    fn blokir(&self, jid: &str, blokir: bool) -> Result<(), SockError>;

    /// Hapus pesan untuk semua orang di chat. `participant` = pengirim
    /// asli dalam addressing LID; `from_me` = pesan bot sendiri
    /// (`RevokeType::Sender`), selain itu `RevokeType::Admin` dengan
    /// `original_sender`.
    ///
    /// Default error: stub tanpa klien tidak bisa menghapus, dan diam berarti
    /// pesan tetap terlihat.
    fn hapus_pesan(
        &self,
        _chat: &str,
        _message_id: &str,
        _participant: &str,
        _from_me: bool,
    ) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak mendukung hapus pesan"))
    }

    /// Kirim teks ke JID mana pun, bukan hanya balasan ke pengirim.
    /// Dipakai jadibot untuk mengirim kode pairing.
    fn kirim_ke(&self, _jid: &str, _teks: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak mendukung kirim ke jid lain"))
    }

    /// JID saluran (`...@newsletter`) dari JID langsung atau kode undangan
    /// link (`whatsapp.com/channel/<kode>`).
    fn jid_saluran(&self, _id_atau_kode: &str) -> Result<String, SockError> {
        Err(SockError::baru("sock tidak mendukung jid saluran"))
    }

    /// Semua saluran yang diikuti bot, beserta nama dan jumlah pengikutnya.
    fn semua_saluran(&self) -> Result<Vec<Saluran>, SockError> {
        Err(SockError::baru("sock tidak mendukung daftar saluran"))
    }

    /// Kirim pesan grup bertarget: `publik` menjadi ciphertext grup biasa,
    /// sedangkan tiap target mendapat ciphertext pairwise sendiri yang hanya
    /// bisa dibaca perangkat target tersebut. `publik: None` berarti tanpa
    /// fallback grup.
    fn kirim_grup_target(
        &self,
        _grup: &str,
        _publik: Option<&str>,
        _target: &[TargetGrup],
    ) -> Result<HasilTargetGrup, SockError> {
        Err(SockError::baru("sock tidak mendukung pesan target grup"))
    }

    /// Mulai voice chat di grup `group` dengan target undangan `target`.
    fn mulai_voice_chat(&self, _group: &str, _target: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak mendukung radiocall"))
    }

    /// Aktif/nonaktifkan auto-join voice chat untuk grup `group`.
    fn auto_join_voice_chat(&self, _group: &str, _aktif: bool) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak mendukung radiocall"))
    }

    /// Putar PCM mono 16 kHz di voice chat grup; menunggu call aktif dulu.
    fn putar_voice_chat(
        &self,
        _group: &str,
        _pcm: Vec<i16>,
        _judul: &str,
    ) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak mendukung radiocall"))
    }

    /// Hentikan voice chat + audio grup. `Ok(true)` = ada sesi call aktif.
    fn hentikan_voice_chat(&self, _group: &str) -> Result<bool, SockError> {
        Err(SockError::baru("sock tidak mendukung radiocall"))
    }

    /// Judul lagu bila voice chat grup sedang punya sesi, `None` kalau tidak.
    fn status_voice_chat(&self, _group: &str) -> Result<Option<String>, SockError> {
        Ok(None)
    }

    /// Isi log radiocall (sudah terformat per baris).
    fn log_voice_chat(&self) -> Result<String, SockError> {
        Ok(String::new())
    }

    /// Tambah satu baris log radiocall.
    fn catat_voice_chat(&self, _teks: &str) -> Result<(), SockError> {
        Ok(())
    }
}

/// `Sock` yang selalu gagal — dipakai tanpa klien WhatsApp (test atau jalur
/// `--offline`).
#[derive(Debug)]
pub struct SockMati;

impl Sock for SockMati {
    fn ada_whatsapp(&self, _nomor: &[String]) -> Result<Vec<AdaWhatsapp>, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn foto_profil(&self, _jid: &str, _tipe: &str) -> Result<Option<String>, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn metadata_grup(&self, _jid: &str) -> Result<Value, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn semua_grup(&self) -> Result<Value, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn ubah_peserta(
        &self,
        _jid: &str,
        _peserta: &[String],
        _aksi: AksiPeserta,
    ) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn set_foto_profil(&self, _jid: &str, _isi: &[u8]) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn keluar_grup(&self, _jid: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn kode_undangan(&self, _jid: &str) -> Result<String, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn info_undangan(&self, _kode: &str) -> Result<Value, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn buat_grup(&self, _subjek: &str, _peserta: &[String]) -> Result<Value, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn terima_undangan(&self, _kode: &str) -> Result<String, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn tandai_dibaca(&self, _pesan: &[Value]) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn presence(&self, _jenis: &str, _jid: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn status_teks(&self, _jid: &str) -> Result<Value, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn nama_kontak(&self, _jid: &str) -> Result<String, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn profil_bisnis(&self, _jid: &str) -> Result<Option<Value>, SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn set_bio(&self, _status: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn set_nama(&self, _nama: &str) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn hapus_foto_bot(&self) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }

    fn blokir(&self, _jid: &str, _blokir: bool) -> Result<(), SockError> {
        Err(SockError::baru("sock tidak tersedia"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aksi_peserta_memakai_kata_wire() {
        assert_eq!(AksiPeserta::Tambah.kata(), "add");
        assert_eq!(AksiPeserta::Keluar.kata(), "remove");
        assert_eq!(AksiPeserta::Naikkan.kata(), "promote");
        assert_eq!(AksiPeserta::Turunkan.kata(), "demote");
    }

    #[test]
    fn sock_mati_kirim_ke_selalu_error() {
        assert!(SockMati.kirim_ke("6281@s.whatsapp.net", "halo").is_err());
        assert!(SockMati.semua_saluran().is_err());
    }

    #[test]
    fn sock_mati_selalu_gagal_tanpa_panic() {
        let s = SockMati;
        assert!(s.ada_whatsapp(&["628111@s.whatsapp.net".into()]).is_err());
        assert!(s.foto_profil("628111@s.whatsapp.net", "image").is_err());
        assert!(s.metadata_grup("628111@g.us").is_err());
        assert!(s.semua_grup().is_err());
        assert!(
            s.ubah_peserta("628111@g.us", &[], AksiPeserta::Naikkan)
                .is_err()
        );
        assert!(s.set_foto_profil("628111@s.whatsapp.net", b"x").is_err());
        assert!(s.keluar_grup("628111@g.us").is_err());
        assert!(s.kode_undangan("628111@g.us").is_err());
        assert!(s.info_undangan("abc").is_err());
        assert!(s.buat_grup("x", &[]).is_err());
        assert!(s.terima_undangan("abc").is_err());
        assert!(s.tandai_dibaca(&[]).is_err());
        assert!(s.presence("available", "628111@s.whatsapp.net").is_err());
        assert!(s.status_teks("628111@s.whatsapp.net").is_err());
        assert!(s.nama_kontak("628111@s.whatsapp.net").is_err());
        assert!(s.profil_bisnis("628111@s.whatsapp.net").is_err());
        assert!(s.set_bio("halo").is_err());
        assert!(s.set_nama("bot").is_err());
        assert!(s.hapus_foto_bot().is_err());
        assert!(s.blokir("628111@s.whatsapp.net", true).is_err());
        assert!(
            s.hapus_pesan("120363@g.us", "ID1", "628111@s.whatsapp.net", false)
                .is_err()
        );
    }
}
