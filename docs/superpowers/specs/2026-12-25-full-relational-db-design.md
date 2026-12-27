> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Full Relational DB (SQLite + Turso) — Design

Tanggal: 2026-12-25
Status: arah disetujui user; menunggu review dokumen

## Intent

Migrasi total seluruh database bot ke SQLite relasional murni, tanpa kolom/blob
JSON di SQLite maupun Turso. Setelah migrasi berhasil dan tervalidasi, file JSON
lama beserta folder yang tidak terpakai dihapus total. Turso menjadi mirror
row-level, bukan penyimpan blob JSON `stores`.

## Keputusan user

- Full migrasi seluruh DB bot: user, group, setting global, ekonomi
  (koin/exp/energi), RPG, inventory, guild, clan, premium/partner/owner, sewa,
  sidecar, dan mirror Turso.
- Sistem JSON dibuang total dari lapisan DB. Tidak ada kolom JSON, blob JSON,
  atau file JSON sebagai media penyimpanan DB.
- File lama dihapus total setelah migrasi penuh berhasil tanpa error, termasuk
  folder lama yang menjadi kosong/tidak terpakai.
- Session WhatsApp (`storage/session/**`, `database/wa/**`, `creds.json`) tetap
  di luar DB bot dan tidak dimigrasi.
- Session game/konfirmasi in-memory tetap ephemeral, bukan data DB.

## Definisi "tanpa JSON di DB"

Dilarang di SQLite/Turso:
- kolom bertipe teks yang berisi JSON (`users.data`, `groups.data`,
  `settings.value`, `blobs.data`),
- tabel generik `stores(key, data JSON)`,
- file `settings.json`, `owner.json`, `premium.json`, `partner.json`,
  `lid-cache.json`, `github-monitor.json`,
- fallback `*_json` atau `extra_json` untuk field baru.

Diizinkan hanya sebagai DTO runtime di memori (bukan persistensi): `Reply`,
protokol WhatsApp, dan proyeksi `Ctx` untuk plugin yang belum dimigrasi ke API
typed. Semua penulisan DB wajib lewat mutation typed dan transaksi SQLite.

## Skema SQLite

Semua tabel berada di satu file SQLite `<database.path>/oktz.db` dengan
`PRAGMA foreign_keys = ON`, `journal_mode = WAL`, `synchronous = NORMAL`,
`busy_timeout = 5000`.

Aturan integritas:
- Semua relasi child memakai `FOREIGN KEY (...) REFERENCES ... ON DELETE CASCADE`.
- Index wajib pada setiap kolom FK dan kolom lookup (`users.jid`, `users.lid`,
  `users.number`, `user_inventory.item`, `groups.chat_jid`, dll).
- Semua tabel sinkron memiliki kolom standar berikut yang ditambahkan seragam
  oleh DDL: `updated_at INTEGER NOT NULL`, `revision INTEGER NOT NULL DEFAULT 0`,
  `deleted INTEGER NOT NULL DEFAULT 0`, `origin TEXT NOT NULL DEFAULT ''`.
  Kolom domain di daftar tabel di bawah tidak mengulang keempat kolom ini.
  Tabel lokal-saja (`schema_migrations`, `sync_outbox`, `sync_tombstones`,
  `migration_cleanup`, `legacy_values`, `sync_meta`) tidak disinkronkan.
- `user_key` kanonik memakai aturan `normalize_user_key` yang sudah ada:
  nomor PN tanpa `@` (mis. `628111`), LID berprefiks `lid:` (mis. `lid:123...`).
  Kolom `users.jid`, `users.lid`, `users.number` menyimpan alias lookup; migrasi
  menormalkan semua key lama dan menggabungkan alias PN/LID yang menunjuk orang
  yang sama.

### Meta

- `schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL, checksum TEXT NOT NULL)`
- `legacy_values(scope TEXT NOT NULL, owner_key TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(scope, owner_key, path))`
  untuk field lama yang tidak punya kolom eksplisit; disimpan per scalar path,
  bukan JSON. `scope` = `user|group|setting|guild|clan|sidecar|turso_store`.

### User dan ekonomi

- `users`:
  `user_key TEXT PRIMARY KEY`, `jid TEXT`, `lid TEXT`, `number TEXT`, `name TEXT`,
  `koin INTEGER NOT NULL DEFAULT 0`, `saldo INTEGER NOT NULL DEFAULT 0`,
  `energi INTEGER NOT NULL DEFAULT 99999`, `exp INTEGER NOT NULL DEFAULT 0`,
  `level INTEGER NOT NULL DEFAULT 1`,
  `is_premium INTEGER NOT NULL DEFAULT 0`, `is_partner INTEGER NOT NULL DEFAULT 0`,
  `is_banned INTEGER NOT NULL DEFAULT 0`, `is_registered INTEGER NOT NULL DEFAULT 0`, `reg_name TEXT`, `reg_age TEXT`,
  `reg_gender TEXT`, `registered_at TEXT`, `last_registered_at TEXT`,
  `registration_count INTEGER NOT NULL DEFAULT 0`,
  `has_claimed_register_reward INTEGER NOT NULL DEFAULT 0`,
  `unregistered_at TEXT`, `last_seen TEXT`, `clan_id TEXT`, `birthday TEXT`,
  `tempmail TEXT`, `active_days INTEGER NOT NULL DEFAULT 0`.
- `user_features(user_key TEXT NOT NULL, feature TEXT NOT NULL, PRIMARY KEY(user_key, feature))`
- `user_access(user_key TEXT NOT NULL, cmd TEXT NOT NULL, expired_ms INTEGER, PRIMARY KEY(user_key, cmd))`
- `user_cooldowns(user_key TEXT NOT NULL, command TEXT NOT NULL, until_ms INTEGER NOT NULL, PRIMARY KEY(user_key, command))`
- `user_settings(user_key TEXT PRIMARY KEY, levelup_notif INTEGER, rpg_levelup_notif INTEGER)`
- `user_afk(user_key TEXT PRIMARY KEY, reason TEXT, since INTEGER)`
- `user_social(user_key TEXT PRIMARY KEY, fun_partner_key TEXT, fun_tembak_target TEXT, fun_tembak_count INTEGER NOT NULL DEFAULT 0, fun_ditolak_count INTEGER NOT NULL DEFAULT 0, shooter INTEGER NOT NULL DEFAULT 0, last_streamer INTEGER)`
- `user_stats(user_key TEXT NOT NULL, stat_key TEXT NOT NULL, value INTEGER NOT NULL, PRIMARY KEY(user_key, stat_key))`
  untuk `waifuStats`, `husbuStats`, dan counter user lain yang scalar.
- `user_quests(user_key TEXT NOT NULL, quest_id TEXT NOT NULL, progress INTEGER NOT NULL DEFAULT 0, claimed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(user_key, quest_id))`
- `user_rpg_misc(user_key TEXT NOT NULL, key TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(user_key, key))`
  untuk field RPG scalar langka yang terverifikasi (`fishing`, `quest`, dll) tanpa JSON.
- Field session ephemeral yang disengaja dibuang saat migrasi (bukan data DB):
  `compare_session`, `dungeon_session`, `kyubigame_session`, `stickerly_session`,
  `rpg.dungeon_session`, `rpg.kyubigame_session`. Daftar ini harus dicatat di
  laporan migrasi dan test fixture.

### RPG dan inventory

- `user_rpg`: `user_key TEXT PRIMARY KEY`, `stamina INTEGER NOT NULL DEFAULT 100`,
  `max_stamina INTEGER NOT NULL DEFAULT 100`, `health INTEGER NOT NULL DEFAULT 100`,
  `max_health INTEGER NOT NULL DEFAULT 100`, `mana INTEGER NOT NULL DEFAULT 100`,
  `max_mana INTEGER NOT NULL DEFAULT 100`, `attack INTEGER NOT NULL DEFAULT 10`,
  `defense INTEGER NOT NULL DEFAULT 5`, `luck INTEGER NOT NULL DEFAULT 5`,
  `bank INTEGER NOT NULL DEFAULT 0`, `spouse_key TEXT`, `married_at INTEGER`,
  `love INTEGER NOT NULL DEFAULT 0`, `guild_id TEXT`, `last_hourly INTEGER`,
  `garden_max_plots INTEGER NOT NULL DEFAULT 3`.
- `user_garden_plots(user_key TEXT NOT NULL, plot_index INTEGER NOT NULL, crop TEXT NOT NULL, planted_at INTEGER NOT NULL, PRIMARY KEY(user_key, plot_index))`
- `user_pets(user_key TEXT PRIMARY KEY, pet_type TEXT NOT NULL, name TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, hunger INTEGER NOT NULL DEFAULT 0, attack INTEGER NOT NULL, defense INTEGER NOT NULL, luck INTEGER NOT NULL)`
- `user_pet_storage(id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL, pet_type TEXT NOT NULL, name TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, hunger INTEGER NOT NULL DEFAULT 100, attack INTEGER, defense INTEGER, luck INTEGER, birth_date INTEGER NOT NULL)`
- `user_expeditions(id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL, kind TEXT NOT NULL, started_at INTEGER NOT NULL, duration INTEGER NOT NULL)`
- `user_enchants(user_key TEXT NOT NULL, item TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(user_key, item))`
- `user_daily_challenge(user_key TEXT PRIMARY KEY, name TEXT NOT NULL, challenge_type TEXT NOT NULL, target INTEGER NOT NULL, reward_gold INTEGER NOT NULL, reward_exp INTEGER NOT NULL, progress INTEGER NOT NULL DEFAULT 0, date_key TEXT NOT NULL, claimed INTEGER NOT NULL DEFAULT 0)`
- `user_inventory(user_key TEXT NOT NULL, item TEXT NOT NULL, qty INTEGER NOT NULL, PRIMARY KEY(user_key, item), CHECK(qty >= 0))`

### Group

- `groups`: `chat_jid TEXT PRIMARY KEY`, `jid TEXT`, `name TEXT`,
  `welcome INTEGER`, `leave INTEGER`, `goodbye INTEGER`, `antilink INTEGER`,
  `antitoxic INTEGER`, `mute INTEGER`, `game INTEGER`, `rpg INTEGER`,
  `nsfw INTEGER`, `welcome_msg TEXT`, `goodbye_msg TEXT`, `intro TEXT`,
  `lang TEXT`, `bot_mode TEXT`, `self_admin INTEGER`, `public_admin INTEGER`,
  `only_admin INTEGER`.
- `group_settings(chat_jid TEXT NOT NULL, key TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(chat_jid, key))`
  untuk scalar tambahan group.
- `group_warnings(id INTEGER PRIMARY KEY AUTOINCREMENT, chat_jid TEXT NOT NULL, user_key TEXT NOT NULL, reason TEXT, created_by TEXT, created_at INTEGER NOT NULL)`
- `group_chat_stats(chat_jid TEXT NOT NULL, user_key TEXT NOT NULL, messages INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(chat_jid, user_key))`
- `group_muted_members(chat_jid TEXT NOT NULL, user_key TEXT NOT NULL, PRIMARY KEY(chat_jid, user_key))`
- `group_custom_replies(chat_jid TEXT NOT NULL, trigger TEXT NOT NULL, reply_text TEXT NOT NULL, created_by TEXT, created_at INTEGER NOT NULL, PRIMARY KEY(chat_jid, trigger))`
- `group_antilink_rules(chat_jid TEXT NOT NULL, pattern TEXT NOT NULL, PRIMARY KEY(chat_jid, pattern))`
- `group_toxic_words(chat_jid TEXT NOT NULL, word TEXT NOT NULL, PRIMARY KEY(chat_jid, word))`

### Setting global dan koleksi

- `settings_typed(key TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('bool','int','real','text','null')), bool_value INTEGER, int_value INTEGER, real_value REAL, text_value TEXT)`
  untuk setting scalar global; tidak ada kolom JSON.
- `bot_mode_groups(scope TEXT NOT NULL, bot_key TEXT NOT NULL, group_jid TEXT NOT NULL, PRIMARY KEY(scope, bot_key, group_jid))`
  untuk `selfGroups`, `publicGroups`, `botSelfGroups`, `botPublicGroups`.
- `owner_users(user_key TEXT PRIMARY KEY, display_name TEXT)`
- `premium_users(user_key TEXT PRIMARY KEY, expired_at INTEGER, added_at INTEGER NOT NULL)`
- `partner_users(user_key TEXT PRIMARY KEY, expired_at INTEGER, added_at INTEGER NOT NULL)`
- `guilds(id TEXT PRIMARY KEY, name TEXT NOT NULL, leader_key TEXT NOT NULL, treasury INTEGER NOT NULL DEFAULT 0, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL)`
- `guild_members(guild_id TEXT NOT NULL, user_key TEXT NOT NULL, joined_at INTEGER NOT NULL, PRIMARY KEY(guild_id, user_key))`
- `clans(id TEXT PRIMARY KEY, name TEXT NOT NULL, leader_key TEXT NOT NULL, emblem TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, wins INTEGER NOT NULL DEFAULT 0, losses INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL)`
- `clan_members(clan_id TEXT NOT NULL, user_key TEXT NOT NULL, joined_at INTEGER NOT NULL, PRIMARY KEY(clan_id, user_key))`
- `lid_cache(lid TEXT PRIMARY KEY, pn TEXT NOT NULL)`
- `banned_users(user_key TEXT PRIMARY KEY, reason TEXT, banned_at INTEGER NOT NULL)`
- `only_this_groups(chat_jid TEXT PRIMARY KEY, name TEXT, link TEXT, active INTEGER NOT NULL DEFAULT 1)`
- `bot_modes(bot_key TEXT PRIMARY KEY, mode TEXT NOT NULL)`
- `energy_caps(plugin TEXT PRIMARY KEY, cost INTEGER NOT NULL)`
- `premium_caps(plugin TEXT PRIMARY KEY, value INTEGER NOT NULL)`
- `free_caps(plugin TEXT PRIMARY KEY, value INTEGER NOT NULL)`
- `jadibot_sessions(owner_key TEXT NOT NULL, number_key TEXT NOT NULL, session_scope TEXT NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY(owner_key, number_key))`
- `jadibot_limits(owner_key TEXT PRIMARY KEY, max_sessions INTEGER NOT NULL)`
- `sewa_global(id INTEGER PRIMARY KEY CHECK(id = 1), enabled INTEGER NOT NULL DEFAULT 0)`
- `sewa_groups(chat_jid TEXT PRIMARY KEY, owner_key TEXT, expires_at INTEGER, enabled INTEGER NOT NULL DEFAULT 1, name TEXT, added_at INTEGER, added_by TEXT, is_lifetime INTEGER NOT NULL DEFAULT 0, status TEXT)`
- `github_groups(chat_jid TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1)`
- `github_watches(id INTEGER PRIMARY KEY AUTOINCREMENT, repo TEXT NOT NULL, chat_jid TEXT NOT NULL, interval_ms INTEGER NOT NULL, UNIQUE(repo, chat_jid))`
- `github_watch_channels(id INTEGER PRIMARY KEY AUTOINCREMENT, watch_id INTEGER NOT NULL REFERENCES github_watches(id) ON DELETE CASCADE, channel_jid TEXT NOT NULL, UNIQUE(watch_id, channel_jid))`
- `github_repo_state(repo TEXT PRIMARY KEY, last_event_id TEXT, last_checked_at INTEGER, etag TEXT)`
- `store_products(product_id TEXT PRIMARY KEY, name TEXT NOT NULL, price INTEGER NOT NULL, original_price INTEGER, description TEXT, product_type TEXT, detail TEXT, image TEXT, video TEXT, stock INTEGER NOT NULL DEFAULT 0, active INTEGER NOT NULL DEFAULT 1)`
- `store_product_stock_items(id INTEGER PRIMARY KEY AUTOINCREMENT, product_id TEXT NOT NULL REFERENCES store_products(product_id) ON DELETE CASCADE, detail TEXT NOT NULL, sold INTEGER NOT NULL DEFAULT 0)`
- `store_lists(list_id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT, content TEXT, image TEXT, video TEXT)`
- `store_transactions(id INTEGER PRIMARY KEY AUTOINCREMENT, trx_id TEXT, user_key TEXT, buyer_name TEXT, buyer_jid TEXT, product_id TEXT, product_name TEXT, product_type TEXT, price INTEGER, qty INTEGER, total INTEGER, stock_item_detail TEXT, status TEXT, created_at INTEGER NOT NULL, completed_at INTEGER)`
- `store_counters(name TEXT PRIMARY KEY, value INTEGER NOT NULL)`
- `cpanel_role_entries(role_id TEXT NOT NULL, user_key TEXT NOT NULL, added_at INTEGER NOT NULL, PRIMARY KEY(role_id, user_key))`
- `legacy_sellers(user_key TEXT PRIMARY KEY, panel TEXT, added_at INTEGER)`
- `sticker_commands(trigger TEXT PRIMARY KEY, sticker_path TEXT NOT NULL, created_by TEXT, created_at INTEGER NOT NULL)`
- `notif_schedules(id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL, chat_jid TEXT NOT NULL, schedule_kind TEXT NOT NULL, schedule_time TEXT NOT NULL, menu TEXT, UNIQUE(user_key, chat_jid, schedule_kind, schedule_time))`
- `notif_last_sent(user_key TEXT NOT NULL, chat_jid TEXT NOT NULL, kind TEXT NOT NULL, last_sent_at INTEGER NOT NULL, PRIMARY KEY(user_key, chat_jid, kind))`
- `autoai_personas(persona_id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt TEXT NOT NULL)`
- `autoai_configs(chat_jid TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 0, persona_id TEXT)`
- `sync_outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, table_name TEXT NOT NULL, row_key TEXT NOT NULL, op TEXT NOT NULL CHECK(op IN ('upsert','delete')), revision INTEGER NOT NULL, attempt INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, UNIQUE(table_name, row_key))`
- `sync_tombstones(table_name TEXT NOT NULL, row_key TEXT NOT NULL, revision INTEGER NOT NULL, deleted_at INTEGER NOT NULL, PRIMARY KEY(table_name, row_key))`
- `migration_cleanup(path TEXT PRIMARY KEY, kind TEXT NOT NULL, state TEXT NOT NULL, updated_at INTEGER NOT NULL)`
- `sync_meta(key TEXT PRIMARY KEY, value_int INTEGER, value_text TEXT)` untuk `next_revision` (int) dan `origin` device id (text).

`row_key` untuk tabel composite dienkode kanonik dengan komponen dipisah ``
dan escaping `%1F`/`%25`; unique `(table_name,row_key)` wajib.
## Mutation API

Mutation lama `SetUser { data: Value }`, `SetGroup { data: Value }`,
`SetSetting { key, value: Value }` berbasis JSON dihapus setelah seluruh plugin
dimigrasi. Selama masa transisi, adapter memetakan key yang dikenal ke
kolom/tabel; key yang tidak dikenal di-flatten ke `legacy_values` per scalar
path (bukan JSON) dan dicatat warning. Tidak ada kontrak `UnsupportedLegacyField`
yang bertentangan; adapter final dihapus di Task 11.

Mutation domain baru (semua dijalankan dalam satu transaksi SQLite):

- Ekonomi: `AdjustKoin { jid, delta }`, `AdjustExp { jid, delta }`,
  `AdjustEnergi { jid, delta, fallback }`, `TransferKoin { from, to, amount }`.
- User: `SetUserProfile { jid, name, birthday, tempmail, reg_name, reg_age, reg_gender }`,
  `SetUserFlag { jid, flag, value }`, `SetUserSetting { jid, key, value }`,
  `SetUserAccess { jid, cmd, expired_ms }`, `DeleteUserAccess { jid, cmd }`,
  `SetCooldown { jid, command, until_ms }`, `AddUnlockedFeature`, `RemoveUnlockedFeature`.
- RPG stat: `AdjustRpgStat { jid, stat, delta }`,
  `SetRpgStat { jid, stat, value }`, `SetSpouse { jid, spouse, now }`,
  `SetGuildId { jid, guild_id }`, `SetLastHourly { jid, at }`.
- RPG state: `GardenPlant { jid, crop, planted_at }`,
  `GardenHarvest { jid, plot_index }`, `SetGardenMaxPlots { jid, max_plots }`,
  `SetPet { jid, pet }`, `ClearPet { jid }`,
  `AddPetStorage { jid, pet }`, `RemovePetStorage { jid, id }`,
  `StartExpedition { jid, kind, started_at, duration }`,
  `ClaimExpedition { jid, id }`, `SetEnchant { jid, item, level }`,
  `SetDailyChallenge { jid, challenge }`.
- Inventory: `InventoryDelta { jid, item, delta }`,
  `TransferInventory { from, to, item, amount }`.
- Group: `SetGroupField { jid, field, value }`,
  `ClearGroupWarnings { jid }`, `SetGroupStat { jid, user_key, messages }`,
  `MuteGroupMember { jid, user_key }`, `UnmuteGroupMember { jid, user_key }`.
- Setting: `SetSettingTyped { key, value }`, `SetOwnerStatus`, `SetPremiumStatus`,
  `SetPartnerStatus`, `SetSewa`, `SetBotModeGroups`.
- Guild/clan: `GuildCreate`, `GuildJoin`, `GuildLeave`, `GuildDeposit`,
  `GuildDelete`; `ClanCreate`, `ClanJoin`, `ClanLeave`, `ClanWarResult`.
- User tambahan: `SetUserAfk`, `ClearUserAfk`, `SetUserSocial`, `SetUserStat`,
  `SetUserQuest`, `SetUserRpgMisc`.
- Group tambahan: `SetGroupSetting`, `SetGroupCustomReply`,
  `DeleteGroupCustomReply`, `AddGroupAntilinkRule`, `DeleteGroupAntilinkRule`,
  `AddGroupToxicWord`, `DeleteGroupToxicWord`, `AddGroupWarning { jid, user_key,
  reason, created_by, created_at }`.
- Setting/koleksi tambahan: `SetBannedUser`, `DeleteBannedUser`,
  `SetOnlyThisGroup`, `ClearOnlyThisGroup`, `SetBotMode`, `SetEnergyCap`,
  `SetPremiumCap`, `SetFreeCap`, `SetJadibotSession`, `DeleteJadibotSession`,
  `SetJadibotLimit`, `SetGithubGroup`, `UpsertGithubWatch`,
  `DeleteGithubWatch`, `AddGithubChannel`, `DeleteGithubChannel`,
  `SetGithubRepoState`, `UpsertStoreProduct`, `SetStoreStockItem`,
  `DeleteStoreStockItem`, `UpsertStoreList`, `InsertStoreTransaction`,
  `SetStoreCounter`, `SetCpanelRoleEntry`, `DeleteCpanelRoleEntry`,
  `SetLegacySeller`, `DeleteLegacySeller`, `SetStickerCommand`,
  `DeleteStickerCommand`, `SetNotifSchedule`, `DeleteNotifSchedule`,
  `SetNotifLastSent`, `SetAutoaiPersona`, `DeleteAutoaiPersona`,
  `SetAutoaiConfig`, `UpsertLidCache`.
- Admin: `ClearUsers`, `ClearGroups`, `ClearGuilds`, `ClearClans`,
  `ClearAllBotData`, `DeleteUser`, `DeleteGroup`, `SnapshotBackup { path }`.

Setiap batch mutation mengembalikan `Result<(), StoreWriteError>`; tidak ada
`Value` yang masuk ke kolom DB. Plugin boleh memakai `Value` sebagai DTO
balasan/read projection sampai migrasi API read typed terpisah. `users.level`
adalah level kanonik; `AdjustExp` mengubah `exp`, menghitung `level =
floor(exp/10_000)+1`, dan memperbarui `user_rpg.max_health/max_mana/max_stamina`
serta `health/mana/stamina` saat level naik dalam transaksi yang sama. `rpg.level`
di proyeksi DTO dibaca dari `users.level`. `UserFlag` wajib mencakup `Partner`.
`ClearUsers`, `ClearGroups`, `ClearGuilds`, `ClearClans`, `ClearAllBotData` hanya
menghapus tabel yang disebut dan menulis tombstone/outbox `delete`, tanpa
menghapus session WA, `schema_migrations`, atau `legacy_values`.

## Migrasi data

Entry point: `oktz migrate-db --source <database.path> --target <database.path>/oktz.db`.
CLI async memuat optional Turso legacy (`stores` + JSON `database_files`) lebih
dulu ke `LegacyRemote { stores, database_files_json }`; engine lokal sinkron
menerima `remote: Option<&LegacyRemote>` agar validasi leaf parity mencakup data
remote. Penghapusan baris Turso legacy dilakukan Task 10
(`purge_turso_legacy`) setelah verifikasi migrasi lokal + remote.

Urutan:
1. Quiesce: hentikan bot/worker atau ambil exclusive migration lock; tolak
   migrasi bila proses lain memegang DB/sesi aktif. Snapshot sumber dibaca
   konsisten (SQLite `VACUUM INTO`/backup API, bukan membaca WAL mentah).
2. Tentukan root dari path settings: folder `<database.path>` untuk `settings.json`,
   `settings.sqlite3`, `owner.json`, `premium.json`, `partner.json`; root
   `database/` untuk `lid-cache.json`, `github-monitor.json`, `prefix.json`,
   `db.json`, `cpanel/legacy_sellers.json`, `ai_chat/dpsteaai.json`,
   `stickerCommands.json`; juga cek fallback `premium.json`/`partner.json` di
   root `database/`, `src/data/autoanime_winbu_*.json`, dan `OKTZ_SETTINGS`
   custom. Semua path yang ditemukan dicatat.
3. Sumber + precedence:
   - Hybrid `settings.sqlite3` adalah sumber utama untuk `users/groups/settings`
     bila ada; `settings.json` mengisi key/row yang tidak ada. Konflik user
     dibandingkan `lastSeen` (lebih baru menang), konflik lain dilaporkan dan
     hybrid menang; hasil konflik masuk laporan validasi.
   - Sidecar digabung union; duplikat identik di-dedupe, duplikat konflik
     dilaporkan dan nilai dengan timestamp lebih baru menang.
   - Turso `stores` dibaca beserta metadata `updated_at`/`revision`/`sha256`
     bila ada. Jika lokal tidak punya key, remote dipakai; jika lokal ada, merge
     per-row memakai revision/`lastSeen`/`updated_at` (metadata hilang → lokal
     menang + konflik dilaporkan).
   - `legacy_values` untuk field yang tidak punya kolom eksplisit; path disusun
     per segmen (`field/0/key`), escaping `~`→`~0`, `/`→`~1`; `kind` salah satu
     `null|bool|int|real|text|empty_array|empty_object`.
4. Target dibuat di temp file di direktori target yang sama (filesystem sama)
   `.oktz-migrate-<ts>.db`; tolak `--target` yang sama dengan source, symlink,
   berada di `database/wa/**`, atau target non-kosong yang sudah ada. Temp DB
   memakai journal mode `DELETE` (atau `wal_checkpoint(TRUNCATE)` sebelum
   rename) dan ditutup penuh sebelum atomic rename. Buat schema +
   `schema_migrations` (version, checksum) di file temp.
5. Import semua source dalam satu transaksi `BEGIN IMMEDIATE`:
   - `users` + `user_rpg` + `user_inventory` + semua tabel anak user (termasuk
     AFK/social/stats/quests/rpg_misc/access/cooldowns),
   - `groups` + semua tabel anak group (warning/custom reply/antilink/toxic/
     chat stats/muted),
   - `settings_typed` scalar + semua tabel koleksi (owner/premium/partner/
     banned/sewa/jadibot/bot mode/caps/github/store/cpanel/sticker/notif/autoai),
   - `guilds`/`guild_members`/`clans`/`clan_members`,
   - sidecar dan field lama yang dikenal; session ephemeral dibuang sesuai daftar
     eksplisit di laporan.
6. Validasi leaf parity penuh: setiap scalar leaf source (users termasuk nested
   `rpg`/`inventory`/unknown fields, groups, settings, guilds/clans, sidecar,
   Turso stores) harus cocok dengan kolom/tabel target atau
   `legacy_values(scope,owner_key,path,kind,value_text)`, KECUALI daftar
   ephemeral-drop eksplisit di §Skema yang divalidasi terpisah (field harus
   tercatat di `dropped_ephemeral`). Termasuk null, bool, real, array/object
   kosong, duplikat sidecar, dan seluruh mapping key→tabel. Wajib juga: jumlah
   row per tabel, sum `koin/exp/energi/level/bank`, tidak ada kolom/tabel JSON/
   JSON text di target, dan `assert_relational_schema` lulus.
7. Commit transaksi, checkpoint/close temp DB, fsync file temp + parent
   directory, lalu atomic rename file temp menjadi `<database.path>/oktz.db`.
   Catat daftar file/dir yang akan dihapus ke `migration_cleanup` di DB target
   sebelum cleanup. Jika validasi gagal: rollback, hapus file temp, source tidak
   disentuh, pre-existing target tidak diubah, exit non-zero.
8. Cleanup hanya setelah commit + validasi sukses. Allowlist hapus:
   `settings.json`, `settings.sqlite3`, `settings.sqlite3-wal/shm`, `owner.json`,
   `premium.json`, `partner.json`, `lid-cache.json`, `github-monitor.json`,
   `prefix.json`, `db.json`, `db_backup_*.json`, `cpanel/legacy_sellers.json`,
   `ai_chat/dpsteaai.json`, `stickerCommands.json`, state JSON anime
   (`src/data/autoanime_winbu_*.json`), dan baris Turso `stores` bot +
   `database_files` berjenis JSON setelah terverifikasi. Jangan hapus file yang
   tidak ada di allowlist, `database/wa/**`, `storage/**`, atau target DB.
   Prune hanya direktori yang menjadi kosong akibat penghapusan allowlist,
   memakai `symlink_metadata` (tidak mengikuti symlink); folder aktif DB
   dipertahankan. Hapus baris `migration_cleanup` lokal setelah sukses; kegagalan
   cleanup lokal dicatat warn dan di-retry saat boot tanpa mengulang migrasi.
   Baris cleanup remote (`kind='turso_store'`/`turso_file`) diproses dan
   di-retry oleh Task 10 `purge_turso_legacy` setelah verifikasi remote; sampai
   berhasil, `restore_missing_files` tetap menolak JSON legacy.
9. Boot: bila `oktz.db` valid dan `schema_migrations` versi/checksum benar:
   - jika ada baris `migration_cleanup` lokal atau remote, retry cleanup
     tersebut (local files + Turso purge) tanpa migrasi ulang;
   - jika hanya ditemukan file legacy allowlist tersisa tanpa marker, jalankan
     cleanup allowlist idempotent + warn, JANGAN auto-migrasi dan JANGAN gagalkan
     boot hanya karena file legacy allowlist tersisa;
   - jika `oktz.db` belum ada, jalankan migrasi otomatis hanya bila source legacy
     valid; jika versi schema salah/DB rusak, tampilkan error eksplisit. Migrasi
     tidak pernah menimpa DB final yang sudah ada.

## Turso row-level

- Tabel Turso memakai nama/kolom yang sama dengan SQLite untuk seluruh tabel
  sinkron; tabel lokal-saja (`schema_migrations`, `sync_outbox`,
  `sync_tombstones`, `migration_cleanup`, `legacy_values`, `sync_meta`) tidak
  disinkronkan.
- Setiap tabel sinkron punya `updated_at`, `revision`, `deleted`, `origin`.
  `revision` dialokasikan dari `sync_meta.next_revision` di dalam transaksi
  mutation yang sama dengan insert `sync_outbox` (atomic; bukan timestamp saja);
  `origin` = device id lokal stabil di `sync_meta`.
- Worker membaca batch outbox berurutan `id`, menulis UPSERT/TOMBSTONE ke Turso
  dengan CAS: hanya menang bila `excluded.revision > existing.revision`, atau
  revision sama dan `(excluded.updated_at, excluded.origin)` lebih besar. Delete
  tidak menghapus row remote; set `deleted=1` + revision baru (tombstone remote),
  sehingga upsert lama dengan revision lebih kecil ditolak. `sync_tombstones`
  lokal tetap antre sampai remote ack; tabel remote tidak pernah kehilangan row
  tombstone (dibersihkan hanya oleh operator/retensi setelah semua device lewat).
- Outbox unique `(table_name,row_key)` dengan coalescing: op terbaru menang dan
  revision naik; row outbox dihapus per row setelah remote sukses. Retry
  idempotent, `attempt` bertambah, batas retry/dead-letter dicatat; partial batch
  aman diulang karena CAS revision. `SyncReport` memuat pushed/skipped/failed/
  conflicts/errors.
- Boot sync: drain outbox lokal yang belum terkirim dulu, lalu merge per-row
  berdasarkan revision/updated_at; row lokal yang belum tersinkron tidak boleh
  ditimpa restore remote. Turso schema version dicek/dimigrasi sebelum sync.
- Tidak ada tabel `stores` JSON untuk data bot. Legacy `stores` dan
  `database_files` JSON dimigrasi sekali ke tabel relasional setelah verifikasi,
  lalu dihapus/diabaikan. `database_files` hanya boleh menyimpan snapshot SQLite
  (`kind='sqlite'`) untuk backup; `restore_missing_files` menolak/mengabaikan
  path JSON legacy agar tidak membangkitkan file yang sudah dihapus.
- Retry/backoff eksisting dipertahankan; shutdown flush final melakukan sync
  outbox + tombstone dengan batas waktu, error tidak menghapus outbox.

## Non-goals

- Tidak mengubah protokol WhatsApp, format reply/kartu, atau teks perintah.
- Tidak memigrasikan `storage/session/**`, `database/wa/**`, `creds.json`.
- Tidak memindahkan session in-memory game/konfirmasi ke DB.
- Tidak menjadikan seluruh `Ctx`/`Reply` typed Rust struct pada proyek ini;
  batas typed wajib ada di mutation + persistence DB.

## Validasi dan risiko

- Fixture legacy: user tanpa field, `balance`/`limit`, `-1` unlimited, LID,
  `rpg` nested (`garden/pet/expeditions/enchants/dailyChallenge`), inventory
  banyak item, guild/clan, sidecar, settings scalar/koleksi, field asing,
  konflik hybrid SQLite vs JSON, key LID/PN, session ephemeral, Turso stores lama.
- Leaf parity penuh + idempotensi migrasi + cleanup partial-failure/retry; DB
  sumber dan target pre-existing tidak berubah saat gagal; file Turso JSON tidak
  dibangkitkan restore setelah cleanup.
- Reset/backup: `resetdb`/`hapusdata` memakai `Mutation::SnapshotBackup` SQLite
  (`VACUUM INTO database/backups/pre-reset-<ts>.sqlite3`) atau jalur backup
  non-JSON; tidak menulis `db_backup_*.json`/JSON state dan reply path harus
  menunjuk file snapshot SQLite.
- Race test: koin/exp/energi paralel, exp flush vs plugin, transfer double
  spend, inventory transfer, guild/clan join/deposit, target rob/arena/duel.
- Tidak ada kolom/tabel JSON: test query `sqlite_master` + `PRAGMA table_info`
  menolak nama/tipe `json`, `data`, `blobs`.
- Rollback: semua mutasi satu transaksi; gagal tengah tidak mengubah baris.
- Regression plugin owner/RPG/user/game + test Turso roundtrip/merge.
