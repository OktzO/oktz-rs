use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub mod keys {
    pub mod sys {
        pub const SYS_SUCCESS: &str = "sys.success";
        pub const SYS_ERROR: &str = "sys.error";
        pub const SYS_OWNER_ONLY: &str = "sys.owner_only";
        pub const SYS_PREMIUM_ONLY: &str = "sys.premium_only";
        pub const SYS_GROUP_ONLY: &str = "sys.group_only";
        pub const SYS_PRIVATE_ONLY: &str = "sys.private_only";
        pub const SYS_ADMIN_ONLY: &str = "sys.admin_only";
        pub const SYS_BOT_ADMIN_ONLY: &str = "sys.bot_admin_only";
        pub const SYS_COOLDOWN: &str = "sys.cooldown";
        pub const SYS_ENERGI_EXCEEDED: &str = "sys.energi_exceeded";
        pub const SYS_ENERGI_DENIED: &str = "sys.energi_denied";
        pub const SYS_LIMIT_DEDUCTED: &str = "sys.limit_deducted";
        pub const SYS_BANNED: &str = "sys.banned";
        pub const SYS_REJECT_CALL: &str = "sys.reject_call";
        pub const SYS_GAME_DISABLED: &str = "sys.game_disabled";
        pub const SYS_RPG_DISABLED: &str = "sys.rpg_disabled";
        pub const SYS_NSFW_DISABLED: &str = "sys.nsfw_disabled";
        pub const SYS_PARTNER_ONLY: &str = "sys.partner_only";
        pub const SYS_ERROR_TEMPLATE: &str = "sys.error_template";
        pub const SYS_AFK: &str = "sys.afk";
        pub const SYS_ONLY_GROUP: &str = "sys.only_group";
        pub const SYS_LANG_STATUS: &str = "sys.lang_status";
        pub const SYS_LANG_SET: &str = "sys.lang_set";
        pub const SYS_LANG_INVALID: &str = "sys.lang_invalid";
        pub const SYS_LANG_RESET: &str = "sys.lang_reset";
        pub const SYS_PLUGIN_ERROR: &str = "sys.plugin_error";
    }
    pub mod log {
        pub const REPLY: &str = "log.ui.reply";
        pub const STATUS_SENT: &str = "log.ui.sent";
        pub const STATUS_FAILED: &str = "log.ui.failed";
        pub const MAIN_DB_NOT_UTF8: &str = "log.main.db_not_utf8";
        pub const MAIN_USAGE_PAIR_CODE: &str = "log.main.usage_pair_code";
        pub const MAIN_NUMBER_EMPTY: &str = "log.main.number_empty";
        pub const MAIN_SETTINGS_DEFAULT: &str = "log.main.settings_default";
        pub const MAIN_STORE_OPENED: &str = "log.main.store_opened";
        pub const MAIN_PLUGINS_LOADED: &str = "log.main.plugins_loaded";
        pub const MAIN_CATEGORY: &str = "log.main.category";
        pub const MAIN_SIGTERM_FAILED: &str = "log.main.sigterm_failed";
        pub const MAIN_SESSION_LOADED: &str = "log.main.session_loaded";
        pub const MAIN_SETTINGS_ARG: &str = "log.main.settings_arg";
        pub const MAIN_DEVICE_CONNECTED: &str = "log.main.device_connected";
        pub const MAIN_FINISHED: &str = "log.main.finished";
        pub const MAIN_JEMALLOC_BG_FAILED: &str = "log.main.jemalloc_bg_failed";
        pub const MAIN_JEMALLOC_DECAY: &str = "log.main.jemalloc_decay";
        pub const MAIN_JEMALLOC_CTL_FAILED: &str = "log.main.jemalloc_ctl_failed";
        pub const MAIN_AUTO_RECONNECT_DISABLED: &str = "log.main.auto_reconnect_disabled";
        pub const MAIN_WA_STOPPED_SEBAB: &str = "log.main.wa_stopped_sebab";
        pub const MAIN_WA_STOPPED_OTHER: &str = "log.main.wa_stopped_other";
        pub const MAIN_WA_STOPPED_UNEXPECTED: &str = "log.main.wa_stopped_unexpected";
        pub const BOT_CONFIG_READ_FAILED: &str = "log.bot.config_read_failed";
        pub const BOT_OWNER_READ_FAILED: &str = "log.bot.owner_read_failed";
        pub const BOT_SETTINGS_OPEN_FAILED: &str = "log.bot.settings_open_failed";
        pub const BOT_TURSO_SEED: &str = "log.bot.turso_seed";
        pub const BOT_TURSO_RESTORE: &str = "log.bot.turso_restore";
        pub const BOT_TURSO_MANUAL: &str = "log.bot.turso_manual";
        pub const BOT_DB_REUSED: &str = "log.bot.db_reused";
        pub const BOT_IDENT_WRITE_FAILED: &str = "log.bot.ident_write_failed";
        pub const BOT_TURSO_SESSION_STORED: &str = "log.bot.turso_session_stored";
        pub const BOT_TURSO_ENSURE_TABLES_FAILED: &str = "log.bot.turso_ensure_tables_failed";
        pub const BOT_TURSO_BOOT_SYNC_FAILED: &str = "log.bot.turso_boot_sync_failed";
        pub const BOT_TURSO_SNAPSHOT_FAILED: &str = "log.bot.turso_snapshot_failed";
        pub const BOT_TURSO_CONNECT_FAILED: &str = "log.bot.turso_connect_failed";
        pub const BOT_TURSO_ENSURE_TABLES_FLUSH_FAILED: &str =
            "log.bot.turso_ensure_tables_flush_failed";
        pub const BOT_TURSO_FLUSH_FAILED: &str = "log.bot.turso_flush_failed";
        pub const BOT_TURSO_SNAPSHOT_RETRY_FAILED: &str = "log.bot.turso_snapshot_retry_failed";
        pub const BOT_TURSO_CONNECT_FLUSH_FAILED: &str = "log.bot.turso_connect_flush_failed";
        pub const BOT_TURSO_SESSION_CHANGED: &str = "log.bot.turso_session_changed";
        pub const BOT_TURSO_CREDS_UNREADABLE: &str = "log.bot.turso_creds_unreadable";
        pub const BOT_TURSO_FILES_FAILED: &str = "log.bot.turso_files_failed";
        pub const BOT_TURSO_FILES_RESTORED: &str = "log.bot.turso_files_restored";
        pub const BOT_TURSO_FINAL_FAILED: &str = "log.bot.turso_final_failed";
        pub const BOT_TURSO_FINAL_DONE: &str = "log.bot.turso_final_done";
        pub const BOT_STORE_TC_PRUNED: &str = "log.bot.store_tc_pruned";
        pub const BOT_STORE_TC_PRUNE_FAILED: &str = "log.bot.store_tc_prune_failed";
        pub const BOT_SESSION_PRUNE_FAILED: &str = "log.bot.session_prune_failed";
        pub const BOT_STORE_MAINTENANCE_FAILED: &str = "log.bot.store_maintenance_failed";
        pub const BOT_PIPELINE_INACTIVE: &str = "log.bot.pipeline_inactive";
        pub const BOT_PIPELINE_READY: &str = "log.bot.pipeline_ready";
        pub const BOT_JID_ERROR: &str = "log.bot.jid_error";
        pub const BOT_CREDS_ACCOUNT_INCOMPLETE: &str = "log.bot.creds_account_incomplete";
        pub const BOT_CREDS_NO_ACCOUNT: &str = "log.bot.creds_no_account";
        pub const PAIRING_401_GRACE: &str = "log.pairing.401_grace";
        pub const PAIRING_TRUSTED_BEFORE_READY: &str = "log.pairing.trusted_before_ready";
        pub const PAIRING_NO_ARTIFACTS: &str = "log.pairing.no_artifacts";
        pub const PAIRING_PURGED: &str = "log.pairing.purged";
        pub const PAIRING_MARKER_FAILED: &str = "log.pairing.marker_failed";
        pub const PAIRING_NO_PURGE: &str = "log.pairing.no_purge";
        pub const PAIRING_GRACE_EXPIRED: &str = "log.pairing.grace_expired";
        pub const PAIRING_PROCESSED: &str = "log.pairing.processed";
        pub const PAIRING_REJECTED: &str = "log.pairing.rejected";
        pub const PAIRING_RETRY_GRACE: &str = "log.pairing.retry_grace";
        pub const PAIRING_CONN_REJECTED: &str = "log.pairing.conn_rejected";
        pub const PAIRING_CONN_REJECTED_DETAIL: &str = "log.pairing.conn_rejected_detail";
        pub const PAIRING_STREAM_REPLACED: &str = "log.pairing.stream_replaced";
        pub const PAIRING_CLIENT_OUTDATED: &str = "log.pairing.client_outdated";
        pub const PAIRING_CLIENT_OUTDATED_UI: &str = "log.pairing.client_outdated_ui";
        pub const PAIRING_TEMP_BAN: &str = "log.pairing.temp_ban";
        pub const PAIRING_TEMP_BAN_UI: &str = "log.pairing.temp_ban_ui";
        pub const PAIRING_NO_DIGITS: &str = "log.pairing.no_digits";
        pub const PAIRING_SOCKET_TIMEOUT: &str = "log.pairing.socket_timeout";
        pub const PAIRING_PAIR_CODE_FAILED: &str = "log.pairing.pair_code_failed";
        pub const PAIRING_TURSO_PURGE_CONNECT_FAILED: &str =
            "log.pairing.turso_purge_connect_failed";
        pub const PAIRING_TURSO_PURGE_ENSURE_FAILED: &str = "log.pairing.turso_purge_ensure_failed";
        pub const PAIRING_TURSO_SESSION_DELETED: &str = "log.pairing.turso_session_deleted";
        pub const PAIRING_TURSO_PURGE_EMPTY: &str = "log.pairing.turso_purge_empty";
        pub const PAIRING_TURSO_PURGE_DELETE_FAILED: &str = "log.pairing.turso_purge_delete_failed";
        pub const PAIRING_DEVICE_READ_FAILED: &str = "log.pairing.device_read_failed";
        pub const PAIRING_DEVICE_INCOMPLETE: &str = "log.pairing.device_incomplete";
        pub const PAIRING_CREDS_DIR_FAILED: &str = "log.pairing.creds_dir_failed";
        pub const PAIRING_CREDS_WRITE_FAILED: &str = "log.pairing.creds_write_failed";
        pub const PAIRING_CREDS_EXPORTED: &str = "log.pairing.creds_exported";
        pub const PAIRING_CREDS_SERIALIZE_FAILED: &str = "log.pairing.creds_serialize_failed";
        pub const PAIRING_CREDS_PUBKEY_UNREADABLE: &str = "log.pairing.creds_pubkey_unreadable";
        pub const PAIRING_CREDS_IDENT_WRITE_FAILED: &str = "log.pairing.creds_ident_write_failed";
        pub const PAIRING_PAIR_CODE_ISSUED: &str = "log.pairing.pair_code_issued";
        pub const PAIRING_CREDS_STORE_OPEN_FAILED: &str = "log.pairing.creds_store_open_failed";
        pub const PAIRING_THROTTLED: &str = "log.pairing.throttled";
        pub const PAIRING_UNCONFIRMED: &str = "log.pairing.unconfirmed";
        pub const PAIRING_FAILED_DETAIL: &str = "log.pairing.failed_detail";
        pub const PAIRING_TIMEOUT_UNCONFIRMED: &str = "log.pairing.timeout_unconfirmed";
        pub const PAIRING_QR_TIMEOUT: &str = "log.pairing.qr_timeout";
        pub const JADIBOT_LOGOUT_TIMEOUT: &str = "log.jadibot.logout_timeout";
        pub const JADIBOT_SHUTDOWN_TIMEOUT: &str = "log.jadibot.shutdown_timeout";
        pub const JADIBOT_STORE_RELEASE_TIMEOUT: &str = "log.jadibot.store_release_timeout";
        pub const JADIBOT_RMDIR_FAILED: &str = "log.jadibot.rmdir_failed";
        pub const JADIBOT_TURSO_DELETE_FAILED: &str = "log.jadibot.turso_delete_failed";
        pub const JADIBOT_TURSO_CONN_FAILED: &str = "log.jadibot.turso_conn_failed";
        pub const JADIBOT_CONN_FAILED_UI: &str = "log.jadibot.conn_failed_ui";
        pub const JADIBOT_MIGRATION_FAILED: &str = "log.jadibot.migration_failed";
        pub const JADIBOT_CLEANUP_FAILED: &str = "log.jadibot.cleanup_failed";
        pub const JADIBOT_SAVE_SESSION_FAILED: &str = "log.jadibot.save_session_failed";
        pub const JADIBOT_DELETE_SESSION_FAILED: &str = "log.jadibot.delete_session_failed";
        pub const JADIBOT_MIGRATION_FAILED_ENTRY: &str = "log.jadibot.migration_failed_entry";
        pub const JADIBOT_NO_CREDS: &str = "log.jadibot.no_creds";
        pub const JADIBOT_RESTORE_FAILED: &str = "log.jadibot.restore_failed";
        pub const JADIBOT_NOT_READY: &str = "log.jadibot.not_ready";
        pub const JADIBOT_RESTORE_GONE: &str = "log.jadibot.restore_gone";
        pub const JADIBOT_START_FAILED: &str = "log.jadibot.start_failed";
        pub const JADIBOT_NO_TOKIO: &str = "log.jadibot.no_tokio";
        pub const JADIBOT_WA_REJECTED: &str = "log.jadibot.wa_rejected";
        pub const JADIBOT_ALREADY_CONNECTED: &str = "log.jadibot.already_connected";
        pub const JADIBOT_CODE_NOT_ISSUED: &str = "log.jadibot.code_not_issued";
        pub const JADIBOT_MEM_GUARD: &str = "log.jadibot.mem_guard";
        pub const JADIBOT_CLEANUP_FAILED_SCOPE: &str = "log.jadibot.cleanup_failed_scope";
        pub const JADIBOT_CLEANUP_EXPIRED_FAILED: &str = "log.jadibot.cleanup_expired_failed";
        pub const JADIBOT_CANCELLED: &str = "log.jadibot.cancelled";
        pub const JADIBOT_FAILED: &str = "log.jadibot.failed";
        pub const JADIBOT_FAILED_DETAIL: &str = "log.jadibot.failed_detail";
        pub const JADIBOT_CODE_EXPIRED: &str = "log.jadibot.code_expired";
        pub const JADIBOT_PREP_FAILED: &str = "log.jadibot.prep_failed";
        pub const JADIBOT_TIMEOUT: &str = "log.jadibot.timeout";
        pub const JADIBOT_DEREG_FAILED: &str = "log.jadibot.dereg_failed";
        pub const JADIBOT_LOGOUT_UNCONFIRMED: &str = "log.jadibot.logout_unconfirmed";
        pub const JADIBOT_NOTIF_FAILED: &str = "log.jadibot.notif_failed";
        pub const JADIBOT_CLEANUP_PAIRING_FAILED: &str = "log.jadibot.cleanup_pairing_failed";
        pub const JADIBOT_CONN_OPEN_FAILED: &str = "log.jadibot.conn_open_failed";
        pub const JADIBOT_PAIRING_EXPIRED: &str = "log.jadibot.pairing_expired";
        pub const JADIBOT_NOTIF_UI: &str = "log.jadibot.notif_ui";
        pub const JADIBOT_LIMIT_GLOBAL: &str = "log.jadibot.limit_global";
        pub const JADIBOT_LIMIT_USER: &str = "log.jadibot.limit_user";
        pub const JADIBOT_NOMOR_BENTROK: &str = "log.jadibot.nomor_bentrok";
        pub const JADIBOT_PREMIUM_ONLY: &str = "log.jadibot.premium_only";
        pub const JADIBOT_NOT_READY_PAIR: &str = "log.jadibot.not_ready_pair";
        pub const JADIBOT_RATE_LIMIT: &str = "log.jadibot.rate_limit";
        pub const JADIBOT_START_FAILED_DETAIL: &str = "log.jadibot.start_failed_detail";
        pub const PIPELINE_OPEN_FAILED: &str = "log.pipeline.open_failed";
        pub const PIPELINE_WRITE_FAILED: &str = "log.pipeline.write_failed";
        pub const PIPELINE_SET_USER_FAILED: &str = "log.pipeline.set_user_failed";
        pub const PIPELINE_SET_GROUP_FAILED: &str = "log.pipeline.set_group_failed";
        pub const PIPELINE_SETTING_FAILED: &str = "log.pipeline.setting_failed";
        pub const PIPELINE_STIKER_WIRE: &str = "log.pipeline.stiker_wire";
        pub const PIPELINE_STICKER_SKIP: &str = "log.pipeline.sticker_skip";
        pub const PIPELINE_THUMB_IMAGE_FALLBACK: &str = "log.pipeline.thumb_image_fallback";
        pub const PIPELINE_THUMB_VIDEO_FALLBACK: &str = "log.pipeline.thumb_video_fallback";
        pub const PIPELINE_EXPIRED_SWEEP_FAILED: &str = "log.pipeline.expired_sweep_failed";
        pub const PIPELINE_JADIBOT_EXPIRED_FAILED: &str = "log.pipeline.jadibot_expired_failed";
        pub const PIPELINE_CARD_FALLBACK: &str = "log.pipeline.card_fallback";
        pub const PIPELINE_REACT_THROTTLED: &str = "log.pipeline.react_throttled";
        pub const PIPELINE_REACT_FAILED: &str = "log.pipeline.react_failed";
        pub const PIPELINE_CARD_EDIT_FAILED: &str = "log.pipeline.card_edit_failed";
        pub const PIPELINE_ANTISPAM_KICK_FAILED: &str = "log.pipeline.antispam_kick_failed";
        pub const PIPELINE_ANTISPAM_DELETE_FAILED: &str = "log.pipeline.antispam_delete_failed";
        pub const PIPELINE_ANTISPAM_WARN_SEND_FAILED: &str =
            "log.pipeline.antispam_warn_send_failed";
        pub const PIPELINE_ANTISPAM_WARN_RENDER_FAILED: &str =
            "log.pipeline.antispam_warn_render_failed";
        pub const PIPELINE_FORBIDDEN_DELETE_FAILED: &str = "log.pipeline.forbidden_delete_failed";
        pub const PIPELINE_ANTISPR_DETECTED: &str = "log.pipeline.antispr_detected";
        pub const PIPELINE_ANTISPR_DELETED: &str = "log.pipeline.antispr_deleted";
        pub const PIPELINE_ANTISPR_DELETE_FAILED: &str = "log.pipeline.antispr_delete_failed";
        pub const PIPELINE_ANTISPR_SKIPPED: &str = "log.pipeline.antispr_skipped";
        pub const PIPELINE_GROUP_DECRYPT_FAILED: &str = "log.pipeline.group_decrypt_failed";
        pub const PIPELINE_GROUP_KICK_FAILED: &str = "log.pipeline.group_kick_failed";
        pub const PIPELINE_ROSTER_FETCH_FAILED: &str = "log.pipeline.roster_fetch_failed";
        pub const PIPELINE_MUTATION_ANSWER_FAILED: &str = "log.pipeline.mutation_answer_failed";
        pub const PIPELINE_MUTATION_PLUGIN_FAILED: &str = "log.pipeline.mutation_plugin_failed";
        pub const PIPELINE_ERROR_SEND_FAILED: &str = "log.pipeline.error_send_failed";
        pub const PIPELINE_ERROR_RENDER_FAILED: &str = "log.pipeline.error_render_failed";
        pub const PIPELINE_MSG_FAILED: &str = "log.pipeline.msg_failed";
        pub const PIPELINE_GROUP_UPDATE_FAILED: &str = "log.pipeline.group_update_failed";
        pub const PIPELINE_EXP_FLUSH_FAILED: &str = "log.pipeline.exp_flush_failed";
        pub const PIPELINE_LEVELUP_WRITE_FAILED: &str = "log.pipeline.levelup_write_failed";
        pub const PIPELINE_LEVELUP_SEND_FAILED: &str = "log.pipeline.levelup_send_failed";
        pub const PIPELINE_LEVELUP_RENDER_FAILED: &str = "log.pipeline.levelup_render_failed";
        pub const PIPELINE_ANTICULIK_LEAVE: &str = "log.pipeline.anticulik_leave";
        pub const PIPELINE_GROUP_JOINED: &str = "log.pipeline.group_joined";
        pub const PIPELINE_BANNER_SKIPPED: &str = "log.pipeline.banner_skipped";
        pub const PIPELINE_SEWA_LEAVE: &str = "log.pipeline.sewa_leave";
        pub const PIPELINE_SALAM_TYPE_UNKNOWN: &str = "log.pipeline.salam_type_unknown";
        pub const PIPELINE_GROUP_META_FAILED: &str = "log.pipeline.group_meta_failed";
        pub const PIPELINE_WELCOME_CARD_RETRY: &str = "log.pipeline.welcome_card_retry";
        pub const PIPELINE_WELCOME_HEADER_RETRY: &str = "log.pipeline.welcome_header_retry";
        pub const PIPELINE_WELCOME_CARD_FAILED: &str = "log.pipeline.welcome_card_failed";
        pub const PIPELINE_SALAM_TEXT_FAILED: &str = "log.pipeline.salam_text_failed";
        pub const PIPELINE_WA_LIMITED: &str = "log.pipeline.wa_limited";
        pub const PIPELINE_REACHOUT_CHANGED: &str = "log.pipeline.reachout_changed";
        pub const PIPELINE_GROUP_QUEUE_FULL: &str = "log.pipeline.group_queue_full";
        pub const PIPELINE_MSG_QUEUE_FULL: &str = "log.pipeline.msg_queue_full";
        pub const PIPELINE_STORE_SAVE_FAILED: &str = "log.pipeline.store_save_failed";
        pub const PIPELINE_JID_INVALID: &str = "log.pipeline.jid_invalid";
        pub const PIPELINE_MSG_ID_INVALID: &str = "log.pipeline.msg_id_invalid";
        pub const PIPELINE_NO_JID_BOT: &str = "log.pipeline.no_jid_bot";
        pub const PIPELINE_UPLOAD_HEADER_FAILED: &str = "log.pipeline.upload_header_failed";
        pub const PIPELINE_JID_GROUP_INVALID: &str = "log.pipeline.jid_group_invalid";
        pub const PIPELINE_JID_SENDER_INVALID: &str = "log.pipeline.jid_sender_invalid";
        pub const PIPELINE_SENDER_NO_MEDIA: &str = "log.pipeline.sender_no_media";
        pub const PIPELINE_SENDER_NO_STICKER_PACK: &str = "log.pipeline.sender_no_sticker_pack";
        pub const PIPELINE_SENDER_NO_DELETE: &str = "log.pipeline.sender_no_delete";
        pub const PIPELINE_SENDER_NO_REACT: &str = "log.pipeline.sender_no_react";
        pub const PIPELINE_UPLOAD_MEDIA_FAILED: &str = "log.pipeline.upload_media_failed";
        pub const PIPELINE_UPLOAD_STICKER_AUDIO_FAILED: &str =
            "log.pipeline.upload_sticker_audio_failed";
        pub const PIPELINE_STICKER_PACK_EMPTY: &str = "log.pipeline.sticker_pack_empty";
        pub const PIPELINE_STICKER_PACK_ZIP_FAILED: &str = "log.pipeline.sticker_pack_zip_failed";
        pub const PIPELINE_STICKER_PACK_ZIP_UPLOAD_FAILED: &str =
            "log.pipeline.sticker_pack_zip_upload_failed";
        pub const PIPELINE_STICKER_PACK_THUMB_UPLOAD_FAILED: &str =
            "log.pipeline.sticker_pack_thumb_upload_failed";
        pub const PIPELINE_STICKER_PACK_BUILD_FAILED: &str =
            "log.pipeline.sticker_pack_build_failed";
        pub const PIPELINE_MEDIA_FETCH_FAILED: &str = "log.pipeline.media_fetch_failed";
        pub const PIPELINE_MEDIA_FETCH_HTTP: &str = "log.pipeline.media_fetch_http";
        pub const PIPELINE_MEDIA_READ_FAILED: &str = "log.pipeline.media_read_failed";
        pub const PIPELINE_MEDIA_EMPTY_BODY: &str = "log.pipeline.media_empty_body";
        pub const PIPELINE_MEDIA_DOWNLOAD_TOO_LARGE: &str = "log.pipeline.media_download_too_large";
        pub const PIPELINE_MEDIA_BYTES_EMPTY: &str = "log.pipeline.media_bytes_empty";
        pub const PIPELINE_MEDIA_SOURCE_TOO_LARGE: &str = "log.pipeline.media_source_too_large";
        pub const PIPELINE_MEDIA_FILE_TOO_LARGE: &str = "log.pipeline.media_file_too_large";
        pub const PIPELINE_MEDIA_FILE_READ_FAILED: &str = "log.pipeline.media_file_read_failed";
        pub const PIPELINE_MEDIA_FILE_EMPTY: &str = "log.pipeline.media_file_empty";
        pub const PIPELINE_CONTACTS_NO_VCARD: &str = "log.pipeline.contacts_no_vcard";
        pub const PIPELINE_QUOTED_PREV_MISSING: &str = "log.pipeline.quoted_prev_missing";
        pub const PIPELINE_QUOTED_PREV_EMPTY_ID: &str = "log.pipeline.quoted_prev_empty_id";
        pub const PIPELINE_ACCOUNT_RESTRICTED: &str = "log.pipeline.account_restricted";
        pub const PIPELINE_SEND_FALLBACK_FAILED: &str = "log.pipeline.send_fallback_failed";
        pub const PIPELINE_SEND_FAILED: &str = "log.pipeline.send_failed";
        pub const PIPELINE_SOCK_TASK_FAILED: &str = "log.pipeline.sock_task_failed";
        pub const PIPELINE_LEAVE_GROUP_ANTICULIK_FAILED: &str =
            "log.pipeline.leave_group_anticulik_failed";
        pub const PIPELINE_LEAVE_GROUP_SEWA_FAILED: &str = "log.pipeline.leave_group_sewa_failed";
        pub const PIPELINE_WRITE_GROUP_DEFAULT_FAILED: &str =
            "log.pipeline.write_group_default_failed";
        pub const SOCK_JID_INVALID: &str = "log.sock.jid_invalid";
        pub const SOCK_NO_DIGITS: &str = "log.sock.no_digits";
        pub const SOCK_FETCH_META_FAILED: &str = "log.sock.fetch_meta_failed";
        pub const SOCK_PRESENCE_UNKNOWN: &str = "log.sock.presence_unknown";
        pub const SOCK_NO_CONTACT_STORE: &str = "log.sock.no_contact_store";
        pub const SOCK_BIZ_SERIALIZE_FAILED: &str = "log.sock.biz_serialize_failed";
    }
    pub mod router {
        pub const GP_NOT_ADMIN: &str = "router.gp.not_admin";
        pub const GP_ANTILINK: &str = "router.gp.antilink";
        pub const GP_ANTILINK_KICK: &str = "router.gp.antilink_kick";
        pub const GP_ANTILINK_GC: &str = "router.gp.antilink_gc";
        pub const GP_ANTILINK_GC_KICK: &str = "router.gp.antilink_gc_kick";
        pub const GP_ANTILINK_ALL: &str = "router.gp.antilink_all";
        pub const GP_ANTILINK_ALL_KICK: &str = "router.gp.antilink_all_kick";
        pub const GP_ANTIHIDETAG: &str = "router.gp.antihidetag";
        pub const GP_ANTIDOCUMENT: &str = "router.gp.antidocument";
        pub const GP_ANTIMEDIA: &str = "router.gp.antimedia";
        pub const GP_ANTISTICKER: &str = "router.gp.antisticker";
        pub const GP_ANTIBOT: &str = "router.gp.antibot";
        pub const GP_ANTIJUDOL: &str = "router.gp.antijudol";
        pub const GP_ANTIJUDOL_KICK: &str = "router.gp.antijudol_kick";
        pub const GP_ANTIPHISING: &str = "router.gp.antiphising";
        pub const GP_ANTIPHISING_KICK: &str = "router.gp.antiphising_kick";
        pub const GP_ANTICUSTOM: &str = "router.gp.anticustom";
        pub const GP_ANTICUSTOM_KICK: &str = "router.gp.anticustom_kick";
        pub const GP_ANTISWGC: &str = "router.gp.antiswgc";
        pub const GP_ANTITAGSW: &str = "router.gp.antitagsw";
        pub const GROUP_MODE_DENIED: &str = "router.group_mode_denied";
        pub const UNIT_DAY: &str = "router.unit.day";
        pub const UNIT_DAYS: &str = "router.unit.days";
        pub const UNIT_HOUR: &str = "router.unit.hour";
        pub const UNIT_HOURS: &str = "router.unit.hours";
        pub const UNIT_MINUTE: &str = "router.unit.minute";
        pub const UNIT_MINUTES: &str = "router.unit.minutes";
        pub const UNIT_SECOND: &str = "router.unit.second";
        pub const UNIT_SECONDS: &str = "router.unit.seconds";
    }
    pub mod pipeline {
        pub const ANTISPAM_WARN: &str = "pipeline.antispam.warn";
        pub const ANTISPAM_MAX_WARN: &str = "pipeline.antispam.max_warn";
        pub const ANTISPAM_KICK: &str = "pipeline.antispam.kick";
        pub const ANTISPAM_NOT_ADMIN: &str = "pipeline.antispam.not_admin";
        pub const LEVELUP: &str = "pipeline.levelup";
        pub const SEWA_DENIED: &str = "pipeline.sewa.denied";
        pub const BOT_JOINED: &str = "pipeline.bot_joined";
        pub const BOT_JOINED_SOMEONE: &str = "pipeline.bot_joined.someone";
        pub const BOT_JOINED_FALLBACK_GROUP: &str = "pipeline.bot_joined.fallback_group";
        pub const SALAM_PAGI: &str = "pipeline.salam.pagi";
        pub const SALAM_SIANG: &str = "pipeline.salam.siang";
        pub const SALAM_SORE: &str = "pipeline.salam.sore";
        pub const SALAM_MALAM: &str = "pipeline.salam.malam";
        pub const WELCOME_BODY: &str = "pipeline.welcome.body";
        pub const WELCOME_DESC: &str = "pipeline.welcome.desc";
        pub const WELCOME_TIPS: &str = "pipeline.welcome.tips";
        pub const WELCOME_CARD_CAPTION: &str = "pipeline.welcome.card_caption";
        pub const WELCOME_CARD_QUOTE: &str = "pipeline.welcome.card_quote";
        pub const WELCOME_CARD_BUTTON: &str = "pipeline.welcome.card_button";
        pub const WELCOME_GREETING: [&str; 7] = [
            "pipeline.welcome.greeting.1",
            "pipeline.welcome.greeting.2",
            "pipeline.welcome.greeting.3",
            "pipeline.welcome.greeting.4",
            "pipeline.welcome.greeting.5",
            "pipeline.welcome.greeting.6",
            "pipeline.welcome.greeting.7",
        ];
        pub const WELCOME_QUOTE: [&str; 6] = [
            "pipeline.welcome.quote.1",
            "pipeline.welcome.quote.2",
            "pipeline.welcome.quote.3",
            "pipeline.welcome.quote.4",
            "pipeline.welcome.quote.5",
            "pipeline.welcome.quote.6",
        ];
        pub const WELCOME_HEADER: [&str; 4] = [
            "pipeline.welcome.header.1",
            "pipeline.welcome.header.2",
            "pipeline.welcome.header.3",
            "pipeline.welcome.header.4",
        ];
        pub const GOODBYE_BODY: &str = "pipeline.goodbye.body";
        pub const GOODBYE_CARD_CAPTION: &str = "pipeline.goodbye.card_caption";
        pub const GOODBYE_CARD_QUOTE: &str = "pipeline.goodbye.card_quote";
        pub const GOODBYE_CARD_BUTTON: &str = "pipeline.goodbye.card_button";
        pub const GOODBYE_FAREWELL: [&str; 7] = [
            "pipeline.goodbye.farewell.1",
            "pipeline.goodbye.farewell.2",
            "pipeline.goodbye.farewell.3",
            "pipeline.goodbye.farewell.4",
            "pipeline.goodbye.farewell.5",
            "pipeline.goodbye.farewell.6",
            "pipeline.goodbye.farewell.7",
        ];
        pub const GOODBYE_QUOTE: [&str; 6] = [
            "pipeline.goodbye.quote.1",
            "pipeline.goodbye.quote.2",
            "pipeline.goodbye.quote.3",
            "pipeline.goodbye.quote.4",
            "pipeline.goodbye.quote.5",
            "pipeline.goodbye.quote.6",
        ];
        pub const GOODBYE_HEADER: [&str; 4] = [
            "pipeline.goodbye.header.1",
            "pipeline.goodbye.header.2",
            "pipeline.goodbye.header.3",
            "pipeline.goodbye.header.4",
        ];
        pub const DAY_MINGGU: &str = "pipeline.day.minggu";
        pub const DAY_SENIN: &str = "pipeline.day.senin";
        pub const DAY_SELASA: &str = "pipeline.day.selasa";
        pub const DAY_RABU: &str = "pipeline.day.rabu";
        pub const DAY_KAMIS: &str = "pipeline.day.kamis";
        pub const DAY_JUMAT: &str = "pipeline.day.jumat";
        pub const DAY_SABTU: &str = "pipeline.day.sabtu";
    }
    pub mod menu {
        pub const GREET_MORNING: &str = "menu.greet.morning";
        pub const GREET_AFTERNOON: &str = "menu.greet.afternoon";
        pub const GREET_EVENING: &str = "menu.greet.evening";
        pub const GREET_NIGHT: &str = "menu.greet.night";
        pub const RUNTIME: &str = "menu.runtime";
        pub const ROLE_OWNER: &str = "menu.role.owner";
        pub const ROLE_PREMIUM: &str = "menu.role.premium";
        pub const ROLE_USER: &str = "menu.role.user";
        pub const ROLE_OWNER_BADGE: &str = "menu.role.owner_badge";
        pub const ROLE_PREMIUM_BADGE: &str = "menu.role.premium_badge";
        pub const ROLE_USER_BADGE: &str = "menu.role.user_badge";
        pub const STATUS_OWNER_BADGE: &str = "menu.status.owner_badge";
        pub const STATUS_PREMIUM_BADGE: &str = "menu.status.premium_badge";
        pub const STATUS_FREE_BADGE: &str = "menu.status.free_badge";
        pub const REGISTERED_YES: &str = "menu.registered.yes";
        pub const REGISTERED_NO: &str = "menu.registered.no";
        pub const MEMBER_OWNER: &str = "menu.member.owner";
        pub const MEMBER_PREMIUM: &str = "menu.member.premium";
        pub const MEMBER_USER: &str = "menu.member.user";
        pub const WEATHER_CLEAR: &str = "menu.weather.clear";
        pub const WEATHER_PARTLY_CLOUDY: &str = "menu.weather.partly_cloudy";
        pub const WEATHER_CLOUDY: &str = "menu.weather.cloudy";
        pub const WEATHER_OVERCAST: &str = "menu.weather.overcast";
        pub const WEATHER_FOG: &str = "menu.weather.fog";
        pub const WEATHER_THICK_FOG: &str = "menu.weather.thick_fog";
        pub const WEATHER_DRIZZLE: &str = "menu.weather.drizzle";
        pub const WEATHER_LIGHT_RAIN: &str = "menu.weather.light_rain";
        pub const WEATHER_RAIN: &str = "menu.weather.rain";
        pub const WEATHER_HEAVY_RAIN: &str = "menu.weather.heavy_rain";
        pub const WEATHER_LOCAL_RAIN: &str = "menu.weather.local_rain";
        pub const WEATHER_THUNDER: &str = "menu.weather.thunder";
        pub const WEATHER_UNKNOWN: &str = "menu.weather.unknown";
        pub const WEATHER_UNAVAILABLE: &str = "menu.weather.unavailable";
        pub const PLAIN_BODY: &str = "menu.plain.body";
        pub const PLAIN_MENU_HEADER: &str = "menu.plain.menu_header";
        pub const CONTACT_DISPLAY: &str = "menu.contact.display";
        pub const V1_FOOTER: &str = "menu.v1.footer";
        pub const V1_SECTION: &str = "menu.v1.section";
        pub const V1_ROW_DESC: &str = "menu.v1.row_desc";
        pub const V1_ALL_TITLE: &str = "menu.v1.all_title";
        pub const V1_ALL_DESC: &str = "menu.v1.all_desc";
        pub const V1_COPY_TITLE: &str = "menu.v1.copy_title";
        pub const V1_COPY_DESC: &str = "menu.v1.copy_desc";
        pub const V1_OWNER_TITLE: &str = "menu.v1.owner_title";
        pub const V1_OWNER_DESC: &str = "menu.v1.owner_desc";
        pub const V1_LIST_MAIN: &str = "menu.v1.list_main";
        pub const V1_LIST_MORE: &str = "menu.v1.list_more";
        pub const V2_BODY: &str = "menu.v2.body";
        pub const V2_FOOTER: &str = "menu.v2.footer";
        pub const V2_OWNER_BUTTON: &str = "menu.v2.owner_button";
        pub const V2_SCRIPT_BUTTON: &str = "menu.v2.script_button";
        pub const V3_BODY: &str = "menu.v3.body";
        pub const V3_SECTION: &str = "menu.v3.section";
        pub const V3_ROW_DESC: &str = "menu.v3.row_desc";
        pub const V3_FOOTER: &str = "menu.v3.footer";
        pub const V3_LIST_TITLE: &str = "menu.v3.list_title";
        pub const V4_BODY: &str = "menu.v4.body";
        pub const V4_CREATOR_BUTTON: &str = "menu.v4.creator_button";
        pub const V4_SECTION: &str = "menu.v4.section";
        pub const V4_ROW_DESC: &str = "menu.v4.row_desc";
        pub const V4_LIST_TITLE: &str = "menu.v4.list_title";
        pub const V5_BODY: &str = "menu.v5.body";
        pub const V7_BODY: &str = "menu.v7.body";
        pub const V7_FOOTER: &str = "menu.v7.footer";
        pub const V7_REGISTERED_NO: &str = "menu.v7.registered_no";
        pub const V7_REGISTERED_YES: &str = "menu.v7.registered_yes";
        pub const RANK_ELITE: &str = "menu.rank.elite";
        pub const RANK_MASTER: &str = "menu.rank.master";
        pub const RANK_GRANDMASTER: &str = "menu.rank.grandmaster";
        pub const RANK_EPIC: &str = "menu.rank.epic";
        pub const RANK_LEGEND: &str = "menu.rank.legend";
        pub const RANK_WARRIOR: &str = "menu.rank.warrior";
        pub const V8_ROLE_OWNER: &str = "menu.v8.role.owner";
        pub const V8_ROLE_PREMIUM: &str = "menu.v8.role.premium";
        pub const V8_ROLE_USER: &str = "menu.v8.role.user";
        pub const V8_BODY: &str = "menu.v8.body";
        pub const V8_CAT_INFO: &str = "menu.v8.cat.info";
        pub const V8_CAT_JADIBOT: &str = "menu.v8.cat.jadibot";
        pub const V8_CAT_ECONOMY: &str = "menu.v8.cat.economy";
        pub const V8_CAT_MAIN: &str = "menu.v8.cat.main";
        pub const V8_CAT_OWNER: &str = "menu.v8.cat.owner";
        pub const BTN_OWNER: &str = "menu.button.owner";
        pub const BTN_ALLMENU: &str = "menu.button.allmenu";
        pub const BTN_ALLMENU_DECO: &str = "menu.button.allmenu_deco";
        pub const BTN_RULES_DECO: &str = "menu.button.rules_deco";
        pub const BTN_BACK_CATEGORIES: &str = "menu.button.back_categories";
        pub const BTN_BACK_MAIN: &str = "menu.button.back_main";
        pub const FOOTER_SELECT: &str = "menu.footer.select";
        pub const RUBBY_BODY: &str = "menu.rubby.body";
        pub const RUBBY_ALL_FEATURES: &str = "menu.rubby.all_features";
        pub const RUBBY_TOTAL: &str = "menu.rubby.total";
        pub const RUBBY_COMMANDS: &str = "menu.rubby.commands";
        pub const RUBBY_STATUS: &str = "menu.rubby.status";
        pub const RUBBY_UPTIME: &str = "menu.rubby.uptime";
        pub const RUBBY_SERVER_UPTIME: &str = "menu.rubby.server_uptime";
        pub const RUBBY_MODE: &str = "menu.rubby.mode";
        pub const RUBBY_PUBLIC: &str = "menu.rubby.public";
        pub const RUBBY_PREFIX: &str = "menu.rubby.prefix";
        pub const RUBBY_OWNER: &str = "menu.rubby.owner";
        pub const RUBBY_PREMIUM: &str = "menu.rubby.premium";
        pub const RUBBY_FREE_USER: &str = "menu.rubby.free_user";
        pub const RUBBY_WELCOME: &str = "menu.rubby.welcome";
        pub const RUBBY_CHOOSE: &str = "menu.rubby.choose";
        pub const RUBBY_CATEGORY: &str = "menu.rubby.category";
        pub const RUBBY_ALL_MENU: &str = "menu.rubby.all_menu";
        pub const RUBBY_ALL_MENU_DESC: &str = "menu.rubby.all_menu_desc";
        pub const RUBBY_MENU_ITEM: &str = "menu.rubby.menu_item";
        pub const RUBBY_MENU_ITEM_DESC: &str = "menu.rubby.menu_item_desc";
        pub const RUBBY_LIST_TITLE: &str = "menu.rubby.list_title";
        pub const RUBBY_LIST_SECTION: &str = "menu.rubby.list_section";
        pub const RUBBY_COPY_CODE: &str = "menu.rubby.copy_code";
        pub const ALLMENU_USER_INFO: &str = "menu.allmenu.user_info";
        pub const ALLMENU_BOT_INFO: &str = "menu.allmenu.bot_info";
        pub const ALLMENU_ADVANTAGES: &str = "menu.allmenu.advantages";
        pub const ALLMENU_USER_NAME: &str = "menu.allmenu.user_name";
        pub const ALLMENU_USER_STATUS: &str = "menu.allmenu.user_status";
        pub const ALLMENU_USER_LIMIT: &str = "menu.allmenu.user_limit";
        pub const ALLMENU_BOT_NAME: &str = "menu.allmenu.bot_name";
        pub const ALLMENU_BOT_FEATURES: &str = "menu.allmenu.bot_features";
        pub const ALLMENU_BOT_VERSION: &str = "menu.allmenu.bot_version";
        pub const ALLMENU_BOT_TIME: &str = "menu.allmenu.bot_time";
        pub const ALLMENU_FAST_RESPONSE: &str = "menu.allmenu.fast_response";
        pub const ALLMENU_STABLE_SYSTEM: &str = "menu.allmenu.stable_system";
        pub const ALLMENU_MULTI_FEATURE: &str = "menu.allmenu.multi_feature";
        pub const ALLMENU_USER_FRIENDLY: &str = "menu.allmenu.user_friendly";
        pub const ALLMENU_PICK_MENU: &str = "menu.allmenu.pick_menu";
        pub const ALLMENU_USE_WISELY: &str = "menu.allmenu.use_wisely";
        pub const ALLMENU_V2_BODY: &str = "menu.allmenu.v2_body";
        pub const ALLMENU_MADE_BY: &str = "menu.allmenu.made_by";
        pub const MENUCAT_LEGEND: &str = "menu.menucat.legend";
        pub const MENUCAT_LEGEND_OWNER: &str = "menu.menucat.legend_owner";
        pub const MENUCAT_LEGEND_PREMIUM: &str = "menu.menucat.legend_premium";
        pub const MENUCAT_LEGEND_LIMIT: &str = "menu.menucat.legend_limit";
        pub const MENUCAT_LEGEND_ADMIN: &str = "menu.menucat.legend_admin";
        pub const MENUCAT_LEGEND_GROUP: &str = "menu.menucat.legend_group";
        pub const MENUCAT_LEGEND_PRIVATE: &str = "menu.menucat.legend_private";
        pub const MENUCAT_FOOTER: &str = "menu.menucat.footer";
        pub const MENUCAT_NOT_FOUND: &str = "menu.menucat.not_found";
        pub const MENUCAT_DENIED: &str = "menu.menucat.denied";
        pub const MENUCAT_EMPTY: &str = "menu.menucat.empty";
        pub const MENUCAT_TOTAL: &str = "menu.menucat.total";
        pub const CARIFITUR_USAGE_CARD: &str = "menu.carifitur.usage_card";
        pub const CARIFITUR_NOT_FOUND: &str = "menu.carifitur.not_found";
        pub const CARIFITUR_RESULT_TITLE: &str = "menu.carifitur.result_title";
        pub const CARIFITUR_FOUND: &str = "menu.carifitur.found";
        pub const CARIFITUR_PICK: &str = "menu.carifitur.pick";
        pub const CARIFITUR_CATEGORY: &str = "menu.carifitur.category";
        pub const CARIFITUR_DESCRIPTION: &str = "menu.carifitur.description";
        pub const CARIFITUR_USAGE_LINE: &str = "menu.carifitur.usage_line";
        pub const CARIFITUR_COOLDOWN: &str = "menu.carifitur.cooldown";
        pub const CARIFITUR_MORE: &str = "menu.carifitur.more";
        pub const CARIFITUR_SECTION: &str = "menu.carifitur.section";
        pub const CARIFITUR_PICK_COMMAND: &str = "menu.carifitur.pick_command";
    }

    pub use sys::*;
}

pub const DEFAULT_LANG: &str = "id";

const EMBEDDED_ID: &[(&str, &str)] = &[
    ("sys", include_str!("../../locales/id/sys.json")),
    ("log", include_str!("../../locales/id/log.json")),
    ("router", include_str!("../../locales/id/router.json")),
    ("pipeline", include_str!("../../locales/id/pipeline.json")),
    ("menu", include_str!("../../locales/id/menu.json")),
    ("meta", include_str!("../../locales/id/meta.json")),
];

const EMBEDDED_EN: &[(&str, &str)] = &[
    ("sys", include_str!("../../locales/en/sys.json")),
    ("log", include_str!("../../locales/en/log.json")),
    ("router", include_str!("../../locales/en/router.json")),
    ("pipeline", include_str!("../../locales/en/pipeline.json")),
    ("menu", include_str!("../../locales/en/menu.json")),
    ("meta", include_str!("../../locales/en/meta.json")),
];

macro_rules! embedded_plugin_locales {
    ($($name:literal),* $(,)?) => {
        const EMBEDDED_ID_PLUGINS: &[(&str, &str)] = &[
            $(($name, include_str!(concat!("../../locales/id/plugins/", $name, ".json")))),*
        ];
        const EMBEDDED_EN_PLUGINS: &[(&str, &str)] = &[
            $(($name, include_str!(concat!("../../locales/en/plugins/", $name, ".json")))),*
        ];
    };
}

embedded_plugin_locales!(
    "common",
    "ai",
    "anime",
    "asupan",
    "canvas",
    "cek",
    "clan",
    "download",
    "ephoto",
    "fun",
    "game",
    "games",
    "group",
    "info",
    "islamic",
    "jpm",
    "main",
    "media",
    "nsfw",
    "owner",
    "panel",
    "primbon",
    "pushkontak",
    "random",
    "religi",
    "rpg",
    "search",
    "stalker",
    "sticker",
    "store",
    "tools",
    "tts",
    "user",
    "utility",
    "vps",
);

fn embedded_modules(code: &str) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let (base, plugins) = if code == "id" {
        (EMBEDDED_ID, EMBEDDED_ID_PLUGINS)
    } else {
        (EMBEDDED_EN, EMBEDDED_EN_PLUGINS)
    };
    base.iter().chain(plugins.iter())
}

struct Catalog {
    map: HashMap<Box<str>, Arc<str>>,
}

struct Entry {
    cat: Arc<Catalog>,
    used: AtomicU64,
}

struct Cache {
    cap: usize,
    seq: AtomicU64,
    entries: HashMap<String, Entry>,
    failed: HashSet<String>,
}

fn cache() -> &'static RwLock<Cache> {
    static CACHE: OnceLock<RwLock<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        RwLock::new(Cache {
            cap: 0,
            seq: AtomicU64::new(0),
            entries: HashMap::new(),
            failed: HashSet::new(),
        })
    })
}

/// Folder bahasa non-embed. `OKTZ_LOCALE_DIR` kosong = `./locales`.
pub fn lang_dir() -> PathBuf {
    crate::env::Env::get("OKTZ_LOCALE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./locales"))
}

/// Kode yang tersedia: embedded + file `*.json` atau folder `<code>/` di [`lang_dir`].
pub fn available() -> Vec<String> {
    let mut codes = vec!["id".to_string(), "en".to_string()];
    if let Ok(rd) = std::fs::read_dir(lang_dir()) {
        for entry in rd.flatten() {
            let path = entry.path();
            let code = if path.is_dir() {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            } else {
                None
            };
            if let Some(code) = code
                && valid_code(&code)
            {
                codes.push(code);
            }
        }
    }
    codes.sort();
    codes.dedup();
    codes
}

/// Kode bahasa hanya huruf/angka/`-`/`_`; mencegah `../` ikut jadi path.
fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 16
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_known(code: &str) -> bool {
    code == "id"
        || code == "en"
        || (valid_code(code) && {
            let dir = lang_dir().join(code);
            dir.is_dir() || lang_dir().join(format!("{code}.json")).is_file()
        })
}

/// `true` kalau kode bahasa punya katalog (embedded atau file/folder).
pub fn is_available(code: &str) -> bool {
    let c = code.trim().to_ascii_lowercase();
    valid_code(&c) && is_known(&c)
}

/// Kode yang file/nilai katalognya benar-benar bisa diparse. Dipakai `.lang`
/// supaya file rusak tidak bisa dipilih.
pub fn is_loadable(code: &str) -> bool {
    let code = code.trim().to_ascii_lowercase();
    if !valid_code(&code) {
        return false;
    }
    if code == "id" || code == "en" {
        return true;
    }
    load(&code).is_some()
}

/// `""`/kode tak dikenal/bahasa tanpa katalog → `id`.
pub fn normalize_lang(raw: &str) -> String {
    let code = raw.trim().to_ascii_lowercase();
    if valid_code(&code) && is_known(&code) {
        code
    } else {
        DEFAULT_LANG.to_string()
    }
}

pub fn default_lang() -> String {
    normalize_lang(&crate::env::Env::get_or("OKTZ_LANG", DEFAULT_LANG))
}

/// `0` = otomatis `min(4, jumlah bahasa tersedia)`.
pub fn set_capacity(n: usize) {
    let mut w = cache().write().unwrap_or_else(|e| e.into_inner());
    w.cap = n;
    enforce_cap(&mut w);
}

fn parse_map(map: HashMap<String, String>, code: &str) -> Option<Catalog> {
    let reference = (code != DEFAULT_LANG).then(id_reference);
    let mut cat = HashMap::with_capacity(map.len());
    for (key, value) in map {
        if let Some(base) = reference.as_ref().and_then(|r| r.get(key.as_str())) {
            let value_ph = placeholders(&value);
            if !base.iter().map(String::as_str).eq(value_ph.iter().copied()) {
                tracing::warn!(lang = code, key = %key, "placeholder terjemahan beda; pakai teks id");
                let fallback = id_text_for(&key);
                cat.insert(
                    key.into_boxed_str(),
                    Arc::from(fallback.as_deref().unwrap_or(&value)),
                );
                continue;
            }
        }
        cat.insert(key.into_boxed_str(), Arc::from(value.as_str()));
    }
    Some(Catalog { map: cat })
}

fn id_text_for(key: &str) -> Option<String> {
    static ID_TEXT: OnceLock<HashMap<String, String>> = OnceLock::new();
    let map = ID_TEXT.get_or_init(|| {
        let mut map = HashMap::new();
        for &(_, raw) in embedded_modules(DEFAULT_LANG) {
            if let Ok(m) = serde_json::from_str::<HashMap<String, String>>(raw) {
                map.extend(m);
            }
        }
        map
    });
    map.get(key).cloned()
}

fn id_reference() -> &'static HashMap<String, Vec<String>> {
    static ID: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    ID.get_or_init(|| {
        let mut map = HashMap::new();
        for &(_, raw) in embedded_modules("id") {
            if let Ok(m) = serde_json::from_str::<HashMap<String, String>>(raw) {
                for (key, value) in m {
                    map.insert(
                        key,
                        placeholders(&value)
                            .into_iter()
                            .map(str::to_string)
                            .collect(),
                    );
                }
            }
        }
        map
    })
}

/// Hanya `{identifier}` yang dianggap placeholder; `{` lain teks biasa.
fn placeholders(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = &after[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            found.push(name);
        }
        rest = &after[close + 1..];
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn load(code: &str) -> Option<Arc<Catalog>> {
    let mut map = HashMap::new();

    if code == "id" || code == "en" {
        for &(name, raw) in embedded_modules(code) {
            let m: HashMap<String, String> = match serde_json::from_str(raw) {
                Ok(m) => m,
                Err(e) => {
                    tracing::error!(lang = code, module = name, error = %e, "embedded catalog module corrupt");
                    continue;
                }
            };
            map.extend(m);
        }
        return parse_map(map, code).map(Arc::new);
    }

    // External
    let single_file = lang_dir().join(format!("{code}.json"));
    if single_file.is_file()
        && let Ok(raw) = std::fs::read_to_string(single_file)
        && let Ok(m) = serde_json::from_str::<HashMap<String, String>>(&raw)
    {
        map.extend(m);
    }

    let dir = lang_dir().join(code);
    if dir.is_dir() {
        load_dir(&mut map, &dir);
        let plugins = dir.join("plugins");
        if plugins.is_dir() {
            load_dir(&mut map, &plugins);
        }
    }

    if map.is_empty() {
        return None;
    }
    parse_map(map, code).map(Arc::new)
}

fn load_dir(map: &mut HashMap<String, String>, dir: &PathBuf) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json")
                && let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(m) = serde_json::from_str::<HashMap<String, String>>(&raw)
            {
                map.extend(m);
            }
        }
    }
}

fn effective_cap(cache: &Cache) -> usize {
    if cache.cap > 0 {
        cache.cap
    } else {
        available().len().clamp(1, 4)
    }
}

fn get(code: &str) -> Option<Arc<Catalog>> {
    {
        let r = cache().read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = r.entries.get(code) {
            let tick = r.seq.fetch_add(1, Ordering::Relaxed);
            entry.used.store(tick, Ordering::Relaxed);
            return Some(entry.cat.clone());
        }
    }

    let mut w = cache().write().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = w.entries.get(code) {
        let tick = w.seq.fetch_add(1, Ordering::Relaxed);
        entry.used.store(tick, Ordering::Relaxed);
        return Some(entry.cat.clone());
    }
    if w.failed.contains(code) {
        return None;
    }
    let Some(cat) = load(code) else {
        w.failed.insert(code.to_string());
        return None;
    };
    let tick = w.seq.fetch_add(1, Ordering::Relaxed);
    w.entries.insert(
        code.to_string(),
        Entry {
            cat: cat.clone(),
            used: AtomicU64::new(tick),
        },
    );

    enforce_cap(&mut w);
    Some(cat)
}

fn enforce_cap(w: &mut Cache) {
    let cap = effective_cap(w);
    let pinned = default_lang();
    while w.entries.len() > cap {
        let victim = w
            .entries
            .iter()
            .filter(|(c, _)| c.as_str() != pinned)
            .min_by_key(|(_, e)| e.used.load(Ordering::Relaxed))
            .map(|(c, _)| c.clone());
        match victim {
            Some(code) => {
                w.entries.remove(&code);
            }
            None => break,
        }
    }
}

/// Teks untuk `key` dalam bahasa `lang`. Urutan: `lang` → `en` → `id` → key.
pub fn text(lang: &str, key: &str) -> Arc<str> {
    if let Some(v) = try_text(lang, key) {
        return v;
    }
    warn_missing_key(key);
    Arc::from(key)
}

/// Coba ambil teks tanpa log peringatan jika tidak ada.
pub fn try_text(lang: &str, key: &str) -> Option<Arc<str>> {
    let code = normalize_lang(lang);
    for candidate in [code.as_str(), "en", DEFAULT_LANG] {
        if let Some(cat) = get(candidate)
            && let Some(value) = cat.map.get(key)
        {
            return Some(value.clone());
        }
    }
    None
}

pub fn log_text(key: &'static str) -> Arc<str> {
    text(&default_lang(), key)
}

pub fn log_fill(key: &'static str, vars: &[(&str, &str)]) -> String {
    fill(&log_text(key), vars)
}

fn warn_missing_key(key: &str) {
    static SEEN: OnceLock<Mutex<HashSet<Box<str>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    if seen.insert(Box::from(key)) {
        tracing::warn!(key, "kunci i18n tidak ada di katalog mana pun");
    }
}

/// Ganti `{nama}` yang ada di `vars`; placeholder tak dikenal dibiarkan.
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push('{');
            rest = after;
            break;
        };
        let name = &after[..close];
        match vars.iter().find(|(k, _)| *k == name) {
            Some((_, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
pub fn cached_langs() -> Vec<String> {
    cache()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .keys()
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn id_text_comes_from_embedded_catalog() {
        let _g = serial();
        let t = text("id", keys::SYS_OWNER_ONLY);
        assert!(t.contains("Owner Only"));
        assert_eq!(
            &*t,
            "🔒 *Owner Only!* Hmph! Fitur ini cuma buat Owner bot. Kamu mana cukup? (｡•ˇ‸ˇ•｡)"
        );
    }

    #[test]
    fn unknown_key_returns_key_not_empty() {
        let _g = serial();
        assert_eq!(&*text("id", "sys.__tidak_ada__"), "sys.__tidak_ada__");
    }

    #[test]
    fn text_accepts_dynamic_key_and_returns_key_when_missing() {
        let _g = serial();
        let key = format!("plugins.__tidak_ada_{}__", 1);
        assert_eq!(&*text("id", &key), key.as_str());
    }

    #[test]
    fn embedded_plugin_modules_are_included() {
        let _g = serial();
        assert!(
            EMBEDDED_ID_PLUGINS
                .iter()
                .any(|(name, _)| *name == "common")
        );
        assert!(
            EMBEDDED_EN_PLUGINS
                .iter()
                .any(|(name, _)| *name == "common")
        );
        assert_eq!(EMBEDDED_ID_PLUGINS.len(), 35);
        assert_eq!(EMBEDDED_EN_PLUGINS.len(), 35);
    }

    #[test]
    fn english_falls_back_to_id_for_untranslated_key() {
        let _g = serial();
        assert_eq!(&*text("en", "sys.test_id_only"), "hanya indonesia");
    }

    #[test]
    fn placeholder_mismatch_falls_back_to_id_text() {
        let _g = serial();
        let key = keys::log::MAIN_DEVICE_CONNECTED;
        let mut map = HashMap::new();
        map.insert(key.to_string(), "tanpa placeholder".to_string());
        let cat = parse_map(map, "zz").expect("katalog");
        assert!(
            cat.map[key].contains("{rss}"),
            "fallback id harus membawa placeholder asli: {}",
            cat.map[key]
        );
    }

    #[test]
    fn unknown_lang_falls_back_to_default_chain() {
        let _g = serial();
        assert_eq!(
            &*text("zz", keys::SYS_OWNER_ONLY),
            &*text("id", keys::SYS_OWNER_ONLY)
        );
    }

    #[test]
    fn normalize_lang_rejects_unknown_and_empty_codes() {
        let _g = serial();
        assert_eq!(normalize_lang(""), "id");
        assert_eq!(normalize_lang("zz"), "id");
        assert_eq!(normalize_lang("EN"), "en");
    }

    #[test]
    fn eviction_drops_least_recently_used_but_never_the_default() {
        let _g = serial();
        set_capacity(1);
        let _ = text("en", keys::SYS_OWNER_ONLY);
        let _ = text("id", keys::SYS_OWNER_ONLY);
        let cached = cached_langs();
        assert!(cached.contains(&"id".to_string()));
        assert!(!cached.contains(&"en".to_string()));
        set_capacity(0);
    }

    #[test]
    fn loadable_rejects_missing_file_and_unknown_code() {
        let _g = serial();
        assert!(is_loadable("id"));
        assert!(is_loadable("en"));
        assert!(!is_loadable("zz"));
        assert!(!is_loadable("../etc/passwd"));
    }

    #[test]
    fn fill_leaves_literal_braces_and_unknown_placeholders_alone() {
        let _g = serial();
        assert_eq!(fill("Sisa: {sisa}", &[("sisa", "50")]), "Sisa: 50");
        assert_eq!(fill("contoh {\"a\":1}", &[]), "contoh {\"a\":1}");
        assert_eq!(fill("{tidak_dikenal}", &[]), "{tidak_dikenal}");
    }

    #[test]
    fn try_text_returns_none_for_missing_dynamic_key_without_warning() {
        let _g = serial();
        assert!(try_text("en", "meta.__tidak_ada__.description").is_none());
    }

    #[test]
    fn external_modular_locale_directory_loads_and_merges() {
        let _g = serial();
        let tmp = std::env::temp_dir().join(format!("oktz_i18n_test_{}", std::process::id()));
        let fr = tmp.join("fr");
        std::fs::create_dir_all(&fr).unwrap();
        std::fs::write(fr.join("sys.json"), r#"{"sys.success": "Succès"}"#).unwrap();
        std::fs::write(fr.join("extra.json"), r#"{"extra.val": "Oui"}"#).unwrap();

        let old = std::env::var("OKTZ_LOCALE_DIR");
        unsafe {
            std::env::set_var("OKTZ_LOCALE_DIR", tmp.to_str().unwrap());
        }

        assert!(is_available("fr"));
        assert!(is_loadable("fr"));
        assert_eq!(&*text("fr", keys::SYS_SUCCESS), "Succès");
        assert_eq!(&*text("fr", "extra.val"), "Oui");

        unsafe {
            match old {
                Ok(v) => std::env::set_var("OKTZ_LOCALE_DIR", v),
                Err(_) => std::env::remove_var("OKTZ_LOCALE_DIR"),
            }
        }
        std::fs::remove_dir_all(tmp).ok();
    }

    #[test]
    fn id_and_en_embedded_modules_have_no_duplicates_and_matching_keys() {
        // Parse setiap modul id dan en: pastikan tidak ada key ganda antar modul
        // dalam satu bahasa, setiap key id (kecuali `sys.test_id_only`) ada di en,
        // setiap key en ada di id, dan placeholders(&id_val) == placeholders(&en_val).

        let mut id_keys = HashMap::new();
        for &(name, raw) in embedded_modules("id") {
            let m: HashMap<String, String> = serde_json::from_str(raw).expect(name);
            for (k, v) in m {
                if id_keys.insert(k.clone(), v).is_some() {
                    panic!("Duplicate key {} in id modules (found in {})", k, name);
                }
            }
        }

        let mut en_keys = HashMap::new();
        for &(name, raw) in embedded_modules("en") {
            let m: HashMap<String, String> = serde_json::from_str(raw).expect(name);
            for (k, v) in m {
                if en_keys.insert(k.clone(), v).is_some() {
                    panic!("Duplicate key {} in en modules (found in {})", k, name);
                }
            }
        }

        for (k, id_v) in &id_keys {
            if k == "sys.test_id_only" {
                continue;
            }
            let en_v = en_keys
                .get(k)
                .unwrap_or_else(|| panic!("Key {} missing in en", k));
            assert_eq!(
                placeholders(id_v),
                placeholders(en_v),
                "Placeholder mismatch in {}",
                k
            );
        }

        for k in en_keys.keys() {
            assert!(id_keys.contains_key(k), "Key {} missing in id", k);
        }
    }

    #[test]
    fn concurrent_read_and_write_does_not_deadlock() {
        let _g = serial();
        let _ = text("id", keys::SYS_OWNER_ONLY);
        let handles: Vec<_> = (0..4)
            .map(|i| {
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        if i == 0 {
                            set_capacity(2);
                        } else {
                            let _ = text("id", keys::SYS_OWNER_ONLY);
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("thread tidak boleh panik atau deadlock");
        }
        set_capacity(0);
    }
}
