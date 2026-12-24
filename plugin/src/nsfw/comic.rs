use oktz_plugin_api::kartu::{Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply};

use super::api;
use super::pdf;
use super::safety::aman;
use super::web;

pub(crate) const BATAS_CARD: usize = 5;
pub(crate) const BATAS_BACA: usize = 50;

#[derive(Clone, Debug, Default)]
pub(crate) struct Hasil {
    pub id: String,
    pub title: String,
    pub url: String,
    pub cover: Option<String>,
    pub desc: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ChapterItem {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Detail {
    pub title: String,
    pub synopsis: String,
    pub cover: Option<String>,
    pub url: String,
    pub chapters: Vec<ChapterItem>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ChapterData {
    pub title: String,
    pub images: Vec<String>,
    pub next: Option<String>,
    pub prev: Option<String>,
    pub manga_url: Option<String>,
    pub manga_title: Option<String>,
}

pub(crate) fn url_gambar(url: &str) -> Option<String> {
    let u = url.trim().replace("&amp;", "&");
    if u.starts_with("https://") {
        return super::web::url_publik(&u).then_some(u);
    }
    if let Some(sisa) = u.strip_prefix("http://") {
        let naik = format!("https://{sisa}");
        return super::web::url_publik(&naik).then_some(naik);
    }
    None
}

fn media_cover(url: Option<&str>) -> MediaSource {
    url.and_then(url_gambar)
        .map(MediaSource::url)
        .unwrap_or_else(api::gambar_placeholder)
}

fn kartu_cari(h: &Hasil, idx: usize, total: usize, prefix: &str, cmd: &str, brand: &str) -> Kartu {
    let header = KartuHeader::baru()
        .judul(format!("🔞 Hasil {} dari {total}", idx + 1))
        .subjudul(brand)
        .media(media_cover(h.cover.as_deref()));
    let mut body = format!("📚 *{}*", h.title);
    if !h.desc.is_empty() {
        body.push_str(&format!("\n🏷️ {}", h.desc));
    }
    body.push_str(&format!(
        "\n🔗 {}\n\n👆 Geser untuk lihat hasil lainnya",
        h.url
    ));
    Kartu::baru(body)
        .header(header)
        .footer(format!("{brand} • pilih tombol detail 📖"))
        .tombol(Tombol::balas_cepat(
            "📖 Lihat Detail",
            format!("{prefix}{cmd} {}", h.id),
        ))
}

pub(crate) fn balas_cari(ctx: &Ctx, hasil: &[Hasil], label: &str, brand: &str, cmd: &str) -> Reply {
    let mut bersih = Vec::new();
    for h in hasil {
        if h.title.trim().is_empty() || !aman(&format!("{} {}", h.title, h.desc)) {
            continue;
        }
        bersih.push(h.clone());
        if bersih.len() >= BATAS_CARD {
            break;
        }
    }
    if bersih.is_empty() {
        return Reply::text(format!("⚠️ Tidak ada hasil untuk *{label}*.")).with_reaction("❌");
    }
    let mut fallback = format!("🔞 *{brand}* 🔎\n🔍 Query: *{label}*\n");
    for (i, h) in bersih.iter().enumerate() {
        fallback.push_str(&format!(
            "\n{}. 📚 *{}*\n   🔗 {}\n   🆔 `{prefix}{cmd} {id}`",
            i + 1,
            h.title,
            h.url,
            prefix = ctx.prefix,
            cmd = cmd,
            id = h.id
        ));
    }
    let mut reply = Reply::interactive(format!(
        "🔞 *{brand}* 🔎\n🔍 Query: *{label}*\n\n👉 Geser kartu untuk melihat {} hasil teratas.",
        bersih.len()
    ))
    .with_footer(format!("{brand} • 🌐 pilih detail lewat tombol"))
    .with_fallback_teks(fallback);
    for (i, h) in bersih.iter().enumerate() {
        reply = reply.with_card(kartu_cari(h, i, bersih.len(), &ctx.prefix, cmd, brand));
    }
    reply.with_reaction("✅")
}

pub(crate) fn balas_detail(ctx: &Ctx, d: &Detail, brand: &str, cmd: &str, referer: &str) -> Reply {
    if d.title.trim().is_empty() || !aman(&format!("{} {}", d.title, d.synopsis)) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let mut body = format!("🔞 *{}*\n", d.title);
    if !d.synopsis.is_empty() {
        let ringkas: String = d.synopsis.chars().take(600).collect();
        body.push_str(&format!("\n📖 *Sinopsis:*\n{ringkas}\n"));
    }
    body.push_str(&format!(
        "\n📚 *Chapter:* {}\n🔗 {}",
        d.chapters.len(),
        d.url
    ));
    let header = KartuHeader::baru()
        .judul(format!("🔞 {brand}"))
        .subjudul("Pilih chapter lewat menu")
        .media(media_cover(d.cover.as_deref()));
    let mut kartu = Kartu::baru(body)
        .header(header)
        .footer(format!("{brand} • baca atau PDF chapter"))
        .tombol(Tombol::buka_url(
            format!("🌐 Buka di {brand}"),
            d.url.clone(),
        ));
    if !d.chapters.is_empty() {
        let mut bagian = Bagian::baru("Pilih chapter");
        for c in d.chapters.iter().take(10) {
            if c.url.trim().is_empty() {
                continue;
            }
            let judul = if c.title.trim().is_empty() {
                "Chapter".to_string()
            } else {
                c.title.chars().take(60).collect()
            };
            bagian = bagian.baris(
                Baris::baru(
                    format!("📖 {judul}"),
                    format!("{}{} baca {}", ctx.prefix, cmd, c.url),
                )
                .description("Baca gambar"),
            );
        }
        if !bagian.rows.is_empty() {
            let menu = Daftar::baru("📖 Chapter").bagian(bagian).icon("DEFAULT");
            kartu = kartu.tombol(Tombol::pilih(&menu));
        }
    }
    let _ = referer;
    Reply::Interactive {
        kartu: Box::new(kartu),
    }
    .with_reaction("✅")
}

pub(crate) fn balas_baca(
    ctx: &Ctx,
    data: &ChapterData,
    brand: &str,
    cmd: &str,
    referer: &str,
) -> Reply {
    if data.title.trim().is_empty() || !aman(&data.title) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let gambar: Vec<String> = data.images.iter().filter_map(|u| url_gambar(u)).collect();
    if gambar.is_empty() {
        return Reply::text("❌ Chapter tanpa gambar.").with_reaction("❌");
    }
    let total = gambar.len();
    let kirim = total.min(BATAS_BACA);
    let mut pesan = Vec::new();
    for (i, url) in gambar.iter().take(kirim).enumerate() {
        pesan.push(Reply::image(
            MediaSource::url(url.clone()),
            format!("📄 {}/{total} — {}", i + 1, data.title),
        ));
    }
    let mut info = format!("✅ Selesai *{}*\n📄 {kirim}/{total} halaman", data.title);
    if let Some(next) = data.next.as_deref() {
        info.push_str(&format!("\n▶️ `{}{} baca {next}`", ctx.prefix, cmd));
    }
    if let Some(prev) = data.prev.as_deref() {
        info.push_str(&format!("\n◀️ `{}{} baca {prev}`", ctx.prefix, cmd));
    }
    if let Some(id) = data.manga_url.as_deref() {
        info.push_str(&format!("\n📚 `{}{} {id}`", ctx.prefix, cmd));
    }
    let mut tombol = Vec::new();
    if let Some(next) = data
        .next
        .as_deref()
        .and_then(url_gambar)
        .or_else(|| data.next.clone())
    {
        tombol.push(Tombol::balas_cepat(
            "▶️ Lanjut",
            format!("{}{} baca {next}", ctx.prefix, cmd),
        ));
    }
    if let Some(prev) = data.prev.clone() {
        tombol.push(Tombol::balas_cepat(
            "◀️ Prev",
            format!("{}{} baca {prev}", ctx.prefix, cmd),
        ));
    }
    if !tombol.is_empty() {
        let mut kartu = Reply::interactive(info.clone())
            .with_footer(format!("{brand} • navigasi chapter"))
            .with_fallback_teks(info);
        for t in tombol {
            kartu = kartu.with_button(t);
        }
        pesan.push(kartu);
    } else {
        pesan.push(Reply::text(info));
    }
    let _ = referer;
    Reply::sequence(pesan).with_reaction("✅")
}

pub(crate) fn nama_file_aman(judul: &str) -> String {
    let bersih: String = judul
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let nama = bersih.trim().replace(' ', "_");
    let nama: String = nama.chars().take(50).collect();
    if nama.is_empty() {
        "chapter".to_string()
    } else {
        nama
    }
}

pub(crate) fn balas_pdf(
    ctx: &Ctx,
    title: &str,
    images: &[String],
    referer: &str,
    brand: &str,
    max_pages: usize,
) -> Reply {
    if title.trim().is_empty() || !aman(title) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let urls: Vec<String> = images
        .iter()
        .map(|u| u.trim().replace("&amp;", "&"))
        .filter(|u| (u.starts_with("https://") || u.starts_with("http://")) && web::url_publik(u))
        .take(max_pages)
        .collect();
    if urls.is_empty() {
        return Reply::text("❌ Tidak ada gambar untuk PDF.").with_reaction("❌");
    }
    const BATAS_RAW_PDF: usize = 120 * 1024 * 1024;
    let mut bytes = Vec::with_capacity(urls.len());
    let mut total = 0usize;
    for url in &urls {
        let hasil = if let Some(sisa) = url.strip_prefix("http://") {
            let https = format!("https://{sisa}");
            web::bytes_url(ctx.http.as_ref(), &https, Some(referer))
                .or_else(|_| web::bytes_url(ctx.http.as_ref(), url, Some(referer)))
        } else {
            web::bytes_url(ctx.http.as_ref(), url, Some(referer))
        };
        match hasil {
            Ok(b) if total.saturating_add(b.len()) <= BATAS_RAW_PDF => {
                total += b.len();
                bytes.push(b);
            }
            Ok(_) => tracing::warn!(command = %ctx.command, "gambar pdf melewati batas total"),
            Err(e) => tracing::warn!(command = %ctx.command, err = %e, "gambar pdf gagal diunduh"),
        }
    }
    if bytes.is_empty() {
        return Reply::text("❌ Semua gambar gagal diunduh.").with_reaction("❌");
    }
    let hasil = pdf::gambar_ke_pdf(&bytes, max_pages);
    drop(bytes);
    match hasil {
        Ok(pdf) if pdf.len() > 95 * 1024 * 1024 => Reply::text(format!(
            "❌ File PDF terlalu besar ({:.1} MB).",
            pdf.len() as f64 / 1048576.0
        ))
        .with_reaction("❌"),
        Ok(pdf) => {
            let nama = format!(
                "{}-{}.pdf",
                brand.to_ascii_lowercase().replace(' ', "-"),
                nama_file_aman(title)
            );
            Reply::document(
                MediaSource::bytes(pdf).with_mimetype("application/pdf"),
                nama,
            )
            .with_caption(format!(
                "📄 *{brand} PDF*\n📌 {title}\n📄 Halaman: {}",
                urls.len()
            ))
            .with_reaction("✅")
        }
        Err(e) => Reply::text(format!("❌ PDF gagal: {e}")).with_reaction("❌"),
    }
}

pub(crate) fn cari_error(ctx: &Ctx, detail: &str) -> Reply {
    tracing::warn!(command = %ctx.command, err = %detail, "nsfw gagal");
    let s = detail.replace(['\n', '\r'], " ");
    let ringkas: String = s.chars().take(200).collect();
    Reply::text(format!(
        "{}\n\n> `{}`",
        crate::common::error_template(ctx),
        ringkas
    ))
    .with_reaction("❌")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_gambar_memaksa_https_dan_tolak_lokal() {
        assert_eq!(
            url_gambar("http://cdn.test/a.jpg").as_deref(),
            Some("https://cdn.test/a.jpg")
        );
        assert!(url_gambar("https://127.0.0.1/a.jpg").is_none());
        assert!(url_gambar("javascript:alert(1)").is_none());
    }

    #[test]
    fn nama_file_aman_membuang_karakter_berbahaya() {
        assert_eq!(nama_file_aman("A/B:C*D"), "A_B_C_D");
        assert_eq!(nama_file_aman("   "), "chapter");
    }
}
