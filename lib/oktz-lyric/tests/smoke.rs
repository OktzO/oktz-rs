use std::path::PathBuf;

use image::{Rgba, RgbaImage};
use oktz_lyric::job::{JobMode, JobRequest, JobSpec, ProbeData, Template, probe_path};
use oktz_lyric::pipeline::{PipelineConfig, run_probe, run_render};
use oktz_lyric::song::{Lyrics, ResolvedSong};
use oktz_lyric::types::{AlignedLine, Alignment};

fn fake_ffmpeg(dir: &std::path::Path) -> PathBuf {
    let p = dir.join("fake-ffmpeg.sh");
    std::fs::write(
        &p,
        "#!/bin/sh\ncase \"$*\" in\n  *f32le*) head -c 88200 /dev/zero ;;\n  *) for last; do :; done; cat > \"$last\" ;;\nesac\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(&p).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&p, perms).unwrap();
    p
}

#[test]
fn probe_and_render_smoke_offline() {
    let root = std::env::temp_dir().join(format!("oktz-lyric-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let ff = fake_ffmpeg(&root);
    let cfg = PipelineConfig {
        ffmpeg: ff,
        yt_dlp: root.join("no-yt"),
        gallery_dl: root.join("no-gallery"),
        python: root.join("no-python"),
        max_send_bytes: 15 * 1024 * 1024,
    };

    let lrc = Lyrics {
        title: "Test Song".into(),
        artist: "Artist".into(),
        duration: Some(2.0),
        lines: vec![oktz_lyric::input::LrcLine {
            time: 0.0,
            text: "hello world".into(),
        }],
    };
    let song = ResolvedSong {
        url: "https://example.invalid/audio".into(),
        title: "Test Song".into(),
        lyr: Some(lrc),
    };
    std::fs::write(work.join("song.json"), serde_json::to_vec(&song).unwrap()).unwrap();
    std::fs::write(work.join("audio.m4a"), b"fake audio").unwrap();

    let spec = JobSpec {
        template: Template::Anime,
        song: "song".into(),
        theme: "custom".into(),
        start: 0.0,
        end: 2.0,
        width: 160,
        height: 90,
        fps: 10,
        offset: 0.0,
        seed: 5,
        custom: true,
        work_dir: work.clone(),
        vid: None,
    };

    let probe = ProbeData {
        song_title: "Test Song".into(),
        lyric_title: Some("Test Song".into()),
        artist: Some("Artist".into()),
        alignment: Alignment {
            lang: Some("en".into()),
            lines: vec![AlignedLine {
                text: "hello world".into(),
                chars: (0..11)
                    .map(|i| [i as f64 * 0.1, i as f64 * 0.1 + 0.1])
                    .collect(),
                ..Default::default()
            }],
        },
        words: vec![],
        captions: vec![],
        sync_ok: Some(1.0),
        need_images: 1,
        duration: 2.0,
        beats: vec![],
    };
    std::fs::write(probe_path(&work), serde_json::to_vec(&probe).unwrap()).unwrap();

    let imgs: Vec<PathBuf> = (0..2)
        .map(|i| {
            let p = root.join(format!("img{i}.png"));
            RgbaImage::from_pixel(64, 64, Rgba([40 + i as u8 * 80, 120, 160, 255]))
                .save(&p)
                .unwrap();
            p
        })
        .collect();
    let req = JobRequest {
        mode: JobMode::Render,
        spec: spec.clone(),
        images: imgs,
    };
    let res = run_render(&spec, &req, &cfg).unwrap();
    let out = res.output.unwrap();
    assert!(out.exists());
    assert!(std::fs::metadata(&out).unwrap().len() > 0);
    assert_eq!(res.source, "Custom");
    assert!(res.duration > 0.0);

    // Probe path with an LRC: no audio/alignment needed for Am.
    let probe_spec = JobSpec {
        template: Template::Am,
        theme: "t".into(),
        ..spec.clone()
    };
    let pd = run_probe(&probe_spec, &cfg).unwrap();
    assert!(pd.need_images >= 1);
    assert!(std::fs::metadata(probe_path(&work)).unwrap().len() > 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn out_of_range_lrc_fails_cleanly() {
    use oktz_lyric::pipeline::PipelineConfig;
    let root = std::env::temp_dir().join(format!("oktz-lyric-lrc-range-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let lrc = Lyrics {
        title: "T".into(),
        artist: "A".into(),
        duration: Some(200.0),
        lines: vec![oktz_lyric::input::LrcLine {
            time: 150.0,
            text: "late".into(),
        }],
    };
    let song = ResolvedSong {
        url: "https://example.invalid".into(),
        title: "T".into(),
        lyr: Some(lrc),
    };
    std::fs::write(root.join("song.json"), serde_json::to_vec(&song).unwrap()).unwrap();
    std::fs::write(root.join("audio.m4a"), b"fake").unwrap();
    let spec = JobSpec {
        template: Template::Anime,
        song: "s".into(),
        theme: "t".into(),
        start: 0.0,
        end: 2.0,
        width: 160,
        height: 90,
        fps: 10,
        offset: 0.0,
        seed: 1,
        custom: true,
        work_dir: root.clone(),
        vid: None,
    };
    let req = JobRequest {
        mode: JobMode::Render,
        spec: spec.clone(),
        images: vec![],
    };
    let cfg = PipelineConfig {
        ffmpeg: root.join("ff"),
        yt_dlp: root.join("yt"),
        gallery_dl: root.join("gd"),
        python: root.join("py"),
        max_send_bytes: 1024,
    };
    let err = run_render(&spec, &req, &cfg).unwrap_err();
    assert!(err.contains("Tidak ada lirik"), "{err}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn tk_render_smoke_offline_no_images() {
    let root = std::env::temp_dir().join(format!("oktz-lyric-tk-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let ff = fake_ffmpeg(&root);
    let cfg = PipelineConfig {
        ffmpeg: ff,
        yt_dlp: root.join("no-yt"),
        gallery_dl: root.join("no-gallery"),
        python: root.join("no-python"),
        max_send_bytes: 15 * 1024 * 1024,
    };
    let lrc = Lyrics {
        title: "Midnight".into(),
        artist: "Artist".into(),
        duration: Some(2.0),
        lines: vec![oktz_lyric::input::LrcLine {
            time: 0.0,
            text: "midnight run".into(),
        }],
    };
    let song = ResolvedSong {
        url: "https://example.invalid/audio".into(),
        title: "Midnight - Artist".into(),
        lyr: Some(lrc),
    };
    std::fs::write(work.join("song.json"), serde_json::to_vec(&song).unwrap()).unwrap();
    std::fs::write(work.join("audio.m4a"), b"fake audio").unwrap();
    let probe = ProbeData {
        song_title: "Midnight - Artist".into(),
        lyric_title: Some("Midnight".into()),
        artist: Some("Artist".into()),
        alignment: Alignment {
            lang: Some("en".into()),
            lines: vec![AlignedLine {
                text: "midnight run".into(),
                chars: (0..11)
                    .map(|i| [i as f64 * 0.15, i as f64 * 0.15 + 0.15])
                    .collect(),
                ..Default::default()
            }],
        },
        words: vec![],
        captions: vec![],
        sync_ok: Some(1.0),
        need_images: 0,
        duration: 2.0,
        beats: vec![],
    };
    std::fs::write(probe_path(&work), serde_json::to_vec(&probe).unwrap()).unwrap();
    let spec = JobSpec {
        template: Template::Tk,
        song: "midnight".into(),
        theme: String::new(),
        start: 0.0,
        end: 2.0,
        width: 320,
        height: 180,
        fps: 10,
        offset: 0.0,
        seed: 7,
        custom: false,
        work_dir: work.clone(),
        vid: None,
    };
    let req = JobRequest {
        mode: JobMode::Render,
        spec: spec.clone(),
        images: vec![],
    };
    let res = run_render(&spec, &req, &cfg).unwrap();
    assert!(res.output.unwrap().exists());
    // caption lyrictk memakai judul lagu penuh, tanpa tema
    assert_eq!(res.title, "Midnight - Artist");
    assert_eq!(res.theme, "");
    assert_eq!(res.source, "");
    let _ = std::fs::remove_dir_all(&root);
}
