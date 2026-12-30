//! Implementasi nyata [`Sock`] di atas klien WhatsApp.
//!
//! Trait [`Sock`] sinkron, klien asinkron; jembatannya [`crate::bridge::blokir`]
//! (block_in_place di multi-thread, Handle::block_on di current-thread). Karena
//! current-thread tidak boleh memblokir worker, pemanggil di jalur itu WAJIB
//! sudah di thread blocking — lihat [`crate::bridge`].
//!
//! Bentuk JSON hasil mengikuti skema yang dibaca plugin.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use oktz_core::i18n::{self, keys::log as i18n_log};
use oktz_plugin_api::{
    AdaWhatsapp, AksiPeserta, HasilTargetGrup, Saluran, Sock, SockError, TargetGrup,
};
use serde_json::{Value, json};
use whatsapp_rust::RevokeType;
use whatsapp_rust::media::{ImageOptions, image_message};
use whatsapp_rust::prelude::*;
use whatsapp_rust::upload::{UploadOptions, UploadResponse};
use whatsapp_rust::wacore::download::MediaType;
use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::{
    ChatActivity, GroupCreateOptions, GroupMetadata, GroupParticipant, GroupParticipantOptions,
    GroupTargetedMessage, ParticipantType, ProfilePictureRequest, ProfilePictureTarget,
    ProfilePictureType,
};

/// `Sock` produksi: meneruskan panggilan sinkron plugin ke klien WhatsApp.
pub struct SockKlien {
    client: Arc<Client>,
    hub: Arc<crate::radiocall::CallHub>,
}

impl std::fmt::Debug for SockKlien {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SockKlien")
    }
}

impl SockKlien {
    pub fn baru(client: Arc<Client>) -> Arc<dyn Sock> {
        let hub = crate::radiocall::hub_untuk(&client);
        Arc::new(Self { client, hub })
    }

    /// Tunggu future dari konteks sinkron lewat [`crate::bridge::blokir`].
    fn tunggu<F: Future>(&self, fut: F) -> Result<F::Output, SockError> {
        crate::bridge::blokir(fut).map_err(SockError::baru)
    }

    /// Jalankan future `Result<T, E>`; error WhatsApp jadi pesan `SockError`.
    fn jalan<F, T, E>(&self, fut: F, konteks: &str) -> Result<T, SockError>
    where
        F: Future<Output = Result<T, E>>,
        E: std::fmt::Display,
    {
        match self.tunggu(fut)? {
            Ok(v) => Ok(v),
            Err(e) => Err(SockError::baru(format!("{konteks}: {e}"))),
        }
    }
}

/// JID sudah berbentuk teks; biarkan parser yang memutuskan valid atau tidak.
fn ke_jid(teks: &str, konteks: &str) -> Result<Jid, SockError> {
    teks.trim().parse::<Jid>().map_err(|e| {
        SockError::baru(format!(
            "{konteks}: {}",
            i18n::log_fill(
                i18n_log::SOCK_JID_INVALID,
                &[("jid", &format!("{teks:?}")), ("error", &e.to_string())]
            )
        ))
    })
}

/// Nomor polos (`628xx`, `+62 8xx`) jadi JID PN; teks ber-JID dibiarkan.
fn jid_nomor(nomor: &str, konteks: &str) -> Result<Jid, SockError> {
    if nomor.contains('@') {
        return ke_jid(nomor, konteks);
    }
    let digit: String = nomor.chars().filter(char::is_ascii_digit).collect();
    if digit.is_empty() {
        return Err(SockError::baru(format!(
            "{konteks}: {}",
            i18n::log_fill(
                i18n_log::SOCK_NO_DIGITS,
                &[("nomor", &format!("{nomor:?}"))]
            )
        )));
    }
    format!("{digit}@s.whatsapp.net")
        .parse::<Jid>()
        .map_err(|e| {
            SockError::baru(format!(
                "{konteks}: {}",
                i18n::log_fill(
                    i18n_log::SOCK_JID_INVALID,
                    &[("jid", &format!("{nomor:?}")), ("error", &e.to_string())]
                )
            ))
        })
}

/// Peran peserta dalam format JSON: `"superadmin"`, `"admin"`, atau `null`.
fn admin_kata(tipe: ParticipantType) -> Value {
    match tipe {
        ParticipantType::SuperAdmin => json!("superadmin"),
        ParticipantType::Admin => json!("admin"),
        ParticipantType::Member => Value::Null,
    }
}

fn jid_teks(j: &Option<Jid>) -> Value {
    match j {
        Some(j) => json!(j.to_string()),
        None => Value::Null,
    }
}

fn peserta_json(p: &GroupParticipant) -> Value {
    json!({
        "id": p.jid.to_string(),
        "admin": admin_kata(p.participant_type),
        "lid": jid_teks(&p.lid),
        "phoneNumber": jid_teks(&p.phone_number),
    })
}

/// Metadata grup dalam format JSON. Waktu dikali 1000 karena JSON memakai
/// milidetik, klien mengembalikan detik.
pub fn metadata_json(m: &GroupMetadata) -> Value {
    let peserta: Vec<Value> = m.participants.iter().map(peserta_json).collect();
    json!({
        "id": m.id.to_string(),
        "subject": m.subject,
        "subjectOwner": jid_teks(&m.subject_owner),
        "subjectTime": m.subject_time.map(|s| s.saturating_mul(1000)),
        "creation": m.creation_time.map(|s| s.saturating_mul(1000)),
        "owner": jid_teks(&m.creator),
        "desc": m.description,
        "descId": m.description_id,
        "descOwner": jid_teks(&m.description_owner),
        "descTime": m.description_time.map(|s| s.saturating_mul(1000)),
        "restrict": m.is_locked,
        "announce": m.is_announcement,
        "size": m.participant_count.unwrap_or(peserta.len() as u32),
        "isCommunity": m.is_parent_group,
        "isCommunityAnnounce": m.is_default_sub_group,
        "linkedParent": jid_teks(&m.parent_group_jid),
        "participants": peserta,
    })
}

/// Kelompokkan entri `readMessages` per (chat, pengirim): satu balasan hanya
/// bisa menyebut satu chat + satu pengirim.
pub fn kelompokkan_dibaca(pesan: &[Value]) -> Vec<(String, Option<String>, Vec<String>)> {
    let mut peta: BTreeMap<(String, Option<String>), Vec<String>> = BTreeMap::new();
    for entri in pesan {
        let Some(chat) = entri.get("remoteJid").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = entri.get("id").and_then(Value::as_str) else {
            continue;
        };
        let pengirim = entri
            .get("participant")
            .and_then(Value::as_str)
            .map(str::to_string);
        peta.entry((chat.to_string(), pengirim))
            .or_default()
            .push(id.to_string());
    }
    peta.into_iter()
        .map(|((chat, pengirim), id)| (chat, pengirim, id))
        .collect()
}

impl Sock for SockKlien {
    fn ada_whatsapp(&self, nomor: &[String]) -> Result<Vec<AdaWhatsapp>, SockError> {
        let jids: Vec<Jid> = nomor
            .iter()
            .map(|n| jid_nomor(n, "onWhatsApp"))
            .collect::<Result<_, _>>()?;
        let hasil = self.jalan(self.client.contacts().is_on_whatsapp(&jids), "onWhatsApp")?;

        // Balasan server tidak dijamin urut seperti permintaan.
        let mut peta: BTreeMap<String, bool> = BTreeMap::new();
        for r in &hasil {
            peta.insert(r.jid.user.as_str().to_string(), r.is_registered);
            if let Some(pn) = &r.pn_jid {
                peta.insert(pn.user.as_str().to_string(), r.is_registered);
            }
            if let Some(lid) = &r.lid {
                peta.insert(lid.user.as_str().to_string(), r.is_registered);
            }
        }
        Ok(jids
            .iter()
            .map(|j| AdaWhatsapp {
                jid: j.to_string(),
                ada: peta.get(j.user.as_str()).copied().unwrap_or(false),
            })
            .collect())
    }

    fn foto_profil(&self, jid: &str, tipe: &str) -> Result<Option<String>, SockError> {
        let j = ke_jid(jid, "profilePictureUrl")?;
        // "image" (penuh) atau "preview"; selain itu dianggap preview.
        let tipe_gambar = if tipe == "image" {
            ProfilePictureType::Full
        } else {
            ProfilePictureType::Preview
        };
        let pic = self.jalan(
            self.client.pictures().lookup(ProfilePictureRequest::new(
                ProfilePictureTarget::Contact(&j),
                tipe_gambar,
            )),
            "profilePictureUrl",
        )?;
        Ok(pic.into_found().map(|p| p.url))
    }

    fn metadata_grup(&self, jid: &str) -> Result<Value, SockError> {
        let j = ke_jid(jid, "groupMetadata")?;
        let meta = self.jalan(self.client.groups().fetch_metadata(&j), "groupMetadata")?;
        Ok(metadata_json(&meta))
    }

    fn semua_grup(&self) -> Result<Value, SockError> {
        // JSON memuat metadata penuh per grup; `list_participating` hanya
        // memberi ringkasan tanpa peserta, jadi metadata di-fetch per grup.
        let daftar = self.jalan(
            self.client.groups().list_participating(),
            "groupFetchAllParticipating",
        )?;
        let jids: Vec<Jid> = daftar.iter().map(|g| g.id.clone()).collect();
        // Tidak ada jalur batch metadata; fetch per grup cukup untuk roster bot ini.
        let mut out = serde_json::Map::new();
        for j in jids {
            match self.jalan(
                self.client.groups().fetch_metadata(&j),
                "groupFetchAllParticipating",
            ) {
                Ok(meta) => {
                    out.insert(j.to_string(), metadata_json(&meta));
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        grup = %j,
                        "{}",
                        i18n::log_text(i18n_log::SOCK_FETCH_META_FAILED)
                    );
                }
            }
        }
        Ok(Value::Object(out))
    }

    fn ubah_peserta(
        &self,
        jid: &str,
        peserta: &[String],
        aksi: AksiPeserta,
    ) -> Result<(), SockError> {
        let j = ke_jid(jid, "groupParticipantsUpdate")?;
        let anggota: Vec<Jid> = peserta
            .iter()
            .map(|p| jid_nomor(p, "groupParticipantsUpdate"))
            .collect::<Result<_, _>>()?;
        let groups = self.client.groups();
        match aksi {
            AksiPeserta::Tambah => self.jalan(
                groups.add_participants(&j, &anggota),
                "groupParticipantsUpdate",
            )?,
            AksiPeserta::Keluar => self.jalan(
                groups.remove_participants(&j, &anggota),
                "groupParticipantsUpdate",
            )?,
            AksiPeserta::Naikkan => self.jalan(
                groups.promote_participants(&j, &anggota),
                "groupParticipantsUpdate",
            )?,
            AksiPeserta::Turunkan => self.jalan(
                groups.demote_participants(&j, &anggota),
                "groupParticipantsUpdate",
            )?,
        };
        Ok(())
    }

    fn set_foto_profil(&self, jid: &str, isi: &[u8]) -> Result<(), SockError> {
        let j = ke_jid(jid, "updateProfilePicture")?;
        if j.is_group() {
            self.jalan(
                self.client.groups().set_profile_picture(&j, isi.to_vec()),
                "updateProfilePicture",
            )?;
        } else {
            // Klien hanya bisa mengubah foto profil sendiri.
            self.jalan(
                self.client.profile().set_profile_picture(isi.to_vec()),
                "updateProfilePicture",
            )?;
        }
        Ok(())
    }

    fn keluar_grup(&self, jid: &str) -> Result<(), SockError> {
        let j = ke_jid(jid, "groupLeave")?;
        self.jalan(self.client.groups().leave(j), "groupLeave")
    }

    fn kode_undangan(&self, jid: &str) -> Result<String, SockError> {
        let j = ke_jid(jid, "groupInviteCode")?;
        self.jalan(
            self.client.groups().get_invite_link(j, false),
            "groupInviteCode",
        )
    }

    fn info_undangan(&self, kode: &str) -> Result<Value, SockError> {
        let meta = self.jalan(
            self.client.groups().get_invite_info(kode),
            "groupGetInviteInfo",
        )?;
        Ok(metadata_json(&meta))
    }

    fn buat_grup(&self, subjek: &str, peserta: &[String]) -> Result<Value, SockError> {
        let mut opsi = GroupCreateOptions::new(subjek);
        for p in peserta {
            opsi =
                opsi.with_participant(GroupParticipantOptions::new(jid_nomor(p, "groupCreate")?));
        }
        let hasil = self.jalan(self.client.groups().create_group(opsi), "groupCreate")?;
        Ok(metadata_json(&hasil.metadata))
    }

    fn terima_undangan(&self, kode: &str) -> Result<String, SockError> {
        let hasil = self.jalan(
            self.client.groups().join_with_invite_code(kode),
            "groupAcceptInvite",
        )?;
        Ok(hasil.group_jid().to_string())
    }

    fn tandai_dibaca(&self, pesan: &[Value]) -> Result<(), SockError> {
        for (chat, pengirim, ids) in kelompokkan_dibaca(pesan) {
            let c = ke_jid(&chat, "readMessages")?;
            let p = pengirim
                .as_deref()
                .map(|s| ke_jid(s, "readMessages"))
                .transpose()?;
            let teks: Vec<&str> = ids.iter().map(String::as_str).collect();
            self.jalan(
                self.client.mark_as_read(&c, p.as_ref(), &teks),
                "readMessages",
            )?;
        }
        Ok(())
    }

    fn presence(&self, jenis: &str, jid: &str) -> Result<(), SockError> {
        let j = ke_jid(jid, "sendPresenceUpdate")?;
        match jenis {
            "available" => self.jalan(self.client.presence().set_available(), "sendPresenceUpdate"),
            "unavailable" => self.jalan(
                self.client.presence().set_unavailable(),
                "sendPresenceUpdate",
            ),
            "composing" => self.jalan(
                self.client.chatstate().send_composing(&j),
                "sendPresenceUpdate",
            ),
            "recording" => self.jalan(
                self.client.chatstate().send_recording(&j),
                "sendPresenceUpdate",
            ),
            "paused" => self.jalan(
                self.client.chatstate().send(&j, ChatActivity::Idle),
                "sendPresenceUpdate",
            ),
            lain => Err(SockError::baru(format!(
                "sendPresenceUpdate: {}",
                i18n::log_fill(
                    i18n_log::SOCK_PRESENCE_UNKNOWN,
                    &[("kind", &format!("{lain:?}"))]
                )
            ))),
        }
    }

    fn status_teks(&self, jid: &str) -> Result<Value, SockError> {
        let j = ke_jid(jid, "fetchStatus")?;
        let peta = self.jalan(
            self.client
                .contacts()
                .get_user_info(std::slice::from_ref(&j)),
            "fetchStatus",
        )?;
        // `setAt` tidak dikirim server lewat usync; tetap ada sebagai null.
        let status = peta
            .values()
            .next()
            .and_then(|u| u.status.clone())
            .map(Value::String)
            .unwrap_or(Value::Null);
        Ok(json!({"status": status, "setAt": Value::Null}))
    }

    fn nama_kontak(&self, _jid: &str) -> Result<String, SockError> {
        // Nama kontak tidak disimpan klien ini; lebih baik error daripada
        // mengarang nama.
        Err(SockError::baru(
            i18n::log_text(i18n_log::SOCK_NO_CONTACT_STORE).to_string(),
        ))
    }

    fn profil_bisnis(&self, jid: &str) -> Result<Option<Value>, SockError> {
        let j = ke_jid(jid, "getBusinessProfile")?;
        let profil = self.jalan(self.client.get_business_profile(&j), "getBusinessProfile")?;
        match profil {
            Some(p) => serde_json::to_value(&p).map(Some).map_err(|e| {
                SockError::baru(i18n::log_fill(
                    i18n_log::SOCK_BIZ_SERIALIZE_FAILED,
                    &[("error", &e.to_string())],
                ))
            }),
            None => Ok(None),
        }
    }

    /// `sock.updateProfileStatus(status)` — bio bot sendiri (`features/profile.rs:55`).
    fn set_bio(&self, status: &str) -> Result<(), SockError> {
        self.jalan(
            self.client.profile().set_status_text(status),
            "updateProfileStatus",
        )
    }

    /// `sock.updateProfileName(nama)` — push name bot (`features/profile.rs:77`).
    fn set_nama(&self, nama: &str) -> Result<(), SockError> {
        self.jalan(
            async { self.client.profile().set_push_name(nama).await.map(|_| ()) },
            "updateProfileName",
        )
    }

    /// `sock.removeProfilePicture()` — foto profil bot sendiri
    /// (`features/profile.rs:137`).
    fn hapus_foto_bot(&self) -> Result<(), SockError> {
        // `SetProfilePictureResponse` tidak diekspor publik; nilai identitas
        // diambil tanpa menyebut tipenya.
        let resp = self.jalan(
            self.client.profile().remove_profile_picture(),
            "removeProfilePicture",
        )?;
        let _ = resp.id;
        Ok(())
    }

    /// `sock.updateBlockStatus(jid, "block" | "unblock")`
    /// (`features/blocking.rs:60/72`).
    fn blokir(&self, jid: &str, blokir: bool) -> Result<(), SockError> {
        let j = ke_jid(jid, "updateBlockStatus")?;
        if blokir {
            self.jalan(self.client.blocking().block(&j), "block")
        } else {
            self.jalan(self.client.blocking().unblock(&j), "unblock")
        }
    }

    fn hapus_pesan(
        &self,
        chat: &str,
        message_id: &str,
        participant: &str,
        from_me: bool,
    ) -> Result<(), SockError> {
        // Pesan bot sendiri = `RevokeType::Sender`, pesan orang lain = `Admin`.
        let to = ke_jid(chat, "sendMessage{delete}")?;
        let tipe = if from_me {
            RevokeType::Sender
        } else {
            RevokeType::Admin {
                original_sender: ke_jid(participant, "sendMessage{delete}")?,
            }
        };
        self.jalan(
            async {
                self.client
                    .revoke_message_raw(to, message_id, tipe)
                    .await
                    .map(|_| ())
            },
            "sendMessage{delete}",
        )
    }

    fn kirim_ke(&self, jid: &str, teks: &str) -> Result<(), SockError> {
        let j = ke_jid(jid, "sendMessage")?;
        self.jalan(
            async {
                self.client
                    .send(SendRequest::new(&j, wa::Message::text(teks)))
                    .await
                    .map(|_| ())
            },
            "sendMessage",
        )
    }

    fn jid_saluran(&self, id_atau_kode: &str) -> Result<String, SockError> {
        let nl = self.client.newsletter();
        let meta = match id_atau_kode.parse::<Jid>() {
            Ok(j) => self.jalan(nl.get_metadata(&j), "newsletterMetadata")?,
            Err(_) => self.jalan(
                nl.get_metadata_by_invite(id_atau_kode),
                "newsletterMetadata",
            )?,
        };
        Ok(meta.jid.to_string())
    }

    fn semua_saluran(&self) -> Result<Vec<Saluran>, SockError> {
        let daftar = self.jalan(
            self.client.newsletter().list_subscribed(),
            "newsletterListSubscribed",
        )?;
        Ok(daftar
            .into_iter()
            .map(|m| Saluran {
                jid: m.jid.to_string(),
                nama: m.name,
                member: m.subscriber_count,
            })
            .collect())
    }

    fn kirim_grup_target(
        &self,
        grup: &str,
        publik: Option<&str>,
        target: &[TargetGrup],
    ) -> Result<HasilTargetGrup, SockError> {
        let group = ke_jid(grup, "groupTargeted")?;
        if target.is_empty() {
            return Err(SockError::baru("groupTargeted: target kosong"));
        }
        let mut daftar = Vec::with_capacity(target.len());
        for t in target {
            daftar.push((ke_jid(&t.jid, "groupTargeted")?, t.clone()));
        }
        let client = self.client.clone();
        let publik = publik.map(str::to_string);
        let hasil = self.tunggu(async move {
            let fallback = publik.map(wa::Message::text);
            let mut pesan = Vec::with_capacity(daftar.len());
            let mut cache_upload: Vec<(Vec<u8>, UploadResponse)> = Vec::new();
            for (jid, t) in daftar {
                let ci = if t.mentions.is_empty() {
                    None
                } else {
                    let mut c = wa::ContextInfo::default();
                    c.mentioned_jid = t.mentions.clone();
                    Some(c)
                };
                let teks_polos = || match &ci {
                    Some(c) => wa::Message::text_with_context(t.teks.clone(), c.clone()),
                    None => wa::Message::text(t.teks.clone()),
                };
                let mut message = teks_polos();
                if let Some(bytes) = t.gambar {
                    let upload =
                        if let Some((_, up)) = cache_upload.iter().find(|(b, _)| b == &bytes) {
                            Ok(up.clone())
                        } else {
                            match client
                                .upload(bytes.clone(), MediaType::Image, UploadOptions::default())
                                .await
                            {
                                Ok(up) => {
                                    cache_upload.push((bytes, up.clone()));
                                    Ok(up)
                                }
                                Err(e) => Err(e),
                            }
                        };
                    if let Ok(up) = upload {
                        let mut opts = ImageOptions::default().with_caption(t.teks.clone());
                        if let Some(c) = &ci {
                            opts = opts.with_context_info(Box::new(c.clone()));
                        }
                        message = image_message(up, opts);
                    }
                }
                pesan.push(GroupTargetedMessage {
                    recipient: jid,
                    message,
                });
            }
            let res = client
                .send_group_targeted(&group, fallback, pesan)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(HasilTargetGrup {
                perangkat: res.device_count,
            })
        })?;
        hasil.map_err(SockError::baru)
    }

    fn mulai_voice_chat(&self, group: &str, target: &str) -> Result<(), SockError> {
        self.jalan(self.hub.mulai(group, target), "voiceChat")
    }

    fn auto_join_voice_chat(&self, group: &str, aktif: bool) -> Result<(), SockError> {
        self.hub.atur_auto_join(group, aktif);
        Ok(())
    }

    fn putar_voice_chat(&self, group: &str, pcm: Vec<i16>, judul: &str) -> Result<(), SockError> {
        self.jalan(self.hub.putar(group, pcm, judul), "voiceChatPlay")
    }

    fn hentikan_voice_chat(&self, group: &str) -> Result<bool, SockError> {
        self.tunggu(self.hub.hentikan(group))
    }

    fn status_voice_chat(&self, group: &str) -> Result<Option<String>, SockError> {
        Ok(self.hub.status(group))
    }

    fn log_voice_chat(&self) -> Result<String, SockError> {
        Ok(self.hub.log_teks())
    }

    fn catat_voice_chat(&self, teks: &str) -> Result<(), SockError> {
        self.hub.catat(teks);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_kata_memakai_label_wire() {
        assert_eq!(admin_kata(ParticipantType::SuperAdmin), json!("superadmin"));
        assert_eq!(admin_kata(ParticipantType::Admin), json!("admin"));
        assert_eq!(admin_kata(ParticipantType::Member), Value::Null);
    }

    #[test]
    fn jid_nomor_menerima_format_bebas_dan_jid() {
        assert_eq!(
            jid_nomor("+62 812-345", "t").unwrap().to_string(),
            "62812345@s.whatsapp.net"
        );
        assert_eq!(
            jid_nomor("62812345@s.whatsapp.net", "t")
                .unwrap()
                .to_string(),
            "62812345@s.whatsapp.net"
        );
        assert!(jid_nomor("bukan nomor", "t").is_err());
    }

    #[test]
    fn kelompokkan_dibaca_menyatukan_id_per_chat_dan_pengirim() {
        let pesan = vec![
            json!({"remoteJid": "6281@g.us", "id": "A", "participant": "6282@s.whatsapp.net"}),
            json!({"remoteJid": "6281@g.us", "id": "B", "participant": "6282@s.whatsapp.net"}),
            json!({"remoteJid": "6281@g.us", "id": "C", "participant": "6283@s.whatsapp.net"}),
            json!({"remoteJid": "6282@s.whatsapp.net", "id": "D"}),
            json!({"remoteJid": "6282@s.whatsapp.net"}),
        ];
        let hasil = kelompokkan_dibaca(&pesan);
        assert_eq!(hasil.len(), 3);
        assert!(hasil.contains(&(
            "6281@g.us".to_string(),
            Some("6282@s.whatsapp.net".to_string()),
            vec!["A".to_string(), "B".to_string()]
        )));
        assert!(hasil.contains(&(
            "6281@g.us".to_string(),
            Some("6283@s.whatsapp.net".to_string()),
            vec!["C".to_string()]
        )));
        assert!(hasil.contains(&(
            "6282@s.whatsapp.net".to_string(),
            None,
            vec!["D".to_string()]
        )));
    }
}
