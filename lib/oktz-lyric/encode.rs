use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use crate::exec::{configure_child, kill_group, run_cmd};

#[derive(Debug, Clone)]
pub struct EncodeConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration: f64,
    pub audio: PathBuf,
    pub start: f64,
    pub out: PathBuf,
    pub max_send_bytes: u64,
}

pub fn target_video_kbps(
    _width: u32,
    _height: u32,
    _fps: u32,
    duration: f64,
    max_bytes: u64,
) -> u32 {
    let budget_bytes = max_bytes.saturating_sub(2 * 1024 * 1024).max(1024 * 1024);
    let dur = duration.max(1.0);
    let by_budget = ((budget_bytes as f64 * 8.0) / dur / 1000.0 * 0.72) as i64;
    let js = ((13.0 * 8.0 * 1024.0) / dur - 180.0) as i64;
    let kbps = by_budget.min(js).clamp(900, 3600);
    kbps as u32
}

pub struct FrameEncoder {
    child: Child,
    /// Thread penulis: render frame berikutnya jalan sementara
    /// frame sebelumnya di-strip alpha (rgb24) + ditulis ke pipe.
    /// Channel terbatas 2 frame; buffer didaur ulang lewat `pool`.
    tx: Option<SyncSender<Vec<u8>>>,
    pool: Receiver<Vec<u8>>,
    writer: Option<std::thread::JoinHandle<Result<(), String>>>,
    stderr: Arc<Mutex<String>>,
    width: u32,
    height: u32,
    out: PathBuf,
    finished: bool,
}

/// Encoder yang dibuang tanpa finish (error tulis frame / panic) tidak
/// boleh meninggalkan ffmpeg hidup: bunuh process group + reap.
impl Drop for FrameEncoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        drop(self.tx.take());
        kill_group(self.child.id());
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl FrameEncoder {
    pub fn spawn(ffmpeg: &Path, cfg: EncodeConfig) -> Result<Self, String> {
        let kbps = target_video_kbps(
            cfg.width,
            cfg.height,
            cfg.fps,
            cfg.duration,
            cfg.max_send_bytes,
        );
        let fade_start = (cfg.duration - 0.6).max(0.0);
        let args: Vec<String> = vec![
            "-v".into(),
            "error".into(),
            "-y".into(),
            "-f".into(),
            "rawvideo".into(),
            "-pix_fmt".into(),
            // rgb24: swscale mengabaikan alpha saat konversi
            // rgba->yuv420p, jadi membuang alpha sebelum pipe
            // tidak mengubah yuv apa pun nilai alpha-nya
            // (terkunci test rgb24_yuv_equivalence di
            // tests/impulse.rs), pipe 25% lebih kecil.
            "rgb24".into(),
            "-s".into(),
            format!("{}x{}", cfg.width, cfg.height),
            "-r".into(),
            cfg.fps.to_string(),
            "-i".into(),
            "-".into(),
            "-ss".into(),
            cfg.start.to_string(),
            "-t".into(),
            cfg.duration.to_string(),
            "-i".into(),
            cfg.audio.to_string_lossy().into_owned(),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "1:a".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-crf".into(),
            "19".into(),
            "-maxrate".into(),
            format!("{kbps}k"),
            "-bufsize".into(),
            format!("{}k", kbps * 2),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "160k".into(),
            "-af".into(),
            format!("afade=t=out:st={fade_start}:d=0.6"),
            "-shortest".into(),
            "-movflags".into(),
            "+faststart".into(),
            cfg.out.to_string_lossy().into_owned(),
        ];
        let mut cmd = Command::new(ffmpeg);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        configure_child(&mut cmd);
        // ETXTBSY sesaat bisa muncul saat biner baru ditulis/diganti
        // (termasuk fake.sh di test paralel); coba lagi sebentar.
        let mut percobaan = 0;
        let mut child = loop {
            match cmd.spawn() {
                Ok(child) => break child,
                Err(e) if e.raw_os_error() == Some(26) && percobaan < 20 => {
                    percobaan += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(format!("spawn ffmpeg: {e}")),
            }
        };
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ffmpeg stdin tidak tersedia".to_string())?;
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(mut pipe) = child.stderr.take() {
            let buf = Arc::clone(&stderr);
            std::thread::spawn(move || {
                use std::io::Read;
                let mut b = [0u8; 1024];
                while let Ok(n) = pipe.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut s) = buf.lock() {
                        s.push_str(&String::from_utf8_lossy(&b[..n]));
                        if s.len() > 4000 {
                            let mut drain = s.len() - 3000;
                            while drain < s.len() && !s.is_char_boundary(drain) {
                                drain += 1;
                            }
                            s.drain(..drain);
                        }
                    }
                }
            });
        }
        let (tx, rx) = sync_channel::<Vec<u8>>(2);
        let (pool_tx, pool) = sync_channel::<Vec<u8>>(3);
        let writer = std::thread::spawn(move || {
            let mut stdin = stdin;
            let mut rgb: Vec<u8> = Vec::new();
            while let Ok(frame) = rx.recv() {
                rgb.clear();
                rgb.reserve(frame.len() / 4 * 3);
                for px in frame.chunks_exact(4) {
                    rgb.extend_from_slice(&px[..3]);
                }
                let _ = pool_tx.try_send(frame);
                stdin
                    .write_all(&rgb)
                    .map_err(|e| format!("tulis frame: {e}"))?;
            }
            Ok(())
        });
        Ok(Self {
            child,
            tx: Some(tx),
            pool,
            writer: Some(writer),
            stderr,
            width: cfg.width,
            height: cfg.height,
            out: cfg.out,
            finished: false,
        })
    }

    pub fn write_frame(&mut self, rgba: &[u8]) -> Result<(), String> {
        let expect = self.width as usize * self.height as usize * 4;
        if rgba.len() != expect {
            return Err(format!("frame size {} != {}", rgba.len(), expect));
        }
        let tx = self
            .tx
            .as_ref()
            .ok_or_else(|| "encoder sudah selesai".to_string())?;
        let mut buf = self.pool.try_recv().unwrap_or_default();
        buf.clear();
        buf.extend_from_slice(rgba);
        tx.send(buf)
            .map_err(|_| "thread penulis encoder berhenti (ffmpeg mati?)".to_string())
    }

    pub fn finish(mut self) -> Result<(), String> {
        drop(self.tx.take());
        if let Some(w) = self.writer.take() {
            match w.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    kill_group(self.child.id());
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    self.finished = true;
                    return Err(e);
                }
                Err(_) => return Err("thread penulis encoder panic".into()),
            }
        }
        let pid = self.child.id();
        let start = std::time::Instant::now();
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if start.elapsed() >= std::time::Duration::from_secs(300) {
                        kill_group(pid);
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        return Err("ffmpeg timeout (300 detik)".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(e) => {
                    kill_group(pid);
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(format!("wait ffmpeg: {e}"));
                }
            }
        };
        self.finished = true;
        kill_group(pid);
        if status.success() {
            Ok(())
        } else {
            let err = self.stderr.lock().map(|s| s.clone()).unwrap_or_default();
            let tail: Vec<&str> = err.lines().rev().take(3).collect();
            Err(format!(
                "ffmpeg: {}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" ")
            ))
        }
    }

    pub fn out_path(&self) -> &Path {
        &self.out
    }
}

pub fn fit_size_fallback(
    ffmpeg: &Path,
    out: &Path,
    duration: f64,
    max_bytes: u64,
) -> Result<(), String> {
    let size = std::fs::metadata(out)
        .map_err(|e| format!("stat out: {e}"))?
        .len();
    if size <= max_bytes {
        return Ok(());
    }
    let mut vbps =
        ((max_bytes.saturating_sub(2 * 1024 * 1024) * 8) as f64 / duration.max(1.0) / 1000.0)
            .max(600.0);
    let mut current = size;
    for _ in 0..4 {
        if current <= max_bytes {
            break;
        }
        let tmp = out.with_extension("fit.mp4");
        let args = vec![
            "-v".into(),
            "error".into(),
            "-y".into(),
            "-i".into(),
            out.to_string_lossy().into_owned(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-b:v".into(),
            format!("{}k", vbps.floor() as u32),
            "-maxrate".into(),
            format!("{}k", (vbps * 1.4).floor() as u32),
            "-bufsize".into(),
            format!("{}k", (vbps * 2.0).floor() as u32),
            "-c:a".into(),
            "copy".into(),
            "-movflags".into(),
            "+faststart".into(),
            tmp.to_string_lossy().into_owned(),
        ];
        run_cmd(ffmpeg, &args, std::time::Duration::from_secs(600), &[])?;
        std::fs::rename(&tmp, out).map_err(|e| format!("rename fit: {e}"))?;
        current = std::fs::metadata(out)
            .map_err(|e| format!("stat fit: {e}"))?
            .len();
        vbps *= 0.7;
    }
    if current > max_bytes {
        return Err(format!("ukuran video {current} melebihi batas {max_bytes}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn budget_kbps_bounds() {
        assert!(target_video_kbps(1280, 720, 30, 60.0, 15 * 1024 * 1024) >= 600);
        assert!(target_video_kbps(1280, 720, 60, 10.0, 15 * 1024 * 1024) <= 3600);
        assert!(target_video_kbps(320, 180, 30, 60.0, 15 * 1024 * 1024) >= 600);
    }

    #[test]
    fn encoder_streams_to_fake_ffmpeg() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-enc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.sh");
        std::fs::write(
            &fake,
            "#!/bin/sh\nfor last; do :; done\ncat > \"$last\"\necho \"$@\" > \"$last.args\"\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let out = dir.join("out.bin");
        let cfg = EncodeConfig {
            width: 8,
            height: 8,
            fps: 2,
            duration: 1.0,
            audio: dir.join("a.mp3"),
            start: 0.0,
            out: out.clone(),
            max_send_bytes: 15 * 1024 * 1024,
        };
        let mut enc = FrameEncoder::spawn(&fake, cfg).unwrap();
        let frame = vec![7u8; 8 * 8 * 4];
        enc.write_frame(&frame).unwrap();
        enc.write_frame(&frame).unwrap();
        enc.finish().unwrap();
        assert_eq!(std::fs::read(&out).unwrap().len(), 2 * 8 * 8 * 3);
        let args = std::fs::read_to_string(out.with_extension("bin.args")).unwrap();
        assert!(args.contains("libx264"));
        assert!(args.contains("rawvideo"));
        // Pix_fmt input/output terkunci: ekuivalensi rgb24<->rgba
        // yang dibuktikan test ignored hanya berlaku untuk pasangan
        // ini (input rgb24, output yuv420p, range default swscale).
        assert!(args.contains("-pix_fmt rgb24"), "{args}");
        assert!(args.contains("-pix_fmt yuv420p"), "{args}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encoder_writer_error_does_not_deadlock() {
        // ffmpeg mati seketika: write_frame/finish harus error
        // bersih, bukan menggantung di channel penuh.
        let dir = std::env::temp_dir().join(format!("oktz-lyric-encerr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.sh");
        std::fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let cfg = EncodeConfig {
            width: 64,
            height: 64,
            fps: 30,
            duration: 1.0,
            audio: dir.join("a.mp3"),
            start: 0.0,
            out: dir.join("out.bin"),
            max_send_bytes: 15 * 1024 * 1024,
        };
        let mut enc = FrameEncoder::spawn(&fake, cfg).unwrap();
        let frame = vec![7u8; 64 * 64 * 4];
        for _ in 0..50 {
            if enc.write_frame(&frame).is_err() {
                break;
            }
        }
        // finish() sendiri wajib error, bukan hanya write_frame:
        // jalur error penulis/status di finish tidak boleh menelan
        // kegagalan ffmpeg jadi Ok.
        assert!(enc.finish().is_err(), "error ffmpeg hilang di finish");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encoder_finish_reports_ffmpeg_failure() {
        // ffmpeg mengonsumsi semua frame lalu gagal di akhir:
        // write_frame sukses semua, jadi satu-satunya jalur error
        // adalah status non-sukses di finish(), termasuk stderr.
        let dir = std::env::temp_dir().join(format!("oktz-lyric-encfin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.sh");
        std::fs::write(
            &fake,
            "#!/bin/sh\ncat > /dev/null\necho boom-encode >&2\nexit 3\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let cfg = EncodeConfig {
            width: 8,
            height: 8,
            fps: 2,
            duration: 1.0,
            audio: dir.join("a.mp3"),
            start: 0.0,
            out: dir.join("out.bin"),
            max_send_bytes: 15 * 1024 * 1024,
        };
        let mut enc = FrameEncoder::spawn(&fake, cfg).unwrap();
        let frame = vec![7u8; 8 * 8 * 4];
        enc.write_frame(&frame).unwrap();
        enc.write_frame(&frame).unwrap();
        let err = enc.finish().expect_err("finish harus error");
        assert!(err.contains("boom-encode"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encoder_drop_kills_ffmpeg_group() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-encdrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.sh");
        let pid_file = dir.join("child.pid");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $! > \"{}\"\ncat > /dev/null\n",
                pid_file.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let cfg = EncodeConfig {
            width: 8,
            height: 8,
            fps: 2,
            duration: 1.0,
            audio: dir.join("a.mp3"),
            start: 0.0,
            out: dir.join("out.bin"),
            max_send_bytes: 15 * 1024 * 1024,
        };
        let enc = FrameEncoder::spawn(&fake, cfg).unwrap();
        for _ in 0..100 {
            if pid_file.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(enc);
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "ffmpeg descendant alive");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
