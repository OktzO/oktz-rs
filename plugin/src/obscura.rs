//! Browser Obscura per-task: hidup saat task dipanggil, dimatikan setelah task.
//!
//! Tidak ada proses, thread reaper, atau state global yang menumpuk. Spawn
//! `obscura mcp --http --port <ephemeral> --stealth`, jalankan satu closure,
//! bersihkan tab/cookie, lalu bunuh process group dan `wait()`.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

const MAX_BODY: u64 = 8 * 1024 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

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

struct Penjaga {
    child: Child,
}

impl Drop for Penjaga {
    fn drop(&mut self) {
        bunuh(&mut self.child);
    }
}

fn spawn_obscura(biner: &std::path::Path, port: u16) -> Result<Penjaga, String> {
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
    let child = perintah
        .spawn()
        .map_err(|e| format!("obscura: gagal menjalankan {}: {e}", biner.display()))?;
    Ok(Penjaga { child })
}

/// Jalankan satu task pada proses Obscura baru; proses selalu mati setelah selesai.
pub(crate) fn dengan_tab<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce(&Browser) -> Result<T, String>,
{
    let _op = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let biner = jalur_obscura().ok_or_else(|| {
        "biner obscura tidak tersedia (OTKZ_OBSCURA_PATH atau bin/obscura)".to_string()
    })?;
    let port = pilih_port()?;
    let mut penjaga = spawn_obscura(&biner, port)?;
    let browser = Browser { port };
    let mut siap = false;
    for _ in 0..80 {
        if matches!(penjaga.child.try_wait(), Ok(Some(_))) {
            break;
        }
        if browser.ping().is_ok() {
            siap = matches!(penjaga.child.try_wait(), Ok(None));
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !siap {
        return Err("obscura: gagal start (port/health check)".to_string());
    }
    let hasil = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&browser)));
    let _ = browser.tool("browser_clear_cookies", json!({}), Duration::from_secs(2));
    let _ = browser.tool("browser_close", json!({}), Duration::from_secs(2));
    drop(penjaga);
    match hasil {
        Ok(hasil) => hasil,
        Err(_) => Err("obscura: task panic".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn live_loop_tidak_menumpuk_proses() {
        for _ in 0..3 {
            let _ = dengan_tab(|b| {
                let _ = b.navigate("https://example.com");
                b.eval("document.title", 5_000)
            })
            .unwrap();
        }
    }
}
