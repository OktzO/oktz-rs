//! Unduhan video NSFW lewat biner `yt-dlp` (pornhub, xnxx, eporner).
//!
//! URL dari pengirim divalidasi domain dulu, lalu metadata (`-j`) dicek
//! (judul/tag terlarang, durasi), baru unduhan mp4 ≤ 360p ≤ 25 MB ke berkas
//! temp unik; byte dibaca, berkas dihapus. Satu proses yt-dlp sekaligus.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::safety::{host_diizinkan, terlarang};

const BATAS_BYTE: u64 = 25 << 20;
const BATAS_OUT: usize = 8 << 20;
const BATAS_DURASI: f64 = 1200.0;
const TIMEOUT_METADATA: Duration = Duration::from_secs(45);
const TIMEOUT_UNDUH: Duration = Duration::from_secs(240);

pub(crate) fn jalur_ytdlp() -> Option<PathBuf> {
    for kunci in ["OTKZ_YTDLP_PATH", "YTDLP_PATH"] {
        if let Ok(nama) = std::env::var(kunci) {
            let calon = PathBuf::from(nama);
            if calon.is_file() {
                return Some(calon);
            }
        }
    }
    let calon = PathBuf::from("bin/yt-dlp");
    if calon.is_file() {
        return Some(calon);
    }
    let path = std::env::var("PATH").ok()?;
    std::env::split_paths(&path)
        .map(|d| d.join("yt-dlp"))
        .find(|c| c.is_file())
}

pub(crate) fn argumen_metadata(url: &str) -> Vec<String> {
    vec![
        "-j".into(),
        "--ignore-config".into(),
        "--no-playlist".into(),
        "--no-warnings".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--retries".into(),
        "1".into(),
        "--".into(),
        url.into(),
    ]
}

pub(crate) fn argumen_unduh_format(
    url: &str,
    tujuan: &Path,
    tinggi: u32,
    max_mb: u32,
) -> Vec<String> {
    vec![
        "-f".into(),
        format!("best[height<={tinggi}][ext=mp4]/best[height<={tinggi}]/worst"),
        "--max-filesize".into(),
        format!("{max_mb}M"),
        "--no-part".into(),
        "--no-mtime".into(),
        "--no-cache-dir".into(),
        "--no-progress".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--retries".into(),
        "1".into(),
        "--ignore-config".into(),
        "--no-playlist".into(),
        "--no-warnings".into(),
        "-o".into(),
        tujian_str(tujuan),
        "--".into(),
        url.into(),
    ]
}

pub(crate) fn argumen_unduh(url: &str, tujuan: &Path) -> Vec<String> {
    argumen_unduh_format(url, tujuan, 360, 25)
}

fn tujian_str(tujuan: &Path) -> String {
    tujuan.to_string_lossy().into_owned()
}

pub(crate) fn argumen_cari(url: &str) -> Vec<String> {
    vec![
        "--flat-playlist".into(),
        "-j".into(),
        "--playlist-end".into(),
        "5".into(),
        "--ignore-config".into(),
        "--no-warnings".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--retries".into(),
        "1".into(),
        "--".into(),
        url.into(),
    ]
}

/// Jalankan biner dengan batas waktu; kembalikan stdout.
/// stdout+stderr lewat berkas temp supaya proses tidak macet di pipe penuh.
pub(crate) fn jalankan(biner: &Path, arg: &[String], batas: Duration) -> Result<String, String> {
    let _kunci = kunci().lock().unwrap_or_else(|e| e.into_inner());
    let unik = format!(
        "oktz-yt-run-{}-{}-{}",
        std::process::id(),
        SystemNanos::get(),
        URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let jalur_out = std::env::temp_dir().join(format!("{unik}.out"));
    let jalur_err = std::env::temp_dir().join(format!("{unik}.err"));
    let hasil = jalankan_ke_berkas(biner, arg, batas, &jalur_out, &jalur_err);
    let keluar = baca_terbatas(&jalur_out);
    let pesan_err = baca_err_ringkas(&jalur_err);
    let _ = std::fs::remove_file(&jalur_out);
    let _ = std::fs::remove_file(&jalur_err);
    hasil.map_err(|e| match pesan_err {
        Some(pesan) if !pesan.is_empty() => format!("{e}: {pesan}"),
        _ => e,
    })?;
    let keluar = keluar?;
    Ok(String::from_utf8(keluar)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

fn baca_err_ringkas(jalur: &Path) -> Option<String> {
    let data = std::fs::read(jalur).ok()?;
    let teks = String::from_utf8_lossy(&data);
    let baris = teks
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rfind(|l| l.starts_with("ERROR:"))
        .unwrap_or_else(|| {
            teks.lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())
                .unwrap_or("")
        });
    (!baris.is_empty()).then(|| baris.chars().take(280).collect())
}

fn baca_terbatas(jalur: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let berkas = std::fs::File::open(jalur).map_err(|e| format!("baca output: {e}"))?;
    let mut keluar = Vec::new();
    berkas
        .take(BATAS_OUT as u64 + 1)
        .read_to_end(&mut keluar)
        .map_err(|e| format!("baca output: {e}"))?;
    if keluar.len() > BATAS_OUT {
        return Err(format!("keluaran proses melebihi {BATAS_OUT} byte"));
    }
    Ok(keluar)
}

fn jalankan_ke_berkas(
    biner: &Path,
    arg: &[String],
    batas: Duration,
    jalur_out: &Path,
    jalur_err: &Path,
) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let out = std::fs::File::create(jalur_out).map_err(|e| format!("temp out: {e}"))?;
    let err = std::fs::File::create(jalur_err).map_err(|e| format!("temp err: {e}"))?;
    let mut perintah = Command::new(biner);
    perintah
        .args(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        perintah.process_group(0);
    }
    let mut anak = perintah.spawn().map_err(|e| {
        crate::common::i18n_tr_fill(
            "plugins.nsfwdload.k7cea24ab02",
            &[
                ("p0", &format!("{}", biner.display())),
                ("p1", &format!("{}", e)),
            ],
        )
    })?;
    let mulai = Instant::now();
    let status = loop {
        match anak.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if mulai.elapsed() > batas {
                    hentikan(&mut anak);
                    return Err("proses melewati batas waktu, dimatikan".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                hentikan(&mut anak);
                return Err(format!("menunggu proses: {e}"));
            }
        }
    };
    let _ = std::io::stdout().flush();
    if !status.success() {
        return Err(crate::common::i18n_tr_fill(
            "plugins.nsfwdload.kb6a75736e0",
            &[("p0", &format!("{}", status))],
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn hentikan(anak: &mut std::process::Child) {
    // SAFETY: child dibuat dengan process_group(0). Guard `pid > 0` menjamin
    // `-pid` selalu negatif valid (< -1 atau == -pid), sehingga tidak pernah
    // mengirim SIGKILL ke grup proses bot sendiri (0) atau semua proses user (-1).
    if let Ok(pid) = libc::pid_t::try_from(anak.id())
        && pid > 0
    {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = anak.kill();
    let _ = anak.wait();
}

#[cfg(not(unix))]
fn hentikan(anak: &mut std::process::Child) {
    let _ = anak.kill();
    let _ = anak.wait();
}

pub(crate) fn cek_metadata(json: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| crate::common::i18n_tr("plugins.nsfwdload.kd6f3643c0a"))?;
    let judul = v.get("title").and_then(|t| t.as_str()).unwrap_or_default();
    if judul.is_empty() {
        return Err("judul kosong".into());
    }
    if let Some(d) = v.get("duration").and_then(|d| d.as_f64())
        && d > BATAS_DURASI
    {
        return Err(format!("durasi {d} dtk terlalu panjang"));
    }
    if let Some(k) = terlarang(judul) {
        return Err(format!("metadata mengandung `{k}`"));
    }
    for kunci in ["description", "uploader"] {
        if let Some(teks) = v.get(kunci).and_then(|x| x.as_str())
            && let Some(k) = terlarang(teks)
        {
            return Err(format!("metadata mengandung `{k}`"));
        }
    }
    for kunci in ["tags", "categories"] {
        if let Some(arr) = v.get(kunci).and_then(|x| x.as_array()) {
            for teks in arr.iter().filter_map(|x| x.as_str()) {
                if let Some(k) = terlarang(teks) {
                    return Err(format!("metadata mengandung `{k}`"));
                }
            }
        }
    }
    Ok(judul.to_string())
}

fn batasi_judul(judul: String) -> String {
    judul.chars().take(200).collect()
}

pub(crate) fn persen(teks: &str) -> String {
    let mut hasil = String::with_capacity(teks.len());
    for b in teks.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                hasil.push(*b as char)
            }
            _ => hasil.push_str(&format!("%{b:02X}")),
        }
    }
    hasil
}

pub(crate) fn url_cari_pornhub(q: &str) -> String {
    format!("https://www.pornhub.com/video/search?search={}", persen(q))
}

static URUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct SystemNanos;

impl SystemNanos {
    fn get() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }
}

static KUNCI_YTDLP: OnceLock<std::sync::Mutex<()>> = OnceLock::new();

fn kunci() -> &'static std::sync::Mutex<()> {
    KUNCI_YTDLP.get_or_init(|| std::sync::Mutex::new(()))
}

pub(crate) fn unduh(url: &str) -> Result<(Vec<u8>, String), String> {
    let biner = jalur_ytdlp().ok_or("biner yt-dlp tidak tersedia (bin/yt-dlp)")?;
    unduh_dengan(&biner, url, &std::env::temp_dir())
}

fn unduh_dengan(biner: &Path, url: &str, dir: &Path) -> Result<(Vec<u8>, String), String> {
    let meta = jalankan(biner, &argumen_metadata(url), TIMEOUT_METADATA)?;
    let judul = batasi_judul(cek_metadata(&meta)?);

    let tujuan = dir.join(format!(
        "oktz-nsfw-{}-{}-{}.mp4",
        std::process::id(),
        SystemNanos::get(),
        URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let hasil = jalankan(biner, &argumen_unduh(url, &tujuan), TIMEOUT_UNDUH).and_then(|_| {
        let info = std::fs::metadata(&tujuan).map_err(|e| format!("unduhan hilang: {e}"))?;
        if info.len() == 0 || info.len() > BATAS_BYTE {
            return Err(crate::common::i18n_tr_fill(
                "plugins.nsfwdload.k7f32b65785",
                &[("p0", &format!("{}", info.len()))],
            ));
        }
        let bytes = std::fs::read(&tujuan).map_err(|e| format!("baca unduhan: {e}"))?;
        Ok((bytes, judul))
    });
    let _ = std::fs::remove_file(&tujuan);
    hasil
}

pub(crate) fn unduh_langsung(url: &str, tinggi: u32, max_mb: u32) -> Result<Vec<u8>, String> {
    let biner = jalur_ytdlp().ok_or("biner yt-dlp tidak tersedia (bin/yt-dlp)")?;
    unduh_langsung_dengan(&biner, url, tinggi, max_mb, &std::env::temp_dir())
}

fn unduh_langsung_dengan(
    biner: &Path,
    url: &str,
    tinggi: u32,
    max_mb: u32,
    dir: &Path,
) -> Result<Vec<u8>, String> {
    let tujuan = dir.join(format!(
        "oktz-video-{}-{}-{}.mp4",
        std::process::id(),
        SystemNanos::get(),
        URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let batas_byte = u64::from(max_mb) << 20;
    let hasil = jalankan(
        biner,
        &argumen_unduh_format(url, &tujuan, tinggi, max_mb),
        TIMEOUT_UNDUH,
    )
    .and_then(|_| {
        let info = std::fs::metadata(&tujuan).map_err(|e| format!("unduhan hilang: {e}"))?;
        if info.len() == 0 || info.len() > batas_byte {
            return Err(format!("ukuran video {} byte di luar batas", info.len()));
        }
        std::fs::read(&tujuan).map_err(|e| format!("baca unduhan: {e}"))
    });
    let _ = std::fs::remove_file(&tujuan);
    hasil
}

/// Jalankan yt-dlp (resolusi biner internal) untuk pencarian.
fn cari(arg: &str) -> Result<String, String> {
    let biner = jalur_ytdlp().ok_or("biner yt-dlp tidak tersedia (bin/yt-dlp)")?;
    jalankan(&biner, &argumen_cari(arg), TIMEOUT_METADATA)
}

pub(crate) fn daftar_cari(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|baris| serde_json::from_str::<serde_json::Value>(baris).ok())
        .filter_map(|v| {
            let judul = v.get("title").and_then(|t| t.as_str())?.to_string();
            let url = v
                .get("url")
                .or_else(|| v.get("webpage_url"))
                .and_then(|u| u.as_str())?
                .to_string();
            Some((judul, url))
        })
        .collect()
}

#[plugin(
    name = "nsfwdload",
    alias = ["nsfwdload"],
    commands = ["pornhub", "xnxx", "eporner"],
    category = "nsfw",
    description = "Unduh video NSFW via yt-dlp",
    usage = ".pornhub <url|query> | .xnxx <url> | .eporner <url>",
    example = "",
    cooldown = 15,
    energi = 3,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn nsfwdload(ctx: Ctx) -> Reply {
    let arg = match ctx.args.first().map(|s| s.trim()) {
        Some(a) if !a.is_empty() => a,
        _ => {
            return Reply::text(ctx.tr_fill(
                "plugins.nsfwdload.k1172799a21",
                &[
                    ("p0", &ctx.prefix.to_string()),
                    ("p1", &ctx.prefix.to_string()),
                    ("p2", &ctx.prefix.to_string()),
                ],
            ));
        }
    };
    let url = match ctx.command.as_str() {
        "pornhub" if host_diizinkan(arg, &["pornhub.com"]) => arg.to_string(),
        "pornhub" if !arg.starts_with("http") => {
            let out = match cari(&url_cari_pornhub(arg)) {
                Ok(o) => o,
                Err(e) => {
                    tracing::warn!(command = %ctx.command, err = %e, "cari pornhub gagal");
                    let ringkas: String = e.replace(['\n', '\r'], " ").chars().take(180).collect();
                    return Reply::text(format!(
                        "{}\n\n> `{}`",
                        crate::common::error_template(&ctx),
                        ringkas
                    ))
                    .with_reaction("❌");
                }
            };
            let hasil: Vec<(String, String)> = daftar_cari(&out)
                .into_iter()
                .filter(|(judul, _)| terlarang(judul).is_none())
                .collect();
            if hasil.is_empty() {
                return Reply::text(ctx.tr("plugins.nsfwdload.k6df02695d1").to_string());
            }
            let daftar: String = hasil
                .iter()
                .enumerate()
                .map(|(i, (judul, u))| format!("{}. {}\n{}\n", i + 1, judul, u))
                .collect();
            return Reply::text(format!("🔞 Hasil \"{arg}\":\n{daftar}"));
        }
        "xnxx" if host_diizinkan(arg, &["xnxx.com", "xnxx3.com"]) => arg.to_string(),
        "eporner" if host_diizinkan(arg, &["eporner.com"]) => arg.to_string(),
        _ => {
            let domain = match ctx.command.as_str() {
                "xnxx" => "xnxx.com",
                "eporner" => "eporner.com",
                _ => "pornhub.com",
            };
            return Reply::text(ctx.tr_fill("plugins.nsfwdload.k4930251d61", &[("p0", domain)]))
                .with_reaction("❌");
        }
    };
    match unduh(&url) {
        Ok((bytes, judul)) => {
            let caption = if judul.is_empty() {
                "🔞".to_string()
            } else {
                ctx.tr_fill(
                    "plugins.nsfwdload.kfed0ea8de7",
                    &[("p0", &judul.to_string())],
                )
            };
            Reply::video(MediaSource::bytes(bytes), caption).with_reaction("✅")
        }
        Err(e) => {
            tracing::warn!(command = %ctx.command, err = %e, "yt-dlp nsfw gagal");
            let ringkas: String = e.replace(['\n', '\r'], " ").chars().take(180).collect();
            Reply::text(format!(
                "{}\n\n> `{}`",
                crate::common::error_template(&ctx),
                ringkas
            ))
            .with_reaction("❌")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        status: u16,
        isi: String,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn teks(status: u16, isi: &str) -> Self {
            Self {
                status,
                isi: isi.to_string(),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.isi.as_bytes().to_vec()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
    }

    #[test]
    fn argumen_unduh_memuat_batas_dan_pemisah_cek() {
        let a = argumen_unduh(
            "https://www.xnxx.com/video-1/",
            Path::new("/tmp/oktz-x.mp4"),
        );
        assert!(a.contains(&"25M".to_string()));
        assert!(a.contains(&"/tmp/oktz-x.mp4".to_string()));
        assert_eq!(a[a.len() - 2], "--");
        assert_eq!(a[a.len() - 1], "https://www.xnxx.com/video-1/");
    }

    #[test]
    fn argumen_unduh_format_memuat_kualitas_dan_batas() {
        let a = argumen_unduh_format(
            "https://example.com/v",
            Path::new("/tmp/oktz-v.mp4"),
            480,
            95,
        );
        assert!(a.contains(&"best[height<=480][ext=mp4]/best[height<=480]/worst".to_string()));
        assert!(a.contains(&"95M".to_string()));
    }

    #[test]
    fn argumen_metadata_memakai_dash_dash() {
        let a = argumen_metadata("https://www.eporner.com/video-abc/x/");
        assert_eq!(a[a.len() - 2], "--");
        assert!(a.contains(&"-j".to_string()));
    }

    #[test]
    fn judul_dibatasi_dua_ratus_karakter() {
        let judul = batasi_judul("é".repeat(500));
        assert_eq!(judul.chars().count(), 200);
    }

    #[test]
    fn cek_metadata_tolak_kata_terlarang_dan_durasi_panjang() {
        assert!(cek_metadata(r#"{"title":"normal","duration":100}"#).is_ok());
        assert!(cek_metadata(r#"{"title":"loli cute","duration":100}"#).is_err());
        assert!(cek_metadata(r#"{"title":"x","duration":5000}"#).is_err());
        assert!(cek_metadata(r#"{"title":"","duration":100}"#).is_err());
        assert!(cek_metadata("bukan json").is_err());
        assert!(cek_metadata(r#"{"title":"step sister","tags":["underage"]}"#).is_err());
    }

    #[test]
    fn persen_encode_query() {
        assert_eq!(persen("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    }

    #[test]
    fn url_cari_pornhub_cocok() {
        assert_eq!(
            url_cari_pornhub("big ass & tits"),
            "https://www.pornhub.com/video/search?search=big%20ass%20%26%20tits"
        );
    }

    #[cfg(unix)]
    #[test]
    fn error_menyertakan_stderr_ytdlp() {
        let e = jalankan(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                "echo 'ERROR: URL tidak didukung' >&2; exit 1".into(),
            ],
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(e.contains("URL tidak didukung"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn timeout_mematikan_proses_dan_menghapus_temp() {
        let mulai = Instant::now();
        let e = jalankan(
            Path::new("/bin/sh"),
            &["-c".into(), "sleep 30".into()],
            Duration::from_millis(300),
        );
        assert!(e.is_err());
        assert!(mulai.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn output_proses_di_atas_batas_ditolak() {
        let e = jalankan(
            Path::new("/bin/sh"),
            &["-c".into(), "yes x | head -c 9000000".into()],
            Duration::from_secs(5),
        );
        assert!(e.is_err(), "output > 8 MiB harus ditolak, bukan dipotong");
    }

    #[cfg(unix)]
    #[test]
    fn timeout_membunuh_seluruh_grup_proses() {
        let jalur = temp_uji("oktz-yt-grup");
        let skrip = format!("(sleep 1; printf x > '{}') & wait", jalur.display());
        let e = jalankan(
            Path::new("/bin/sh"),
            &["-c".into(), skrip],
            Duration::from_millis(100),
        );
        assert!(e.is_err());
        std::thread::sleep(Duration::from_millis(1200));
        assert!(
            !jalur.exists(),
            "proses latar harus ikut mati, bukan menulis setelah timeout"
        );
        let _ = std::fs::remove_file(jalur);
    }

    #[cfg(unix)]
    #[test]
    fn jalankan_menunggu_kunci_global() {
        let kunci_uji = kunci().lock().unwrap_or_else(|e| e.into_inner());
        let jalur = temp_uji("oktz-yt-lock");
        let jalur_thread = jalur.clone();
        let handle = std::thread::spawn(move || {
            jalankan(
                Path::new("/bin/sh"),
                &[
                    "-c".into(),
                    format!("printf x > '{}'", jalur_thread.display()),
                ],
                Duration::from_secs(2),
            )
        });
        std::thread::sleep(Duration::from_millis(150));
        assert!(!jalur.exists(), "jalankan harus menunggu kunci global");
        drop(kunci_uji);
        let hasil = handle.join().unwrap();
        assert!(hasil.is_ok(), "{hasil:?}");
        assert!(jalur.exists());
        let _ = std::fs::remove_file(jalur);
    }

    #[cfg(unix)]
    #[test]
    fn unduh_gagal_tidak_meninggalkan_mp4() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_uji("oktz-yt-unduh");
        std::fs::create_dir_all(&dir).unwrap();
        let biner = dir.join("yt-dlp");
        std::fs::write(
            &biner,
            "#!/bin/sh\n\
             case \"$1\" in\n\
               -j) printf '{\"title\":\"aman\",\"duration\":1}'; exit 0;;\n\
             esac\n\
             prev=\"\"\n\
             for a in \"$@\"; do\n\
               if [ \"$prev\" = \"-o\" ]; then printf partial > \"$a\"; fi\n\
               prev=\"$a\"\n\
             done\n\
             exit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();

        let hasil = unduh_dengan(
            &biner,
            "https://www.pornhub.com/view_video.php?viewkey=1",
            &dir,
        );
        assert!(hasil.is_err(), "yt-dlp gagal harus jadi error");
        let sisa: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|d| d.ok())
            .map(|d| d.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "yt-dlp")
            .collect();
        assert!(sisa.is_empty(), "mp4 temp tertinggal: {sisa:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn unduh_langsung_membaca_dan_menghapus_temp() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_uji("oktz-yt-langsung");
        std::fs::create_dir_all(&dir).unwrap();
        let biner = dir.join("yt-dlp");
        std::fs::write(
            &biner,
            "#!/bin/sh\n\
             prev=\"\"\n\
             for a in \"$@\"; do\n\
               if [ \"$prev\" = \"-o\" ]; then printf VIDEO > \"$a\"; fi\n\
               prev=\"$a\"\n\
             done\n",
        )
        .unwrap();
        std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hasil = unduh_langsung_dengan(&biner, "https://example.com/v", 480, 1, &dir).unwrap();
        assert_eq!(hasil, b"VIDEO");
        let sisa: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|d| d.ok())
            .map(|d| d.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "yt-dlp")
            .collect();
        assert!(sisa.is_empty(), "video temp tertinggal: {sisa:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn temp_uji(prefix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            SystemNanos::get()
        ))
    }

    #[test]
    fn jalur_ytdlp_hormati_env() {
        let dir = std::env::temp_dir().join(format!("oktz-yt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let b = dir.join("yt-dlp");
        std::fs::write(&b, b"x").unwrap();
        unsafe { std::env::set_var("OTKZ_YTDLP_PATH", &b) };
        assert_eq!(jalur_ytdlp().as_deref(), Some(b.as_path()));
        unsafe { std::env::remove_var("OTKZ_YTDLP_PATH") };
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn daftar_cari_parse_json_per_baris() {
        let out = concat!(
            "{\"title\":\"A\",\"url\":\"https://www.pornhub.com/view_video.php?viewkey=1\"}\n",
            "{\"title\":\"B\",\"url\":\"https://www.pornhub.com/view_video.php?viewkey=2\"}\n",
            "bukan json\n"
        );
        assert_eq!(
            daftar_cari(out),
            vec![
                (
                    "A".to_string(),
                    "https://www.pornhub.com/view_video.php?viewkey=1".to_string()
                ),
                (
                    "B".to_string(),
                    "https://www.pornhub.com/view_video.php?viewkey=2".to_string()
                ),
            ]
        );
    }

    #[test]
    fn domain_ditolak_sebelum_jalankan() {
        for (c, u) in [
            ("xnxx", "https://evil.com/video-1/x/"),
            ("eporner", "https://evil.com/video-a/x/"),
            ("pornhub", "https://evil.com/view_video.php?viewkey=1"),
        ] {
            let http = Arc::new(Stub::teks(200, ""));
            let r = (oktz_plugin_api::find(c).unwrap().handler)(ctx_args(http, c, u));
            assert!(r.without_mutations().media_source().is_none());
            assert!(
                !r.without_mutations()
                    .text_body()
                    .unwrap_or_default()
                    .is_empty()
            );
        }
    }

    #[test]
    fn tanpa_argumen_balas_usage() {
        let http = Arc::new(Stub::teks(200, ""));
        let r = (oktz_plugin_api::find("pornhub").unwrap().handler)(ctx_args(http, "pornhub", ""));
        assert!(r.without_mutations().media_source().is_none());
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap_or_default()
                .contains("pornhub")
        );
    }

    #[test]
    fn semua_command_video_premium_dan_aktif() {
        for c in ["pornhub", "xnxx", "eporner"] {
            let p = oktz_plugin_api::find(c).unwrap();
            assert!(p.meta.is_premium && p.meta.is_enabled, "{c}");
        }
    }

    fn ctx_args(http: Arc<Stub>, command: &str, arg: &str) -> Ctx {
        let mut c = Ctx {
            prefix: ".".into(),
            command: command.into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            ..Default::default()
        };
        if !arg.is_empty() {
            c.args = vec![arg.into()];
            c.text = arg.into();
        }
        c
    }
}
