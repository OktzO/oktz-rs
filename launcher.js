#!/usr/bin/env node
// Bootstrap Node.js tipis untuk binary Rust `oktz` di panel egg Node.js.
// Tugas launcher hanya unduh/update binary, pasang aset ffmpeg/yt-dlp,
// teruskan sinyal, dan menjalankan `oktz boot` atau argumen operator.
import { execFileSync, spawn } from "node:child_process";
import {
  accessSync,
  chmodSync,
  constants,
  createWriteStream,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import v8 from "node:v8";
import vm from "node:vm";
import { gunzipSync } from "node:zlib";

const FILE_INI = fileURLToPath(import.meta.url);
const AKAR = path.dirname(FILE_INI);
const REPO = "OktzO/oktz-rs";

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

const UTAMA = (() => {
  const p = process.argv[1];
  if (!p) return false;
  try {
    return realpathSync(p) === realpathSync(FILE_INI);
  } catch {
    return false;
  }
})();

const ASET_STATIS = "oktz-linux-x64-static";
const ASET_GLIBC = "oktz-linux-x64";
const ASET = process.env.OKTZ_ASET || ASET_STATIS;
export const VERSI_BIN = "v0.2.139";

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

export function tagDariUrl(url) {
  const m = /\/releases\/(?:tag|download)\/([^/?#]+)/.exec(url || "");
  return m ? decodeURIComponent(m[1]) : null;
}

export function urlAset(tag, nama) {
  const dasar = tag
    ? `https://github.com/${REPO}/releases/download/${tag}`
    : `https://github.com/${REPO}/releases/latest/download`;
  return `${dasar}/${nama}`;
}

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

export async function ambilAset(nama, tag = null, fetchImpl = fetch) {
  let r = await fetchImpl(urlAset(tag, nama));
  if (!r.ok && nama === ASET_STATIS) {
    nama = ASET_GLIBC;
    r = await fetchImpl(urlAset(tag, nama));
  }
  if (!r.ok) return { ok: false, tag: null, nama, data: null, status: r.status };
  return {
    ok: true,
    tag: tag || tagDariUrl(r.url || ""),
    nama,
    data: Buffer.from(await r.arrayBuffer()),
    status: r.status,
  };
}

let gcPaksa;
function gcBilaBisa() {
  if (gcPaksa === undefined) {
    try {
      v8.setFlagsFromString("--expose-gc");
      gcPaksa = vm.runInNewContext("gc");
    } catch {
      gcPaksa = null;
    }
  }
  if (typeof gcPaksa === "function") gcPaksa();
}

export async function unduhAsetKeBerkas(nama, tag = null, tujuan, fetchImpl = fetch) {
  let r = await fetchImpl(urlAset(tag, nama));
  if (!r.ok && nama === ASET_STATIS) {
    nama = ASET_GLIBC;
    r = await fetchImpl(urlAset(tag, nama));
  }
  if (!r.ok) return { ok: false, tag: null, nama, status: r.status };
  mkdirSync(path.dirname(tujuan), { recursive: true });
  const tmp = `${tujuan}.${process.pid}.${Math.random().toString(16).slice(2)}.tmp`;
  try {
    if (r.body) {
      let potongan = 0;
      const pemicuGc = new Transform({
        transform(chunk, _enc, cb) {
          if (++potongan % 16 === 0) gcBilaBisa();
          cb(null, chunk);
        },
      });
      await pipeline(
        Readable.fromWeb(r.body),
        pemicuGc,
        createWriteStream(tmp, { mode: 0o755 })
      );
      gcBilaBisa();
    } else {
      writeFileSync(tmp, Buffer.from(await r.arrayBuffer()), { mode: 0o755 });
    }
    if (statSync(tmp).size === 0) {
      rmSync(tmp, { force: true });
      return { ok: false, tag: null, nama, status: r.status };
    }
    chmodSync(tmp, 0o755);
    renameSync(tmp, tujuan);
  } catch (e) {
    try {
      rmSync(tmp, { force: true });
    } catch {}
    throw e;
  }
  return { ok: true, tag: tag || tagDariUrl(r.url || ""), nama, status: r.status };
}

export function versiCocok(penanda, versi) {
  return String(penanda ?? "").trim() === String(versi ?? "").trim();
}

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

const KANDIDAT = ["bin/oktz", "target/release/oktz"].map((p) => path.join(AKAR, p));
const BIN = process.env.OKTZ_BIN
  ? path.resolve(process.env.OKTZ_BIN)
  : KANDIDAT.find((p) => existsSync(p)) || KANDIDAT[0];
const ARGS = process.argv.slice(2);
const BIN_UNDUHAN = BIN === KANDIDAT[0] && !process.env.OKTZ_BIN;
const PENANDA = path.join(path.dirname(BIN), ".oktz-versi");
let TAG_TERBARU = null;

function bacaPenanda() {
  try {
    return readFileSync(PENANDA, "utf8").trim();
  } catch {
    return "";
  }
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

async function siapkanBinary() {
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
    kandidat.push(null);
    for (const tag of kandidat) {
      const hasil = await unduhAsetKeBerkas(ASET, tag, BIN);
      if (!hasil.ok) {
        console.error(
          `[launcher] aset ${hasil.nama} ${tag ?? "terbaru"} tidak tersedia (HTTP ${hasil.status})`
        );
        continue;
      }
      console.log(`[launcher] tersimpan ${BIN} (${statSync(BIN).size} byte)`);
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

const ASET_FFMPEG = [["ffmpeg-linux-x64-static.gz", "ffmpeg"]];
const MIN_BINER_BYTES = 1 << 20;

function binerTerpasang(p) {
  try {
    return statSync(p).size >= MIN_BINER_BYTES;
  } catch {
    return false;
  }
}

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
      await verifikasiChecksum(aset.replace(/\.gz$/, ""), t, biner, fetchImpl);
      tulisAtomik(path.join(dir, nama), biner, { mode: 0o755 });
      console.log(`[launcher] ${nama} terpasang dari rilis`);
    } catch (e) {
      console.error(`[launcher] ${nama} tidak terpasang: ${e.message}`);
      console.error(
        "[launcher] fitur audio/video (.play/.bratvid/.s/.tovn) akan gagal tanpa ffmpeg"
      );
      const tujuan = path.join(dir, nama);
      if (!binerTerpasang(tujuan)) {
        try {
          rmSync(tujuan, { force: true });
        } catch {}
      }
    }
  }
}

const ASET_YTDLP = [["yt-dlp-linux-x64", "yt-dlp"]];
const ASET_CF_SOLVE = [["cf-solve-linux-x64.gz", "cf-solve"]];
const ASET_OBSCURA = [
  ["obscura-linux-x64.gz", "obscura"],
  ["obscura-worker-linux-x64.gz", "obscura-worker"],
];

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
      } catch {}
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
      await verifikasiChecksum(aset, t, hasil.data, fetchImpl);
      tulisAtomik(path.join(dir, nama), hasil.data, { mode: 0o755 });
      console.log(`[launcher] ${nama} terpasang dari rilis`);
    } catch (e) {
      console.error(`[launcher] ${nama} tidak terpasang: ${e.message}`);
      const tujuan = path.join(dir, nama);
      if (!binerTerpasang(tujuan)) {
        try {
          rmSync(tujuan, { force: true });
        } catch {}
      }
    }
  }
  cekYtDlp(dir);
}

async function pasangGzipBiner(aset, fitur, tag = null, fetchImpl = fetch, dir = path.join(AKAR, "bin")) {
  const sisa = aset.filter(([, nama]) => !binerTerpasang(path.join(dir, nama)));
  if (sisa.length === 0) return;
  const t = tag || TAG_TERBARU || VERSI_BIN;
  mkdirSync(dir, { recursive: true });
  for (const [namaAset, nama] of sisa) {
    try {
      const hasil = await ambilAset(namaAset, t, fetchImpl);
      if (!hasil.ok || !hasil.data || hasil.data.length === 0) {
        throw new Error(`HTTP ${hasil.status} saat unduh ${namaAset}`);
      }
      const biner = gunzipSync(hasil.data);
      await verifikasiChecksum(namaAset.replace(/\.gz$/, ""), t, biner, fetchImpl);
      tulisAtomik(path.join(dir, nama), biner, { mode: 0o755 });
      console.log(`[launcher] ${nama} terpasang dari rilis`);
    } catch (e) {
      console.error(`[launcher] ${nama} tidak terpasang: ${e.message}`);
      console.error(`[launcher] fitur ${fitur} akan gagal tanpa ${nama}`);
      const tujuan = path.join(dir, nama);
      if (!binerTerpasang(tujuan)) {
        try {
          rmSync(tujuan, { force: true });
        } catch {}
      }
    }
  }
}

export async function pasangCfSolve(tag = null, fetchImpl = fetch, dir = path.join(AKAR, "bin")) {
  await pasangGzipBiner(ASET_CF_SOLVE, "solver Turnstile", tag, fetchImpl, dir);
}

export async function pasangObscura(tag = null, fetchImpl = fetch, dir = path.join(AKAR, "bin")) {
  await pasangGzipBiner(ASET_OBSCURA, "Obscura", tag, fetchImpl, dir);
}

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

const PENANDA_REGISTRY = path.join(path.dirname(BIN), ".oktz-registry");

function sidikBiner() {
  try {
    const s = statSync(BIN);
    return `${s.size}:${s.mtimeMs}`;
  } catch {
    return "";
  }
}

function cekRegistry() {
  const sidik = sidikBiner();
  if (sidik) {
    try {
      if (readFileSync(PENANDA_REGISTRY, "utf8").trim() === sidik) return;
    } catch {}
  }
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
    if (sidik) {
      try {
        tulisAtomik(PENANDA_REGISTRY, `${sidik}\n`);
      } catch {}
    }
  } catch (e) {
    console.error(`[launcher] gagal cek registry plugin: ${e.message}`);
    process.exit(3);
  }
}

const BIN_ABS = path.resolve(BIN);
if (UTAMA) cekRegistry();
let anak = null;
let sudahUnduhUlang = false;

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

function execveDirect(args, env) {
  if (process.platform !== "linux" || typeof process.execve !== "function") return false;
  const delayMs = jedaMundurMs(1, null, process.env);
  const emitWarning = process.emitWarning;
  try {
    process.emitWarning = () => {};
    process.chdir(AKAR);
    process.execve(BIN_ABS, [BIN_ABS, ...args], {
      ...env,
      OKTZ_EXIT_DELAY_MS: String(delayMs),
    });
  } catch (e) {
    process.emitWarning = emitWarning;
    console.error(`[launcher] execve gagal; fallback spawn: ${e.message}`);
    return false;
  }
  process.emitWarning = emitWarning;
  return false;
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
  const env = { ...process.env, ...extraEnv };
  if (execveDirect(args, env)) return;
  anak = spawn(BIN_ABS, args, {
    stdio: "inherit",
    env,
    cwd: AKAR,
  });

  anak.on("error", async (e) => {
    console.error(`[launcher] gagal menjalankan ${BIN_ABS}: ${e.message}`);
    if (e.code === "ENOENT" && !sudahUnduhUlang && !process.env.OKTZ_BIN) {
      sudahUnduhUlang = true;
      console.error(`[launcher] unduh ulang aset ${ASET} lalu coba lagi`);
      try {
        const hasil = await unduhAsetKeBerkas(ASET, TAG_TERBARU || VERSI_BIN, BIN_ABS);
        if (!hasil.ok) throw new Error(`HTTP ${hasil.status} saat unduh ${hasil.nama}`);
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

if (UTAMA) {
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.on(sig, () => anak && anak.kill(sig));
  }
}

if (UTAMA) {
  await pasangFfmpeg();
  await pasangYtDlp();
  await pasangCfSolve();
  await pasangObscura();
  if (ARGS.length > 0) {
    jalankan(ARGS);
  } else {
    jalankan(["boot"]);
  }
}
