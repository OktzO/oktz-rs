use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::exec::{configure_child, kill_group};
use crate::job::{JobRequest, JobResult, request_path, result_path, write_result};

pub fn spawn_job(exe: &Path, request: &JobRequest, timeout: Duration) -> Result<JobResult, String> {
    let work_dir = &request.spec.work_dir;
    std::fs::create_dir_all(work_dir).map_err(|e| format!("create work dir: {e}"))?;
    let req_path = request_path(work_dir);
    let data = serde_json::to_vec(request).map_err(|e| format!("serialize request: {e}"))?;
    std::fs::write(&req_path, data).map_err(|e| format!("write request: {e}"))?;

    let mut cmd = Command::new(exe);
    cmd.arg("__lyric-job").arg(&req_path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure_child(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("spawn lyric child: {e}"))?;
    let pid = child.id();
    let stderr = Arc::new(Mutex::new(String::new()));
    if let Some(mut pipe) = child.stderr.take() {
        let buf = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut b = [0u8; 2048];
            while let Ok(n) = pipe.read(&mut b) {
                if n == 0 {
                    break;
                }
                if let Ok(mut s) = buf.lock() {
                    s.push_str(&String::from_utf8_lossy(&b[..n]));
                    if s.len() > 4000 {
                        let drain = s.len() - 3000;
                        s.drain(..drain);
                    }
                }
            }
        });
    }
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_group(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_dir_all(work_dir);
                    return Err(format!("lyric job timeout ({} detik)", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                kill_group(pid);
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(work_dir);
                return Err(format!("wait lyric child: {e}"));
            }
        }
    };
    if !status.success() {
        kill_group(pid);
        let stderr = stderr.lock().map(|s| s.clone()).unwrap_or_default();
        let tail: String = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        let _ = std::fs::remove_dir_all(work_dir);
        return Err(if tail.is_empty() {
            format!("lyric child exit {}", status.code().unwrap_or(-1))
        } else {
            tail
        });
    }
    let rp = result_path(work_dir);
    let raw = match std::fs::read(&rp) {
        Ok(raw) => raw,
        Err(e) => {
            let _ = std::fs::remove_dir_all(work_dir);
            return Err(format!("read result {}: {e}", rp.display()));
        }
    };
    match serde_json::from_slice(&raw) {
        Ok(r) => Ok(r),
        Err(e) => {
            let _ = std::fs::remove_dir_all(work_dir);
            Err(format!("parse result: {e}"))
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    unsafe {
        return libc::kill(pid as i32, 0) == 0;
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

pub fn sweep_stale_job_dirs(root: &Path, max_age: Duration) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("oktz-lyric-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let age = modified.elapsed().unwrap_or_default();
        let pid = name
            .trim_start_matches("oktz-lyric-")
            .split('-')
            .next()
            .and_then(|s| s.parse::<u32>().ok());
        let stale = age > max_age
            || (pid.map(|p| !pid_alive(p)).unwrap_or(false) && age > Duration::from_secs(300));
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

#[allow(dead_code)]
fn _keep_write_result(dir: &Path, r: &JobResult) -> Result<(), String> {
    write_result(dir, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{JobMode, JobSpec, Template};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn req(work_dir: &Path) -> JobRequest {
        JobRequest {
            mode: JobMode::Render,
            spec: JobSpec {
                template: Template::Anime,
                song: "x".into(),
                theme: "y".into(),
                start: 0.0,
                end: 5.0,
                width: 160,
                height: 90,
                fps: 30,
                offset: 0.0,
                seed: 1,
                custom: false,
                work_dir: work_dir.to_path_buf(),
            },
            images: vec![],
        }
    }

    fn fake_script(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).unwrap();
    }

    #[test]
    fn spawn_job_timeout_kills_process_group_and_cleans_dir() {
        let root = std::env::temp_dir().join(format!("oktz-lyric-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("oktz-lyric-job");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = root.join("fake.sh");
        fake_script(
            &fake,
            "#!/bin/sh\nsleep 30 &\necho $! > \"$2.pid\"\nsleep 30\n",
        );
        let r = req(&dir);
        let err = spawn_job(&fake, &r, Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("timeout"), "{err}");
        assert!(!dir.exists(), "work dir must be cleaned on timeout");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn spawn_job_nonzero_kills_descendants_and_cleans_dir() {
        let root = std::env::temp_dir().join(format!("oktz-lyric-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("oktz-lyric-job");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = root.join("fail.sh");
        let pid_file = root.join("child.pid");
        let script = format!(
            "#!/bin/sh\nsleep 30 &\necho $! > \"{}\"\nexit 3\n",
            pid_file.display()
        );
        fake_script(&fake, &script);
        let r = req(&dir);
        let err = spawn_job(&fake, &r, Duration::from_secs(2)).unwrap_err();
        assert!(err.contains("exit 3"), "{err}");
        assert!(!dir.exists());
        let txt = std::fs::read_to_string(&pid_file).expect("pid file");
        let pid = txt.trim().parse::<i32>().expect("pid");
        std::thread::sleep(Duration::from_millis(100));
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "descendant still alive");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parent_death_kills_child() {
        let helper = std::env::var("OKTZ_LYRIC_PDEATH_HELPER").ok().as_deref() == Some("1");
        if helper {
            let root = std::env::var("OKTZ_LYRIC_PDEATH_DIR").unwrap();
            let root = PathBuf::from(root);
            let dir = root.join("oktz-lyric-helper");
            std::fs::create_dir_all(&dir).unwrap();
            let fake = root.join("sleep.sh");
            fake_script(&fake, "#!/bin/sh\necho $$ > \"$2.pid\"\nsleep 30\n");
            let r = req(&dir);
            let _ = spawn_job(&fake, &r, Duration::from_secs(60));
            return;
        }
        let root = std::env::temp_dir().join(format!("oktz-lyric-pdeath-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(exe)
            .args([
                "--exact",
                "process::tests::parent_death_kills_child",
                "--nocapture",
            ])
            .env("OKTZ_LYRIC_PDEATH_HELPER", "1")
            .env("OKTZ_LYRIC_PDEATH_DIR", &root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid_file = root.join("oktz-lyric-helper/request.json.pid");
        let mut pid = 0i32;
        for _ in 0..200 {
            if let Ok(txt) = std::fs::read_to_string(&pid_file) {
                if let Ok(p) = txt.trim().parse::<i32>() {
                    pid = p;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(pid > 0, "helper child pid not recorded");
        let _ = child.kill();
        let _ = child.wait();
        let mut dead = false;
        for _ in 0..100 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                dead = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(dead, "PDEATHSIG child still alive");
        let _ = std::fs::remove_dir_all(&root);
    }
}
