use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn configure_child(cmd: &mut Command) {
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

pub fn kill_group(pid: u32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = pid;
}

pub fn run_cmd(
    cmd: &std::path::Path,
    args: &[String],
    timeout: Duration,
    envs: &[(&str, &str)],
) -> Result<Vec<u8>, String> {
    let mut c = Command::new(cmd);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        c.env(k, v);
    }
    configure_child(&mut c);
    let mut child = c.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("\"{}\" belum terpasang", cmd.display())
        } else {
            format!("spawn {}: {e}", cmd.display())
        }
    })?;
    let pid = child.id();
    let mut stdout = child.stdout.take().ok_or("stdout pipe hilang")?;
    let mut stderr = child.stderr.take().ok_or("stderr pipe hilang")?;
    // Reader dibatasi: stdout maks 64 MiB, stderr hanya ekor 8 KiB.
    // Hasil lewat channel supaya join bisa diberi batas waktu — cucu
    // proses yang lolos process group dan memegang pipe tidak boleh
    // menggantung job selamanya.
    let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if v.len() < 64 * 1024 * 1024 {
                        let take = n.min(64 * 1024 * 1024 - v.len());
                        v.extend_from_slice(&buf[..take]);
                    }
                }
            }
        }
        let _ = out_tx.send(v);
    });
    let (err_tx, err_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut v: Vec<u8> = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match stderr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    v.extend_from_slice(&buf[..n]);
                    if v.len() > 8192 {
                        v.drain(..v.len() - 8192);
                    }
                }
            }
        }
        let _ = err_tx.send(v);
    });
    let drain = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| {
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_group(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = drain(&out_rx);
                    let _ = drain(&err_rx);
                    return Err(format!("{} kelamaan (timeout)", cmd.display()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => {
                kill_group(pid);
                let _ = child.kill();
                let _ = child.wait();
                let _ = drain(&out_rx);
                let _ = drain(&err_rx);
                return Err(format!("wait {}: {e}", cmd.display()));
            }
        }
    };
    kill_group(pid);
    let out = drain(&out_rx);
    let err = drain(&err_rx);
    if status.success() {
        Ok(out)
    } else {
        let text = String::from_utf8_lossy(&err);
        let tail: Vec<&str> = text.lines().rev().take(3).collect();
        let msg = tail.into_iter().rev().collect::<Vec<_>>().join(" ");
        Err(if msg.trim().is_empty() {
            format!("{} exit {}", cmd.display(), status.code().unwrap_or(-1))
        } else {
            msg
        })
    }
}
