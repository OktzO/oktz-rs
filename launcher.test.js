// Test logika versi rilis launcher (node:test, tanpa dependensi).
// Import launcher.js aman: efek samping (unduh binary, spawn bot) hanya
// jalan kalau file itu jadi entry point.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import * as launcher from "./launcher.js";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";
import { Readable } from "node:stream";
import {
  ambilAset,
  ambilVersiTerbaru,
  pasangCfSolve,
  pasangFfmpeg,
  pasangObscura,
  pasangYtDlp,
  tagDariUrl,
  tulisAtomik,
  unduhAsetKeBerkas,
  urlAset,
  versiCocok,
} from "./launcher.js";

const AKAR = path.dirname(fileURLToPath(import.meta.url));

/** fetch palsu: rekam URL dan balas sesuai `respons` (objek atau fungsi). */
function fetchPalsu(respons) {
  const panggil = [];
  const fn = async (url) => {
    panggil.push(url);
    const r = typeof respons === "function" ? respons(url, panggil.length) : respons;
    return {
      ok: r.ok ?? true,
      status: r.status ?? 200,
      url: r.url ?? url,
      arrayBuffer: async () => r.data ?? new Uint8Array([1, 2, 3]).buffer,
    };
  };
  fn.panggil = panggil;
  return fn;
}

test("tagDariUrl ambil tag dari redirect releases/latest", () => {
  assert.equal(
    tagDariUrl("https://github.com/OktzO/oktz-rs/releases/tag/v0.1.8"),
    "v0.1.8"
  );
});

test("tagDariUrl ambil tag dari URL download aset", () => {
  assert.equal(
    tagDariUrl("https://github.com/OktzO/oktz-rs/releases/download/v0.1.8/oktz-linux-x64"),
    "v0.1.8"
  );
});

test("tagDariUrl null kalau URL tanpa tag", () => {
  assert.equal(tagDariUrl("https://github.com/OktzO/oktz-rs/releases/latest"), null);
  assert.equal(tagDariUrl(""), null);
});

test("urlAset pakai URL per-tag", () => {
  assert.equal(
    urlAset("v0.1.8", "oktz-linux-x64"),
    "https://github.com/OktzO/oktz-rs/releases/download/v0.1.8/oktz-linux-x64"
  );
});

test("urlAset tanpa tag pakai URL rilis terbaru", () => {
  assert.equal(
    urlAset(null, "oktz-linux-x64"),
    "https://github.com/OktzO/oktz-rs/releases/latest/download/oktz-linux-x64"
  );
});

test("ambilVersiTerbaru baca tag dari redirect", async () => {
  const f = fetchPalsu({ url: "https://github.com/OktzO/oktz-rs/releases/tag/v0.1.8" });
  assert.equal(await ambilVersiTerbaru(f), "v0.1.8");
  assert.equal(f.panggil[0], "https://github.com/OktzO/oktz-rs/releases/latest");
});

test("ambilVersiTerbaru null kalau jaringan gagal", async () => {
  const f = async () => {
    throw new Error("offline");
  };
  assert.equal(await ambilVersiTerbaru(f), null);
});

test("ambilVersiTerbaru null kalau repo belum punya rilis", async () => {
  const f = fetchPalsu({ ok: false, status: 404 });
  assert.equal(await ambilVersiTerbaru(f), null);
});

test("ambilVersiTerbaru jatuh ke API kalau redirect lambat/gagal", async () => {
  const f = async (url) => {
    if (url.includes("api.github.com")) {
      return {
        ok: true,
        status: 200,
        url,
        text: async () => '{"tag_name":"v0.4.29"}',
      };
    }
    throw new Error("timeout");
  };
  assert.equal(await ambilVersiTerbaru(f), "v0.4.29");
});

test("ambilAset unduh aset per-tag dan laporkan tag", async () => {
  const f = fetchPalsu({ data: new Uint8Array([7, 8, 9]).buffer });
  const r = await ambilAset("oktz-linux-x64-static", "v0.1.8", f);
  assert.equal(r.ok, true);
  assert.equal(r.tag, "v0.1.8");
  assert.deepEqual([...r.data], [7, 8, 9]);
  assert.equal(
    f.panggil[0],
    "https://github.com/OktzO/oktz-rs/releases/download/v0.1.8/oktz-linux-x64-static"
  );
});

test("ambilAset laporkan gagal tanpa exception saat 404", async () => {
  const f = fetchPalsu({ ok: false, status: 404 });
  const r = await ambilAset("oktz-linux-x64-static", "v0.1.8", f);
  assert.equal(r.ok, false);
  assert.equal(r.data, null);
});

test("ambilAset fallback ke aset glibc kalau aset statis hilang", async () => {
  const f = fetchPalsu((url) =>
    url.includes("-static")
      ? { ok: false, status: 404 }
      : { data: new Uint8Array([1]).buffer }
  );
  const r = await ambilAset("oktz-linux-x64-static", "v0.1.8", f);
  assert.equal(r.ok, true);
  assert.equal(r.nama, "oktz-linux-x64");
  assert.equal(
    f.panggil[1],
    "https://github.com/OktzO/oktz-rs/releases/download/v0.1.8/oktz-linux-x64"
  );
});

test("unduhAsetKeBerkas stream langsung ke disk tanpa buffer penuh", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-stream-"));
  try {
    const isi = Buffer.alloc(64 * 1024, 7);
    const f = async (url) => ({
      ok: true,
      status: 200,
      url,
      body: Readable.toWeb(Readable.from([isi.subarray(0, 1024), isi.subarray(1024)])),
    });
    const tujuan = path.join(dir, "oktz");
    const r = await unduhAsetKeBerkas("oktz-linux-x64-static", "v9.9.9", tujuan, f);
    assert.equal(r.ok, true);
    assert.equal(r.tag, "v9.9.9");
    assert.deepEqual(readFileSync(tujuan), isi);
    assert.notEqual(statSync(tujuan).mode & 0o111, 0, "harus +x");
    assert.deepEqual(readdirSync(dir), ["oktz"], "tanpa sisa berkas sementara");

    const f2 = fetchPalsu((url) =>
      url.includes("-static") ? { ok: false, status: 404 } : { data: new Uint8Array([1, 2, 3]).buffer }
    );
    const tujuan2 = path.join(dir, "oktz2");
    const r2 = await unduhAsetKeBerkas("oktz-linux-x64-static", "v9.9.9", tujuan2, f2);
    assert.equal(r2.ok, true);
    assert.equal(r2.nama, "oktz-linux-x64");
    assert.deepEqual([...readFileSync(tujuan2)], [1, 2, 3]);

    const fKosong = async (url) => ({
      ok: true,
      status: 200,
      url,
      body: Readable.toWeb(Readable.from([])),
    });
    const tujuan3 = path.join(dir, "oktz3");
    const r3 = await unduhAsetKeBerkas("oktz-linux-x64-static", "v9.9.9", tujuan3, fKosong);
    assert.equal(r3.ok, false);
    assert.equal(existsSync(tujuan3), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("versiCocok bandingkan penanda versi", () => {
  assert.equal(versiCocok("v0.1.8\n", "v0.1.8"), true);
  assert.equal(versiCocok("v0.1.7", "v0.1.8"), false);
});

test("VERSI_BIN fallback berbentuk tag semver (bukan penanda versi basi)", async () => {
  const modul = await import("./launcher.js");
  assert.match(modul.VERSI_BIN, /^v\d+\.\d+\.\d+$/);
});

test("import launcher tanpa entry point tidak menjalankan bot", () => {
  const launcher = pathToFileURL(path.join(AKAR, "launcher.js")).href;
  const kode =
    `await import(${JSON.stringify(launcher)}); ` +
    `console.log(JSON.stringify({sigint: process.listenerCount("SIGINT"), ` +
    `sigterm: process.listenerCount("SIGTERM")}))`;
  const hasil = spawnSync(process.execPath, ["--input-type=module", "-e", kode], {
    cwd: AKAR,
    encoding: "utf8",
    timeout: 5_000,
  });
  assert.equal(hasil.status, 0, hasil.stderr);
  assert.deepEqual(JSON.parse(hasil.stdout), { sigint: 0, sigterm: 0 });
  assert.doesNotMatch(hasil.stderr, /\[launcher\]/);
});

test("pasangFfmpeg unduh aset rilis, gunzip, tulis biner +x", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
  try {
    const isi = Buffer.from("biner uji");
    const hex = createHash("sha256").update(isi).digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256")
        ? { data: Buffer.from(`${hex}  ffmpeg-linux-x64-static\n`) }
        : { data: gzipSync(isi) }
    );
    await pasangFfmpeg("v9.9.9", f, dir);
    assert.equal(readFileSync(path.join(dir, "ffmpeg"), "utf8"), "biner uji");
    assert.notEqual(statSync(path.join(dir, "ffmpeg")).mode & 0o111, 0, "harus +x");
    assert.equal(
      f.panggil[0],
      "https://github.com/OktzO/oktz-rs/releases/download/v9.9.9/ffmpeg-linux-x64-static.gz"
    );
    assert.match(f.panggil[1], /ffmpeg-linux-x64-static\.sha256$/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangFfmpeg skip bila biner sudah ada", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
  try {
    // Biner wajar = besar; berkas kecil dianggap sisa unduhan terpotong.
    writeFileSync(path.join(dir, "ffmpeg"), Buffer.alloc(2 << 20));
    const f = fetchPalsu({});
    await pasangFfmpeg(null, f, dir);
    assert.equal(f.panggil.length, 0, "tidak boleh ada unduhan");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangFfmpeg pasang ulang biner terpotong dan buang yang rusak", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
  try {
    // Sisa unduhan yang terpotong.
    writeFileSync(path.join(dir, "ffmpeg"), "a");
    const isi = Buffer.alloc(2 << 20, 7);
    const hex = createHash("sha256").update(isi).digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256")
        ? { data: Buffer.from(`${hex}  ffmpeg-linux-x64-static\n`) }
        : { data: gzipSync(isi) }
    );
    await pasangFfmpeg("v9.9.9", f, dir);
    assert.equal(readFileSync(path.join(dir, "ffmpeg")).length, isi.length, "harus dipasang ulang");

    // Gagal unduh + berkas rusak → berkas dibuang supaya bot jatuh ke PATH.
    const dir2 = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
    try {
      writeFileSync(path.join(dir2, "ffmpeg"), "a");
      await pasangFfmpeg("v9.9.9", async () => {
        throw new Error("offline");
      }, dir2);
      assert.equal(existsSync(path.join(dir2, "ffmpeg")), false, "berkas rusak harus dibuang");
    } finally {
      rmSync(dir2, { recursive: true, force: true });
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangFfmpeg membuang ffprobe lama walaupun ffmpeg sudah terpasang", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
  try {
    writeFileSync(path.join(dir, "ffmpeg"), Buffer.alloc(2 << 20, 7));
    writeFileSync(path.join(dir, "ffprobe"), Buffer.alloc(80 << 20, 9));
    const f = fetchPalsu({});
    await pasangFfmpeg(null, f, dir);
    assert.equal(f.panggil.length, 0, "ffmpeg valid tidak perlu diunduh ulang");
    assert.equal(existsSync(path.join(dir, "ffprobe")), false, "ffprobe stale harus dibuang");
    assert.equal(existsSync(path.join(dir, "ffmpeg")), true, "ffmpeg aktif tidak tersentuh");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangFfmpeg lanjut tanpa crash walau unduh gagal", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ff-"));
  try {
    const f = async () => {
      throw new Error("offline");
    };
    await pasangFfmpeg("v9.9.9", f, dir);
    assert.equal(existsSync(path.join(dir, "ffmpeg")), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("tulisAtomik mengganti berkas tanpa menyisakan berkas sementara", () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-atomik-"));
  try {
    const target = path.join(dir, "creds.json");
    writeFileSync(target, "lama");
    tulisAtomik(target, "baru", { mode: 0o600 });
    assert.equal(readFileSync(target, "utf8"), "baru");
    assert.deepEqual(
      readdirSync(dir).filter((n) => n !== "creds.json"),
      [],
      "temp harus hilang setelah rename"
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangYtDlp unduh aset mentah, verifikasi sha256, tulis +x", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ytdlp-"));
  try {
    const isi = Buffer.from("#!/bin/sh\necho 2026.11.23\n");
    const hex = createHash("sha256").update(isi).digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256") ? { data: Buffer.from(`${hex}  yt-dlp-linux-x64\n`) } : { data: isi }
    );
    await pasangYtDlp("v9.9.9", f, dir);
    assert.equal(readFileSync(path.join(dir, "yt-dlp"), "utf8"), isi.toString());
    assert.notEqual(statSync(path.join(dir, "yt-dlp")).mode & 0o111, 0, "harus +x");
    assert.equal(
      f.panggil[0],
      "https://github.com/OktzO/oktz-rs/releases/download/v9.9.9/yt-dlp-linux-x64"
    );
    assert.match(f.panggil[1], /yt-dlp-linux-x64\.sha256$/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangYtDlp tolak checksum yang tidak cocok", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ytdlp-"));
  try {
    const isi = Buffer.from("#!/bin/sh\necho palsu\n");
    const hex = createHash("sha256").update("byte-lain").digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256") ? { data: Buffer.from(`${hex}  yt-dlp-linux-x64\n`) } : { data: isi }
    );
    await pasangYtDlp("v9.9.9", f, dir);
    assert.equal(existsSync(path.join(dir, "yt-dlp")), false, "checksum salah tidak boleh dipasang");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangYtDlp lewati biner yang sudah ada dan lebih dari 1 MB", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ytdlp-"));
  try {
    const isi = Buffer.concat([
      Buffer.from("#!/bin/sh\necho 2026.11.23\n"),
      Buffer.alloc(1 << 20, "#"),
    ]);
    writeFileSync(path.join(dir, "yt-dlp"), isi, { mode: 0o755 });
    const f = fetchPalsu({ data: Buffer.from("x") });
    await pasangYtDlp("v9.9.9", f, dir);
    assert.equal(f.panggil.length, 0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangYtDlp pasang ulang biner yang tidak bisa dijalankan", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-ytdlp-"));
  try {
    writeFileSync(path.join(dir, "yt-dlp"), Buffer.alloc(2 << 20), { mode: 0o644 });
    const isi = Buffer.from("#!/bin/sh\necho 2026.11.23\n");
    const hex = createHash("sha256").update(isi).digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256") ? { data: Buffer.from(`${hex}  yt-dlp-linux-x64\n`) } : { data: isi }
    );
    await pasangYtDlp("v9.9.9", f, dir);
    assert.equal(readFileSync(path.join(dir, "yt-dlp"), "utf8"), isi.toString());
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangCfSolve unduh gzip, verifikasi sha256, tulis +x", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-cfsolve-"));
  try {
    const isi = Buffer.concat([Buffer.from("biner cf"), Buffer.alloc(2 << 20, 5)]);
    const hex = createHash("sha256").update(isi).digest("hex");
    const f = fetchPalsu((url) =>
      url.endsWith(".sha256")
        ? { data: Buffer.from(`${hex}  cf-solve-linux-x64\n`) }
        : { data: gzipSync(isi) }
    );
    await pasangCfSolve("v9.9.9", f, dir);
    const hasil = path.join(dir, "cf-solve");
    assert.equal(readFileSync(hasil).length, isi.length);
    assert.notEqual(statSync(hasil).mode & 0o111, 0, "harus +x");
    assert.match(f.panggil[0], /cf-solve-linux-x64\.gz$/);
    assert.match(f.panggil[1], /cf-solve-linux-x64\.sha256$/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangCfSolve skip bila biner sudah ada", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-cfsolve-"));
  try {
    writeFileSync(path.join(dir, "cf-solve"), Buffer.alloc(2 << 20), { mode: 0o755 });
    const f = fetchPalsu({});
    await pasangCfSolve(null, f, dir);
    assert.equal(f.panggil.length, 0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pasangObscura unduh obscura dan worker + verifikasi sha256", async () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-obscura-"));
  try {
    const isiObscura = Buffer.concat([Buffer.from("obscura"), Buffer.alloc(2 << 20, 1)]);
    const isiWorker = Buffer.concat([Buffer.from("worker"), Buffer.alloc(2 << 20, 2)]);
    const hexObscura = createHash("sha256").update(isiObscura).digest("hex");
    const hexWorker = createHash("sha256").update(isiWorker).digest("hex");
    const f = fetchPalsu((url) => {
      if (url.endsWith("/obscura-linux-x64.sha256")) {
        return { data: Buffer.from(`${hexObscura}  obscura-linux-x64\n`) };
      }
      if (url.endsWith("/obscura-worker-linux-x64.sha256")) {
        return { data: Buffer.from(`${hexWorker}  obscura-worker-linux-x64\n`) };
      }
      if (url.endsWith("/obscura-worker-linux-x64.gz")) return { data: gzipSync(isiWorker) };
      return { data: gzipSync(isiObscura) };
    });
    await pasangObscura("v9.9.9", f, dir);
    const ob = path.join(dir, "obscura");
    const wk = path.join(dir, "obscura-worker");
    assert.equal(readFileSync(ob).length, isiObscura.length);
    assert.equal(readFileSync(wk).length, isiWorker.length);
    assert.notEqual(statSync(ob).mode & 0o111, 0);
    assert.notEqual(statSync(wk).mode & 0o111, 0);
    assert.ok(f.panggil.some((u) => /obscura-linux-x64\.gz$/.test(u)));
    assert.ok(f.panggil.some((u) => /obscura-worker-linux-x64\.gz$/.test(u)));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("launcher execve mengganti proses node langsung dan meneruskan exit code", (t) => {
  if (process.platform !== "linux" || typeof process.execve !== "function") {
    t.skip("butuh Linux + process.execve");
    return;
  }
  const dir = mkdtempSync(path.join(os.tmpdir(), "oktz-launcher-execve-"));
  try {
    copyFileSync(path.join(AKAR, "launcher.js"), path.join(dir, "launcher.js"));
    const binDir = path.join(dir, "bin");
    mkdirSync(binDir, { recursive: true });
    const fake = path.join(binDir, "fake-oktz");
    writeFileSync(
      fake,
      [
        "#!/bin/sh",
        'if [ "$1" = "plugins" ]; then printf \'{"plugins":1}\\n\'; exit 0; fi',
        'printf "pid=%s\\n" "$$"',
        "exit 7",
        "",
      ].join("\n"),
      { mode: 0o755 }
    );
    for (const nama of ["ffmpeg", "cf-solve", "obscura", "obscura-worker"]) {
      writeFileSync(path.join(binDir, nama), Buffer.alloc(1100 * 1024), { mode: 0o755 });
    }
    writeFileSync(
      path.join(binDir, "yt-dlp"),
      "#!/bin/sh\necho 2026.11.23\n" + "#".repeat(1100000),
      { mode: 0o755 }
    );
    const hasil = spawnSync(process.execPath, [path.join(dir, "launcher.js"), "fail"], {
      cwd: dir,
      env: {
        ...process.env,
        OKTZ_BIN: fake,
        OKTZ_RESTART_DELAY_MS: "0",
        NO_COLOR: "1",
      },
      encoding: "utf8",
      timeout: 10_000,
    });
    assert.equal(hasil.status, 7, hasil.stderr);
    const m = /^pid=(\d+)$/m.exec(hasil.stdout);
    assert.ok(m, hasil.stdout);
    assert.equal(Number(m[1]), hasil.pid, "execve harus mengganti PID node, bukan spawn child");
    assert.deepEqual(readdirSync(dir).filter((n) => n !== "bin" && n !== "launcher.js"), []);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("jedaMundurMs menahan restart loop tanpa menunda exit normal", () => {
  const { jedaMundurMs } = launcher;
  assert.equal(jedaMundurMs(0, null), 0, "exit bersih tidak ditunda");
  assert.equal(jedaMundurMs(1, "SIGTERM"), 0, "signal dari panel tidak ditunda");
  assert.equal(jedaMundurMs(1, null), 10000, "default 10 detik");
  assert.equal(
    jedaMundurMs(1, null, { OKTZ_RESTART_DELAY_MS: "2500" }),
    2500
  );
  assert.equal(jedaMundurMs(1, null, { OKTZ_RESTART_DELAY_MS: "abc" }), 0);
});
