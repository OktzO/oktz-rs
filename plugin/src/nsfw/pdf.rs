use std::io::{Cursor, Write};

use image::{DynamicImage, ImageOutputFormat, imageops::FilterType};

fn tambah_objek(out: &mut Vec<u8>, offsets: &mut Vec<(usize, usize)>, id: usize, isi: &[u8]) {
    offsets.push((id, out.len()));
    let _ = write!(out, "{id} 0 obj\n");
    out.extend_from_slice(isi);
    out.extend_from_slice(b"\nendobj\n");
}

fn ke_jpeg(data: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(data).map_err(|e| format!("gambar tidak dikenali: {e}"))?;
    let (mut w, mut h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("dimensi gambar nol".to_string());
    }
    let img = if w.max(h) > 1800 {
        let skala = 1800.0 / f64::from(w.max(h));
        w = ((f64::from(w) * skala).round() as u32).max(1);
        h = ((f64::from(h) * skala).round() as u32).max(1);
        img.resize_exact(w, h, FilterType::Triangle)
    } else {
        img
    };
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    let mut jpeg = Vec::new();
    rgb.write_to(&mut Cursor::new(&mut jpeg), ImageOutputFormat::Jpeg(80))
        .map_err(|e| format!("encode jpeg gagal: {e}"))?;
    Ok((jpeg, w, h))
}

pub(crate) fn gambar_ke_pdf(images: &[Vec<u8>], max_pages: usize) -> Result<Vec<u8>, String> {
    if images.is_empty() || max_pages == 0 {
        return Err("tidak ada gambar untuk PDF".to_string());
    }
    let batas = images.len().min(max_pages).min(150);
    let mut out = Vec::with_capacity(1024 * 64);
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<(usize, usize)> = Vec::with_capacity((batas + 2) * 4);
    let mut dibuat = 0usize;

    for (idx, raw) in images.iter().take(batas).enumerate() {
        let Ok((jpeg, w, h)) = ke_jpeg(raw) else {
            continue;
        };
        let page_id = 3 + idx * 3;
        let img_id = page_id + 1;
        let content_id = page_id + 2;

        let page = format!(
            "<< /Type /Page\n/Parent 2 0 R /MediaBox [0 0 {w} {h}]\n/Resources << /XObject << /Im0 {img_id} 0 R >> >>\n/Contents {content_id} 0 R >>"
        );
        tambah_objek(&mut out, &mut offsets, page_id, page.as_bytes());

        let mut img_obj = Vec::with_capacity(jpeg.len() + 160);
        let _ = write!(
            img_obj,
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        );
        img_obj.extend_from_slice(&jpeg);
        img_obj.extend_from_slice(b"\nendstream");
        tambah_objek(&mut out, &mut offsets, img_id, &img_obj);

        let content = format!("q\n{w} 0 0 {h} 0 0 cm\n/Im0 Do\nQ");
        let mut content_obj = Vec::with_capacity(content.len() + 32);
        let _ = write!(
            content_obj,
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        tambah_objek(&mut out, &mut offsets, content_id, &content_obj);
        dibuat += 1;
        drop(jpeg);
    }
    if dibuat == 0 {
        return Err("semua gambar gagal diproses".to_string());
    }

    let kids = (0..dibuat)
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect::<Vec<_>>()
        .join(" ");
    let pages = format!("<< /Type /Pages /Kids [{kids}] /Count {dibuat} >>");
    tambah_objek(&mut out, &mut offsets, 2, pages.as_bytes());
    tambah_objek(
        &mut out,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );

    let max_id = 2 + dibuat * 3;
    let size = max_id + 1;
    let xref_pos = out.len();
    offsets.sort_by_key(|(id, _)| *id);
    let _ = write!(out, "xref\n0 {size}\n0000000000 65535 f \n");
    for id in 1..size {
        let off = offsets
            .iter()
            .find(|(oid, _)| *oid == id)
            .map(|(_, o)| *o)
            .unwrap_or(0);
        let _ = write!(out, "{off:010} 00000 n \n");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n"
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg() -> Vec<u8> {
        let img =
            image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 10, y as u8 * 10, 128]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut out), ImageOutputFormat::Jpeg(70))
            .unwrap();
        out
    }

    #[test]
    fn pdf_valid_dan_jumlah_halaman_benar() {
        let page = jpeg();
        let pdf = gambar_ke_pdf(&[page.clone(), page], 10).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert_eq!(
            pdf.windows(12).filter(|w| *w == b"/Type /Page\n").count(),
            2
        );
        assert!(gambar_ke_pdf(&[], 10).is_err());
    }
}
