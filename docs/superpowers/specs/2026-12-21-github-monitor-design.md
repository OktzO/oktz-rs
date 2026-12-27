> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# GitHub repo monitor — Design

Tanggal: 2026-12-21
Status: draft — menunggu persetujuan user

## Intent

Bot memantau repository GitHub dan mengirim notifikasi event (star, fork, commit,
issue, pull request, release) secara otomatis ke chat grup dan saluran
(`@newsletter`) yang dikonfigurasi bot. Format pesan mengikuti gaya
`『 emoji EVENT · ACTION 』` yang dipilih user, dengan field tree, kutipan body,
link di akhir, dan kartu preview website besar (thumbnail Open Graph GitHub)
di bawah pesan.

## Keputusan user

- Chat pribadi TIDAK didukung. Target hanya grup dan saluran/newsletter.
- Saluran dipetakan otomatis dari `config.saluran.id` (channel bot), jadi
  setiap watch grup mengirim ke grup tersebut + saluran bot.
- Command cukup satu bentuk utama:
  `.ghwatch <interval> <user/repo>` dengan interval pilihan user, minimal `1m`
  dan maksimal `1h`. Interval disimpan per watch repo di grup tersebut.
- Notifikasi membawa preview website besar: thumbnail Open Graph GitHub
  (1200×600) di-upload sebagai `thumbnail-link`, lalu URL GitHub tampil di
  bawahnya sebagai link.
  - `『 ⭐ STAR 』` + `> owner/repo` + `*@user starred the repository*` +
    `• *Time* : ... UTC` + URL repo.
  - `『 🔀 PULL REQUEST · OPENED 』` + judul PR + field Author/Branch/Changes/
    Commits/Time + kutipan body + URL PR.
  - `『 📝 COMMIT 』` + judul commit + field Author/Branch/SHA/Time + URL commit.
  - Event lain (fork, issue, release, dan action closed/merged/reopened)
    disusun mengikuti gaya yang sama.

## Goals

- Event yang didukung: star, fork, commit (push), issue opened/closed/reopened,
  pull request opened/reopened/closed/merged, release published.
- Satu poll global per repo; hasil event dikirim ke semua chat subscriber repo
  tersebut sesuai filter event masing-masing chat.
- Baseline senyap saat repo pertama kali dipantau: event lama tidak dikirim.
- Dedupe event ID dan persist state supaya restart bot tidak mengirim ulang.
- Setting per chat tersimpan di store dan bisa diubah lewat command.
- Token GitHub opsional lewat env `GITHUB_TOKEN`; tanpa token tetap jalan dengan
  batas 60 request/jam per IP dan backoff saat kena limit.

## Non-goals

- Webhook receiver (panel tidak membuka port publik).
- Chat pribadi tidak menerima notifikasi dan command di chat pribadi ditolak.
- Digest/ringkasan statistik periodik (star count, fork count, dll). Notifikasi
  hanya berbasis event.
- Komentar issue/PR, review PR, branch/tag creation, workflow run, commit status.
- Backfill event lama untuk subscriber baru.
- Kirim ke channel/newsletter lain selain `config.saluran.id` atau ke jadibot.

## Constraints

- Resource panel 4 vCPU / 8 GiB; poller harus tidur saat tidak ada subscriber,
  satu request per repo per siklus, dan tidak memblokir runtime tokio.
- `ctx.http`/`ureq` sinkron; request jaringan poller dijalankan di
  `spawn_blocking`.
- Jangan simpan/log token GitHub di store, state, atau reply command.
- Repo belum punya scheduler plugin umum; background task ditempel ke lifecycle
  pipeline yang sudah ada (`PipelineWiring`/`Pipeline`) supaya ikut berhenti
  saat shutdown/reconnect.

## Pendekatan

1. **Background poller + plugin setting per chat (dipilih).**
   Task di `oktz-wa` polling GitHub Events API untuk union repo yang dilanggan,
   lalu kirim pesan via `MessageSender` pipeline aktif. Plugin `ghwatch`
   mengurus command dan menyimpan setting di `settings.json`.
2. **Command manual saja.** Plugin fetch statistik saat dipanggil. Ditolak:
   tidak ada notifikasi otomatis yang diminta user.
3. **Webhook receiver.** Butuh server publik + secret + pengelolaan delivery.
   Ditolak: tidak cocok dengan panel Pterodactyl yang hanya menjalankan proses
   bot.

## Desain

### Command

Plugin baru `ghwatch`, kategori `tools`, alias `ghmonitor`,
`githubmonitor`, `monitorgh`. Hanya grup; perubahan setting hanya admin grup
atau owner bot. Bentuk utama:

- `.ghwatch <interval> <owner/repo>` — subscribe/update repo di grup ini
  dengan interval pilihan user (`1m`–`1h`, contoh `5m`, `30m`, `1h`). Watch
  otomatis juga dikirim ke saluran bot (`config.saluran.id`) kalau terisi.
- `.ghwatch` — tampilkan daftar watch grup ini + status saluran.
- `.ghwatch del <owner/repo>` — hapus repo dari grup ini.
- `.ghwatch off` / `.ghwatch on` — matikan/nyalakan watch grup ini.
- Validasi interval: hanya angka + satuan `m`/`menit`/`h`/`jam`, 1m = 60_000 ms
  dan 1h = 3_600_000 ms; di luar itu ditolak.
- Validasi `owner/repo`: hanya `[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+`, tanpa
  `..`/slash tambahan; disimpan lowercase, ditampilkan pakai `full_name` dari
  GitHub.
- Batas: maksimal 20 repo per grup dan 100 chat/repo unik global. Estimasi
  request/jam = `sum(ceil(60000 / intervalMs))` per repo unik (interval minimum
  antar grup yang menonton repo itu). Tanpa `GITHUB_TOKEN` total estimasi harus
  `<= 60`; dengan token `<= 4500`. Di atas batas, command ditolak dengan pesan
  jelas agar pasang token atau perbesar interval.

### Setting dan state

Setting global di `settings.json` key `githubMonitor` (lewat
`Mutation::SetSetting`):

```json
{
  "chats": {
    "<group-jid>": {
      "enabled": true,
      "repos": {
        "tulir/whatsmeow": {
          "intervalMs": 300000
        }
      }
    }
  }
}
```

- Hanya JID grup (`...@g.us`) yang disimpan di `chats`. Chat pribadi ditolak
  plugin dan diabaikan poller.
- Saluran tujuan tidak disimpan di sini; poller membaca `config.saluran.id`
  (harus berakhiran `@newsletter`). Semua repo yang ditonton grup aktif otomatis
  dikirim juga ke saluran itu, sekali per event (destinasi di-dedupe).
- State poller di `database/github-monitor.json` (tulis atomik lewat
  `JsonStore::write`), berisi per repo: daftar `seen` event ID (maks 200
  terbaru), flag `baseline`, `lastPollMs`, `lastError`. Tidak berisi token.
- Entri state repo dihapus saat repo tidak lagi ada di grup `enabled` mana pun
  (termasuk setelah `del`, `off`, atau grup dihapus), sehingga poll berikutnya
  bersih dan tidak ada GC state yatim. Subscribe ulang = baseline senyap.

### Poller

- Worker background dimulai dari `Pipeline::attach` **hanya untuk sesi utama
  (non-jadibot)**, satu worker per proses, memakai instance `Pipeline` aktif,
  dan dihentikan lewat `worker_tasks` saat reconnect/shutdown. Worker tidak
  boleh jalan di jadibot dan tidak menulis state dari jadibot.
- Worker bangun tiap 15 detik: baca `settings.githubMonitor` + channel id;
  kumpulkan per repo unik interval minimum dari grup `enabled` yang menonton
  repo itu dan destinasi = grup-grup tersebut + channel bot (kalau ada). Hapus
  state repo yang tidak lagi punya subscriber. Jika tidak ada watch, tidak ada
  HTTP request.
- Repo dipoll kalau `now - lastPollMs >= intervalMs` repo itu (first due
  langsung, interval 1m–1h per repo). Panggil
  `GET https://api.github.com/repos/{owner}/{repo}/events?per_page=100`
  (maks 2 halaman kalau ada `Link` rel next) di `spawn_blocking`, header
  `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2026-03-10`,
  dan `Authorization: Bearer <GITHUB_TOKEN>` kalau env terisi.
- Request berurutan antar repo dengan jeda kecil; status 403/429 dengan header
  rate limit menghentikan siklus dan menunda poll berikutnya sampai reset
  (di-cap, mis. maksimal 1 jam). 404/410/451 dicatat sebagai `lastError` repo
  tanpa spam ke chat. Error jaringan dicatat dan dicoba lagi siklus berikutnya.
- Event yang belum ada di `seen` diurutkan dari `created_at` paling lama,
  maksimal 10 event per repo per siklus (sisanya ditandai seen dan di-log agar
  tidak flood). Event ID yang sudah diproses selalu masuk `seen`.
- Repo tanpa state = baseline: simpan ID event yang ada, kirim 0 notifikasi.
- Kirim tiap event sebagai satu pesan preview link ke tiap grup subscriber
  yang `enabled` + channel bot sesuai filter. Kirim lewat method baru di
  `Pipeline` yang melewati jalur `render_reply`/`deliver` + throttle kirim
  yang sudah ada; gagal kirim ke satu chat tidak menghentikan chat lain. Event
  tetap ditandai seen supaya tidak dobel saat restart.

### Preview website besar

- Setiap pesan event memakai `Reply::Preview` dengan `preview_type = 0`
  (`NONE`), `text` = teks notifikasi lengkap (dengan URL di baris terakhir),
  `url` = URL halaman GitHub event, `title`/`description` ringkas dari event,
  dan `thumbnail` = URL Open Graph GitHub:
  `https://opengraph.githubassets.com/<64 nol>/<owner>/<repo>[/pull/<n>|/issues/<n>|/commit/<sha>|/releases/tag/<tag>]`.
  Gambar Open Graph GitHub 1200×600 (release 1200×630) diverifikasi tersedia
  untuk repo, issue, PR, commit, dan release.
- Pipeline yang sudah ada mengunduh thumbnail, memotong JPEG 320px untuk
  `jpegThumbnail`, meng-upload gambar penuh sebagai `thumbnail-link`, lalu
  mengisi `thumbnailDirectPath`/`thumbnailSha256`/`thumbnailEncSha256`/
  `mediaKey`/`mediaKeyTimestamp`. Perbaikan yang diperlukan: `thumbnailWidth`
  dan `thumbnailHeight` memakai dimensi gambar asli (mis. 1200×600), bukan
  dimensi thumbnail 320px, supaya klien WA merender kartu preview besar.
- Kalau upload thumbnail gagal, pesan teks + link tetap terkirim (fallback
  yang sudah ada).
- Thumbnail URL hanya diambil dari host tetap `opengraph.githubassets.com`
  yang dibentuk dari data event tervalidasi, bukan URL bebas dari repo.

### Mapping event GitHub

| Event API | Action / syarat | Jenis | Data utama |
| --- | --- | --- | --- |
| `WatchEvent` | `started` | `star` | actor, repo, created_at |
| `ForkEvent` | — | `fork` | actor, forkee.full_name/default_branch/html_url |
| `PushEvent` | tiap item `payload.commits` | `commit` | ref, head, commit id/message/author, sender, created_at |
| `IssuesEvent` | opened/closed/reopened | `issue` | issue number/title/user/labels/comments/body/html_url, actor |
| `PullRequestEvent` | opened/reopened/closed (`merged=true` = MERGED) | `pr` | PR number/title/user/head/base/changed_files/additions/deletions/commits/body/html_url, event created_at |
| `ReleaseEvent` | `published` | `release` | release tag_name/name/author/assets/body/html_url/published_at |

Event API lain diabaikan.

### Format pesan

Aturan umum (persis gaya contoh user):

- Header: `『 {emoji} {LABEL} 』` (spasi di dalam `『` dan `』` seperti contoh).
- Baris repo: `> owner/repo` dari `repo.name` (atau full_name parent untuk
  fork/issue/PR/release), lalu baris kosong.
- Baris aksi/judul dicetak bold `*...*`.
- Field tree pakai `┌`, `├`, `└` dengan bentuk `{mark} *Label* : value`; label
  dan titik dua dipisah spasi persis seperti contoh.
- Body excerpt hanya untuk ISSUE, PULL REQUEST, dan RELEASE; COMMIT tidak
  punya excerpt. Jika body tidak kosong: baris kosong, lalu setiap baris
  kutipan diawali `> `, whitespace dirapikan, dipotong 300 karakter dan diberi
  `...` jika terpotong. Baris kosong sebelum URL.
- URL mentah di baris terakhir tanpa tanda baca.
- Waktu format `DD Mon YYYY, HH:MM UTC` dengan bulan Inggris
  (`Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec`), selalu UTC.
- Tidak ada mention/reaction; satu event = satu pesan teks.

#### STAR

```
『 ⭐ STAR 』
> tulir/whatsmeow

*@superlukastwitch-lang starred the repository*

• *Time* : 20 Dec 2026, 06:04 UTC

https://github.com/tulir/whatsmeow
```

#### FORK

```
『 🍴 FORK 』
> owner/repo

*@user forked the repository*

┌ *Fork* : user/repo
├ *Branch* : main
└ *Time* : 20 Dec 2026, 06:04 UTC

https://github.com/user/repo
```

#### COMMIT

```
『 📝 COMMIT 』
> oxidezap/whatsapp-rust

*fix(voip): validate STUN framing in is_whatsapp_pong (#2454)*

┌ *Author* : Juan Manuel (@JuanMCanchala)
├ *Branch* : main
├ *SHA* : `8ea869c`
└ *Time* : 20 Dec 2026, 22:27 UTC

https://github.com/oxidezap/whatsapp-rust/commit/8ea869c416ffcf75b40c2a27e27817e72ccb3689
```

- Author: `commit.author.name`, ditambah ` (@login)` dari `sender.login` kalau
  login ada.
- Judul commit = baris pertama `commit.message`; baris sisanya diabaikan (tidak
  ada excerpt body). `Branch` = `payload.ref` tanpa prefix `refs/heads/`;
  `SHA` = 7 karakter pertama `commit.id`; URL memakai `commit.id` lengkap.

#### ISSUE

```
『 🐛 ISSUE · OPENED 』
> owner/repo

*#123 Judul issue*

┌ *Author* : @user
├ *Labels* : bug, help wanted
├ *Comments* : 0
└ *Time* : 20 Dec 2026, 06:04 UTC

> Isi issue yang dipotong maksimal 300 karakter...

https://github.com/owner/repo/issues/123
```

- Action lain: `✅ ISSUE · CLOSED` dengan field `Author`, `Closed by`
  (`@actor`), `Labels`, `Time`; `🔄 ISSUE · REOPENED` dengan `Author`,
  `Reopened by`, `Labels`, `Time`. Baris `Labels` memakai `-` jika kosong.

#### PULL REQUEST

```
『 🔀 PULL REQUEST · OPENED 』
> tulir/whatsmeow

*#1435 newsletter: compare platform enum value in convertQueryID*

┌ *Author* : @JuanMCanchala
├ *Branch* : fix/newsletter-convert-query-id-platform → main
├ *Changes* : 2 files  +88  -1
├ *Commits* : 1
└ *Time* : 20 Dec 2026, 21:38 UTC

> In convertQueryID, ... dipotong 300 karakter ...

https://github.com/tulir/whatsmeow/pull/1435
```

- Header action: `OPENED`, `REOPENED`, `CLOSED`, `MERGED` (closed dengan
  `merged=true` jadi `MERGED`). Untuk closed/merged tambah field
  `├ *{Merged by|Closed by}* : @actor` sebelum `Time`? Tidak: field tetap
  Author/Branch/Changes/Commits/Time, action cukup di header.

#### RELEASE

```
『 🚀 RELEASE · PUBLISHED 』
> owner/repo

*Release v1.2.0*

┌ *Author* : @user
├ *Tag* : `v1.2.0`
├ *Assets* : 3
└ *Time* : 20 Dec 2026, 06:04 UTC

> Catatan release dipotong maksimal 300 karakter...

https://github.com/owner/repo/releases/tag/v1.2.0
```

- Judul = `release.name`; kalau kosong pakai `release.tag_name`.

### Keamanan dan batas

- Token hanya dibaca dari env `GITHUB_TOKEN` di proses poller, tidak pernah
  ditulis ke store/state/log/balasan command. Error HTTP di-redact dari header
  Authorization.
- Semua request hanya ke host tetap `api.github.com`; `owner/repo` divalidasi
  sebelum masuk URL.
- Konten dari GitHub (judul/body/author) diperlakukan sebagai teks biasa,
  dipotong, dan tidak pernah menambah mention JID.
- Batas event per siklus, batas repo/chat, dan backoff rate limit mencegah
  spam dan pemakaian quota berlebih.

### Validasi

- Unit test format persis: fixture event untuk STAR, PR opened, COMMIT
  menghasilkan string yang sama dengan contoh di atas; fork, issue
  opened/closed/reopened, PR merged/closed, release; body kosong/terpotong;
  waktu UTC dan bulan Inggris; URL preview Open Graph per jenis event.
- Unit test plugin: add/update/del/on/off/list, validasi interval 1m–1h,
  validasi nama repo, izin admin grup, chat pribadi ditolak, batas repo dan
  estimasi quota, status tidak mengubah store bila read-only.
- Unit test poller: baseline senyap, dedupe lintas poll/restart, dua grup +
  saluran berbagi satu fetch, grup disabled tidak dikirimi, GC state repo
  hilang, error HTTP/rate limit menghentikan siklus, pagination Link next,
  batas 10 event, tulis state atomik.
- Test render preview: `Reply::Preview` preview_type 0 + thumbnail URL
  menghasilkan rendered media `PendingPreview` dengan URL Open Graph; patch
  preview memakai dimensi asli bila tersedia.
- Test integrasi ringan dengan stub `HttpGet`/message sender; tanpa jaringan
  nyata di test wajib.
- Setelah implementasi: `cargo fmt`, `cargo clippy --release --all-targets`,
  `cargo check --workspace`, dan test terfokus modul baru.

## Yang diserahkan ke builder

- Nama file/modul persis, letak hook worker di `oktz-wa`, dan bentuk method
  kirim baru di `Pipeline`.
- Apakah command reply memakai katalog i18n atau teks Indonesia langsung;
  ikuti pola plugin terdekat.
- Detail redaksi pesan error/status command (yang penting jelas dan tidak
  membocorkan token).
