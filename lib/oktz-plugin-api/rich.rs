//! Model balasan rich (V2, list, AI rich, prepared rich) untuk plugin.
//!
//! Bentuk plugin berupa model SEMANTIK: apa yang ditampilkan, bukan byte
//! protobuf-nya. Pemetaan ke `wa::Message` ada di `oktz-wa::rich`.
//! Batas itu disengaja — `oktz-plugin-api` tidak bergantung pada crate
//! yang memegang protokol WA.
//!
//! # Empat model terpisah
//!
//! Empat jalur ini punya wire yang berbeda: V1 tabel/list (tanpa
//! `unifiedResponse`), V2 (`unifiedResponse` + outer `messageContextInfo`),
//! prepared rich (proof + `botResponseId`), dan AIRich (bot metadata tanpa
//! proof). Menyatukannya jadi satu struct berisiko mengubah pesan jalur lain;
//! karena itu tiap model berdiri sendiri, dan `botJid`+`forwardingScore`
//! masing-masing dipegang di sisi `oktz-wa::rich`.
//!
//! `sections` sengaja `Vec<serde_json::Value>`: bentuk `view_model`/
//! `primitive`/`__typename` diteruskan apa adanya tanpa dimodelkan ulang.

/// Tabel V2 (`AI_RICH_RESPONSE_TABLE` + `GenATableUXPrimitive`).
///
/// `header` + `baris` dipakai dua kali: sebagai baris `tableMetadata`
/// dan sebagai `unified_rows` di `unifiedResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichV2 {
    /// `tableMetadata.title` / judul section heading.
    pub judul: String,
    /// Baris heading (`AI_RICH_RESPONSE_TABLE`, `isHeading`).
    pub header: Vec<String>,
    /// Baris isi. Sel yang kosong tetap dikirim di `tableMetadata`;
    /// padding `unified_rows` sampai jumlah kolom maksimum dilakukan `oktz-wa`.
    pub baris: Vec<Vec<String>>,
    /// Section heading.
    pub heading: Option<String>,
    /// Section teks terpisah.
    pub teks: Option<String>,
    /// Section footer.
    pub footer: Option<String>,
}

impl RichV2 {
    pub fn baru(judul: impl Into<String>) -> Self {
        Self {
            judul: judul.into(),
            ..Default::default()
        }
    }

    pub fn header(mut self, header: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.header = header.into_iter().map(Into::into).collect();
        self
    }

    pub fn baris(mut self, baris: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.baris.push(baris.into_iter().map(Into::into).collect());
        self
    }

    pub fn heading(mut self, teks: impl Into<String>) -> Self {
        self.heading = Some(teks.into());
        self
    }

    pub fn teks(mut self, teks: impl Into<String>) -> Self {
        self.teks = Some(teks.into());
        self
    }

    pub fn footer(mut self, teks: impl Into<String>) -> Self {
        self.footer = Some(teks.into());
        self
    }
}

/// Daftar/list V1.
///
/// Berbeda dengan tabel: tidak ada baris heading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichList {
    /// Judul daftar (`tableMetadata.title`).
    pub judul: String,
    /// Baris isi; tiap baris = sel per kolom.
    pub items: Vec<Vec<String>>,
    /// Teks sebelum daftar (`messageType: 2`).
    pub heading: Option<String>,
    /// Teks setelah daftar (`messageType: 2`).
    pub footer: Option<String>,
}

impl RichList {
    pub fn baru(judul: impl Into<String>) -> Self {
        Self {
            judul: judul.into(),
            ..Default::default()
        }
    }

    pub fn item(mut self, item: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.items.push(item.into_iter().map(Into::into).collect());
        self
    }

    pub fn heading(mut self, teks: impl Into<String>) -> Self {
        self.heading = Some(teks.into());
        self
    }

    pub fn footer(mut self, teks: impl Into<String>) -> Self {
        self.footer = Some(teks.into());
        self
    }
}

use crate::airich::KodeToken;
use crate::registry::MediaSource;

/// Submessage untuk AIRich dan prepared rich.
///
/// Tiga varian: teks (`messageType: 2`), tabel (`messageType: 4`), dan kode
/// (`messageType: 5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiSubMessage {
    Teks {
        teks: String,
    },
    Tabel {
        judul: String,
        baris: Vec<Vec<String>>,
        heading: bool,
    },
    Kode {
        bahasa: String,
        blok: Vec<KodeToken>,
    },
}

/// AI rich dengan kontrak wire yang terbukti dirender: `botResponseId` selalu
/// ada, `botJid` `867051314767696@bot`, tanpa `richResponseSourcesMetadata`.
/// Satu stanza; edit streaming tidak diperlukan untuk render.
///
/// `ponytail:` `bot_response_id` dan `bot_jid` default adalah bagian kontrak
/// tetap (`ai_outer`); variasi lewat field override bila diperlukan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichAi {
    pub submessages: Vec<AiSubMessage>,
    pub sections: Vec<serde_json::Value>,
    /// `botMetadata.messageDisclaimerText`. `None` = field tidak dikirim;
    /// `Some("")` mengirim string kosong eksplisit.
    pub disclaimer: Option<String>,
    /// Pasang `stanzaId`/`participant`/`quotedType: 0`/`quotedMessage`
    /// pesan pemicu ke `contextInfo` dalam.
    pub quoted: bool,
    /// Override `forwardingScore` context dalam. `None` = 1; pemutar musik
    /// memakai 999.
    pub skor: Option<u32>,
    /// Override `forwardedAiBotMessageInfo.botJid` context dalam. `None` =
    /// `867051314767696@bot`. Kartu HTML memerlukan `0@bot` agar render
    /// mandiri di Android 2.26.45.99; dengan JID Meta AI kartu HTML baru
    /// render lewat edit susulan.
    pub bot_jid: Option<String>,
    /// Kirim `botMetadata.richResponseSourcesMetadata = {sources: []}`.
    /// Default tidak dikirim.
    pub sources_metadata: bool,
    /// Susulkan edit identik `protocolMessage type=14` setelah kartu.
    /// Di Android 2.26.45.99 kartu HTML ber-botJid Meta AI baru render
    /// setelah edit-relai; edit dibungkus `botForwardedMessage`. Dipakai
    /// bersama `bot_jid` `0@bot`.
    pub edit_susulan: bool,
}

/// Prepared rich: `botForwardedMessage` dengan proof acak
/// (`verificationMetadata`) dan `botResponseId = unified.response_id`.
/// Context dalam: score 1, `867051314767696@bot` — sama dengan V1 list,
/// beda dari AIRich (`0@bot`) dan V2 (`259786046210223@bot`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreparedRich {
    pub submessages: Vec<AiSubMessage>,
    pub sections: Vec<serde_json::Value>,
    pub disclaimer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RichMediaKind {
    Audio,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichMediaItem {
    pub kind: RichMediaKind,
    pub source: MediaSource,
    pub path: String,
    pub alt: String,
    pub mimetype: String,
}

impl RichMediaItem {
    pub fn audio(source: MediaSource, path: impl Into<String>, alt: impl Into<String>) -> Self {
        Self {
            kind: RichMediaKind::Audio,
            source: source.with_mimetype("audio/mpeg"),
            path: path.into(),
            alt: alt.into(),
            mimetype: "audio/mpeg".into(),
        }
    }

    pub fn image(source: MediaSource, path: impl Into<String>, alt: impl Into<String>) -> Self {
        Self {
            kind: RichMediaKind::Image,
            source: source.with_mimetype("image/jpeg"),
            path: path.into(),
            alt: alt.into(),
            mimetype: "image/jpeg".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichMedia {
    pub caption: String,
    pub items: Vec<RichMediaItem>,
}

impl RichMedia {
    pub fn baru(caption: impl Into<String>) -> Self {
        Self {
            caption: caption.into(),
            items: Vec::new(),
        }
    }

    pub fn item(mut self, item: RichMediaItem) -> Self {
        self.items.push(item);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2() -> RichV2 {
        RichV2::baru("Judul")
            .header(["A", "B"])
            .baris(["1", "2"])
            .heading("H")
            .teks("T")
            .footer("F")
    }

    #[test]
    fn rich_v2_preserves_parsed_rows_and_sections() {
        let v = v2();
        assert_eq!(v.judul, "Judul");
        assert_eq!(v.header, vec!["A", "B"]);
        assert_eq!(v.baris, vec![vec!["1", "2"]]);
        assert_eq!(v.heading.as_deref(), Some("H"));
        assert_eq!(v.teks.as_deref(), Some("T"));
        assert_eq!(v.footer.as_deref(), Some("F"));
        // Default tidak boleh memuat nilai tambahan.
        assert_eq!(RichV2::default(), RichV2::baru(""));
    }

    #[test]
    fn rich_list_keeps_rows_without_a_heading_row() {
        let l = RichList::baru("Judul")
            .item(["satu"])
            .item(["x", "y"])
            .heading("H")
            .footer("F");
        assert_eq!(l.items, vec![vec!["satu"], vec!["x", "y"]]);
        assert_eq!(l.heading.as_deref(), Some("H"));
        assert_eq!(l.footer.as_deref(), Some("F"));
    }

    #[test]
    fn ai_and_prepared_carry_the_same_shape_but_stay_distinct_types() {
        // Bentuk identik DISENGAJA — plugin melihat satu bentuk. Tipe
        // terpisah supaya builder tidak bisa tertukar di kompilasi.
        let ai = RichAi {
            submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
            sections: vec![serde_json::json!({"s": 1})],
            disclaimer: Some("d".into()),
            quoted: false,
            skor: None,
            ..Default::default()
        };
        let p = PreparedRich {
            submessages: ai.submessages.clone(),
            sections: ai.sections.clone(),
            disclaimer: ai.disclaimer.clone(),
        };
        assert_eq!(ai.submessages, p.submessages);
        assert_eq!(ai.sections, p.sections);
        assert_eq!(ai.disclaimer, p.disclaimer);
        // Section mentah diteruskan apa adanya — plugin bisa saja
        // membawa bentuk `view_model` yang belum dimodelkan di sini.
        assert_eq!(ai.sections[0], serde_json::json!({"s": 1}));
    }

    #[test]
    fn ai_submessage_table_carries_title_rows_and_heading_flag() {
        let s = AiSubMessage::Tabel {
            judul: "J".into(),
            baris: vec![vec!["a".into()]],
            heading: true,
        };
        let AiSubMessage::Tabel {
            judul,
            baris: rows,
            heading,
        } = &s
        else {
            panic!("tabel harus terisi");
        };
        assert_eq!(judul, "J");
        assert_eq!(rows, &vec![vec!["a".to_string()]]);
        assert!(heading);
    }
}
