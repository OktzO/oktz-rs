//! UI log terminal bergaya badge: `[jam] [TIPE] nama(id) [REPLY] » isi`
//! diikuti baris status `↳ ✓ Terkirim → X · ms`. Warna memakai `nu-ansi-term`.
//!
//! Modul ini murni tampilan console dan tidak menyentuh format pesan WhatsApp.
//!
//! Semua cetakan aktif kalau stdout tty ATAU console produksi diaktifkan
//! lewat [`aktifkan_log_console`] (dipanggil `oktz run`/`boot` supaya panel
//! Docker/Pterodactyl non-TTY dan env `NO_COLOR` tetap menampilkan log cmd).
//! Unit test library tidak memanggilnya, jadi `cargo test` tetap bersih.

use chrono::{DateTime, Local, Utc};
use nu_ansi_term::{Color, Style};
use std::io::IsTerminal;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use oktz_core::i18n::{self, keys::log};

// SGR codes untuk jalur `sistem()` gaya lama (dipakai bot.rs) — nu-ansi-term
// hanya untuk badge pesan & tag tracing.
pub const ABU: &str = "\x1b[90m";
pub const BIRU: &str = "\x1b[94m";
pub const HIJAU: &str = "\x1b[32m";
pub const MERAH: &str = "\x1b[91m";
pub const KUNING: &str = "\x1b[33m";
pub const CYAN: &str = "\x1b[36m";
pub const VIOLET: &str = "\x1b[95m";
pub const CYAN_TERANG: &str = "\x1b[96m";
pub const BOLD: &str = "\x1b[1m";
pub const RESET: &str = "\x1b[0m";

/// Penanda "bot online" untuk deteksi panel Pterodactyl.
///
/// Panel menandai server Running saat string ini muncul di console
/// (`{ "done": ... }` di Start Configuration). String harus POLOS — tanpa
/// escape warna dan tanpa karakter regex (`[`, `(`, dst.) — karena Wings
/// mencocokkannya sebagai regex. Ubah di sini DAN di README kalau perlu.
pub const PENANDA_ONLINE: &str = "oktz bot online";

static ADA_TTY: OnceLock<bool> = OnceLock::new();
static CONSOLE_AKTIF: AtomicBool = AtomicBool::new(false);
static PAKSA: AtomicBool = AtomicBool::new(false);

/// Aktifkan cetakan log UI console untuk jalur produksi (`oktz run`/`boot`).
///
/// Panel container (Pterodactyl/Docker) sering berjalan tanpa PTY (`!is_terminal()`)
/// atau membawa env `NO_COLOR`; tanpa flag ini semua log pesan/cmd (`pesan_masuk`,
/// `status_kirim`, `sistem`) diam total.
pub fn aktifkan_log_console(v: bool) {
    CONSOLE_AKTIF.store(v, Ordering::Relaxed);
}

/// Paksa tampil walau bukan tty (demo/unit test); warna ikut menyala.
pub fn tampil_selalu(v: bool) {
    PAKSA.store(v, Ordering::Relaxed);
}

fn stdout_tty() -> bool {
    *ADA_TTY.get_or_init(|| std::io::stdout().is_terminal())
}

fn tampil_diizinkan(is_tty: bool, console_aktif: bool, paksa: bool) -> bool {
    is_tty || console_aktif || paksa
}

fn warna_diizinkan(
    is_tty: bool,
    no_color: Option<&str>,
    force_color: Option<&str>,
    paksa: bool,
) -> bool {
    if no_color.is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if paksa {
        return true;
    }
    if force_color.is_some_and(|v| !v.is_empty() && v != "0") {
        return true;
    }
    is_tty
}

fn boleh_tampil() -> bool {
    tampil_diizinkan(
        stdout_tty(),
        CONSOLE_AKTIF.load(Ordering::Relaxed),
        PAKSA.load(Ordering::Relaxed),
    )
}

/// Bungkus teks dengan kode warna; tanpa warna aktif balikan polos.
pub fn f(warna: &str, s: &str) -> String {
    if warna_aktif() && !warna.is_empty() {
        format!("{warna}{s}{RESET}")
    } else {
        s.to_string()
    }
}

fn env_warna() -> &'static (Option<String>, Option<String>) {
    static ENV: OnceLock<(Option<String>, Option<String>)> = OnceLock::new();
    ENV.get_or_init(|| {
        let no_color = std::env::var("NO_COLOR").ok();
        let force_color = std::env::var("FORCE_COLOR")
            .ok()
            .or_else(|| std::env::var("CLICOLOR_FORCE").ok());
        (no_color, force_color)
    })
}

fn warna_aktif() -> bool {
    let (no_color, force_color) = env_warna();
    warna_diizinkan(
        stdout_tty(),
        no_color.as_deref(),
        force_color.as_deref(),
        PAKSA.load(Ordering::Relaxed),
    )
}

pub fn jam(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&Local).format("%H:%M:%S").to_string()
}

/// Nomor tampil dari jid: `62812...@s.whatsapp.net` → `+62812...`.
pub fn nomor(jid: &str) -> String {
    let d = jid.split('@').next().unwrap_or(jid);
    let d = d.split(':').next().unwrap_or(d);
    format!("+{d}")
}

/// Tipe chat pesan masuk → badge berwarna.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipeChat {
    Private,
    Group,
    Channel,
    Status,
}

impl TipeChat {
    fn badge(self) -> &'static str {
        match self {
            TipeChat::Private => "[PRIVATE]",
            TipeChat::Group => "[GROUP]",
            TipeChat::Channel => "[CHANNEL]",
            TipeChat::Status => "[STATUS]",
        }
    }

    fn gaya(self) -> Style {
        match self {
            TipeChat::Private => Style::new()
                .fg(Color::White)
                .on(Color::Rgb(68, 114, 196))
                .bold(),
            TipeChat::Group => Style::new()
                .fg(Color::White)
                .on(Color::Rgb(16, 124, 65))
                .bold(),
            TipeChat::Channel => Style::new()
                .fg(Color::White)
                .on(Color::Rgb(155, 48, 255))
                .bold(),
            TipeChat::Status => Style::new()
                .fg(Color::White)
                .on(Color::Rgb(96, 96, 96))
                .bold(),
        }
    }
}

/// Bungkus teks dengan warna hanya kalau warna aktif; tanpa itu polos.
/// (`paint` selalu menulis escape, jadi gate-nya di sini.)
fn warnai(aktif: bool, s: &str, f: impl FnOnce(&str) -> String) -> String {
    if aktif { f(s) } else { s.to_string() }
}

/// Baris pesan masuk: `[jam] [TIPE] nama(id)[ [REPLY]] » isi`.
/// `isi` sudah ditentukan pemanggil (non-command = "NoCmd"); baris baru di
/// dalamnya ikut apa adanya. `aktif` = apakah warna dipakai (murni, gampang
/// dites tanpa bergantung tty global).
fn format_masuk(
    ts: DateTime<Utc>,
    tipe: TipeChat,
    nama: &str,
    id: &str,
    is_reply: bool,
    isi: &str,
    aktif: bool,
) -> String {
    let jam = warnai(aktif, &format!("[{}]", jam(ts)), |s| {
        Color::DarkGray.paint(s).to_string()
    });
    let badge = warnai(aktif, tipe.badge(), |s| tipe.gaya().paint(s).to_string());
    let id = warnai(aktif, id, |s| Color::DarkGray.paint(s).to_string());
    let reply = if is_reply {
        format!(
            " {}",
            warnai(aktif, &i18n::log_text(log::REPLY), |s| {
                Color::Yellow.bold().paint(s).to_string()
            })
        )
    } else {
        String::new()
    };
    format!("{jam} {badge} {nama}({id}){reply} » {isi}")
}

pub fn baris_masuk(
    ts: DateTime<Utc>,
    tipe: TipeChat,
    nama: &str,
    id: &str,
    is_reply: bool,
    isi: &str,
) -> String {
    format_masuk(ts, tipe, nama, id, is_reply, isi, warna_aktif())
}

/// Versi untuk stdout/panel: nomor, kode, dan isi panjang disaring dulu.
pub fn baris_masuk_redaksi(
    ts: DateTime<Utc>,
    tipe: TipeChat,
    nama: &str,
    id: &str,
    is_reply: bool,
    isi: &str,
) -> String {
    format_masuk(
        ts,
        tipe,
        &crate::observability::redaksi_log(nama),
        &crate::observability::redaksi_log(id),
        is_reply,
        &crate::observability::redaksi_log(isi),
        warna_aktif(),
    )
}

/// Rail pesan masuk. `chat` = tipe chat; `isi` = body (atau "NoCmd").
pub fn pesan_masuk(
    ts: DateTime<Utc>,
    tipe: TipeChat,
    nama: &str,
    id: &str,
    is_reply: bool,
    isi: &str,
) {
    if !boleh_tampil() {
        return;
    }
    println!("{}", baris_masuk_redaksi(ts, tipe, nama, id, is_reply, isi));
}

/// Baris status kirim: `[jam] ↳ ✓ Terkirim → X · ms` / `↳ ✕ Gagal → X · alasan`.
/// Hanya dicetak kalau bot BENAR-BENAR mengirim (bukan chat biasa).
fn format_status(
    ts: DateTime<Utc>,
    ok: bool,
    tujuan: &str,
    dur_ms: f64,
    alasan: Option<&str>,
    aktif: bool,
) -> String {
    format_status_lang(&i18n::default_lang(), ts, ok, tujuan, dur_ms, alasan, aktif)
}

fn format_status_lang(
    lang: &str,
    ts: DateTime<Utc>,
    ok: bool,
    tujuan: &str,
    dur_ms: f64,
    alasan: Option<&str>,
    aktif: bool,
) -> String {
    let tujuan = crate::observability::redaksi_log(tujuan);
    let jam = warnai(aktif, &format!("[{}]", jam(ts)), |s| {
        Color::DarkGray.paint(s).to_string()
    });
    let branch = warnai(aktif, "↳", |s| Color::DarkGray.paint(s).to_string());
    let (mark, sisa) = if ok {
        (
            warnai(aktif, "✓", |s| Color::Green.bold().paint(s).to_string()),
            i18n::fill(
                &i18n::text(lang, log::STATUS_SENT),
                &[("tujuan", &tujuan), ("dur_ms", &format!("{dur_ms:.1}"))],
            ),
        )
    } else {
        (
            warnai(aktif, "✕", |s| Color::Red.bold().paint(s).to_string()),
            i18n::fill(
                &i18n::text(lang, log::STATUS_FAILED),
                &[("tujuan", &tujuan)],
            ),
        )
    };
    let sisa = warnai(aktif, &sisa, |s| Color::DarkGray.paint(s).to_string());
    let alasan = alasan
        .map(crate::observability::redaksi_log)
        .map(|a| {
            format!(
                " · {}",
                warnai(aktif, &a, |s| Color::DarkGray.paint(s).to_string())
            )
        })
        .unwrap_or_default();
    format!("{jam} {branch} {mark} {sisa}{alasan}")
}

pub fn baris_status(
    ts: DateTime<Utc>,
    ok: bool,
    tujuan: &str,
    dur_ms: f64,
    alasan: Option<&str>,
) -> String {
    format_status(ts, ok, tujuan, dur_ms, alasan, warna_aktif())
}

/// Status kirim. `tujuan` = nama tampil tujuan; `alasan` diisi saat gagal.
pub fn status_kirim(ts: DateTime<Utc>, ok: bool, tujuan: &str, dur_ms: f64, alasan: Option<&str>) {
    if !boleh_tampil() {
        return;
    }
    println!("{}", baris_status(ts, ok, tujuan, dur_ms, alasan));
}

/// Log sistem gaya beda: `[tag] isi` — tag berwarna per subsistem, tanpa rail.
/// `isi` sudah diformat caller via `f()` (nilai terang, label redup).
pub fn sistem(tag: &str, tag_warna: &str, isi: &str) {
    if !boleh_tampil() {
        return;
    }
    println!("{} {}", f(tag_warna, &format!("[{tag}]")), isi);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contoh_ts() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-11-16T02:41:05Z")
            .unwrap()
            .into()
    }

    #[test]
    fn baris_status_uses_lang_argument_for_sent_and_failed() {
        let ok = format_status_lang("en", contoh_ts(), true, "siti", 12.5, None, false);
        assert!(ok.contains("Sent → siti"), "{ok}");
        let fail = format_status_lang(
            "en",
            contoh_ts(),
            false,
            "siti",
            5.0,
            Some("timeout"),
            false,
        );
        assert!(fail.contains("Failed → siti"), "{fail}");
        assert_eq!(PENANDA_ONLINE, "oktz bot online");
    }

    #[test]
    fn baris_log_menyembunyikan_kode_dan_nomor() {
        let out = baris_masuk_redaksi(
            contoh_ts(),
            TipeChat::Private,
            "oktz",
            "6281234567890",
            false,
            "kode 1234 5678",
        );
        assert!(!out.contains("1234 5678"), "{out}");
        assert!(!out.contains("6281234567890"), "{out}");
    }

    #[test]
    fn baris_status_menyembunyikan_nomor_tujuan() {
        let out = baris_status(contoh_ts(), true, "6281234567890", 12.5, None);
        assert!(!out.contains("6281234567890"), "{out}");
    }

    #[test]
    fn format_masuk_badge_tipe_polos() {
        assert_eq!(
            format_masuk(
                contoh_ts(),
                TipeChat::Private,
                "oktz",
                "6285...",
                false,
                ".menu",
                false
            ),
            "[02:41:05] [PRIVATE] oktz(6285...) » .menu"
        );
        assert_eq!(
            format_masuk(
                contoh_ts(),
                TipeChat::Group,
                "zilll",
                "6285...",
                false,
                ".ping",
                false
            ),
            "[02:41:05] [GROUP] zilll(6285...) » .ping"
        );
        assert_eq!(
            format_masuk(
                contoh_ts(),
                TipeChat::Channel,
                "admin",
                "x",
                false,
                "post",
                false
            ),
            "[02:41:05] [CHANNEL] admin(x) » post"
        );
        assert_eq!(
            format_masuk(contoh_ts(), TipeChat::Status, "a", "b", false, "s", false),
            "[02:41:05] [STATUS] a(b) » s"
        );
    }

    #[test]
    fn format_masuk_tandai_reply() {
        assert_eq!(
            format_masuk(
                contoh_ts(),
                TipeChat::Private,
                "budi",
                "6281...",
                true,
                "91 x 29 berapa",
                false
            ),
            "[02:41:05] [PRIVATE] budi(6281...) [REPLY] » 91 x 29 berapa"
        );
        assert_eq!(
            format_masuk(
                contoh_ts(),
                TipeChat::Private,
                "budi",
                "6281...",
                false,
                "NoCmd",
                false
            ),
            "[02:41:05] [PRIVATE] budi(6281...) » NoCmd"
        );
    }

    #[test]
    fn format_masuk_pertahankan_baris_baru() {
        let out = format_masuk(
            contoh_ts(),
            TipeChat::Group,
            "a",
            "b",
            false,
            "baris1\nbaris2",
            false,
        );
        assert!(
            out.ends_with("» baris1\nbaris2"),
            "isi multi-baris terpotong: {out:?}"
        );
    }

    #[test]
    fn format_polos_tanpa_escape_warna_menyala_pakai_escape() {
        // aktif=false → tanpa tty sekalipun output polos
        assert!(
            !format_masuk(contoh_ts(), TipeChat::Group, "a", "b", true, ".x", false)
                .contains('\x1b')
        );
        assert!(!format_status(contoh_ts(), true, "a", 1.0, None, false).contains('\x1b'));
        // aktif=true → ada escape
        assert!(
            format_masuk(contoh_ts(), TipeChat::Group, "a", "b", true, ".x", true).contains('\x1b')
        );
        assert!(format_status(contoh_ts(), true, "a", 1.0, None, true).contains('\x1b'));
    }

    #[test]
    fn format_status_ok_dan_gagal() {
        assert_eq!(
            format_status(contoh_ts(), true, "oktz", 1072.7, None, false),
            "[02:41:05] ↳ ✓ Terkirim → oktz · 1072.7ms"
        );
        assert_eq!(
            format_status(
                contoh_ts(),
                false,
                "budi",
                0.0,
                Some("plugin: error"),
                false
            ),
            "[02:41:05] ↳ ✕ Gagal → budi · plugin: error"
        );
    }

    #[test]
    fn jam_pakai_zona_lokal() {
        // TZ belum di-set di test → cuma cek bentuk HH:MM:SS
        let j = jam(contoh_ts());
        assert_eq!(j.len(), 8);
        assert_eq!(j.as_bytes()[2], b':');
    }

    #[test]
    fn penanda_online_polos_untuk_regex_panel() {
        assert!(
            PENANDA_ONLINE
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == ' '),
            "penanda panel tidak boleh punya karakter regex/escape: {PENANDA_ONLINE:?}"
        );
    }

    #[test]
    fn tampil_tetap_aktif_walau_non_tty_dan_no_color_saat_console_dinyalakan() {
        // Panel Docker/Pterodactyl sering non-TTY atau memasang NO_COLOR=1:
        // log command tidak boleh hilang, hanya warnanya yang mati.
        assert!(tampil_diizinkan(false, true, false));
        assert!(tampil_diizinkan(true, false, false));
        assert!(!tampil_diizinkan(false, false, false));

        // Warna: NO_COLOR non-kosong mematikan warna, NO_COLOR="" tetap izinkan;
        // FORCE_COLOR menyalakan warna walau non-TTY.
        assert!(!warna_diizinkan(true, Some("1"), None, false));
        assert!(!warna_diizinkan(true, Some("1"), Some("1"), true));
        assert!(warna_diizinkan(true, Some(""), None, false));
        assert!(warna_diizinkan(false, None, Some("1"), false));
        assert!(!warna_diizinkan(false, None, Some("0"), false));
        assert!(!warna_diizinkan(false, None, None, false));
        assert!(warna_diizinkan(false, None, None, true));
    }

    #[test]
    fn cetak_paksa_ke_stdout_via_selalu() {
        tampil_selalu(true);
        pesan_masuk(
            contoh_ts(),
            TipeChat::Private,
            "budi",
            "6281...",
            true,
            ".menu",
        );
        status_kirim(contoh_ts(), true, "budi", 1.234, None);
        status_kirim(contoh_ts(), false, "rizky", 0.0, Some("plugin: panik"));
        sistem("turso", CYAN, &f(HIJAU, "restore 4 tabel"));
        tampil_selalu(false);
    }
}
