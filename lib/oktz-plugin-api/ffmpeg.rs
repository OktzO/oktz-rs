//! Kemampuan ffmpeg untuk oktz-plugin-api.
//!
//! Menyediakan pembungkus ringan di atas `std::process::Command` untuk
//! menjalankan biner ffmpeg tanpa menambah dependensi baru.
//!
//! Urutan resolusi biner:
//!   1. env `OTKZ_FFMPEG_PATH` (hormati bila berkasnya ada dan dieksekusi)
//!   2. `bin/ffmpeg` di folder repo
//!   3. `ffmpeg` yang tersedia di `PATH`

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

static FFMPEG_SEM: OnceLock<std::sync::Mutex<usize>> = OnceLock::new();
fn ffmpeg_sem() -> &'static std::sync::Mutex<usize> {
    FFMPEG_SEM.get_or_init(|| std::sync::Mutex::new(2))
}
struct FfmpegPermit;
impl Drop for FfmpegPermit {
    fn drop(&mut self) {
        *ffmpeg_sem().lock().unwrap_or_else(|e| e.into_inner()) += 1;
    }
}
fn ffmpeg_acquire() -> FfmpegPermit {
    loop {
        let mut g = ffmpeg_sem().lock().unwrap_or_else(|e| e.into_inner());
        if *g > 0 {
            *g -= 1;
            break;
        }
        drop(g);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    FfmpegPermit
}

/// Jalur biner ffmpeg.
/// Urutan: env `OTKZ_FFMPEG_PATH` / `FFMPEG_PATH`, `bin/ffmpeg`, lalu `PATH`.
pub fn jalur_ffmpeg() -> Option<PathBuf> {
    // Override eksplisit operator lewat env; `FFMPEG_PATH` ikut dihormati
    // sebagai alias agar operator tidak perlu menyetel dua variabel.
    if let Some(j) = dari_env(&["OTKZ_FFMPEG_PATH", "FFMPEG_PATH"]) {
        return Some(j);
    }

    // 2. biner di folder ./bin repo.
    if let Some(j) = cari_di_bin("ffmpeg") {
        return Some(j);
    }

    // Biner bawaan instalasi lama di `node_modules` — panel umumnya belum
    // menyediakan ffmpeg di PATH.
    if let Some(j) = cari_di_node_modules("ffmpeg") {
        return Some(j);
    }

    // 4. biner yang sudah ada di PATH.
    cari_di_path("ffmpeg")
}

/// Ambil jalur biner pertama yang ada di env dan benar-benar berkas.
fn dari_env(kunci: &[&str]) -> Option<PathBuf> {
    for k in kunci {
        if let Some(nama) = std::env::var_os(k) {
            let calon = PathBuf::from(nama);
            if calon.is_file() {
                return Some(calon);
            }
        }
    }
    None
}

/// Cari biner bawaan paket instalasi lama di `node_modules`. Tidak ada
/// unduhan di sini.
fn cari_di_node_modules(nama: &str) -> Option<PathBuf> {
    let kandidat = [
        format!("node_modules/ffmpeg-static/{nama}"),
        format!("node_modules/@ffmpeg-installer/linux-x64/{nama}"),
        format!("node_modules/@ffmpeg-installer/linux-arm64/{nama}"),
    ];
    kandidat.into_iter().find_map(|k| {
        let calon = PathBuf::from(k);
        calon
            .is_file()
            .then(|| std::fs::canonicalize(&calon).unwrap_or(calon))
    })
}

/// Cari `nama` di folder `./bin` repo.
fn cari_di_bin(nama: &str) -> Option<PathBuf> {
    let calon = PathBuf::from("bin").join(nama);
    if calon.is_file() {
        return Some(std::fs::canonicalize(&calon).unwrap_or(calon));
    }
    None
}

/// Durasi media dalam detik dari stdin (`pipe:0`).
///
/// Dulu memakai biner `ffprobe`; kini `ffmpeg -i pipe:0` (tanpa keluaran)
/// yang mencetak baris `Duration: HH:MM:SS.ss` ke stderr sebelum keluar dengan
/// galat. Satu biner lebih ringan (ffprobe tak perlu diunduh/disimpan).
///
/// `None` kalau ffmpeg tidak tersedia atau header tidak memuat durasi;
/// pemanggil dapat melanjutkan tanpa menolak video.
pub fn durasi_dari_masukan(masukan: &[u8]) -> Option<f64> {
    // WAV/OGG dibaca dari header sendiri: pipe ffmpeg melaporkan
    // `Duration: N/A` untuk keduanya, dan runner tanpa ffmpeg tetap bisa.
    if let Some(detik) = durasi_wav(masukan).or_else(|| durasi_ogg(masukan)) {
        return Some(detik);
    }
    // Tanpa berkas keluaran ffmpeg membaca header lalu gagal, dan
    // stderr-nya memuat baris `Duration:`.
    let teks = match jalankan_dengan_masukan(&["-hide_banner", "-i", "pipe:0"], masukan) {
        Ok(stdout) => String::from_utf8_lossy(&stdout).into_owned(),
        Err(stderr) => stderr,
    };
    if let Some(detik) = parse_durasi_ffmpeg(&teks) {
        return Some(detik);
    }
    // Pipe tidak bisa di-seek: WAV/OGG melaporkan `Duration: N/A` lewat
    // pipe padahal header-nya memuat durasi. Ulangi lewat berkas sementara
    // yang bisa di-seek. Batas 64 MiB supaya tmpfs panel tidak dibebani
    // salinan media raksasa; di atas itu durasi memang opsional.
    if masukan.len() > 64 * 1024 * 1024 {
        return None;
    }
    // create_new + 0600: nama terprediksi di /tmp bersama tidak boleh bisa
    // di-pre-plant sebagai symlink, dan media user tidak world-readable.
    struct BerkasSementara(PathBuf);
    impl Drop for BerkasSementara {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    static URUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut berkas = None;
    for _ in 0..16 {
        let urut = URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("oktz-durasi-{}-{urut}.bin", std::process::id()));
        let mut opsi = std::fs::OpenOptions::new();
        opsi.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opsi.mode(0o600);
        }
        match opsi.open(&path) {
            Ok(mut f) => {
                use std::io::Write as _;
                if f.write_all(masukan).is_err() {
                    let _ = std::fs::remove_file(&path);
                    return None;
                }
                berkas = Some(BerkasSementara(path));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    let berkas = berkas?;
    let hasil = jalankan(&["-hide_banner", "-i", &berkas.0.to_string_lossy()]);
    drop(berkas);
    let teks = match hasil {
        Ok(stdout) => String::from_utf8_lossy(&stdout).into_owned(),
        Err(stderr) => stderr,
    };
    parse_durasi_ffmpeg(&teks)
}

/// Durasi WAV dari chunk `fmt ` (byte_rate) dan ukuran chunk `data`.
fn durasi_wav(data: &[u8]) -> Option<f64> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let mut byte_rate = None;
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let ukuran = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().ok()?) as usize;
        let isi = pos + 8;
        if id == b"fmt " && isi + 12 <= data.len() {
            byte_rate = Some(u32::from_le_bytes(data[isi + 8..isi + 12].try_into().ok()?));
        } else if id == b"data" {
            let rate = byte_rate.filter(|&r| r > 0)?;
            if ukuran == u32::MAX as usize {
                return None;
            }
            // Ukuran chunk bisa melebihi potongan yang diterima; pakai
            // yang terkecil supaya durasi tidak mengada-ada.
            let tersedia = data.len().saturating_sub(isi);
            return Some(ukuran.min(tersedia) as f64 / rate as f64);
        }
        pos = isi.checked_add(ukuran + (ukuran & 1))?;
    }
    None
}

/// Durasi OGG dari granule position halaman terakhir dibagi sample rate
/// header Vorbis, atau 48 kHz tetap untuk Opus.
fn durasi_ogg(data: &[u8]) -> Option<f64> {
    if !data.starts_with(b"OggS") {
        return None;
    }
    let rate = if let Some(i) = data.windows(7).position(|w| w == b"\x01vorbis") {
        u32::from_le_bytes(data.get(i + 12..i + 16)?.try_into().ok()?)
    } else if data.windows(8).any(|w| w == b"OpusHead") {
        48_000
    } else {
        return None;
    };
    if rate == 0 {
        return None;
    }
    let mut granule_terakhir = None;
    let mut pos = 0usize;
    while let Some(rel) = data[pos..].windows(4).position(|w| w == b"OggS") {
        let awal = pos + rel;
        if awal + 27 > data.len() {
            break;
        }
        let granule = u64::from_le_bytes(data[awal + 6..awal + 14].try_into().ok()?);
        if granule != u64::MAX {
            granule_terakhir = Some(granule);
        }
        let segmen = data[awal + 26] as usize;
        let tabel = awal + 27;
        if tabel + segmen > data.len() {
            break;
        }
        let isi: usize = data[tabel..tabel + segmen]
            .iter()
            .map(|&b| b as usize)
            .sum();
        pos = tabel + segmen + isi;
        if pos > data.len() {
            break;
        }
    }
    let granule = granule_terakhir.filter(|&g| g > 0)?;
    Some(granule as f64 / rate as f64)
}

/// Tarik `HH:MM:SS.ss` dari baris `Duration:` ffmpeg. `None` kalau tak ada.
fn parse_durasi_ffmpeg(teks: &str) -> Option<f64> {
    const KUNCI: &str = "Duration: ";
    let sisa = &teks[teks.find(KUNCI)? + KUNCI.len()..];
    let nilai = sisa.split([',', ' ']).next()?.trim();
    let mut bagian = nilai.split(':');
    let jam: f64 = bagian.next()?.parse().ok()?;
    let menit: f64 = bagian.next()?.parse().ok()?;
    let detik: f64 = bagian.next()?.parse().ok()?;
    Some(jam * 3600.0 + menit * 60.0 + detik)
}

const FFMPEG_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const MAX_FFMPEG_STDOUT: u64 = 50 * 1024 * 1024;
const MAX_FFMPEG_STDERR: u64 = 1024 * 1024;

fn baca_terbatas<R: std::io::Read>(mut sumber: R, batas: u64) -> (Vec<u8>, bool) {
    use std::io::Read as _;
    let mut buf = Vec::new();
    let _ = sumber
        .by_ref()
        .take(batas.saturating_add(1))
        .read_to_end(&mut buf);
    let melebihi = (buf.len() as u64) > batas;
    if melebihi {
        buf.truncate(batas as usize);
    }
    (buf, melebihi)
}

fn tunggu_terbatas(
    mut anak: std::process::Child,
    masukan: Option<&[u8]>,
    ambil_stdout: bool,
    batas: std::time::Duration,
) -> Result<Vec<u8>, String> {
    let stdin = anak.stdin.take();
    let stdout = anak.stdout.take();
    let stderr = anak.stderr.take();

    std::thread::scope(|s| {
        let penulis = match (masukan, stdin) {
            (Some(bytes), Some(mut pipe)) => Some(s.spawn(move || {
                let _ = pipe.write_all(bytes);
            })),
            _ => None,
        };

        let pembaca_out = stdout.map(|out| {
            s.spawn(move || {
                if ambil_stdout {
                    baca_terbatas(out, MAX_FFMPEG_STDOUT)
                } else {
                    (Vec::new(), false)
                }
            })
        });
        let pembaca_err = stderr.map(|err| s.spawn(move || baca_terbatas(err, MAX_FFMPEG_STDERR)));

        let mulai = std::time::Instant::now();
        let mut timeout = false;
        let status = loop {
            match anak.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if mulai.elapsed() >= batas {
                        timeout = true;
                        let _ = anak.kill();
                        let _ = anak.wait();
                        break Err(format!(
                            "ffmpeg timeout (melebihi {} detik)",
                            batas.as_secs()
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => {
                    let _ = anak.kill();
                    let _ = anak.wait();
                    break Err(format!("gagal menunggu ffmpeg: {e}"));
                }
            }
        };

        if let Some(t) = penulis {
            let _ = t.join();
        }
        let (out_bytes, out_melebihi) = pembaca_out.and_then(|t| t.join().ok()).unwrap_or_default();
        let (err_bytes, _) = pembaca_err.and_then(|t| t.join().ok()).unwrap_or_default();

        if timeout {
            return Err(format!(
                "ffmpeg timeout (melebihi {} detik)",
                batas.as_secs()
            ));
        }
        let st = status?;
        if out_melebihi {
            return Err("keluaran ffmpeg melebihi batas 50 MiB".to_string());
        }
        if st.success() {
            Ok(out_bytes)
        } else {
            Err(String::from_utf8_lossy(&err_bytes).into_owned())
        }
    })
}

/// Jalankan ffmpeg dengan argumen mentah, kembalikan stdout biner.
/// `Err` memuat stderr ffmpeg.
pub fn jalankan(argumen: &[&str]) -> Result<Vec<u8>, String> {
    let _permit = ffmpeg_acquire();
    let biner = jalur_ffmpeg().unwrap_or_else(|| PathBuf::from("ffmpeg"));
    let anak = Command::new(&biner)
        .args(argumen)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("gagal menjalankan ffmpeg: {e}"))?;

    tunggu_terbatas(anak, None, true, FFMPEG_TIMEOUT)
}

/// Sama seperti `jalankan`, tapi stdin diisi `masukan` (ffmpeg baca dari `pipe:0`).
///
/// Penulisan stdin dilakukan di thread terpisah: keluaran ffmpeg bisa jauh
/// lebih besar dari buffer pipe (64 KiB), dan kalau thread pemanggil menulis
/// 25 MB dulu sambil ffmpeg memblokir di stdout, keduanya saling menunggu
/// (deadlock).
pub fn jalankan_dengan_masukan(argumen: &[&str], masukan: &[u8]) -> Result<Vec<u8>, String> {
    let _permit = ffmpeg_acquire();
    let biner = jalur_ffmpeg().unwrap_or_else(|| PathBuf::from("ffmpeg"));
    let anak = Command::new(&biner)
        .args(argumen)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("gagal menjalankan ffmpeg: {e}"))?;

    tunggu_terbatas(anak, Some(masukan), true, FFMPEG_TIMEOUT)
}

/// `-y -i <masuk> ...` dengan keluaran ditulis ke `keluar` (berkas terakhir
/// dalam `argumen`). Mengembalikan `()` saat berhasil, `Err` memuat stderr.
pub fn jalankan_ke_berkas(argumen: &[&str]) -> Result<(), String> {
    jalankan_ke_berkas_dengan_batas(argumen, FFMPEG_TIMEOUT)
}

/// Seperti [`jalankan_ke_berkas`] dengan batas waktu kustom.
pub fn jalankan_ke_berkas_dengan_batas(
    argumen: &[&str],
    batas: std::time::Duration,
) -> Result<(), String> {
    let _permit = ffmpeg_acquire();
    let biner = jalur_ffmpeg().unwrap_or_else(|| PathBuf::from("ffmpeg"));
    let anak = Command::new(&biner)
        .args(argumen)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("gagal menjalankan ffmpeg: {e}"))?;

    tunggu_terbatas(anak, None, false, batas).map(|_| ())
}

/// Cari `nama` biner di semua direktori `PATH`.
/// Pada Windows mencoba `nama.exe` terlebih dahulu.
fn cari_di_path(nama: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").ok()?;
    for direktori in std::env::split_paths(&path) {
        let mut calon = direktori.join(nama);
        if cfg!(target_os = "windows") && !calon.to_string_lossy().ends_with(".exe") {
            calon.set_extension("exe");
        }
        if calon.is_file() {
            return Some(calon);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::Path;
    use std::sync::Mutex;

    /// Test memutasi env global; jalankan berurutan supaya tidak balapan.
    static ENV_KUNCI: Mutex<()> = Mutex::new(());

    /// Buat berkas dummy bernama `ffmpeg` di direktori temp, kembalikan
    /// (direktori, path_berkas, PATH_asal).
    fn siapkan_env() -> (std::path::PathBuf, std::path::PathBuf, String) {
        let dir = env::temp_dir().join(format!("oktz-ffmpeg-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("ffmpeg");
        File::create(&bin)
            .unwrap()
            .write_all(b"# dummy ffmpeg")
            .unwrap();
        let path_asal = env::var("PATH").unwrap_or_default();
        (dir, bin, path_asal)
    }

    fn bersihkan_env(dir: &std::path::Path, path_asal: &str) {
        let _ = fs::remove_dir_all(dir);
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::set_var("PATH", path_asal);
        }
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::remove_var("OTKZ_FFMPEG_PATH");
        }
        unsafe {
            env::remove_var("FFMPEG_PATH");
        }
    }

    #[cfg(unix)]
    #[test]
    fn jalankan_ke_berkas_dengan_batas_menghormati_batas_kustom() {
        use std::os::unix::fs::PermissionsExt as _;

        let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, bin, path_asal) = siapkan_env();
        fs::write(&bin, "#!/bin/sh\nexec sleep 2\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        // Mutasi env global: hanya aman karena test sinkron di modul ini.
        unsafe {
            env::set_var("OTKZ_FFMPEG_PATH", &bin);
        }
        let mulai = std::time::Instant::now();
        let hasil = jalankan_ke_berkas_dengan_batas(&[], std::time::Duration::from_millis(100));
        assert!(hasil.is_err(), "{hasil:?}");
        assert!(mulai.elapsed() < std::time::Duration::from_secs(2));
        bersihkan_env(&dir, &path_asal);
    }

    #[test]
    fn jalur_ffmpeg_hormati_env_bila_berkas_ada() {
        let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, bin, path_asal) = siapkan_env();
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::set_var("OTKZ_FFMPEG_PATH", &bin);
        }
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::set_var("PATH", "");
        }
        let hasil = jalur_ffmpeg();
        assert_eq!(hasil.as_deref(), Some(Path::new(&bin)));
        bersihkan_env(&dir, &path_asal);
    }

    #[test]
    fn jalur_ffmpeg_none_bila_env_salah_dan_tidak_ada_di_path() {
        let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, _bin, path_asal) = siapkan_env();
        // PATH diarahkan ke direktori yang hanya berisi dummy, bukan ffmpeg asli,
        // tapi dummy itu sendiri bernama ffmpeg — gunakan direktori kosong lain.
        let kosong = dir.join("kosong");
        fs::create_dir_all(&kosong).unwrap();
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::set_var("PATH", &kosong);
        }
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::remove_var("OTKZ_FFMPEG_PATH");
        }
        unsafe {
            env::remove_var("FFMPEG_PATH");
        }
        assert!(jalur_ffmpeg().is_none());
        bersihkan_env(&dir, &path_asal);
    }

    #[test]
    fn jalur_ffmpeg_cari_di_path_saat_env_kosong() {
        let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, bin, path_asal) = siapkan_env();
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::remove_var("OTKZ_FFMPEG_PATH");
        }
        unsafe {
            env::remove_var("FFMPEG_PATH");
        }
        // Mutasi env global: hanya aman karena test dijalankan sinkron di modul ini.
        unsafe {
            env::set_var("PATH", &dir);
        }
        let hasil = jalur_ffmpeg();
        assert_eq!(hasil.as_deref(), Some(Path::new(&bin)));
        bersihkan_env(&dir, &path_asal);
    }

    #[test]
    fn jalur_ffmpeg_cari_di_folder_bin() {
        let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
        let cwd = env::current_dir().unwrap();
        let bin_dir = cwd.join("bin");
        let dummy = bin_dir.join("ffmpeg");
        let sudah_ada = dummy.exists();
        if !sudah_ada {
            fs::create_dir_all(&bin_dir).unwrap();
            File::create(&dummy).unwrap().write_all(b"# dummy").unwrap();
        }
        unsafe {
            env::remove_var("OTKZ_FFMPEG_PATH");
        }
        unsafe {
            env::remove_var("FFMPEG_PATH");
        }
        let path_asal = env::var("PATH").unwrap_or_default();
        unsafe {
            env::set_var("PATH", "");
        }
        let hasil = jalur_ffmpeg();
        assert!(hasil.is_some(), "bin/ffmpeg harus ditemukan tanpa PATH");
        unsafe {
            env::set_var("PATH", path_asal);
        }
        if !sudah_ada {
            let _ = fs::remove_file(&dummy);
        }
    }

    fn wav_satu_detik() -> Vec<u8> {
        let laju = 8000u32;
        let panjang = laju * 2;
        let mut wav = Vec::with_capacity(44 + panjang as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + panjang).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&laju.to_le_bytes());
        wav.extend_from_slice(&(laju * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&panjang.to_le_bytes());
        wav.resize(44 + panjang as usize, 0);
        wav
    }

    #[test]
    fn durasi_dari_masukan_membaca_wav() {
        let hasil = durasi_dari_masukan(&wav_satu_detik());
        assert!(
            hasil.is_some_and(|d| (d - 1.0).abs() < 0.02),
            "durasi WAV 1 detik harus terbaca, dapat {hasil:?}"
        );
    }

    #[test]
    fn parse_durasi_dari_baris_ffmpeg() {
        let baris = "  Duration: 00:00:10.50, start: 0.000000, bitrate: 1200 kb/s";
        assert_eq!(parse_durasi_ffmpeg(baris), Some(10.5));
        assert_eq!(
            parse_durasi_ffmpeg("Duration: 01:02:03.25, start: 0.0"),
            Some(3723.25)
        );
        assert_eq!(parse_durasi_ffmpeg("tanpa durasi di sini"), None);
    }

    #[test]
    fn durasi_ogg_dari_granule_terakhir() {
        // Satu halaman: paket header Vorbis 16 byte, granule 16000 @8kHz.
        let mut ogg = Vec::new();
        ogg.extend_from_slice(b"OggS");
        ogg.push(0); // version
        ogg.push(2); // header type: BOS
        ogg.extend_from_slice(&16_000u64.to_le_bytes());
        ogg.extend_from_slice(&[0u8; 12]); // serial, sequence, crc
        ogg.push(1); // satu segmen
        ogg.push(16); // ukuran segmen
        ogg.extend_from_slice(b"\x01vorbis");
        ogg.extend_from_slice(&[0u8; 5]); // version + channels
        ogg.extend_from_slice(&8_000u32.to_le_bytes());
        assert_eq!(durasi_ogg(&ogg), Some(2.0));
        assert_eq!(durasi_ogg(b"bukan ogg"), None);
    }
}
