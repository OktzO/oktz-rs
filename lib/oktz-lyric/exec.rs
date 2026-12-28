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
    let out_handle = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stdout.read_to_end(&mut v);
        v
    });
    let err_handle = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stderr.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_group(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(format!("{} kelamaan (timeout)", cmd.display()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => {
                kill_group(pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("wait {}: {e}", cmd.display()));
            }
        }
    };
    let out = out_handle.join().unwrap_or_default();
    let err = err_handle.join().unwrap_or_default();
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
