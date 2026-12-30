//! Render lirikvid Rust dengan input sintetis yang sama persis dengan
//! harness referensi JS (lihat laporan perbandingan visual). Diabaikan
//! secara default karena butuh file harness di /tmp/lirikvid-ref:
//!   cargo test -p oktz-lyric --test vid_ref -- --ignored --nocapture

use std::path::PathBuf;

use oktz_lyric::scene::vid::{VidLine, render_vid};

#[test]
#[ignore = "butuh harness referensi JS di /tmp/lirikvid-ref"]
fn render_reference_inputs() {
    let dir = PathBuf::from(
        std::env::var("OKTZ_VID_REF_DIR").unwrap_or_else(|_| "/tmp/lirikvid-ref".into()),
    );
    let audio = dir.join("audio.wav");
    let bg = dir.join("bg.png");
    assert!(
        audio.is_file() && bg.is_file(),
        "input harness tidak ada di {dir:?}"
    );
    let out = dir.join("rust.mp4");
    let lyrics = vec![
        VidLine {
            t: 0.5,
            text: "Baris pertama lagu uji".into(),
        },
        VidLine {
            t: 2.5,
            text: "Baris kedua lebih panjang sedikit ya".into(),
        },
        VidLine {
            t: 4.5,
            text: "Baris ketiga penutup lagu".into(),
        },
    ];
    let start = std::time::Instant::now();
    let info = render_vid(
        PathBuf::from("ffmpeg").as_path(),
        &audio,
        Some(&bg),
        &out,
        1280,
        720,
        "Lagu Uji",
        "Artis Uji",
        &lyrics,
        &mut |_| {},
    )
    .expect("render rust");
    println!(
        "rust render {:?} duration={} beats={} drops={} size={}",
        start.elapsed(),
        info.duration,
        info.beats,
        info.drops,
        std::fs::metadata(&out).unwrap().len()
    );
    assert!((info.duration - 8.0).abs() < 0.05);
    assert_eq!(info.beats, 15, "beats harus sama dengan JS");
    assert_eq!(info.drops, 1, "drops harus sama dengan JS");
}
