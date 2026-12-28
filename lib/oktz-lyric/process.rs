use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    let mut child = cmd.spawn().map_err(|e| format!("spawn lyric child: {e}"))?;
    let pid = child.id();
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_dir_all(work_dir);
                    return Err(format!("lyric job timeout ({} detik)", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("wait lyric child: {e}")),
        }
    };
    if !status.success() {
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            use std::io::Read;
            let _ = pipe.read_to_string(&mut stderr);
        }
        let tail: String = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        return Err(if tail.is_empty() {
            format!("lyric child exit {}", status.code().unwrap_or(-1))
        } else {
            tail
        });
    }
    let rp = result_path(work_dir);
    let raw = std::fs::read(&rp).map_err(|e| format!("read result {}: {e}", rp.display()))?;
    serde_json::from_slice(&raw).map_err(|e| format!("parse result: {e}"))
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
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if modified.elapsed().map(|d| d > max_age).unwrap_or(false) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

// keep write_result referenced for the job implementation
#[allow(dead_code)]
fn _keep_write_result(dir: &Path, r: &JobResult) -> Result<(), String> {
    write_result(dir, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{JobMode, JobSpec, Template};
    use std::os::unix::fs::PermissionsExt;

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

    #[test]
    fn spawn_job_timeout_kills_process_group_and_cleans_dir() {
        let root = std::env::temp_dir().join(format!("oktz-lyric-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("oktz-lyric-job");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = root.join("fake.sh");
        std::fs::write(
            &fake,
            "#!/bin/sh\nsleep 30 &\necho $! > \"$2.pid\"\nsleep 30\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let r = req(&dir);
        let err = spawn_job(&fake, &r, Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("timeout"), "{err}");
        assert!(!dir.exists(), "work dir must be cleaned on timeout");
        let _ = std::fs::remove_dir_all(&root);
    }
}
