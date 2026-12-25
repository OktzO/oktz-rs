//! Lapisan WhatsApp produksi. Kode di sini dipromosikan dari spike yang sudah
//! terverifikasi end-to-end (impor 514/514 sesi, decrypt pesan nyata, tombol
//! WA ter-render). Spike di `rust-spike/` adalah throwaway; ini yang dipakai bot.

// Future `set_push_name` sangat dalam (app-state mutation); batasi recursion
// limit supaya compute layout-nya selesai.
#![recursion_limit = "256"]

pub mod ban;
pub mod boot;
pub mod bot;
pub(crate) mod bridge;
pub mod cards;
pub mod creds;
pub mod grup_event;
pub mod jadibot;
pub mod media_fetch;
pub mod observability;
pub mod pairing;
pub mod pairing_run;
pub mod pesan_grup;
pub mod pipeline;
pub mod pipeline_gate;
pub mod radiocall;
pub mod reply_variant;
pub(crate) mod retry_quarantine;
pub mod tabel;
// Builder wire balasan rich (V2, list, AIRich, prepared rich).
pub mod rich;
pub mod rss;
pub mod session_cleanup;
pub mod sock_client;
pub mod turso_backup;
pub mod ui;

pub use bot::{build_device, connect_device, connect_device_managed, prepare_store};
pub use cards::{biz_node, build_card, build_list};
pub use creds::{DeviceMapping, inspect_creds};
pub use pipeline::ReplyTarget;
pub use pipeline::{
    ClientSender, Dedup, Identity, LegacyRemote, MessageSender, MigrationReport, Outcome,
    PendingMedia, Pipeline, PipelineError, RemoteStoreRow, RosterSource, SendBox, SendBoxRoster,
    StoreContext, load_remote_legacy, migrate_legacy_db, normalize_user_key,
};
pub use pipeline_gate::GateState;
pub use whatsapp_rust::RunCompletionReason;
pub use whatsapp_rust::bot::{BotHandle, BotRunOutcome};

// Re-export untuk konsumen (oktz-bin) supaya tidak perlu depend ke whatsapp-rust langsung.
pub use whatsapp_rust::prelude::{InboundMessage, MessageInfo};
pub use whatsapp_rust::types::message::MessageSource;
pub use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
pub use whatsapp_rust::wacore_binary::Node;
pub use whatsapp_rust::waproto::whatsapp::{Message, MessageKey};
// Oneof `interactiveMessage` — dipakai consumer (test integrasi) untuk
// memeriksa tombol native-flow yang benar-benar terkirim.
pub use whatsapp_rust::waproto::whatsapp::message::interactive_message::InteractiveMessage as ImOneof;
pub use whatsapp_rust::{Jid, SendOptions, SendRequest};
