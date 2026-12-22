//! Manajer proses Obscura untuk unduhan Nekopoi/DoodStream.
//!
//! Proses tidak hidup saat boot. Request pertama menyalakan `obscura mcp
//! --http --stealth`; satu tab dipakai per task dan langsung ditutup setelah
//! task selesai. Proses boleh menganggur maksimal 10 menit untuk cache ringan,
//! lalu dimatikan. Reaper juga memantau RSS dan membunuh proses di atas 512 MB.
//!
//! `ponytail:` satu proses + satu tab per request. Kalau traffic Nekopoi
//! naik jauh, ganti ke pool kecil; untuk sekarang serialisasi ini mencegah
//! RAM membengkak dan tab bocor.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const RAM_MB_DEFAULT: u64 = 512;
const IDLE_SECS_DEFAULT: u64 = 600;
const MAX_BODY: u64 = 8 * 1024 * 1024;
const REAPER_TICK: Duration = Duration::from_secs(5);

fn env_u64(kunci: &str, bawaan: u64) -> u64 {
    std::env::var(kunci)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(bawaan)
}

pub(crate) fn jalur_obscura() -> Option<PathBuf> {
    for kunci in ["OTKZ_OBSCURA_PATH", "OBSCURA_PATH"] {
        if let Ok(nama) = std::env::var(kunci) {
            let calon = PathBuf::from(nama);
            if calon.is_file() {
                return Some(calon);
            }
        }
    }
    let mut kandidat = vec![
        PathBuf::from("bin/obscura"),
        PathBuf::from("../bin/obscura"),
    ];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        kandidat.push(dir.join("obscura"));
        kandidat.push(dir.join("../bin/obscura"));
    }
    for calon in kandidat {
        if calon.is_file() {
            return Some(calon);
        }
    }
    let path = std::env::var("PATH").ok()?;
    std::env::split_paths(&path)
        .map(|d| d.join("obscura"))
        .find(|c| c.is_file())
}

#[derive(Clone, Copy)]
pub(crate) struct Browser {
    port: u16,
}

impl Browser {
    pub(crate) fn navigate(&self, url: &str) -> Result<(), String> {
        self.tool(
            "browser_navigate",
            json!({ "url": url, "waitUntil": "domcontentloaded" }),
            Duration::from_secs(40),
        )
        .map(|_| ())
    }

    pub(crate) fn eval(&self, ekspresi: &str, timeout_ms: u64) -> Result<String, String> {
        self.tool(
            "browser_evaluate",
            json!({ "expression": ekspresi, "timeoutMs": timeout_ms }),
            Duration::from_millis(timeout_ms.saturating_add(5_000)),
        )
    }

    fn tool(&self, nama: &str, arg: Value, timeout: Duration) -> Result<String, String> {
        let hasil = self.panggil(
            "tools/call",
            json!({ "name": nama, "arguments": arg }),
            timeout,
        )?;
        let is_error = hasil
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let teks = hasil
            .get("content")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find_map(|item| item.get("text").and_then(Value::as_str))
            })
            .unwrap_or_default()
            .to_string();
        if is_error { Err(teks) } else { Ok(teks) }
    }

    fn ping(&self) -> Result<(), String> {
        self.panggil(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "oktz", "version": "0.0.0" }
            }),
            Duration::from_millis(500),
        )
        .map(|_| ())
    }

    fn panggil(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let badan = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params
        });
        let payload = serde_json::to_vec(&badan)
            .map_err(|e| format!("obscura: serialisasi MCP gagal: {e}"))?;
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .proxy(None)
            .build();
        let agent: ureq::Agent = cfg.into();
        let url = format!("http://127.0.0.1:{}/mcp", self.port);
        let res = agent
            .post(&url)
            .header("content-type", "application/json")
            .send(payload.as_slice())
            .map_err(|e| format!("obscura: MCP tidak merespons: {e}"))?;
        let status = res.status().as_u16();
        let mut body = res.into_body();
        let bytes = body
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| format!("obscura: baca MCP gagal: {e}"))?;
        if status != 200 {
            return Err(format!("obscura: MCP HTTP {status}"));
        }
        let teks = String::from_utf8_lossy(&bytes);
        let v: Value = serde_json::from_str(&teks)
            .map_err(|e| format!("obscura: respons MCP bukan JSON: {e}"))?;
        if let Some(err) = v.get("error") {
            let pesan = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("error MCP");
            return Err(format!("obscura: {pesan}"));
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
}

struct PermintaanSpawn {
    biner: PathBuf,
    port: u16,
    balas: Sender<Result<Child, String>>,
}

/// Owner thread sengaja hidup selama proses bot. `PR_SET_PDEATHSIG` Linux
/// terikat ke thread yang memanggil fork, bukan ke proses; kalau child
/// di-spawn dari thread blocking Tokio yang nanti berhenti, Obscura bisa
/// dibunuh saat idle. Semua spawn lewat thread ini.
fn owner_loop(rx: Receiver<PermintaanSpawn>) {
    for req in rx {
        let _ = req.balas.send(spawn_child(&req.biner, req.port));
    }
}

fn spawn_child(biner: &Path, port: u16) -> Result<Child, String> {
    let mut perintah = Command::new(biner);
    perintah
        .args(["mcp", "--http", "--port", &port.to_string(), "--stealth"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("OBSCURA_STORAGE_DIR");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        perintah.process_group(0);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        perintah.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    perintah
        .spawn()
        .map_err(|e| format!("obscura: gagal menjalankan {}: {e}", biner.display()))
}

struct Kondisi {
    child: Option<Child>,
    port: u16,
    aktif: usize,
    terakhir: Instant,
}

pub(crate) struct Manajer {
    kondisi: Mutex<Kondisi>,
    op: Mutex<()>,
    biner: Option<PathBuf>,
    spawn_tx: Option<Mutex<Sender<PermintaanSpawn>>>,
    batas_ram_kb: AtomicU64,
    idle: Duration,
}

static MANAJER: OnceLock<Arc<Manajer>> = OnceLock::new();

fn manajer() -> &'static Arc<Manajer> {
    MANAJER.get_or_init(|| {
        let m = Arc::new(Manajer::baru());
        let r = Arc::clone(&m);
        let _ = std::thread::Builder::new()
            .name("oktz-obscura-reaper".into())
            .spawn(move || reaper(r));
        m
    })
}

impl Manajer {
    fn baru() -> Self {
        let (spawn_tx, spawn_rx) = mpsc::channel();
        let spawn_tx = std::thread::Builder::new()
            .name("oktz-obscura-owner".into())
            .spawn(move || owner_loop(spawn_rx))
            .ok()
            .map(|_| Mutex::new(spawn_tx));
        Self {
            kondisi: Mutex::new(Kondisi {
                child: None,
                port: 0,
                aktif: 0,
                terakhir: Instant::now(),
            }),
            op: Mutex::new(()),
            biner: jalur_obscura(),
            spawn_tx,
            batas_ram_kb: AtomicU64::new(
                env_u64("OTKZ_OBSCURA_RAM_MB", RAM_MB_DEFAULT).max(1) * 1024,
            ),
            idle: Duration::from_secs(env_u64("OTKZ_OBSCURA_IDLE_SECS", IDLE_SECS_DEFAULT).max(1)),
        }
    }

    fn pastikan(&self, k: &mut Kondisi) -> Result<u16, String> {
        let biner = self.biner.as_ref().ok_or_else(|| {
            "biner obscura tidak tersedia (OTKZ_OBSCURA_PATH atau bin/obscura)".to_string()
        })?;
        if let Some(mut child) = k.child.take() {
            match child.try_wait() {
                Ok(None) => {
                    k.child = Some(child);
                    return Ok(k.port);
                }
                Ok(Some(status)) => {
                    tracing::debug!(%status, "obscura lama sudah keluar");
                }
                Err(e) => {
                    tracing::warn!(err = %e, "cek proses obscura gagal");
                }
            }
        }
        self.spawn(biner, k)
    }

    fn spawn(&self, biner: &Path, k: &mut Kondisi) -> Result<u16, String> {
        for _ in 0..3 {
            let port = pilih_port()?;
            let (balas, terima) = mpsc::channel();
            let pengirim = self
                .spawn_tx
                .as_ref()
                .ok_or_else(|| "obscura: owner thread tidak tersedia".to_string())?
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pengirim
                .send(PermintaanSpawn {
                    biner: biner.to_path_buf(),
                    port,
                    balas,
                })
                .map_err(|_| "obscura: owner thread sudah berhenti".to_string())?;
            drop(pengirim);
            let mut child = terima
                .recv_timeout(Duration::from_secs(10))
                .map_err(|e| format!("obscura: owner thread timeout: {e}"))??;
            let browser = Browser { port };
            let mut siap = false;
            for _ in 0..20 {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                if browser.ping().is_ok() {
                    siap = matches!(child.try_wait(), Ok(None));
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if siap && matches!(child.try_wait(), Ok(None)) {
                k.child = Some(child);
                k.port = port;
                k.terakhir = Instant::now();
                tracing::info!(port, path = %biner.display(), "obscura dinyalakan lazy");
                return Ok(port);
            }
            bunuh(&mut child);
        }
        Err("obscura: gagal start (port/health check)".to_string())
    }

    fn buang_proses(&self) {
        let anak = {
            let mut k = self.kondisi.lock().unwrap_or_else(|e| e.into_inner());
            let anak = k.child.take();
            k.port = 0;
            anak
        };
        if let Some(mut child) = anak {
            bunuh(&mut child);
        }
    }
}

fn pilih_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("obscura: cari port gagal: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("obscura: baca port gagal: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

pub(crate) fn rss_dari_status(teks: &str) -> Option<u64> {
    teks.lines().find_map(|baris| {
        let sisa = baris.strip_prefix("VmRSS:")?.trim();
        sisa.split_whitespace().next()?.parse().ok()
    })
}

fn rss_kb(pid: u32) -> Option<u64> {
    let teks = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    rss_dari_status(&teks)
}

fn bunuh(child: &mut Child) {
    // `try_wait` juga me-reap child. Jangan pernah mengirim sinyal ke PID
    // child yang sudah reaped: PID bisa sudah dipakai proses lain.
    match child.try_wait() {
        Ok(Some(_)) | Err(_) => return,
        Ok(None) => {}
    }
    #[cfg(unix)]
    {
        if let Ok(pid) = libc::pid_t::try_from(child.id())
            && pid > 1
        {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn reaper(m: Arc<Manajer>) {
    loop {
        std::thread::sleep(REAPER_TICK);
        let mut k = m.kondisi.lock().unwrap_or_else(|e| e.into_inner());
        let Some(child) = k.child.as_mut() else {
            continue;
        };
        let pid = child.id();
        // Reap child yang crash/exit; jangan tinggalkan zombie sampai idle.
        if matches!(child.try_wait(), Ok(Some(_))) {
            k.child = None;
            k.port = 0;
            tracing::warn!(pid, "obscura keluar sendiri; state dibersihkan");
            continue;
        }
        let rss = rss_kb(pid);
        let ram = rss.is_some_and(|kb| kb > m.batas_ram_kb.load(Ordering::Relaxed));
        let idle = k.aktif == 0 && k.terakhir.elapsed() >= m.idle;
        if !(ram || idle) {
            continue;
        }
        let anak = k.child.take();
        k.port = 0;
        drop(k);
        if let Some(mut child) = anak {
            bunuh(&mut child);
        }
        tracing::warn!(
            pid,
            rss_kb = rss.unwrap_or_default(),
            batas_ram_kb = m.batas_ram_kb.load(Ordering::Relaxed),
            ram,
            idle,
            "obscura dihentikan oleh reaper"
        );
    }
}

/// Jalankan satu task dalam tab baru pada proses Obscura lazy.
///
/// Tab selalu ditutup dan cookie dibersihkan, baik task sukses, error, maupun
/// panic. Proses tetap hidup sampai idle 10 menit atau RSS melewati batas.
pub(crate) fn dengan_tab<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce(&Browser) -> Result<T, String>,
{
    let m = manajer();
    let _op = m.op.lock().unwrap_or_else(|e| e.into_inner());
    let port = {
        let mut k = m.kondisi.lock().unwrap_or_else(|e| e.into_inner());
        let port = m.pastikan(&mut k)?;
        k.aktif += 1;
        port
    };
    let browser = Browser { port };
    let hasil = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&browser)));
    let bersih = browser
        .tool("browser_clear_cookies", json!({}), Duration::from_secs(2))
        .and_then(|_| browser.tool("browser_close", json!({}), Duration::from_secs(2)));
    if let Err(e) = bersih {
        tracing::warn!(err = %e, "cleanup tab obscura gagal; proses dibunuh");
        m.buang_proses();
    }
    {
        let mut k = m.kondisi.lock().unwrap_or_else(|e| e.into_inner());
        k.aktif = k.aktif.saturating_sub(1);
        k.terakhir = Instant::now();
    }
    match hasil {
        Ok(hasil) => hasil,
        Err(_) => Err("obscura: task panic".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_dibaca_dari_status_proc() {
        let contoh = "Name:\tobscura\nVmPeak:\t 1000000 kB\nVmRSS:\t  123456 kB\n";
        assert_eq!(rss_dari_status(contoh), Some(123456));
        assert_eq!(rss_dari_status("tanpa rss"), None);
    }

    #[test]
    fn manajer_baru_tidak_langsung_spawn() {
        let m = Manajer::baru();
        assert!(m.kondisi.lock().unwrap().child.is_none());
    }

    #[test]
    fn port_ephemeral_valid() {
        assert!(pilih_port().unwrap() > 0);
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_satu_task_menutup_tab() {
        let judul = dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        assert_eq!(judul, "Example Domain");
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_tab_ditutup_setelah_task() {
        dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        let port = manajer().kondisi.lock().unwrap().port;
        let daftar = Browser { port }
            .tool("browser_tab_list", json!({}), Duration::from_secs(2))
            .unwrap();
        assert_eq!(daftar, "No tabs open.");
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_ram_limit_mematikan_dan_restart() {
        let pertama = dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        assert_eq!(pertama, "Example Domain");
        let m = manajer();
        m.batas_ram_kb.store(1, Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(7));
        assert!(
            m.kondisi.lock().unwrap().child.is_none(),
            "proses di atas limit RAM harus dibunuh"
        );
        m.batas_ram_kb
            .store(RAM_MB_DEFAULT * 1024, Ordering::Relaxed);
        let kedua = dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        assert_eq!(kedua, "Example Domain");
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_proses_tetap_hidup_setelah_thread_blocking_selesai() {
        dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        // Thread blocking Tokio default keepalive ~10s; owner thread harus
        // mencegah PDEATHSIG membunuh Obscura setelah thread task selesai.
        std::thread::sleep(Duration::from_secs(12));
        assert!(
            manajer().kondisi.lock().unwrap().child.is_some(),
            "PDEATHSIG tidak boleh membunuh proses idle"
        );
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_loop_tidak_menumpuk_tab() {
        for _ in 0..5 {
            let _ = dengan_tab(|b| {
                let _ = b.navigate("https://example.com");
                b.eval("document.title", 5_000)
            })
            .unwrap();
        }
        let port = manajer().kondisi.lock().unwrap().port;
        let daftar = Browser { port }
            .tool("browser_tab_list", json!({}), Duration::from_secs(2))
            .unwrap();
        assert_eq!(daftar, "No tabs open.");
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan; pakai OTKZ_OBSCURA_IDLE_SECS=2"]
    fn live_idle_mematikan_proses() {
        dengan_tab(|b| {
            let _ = b.navigate("https://example.com");
            b.eval("document.title", 5_000)
        })
        .unwrap();
        std::thread::sleep(Duration::from_secs(7));
        let k = manajer().kondisi.lock().unwrap();
        assert!(k.child.is_none(), "proses obscura harus mati setelah idle");
    }
}
