#!/usr/bin/env node
// Launcher Node.js untuk binary Rust `oktz` (panel egg Node.js).
// Kalau bin/oktz belum ada, binary diunduh dari GitHub Release repo ini.
// Versi target diambil dari tag rilis terbaru, jadi rilis baru terambil
// otomatis tanpa perlu menanda versi manual.
// Path dihitung dari lokasi berkas ini, bukan cwd panel.
// Argumen diteruskan; tanpa argumen = mode `run`. Sinyal dan exit code
// diteruskan ke/dari anak supaya panel bisa membedakan stop vs crash.
//
// Tanpa argumen launcher ikut urutan bot JS lama:
//   1. creds.json ada dan sudah paired -> run
//   2. Turso aktif dan punya sesi      -> pulihkan snapshot utuh (creds + db), run
//   3. belum ada sesi                  -> pairing code / QR, lalu run
//
//   node launcher.js [argumen oktz...]
//   OKTZ_BIN=/path/ke/oktz node launcher.js
import { execFileSync, spawn } from "node:child_process";
import {
  accessSync,
  chmodSync,
  constants,
  existsSync,
  mkdirSync,
  copyFileSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { gunzipSync } from "node:zlib";

const FILE_INI = fileURLToPath(import.meta.url);
const AKAR = path.dirname(FILE_INI);
const REPO = "OktzO/oktz-rs";
const require = createRequire(import.meta.url);

// Muat .env (jika ada) supaya setting env-first konsisten dengan binary Rust.
try {
  const envPath = path.join(AKAR, ".env");
  if (existsSync(envPath)) {
    for (const baris of readFileSync(envPath, "utf8").split(/\r?\n/)) {
      const trimmed = baris.trim();
      if (!trimmed || trimmed.startsWith("#")) continue;
      const idx = trimmed.indexOf("=");
      if (idx <= 0) continue;
      const kunci = trimmed.slice(0, idx).trim();
      let nilai = trimmed.slice(idx + 1).trim();
      if (
        (nilai.startsWith('"') && nilai.endsWith('"')) ||
        (nilai.startsWith("'") && nilai.endsWith("'"))
      ) {
        nilai = nilai.slice(1, -1);
      }
      if (process.env[kunci] === undefined) process.env[kunci] = nilai;
    }
  }
} catch {}
// Modul ini juga diimpor test; efek samping (unduh binary, spawn bot)
// hanya boleh jalan kalau file ini yang jadi entry point.
const UTAMA = (() => {
  const p = process.argv[1];
  if (!p) return false;
  try {
    return realpathSync(p) === realpathSync(FILE_INI);
  } catch {
    return false;
  }
})();
// Statis dipilih lebih dulu: binary dinamis butuh loader glibc, dan panel
// Alpine/musl tidak punya loader itu sehingga exec gagal ENOENT walau
// berkasnya ada. Kalau rilis belum punya aset statis, pakai aset dinamis.
// `OKTZ_ASET` bisa memaksa nama aset tertentu.
const ASET_STATIS = "oktz-linux-x64-static";
const ASET_GLIBC = "oktz-linux-x64";
const ASET = process.env.OKTZ_ASET || ASET_STATIS;
// Versi binary yang dipasang panel. Target sebenarnya diambil dari tag
// rilis terbaru (lihat `ambilVersiTerbaru`), jadi rilis baru terambil
// otomatis tanpa menanda manual di sini. `VERSI_BIN` cuma cadangan saat
// GitHub tidak bisa dihubungi.
//
// v0.1.5 — kartu native-flow (menu/tabel/tombol) + 11 replyVariant.
// v0.1.6 — binary baca fixture sesi dari env (perbaiki "Bad Mac"/decrypt gagal).
// v0.1.7 — seluruh plugin terdaftar (749/793) + seluruh test hijau.
// v0.1.8 — cakupan penuh: proteksi grup, downloader, command lookup.
// v0.1.9 — plugin stalkdc + kartu menu native-flow.
// v0.2.14 — kartu native-flow (menu/tabel/tombol) + 11 replyVariant.
// v0.2.16 — config penuh lewat .env (config.json dihapus); owner/premium dan
//           admin grup benar di grup ber-addressing LID (sender_alt);
//           perbaiki loader .env (regex split salah escape).
// v0.2.17 — .addpremium jalan (add/del/list premium); premium aktif tanpa
//           restart; ffmpeg dari bin/ atau PATH, tanpa npm.
// v0.2.18 — mirror Turso (lowdb + tabel session, boot sync seed/restore);
//           pesan error ikut replyVariant; .toimg/.rvo/.ptv/.setbio/.setname/
//           .setpp/.delpp/.block/.unblock fungsional penuh.
// v0.2.20 — .bratvid/.bratvid2 animasi + teks rata kiri; perbaiki flag VP8X sticker/brat (alpha/animasi/EXIF) yang membuat
//           WebP ditolak WA saat diunduh.
// v0.2.38 — sticker (.bratimg/.bratvid/.s) + kartu thumbnail .play;
//           ffmpeg+ffprobe statis otomatis dari aset rilis ke bin/ (tanpa npm).
// v0.2.45 — .promote/.demote benar-benar jalan; .smeme PNG→WebP+EXIF (stiker
//           tidak kosong lagi); gate antitagsw; welcome/goodbye tipe-2 kirim
//           foto PP peserta, gagal → asset lokal pp-kosong.
// v0.2.46 — welcome/goodbye tipe 7 = kartu interaktif berfoto PP seperti
//           (body teks sapaan penuh + quick_reply + badge saluran).
// v0.2.47 — handler plugin jalan di thread blocking (bukan worker tokio);
//           alokator jemalloc: RSS kembali ke OS, multi-command tidak antre.
// v0.2.48 — store: serialisasi sekali per batch mutasi (clone-on-write);
//           decode gambar eksternal dibatasi batas piksel sharp (16383²).
// v0.2.55 — UI log terminal baru: rail pesan `HH:MM:SS │ nama ~ chat`,
//           status kirim ✓/✕ (hanya saat bot benar-benar mengirim), log
//           sistem `[tag]` berwarna per subsistem; mati otomatis saat pipe.
// v0.2.59 — `.play2`: timeout unduh audio 60 dtk + pesan galat memuat sebab
//           tiap tahap; launcher memasang ulang `bin/ffmpeg` yang terpotong.
// v0.2.60 — AIRich (`.ai`, `.ytplay`, play2) akhirnya muncul di chat: stanza
//           `botForwardedMessage` salah diklasifikasi `media` tanpa
//           `mediatype` sehingga server ACK tapi klien render kosong.
// v0.2.81 — runtime tokio adaptif vCPU (1 core = current-thread, >1 =
//           multi-thread sebanyak core); scheduler: batas paralel mengikuti
//           vCPU, peta timer/antrean per-chat dipangkas (tanpa tumbuh tanpa
//           batas di bot berumur panjang).
// v0.2.82 — ffprobe dihapus dari aset/unduhan: durasi video stiker dibaca
//           dari `ffmpeg -i` sendiri, menekan storage panel (~78 MB).
// v0.2.83 — `.waifu`/`.neko` dll: unduhan gambar lewat UA browser (CDN
//           nekos.best balas 403 tanpa itu); `.mywaifu` pindah dari
//           `api.waifu.im` (DNS mati) ke `api.nekosapi.com`; `.ai` retry
//           sesi basi + fallback unlimitedai/qwen3; unggah gambar dapat
//           host cadangan ketiga (nekohime).
// v0.2.84 — gate anti grup (`.antilinkall`/`.antilinkgc`/`.antitagsw`) kini
//           jalan walau pesan tanpa body (tag status/media tanpa caption);
//           thumbnail semua replyVariant selalu acak dari `assets/image/shuffle`.
// v0.2.85 — `.nanobanana`/`.bananagen` pindah ke route hidup `/ai-image/
//           notegpt-nano` (route lama 500) + timeout AI 90s; sticker pack
//           Sticker.ly dikonversi ke WebP dan satu sticker gagal tidak lagi
//           membatalkan seluruh pack.
// v0.2.86 — `.fakecall`/`.fakecall-ios` ikut API baru (`GET /canvas/
//           call-andro|call-ios`, avatar via `pp`); `.afk` kini menghapus
//           status dan membalas saat user kembali (checkAfk diport).
// v0.2.115 — log pesan gaya badge `[TIPE] nama(id) [REPLY] » isi` + status
//           `↳ ✓ Terkirim`; tracing ringkas `[jam] [tag]` + `OKTZ_LOG`;
//           penanda `oktz bot online` untuk deteksi Running panel.
// v0.2.116 — log per-pesan `pesan inbound diproses` & `gate anti grup` turun ke
//           level debug (default `info` bersih); lihat lagi dengan `OKTZ_LOG=debug`.
// v0.2.130 — welcome/goodbye: metadata gagal tidak membatalkan sapaan; gambar
//           fallback PP peserta → `pp-kosong` (retry kalau PP gagal kirim);
//           kegagalan kirim satu peserta tidak menghentikan peserta lain.
// v0.2.131 — audit RAM/safety: durabilitas write-behind session + retry
//           snapshot Turso, guard SSRF ureq (proxy env dinonaktifkan), restore
//           artefak rollback aman, exp anti lost-update, redaksi data sensitif,
//           patch advisory tokio/ureq/rustls, `.play2` hanya premium ke atas.
// v0.2.133 — `.nanobanana` pakai api-faa (unggah pixhost.to) + prompt bebas;
//           `seaart::live3d` mengikuti API baru untuk semua plugin `to*`.
// v0.2.134 — `.nanobanana` hanya untuk premium/partner/owner.
// v0.2.139 — 14 command NSFW premium (NekoBot/waifu.best/yt-dlp/r34vid), tanpa API key.
export const VERSI_BIN = "v0.2.139";

/** Jeda sebelum keluar dengan kode gagal, supaya panel tidak restart seeketap. */
export function jedaMundurMs(code, signal, env = process.env) {
  if (signal || !code) return 0;
  const n = Number(env.OKTZ_RESTART_DELAY_MS ?? 10000);
  return Number.isFinite(n) && n > 0 ? n : 0;
}
export function sha256(data) {
  return createHash("sha256").update(data).digest("hex");
}
export async function verifikasiChecksum(nama, tag, data, fetchImpl = fetch) {
  const r = await fetchImpl(urlAset(tag, `${nama}.sha256`));
  if (!r.ok) {
    throw new Error(`checksum ${nama} tidak tersedia: HTTP ${r.status}`);
  }
  const hex = Buffer.from(await r.arrayBuffer()).toString("utf8").trim().split(/\s+/)[0];
  if (hex.toLowerCase() !== sha256(data).toLowerCase()) {
    throw new Error(`checksum ${nama} tidak cocok`);
  }
  return true;
}

/**
 * Tag rilis dari URL GitHub: `.../releases/tag/<tag>` atau
 * `.../releases/download/<tag>/<aset>`.
 *
 * @param {string} url
 * @returns {string|null} tag (mis. `v0.1.8`), atau null.
 */
export function tagDariUrl(url) {
  const m = /\/releases\/(?:tag|download)\/([^/?#]+)/.exec(url || "");
  return m ? decodeURIComponent(m[1]) : null;
}

/**
 * URL unduh aset. Tag diisi → URL per-tag (deterministik, cocok dengan
 * penanda versi); tag kosong → URL "terbaru".
 *
 * @param {string|null} tag
 * @param {string} nama
 * @returns {string}
 */
export function urlAset(tag, nama) {
  const dasar = tag
    ? `https://github.com/${REPO}/releases/download/${tag}`
    : `https://github.com/${REPO}/releases/latest/download`;
  return `${dasar}/${nama}`;
}

/**
 * Tag rilis terbaru dari redirect `releases/latest`.
 *
 * Pakai redirect, bukan API: API sering kena rate limit 403 dari IP panel,
 * sedangkan `releases/latest` cuma redirect ke halaman `/tag/<tag>`.
 *
 * Tanpa tag, `siapkanBinary` menganggap binary di disk masih mutakhir — satu
 * lookup yang timeout berarti panel tertahan di rilis lama selamanya. Karena
 * itu timeout-nya longgar dan API resmi dipakai sebagai cadangan.
 *
 * @param {typeof fetch} fetchImpl
 * @returns {Promise<string|null>} tag, atau null kalau gagal/tidak ada rilis.
 */
export async function ambilVersiTerbaru(fetchImpl = fetch) {
  const dariHalaman = async () => {
    const r = await fetchImpl(`https://github.com/${REPO}/releases/latest`, {
      redirect: "follow",
      headers: { "user-agent": "oktz-launcher" },
      signal: AbortSignal.timeout(15_000),
    });
    return r.ok ? tagDariUrl(r.url || "") : null;
  };
  const dariApi = async () => {
    const r = await fetchImpl(`https://api.github.com/repos/${REPO}/releases/latest`, {
      headers: {
        "user-agent": "oktz-launcher",
        accept: "application/vnd.github+json",
      },
      signal: AbortSignal.timeout(15_000),
    });
    if (!r.ok) return null;
    const isi = JSON.parse(await r.text());
    const tag = typeof isi.tag_name === "string" ? isi.tag_name.trim() : "";
    return tag || null;
  };
  for (const cara of [dariHalaman, dariApi]) {
    try {
      const tag = await cara();
      if (tag) return tag;
    } catch {}
  }
  return null;
}

/**
 * Ambil isi aset dari GitHub Release. Rilis lama belum punya aset statis,
 * jadi aset statis yang hilang otomatis fallback ke aset glibc.
 *
 * @param {string} nama nama aset.
 * @param {string|null} tag tag rilis; null → rilis "terbaru".
 * @param {typeof fetch} fetchImpl
 * @returns {Promise<{ok: boolean, tag: string|null, nama: string, data: Buffer|null, status: number}>}
 */
export async function ambilAset(nama, tag = null, fetchImpl = fetch) {
  let r = await fetchImpl(urlAset(tag, nama));
  if (!r.ok && nama === ASET_STATIS) {
    nama = ASET_GLIBC;
    r = await fetchImpl(urlAset(tag, nama));
  }
  if (!r.ok) return { ok: false, tag: null, nama, data: null, status: r.status };
  // URL akhir aset bisa CDN tanpa tag; pakai tag yang diminta.
  return {
    ok: true,
    tag: tag || tagDariUrl(r.url || ""),
    nama,
    data: Buffer.from(await r.arrayBuffer()),
    status: r.status,
  };
}

/** Penanda versi di disk sama dengan target? Spasi/newline diabaikan. */
export function versiCocok(penanda, versi) {
  return String(penanda ?? "").trim() === String(versi ?? "").trim();
}
const KANDIDAT = ["bin/oktz", "target/release/oktz"].map((p) => path.join(AKAR, p));
const BIN = process.env.OKTZ_BIN
  ? path.resolve(process.env.OKTZ_BIN)
  : KANDIDAT.find((p) => existsSync(p)) || KANDIDAT[0];
const ARGS = process.argv.slice(2);
const KANDIDAT_CREDS = [
  path.join(AKAR, "storage/session/creds.json"),
  path.join(AKAR, "../storage/session/creds.json"),
];

/** Lokasi creds yang dipakai binary: yang sudah ada, atau layout yang cocok. */
function pathCreds() {
  const ada = KANDIDAT_CREDS.find((p) => existsSync(p));
  if (ada) return ada;
  // Panel: storage/ di samping launcher. Dev: launcher di rust/,
  // storage/ di akar repo.
  return existsSync(path.join(AKAR, "../storage"))
    ? KANDIDAT_CREDS[1]
    : KANDIDAT_CREDS[0];
}

function adaB64(v) {
  if (typeof v === "string") return v.trim().length > 0;
  return v?.type === "Buffer" && typeof v?.data === "string" && v.data.trim().length > 0;
}

function credsObjekSiap(c) {
  if (!c || typeof c !== "object") return false;
  const paired = c.registered === true || Boolean(c.account);
  if (!paired) return false;
  return Boolean(
    typeof c.me?.id === "string" &&
      c.me.id.trim().length > 0 &&
      adaB64(c.noiseKey?.public) &&
      adaB64(c.noiseKey?.private) &&
      adaB64(c.signedIdentityKey?.public) &&
      adaB64(c.signedIdentityKey?.private) &&
      adaB64(c.signedPreKey?.keyPair?.public) &&
      adaB64(c.signedPreKey?.keyPair?.private) &&
      adaB64(c.signedPreKey?.signature) &&
      adaB64(c.advSecretKey) &&
      Number.isInteger(c.registrationId)
  );
}

/** Sama dengan `looksPaired` + syarat minimum `inspect_creds` Rust agar creds rusak/setengah jadi dikarantina. */
export function credsSiap(p) {
  if (!existsSync(p)) return false;
  try {
    return credsObjekSiap(JSON.parse(readFileSync(p, "utf8")));
  } catch {
    return false;
  }
}

/** Nilai pairing dari env (.env dimuat di awal file). */
function bacaKonfig() {
  return {
    pairingNumber: process.env.PAIRING_NUMBER,
    usePairingCode:
      process.env.USE_PAIRING_CODE === undefined
        ? undefined
        : process.env.USE_PAIRING_CODE !== "false",
  };
}

/** Nilai Turso dari env (.env dimuat di awal file). */
function bacaTurso() {
  const url = (process.env.TURSO_URL || "").trim();
  const token = (process.env.TURSO_AUTH_TOKEN || "").trim();
  const aktif =
    process.env.TURSO_ENABLED === undefined
      ? url !== ""
      : ["true", "1", "yes"].includes(process.env.TURSO_ENABLED) && url !== "";
  return { url, token, aktif };
}

function tursoEndpoint(url) {
  let s = url.trim();
  if (s.startsWith("libsql://")) s = `https://${s.slice("libsql://".length)}`;
  else if (!/^https?:\/\//.test(s)) s = `https://${s}`;
  return `${s.replace(/\/+$/, "")}/v2/pipeline`;
}

/** Satu query Hrana lewat HTTP Turso, tanpa dependensi libsql. */
async function tursoQuery(endpoint, token, sql, args = []) {
  const body = {
    requests: [
      {
        type: "execute",
        stmt: {
          sql,
          args: args.map((v) => ({ type: "text", value: String(v) })),
        },
      },
      { type: "close" },
    ],
  };
  const r = await fetch(endpoint, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
  });
  if (!r.ok) {
    const teks = await r.text().catch(() => "");
    throw new Error(`HTTP ${r.status}${teks ? `: ${teks.slice(0, 200)}` : ""}`);
  }
  const j = await r.json();
  const res = j.results?.[0];
  if (res?.type === "error") {
    throw new Error(res.error?.message || "pipeline Turso error");
  }
  if (res?.type !== "ok" || res.response?.type !== "execute") {
    throw new Error("respons pipeline Turso tidak dikenal");
  }
  const hasil = res.response.result || {};
  const cols = (hasil.cols || []).map((c) => c.name);
  return (hasil.rows || []).map((row) => {
    const o = {};
    row.forEach((cell, i) => {
      o[cols[i]] = cell?.type === "text" ? cell.value : null;
    });
    return o;
  });
}

/** Path marker sidik identitas untuk db sesi. HARUS sama dengan yang dibaca
 * binary Rust (`PathBuf::with_extension("ident")` → ganti ekstensi, jadi
 * `oktz-run.db` → `oktz-run.ident`). `prepare_store` menolak pakai-ulang db
 * yang marker-nya tidak ketemu, dan db tanpa marker valid dibangun ulang —
 * sesi ratchet hasil restore Turso ikut hilang.
 */
export function pathMarker(dbPath) {
  return `${dbPath.replace(/\.db$/, "")}.ident`;
}

/**
 * Penanda sesi sudah logout (`<creds>.loggedout`, ditulis Rust saat purge
 * logout dipercaya). Launcher memakainya untuk MENOLAK restore Turso —
 * supaya sesi yang baru logout tidak dibangkitkan kembali kalau penghapusan
 * snapshot di Turso gagal/terlambat.
 */
export function pathLogoutMarker(credsPath) {
  return `${credsPath}.loggedout`;
}

/** Boleh restore dari Turso? Sesi lokal sehat menang; sesi yang sudah logout tidak dibangkitkan. */
export function restoreTursoDiizinkan({ credsSiap, markerLogout, tursoAktif }) {
  if (credsSiap) return false;
  if (markerLogout) return false;
  return Boolean(tursoAktif);
}

/**
 * Snapshot remote hanya boleh menimpa db lokal kalau tidak lebih tua.
 * `updated_at` Turso dan mtime lokal sama-sama epoch milliseconds.
 */
export function patutTimpaDb(updatedAt, mtimeLokalMs) {
  if (updatedAt === null || updatedAt === undefined || updatedAt === "") return true;
  const remote = Number(updatedAt);
  if (!Number.isFinite(remote)) return true;
  if (mtimeLokalMs === null || mtimeLokalMs === undefined) return true;
  const lokal = Number(mtimeLokalMs);
  if (!Number.isFinite(lokal)) return true;
  return remote >= lokal;
}

/** Tulis berkas lewat temp unik lalu rename: kill di tengah tidak menyisakan file terpotong. */
export function tulisAtomik(tujuan, isi, opsi = {}) {
  const tmp = `${tujuan}.${process.pid}.${Math.random().toString(16).slice(2)}.tmp`;
  try {
    writeFileSync(tmp, isi, opsi);
    renameSync(tmp, tujuan);
  } catch (e) {
    try {
      rmSync(tmp, { force: true });
    } catch {}
    throw e;
  }
}

let SEQ_CADANGAN = 0;

/**
 * Tulis artefak restore dengan cadangan: gagal di tengah memulihkan hanya
 * berkas yang sudah disentuh, dan tidak pernah menyentuh db yang dilewati.
 */
export function tulisArtefakPulihkan({
  credsPath,
  credsRaw,
  dbPath,
  dbBytes,
  markerPath,
  ident,
  timpaDb,
  tulis = tulisAtomik,
}) {
  const target = [];
  if (dbBytes && timpaDb) target.push([dbPath, dbBytes]);
  target.push([credsPath, credsRaw]);
  if (dbBytes && ident && timpaDb) target.push([markerPath, ident]);

  const cadangan = [];
  const diterapkan = [];
  try {
    mkdirSync(path.dirname(credsPath), { recursive: true });
    mkdirSync(path.dirname(dbPath), { recursive: true });
    for (const [tujuan, isi] of target) {
      if (tujuan === dbPath) {
        for (const suffix of ["-wal", "-shm", "-journal"]) {
          try {
            rmSync(`${tujuan}${suffix}`, { force: true });
          } catch {}
        }
      }
      if (existsSync(tujuan)) {
        const cad = `${tujuan}.cadangan-${process.pid}-${SEQ_CADANGAN++}`;
        copyFileSync(tujuan, cad);
        cadangan.push([tujuan, cad]);
      }
      tulis(tujuan, isi, { mode: 0o600 });
      diterapkan.push(tujuan);
    }
  } catch (e) {
    for (const tujuan of diterapkan.reverse()) {
      try {
        rmSync(tujuan, { force: true });
      } catch {}
    }
    for (const [tujuan, cad] of cadangan.reverse()) {
      try {
        renameSync(cad, tujuan);
      } catch {}
    }
    throw e;
  }
  for (const [, cad] of cadangan) {
    try {
      rmSync(cad, { force: true });
    } catch {}
  }
}

/** Path db sesi: `OKTZ_DB_DIR` (relatif `akar`) atau `database/wa/oktz-run.db`. */
export function pathDbSession(akar) {
  return path.join(
    path.resolve(akar, process.env.OKTZ_DB_DIR || "database/wa"),
    "oktz-run.db"
  );
}

/**
 * Pulihkan sesi dari Turso: snapshot utuh `session_state` scope `main` —
 * creds.json + db SQLite (gzip+base64) + marker `.ident`.
 *
 * Urutan tulis wajib: db → creds → marker. Gagal di tengah memulihkan hanya
 * berkas yang sudah ditimpa (setengah creds tanpa db membuat bot jalan dengan
 * ratchet kosong → Bad Mac). Db lokal yang sengaja dilewati tidak dihapus.
 *
 * @returns {Promise<string|null>} null = sukses; throw = gagal total.
 */
async function pulihkanTurso(creds, turso) {
  const endpoint = tursoEndpoint(turso.url);
  const rows = await tursoQuery(
    endpoint,
    turso.token,
    "SELECT creds, db, ident, updated_at FROM session_state WHERE scope = ?",
    ["main"]
  );
  if (rows.length === 0) throw new Error("session_state kosong (scope main)");

  const { creds: credsRaw, db: dbB64, ident, updated_at: updatedAt } = rows[0];
  let c;
  try {
    c = JSON.parse(credsRaw);
  } catch {
    throw new Error("creds Turso bukan JSON");
  }
  if (!credsObjekSiap(c)) {
    throw new Error("creds Turso belum paired atau tidak lengkap");
  }

  // db boleh kosong (snapshot lama) → restore creds saja, db di-pairing ulang.
  const adaDb = typeof dbB64 === "string" && dbB64.length > 0;
  let dbBytes = null;
  if (adaDb) {
    try {
      dbBytes = gunzipSync(Buffer.from(dbB64, "base64"));
    } catch (e) {
      throw new Error(`db Turso tidak bisa di-gunzip: ${e.message}`);
    }
  }

  // Lokasi db harus SAMA dengan yang dibaca binary saat `run`:
  // OKTZ_DB_DIR atau database/wa/oktz-run.db (src/main.rs::run).
  const dbPath = pathDbSession(AKAR);
  const markerPath = pathMarker(dbPath);
  let mtimeDbLokal = null;
  try {
    mtimeDbLokal = statSync(dbPath).mtimeMs;
  } catch {}
  const timpaDb = patutTimpaDb(updatedAt, mtimeDbLokal);

  try {
    tulisArtefakPulihkan({
      credsPath: creds,
      credsRaw,
      dbPath,
      dbBytes,
      markerPath,
      ident,
      timpaDb,
    });
  } catch (e) {
    throw new Error(`tulis artefak sesi gagal: ${e.message}`);
  }
  return null;
}

function siap_dipakai(p) {
  if (!existsSync(p)) return false;
  try {
    const s = statSync(p);
    return s.isFile() && s.size > 0;
  } catch {
    return false;
  }
}

// Hanya bin/oktz hasil unduhan yang dicek versinya; binary dev di
// target/release dan OKTZ_BIN tidak boleh dipaksa unduh.
const BIN_UNDUHAN = BIN === KANDIDAT[0] && !process.env.OKTZ_BIN;
const PENANDA = path.join(path.dirname(BIN), ".oktz-versi");
// Tag rilis terbaru yang dipakai; dipakai lagi saat unduh ulang karena
// loader binary hilang.
let TAG_TERBARU = null;

function bacaPenanda() {
  try {
    return readFileSync(PENANDA, "utf8").trim();
  } catch {
    return "";
  }
}

function simpanBinary(data) {
  mkdirSync(path.dirname(BIN), { recursive: true });
  tulisAtomik(BIN, data, { mode: 0o755 });
  console.log(`[launcher] tersimpan ${BIN} (${data.length} byte)`);
}

/**
 * Pasang binary versi terbaru.
 *
 * Target = tag rilis terbaru. Kalau tag itu belum punya aset (build CI belum
 * selesai), pakai rilis cadangan lalu rilis "terbaru". Penanda versi ditulis
 * hanya kalau tag aset yang terpasang diketahui — kalau tidak, launcher
 * mencoba unduh lagi saat tag target sudah siap.
 */
async function siapkanBinary() {
  // Binary dev (target/release, OKTZ_BIN) tidak diunduh ulang, jadi tidak
  // perlu cek versi GitHub sama sekali.
  if (siap_dipakai(BIN) && !BIN_UNDUHAN) return;
  TAG_TERBARU = await ambilVersiTerbaru();
  const perlu =
    !siap_dipakai(BIN) ||
    (BIN_UNDUHAN && TAG_TERBARU && !versiCocok(bacaPenanda(), TAG_TERBARU));
  if (!perlu) return;

  if (process.env.OKTZ_BIN && !siap_dipakai(BIN)) {
    console.error(`binary ${BIN} tidak ada/kosong (dari OKTZ_BIN)`);
    process.exit(127);
  }
  if (existsSync(BIN)) {
    console.error(`[launcher] ${BIN} kosong atau versi lama, unduh ulang`);
  }
  try {
    const kandidat = [];
    if (TAG_TERBARU) kandidat.push(TAG_TERBARU);
    if (!kandidat.includes(VERSI_BIN)) kandidat.push(VERSI_BIN);
    kandidat.push(null); // rilis "terbaru" sebagai jaring pengaman
    for (const tag of kandidat) {
      const hasil = await ambilAset(ASET, tag);
      if (!hasil.ok || !hasil.data || hasil.data.length === 0) {
        console.error(
          `[launcher] aset ${hasil.nama} ${tag ?? "terbaru"} tidak tersedia (HTTP ${hasil.status})`
        );
        continue;
      }
      simpanBinary(hasil.data);
      if (BIN_UNDUHAN && hasil.tag) tulisAtomik(PENANDA, `${hasil.tag}\n`);
      return;
    }
    throw new Error("tidak ada aset binary di GitHub Release");
  } catch (e) {
    console.error(`[launcher] gagal unduh binary: ${e.message}`);
    if (!siap_dipakai(BIN)) {
      console.error(
        `[launcher] unduh manual: https://github.com/${REPO}/releases/latest (aset ${ASET}), ` +
          `simpan sebagai ${BIN}`
      );
      process.exit(127);
    }
    console.error(`[launcher] memakai binary lama di ${BIN}`);
  }
  if (!siap_dipakai(BIN)) {
    console.error(`[launcher] ${BIN} masih tidak bisa dipakai setelah unduh`);
    process.exit(127);
  }
}

// Aset ffmpeg statis di rilis ini, tetap gzip (launcher gunzip pakai node
// zlib; checksum `.sha256` mengacu nama tanpa .gz). Dipasang CI dari build
// johnvansickle/ffmpeg-static; lihat .github/workflows/release.yml. ffprobe
// TIDAK diunduh — durasi media dibaca dari `ffmpeg -i` sendiri.
const ASET_FFMPEG = [["ffmpeg-linux-x64-static.gz", "ffmpeg"]];

/**
 * Biner ffmpeg asli ~70 MB; berkas ada tapi jauh lebih kecil =
 * sisa unduhan yang terpotong. Tanpa cek ini, satu unduhan gagal membuat
 * `bin/ffmpeg` rusak dipakai selamanya (`existsSync` cukup untuk skip) dan
 * fitur audio (`play2`) gagal terus tanpa sebab yang jelas di log.
 */
const MIN_BINER_BYTES = 1 << 20;

function binerTerpasang(p) {
  try {
    return statSync(p).size >= MIN_BINER_BYTES;
  } catch {
    return false;
  }
}

/**
 * Pasang ffmpeg statis dari aset rilis ke bin/ (sekali per panel,
 * tanpa npm). Gagal unduh tidak menghentikan boot: bot tetap jalan, hanya
 * fitur audio/video yang menurun — perilaku sama seperti bot JS lama.
 *
 * @param {string|null} tag tag rilis oktz (aset ikut tag ini).
 * @param {typeof fetch} fetchImpl
 * @param {string} dir folder tujuan biner (default `bin/` repo).
 */
export async function pasangFfmpeg(
  tag = null,
  fetchImpl = fetch,
  dir = path.join(AKAR, "bin")
) {
  const ffprobe = path.join(dir, "ffprobe");
  if (!ASET_FFMPEG.some(([, nama]) => nama === "ffprobe") && existsSync(ffprobe)) {
    try {
      rmSync(ffprobe, { force: true });
      console.log("[launcher] ffprobe lama dibuang (tidak dipakai)");
    } catch (e) {
      console.error(`[launcher] gagal membuang ffprobe lama: ${e.message}`);
    }
  }
  const sisa = ASET_FFMPEG.filter(([, nama]) => !binerTerpasang(path.join(dir, nama)));
  if (sisa.length === 0) return;
  const t = tag || TAG_TERBARU || VERSI_BIN;
  mkdirSync(dir, { recursive: true });
  for (const [aset, nama] of sisa) {
    try {
      const hasil = await ambilAset(aset, t, fetchImpl);
      if (!hasil.ok || !hasil.data || hasil.data.length === 0) {
        throw new Error(`HTTP ${hasil.status} saat unduh ${aset}`);
      }
      const biner = gunzipSync(hasil.data);
      // Checksum dari aset `.sha256` rilis (nama tanpa .gz, isi sudah
      // gunzip); cek gagal = pasang tetap (log saja).
      await verifikasiChecksum(aset.replace(/\.gz$/, ""), t, biner, fetchImpl);
      tulisAtomik(path.join(dir, nama), biner, { mode: 0o755 });
      console.log(`[launcher] ${nama} terpasang dari rilis`);
    } catch (e) {
      console.error(`[launcher] ${nama} tidak terpasang: ${e.message}`);
      console.error(
        "[launcher] fitur audio/video (.play/.bratvid/.s/.tovn) akan gagal tanpa ffmpeg"
      );
      // Berkas rusak yang sudah ada jangan ditinggal: `jalur_ffmpeg()` bot
      // akan memilihnya dan gagal, bukan jatuh ke node_modules/PATH.
      const tujuan = path.join(dir, nama);
      if (!binerTerpasang(tujuan)) {
        try {
          rmSync(tujuan, { force: true });
        } catch {
          /* diabaikan */
        }
      }
    }
  }
}

// Aset yt-dlp di rilis ini: biner PyInstaller mentah (tanpa gzip, sudah
// terkompres sendiri), 41 MB. Naikkan tag di release.yml = perbarui yt-dlp
// tanpa rilis ulang bot; extractor situs berubah cepat. Dipasang CI dari
// rilis resmi yt-dlp; lihat .github/workflows/release.yml.
const ASET_YTDLP = [["yt-dlp-linux-x64", "yt-dlp"]];

/**
 * Pasang yt-dlp dari aset rilis ke bin/ (sekali per panel). Gagal unduh
 * tidak menghentikan boot: hanya plugin video NSFW yang menurun; plugin
 * gambar dan `r34vid` tidak memakai biner ini.
 *
 * @param {string|null} tag tag rilis oktz (aset ikut tag ini).
 * @param {typeof fetch} fetchImpl
 * @param {string} dir folder tujuan biner (default `bin/` repo).
 */
export async function pasangYtDlp(
  tag = null,
  fetchImpl = fetch,
  dir = path.join(AKAR, "bin")
) {
  const terpasang = ASET_YTDLP.filter(([, nama]) => binerTerpasang(path.join(dir, nama)));
  const semuaTerpasang = terpasang.length === ASET_YTDLP.length;
  if (semuaTerpasang && cekYtDlp(dir)) return;
  const sisa = semuaTerpasang
    ? ASET_YTDLP
    : ASET_YTDLP.filter(([, nama]) => !binerTerpasang(path.join(dir, nama)));
  if (semuaTerpasang) {
    for (const [, nama] of terpasang) {
      try {
        rmSync(path.join(dir, nama), { force: true });
      } catch {
        /* diabaikan */
      }
    }
  }
  const t = tag || TAG_TERBARU || VERSI_BIN;
  mkdirSync(dir, { recursive: true });
  for (const [aset, nama] of sisa) {
    try {
      const hasil = await ambilAset(aset, t, fetchImpl);
      if (!hasil.ok || !hasil.data || hasil.data.length === 0) {
        throw new Error(`HTTP ${hasil.status} saat unduh ${aset}`);
      }
      // Checksum dari aset `.sha256` rilis (nama tanpa .gz; aset mentah,
      // checksum mengacu byte unduhan langsung); cek gagal = pasang tetap.
      await verifikasiChecksum(aset, t, hasil.data, fetchImpl);
      tulisAtomik(path.join(dir, nama), hasil.data, { mode: 0o755 });
      console.log(`[launcher] ${nama} terpasang dari rilis`);
    } catch (e) {
      console.error(`[launcher] ${nama} tidak terpasang: ${e.message}`);
      const tujuan = path.join(dir, nama);
      if (!binerTerpasang(tujuan)) {
        try {
          rmSync(tujuan, { force: true });
        } catch {
          /* diabaikan */
        }
      }
    }
  }
  cekYtDlp(dir);
}

/** Jalankan `yt-dlp --version` sekali; gagal hanya dicatat, bukan boot mati. */
function cekYtDlp(dir) {
  const biner = path.join(dir, "yt-dlp");
  if (!binerTerpasang(biner)) return false;
  try {
    execFileSync(biner, ["--version"], { timeout: 15_000, stdio: "ignore" });
    console.log("[launcher] yt-dlp siap dipakai");
    return true;
  } catch (e) {
    console.error(`[launcher] yt-dlp tidak bisa dijalankan: ${e.message}`);
    return false;
  }
}

if (UTAMA) await siapkanBinary();

// Panel kadang menyimpan berkas tanpa bit eksekusi.
if (UTAMA) {
  try {
    accessSync(BIN, constants.X_OK);
  } catch {
    try {
      chmodSync(BIN, 0o755);
    } catch (e) {
      console.error(`[launcher] tidak bisa chmod +x ${BIN}: ${e.message}`);
      process.exit(126);
    }
  }
}

// Preflight registry: binari lama menjawab mode tak dikenal dengan JSON boot
// yang sama-sama punya kunci `plugins`, jadi cek ini aman untuk rilis lama.
function cekRegistry() {
  try {
    const out = execFileSync(path.resolve(BIN), ["plugins"], {
      cwd: AKAR,
      encoding: "utf8",
      timeout: 60_000,
      stdio: ["ignore", "pipe", "ignore"],
    });
    const baris = out
      .trim()
      .split("\n")
      .filter((l) => l.trim().startsWith("{"))
      .pop();
    const j = JSON.parse(baris);
    if (!Number.isInteger(j.plugins) || j.plugins <= 0) {
      console.error("[launcher] registry plugin kosong; bot tidak akan merespons command");
      process.exit(3);
    }
    console.log(`[launcher] plugin terdaftar: ${j.plugins}`);
  } catch (e) {
    console.error(`[launcher] gagal cek registry plugin: ${e.message}`);
    process.exit(3);
  }
}

// Path absolut: spawn dengan path relatif bisa ENOENT kalau cwd panel beda
// dari folder launcher.
const BIN_ABS = path.resolve(BIN);
if (UTAMA) cekRegistry();
let anak = null;
let sudahUnduhUlang = false;

// ffmpeg: bot Rust sendiri mencari biner (env → ./bin/ffmpeg → node_modules
// paket JS lama → PATH). Launcher hanya meneruskan env dari operator, tapi
// ikut memeriksa lokasi yang sama supaya peringatan di log tidak menyesatkan.
function ffmpegPath() {
  const dariEnv = process.env.OTKZ_FFMPEG_PATH || process.env.FFMPEG_PATH;
  if (dariEnv && existsSync(dariEnv)) return dariEnv;
  const kandidat = [
    path.join(AKAR, "bin/ffmpeg"),
    path.join(AKAR, "node_modules/ffmpeg-static/ffmpeg"),
    path.join(AKAR, "node_modules/@ffmpeg-installer/linux-x64/ffmpeg"),
  ];
  for (const p of kandidat) if (existsSync(p)) return p;
  for (const dir of (process.env.PATH || "").split(path.delimiter)) {
    if (!dir) continue;
    const p = path.join(dir, "ffmpeg");
    if (existsSync(p)) return p;
  }
  return undefined;
}

function jalankan(args, extraEnv = {}) {
  const ff = ffmpegPath();
  if (ff) {
    extraEnv = { ...extraEnv, OTKZ_FFMPEG_PATH: ff };
    console.log(`[launcher] ffmpeg: ${ff}`);
  } else {
    console.error("[launcher] ffmpeg tidak ditemukan: fitur audio (.play2/.tovn) akan gagal");
  }
  console.log(`[launcher] jalankan ${BIN_ABS} ${args.join(" ")}`);
  // cwd = akar repo supaya .env, database/, dan storage/ selalu relatif
  // ke sini, bukan ke direktori kerja panel.
  anak = spawn(BIN_ABS, args, {
    stdio: "inherit",
    env: { ...process.env, ...extraEnv },
    cwd: AKAR,
  });

  anak.on("error", async (e) => {
    console.error(`[launcher] gagal menjalankan ${BIN_ABS}: ${e.message}`);
    if (e.code === "ENOENT" && !sudahUnduhUlang && !process.env.OKTZ_BIN) {
      // Binary lama (dinamis) bisa tertinggal di bin/oktz; unduh ulang aset
      // yang dipilih lalu coba sekali lagi.
      sudahUnduhUlang = true;
      console.error(`[launcher] unduh ulang aset ${ASET} lalu coba lagi`);
      try {
        const hasil = await ambilAset(ASET, TAG_TERBARU || VERSI_BIN);
        if (!hasil.ok || !hasil.data || hasil.data.length === 0) {
          throw new Error(`HTTP ${hasil.status} saat unduh ${hasil.nama}`);
        }
        simpanBinary(hasil.data);
        chmodSync(BIN_ABS, 0o755);
        jalankan(args, extraEnv);
        return;
      } catch (e2) {
        console.error(`[launcher] unduh ulang gagal: ${e2.message}`);
      }
    }
    if (e.code === "ENOENT") {
      console.error(
        `[launcher] berkas ada tapi loader tidak ketemu. Aset: ${ASET}, ` +
          `panel: ${process.platform}/${process.arch}`
      );
      console.error(
        "[launcher] coba paksa aset lain: hapus bin/oktz lalu jalankan dengan OKTZ_ASET=" +
          ASET_GLIBC
      );
    }
    if (e.code === "EACCES") {
      console.error(`[launcher] tidak punya izin eksekusi: jalankan chmod +x ${BIN_ABS}`);
    }
    process.exit(127);
  });

  anak.on("exit", (code, signal) => {
    if (signal) {
      console.log(`[launcher] anak berhenti karena ${signal}`);
      process.exit(0);
    }
    const jeda = jedaMundurMs(code, signal);
    if (jeda > 0) {
      console.error(
        `[launcher] anak keluar dengan kode ${code}; tunggu ${Math.round(jeda / 1000)}s ` +
          "sebelum panel me-restart (hindari reconnect storm)"
      );
      setTimeout(() => process.exit(code ?? 1), jeda);
      return;
    }
    process.exit(code ?? 1);
  });
}

/** Jalankan anak dan tunggu selesai (dipakai pairing, sebelum run). */
function spawnTunggu(args) {
  console.log(`[launcher] jalankan ${BIN_ABS} ${args.join(" ")}`);
  return new Promise((resolve) => {
    const c = spawn(BIN_ABS, args, {
      stdio: "inherit",
      env: process.env,
      cwd: AKAR,
    });
    anak = c;
    c.on("error", (e) => {
      console.error(`[launcher] gagal menjalankan ${BIN_ABS}: ${e.message}`);
      resolve(127);
    });
    c.on("exit", (code, signal) => resolve(signal ? 0 : (code ?? 1)));
  });
}

/** Pairing code/QR, lalu jalankan bot dengan sesi yang baru dibuat. */
async function pairing(creds) {
  const konf = bacaKonfig();
  const nomor = (konf.pairingNumber || "").replace(/\D/g, "");
  const pakaiKode = konf.usePairingCode !== false;
  const db = path.resolve(
    AKAR,
    process.env.OKTZ_DB_DIR || "database/wa",
    "oktz-run.db"
  );

  const args = pakaiKode ? ["pair-code", nomor, db] : ["pair-qr", db];
  if (pakaiKode && !nomor) {
    console.error(
      "[launcher] belum ada sesi dan PAIRING_NUMBER kosong. Isi PAIRING_NUMBER " +
        "di .env."
    );
    process.exit(2);
  }
  console.log(
    `[launcher] belum ada sesi; mulai pairing ${pakaiKode ? `code ${nomor}` : "QR"}`
  );
  // Binary menulis creds.json + marker ident ke sini setelah PAIRED, supaya
  // `run` memakai ulang db pairing (prekey tidak dibangun ulang).
  process.env.OKTZ_CREDS = creds;
  const rc = await spawnTunggu(args);
  if (rc !== 0) {
    console.error(`[launcher] pairing gagal (exit ${rc})`);
    process.exit(rc || 1);
  }
  if (!credsSiap(creds)) {
    console.error("[launcher] pairing selesai tapi creds.json tidak terbentuk");
    process.exit(1);
  }
  jalankan(["run", creds]);
}

async function boot() {
  const creds = pathCreds();
  const markerLogout = pathLogoutMarker(creds);
  const lokalSiap = credsSiap(creds);

  // Sesi lokal sehat → penanda logout sudah tidak relevan (pair ulang sukses
  // atau sesi dipulihkan). Bersihkan supaya tidak memblokir restore di masa
  // depan kalau creds hilang lagi.
  if (lokalSiap) {
    try {
      rmSync(markerLogout, { force: true });
    } catch {}
    jalankan(["run", creds]);
    return;
  }

  const turso = bacaTurso();
  const markerAda = existsSync(markerLogout);
  if (markerAda) {
    console.error(
      "[launcher] sesi terakhir logout dipercaya; restore Turso dilewati — pairing ulang"
    );
  }
  if (
    restoreTursoDiizinkan({
      credsSiap: lokalSiap,
      markerLogout: markerAda,
      tursoAktif: turso.aktif,
    })
  ) {
    try {
      await pulihkanTurso(creds, turso);
      console.log("[launcher] sesi dipulihkan dari Turso");
      jalankan(["run", creds]);
      return;
    } catch (e) {
      console.error(`[launcher] restore Turso gagal: ${e.message}`);
    }
  }

  // Creds ada tapi tidak sah (rusak/belum paired): karantina seperti JS,
  // supaya pairing tidak menimpa berkas yang mungkin masih bisa diselamatkan.
  if (existsSync(creds) && !credsSiap(creds)) {
    const tujuan = `${creds}.broken-${Date.now()}`;
    try {
      renameSync(creds, tujuan);
      console.error(`[launcher] creds tidak sah dipindah ke ${tujuan}`);
    } catch (e) {
      console.error(`[launcher] gagal memindahkan creds rusak: ${e.message}`);
    }
  }

  await pairing(creds);
}

// Panel mengirim SIGTERM saat stop; teruskan supaya bot menutup socket rapi.
if (UTAMA) {
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.on(sig, () => anak && anak.kill(sig));
  }
}

if (UTAMA) {
  await pasangFfmpeg();
  await pasangYtDlp();
  if (ARGS.length > 0) {
    // `pair-code`/`pair-qr` lewat argumen tidak melewati `pairing()`, jadi
    // `OKTZ_CREDS` tidak pernah diset — tanpa ini `pair_code_flow` tidak bisa
    // mengekspor creds.json dan hasil pairing hilang saat proses keluar.
    if (!process.env.OKTZ_CREDS) process.env.OKTZ_CREDS = pathCreds();
    jalankan(ARGS);
  } else {
    await boot();
  }
}
