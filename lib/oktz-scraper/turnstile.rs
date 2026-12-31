//! Solver Turnstile lokal per-task (`cf-solve`), tanpa daemon/state global.
//!
//! Setiap panggilan spawn satu proses, tunggu sampai timeout, bunuh process
//! group bila lewat batas, baca token, lalu hapus direktori sementara.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

const WAIT_DEFAULT: u64 = 30;
const SLACK_TIMEOUT: Duration = Duration::from_secs(15);

static LOCK: Mutex<()> = Mutex::new(());
static NOMOR: AtomicU64 = AtomicU64::new(0);

pub(crate) fn jalur_solver() -> Option<PathBuf> {
    for kunci in ["OTKZ_TURNSTILE_SOLVER_PATH", "TURNSTILE_SOLVER_PATH"] {
        if let Ok(nama) = std::env::var(kunci) {
            let calon = PathBuf::from(nama);
            if calon.is_file() {
                return Some(calon);
            }
        }
    }
    let mut kandidat = vec![
        PathBuf::from("bin/cf-solve"),
        PathBuf::from("../bin/cf-solve"),
    ];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        kandidat.push(dir.join("cf-solve"));
        kandidat.push(dir.join("../bin/cf-solve"));
    }
    for calon in kandidat {
        if calon.is_file() {
            return Some(calon);
        }
    }
    let path = std::env::var("PATH").ok()?;
    std::env::split_paths(&path)
        .map(|d| d.join("cf-solve"))
        .find(|c| c.is_file())
}

fn token_valid(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 2048
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn parse_token(stdout: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("solver Turnstile: JSON tidak valid: {e}"))?;
    let token = v
        .get("turnstile")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !token_valid(token) {
        return Err("solver Turnstile: token tidak valid".into());
    }
    Ok(token.to_string())
}

fn argumen(url: &str, sitekey: &str, tunggu: u64, proxy: Option<&str>) -> Vec<String> {
    let mut args = vec![
        url.to_string(),
        "--sitekey".into(),
        sitekey.to_string(),
        "--turnstile".into(),
        "--json".into(),
        "--wait".into(),
        tunggu.to_string(),
    ];
    if let Some(proxy) = proxy.map(str::trim).filter(|p| !p.is_empty()) {
        args.push("--proxy".into());
        args.push(proxy.to_string());
    }
    args
}

fn tunggu_detik() -> u64 {
    std::env::var("OTKZ_TURNSTILE_WAIT_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|n| (1..=120).contains(n))
        .unwrap_or(WAIT_DEFAULT)
}

fn bunuh(child: &mut Child) {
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

struct HapusDir(PathBuf);

impl Drop for HapusDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Penjaga {
    child: Child,
}

impl Drop for Penjaga {
    fn drop(&mut self) {
        bunuh(&mut self.child);
    }
}

const CONSOLE_INJECT: &str =
    "for(const n of ['log','warn','error','info','debug'])console[n]=()=>{};";

fn jalankan_biner(
    biner: &Path,
    url: &str,
    sitekey: &str,
    tunggu: u64,
    proxy: Option<&str>,
    batas: Duration,
) -> Result<String, String> {
    let nomor = NOMOR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("oktz-turnstile-{}-{nomor}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("solver Turnstile: gagal buat temp: {e}"))?;
    let _hapus = HapusDir(dir.clone());
    let out_path = dir.join("stdout");
    let err_path = dir.join("stderr");
    let inject_path = dir.join("inject.js");
    let out =
        File::create(&out_path).map_err(|e| format!("solver Turnstile: gagal buat stdout: {e}"))?;
    let err =
        File::create(&err_path).map_err(|e| format!("solver Turnstile: gagal buat stderr: {e}"))?;
    std::fs::write(&inject_path, CONSOLE_INJECT)
        .map_err(|e| format!("solver Turnstile: gagal tulis inject: {e}"))?;

    let mut perintah = Command::new(biner);
    perintah
        .args(argumen(url, sitekey, tunggu, proxy))
        // Override console native cf-solve v1.1.0 mencegah Turnstile gagal 600010.
        .env("CF_INJECT", &inject_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err));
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
    let child = perintah.spawn().map_err(|e| {
        format!(
            "solver Turnstile: gagal menjalankan {}: {e}",
            biner.display()
        )
    })?;
    let mut penjaga = Penjaga { child };
    let mulai = Instant::now();
    let status = loop {
        match penjaga.child.try_wait() {
            Ok(Some(s)) => break s.to_string(),
            Ok(None) => {}
            Err(e) => return Err(format!("solver Turnstile: wait gagal: {e}")),
        }
        if mulai.elapsed() >= batas {
            bunuh(&mut penjaga.child);
            return Err(format!(
                "solver Turnstile: timeout setelah {} detik",
                batas.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(penjaga);
    let stdout = std::fs::read_to_string(&out_path).unwrap_or_default();
    if let Ok(token) = parse_token(&stdout) {
        return Ok(token);
    }
    let stderr = std::fs::read_to_string(&err_path).unwrap_or_default();
    Err(format!(
        "solver Turnstile gagal ({status}): {}",
        ringkas_gagal(&stdout, &stderr)
    ))
}

fn ringkas_gagal(stdout: &str, stderr: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) {
        let verdict = v.get("verdict").and_then(Value::as_str).unwrap_or_default();
        let teks = v
            .get("verdict_text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let galat = v.get("error").and_then(Value::as_str).unwrap_or_default();
        if !verdict.is_empty() || !teks.is_empty() || !galat.is_empty() {
            let mut pesan = if teks.is_empty() { verdict } else { teks }.to_string();
            if pesan.is_empty() {
                pesan.push_str(galat);
            } else if !galat.is_empty() {
                pesan.push_str(": ");
                pesan.push_str(galat);
            }
            let script_errors = v
                .get("script_errors")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            if script_errors > 0 {
                pesan.push_str(&format!(" (script_errors={script_errors})"));
            }
            return pesan;
        }
    }
    let ringkas: String = stderr.trim().chars().take(300).collect();
    if !ringkas.is_empty() {
        return ringkas;
    }
    stdout.trim().chars().take(300).collect()
}

/// Ambil token Turnstile dari solver lokal untuk `url` + `sitekey`.
pub fn token(url: &str, sitekey: &str) -> Result<String, String> {
    token_proxy(url, sitekey, None)
}

/// Ambil token Turnstile lewat proxy opsional; solver dan pengirim harus
/// memakai proxy yang sama.
pub fn token_proxy(url: &str, sitekey: &str, proxy: Option<&str>) -> Result<String, String> {
    let _op = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let biner = jalur_solver().ok_or_else(|| {
        "solver Turnstile tidak ditemukan (OTKZ_TURNSTILE_SOLVER_PATH atau bin/cf-solve)"
            .to_string()
    })?;
    let tunggu = tunggu_detik();
    jalankan_biner(
        &biner,
        url,
        sitekey,
        tunggu,
        proxy,
        Duration::from_secs(tunggu) + SLACK_TIMEOUT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn skrip(dir: &Path, isi: &str) -> PathBuf {
        let path = dir.join("fake-cf-solve");
        std::fs::write(&path, isi).unwrap();
        let mut perm = std::fs::metadata(&path).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&path, perm).unwrap();
        path
    }

    fn dir_uji(nama: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oktz-turnstile-test-{nama}-{}-{}",
            std::process::id(),
            NOMOR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_token_menerima_json_solver() {
        assert_eq!(
            parse_token(r#"{"turnstile":"1.TOKEN_abc","verdict":"passed"}"#).unwrap(),
            "1.TOKEN_abc"
        );
        assert!(parse_token("bukan json").is_err());
        assert!(parse_token(r#"{"turnstile":""}"#).is_err());
        assert!(parse_token(r#"{"turnstile":"../rusak"}"#).is_err());
    }

    #[test]
    fn argumen_sesuai_cli_cf_solve() {
        assert_eq!(
            argumen("https://ezmaker.ai/", "0x4ABC", 30, None),
            vec![
                "https://ezmaker.ai/",
                "--sitekey",
                "0x4ABC",
                "--turnstile",
                "--json",
                "--wait",
                "30"
            ]
        );
        assert_eq!(
            argumen(
                "https://ezmaker.ai/",
                "0x4ABC",
                30,
                Some("socks5://127.0.0.1:1080")
            ),
            vec![
                "https://ezmaker.ai/",
                "--sitekey",
                "0x4ABC",
                "--turnstile",
                "--json",
                "--wait",
                "30",
                "--proxy",
                "socks5://127.0.0.1:1080"
            ]
        );
    }

    #[test]
    fn jalankan_biner_mengambil_token_dan_meneruskan_argumen() {
        let dir = dir_uji("ok");
        let args_file = dir.join("args.txt");
        let inject_file = dir.join("inject.txt");
        let bin = skrip(
            &dir,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat \"$CF_INJECT\" > '{}'\nprintf '%s\\n' '{{\"turnstile\":\"1.TOKEN_ok\"}}'\n",
                args_file.display(),
                inject_file.display()
            ),
        );
        let token = jalankan_biner(
            &bin,
            "https://ezmaker.ai/",
            "0x4ABC",
            7,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(token, "1.TOKEN_ok");
        let args = std::fs::read_to_string(args_file).unwrap();
        assert!(args.contains("https://ezmaker.ai/"), "{args}");
        assert!(args.contains("--sitekey"), "{args}");
        assert!(args.contains("0x4ABC"), "{args}");
        assert!(args.contains("--wait\n7"), "{args}");
        let inject = std::fs::read_to_string(inject_file).unwrap();
        assert_eq!(inject, CONSOLE_INJECT);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn jalankan_biner_timeout_membunuh_proses() {
        let dir = dir_uji("timeout");
        let bin = skrip(&dir, "#!/bin/sh\nsleep 2\n");
        let mulai = Instant::now();
        let err = jalankan_biner(
            &bin,
            "https://ezmaker.ai/",
            "0x4ABC",
            5,
            None,
            Duration::from_millis(150),
        )
        .unwrap_err();
        assert!(err.contains("timeout"), "{err}");
        assert!(mulai.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn jalankan_biner_gagal_memakai_verdict_json() {
        let dir = dir_uji("json-gagal");
        let bin = skrip(
            &dir,
            r#"#!/bin/sh
printf '%s' '{"body":"<!doctype html><html>rahasia</html>","verdict":"failed","verdict_text":"failed: widget reported fail","script_errors":1,"turnstile":null}'
exit 1
"#,
        );
        let err = jalankan_biner(
            &bin,
            "https://ezmaker.ai/",
            "0x4ABC",
            5,
            None,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(err.contains("failed: widget reported fail"), "{err}");
        assert!(err.contains("script_errors=1"), "{err}");
        assert!(!err.contains("doctype"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn jalankan_biner_gagal_melaporkan_stderr() {
        let dir = dir_uji("gagal");
        let bin = skrip(&dir, "#!/bin/sh\necho 'not cleared' >&2\nexit 1\n");
        let err = jalankan_biner(
            &bin,
            "https://ezmaker.ai/",
            "0x4ABC",
            5,
            None,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(err.contains("not cleared"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
