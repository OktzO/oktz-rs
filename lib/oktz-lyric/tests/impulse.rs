//! Tes offset encode impuls Fase 0: impuls audio di t diketahui +
//! frame putih di t yang sama, lewat `FrameEncoder` produksi persis
//! (argumen tidak disalin di sini). Mengukur offset audio terhadap
//! video di mp4 hasil: start_time kedua stream (ffprobe) + onset
//! impuls hasil decode vs waktu frame putih hasil decode.
//!
//! Ignored karena butuh ffmpeg sistem dan lebih lambat dari suite
//! reguler. Jalankan:
//!   cargo test -p oktz-lyric --test impulse -- --ignored --nocapture
//!
//! Kesimpulan jujur dari pengukuran VM ini: offset audio-vs-video
//! hasil decode ffmpeg < 1 frame (assert < 40 ms; terukur jauh di
//! bawah itu, onset terdeteksi dalam ~1 sampel dari harapan karena
//! ambang 10% puncak pada klik sintetis — angka sub-ms itu artefak
//! metode deteksi, BUKAN konstanta offset produksi yang bisa
//! dikurangkan di Fase 1). Yang dibuktikan tes ini hanya: jalur
//! encode/mux produksi tidak menggeser A/V sebesar >= 1 frame
//! sebagaimana ffmpeg VM men-decode-nya.
//!
//! Keterbatasan: ffmpeg/player VM ini bukan ffmpeg panel dan bukan
//! player WhatsApp; edit list AAC yang dihormati ffmpeg di sini bisa
//! diabaikan player lain (~21 ms @48 kHz). `fit_size_fallback`
//! (re-encode saat >15 MiB) tidak dicakup tes ini.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use oktz_lyric::encode::{EncodeConfig, FrameEncoder};

const FPS: u32 = 30;
const W: u32 = 160;
const H: u32 = 90;
const START: f64 = 0.5; // -ss produksi: impuls sumber 1/2/3 dtk -> output 0.5/1.5/2.5
const DURATION: f64 = 3.0;
const EXPECTED: [f64; 3] = [0.5, 1.5, 2.5];

fn ffmpeg() -> PathBuf {
    std::env::var_os("OKTZ_FFMPEG_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/bin/ffmpeg"))
}

/// WAV PCM16 mono 48 kHz, 4 detik, klik 5 ms (burst 2 kHz) di 1/2/3 dtk.
fn write_impulse_wav(path: &Path) {
    let rate = 48_000usize;
    let n = rate * 4;
    let mut samples = vec![0i16; n];
    for &t in &[1.0f64, 2.0, 3.0] {
        let start = (t * rate as f64) as usize;
        for i in 0..240 {
            let v = (2.0 * std::f64::consts::PI * 2000.0 * i as f64 / rate as f64).sin();
            samples[start + i] = (v * 30000.0) as i16;
        }
    }
    let mut out = Vec::new();
    let data_len = (n * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&(rate as u32).to_le_bytes());
    out.extend_from_slice(&((rate * 2) as u32).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

fn run(cmd: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(cmd).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{} {:?}: {}",
        cmd.display(),
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn measure(label: &str, audio: &Path, dir: &Path) {
    let ff = ffmpeg();
    let out_mp4 = dir.join(format!("out-{label}.mp4"));
    let cfg = EncodeConfig {
        width: W,
        height: H,
        fps: FPS,
        duration: DURATION,
        audio: audio.to_path_buf(),
        start: START,
        out: out_mp4.clone(),
        max_send_bytes: 15 * 1024 * 1024,
    };
    let mut enc = FrameEncoder::spawn(&ff, cfg).unwrap();
    let total = (DURATION * FPS as f64) as usize;
    for f in 0..total {
        let white = EXPECTED.iter().any(|&t| f == (t * FPS as f64) as usize);
        let v = if white { 255 } else { 0 };
        let frame: Vec<u8> = [v, v, v, 255].repeat((W * H) as usize);
        enc.write_frame(&frame).unwrap();
    }
    enc.finish().unwrap();

    // start_time kedua stream
    let ffprobe = ff.with_file_name("ffprobe");
    let probe = run(
        &ffprobe,
        &[
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,start_time,duration",
            "-of",
            "json",
            out_mp4.to_str().unwrap(),
        ],
    );
    let probe: serde_json::Value = serde_json::from_slice(&probe).unwrap();
    eprintln!("[{label}] ffprobe streams: {}", probe["streams"]);
    let start_of = |kind: &str| -> f64 {
        probe["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|st| st["codec_type"] == kind)
            .unwrap_or_else(|| panic!("[{label}] stream {kind} tidak ada"))["start_time"]
            .as_str()
            .unwrap_or_else(|| panic!("[{label}] start_time {kind} bukan string"))
            .parse()
            .unwrap_or_else(|_| panic!("[{label}] start_time {kind} tidak terparse"))
    };
    let (v_start, a_start) = (start_of("video"), start_of("audio"));
    eprintln!("[{label}] start_time video {v_start:.6}s audio {a_start:.6}s");
    assert!(
        v_start.abs() < 0.04 && a_start.abs() < 0.04,
        "[{label}] start_time di luar 40 ms: video {v_start} audio {a_start}"
    );
    assert!(
        (a_start - v_start).abs() < 0.04,
        "[{label}] selisih start_time A/V {} ms >= 40 ms",
        (a_start - v_start) * 1000.0
    );

    // Frame putih hasil decode -> waktu frame (f/fps)
    let raw_video = run(
        &ff,
        &[
            "-v",
            "error",
            "-i",
            out_mp4.to_str().unwrap(),
            "-map",
            "0:v",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-",
        ],
    );
    let frame_len = (W * H) as usize;
    let white_frames: Vec<usize> = raw_video
        .chunks_exact(frame_len)
        .enumerate()
        .filter(|(_, fr)| fr.iter().map(|&b| b as u32).sum::<u32>() / frame_len as u32 > 100)
        .map(|(i, _)| i)
        .collect();
    eprintln!("[{label}] frame putih hasil decode: {white_frames:?}");
    assert_eq!(
        white_frames.len(),
        3,
        "[{label}] frame putih hilang/bergeser"
    );

    // Onset impuls hasil decode: sampel pertama melewati 10% puncak
    // di jendela +-0.3 dtk dari waktu harapan.
    let raw_audio = run(
        &ff,
        &[
            "-v",
            "error",
            "-i",
            out_mp4.to_str().unwrap(),
            "-map",
            "0:a",
            "-ac",
            "1",
            "-ar",
            "48000",
            "-f",
            "f32le",
            "-",
        ],
    );
    let samples: Vec<f32> = raw_audio
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    for (i, &expected) in EXPECTED.iter().enumerate() {
        let lo = ((expected - 0.3) * 48000.0) as usize;
        let hi = (((expected + 0.3) * 48000.0) as usize).min(samples.len());
        let peak = samples[lo..hi]
            .iter()
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);
        assert!(peak > 0.1, "[{label}] impuls {i} tidak ditemukan");
        let onset = (lo..hi).find(|&j| samples[j].abs() > peak * 0.1).unwrap() as f64 / 48000.0;
        let video_t = white_frames[i] as f64 / FPS as f64;
        let offset_ms = (onset - video_t) * 1000.0;
        eprintln!(
            "[{label}] impuls {i}: harapan {expected:.3}s video {video_t:.3}s \
             audio onset {onset:.6}s offset audio-vs-video {offset_ms:+.2} ms"
        );
        assert!(
            offset_ms.abs() < 40.0,
            "[{label}] offset {offset_ms} ms >= 40 ms (~1 frame @30fps)"
        );
    }
}

#[test]
#[ignore = "butuh ffmpeg sistem; jalankan manual dengan --ignored --nocapture"]
fn encode_impulse_offset() {
    let dir = std::env::temp_dir().join(format!("oktz-lyric-impulse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("impulse.wav");
    write_impulse_wav(&wav);
    // Sumber WAV: mengisolasi encode/mux produksi.
    measure("wav", &wav, &dir);
    // Sumber m4a/AAC seperti audio unduhan produksi: priming sumber
    // ikut terukur.
    let m4a = dir.join("impulse.m4a");
    run(
        &ffmpeg(),
        &[
            "-v",
            "error",
            "-y",
            "-i",
            wav.to_str().unwrap(),
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            m4a.to_str().unwrap(),
        ],
    );
    measure("m4a", &m4a, &dir);
    let _ = std::fs::remove_dir_all(&dir);
}

fn run_stdin(cmd: &Path, args: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{} {:?}: {}",
        cmd.display(),
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Ekuivalensi rgb24 Fase 2 terkunci: yuv420p hasil swscale dari
/// frame rgba harus identik byte-per-byte dengan dari frame rgb24
/// yang sama tanpa alpha, untuk warna bervariasi dan alpha
/// bervariasi (termasuk 0 — swscale mengabaikan alpha, jadi
/// ekuivalensi tidak menyandar pada alpha fb yang 255).
/// Pasangan pix_fmt produksi (input rgb24, output yuv420p, range
/// default) dikunci unit test argumen di encode.rs; tes ini
/// mengunci konversinya di ffmpeg sistem. Range/matrix eksplisit
/// tidak diset produksi, jadi tidak diset di sini juga.
#[test]
#[ignore = "butuh ffmpeg sistem; jalankan manual dengan --ignored --nocapture"]
fn rgb24_yuv_equivalence() {
    let (w, h, frames) = (64usize, 48usize, 3usize);
    // LCG deterministik: byte warna+alpha bervariasi penuh.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u8
    };
    let rgba: Vec<u8> = (0..w * h * frames * 4).map(|_| next()).collect();
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect();
    let size = format!("{w}x{h}");
    let convert = |pix_fmt: &str, input: &[u8]| {
        run_stdin(
            &ffmpeg(),
            &[
                "-v", "error", "-f", "rawvideo", "-pix_fmt", pix_fmt, "-s", &size, "-r", "30",
                "-i", "-", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-",
            ],
            input,
        )
    };
    let yuv_rgba = convert("rgba", &rgba);
    let yuv_rgb = convert("rgb24", &rgb);
    assert_eq!(yuv_rgba.len(), w * h * 3 / 2 * frames);
    assert_eq!(
        yuv_rgba, yuv_rgb,
        "yuv420p dari rgba != rgb24: ekuivalensi Fase 2 gugur"
    );
    eprintln!(
        "rgb24 ekuivalen: {} byte yuv420p identik untuk {frames} frame {size}",
        yuv_rgb.len()
    );
}
