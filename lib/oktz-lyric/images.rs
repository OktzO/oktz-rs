use std::path::{Path, PathBuf};
use std::time::Duration;

use image::{RgbaImage, imageops::FilterType};

use oktz_plugin_api::{HttpCall, HttpGet, UreqHttp};

use crate::exec::run_cmd;
use crate::text::norm_text;

#[derive(Debug, Clone)]
pub struct ImageSet {
    pub source: String,
    pub prepared: Vec<PreparedImage>,
}

#[derive(Debug, Clone)]
pub struct PreparedImage {
    pub image: RgbaImage,
    /// Pixmap premultiplied tiny-skia, dibangun sekali lalu dipakai
    /// ulang tiap draw_image_cover per frame (Fase 2). Rc supaya
    /// clone PreparedImage berbagi cache yang sama.
    pub pixmap: std::rc::Rc<std::cell::OnceCell<Option<tiny_skia::Pixmap>>>,
}

impl PreparedImage {
    pub fn new(image: RgbaImage) -> Self {
        Self {
            image,
            pixmap: std::rc::Rc::new(std::cell::OnceCell::new()),
        }
    }
}

pub fn slug(s: &str) -> String {
    let n = norm_text(s).replace(' ', "-");
    let cut: String = n.chars().take(60).collect();
    if cut.is_empty() { "anime".into() } else { cut }
}

fn list_images(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                if matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "webp"
                ) {
                    out.push(p);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

pub fn prepare_image(path: &Path, max_side: u32) -> Result<PreparedImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("baca gambar {}: {e}", path.display()))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("decode gambar {}: {e}", path.display()))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let big = w.max(h);
    if big <= max_side || max_side == 0 {
        return Ok(PreparedImage::new(rgba));
    }
    let scale = max_side as f32 / big as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    // Premultiply alpha sebelum resize (perilaku fast_image_resize dulu):
    // tanpa ini RGB piksel transparan bocor jadi halo di tepi alpha.
    let mut premul = rgba;
    for px in premul.pixels_mut() {
        let a = px[3] as u32;
        if a < 255 {
            for c in &mut px.0[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    let mut out = image::imageops::resize(&premul, nw, nh, FilterType::Lanczos3);
    for px in out.pixels_mut() {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px.0[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        } else if a == 0 {
            px.0[..3].fill(0);
        }
    }
    Ok(PreparedImage::new(out))
}

pub fn list_custom_images(paths: &[PathBuf]) -> Result<Vec<PreparedImage>, String> {
    let mut out = Vec::new();
    for p in paths {
        out.push(prepare_image(p, 1600)?);
    }
    Ok(out)
}

fn fit_key(img: &RgbaImage, width: u32, height: u32) -> f32 {
    let ar = img.width() as f32 / img.height().max(1) as f32;
    let target = width as f32 / height.max(1) as f32;
    (ar / target).ln().abs()
}

pub fn load_prepared_from_files(
    files: &[PathBuf],
    width: u32,
    height: u32,
    limit: usize,
    keep_order: bool,
) -> Vec<PreparedImage> {
    let mut out: Vec<(f32, PreparedImage)> = Vec::new();
    for p in files.iter().take(40) {
        if out.len() >= limit {
            break;
        }
        if let Ok(img) = prepare_image(p, 1600) {
            if img.image.width().max(img.image.height()) >= 500 {
                out.push((fit_key(&img.image, width, height), img));
            }
        }
    }
    if !keep_order {
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    out.into_iter().map(|(_, i)| i).collect()
}

fn finish_set(prepared: Vec<PreparedImage>, source: &str) -> ImageSet {
    // Dulu gambar ditulis ulang jadi PNG ke work dir, tapi tidak
    // ada yang membacanya di jalur render (pipeline memakai
    // `prepared` di RAM) — IO sia-sia, dihapus Fase 2.
    ImageSet {
        source: source.to_string(),
        prepared,
    }
}

fn pinterest_api_images(theme: &str, orientation: &str, dir: &Path) -> Vec<PathBuf> {
    let http = UreqHttp::new();
    let Ok(urls) = oktz_scraper::rinn::pinterest(&http, &format!("{theme} {orientation}"), 10)
    else {
        return Vec::new();
    };
    let mut saved = Vec::new();
    for (i, url) in urls.into_iter().take(6).enumerate() {
        let url = url.replace("/originals/", "/736x/");
        let Ok(res) = http.call(
            &HttpCall::get(url)
                .header("referer", "https://www.pinterest.com/")
                .with_timeout(20_000),
        ) else {
            continue;
        };
        if !(200..300).contains(&res.status) || res.body.bytes().len() < 1000 {
            continue;
        }
        let p = dir.join(format!("pinapi-{i}.jpg"));
        if std::fs::write(&p, res.body.bytes()).is_ok() {
            saved.push(p);
        }
    }
    saved
}

pub fn resolve_theme_images(
    theme: &str,
    width: u32,
    height: u32,
    dir: &Path,
    agent: &ureq::Agent,
    gallery_dl: &Path,
    assets_root: &Path,
) -> Result<ImageSet, String> {
    let local_dir = assets_root.join("assets").join("anime").join(slug(theme));
    let local = load_prepared_from_files(&list_images(&local_dir), width, height, 12, false);
    if local.len() >= 4 {
        return Ok(finish_set(local, "folder sendiri"));
    }
    let pin = dir.join("pin");
    let _ = std::fs::create_dir_all(&pin);
    let orientation = if width > height {
        "scenery wallpaper"
    } else {
        "wallpaper"
    };
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &format!("{theme} {orientation}"))
        .finish();
    let url = format!("https://www.pinterest.com/search/pins/?{q}");
    let mut args: Vec<String> = vec![
        "-q".into(),
        "--range".into(),
        "1-30".into(),
        "-D".into(),
        pin.to_string_lossy().into_owned(),
    ];
    if let Ok(c) = std::env::var("PINTEREST_COOKIES") {
        if Path::new(&c).is_file() {
            args.push("--cookies".into());
            args.push(c);
        }
    }
    args.extend([
        "--filter".into(),
        "extension in ('jpg','jpeg','png','webp')".into(),
        url,
    ]);
    let _ = run_cmd(gallery_dl, &args, Duration::from_secs(120), &[]);
    let mut files = list_images(&pin);
    files.extend(list_images(&local_dir));
    let mut prepared = load_prepared_from_files(&files, width, height, 12, false);
    if prepared.len() < 3 {
        let extra_files = pinterest_api_images(theme, orientation, dir);
        let extra = load_prepared_from_files(&extra_files, width, height, 12, false);
        prepared.extend(extra);
    }
    if prepared.len() >= 3 {
        return Ok(finish_set(prepared, "Pinterest"));
    }
    // Jikan fallback
    if let Ok(hit) = jikan_first(agent, theme) {
        let pics = jikan_pictures(agent, &hit.0).unwrap_or_default();
        let mut saved = Vec::new();
        for (i, u) in pics.into_iter().take(12).enumerate() {
            if let Ok(resp) = get_bytes(agent, &u) {
                let p = dir.join(format!("mal{i}.jpg"));
                if std::fs::write(&p, resp).is_ok() {
                    saved.push(p);
                }
            }
        }
        let prepared = load_prepared_from_files(&saved, width, height, 12, false);
        if !prepared.is_empty() {
            return Ok(finish_set(prepared, "Pinterest/MyAnimeList"));
        }
    }
    if !prepared.is_empty() {
        return Ok(finish_set(prepared, "Pinterest/MyAnimeList"));
    }
    Err(format!(
        "Gambar \"{theme}\" tidak ketemu. Isi folder assets/anime/{}/",
        slug(theme)
    ))
}

fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut res = agent.get(url).call().map_err(|e| e.to_string())?;
    res.body_mut().read_to_string().map_err(|e| e.to_string())
}

fn get_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut res = agent.get(url).call().map_err(|e| e.to_string())?;
    res.body_mut()
        .with_config()
        .limit(25 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

fn jikan_first(agent: &ureq::Agent, theme: &str) -> Result<(i64, String), String> {
    let url = format!(
        "https://api.jikan.moe/v4/anime?q={}&limit=1&sfw=true",
        url::form_urlencoded::byte_serialize(theme.as_bytes()).collect::<String>()
    );
    let text = get_text(agent, &url)?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let hit = v.get("data").and_then(|d| d.get(0)).ok_or("jikan no hit")?;
    let id = hit
        .get("mal_id")
        .and_then(|v| v.as_i64())
        .ok_or("jikan no id")?;
    let title = hit
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok((id, title))
}

fn jikan_pictures(agent: &ureq::Agent, id: &i64) -> Result<Vec<String>, String> {
    let url = format!("https://api.jikan.moe/v4/anime/{id}/pictures");
    let text = get_text(agent, &url)?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(v.get("data")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    p.get("jpg")
                        .and_then(|j| j.get("large_image_url"))
                        .and_then(|u| u.as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn temp_img(path: &Path, w: u32, h: u32) {
        let mut img = RgbaImage::from_pixel(w, h, Rgba([10, 20, 30, 255]));
        img.put_pixel(0, 0, Rgba([1, 2, 3, 255]));
        img.save(path).unwrap();
    }

    #[test]
    fn prepare_image_resizes_and_preserves() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-img-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("a.png");
        temp_img(&p, 3200, 1600);
        let out = prepare_image(&p, 1600).unwrap();
        assert_eq!(out.image.width(), 1600);
        assert_eq!(out.image.height(), 800);
        assert!(prepare_image(&dir.join("missing.png"), 1600).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slug_and_local_folder() {
        assert_eq!(slug("Hello World!"), "hello-world");
        let base = std::env::temp_dir().join(format!("oktz-lyric-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let folder = base.join("assets/anime/test-theme");
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..4 {
            let mut img = RgbaImage::from_pixel(800, 800, Rgba([i as u8, 0, 0, 255]));
            img.put_pixel(0, 0, Rgba([1, 2, 3, 255]));
            img.save(folder.join(format!("{i}.png"))).unwrap();
        }
        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let agent = crate::song::http_agent(Duration::from_secs(2));
        let set = resolve_theme_images(
            "Test Theme",
            1280,
            720,
            &work,
            &agent,
            Path::new("/bin/false"),
            &base,
        )
        .unwrap();
        assert_eq!(set.source, "folder sendiri");
        assert!(set.prepared.len() >= 4);
        let _ = std::fs::remove_dir_all(&base);
    }
}
