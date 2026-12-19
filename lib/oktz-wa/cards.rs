//! Pengiriman kartu interaktif WhatsApp (native flow).
//!
//! Pola yang WA benar-benar render — lihat `src/lib/rich-messages.js:454`
//! (`wrapInteractive`) dan `src/lib/socket.js:359` (`sendInteractiveCard`),
//! keduanya pola yang dipakai plugin yang terbukti jalan di produksi:
//!
//! 1. `interactiveMessage` dibungkus `viewOnceMessage`, dan field itu bertipe
//!    `FutureProofMessage` (WAProto.proto:2095), bukan `ViewOnceMessage`,
//! 2. `messageContextInfo` memuat `deviceListMetadata` +
//!    `deviceListMetadataVersion: 2`,
//! 3. `whatsapp-rust` 0.8 menyisipkan `<biz>` otomatis dari isi pesan
//!    (`viewOnceMessage` dibongkar saat deteksi `interactiveMessage`).
//!
//! Bentuk legacy (`ListMessage`, `interactiveButtons` telanjang) relay-nya
//! sukses tapi WA membuangnya diam-diam — tidak ada yang muncul di chat.
//! Jangan dipakai.
//!
//! Model kartyanya ada di `oktz-plugin-api::kartu` (supaya plugin bisa
//! menyusunnya); file ini hanya menerjemahkan model itu ke proto WA.

use oktz_plugin_api::kartu::{AksiTombol, Kartu, Tombol};
use serde_json::Value;
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::InteractiveMessage as ImOneof;
use whatsapp_rust::waproto::whatsapp::message::list_message::{ListType, Row, Section};
use whatsapp_rust::{NodeBuilder, wacore_binary::Node};

/// Header kartu dengan media gambar yang sudah ter-upload.
///
/// `header_image` = `imageMessage` hasil upload; `None` = header tanpa
/// gambar (judul tetap tampil). JS: `interactiveMessage.header.imageMessage`.
fn header_proto(
    kartu: &Kartu,
    header_media: Option<wa::Message>,
) -> wa::message::interactive_message::Header {
    use wa::message::interactive_message::header::Media;

    let (title, subtitle) = match &kartu.header {
        Some(h) => (h.title.clone(), h.subtitle.clone()),
        None => (None, None),
    };
    // JS `allmenu.js:329` — video masuk oneof `videoMessage`, gambar
    // `imageMessage` (`menu.js:600`).
    let media = header_media.and_then(|m| {
        if kartu.header.as_ref().is_some_and(|h| h.video) {
            m.video_message
                .into_option()
                .map(|v| Media::VideoMessage(Box::new(v)))
        } else {
            m.image_message
                .into_option()
                .map(|i| Media::ImageMessage(Box::new(i)))
        }
    });
    let mut header = wa::message::interactive_message::Header::default();
    header.title = title;
    header.subtitle = subtitle;
    // WA hanya menampilkan sampul kalau flag ini true; JS selalu
    // mengirimnya saat header ada media (`menu.js:598`).
    header.has_media_attachment = Some(media.is_some());
    header.media = media;
    header
}

/// Satu kartu native-flow → proto `InteractiveMessage` (tanpa amplop).
fn kartu_interactive_proto(
    kartu: &Kartu,
    header_media: Option<wa::Message>,
) -> wa::message::InteractiveMessage {
    use wa::message::interactive_message::{Body, Footer, native_flow_message::NativeFlowButton};

    let buttons: Vec<NativeFlowButton> = kartu
        .buttons
        .iter()
        .map(|b: &Tombol| {
            let mut btn = NativeFlowButton::default();
            btn.name = Some(b.aksi.as_str().to_string());
            btn.button_params_json = Some(b.params.json());
            btn
        })
        .collect();

    let mut interactive = wa::message::InteractiveMessage::default();
    interactive.header = MessageField::some(header_proto(kartu, header_media));
    interactive.body = MessageField::some({
        let mut b = Body::default();
        b.text = Some(kartu.body.clone());
        b
    });
    interactive.interactive_message = Some(ImOneof::NativeFlowMessage(Box::new({
        let mut nf = wa::message::interactive_message::NativeFlowMessage::default();
        nf.buttons = buttons;
        nf.message_params_json = kartu.params.as_ref().map(|p| p.json());
        nf
    })));
    // Footer kosong tidak dikirim — `sendInteractiveCard` (socket.js:365)
    // hanya menyertakan footer kalau isinya ada.
    if let Some(f) = &kartu.footer {
        interactive.footer = MessageField::some({
            let mut footer = Footer::default();
            footer.text = Some(f.clone());
            footer
        });
    }
    interactive
}

fn bungkus_interactive(
    mut interactive: wa::message::InteractiveMessage,
    context_info: Option<wa::ContextInfo>,
) -> wa::Message {
    if let Some(c) = context_info {
        interactive.context_info = MessageField::some(c);
    }

    let inner = {
        let mut m = wa::Message::default();
        m.message_context_info = MessageField::some({
            let mut ci = wa::MessageContextInfo::default();
            ci.device_list_metadata = MessageField::some(wa::DeviceListMetadata::default());
            ci.device_list_metadata_version = Some(2);
            ci
        });
        m.interactive_message = MessageField::some(interactive);
        m
    };

    // WAProto.proto:2095 — `viewOnceMessage` bertipe FutureProofMessage
    // { optional Message message = 1 }, bukan ViewOnceMessage.
    let mut out = wa::Message::default();
    out.view_once_message = MessageField::some({
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some(inner);
        fpm
    });
    out
}

/// Kartu native-flow → proto WA.
///
/// `header_image` = `imageMessage` yang sudah di-upload; `None` = tanpa
/// gambar header. `context_info` diisi pipeline (mention + quote).
pub fn kartu_to_message(
    kartu: &Kartu,
    header_media: Option<wa::Message>,
    context_info: Option<wa::ContextInfo>,
) -> wa::Message {
    bungkus_interactive(kartu_interactive_proto(kartu, header_media), context_info)
}

/// Carousel horizontal → proto WA (`interactiveMessage.carouselMessage`).
///
/// `card_media[i]` = `imageMessage`/`videoMessage` yang sudah di-upload untuk
/// kartu ke-`i`; tiap kartu carousel WA wajib punya header media. Carousel
/// dikirim sebagai `interactiveMessage` top-level tanpa `viewOnceMessage` —
/// pola `Carousel` di `builder.js` (`oktz-md`), beda dari `sendButton` kartu
/// biasa yang memakai `viewOnceMessage`.
pub fn carousel_to_message(
    kartu: &Kartu,
    card_media: &[Option<wa::Message>],
    context_info: Option<wa::ContextInfo>,
) -> wa::Message {
    use wa::message::interactive_message::carousel_message::CarouselCardType;
    use wa::message::interactive_message::{Body, CarouselMessage, Footer};

    let cards = kartu
        .cards
        .iter()
        .enumerate()
        .map(|(i, card)| {
            let media = card_media.get(i).and_then(Clone::clone);
            let mut proto = kartu_interactive_proto(card, media);
            if let Some(ImOneof::NativeFlowMessage(nf)) = proto.interactive_message.as_mut()
                && nf.message_params_json.is_none()
            {
                nf.message_params_json = Some("{}".to_string());
            }
            proto
        })
        .collect();

    let mut outer = wa::message::InteractiveMessage::default();
    outer.header = MessageField::some(header_proto(kartu, None));
    outer.body = MessageField::some({
        let mut b = Body::default();
        b.text = Some(kartu.body.clone());
        b
    });
    if let Some(f) = &kartu.footer {
        outer.footer = MessageField::some({
            let mut footer = Footer::default();
            footer.text = Some(f.clone());
            footer
        });
    }
    let mut carousel = CarouselMessage::default();
    carousel.cards = cards;
    carousel.message_version = Some(1);
    carousel.carousel_card_type = Some(CarouselCardType::HscrollCards);
    if let Some(ci) = context_info {
        outer.context_info = MessageField::some(ci);
    }
    outer.interactive_message = Some(ImOneof::CarouselMessage(Box::new(carousel)));
    let mut out = wa::Message::default();
    out.interactive_message = MessageField::some(outer);
    out
}

/// Kartu teks tanpa tombol (`oktz --kind card`). Kartu dengan tombol
/// dibangun lewat [`kartu_to_message`].
pub fn build_card(body: &str, footer: Option<&str>) -> wa::Message {
    let mut kartu = Kartu::baru(body);
    if let Some(f) = footer {
        kartu = kartu.footer(f);
    }
    kartu_to_message(&kartu, None, None)
}

/// Kartu `single_select` tanpa section — hanya smoke test jalur encode
/// `single_select` (`oktz --kind list`).
pub fn build_list() -> wa::Message {
    let kartu = Kartu::baru("").tombol(oktz_plugin_api::kartu::Tombol::pilih(
        &oktz_plugin_api::kartu::Daftar::baru(""),
    ));
    kartu_to_message(&kartu, None, None)
}

/// Bentuk `<biz>` minimal yang dipakai helper tombol komunitas,
/// `biz > interactive > native_flow`.
///
/// Kartu native-flow TIDAK memakai helper ini: 0.8 menyisipkan `<biz>` sendiri
/// dari isi pesan; node manual ditolak sebagai duplicate stanza child.
///
/// `attrs` bisnis (`actual_actors`/`host_storage`/`privacy_mode_ts`) dan anak
/// `engagement{customer_service_state:open}` SENGAJA tidak dikirim: keduanya
/// menandai DM sebagai sesi layanan pelanggan "hosted by Meta", dan WhatsApp
/// lalu menempel notice "Bisnis ini menggunakan layanan aman dari perusahaan
/// Meta..." + notice enkripsi tiap pesan. Yang tersisa = bentuk minimal yang
/// dipakai helper tombol komunitas (`biz > interactive > native_flow`).
pub fn biz_node() -> Node {
    let native_flow = NodeBuilder::new("native_flow")
        .attr("v", "9")
        .attr("name", "mixed")
        .build();
    let interactive = NodeBuilder::new("interactive")
        .attr("type", "native_flow")
        .attr("v", "1")
        .children([native_flow])
        .build();
    NodeBuilder::new("biz").children([interactive]).build()
}

/// Sistem list terbaru: `listMessage` + node `<biz><list type="product_list"
/// v="2"/></biz>`. Native-flow `single_select` tidak dirender di WA
/// iOS/Business; classic `listMessage` dengan node ini yang dipakai klien
/// resmi sejak Baileys 10.6.1. Tanpa node `<list>`, server menolak 405.
pub fn biz_list_node() -> Node {
    NodeBuilder::new("biz")
        .children([NodeBuilder::new("list")
            .attr("type", "product_list")
            .attr("v", "2")
            .build()])
        .build()
}

/// Kartu list → proto `listMessage`.
///
/// Baris diambil dari tombol `single_select` (sections/rows) dan `quick_reply`
/// (display_text/id). Tidak ada pemotongan 10 baris: batas itu milik Cloud API,
/// bukan relay unofficial yang dipakai bot. Tombol lain diabaikan. Kartu TIDAK
/// dibungkus `viewOnceMessage`: `listMessage` dikirim apa adanya.
pub fn kartu_to_list_message(kartu: &Kartu, context_info: Option<wa::ContextInfo>) -> wa::Message {
    let mut judul = String::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut cepat: Vec<Row> = Vec::new();

    for tombol in &kartu.buttons {
        match tombol.aksi {
            AksiTombol::PilihSatuan => {
                if judul.is_empty() {
                    judul = tombol.params["title"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                }
                for bagian in tombol.params["sections"].as_array().into_iter().flatten() {
                    let mut section = Section::default();
                    section.title = bagian["title"].as_str().map(str::to_string);
                    for baris in bagian["rows"].as_array().into_iter().flatten() {
                        let id = baris["id"].as_str().unwrap_or_default();
                        if id.is_empty() {
                            continue;
                        }
                        let mut row = Row::default();
                        row.title = baris["title"].as_str().map(str::to_string);
                        row.description = baris["description"].as_str().map(str::to_string);
                        row.row_id = Some(id.to_string());
                        section.rows.push(row);
                    }
                    if !section.rows.is_empty() {
                        sections.push(section);
                    }
                }
            }
            AksiTombol::BalasanCepat => {
                let id = tombol.params["id"].as_str().unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let mut row = Row::default();
                row.title = tombol.params["display_text"].as_str().map(str::to_string);
                row.row_id = Some(id.to_string());
                cepat.push(row);
            }
            _ => {}
        }
    }

    if !cepat.is_empty() {
        let mut section = Section::default();
        section.title = Some("Pilihan Cepat".to_string());
        section.rows = cepat;
        sections.push(section);
    }

    let mut list = wa::message::ListMessage::default();
    list.title = Some(judul.clone());
    if !kartu.body.is_empty() {
        list.description = Some(kartu.body.clone());
    }
    list.button_text = Some(judul);
    list.list_type = Some(ListType::SINGLE_SELECT);
    list.sections = sections;
    if let Some(footer) = &kartu.footer {
        list.footer_text = Some(footer.clone());
    }
    if let Some(ci) = context_info {
        list.context_info = MessageField::some(ci);
    }

    let mut msg = wa::Message::default();
    msg.list_message = MessageField::some(list);
    msg
}

/// `messageParamsJson` — `bottom_sheet`, `limited_time_offer`, dan
/// `tap_target_configuration` (JS `menu.js:755`).
pub fn params_bottom_sheet(
    list_title: impl Into<String>,
    button_title: impl Into<String>,
) -> Value {
    serde_json::json!({
        "bottom_sheet": {
            "in_thread_buttons_limit": 2,
            "divider_indices": [1, 2, 3, 4, 5, 999],
            "list_title": list_title.into(),
            "button_title": button_title.into(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::kartu::{Bagian, Baris, Daftar};
    use serde_json::json;
    use whatsapp_rust::wacore_binary::NodeContent;

    /// Encode pesan ke byte protobuf — cara paling jujur mengecek "apa yang
    /// benar-benar terkirim", bukan cuma field yang kebetulan kita sentuh.
    fn payload(msg: &wa::Message) -> Vec<u8> {
        let mut buf = Vec::new();
        whatsapp_rust::waproto::codec::message_encode_into(msg, &mut buf);
        buf
    }

    fn contains(hay: &[u8], needle: &str) -> bool {
        hay.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    fn inner(msg: &wa::Message) -> &wa::Message {
        msg.view_once_message
            .as_option()
            .expect("kartu wajib dibungkus viewOnceMessage")
            .message
            .as_option()
            .expect("viewOnceMessage wajib berisi message")
    }

    fn interactive(msg: &wa::Message) -> &wa::message::InteractiveMessage {
        inner(msg)
            .interactive_message
            .as_option()
            .expect("wajib ada interactiveMessage")
    }

    fn native_flow(msg: &wa::Message) -> &wa::message::interactive_message::NativeFlowMessage {
        match interactive(msg)
            .interactive_message
            .as_ref()
            .expect("oneof wajib terisi")
        {
            ImOneof::NativeFlowMessage(nf) => nf,
            _ => panic!("oneof bukan NativeFlowMessage"),
        }
    }

    /// Teks demo yang tadinya dipaku di dalam builder.
    const DEMO: [&str; 8] = [
        "OKE",
        "GAGAW",
        "test_oke",
        "test_gagaw",
        "Pilih Mode",
        "test_basic",
        "test_hidetag",
        "footer list",
    ];

    #[test]
    fn build_card_payload_has_no_hardcoded_demo_text() {
        let bytes = payload(&build_card(
            "body dari pemanggil",
            Some("footer dari pemanggil"),
        ));
        for demo in DEMO {
            assert!(
                !contains(&bytes, demo),
                "build_card masih mengirim teks demo {demo:?}"
            );
        }
        assert!(contains(&bytes, "body dari pemanggil"));
        assert!(contains(&bytes, "footer dari pemanggil"));
    }

    #[test]
    fn build_list_payload_has_no_hardcoded_demo_text() {
        let bytes = payload(&build_list());
        for demo in DEMO {
            assert!(
                !contains(&bytes, demo),
                "build_list masih mengirim teks demo {demo:?}"
            );
        }
    }

    #[test]
    fn kartu_menjadi_view_once_dengan_device_list_metadata() {
        let msg = build_card("body", Some("footer"));
        let view = msg.view_once_message.as_option().unwrap();
        assert!(view.message.as_option().is_some());
        let mci = inner(&msg)
            .message_context_info
            .as_option()
            .expect("wajib ada messageContextInfo");
        assert_eq!(mci.device_list_metadata_version, Some(2));
        assert!(mci.device_list_metadata.as_option().is_some());
    }

    #[test]
    fn tombol_dari_model_masuk_sebagai_native_flow_button() {
        let kartu = Kartu::baru("pilih satu")
            .footer("footer uji")
            .tombol(Tombol::balas_cepat("Ya", "cmd_ya"))
            .tombol(Tombol::salin("Salin", "id", "ABC123"))
            .tombol(Tombol::buka_url("Buka", "https://example.com"));
        let msg = kartu_to_message(&kartu, None, None);

        let flow = native_flow(&msg);
        assert_eq!(flow.buttons.len(), 3);
        assert_eq!(flow.buttons[0].name.as_deref(), Some("quick_reply"));
        assert_eq!(flow.buttons[1].name.as_deref(), Some("cta_copy"));
        assert_eq!(flow.buttons[2].name.as_deref(), Some("cta_url"));
        assert!(
            flow.buttons[0]
                .button_params_json
                .as_deref()
                .unwrap()
                .contains("cmd_ya")
        );
        assert!(
            flow.buttons[2]
                .button_params_json
                .as_deref()
                .unwrap()
                .contains("merchant_url")
        );
    }

    #[test]
    fn single_select_membawa_sections_dan_rows() {
        let daftar = Daftar::baru("🍃 List Menu")
            .bagian(
                Bagian::baru("pilihan")
                    .baris(Baris::baru("🏠 main", ".menucat main").description("12 command")),
            )
            .icon("DEFAULT");
        let kartu = Kartu::baru("body").tombol(Tombol::pilih(&daftar));
        let msg = kartu_to_message(&kartu, None, None);
        let params = native_flow(&msg).buttons[0]
            .button_params_json
            .as_deref()
            .unwrap()
            .to_string();
        let json: Value = serde_json::from_str(&params).unwrap();
        assert_eq!(json["title"], "🍃 List Menu");
        assert_eq!(json["icon"], "DEFAULT");
        assert_eq!(json["sections"][0]["rows"][0]["id"], ".menucat main");
        assert_eq!(json["sections"][0]["rows"][0]["description"], "12 command");
    }

    #[test]
    fn list_message_membawa_baris_dan_batas_sepuluh() {
        let mut bagian = Bagian::baru("kategori menu");
        for i in 0..15 {
            bagian = bagian.baris(Baris::baru(format!("menu {i}"), format!(".menu {i}")));
        }
        let kartu = Kartu::baru("body")
            .footer("footer")
            .tombol(Tombol::pilih(&Daftar::baru("🍃 List Menu").bagian(bagian)))
            .tombol(Tombol::balas_cepat("Owner", ".owner"))
            .sebagai_list();

        let msg = kartu_to_list_message(&kartu, None);
        assert!(msg.view_once_message.as_option().is_none());
        let list = msg.list_message.as_option().expect("listMessage");
        assert_eq!(list.title.as_deref(), Some("🍃 List Menu"));
        assert_eq!(list.button_text.as_deref(), Some("🍃 List Menu"));
        assert_eq!(list.description.as_deref(), Some("body"));
        assert_eq!(list.footer_text.as_deref(), Some("footer"));
        assert_eq!(list.list_type, Some(ListType::SINGLE_SELECT));

        let baris: Vec<&str> = list
            .sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .filter_map(|r| r.row_id.as_deref())
            .collect();
        assert_eq!(baris.len(), 16, "semua baris harus ikut: {baris:?}");
        assert!(baris.contains(&".owner"), "tombol cepat tidak boleh hilang");
        assert!(
            !baris.contains(&".menucat"),
            "baris Lainnya tidak dipakai lagi"
        );
    }

    #[test]
    fn biz_list_node_bentuk_product_list() {
        let node = biz_list_node();
        assert_eq!(node.tag, "biz");
        let children = match node.content.as_ref().expect("biz punya anak") {
            NodeContent::Nodes(c) => c,
            lain => panic!("anak biz harus node, bukan {lain:?}"),
        };
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].tag, "list");
        let attrs = format!("{:?}", children[0].attrs);
        assert!(attrs.contains("product_list"), "{attrs}");
        assert!(attrs.contains('2'), "{attrs}");
    }

    #[test]
    fn message_params_json_dikirim_apa_adanya() {
        let kartu = Kartu::baru("body").params(json!({"bottom_sheet": {"list_title": "x"}}));
        let msg = kartu_to_message(&kartu, None, None);
        let params = native_flow(&msg).message_params_json.as_deref().unwrap();
        assert!(params.contains("bottom_sheet"), "{params}");
    }

    #[test]
    fn mention_dari_kartu_masuk_context_info() {
        let kartu = Kartu::baru("body").mention("628@s.whatsapp.net");
        let mut ci = wa::ContextInfo::default();
        ci.mentioned_jid = vec!["628@s.whatsapp.net".to_string()];
        let msg = kartu_to_message(&kartu, None, Some(ci));
        let ctx = interactive(&msg).context_info.as_option().unwrap();
        assert_eq!(ctx.mentioned_jid, vec!["628@s.whatsapp.net".to_string()]);
    }

    #[test]
    fn carousel_menyimpan_semua_kartu_dan_tipe_hscroll() {
        use wa::message::interactive_message::carousel_message::CarouselCardType;

        let mut luar = Kartu::baru("geser kartu");
        for i in 0..5 {
            luar = luar.kartu(
                Kartu::baru(format!("kartu {i}"))
                    .footer("kaki")
                    .tombol(Tombol::balas_cepat("Detail", format!(".dd detail {i}"))),
            );
        }
        let msg = carousel_to_message(&luar, &vec![None; 5], None);
        assert!(
            msg.view_once_message.as_option().is_none(),
            "carousel dikirim top-level, bukan viewOnceMessage"
        );
        let im = msg
            .interactive_message
            .as_option()
            .expect("carousel harus interactiveMessage top-level");
        assert_eq!(
            im.body.as_option().and_then(|b| b.text.as_deref()),
            Some("geser kartu")
        );
        let Some(ImOneof::CarouselMessage(carousel)) = im.interactive_message.as_ref() else {
            panic!("oneof harus CarouselMessage");
        };
        assert_eq!(carousel.cards.len(), 5);
        assert_eq!(
            carousel.carousel_card_type,
            Some(CarouselCardType::HscrollCards)
        );
        assert_eq!(carousel.message_version, Some(1));
        assert_eq!(
            carousel.cards[0]
                .body
                .as_option()
                .and_then(|b| b.text.as_deref()),
            Some("kartu 0")
        );
        let Some(ImOneof::NativeFlowMessage(nf)) = carousel.cards[4].interactive_message.as_ref()
        else {
            panic!("kartu carousel harus membawa tombol nativeFlow");
        };
        assert_eq!(nf.buttons.len(), 1);
        assert_eq!(nf.buttons[0].name.as_deref(), Some("quick_reply"));
    }

    #[test]
    fn header_tanpa_media_tidak_menandai_lampiran() {
        let kartu =
            Kartu::baru("body").header(oktz_plugin_api::kartu::KartuHeader::baru().subjudul("Bot"));
        let msg = kartu_to_message(&kartu, None, None);
        let header = interactive(&msg).header.as_option().unwrap();
        assert_eq!(header.subtitle.as_deref(), Some("Bot"));
        assert_eq!(header.has_media_attachment, Some(false));
        assert!(header.media.is_none());
    }

    #[test]
    fn header_dengan_gambar_menandai_lampiran() {
        let mut img = wa::message::ImageMessage::default();
        img.url = Some("https://cdn.example/img.jpg".into());
        img.mimetype = Some("image/jpeg".into());
        let kartu = Kartu::baru("body").header(
            oktz_plugin_api::kartu::KartuHeader::baru()
                .judul("")
                .subjudul("Bot")
                .media(oktz_plugin_api::MediaSource::Path {
                    path: "assets/image/foto.jpeg".into(),
                    mimetype: None,
                }),
        );
        let msg = kartu_to_message(
            &kartu,
            Some({
                let mut m = wa::Message::default();
                m.image_message = MessageField::some(img);
                m
            }),
            None,
        );
        let header = interactive(&msg).header.as_option().unwrap();
        assert_eq!(header.has_media_attachment, Some(true));
        assert!(header.media.is_some());
    }

    #[test]
    fn header_video_masuk_oneof_video_message() {
        // JS `allmenu.js:329` — header video pakai oneof `videoMessage`.
        use wa::message::interactive_message::header::Media;
        let mut vid = wa::message::VideoMessage::default();
        vid.url = Some("https://cdn.example/v.mp4".into());
        let kartu = Kartu::baru("body").header(
            oktz_plugin_api::kartu::KartuHeader::baru()
                .media(oktz_plugin_api::MediaSource::bytes(vec![1]))
                .video(),
        );
        let msg = kartu_to_message(
            &kartu,
            Some({
                let mut m = wa::Message::default();
                m.video_message = MessageField::some(vid);
                m
            }),
            None,
        );
        let header = interactive(&msg).header.as_option().unwrap();
        assert!(
            matches!(header.media, Some(Media::VideoMessage(_))),
            "header video wajib masuk oneof videoMessage"
        );
    }

    #[test]
    fn biz_node_bentuk_minimal_tombol() {
        let node = biz_node();
        assert_eq!(node.tag, "biz");
        let children = match node.content.as_ref().expect("biz punya anak") {
            NodeContent::Nodes(children) => children,
            lain => panic!("anak biz harus node, bukan {lain:?}"),
        };
        let tags: Vec<&str> = children.iter().map(|n| n.tag.as_ref()).collect();
        assert_eq!(tags, vec!["interactive"]);
        // Attrs bisnis + `engagement` bikin WhatsApp menempel notice
        // "layanan aman Meta" di DM — tidak boleh muncul lagi.
        assert!(node.attrs.is_empty(), "biz tidak boleh punya attrs bisnis");
    }
}
