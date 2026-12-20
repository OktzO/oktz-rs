//! Pesan grup bertarget: sPR, sBPR, sPRTAG, dan sPRC.
//!
//! Pesan target dienkripsi pairwise per perangkat penerima dan diletakkan di
//! dalam `<participants><to>` pada stanza grup. Fallback grup (sender key)
//! hanya berisi teks publik; sPRC sengaja tanpa fallback.

use std::collections::HashSet;

use oktz_plugin_api::{Ctx, Reply, TargetGrup, plugin};
use serde_json::Value;

const WM_OBFUS: [u8; 18] = [
    0x10, 0x51, 0xb3, 0x6b, 0xa0, 0x62, 0x8b, 0x13, 0x28, 0x48, 0xae, 0x65, 0xeb, 0x62, 0x8b, 0x03,
    0x2c, 0x4e,
];
const WM_KEY: [u8; 8] = [0x5f, 0x3a, 0xc7, 0x11, 0x8e, 0x42, 0xd9, 0x76];
const PUBLIK_DEFAULT: &str = "🔒 Pesan ini punya isi khusus buat beberapa orang.";
const TEMPLATE_DEFAULT: &str = "Halo {name} 👋";
const MAKS_TARGET: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Anggota {
    jid: String,
    mention: String,
    phone: Option<String>,
    lid: Option<String>,
    is_admin: bool,
}

fn jid_user(jid: &str) -> &str {
    oktz_plugin_api::registry::jid_user(jid)
}

fn dari_roster(ctx: &Ctx) -> Vec<Anggota> {
    ctx.roster
        .participants
        .iter()
        .map(|p| {
            let mention = p.mention().to_string();
            let phone = p.phone_number().map(str::to_string);
            let lid = p.jid.ends_with("@lid").then(|| p.jid.clone());
            Anggota {
                jid: p.jid.clone(),
                mention,
                phone,
                lid,
                is_admin: p.is_admin,
            }
        })
        .collect()
}

fn dari_meta(meta: &Value) -> Vec<Anggota> {
    let Some(participants) = meta.get("participants").and_then(Value::as_array) else {
        return Vec::new();
    };
    participants
        .iter()
        .filter_map(|v| {
            let id = v.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() {
                return None;
            }
            let lid = v
                .get("lid")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let phone = v
                .get("phoneNumber")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| id.ends_with("@s.whatsapp.net").then(|| id.to_string()));
            let mention = phone
                .clone()
                .or_else(|| lid.clone())
                .unwrap_or_else(|| id.to_string());
            let is_admin = v
                .get("admin")
                .and_then(Value::as_str)
                .is_some_and(|a| a == "admin" || a == "superadmin");
            Some(Anggota {
                jid: id.to_string(),
                mention,
                phone,
                lid,
                is_admin,
            })
        })
        .collect()
}

fn cari_anggota<'a>(anggota: &'a [Anggota], query: &str) -> Option<&'a Anggota> {
    let q = jid_user(query);
    if q.is_empty() {
        return None;
    }
    anggota.iter().find(|a| {
        jid_user(&a.jid) == q
            || jid_user(&a.mention) == q
            || a.phone.as_deref().is_some_and(|p| jid_user(p) == q)
            || a.lid.as_deref().is_some_and(|l| jid_user(l) == q)
    })
}

fn parse_mention_prefix(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let rest = s.strip_prefix('@')?;
    let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(5..=20).contains(&digits_len) {
        return None;
    }
    let digits = &rest[..digits_len];
    let sisa = &rest[digits_len..];
    if sisa
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    Some((digits.to_string(), sisa.trim_start()))
}

fn ekstrak_mention(teks: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = teks.chars().collect();
    let mut sisa = String::with_capacity(teks.len());
    let mut mentions = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' {
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let len = j - start;
            if (5..=20).contains(&len) && (j == chars.len() || !chars[j].is_ascii_alphanumeric()) {
                mentions.push(chars[start..j].iter().collect::<String>());
                i = j;
                continue;
            }
        }
        sisa.push(chars[i]);
        i += 1;
    }
    (sisa.trim().to_string(), mentions)
}

fn pisah_grup(teks: &str) -> (Option<String>, String) {
    if let Some(idx) = teks.rfind('|') {
        let k = teks[idx + 1..].trim();
        if !k.is_empty()
            && k.ends_with("@g.us")
            && k[..k.len() - 5].chars().all(|c| c.is_ascii_digit())
        {
            return (Some(k.to_string()), teks[..idx].trim_end().to_string());
        }
    }
    (None, teks.trim().to_string())
}

fn baca_wm() -> Vec<u8> {
    WM_OBFUS
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ WM_KEY[i % WM_KEY.len()])
        .collect()
}

fn zw_wm() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let bytes = baca_wm();
        let mut out = String::with_capacity(1 + bytes.len() * 8 + 1);
        out.push('\u{200d}');
        for b in bytes {
            for bit in (0..8).rev() {
                out.push(if (b >> bit) & 1 == 1 {
                    '\u{200c}'
                } else {
                    '\u{200b}'
                });
            }
        }
        out.push('\u{200d}');
        out
    })
}

fn dengan_wm(teks: &str) -> String {
    let teks = teks.trim_end();
    if teks.is_empty() {
        zw_wm().to_string()
    } else {
        format!("{teks}{}", zw_wm())
    }
}

fn teks_personal(template: &str, anchor: &str) -> String {
    if template.contains("{name}") {
        template.replace("{name}", anchor)
    } else {
        format!("{anchor} {template}")
    }
}

fn push_unik(daftar: &mut Vec<String>, jid: &str) {
    if !jid.is_empty() && !daftar.iter().any(|j| j == jid) {
        daftar.push(jid.to_string());
    }
}

fn ambil_anggota(ctx: &Ctx, grup: &str, segar: bool) -> Result<Vec<Anggota>, String> {
    if !segar && grup == ctx.chat && !ctx.roster.is_empty() {
        return Ok(dari_roster(ctx));
    }
    let meta = ctx
        .sock()
        .metadata_grup(grup)
        .map_err(|e| e.pesan.to_string())?;
    let daftar = dari_meta(&meta);
    if daftar.is_empty() {
        return Err(ctx.tr("plugins.spr.grup_kosong").to_string());
    }
    Ok(daftar)
}

fn avatar_bytes(ctx: &Ctx, p: &Anggota) -> Option<Vec<u8>> {
    let mut kandidat = vec![p.jid.clone()];
    if p.jid.ends_with("@lid") {
        if let Some(phone) = &p.phone {
            push_unik(&mut kandidat, phone);
        }
        push_unik(&mut kandidat, &p.mention);
    }
    for jid in kandidat {
        let Ok(Some(url)) = ctx.sock().foto_profil(&jid, "image") else {
            continue;
        };
        let Ok(resp) = ctx.http.get(&url) else {
            continue;
        };
        if !(200..300).contains(&resp.status) {
            continue;
        }
        let bytes = resp.body.bytes();
        if !bytes.is_empty() {
            return Some(bytes.to_vec());
        }
    }
    None
}

fn hapus_pemicu(ctx: &Ctx) {
    if ctx.is_group && !ctx.trigger_id.is_empty() {
        let pengirim = ctx
            .roster
            .find(&ctx.sender)
            .map(|p| p.jid.as_str())
            .unwrap_or(&ctx.sender);
        let _ = ctx
            .sock()
            .hapus_pesan(&ctx.chat, &ctx.trigger_id, pengirim, false);
    }
}

fn balas_gagal(ctx: &Ctx, pesan: &str) -> Reply {
    Reply::text(ctx.tr_fill("plugins.spr.gagal", &[("p0", pesan)]))
}

fn balas_sukses(ctx: &Ctx, key: &str, grup: &str, perangkat: usize) -> Reply {
    Reply::text(ctx.tr_fill(key, &[("p0", grup), ("p1", &perangkat.to_string())]))
}

fn targets_batch(
    ctx: &Ctx,
    anggota: &[Anggota],
    template: &str,
    pakai_pp: bool,
) -> Vec<TargetGrup> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for p in anggota {
        if !seen.insert(p.jid.clone()) {
            continue;
        }
        let anchor = format!("@{}", jid_user(&p.mention));
        let teks = teks_personal(template, &anchor);
        let mut mentions = Vec::new();
        push_unik(&mut mentions, &p.mention);
        push_unik(&mut mentions, &p.jid);
        let gambar = if pakai_pp { avatar_bytes(ctx, p) } else { None };
        targets.push(TargetGrup {
            jid: p.jid.clone(),
            teks: dengan_wm(&teks),
            mentions,
            gambar,
        });
    }
    targets
}

fn kirim_dan_balas(
    ctx: &Ctx,
    grup: &str,
    remote: bool,
    publik: Option<&str>,
    targets: &[TargetGrup],
    key_sukses: &str,
) -> Reply {
    let hasil = ctx.sock().kirim_grup_target(grup, publik, targets);
    hapus_pemicu(ctx);
    match hasil {
        Ok(h) if remote => balas_sukses(ctx, key_sukses, grup, h.perangkat),
        Ok(_) => Reply::None,
        Err(e) => balas_gagal(ctx, &e.pesan),
    }
}

fn jalankan_sbpr(
    ctx: &Ctx,
    grup: &str,
    remote: bool,
    anggota: &[Anggota],
    isi: &str,
    pakai_pp: bool,
) -> Reply {
    let template = if isi.trim().is_empty() {
        TEMPLATE_DEFAULT
    } else {
        isi.trim()
    };
    let publik = dengan_wm(&template.replace("{name}", "semua"));
    let targets = targets_batch(ctx, anggota, template, pakai_pp);
    if targets.is_empty() {
        return balas_gagal(ctx, ctx.tr("plugins.spr.target_kosong").as_ref());
    }
    let key = if pakai_pp {
        "plugins.spr.sukses_sprtag"
    } else {
        "plugins.spr.sukses_sbpr"
    };
    kirim_dan_balas(ctx, grup, remote, Some(&publik), &targets, key)
}

fn jalankan_spr(ctx: &Ctx, grup: &str, remote: bool, anggota: &[Anggota], isi: &str) -> Reply {
    let parts: Vec<&str> = isi.split('|').map(str::trim).collect();
    let mut overrides: Vec<(Anggota, String)> = Vec::new();
    let publik;
    if parts.len() >= 2 {
        publik = if parts[0].is_empty() {
            PUBLIK_DEFAULT.to_string()
        } else {
            parts[0].to_string()
        };
        for seg in &parts[1..] {
            let Some((nomor, teks)) = parse_mention_prefix(seg) else {
                continue;
            };
            if teks.is_empty() {
                continue;
            }
            if let Some(p) = cari_anggota(anggota, &nomor) {
                overrides.push((p.clone(), teks.to_string()));
            }
        }
    } else if let Some(q) = ctx.quoted() {
        let teks = isi.trim();
        if teks.is_empty() {
            return Reply::text(ctx.tr_fill("plugins.spr.format_spr", &[("p0", &ctx.prefix)]));
        }
        let Some(p) = cari_anggota(anggota, &q.sender) else {
            return balas_gagal(ctx, ctx.tr("plugins.spr.target_tidak_valid").as_ref());
        };
        publik = PUBLIK_DEFAULT.to_string();
        overrides.push((p.clone(), teks.to_string()));
    } else {
        return Reply::text(ctx.tr_fill("plugins.spr.format_spr", &[("p0", &ctx.prefix)]));
    }

    if overrides.is_empty() {
        return Reply::text(ctx.tr_fill("plugins.spr.format_spr", &[("p0", &ctx.prefix)]));
    }
    overrides.truncate(MAKS_TARGET);
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for (p, teks) in overrides {
        if !seen.insert(p.jid.clone()) {
            continue;
        }
        targets.push(TargetGrup {
            jid: p.jid,
            teks: dengan_wm(&teks),
            mentions: Vec::new(),
            gambar: None,
        });
    }
    let publik = dengan_wm(&publik);
    kirim_dan_balas(
        ctx,
        grup,
        remote,
        Some(&publik),
        &targets,
        "plugins.spr.sukses_spr",
    )
}

fn jalankan_sprc(ctx: &Ctx, grup: &str, remote: bool, anggota: &[Anggota], isi: &str) -> Reply {
    let (teks, nomor) = ekstrak_mention(isi);
    let mut queries = nomor;
    if queries.is_empty() {
        queries = ctx
            .mentioned
            .iter()
            .map(|j| jid_user(j).to_string())
            .filter(|j| !j.is_empty())
            .collect();
    }
    if queries.is_empty() || teks.is_empty() {
        return Reply::text(ctx.tr_fill("plugins.spr.format_sprc", &[("p0", &ctx.prefix)]));
    }

    let mut target_anggota = Vec::new();
    let mut seen = HashSet::new();
    for q in queries {
        let Some(p) = cari_anggota(anggota, &q) else {
            continue;
        };
        if seen.insert(p.jid.clone()) {
            target_anggota.push(p.clone());
        }
    }
    target_anggota.truncate(MAKS_TARGET);
    if target_anggota.is_empty() {
        return balas_gagal(ctx, ctx.tr("plugins.spr.target_tidak_valid").as_ref());
    }

    let anchors: Vec<String> = target_anggota
        .iter()
        .map(|p| format!("@{}", jid_user(&p.mention)))
        .collect();
    let mut mentions = Vec::new();
    for p in &target_anggota {
        push_unik(&mut mentions, &p.mention);
        push_unik(&mut mentions, &p.jid);
    }
    let teks_pesan = dengan_wm(&format!("{} {}", anchors.join(" "), teks));
    let targets: Vec<TargetGrup> = target_anggota
        .into_iter()
        .map(|p| TargetGrup {
            jid: p.jid,
            teks: teks_pesan.clone(),
            mentions: mentions.clone(),
            gambar: None,
        })
        .collect();
    kirim_dan_balas(ctx, grup, remote, None, &targets, "plugins.spr.sukses_sprc")
}

fn jalankan_spra(ctx: &Ctx, grup: &str, remote: bool, anggota: &[Anggota], isi: &str) -> Reply {
    let template = if isi.trim().is_empty() {
        TEMPLATE_DEFAULT
    } else {
        isi.trim()
    };
    let non_admin: Vec<Anggota> = anggota.iter().filter(|a| !a.is_admin).cloned().collect();
    let targets = targets_batch(ctx, &non_admin, template, false);
    if targets.is_empty() {
        return balas_gagal(ctx, ctx.tr("plugins.spr.target_kosong").as_ref());
    }
    kirim_dan_balas(ctx, grup, remote, None, &targets, "plugins.spr.sukses_spra")
}

#[plugin(
    name = "spr",
    alias = ["sbpr", "sprtag", "sprc", "spra", "spradmin"],
    category = "owner",
    description = "Pesan grup bertarget: sPR, sBPR, sPRTAG, sPRC, dan sPRA",
    usage = ".spr <publik> | @user pesan",
    example = ".spr Halo semua | @628xxx pesan rahasia",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn spr(ctx: Ctx) -> Reply {
    let cmd = ctx.command.to_ascii_lowercase();
    let (remote_grup, isi) = pisah_grup(ctx.text.as_str());
    let grup = match remote_grup {
        Some(g) => g,
        None if ctx.is_group && ctx.chat.ends_with("@g.us") => ctx.chat.clone(),
        None => {
            const KUNCI: [&str; 6] = ["p0", "p1", "p2", "p3", "p4", "p5"];
            let vars: Vec<(&str, &str)> = KUNCI.iter().map(|k| (*k, ctx.prefix.as_str())).collect();
            return Reply::text(ctx.tr_fill("plugins.spr.bantuan", &vars));
        }
    };
    let remote = grup != ctx.chat;
    // Metadata roster cache bisa basi saat promote/demote; sPRA wajib query segar.
    let segar = matches!(cmd.as_str(), "spra" | "spradmin");
    let anggota = match ambil_anggota(&ctx, &grup, segar) {
        Ok(a) => a,
        Err(e) => return balas_gagal(&ctx, &e),
    };

    match cmd.as_str() {
        "sbpr" => jalankan_sbpr(&ctx, &grup, remote, &anggota, &isi, false),
        "sprtag" => jalankan_sbpr(&ctx, &grup, remote, &anggota, &isi, true),
        "spr" => jalankan_spr(&ctx, &grup, remote, &anggota, &isi),
        "sprc" => jalankan_sprc(&ctx, &grup, remote, &anggota, &isi),
        "spra" | "spradmin" => jalankan_spra(&ctx, &grup, remote, &anggota, &isi),
        _ => Reply::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::registry::GroupRoster;
    use oktz_plugin_api::{AdaWhatsapp, AksiPeserta, Participant, Sock, SockError};
    use std::sync::{Arc, Mutex};

    const GRUP: &str = "120363000000000001@g.us";
    const ME: &str = "628111@s.whatsapp.net";
    const BUDI: &str = "628222@s.whatsapp.net";

    #[derive(Debug, Default)]
    struct StubSock {
        panggilan: Mutex<Vec<(String, Option<String>, Vec<TargetGrup>)>>,
        hapus: Mutex<Vec<(String, String)>>,
        gambar: Mutex<Option<Vec<u8>>>,
        meta: Mutex<Option<Value>>,
    }

    impl StubSock {
        fn dengan_pp(byte: &[u8]) -> Arc<Self> {
            Arc::new(Self {
                gambar: Mutex::new(Some(byte.to_vec())),
                ..Default::default()
            })
        }

        fn dengan_meta(meta: Value) -> Arc<Self> {
            Arc::new(Self {
                meta: Mutex::new(Some(meta)),
                ..Default::default()
            })
        }
    }

    impl Sock for StubSock {
        fn ada_whatsapp(&self, _: &[String]) -> Result<Vec<AdaWhatsapp>, SockError> {
            Err(SockError::baru("x"))
        }
        fn foto_profil(&self, _: &str, _: &str) -> Result<Option<String>, SockError> {
            Ok(self
                .gambar
                .lock()
                .unwrap()
                .as_ref()
                .map(|_| "https://pp.test/a.jpg".to_string()))
        }
        fn metadata_grup(&self, _: &str) -> Result<Value, SockError> {
            if let Some(meta) = self.meta.lock().unwrap().clone() {
                return Ok(meta);
            }
            Ok(serde_json::json!({
                "participants": [
                    {"id": ME, "phoneNumber": ME},
                    {"id": BUDI, "phoneNumber": BUDI},
                    {"id": "100000000000002@lid", "phoneNumber": "628333@s.whatsapp.net"},
                    {"id": "628444@s.whatsapp.net", "phoneNumber": "628444@s.whatsapp.net", "admin": "admin"},
                    {"id": "628555@s.whatsapp.net", "phoneNumber": "628555@s.whatsapp.net", "admin": "superadmin"}
                ]
            }))
        }
        fn semua_grup(&self) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn ubah_peserta(&self, _: &str, _: &[String], _: AksiPeserta) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn set_foto_profil(&self, _: &str, _: &[u8]) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn keluar_grup(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn kode_undangan(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn info_undangan(&self, _: &str) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn buat_grup(&self, _: &str, _: &[String]) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn terima_undangan(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn tandai_dibaca(&self, _: &[Value]) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn presence(&self, _: &str, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn status_teks(&self, _: &str) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn nama_kontak(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn profil_bisnis(&self, _: &str) -> Result<Option<Value>, SockError> {
            Err(SockError::baru("x"))
        }
        fn set_bio(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn set_nama(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn hapus_foto_bot(&self) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn blokir(&self, _: &str, _: bool) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn hapus_pesan(
            &self,
            _chat: &str,
            message_id: &str,
            participant: &str,
            _from_me: bool,
        ) -> Result<(), SockError> {
            self.hapus
                .lock()
                .unwrap()
                .push((message_id.to_string(), participant.to_string()));
            Ok(())
        }
        fn kirim_grup_target(
            &self,
            grup: &str,
            publik: Option<&str>,
            target: &[TargetGrup],
        ) -> Result<oktz_plugin_api::HasilTargetGrup, SockError> {
            self.panggilan.lock().unwrap().push((
                grup.to_string(),
                publik.map(str::to_string),
                target.to_vec(),
            ));
            Ok(oktz_plugin_api::HasilTargetGrup { perangkat: 2 })
        }
    }

    #[derive(Debug)]
    struct StubHttp;

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(
            &self,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: Arc::from(vec![9_u8, 8, 7]),
                    mimetype: Some("image/jpeg".into()),
                },
                headers: Vec::new(),
            })
        }
        fn post_json(
            &self,
            _: &str,
            _: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            Err(oktz_plugin_api::HttpError {
                message: "x".into(),
            })
        }
        fn post_form(
            &self,
            _: &str,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            Err(oktz_plugin_api::HttpError {
                message: "x".into(),
            })
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            Err(oktz_plugin_api::HttpError {
                message: "x".into(),
            })
        }
    }

    fn peserta(jid: &str, pn: Option<&str>) -> Participant {
        Participant {
            jid: jid.into(),
            is_admin: false,
            is_owner: false,
            data: match pn {
                Some(pn) => serde_json::json!({ "_pn": pn }),
                None => Value::Null,
            },
        }
    }

    fn ctx(command: &str, text: &str, sock: Arc<StubSock>) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: command.into(),
            sender: ME.into(),
            chat: GRUP.into(),
            trigger_id: "MSG1".into(),
            mentioned: vec![BUDI.into()],
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            is_group: true,
            roster: GroupRoster {
                participants: vec![
                    peserta(ME, Some(ME)),
                    peserta(BUDI, Some(BUDI)),
                    peserta("100000000000002@lid", Some("628333@s.whatsapp.net")),
                ],
                is_bot_admin: true,
            },
            sock,
            http: Arc::new(StubHttp),
            ..Default::default()
        }
    }

    #[test]
    fn meta_dan_command_sesuai() {
        let p = oktz_plugin_api::find("spr").unwrap();
        assert_eq!(p.meta.name, "spr");
        assert_eq!(p.meta.alias, ["sbpr", "sprtag", "sprc", "spra", "spradmin"]);
        assert_eq!(p.meta.category, "owner");
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(oktz_plugin_api::find("sbpr").is_some());
        assert!(oktz_plugin_api::find("sprtag").is_some());
        assert!(oktz_plugin_api::find("sprc").is_some());
        assert!(oktz_plugin_api::find("spra").is_some());
        assert!(oktz_plugin_api::find("spradmin").is_some());
        assert!(
            oktz_plugin_api::find("ren").is_none(),
            "ren tidak boleh ada"
        );
    }

    #[test]
    fn bantuan_tanpa_grup() {
        let sock = Arc::new(StubSock::default());
        let mut c = ctx("spr", "", sock);
        c.is_group = false;
        c.chat = ME.into();
        let r = spr(c);
        let t = r.text_body().unwrap_or_default();
        assert!(t.contains("spr") && t.contains("sprc") && t.contains("spra"));
        assert!(!t.contains("{p"));
    }

    #[test]
    fn spr_kirim_publik_dan_privat_dengan_wm_obfus() {
        let sock = Arc::new(StubSock::default());
        let r = spr(ctx(
            "spr",
            "Halo semua | @628222 pesan rahasia",
            sock.clone(),
        ));
        assert!(r.is_none(), "di grup lokal tidak membalas");
        let p = sock.panggilan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, GRUP);
        let publik = format!("Halo semua{}", zw_wm());
        assert_eq!(p[0].1.as_deref(), Some(publik.as_str()));
        assert_eq!(p[0].2.len(), 1);
        assert_eq!(p[0].2[0].jid, BUDI);
        assert_eq!(p[0].2[0].teks, format!("pesan rahasia{}", zw_wm()));
        assert!(!p[0].2[0].teks.contains("Oktz."));
        assert!(p[0].2[0].teks.contains('\u{200b}') && p[0].2[0].teks.contains('\u{200c}'));
        assert_eq!(
            sock.hapus.lock().unwrap().as_slice(),
            [("MSG1".to_string(), ME.to_string())]
        );
    }

    #[test]
    fn zw_wm_payload_obfus_sesuai() {
        assert_eq!(baca_wm(), b"Oktz. Rewrite Rust");
        assert!(zw_wm().starts_with('\u{200d}'));
        assert!(zw_wm().ends_with('\u{200d}'));
        assert!(zw_wm().contains('\u{200b}'));
        assert!(zw_wm().contains('\u{200c}'));
    }

    #[test]
    fn spr_batasi_sepuluh_target() {
        let sock = Arc::new(StubSock::default());
        let mut c = ctx("spr", "", sock.clone());
        let mut roster = Vec::new();
        let mut parts = vec!["publik".to_string()];
        for i in 0..15 {
            let pn = format!("62844{:02}@s.whatsapp.net", i);
            roster.push(peserta(&pn, Some(&pn)));
            parts.push(format!("@{} privat{}", jid_user(&pn), i));
        }
        c.roster.participants = roster;
        let text = parts.join(" | ");
        c.text = text.clone();
        c.args = text.split_whitespace().map(str::to_string).collect();
        let _ = spr(c);
        let p = sock.panggilan.lock().unwrap();
        assert_eq!(p[0].2.len(), MAKS_TARGET);
    }

    #[test]
    fn sbpr_ganti_placeholder_dan_mention() {
        let sock = Arc::new(StubSock::default());
        let _ = spr(ctx("sbpr", "Hai {name}!", sock.clone()));
        let p = sock.panggilan.lock().unwrap();
        let (_, publik, targets) = &p[0];
        let publik_expected = format!("Hai semua!{}", zw_wm());
        assert_eq!(publik.as_deref(), Some(publik_expected.as_str()));
        assert_eq!(targets.len(), 3);
        let budi = targets.iter().find(|t| t.jid == BUDI).unwrap();
        assert_eq!(budi.teks, format!("Hai @628222!{}", zw_wm()));
        assert!(!budi.teks.contains("Oktz."));
        assert!(budi.mentions.contains(&BUDI.to_string()));
    }

    #[test]
    fn sprtag_mengirim_gambar_pp() {
        let sock = StubSock::dengan_pp(&[1, 2, 3]);
        let _ = spr(ctx("sprtag", "Hai {name}", sock.clone()));
        let p = sock.panggilan.lock().unwrap();
        let budi = p[0].2.iter().find(|t| t.jid == BUDI).unwrap();
        assert_eq!(budi.gambar.as_deref(), Some([9_u8, 8, 7].as_slice()));
    }

    #[test]
    fn sprc_tanpa_fallback_dan_tag_mentions() {
        let sock = Arc::new(StubSock::default());
        let r = spr(ctx("sprc", "rahasia banget @628222", sock.clone()));
        assert!(r.is_none());
        let p = sock.panggilan.lock().unwrap();
        assert_eq!(p[0].0, GRUP);
        assert_eq!(p[0].1, None, "sPRC tanpa fallback grup");
        assert_eq!(p[0].2.len(), 1);
        assert_eq!(p[0].2[0].jid, BUDI);
        assert!(p[0].2[0].teks.contains('@'));
        assert!(p[0].2[0].teks.contains("628222"));
        assert!(p[0].2[0].teks.contains("rahasia banget"));
        assert!(p[0].2[0].teks.contains('\u{200b}') || p[0].2[0].teks.contains('\u{200c}'));
        assert!(!p[0].2[0].teks.contains("Oktz."));
        assert!(p[0].2[0].mentions.contains(&BUDI.to_string()));
        assert_eq!(
            sock.hapus.lock().unwrap().as_slice(),
            [("MSG1".to_string(), ME.to_string())]
        );
    }

    #[test]
    fn sprc_hapus_pemicu_memakai_participant_wire_lid() {
        let sock = Arc::new(StubSock::default());
        let mut c = ctx("sprc", "rahasia banget @628222", sock.clone());
        c.sender = "628333@s.whatsapp.net".into();
        let r = spr(c);
        assert!(r.is_none());
        assert_eq!(
            sock.hapus.lock().unwrap().as_slice(),
            [("MSG1".to_string(), "100000000000002@lid".to_string())]
        );
    }

    #[test]
    fn sprc_remote_membalas_status() {
        let sock = Arc::new(StubSock::default());
        let r = spr(ctx(
            "sprc",
            "rahasia @628222 | 120363000000000009@g.us",
            sock.clone(),
        ));
        let t = r.text_body().unwrap_or_default();
        assert!(t.contains("120363000000000009@g.us"));
        assert!(t.contains("2"));
    }

    #[test]
    fn spra_hanya_ke_nonadmin_tanpa_fallback() {
        let sock = StubSock::dengan_meta(serde_json::json!({
            "participants": [
                {"id": ME, "phoneNumber": ME, "admin": "admin"},
                {"id": BUDI, "phoneNumber": BUDI},
                {"id": "100000000000002@lid", "phoneNumber": "628333@s.whatsapp.net"},
                {"id": "628444@s.whatsapp.net", "phoneNumber": "628444@s.whatsapp.net", "admin": "admin"}
            ]
        }));
        let c = ctx("spra", "Halo {name}!", sock.clone());
        let r = spr(c);
        assert!(r.is_none());
        let p = sock.panggilan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, GRUP);
        assert_eq!(p[0].1, None, "sPRA tanpa fallback grup");
        let jids: Vec<&str> = p[0].2.iter().map(|t| t.jid.as_str()).collect();
        assert_eq!(jids, [BUDI, "100000000000002@lid"]);
        let budi = p[0].2.iter().find(|t| t.jid == BUDI).unwrap();
        assert_eq!(budi.teks, format!("Halo @628222!{}", zw_wm()));
        assert!(budi.mentions.contains(&BUDI.to_string()));
        assert_eq!(
            sock.hapus.lock().unwrap().as_slice(),
            [("MSG1".to_string(), ME.to_string())]
        );
    }

    #[test]
    fn spra_abaikan_roster_basi_admin_baru_tidak_dapat_pesan() {
        let sock = StubSock::dengan_meta(serde_json::json!({
            "participants": [
                {"id": ME, "phoneNumber": ME},
                {"id": BUDI, "phoneNumber": BUDI, "admin": "admin"},
                {"id": "628666@s.whatsapp.net", "phoneNumber": "628666@s.whatsapp.net"}
            ]
        }));
        let c = ctx("spra", "rahasia {name}", sock.clone());
        assert!(
            !c.roster
                .participants
                .iter()
                .any(|p| p.jid == BUDI && p.is_admin)
        );
        let _ = spr(c);
        let p = sock.panggilan.lock().unwrap();
        let jids: Vec<&str> = p[0].2.iter().map(|t| t.jid.as_str()).collect();
        assert_eq!(jids, [ME, "628666@s.whatsapp.net"]);
        assert!(!jids.contains(&BUDI));
    }

    #[test]
    fn spra_abaikan_roster_basi_admin_didemote_dapat_pesan() {
        let sock = StubSock::dengan_meta(serde_json::json!({
            "participants": [
                {"id": ME, "phoneNumber": ME, "admin": "admin"},
                {"id": BUDI, "phoneNumber": BUDI}
            ]
        }));
        let mut c = ctx("spra", "rahasia {name}", sock.clone());
        c.roster.participants[1].is_admin = true;
        let _ = spr(c);
        let p = sock.panggilan.lock().unwrap();
        let jids: Vec<&str> = p[0].2.iter().map(|t| t.jid.as_str()).collect();
        assert_eq!(jids, [BUDI]);
    }

    #[test]
    fn spra_remote_meta_saring_admin_dan_superadmin() {
        let sock = Arc::new(StubSock::default());
        let r = spr(ctx(
            "spradmin",
            "rahasia {name} | 120363000000000009@g.us",
            sock.clone(),
        ));
        let t = r.text_body().unwrap_or_default();
        assert!(t.contains("120363000000000009@g.us"));
        assert!(t.contains("2"));
        let p = sock.panggilan.lock().unwrap();
        assert_eq!(p[0].1, None);
        let jids: Vec<&str> = p[0].2.iter().map(|t| t.jid.as_str()).collect();
        assert_eq!(jids, [ME, BUDI, "100000000000002@lid"]);
        assert!(!jids.contains(&"628444@s.whatsapp.net"));
        assert!(!jids.contains(&"628555@s.whatsapp.net"));
    }

    #[test]
    fn spra_tanpa_nonadmin_gagal() {
        let sock = StubSock::dengan_meta(serde_json::json!({
            "participants": [
                {"id": ME, "phoneNumber": ME, "admin": "admin"},
                {"id": BUDI, "phoneNumber": BUDI, "admin": "superadmin"}
            ]
        }));
        let c = ctx("spra", "Halo", sock.clone());
        let r = spr(c);
        let t = r.text_body().unwrap_or_default();
        assert!(t.contains("target") || t.contains("Target"));
        assert!(sock.panggilan.lock().unwrap().is_empty());
    }

    #[test]
    fn watermark_tidak_bocor_ke_help() {
        let sock = Arc::new(StubSock::default());
        let mut c = ctx("sprc", "tanpa mention", sock);
        c.mentioned.clear();
        let r = spr(c);
        let t = r.text_body().unwrap_or_default();
        assert!(t.contains("sprc"));
    }
}
