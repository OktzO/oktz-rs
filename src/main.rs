use std::path::PathBuf;

use oktz_core::config::Config;
use oktz_core::i18n::{self, keys::log as i18n_log};
use oktz_store::json_store::JsonStore;
use oktz_wa::MessageBuilderExt;
use oktz_wa::ui;

/// Alokator jemalloc — halaman bebas kembali ke OS via decay, bukan ditahan
/// glibc (akar RSS naik merangkak; spec optimasi ronde 1-B).
#[global_allocator]
static ALOKATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Konfigurasi jemalloc, dibaca C saat init (sebelum main) — satu-satunya
/// cara menyetel decay global: mallctl `arenas.dirty_decay_ms` saat runtime
/// hanya berlaku untuk arena baru. Pola union dari test `malloc_conf_set`
/// crate sys.
union KonfChar {
    b: &'static u8,
    c: &'static std::ffi::c_char,
}

#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static malloc_conf: Option<&'static std::ffi::c_char> = Some(unsafe {
    KonfChar {
        b: &b"narenas:4,dirty_decay_ms:2000,muzzy_decay_ms:0\0"[0],
    }
    .c
});

/// Verifikasi konfigurasi jemalloc benar-benar aktif. Gagal = warn, bukan
/// panic — default decay (10 dtk) tetap jauh lebih baik daripada glibc.
fn purge_jemalloc() {
    unsafe extern "C" {
        fn mallctl(
            name: *const std::ffi::c_char,
            oldp: *mut std::ffi::c_void,
            oldlenp: *mut usize,
            newp: *mut std::ffi::c_void,
            newlen: usize,
        ) -> std::ffi::c_int;
    }
    let _ = unsafe {
        mallctl(
            b"arena.4096.purge\0".as_ptr().cast(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
}

fn atur_jemalloc() {
    oktz_core::set_memory_purger(purge_jemalloc);
    // `background_thread` lewat malloc_conf = `opt.background_thread`, yang
    // docs jemalloc peringatkan bisa deadlock saat init. Nyalakan lewat mallctl
    // setelah alokator siap.
    if let Err(e) = unsafe { tikv_jemalloc_ctl::raw::write(b"background_thread\0", true) } {
        tracing::warn!(
            "{}",
            i18n::log_fill(
                i18n_log::MAIN_JEMALLOC_BG_FAILED,
                &[("error", &e.to_string())]
            )
        );
    }
    match unsafe { tikv_jemalloc_ctl::raw::read::<i64>(b"arenas.dirty_decay_ms\0") } {
        Ok(2000) => {}
        Ok(v) => tracing::warn!(
            "{}",
            i18n::log_fill(i18n_log::MAIN_JEMALLOC_DECAY, &[("value", &v.to_string())])
        ),
        Err(e) => tracing::warn!(
            "{}",
            i18n::log_fill(
                i18n_log::MAIN_JEMALLOC_CTL_FAILED,
                &[("error", &e.to_string())]
            )
        ),
    }
}

/// Referensi eksplisit ke crate plugin.
///
/// Rust membuang crate yang tidak dirujuk, sehingga statik `linkme`-nya ikut
/// hilang dan registry kosong. Fungsi ini yang menjaga tautan itu hidup.
fn use_plugin_crates() {
    // PENTANGI: tambah crate plugin baru di sini juga.
    // Rujuk handler (fn), bukan modul: tiap plugin kini punya modul sendiri,
    // jadi `oktz_plugins::cek::cekbaik` tidak lagi punya nilai.
    let _ = oktz_plugins::cek::cekbaik::cekbaik;
}

/// Env yang mengarahkan SEMUA default db runtime (pairing, smoke, send).
///
/// Dulu semua default-nya di-hardcode ke `/tmp/opencode/...`, yaitu direktori
/// scratch yang bisa dihapus kapan saja: bot produksi yang kehilangan db
/// berarti kehilangan device row dan sesi ratchet. Env ini jadi tempat
/// memindai lokasi data untuk CI atau install yang tidak memakai default.
const DB_DIR_ENV: &str = "OKTZ_DB_DIR";
/// Root db yang harus bertahan antar-restart (pairing).
///
/// Default-nya ada di `database/`, folder data proyek yang juga dipakai
/// `Config::database.path` dan sudah masuk .gitignore — bukan temp dir.
fn data_dir(env: Option<&str>) -> PathBuf {
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => PathBuf::from("./database/wa"),
    }
}

/// Root db sekali pakai untuk `smoke` / `send`.
///
/// Bedanya sengaja: dua subcommand itu tidak butuh sesi lama, jadi db-nya
/// disposable — nama per-pid membuat tiap run dapat file sendiri, dan
/// `prepare_store` hanya memakai ulang db yang sidik creds-nya cocok.
/// Temp dir + nama per-pid (lihat [`dev_db`]) supaya dua run paralel tidak
/// saling menghapus; lokasinya bisa dipindah lewat [`DB_DIR_ENV`].
fn dev_dir(env: Option<&str>) -> PathBuf {
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => std::env::temp_dir(),
    }
}

/// File db dev. `pid` masuk nama supaya dua proses smoke/send bersamaan
/// tidak berebut file yang sama.
fn dev_db(dir: &std::path::Path, kind: &str, pid: u32) -> PathBuf {
    dir.join(format!("oktz-{kind}-{pid}.db"))
}

/// Path final satu db: argumen eksplisit di CLI selalu menang atas default.
fn resolve_db(explicit: Option<&str>, fallback: PathBuf) -> PathBuf {
    explicit
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or(fallback)
}

fn resolve_creds_arg(explicit: Option<&str>, env: Option<&str>, base: &std::path::Path) -> String {
    if let Some(s) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    if let Some(s) = env.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    oktz_wa::boot::resolve_creds_path(base)
        .to_string_lossy()
        .into_owned()
}

fn default_creds_arg() -> String {
    let base = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    resolve_creds_arg(
        None,
        oktz_core::env::Env::get(oktz_wa::bot::CREDS_ENV).as_deref(),
        &base,
    )
}

// `prepare_store` menerima `&str`, jadi path non-UTF8 harus jadi error.
/// `unwrap_or_default()` di sini menghasilkan `""` — sqlite lalu mencoba
/// membuka path relatif kosong, yang errornya jauh lebih membingungkan
/// daripada "path db bukan utf-8".
fn db_arg(path: PathBuf) -> Result<String, std::io::Error> {
    match path.into_os_string().into_string() {
        Ok(s) => Ok(s),
        Err(os) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            i18n::log_fill(i18n_log::MAIN_DB_NOT_UTF8, &[("os", &format!("{os:?}"))]),
        )),
    }
}

/// Jumlah vCPU yang terlihat proses ini (`available_parallelism` menghormati
/// cpu affinity/cgroup, jadi batas panel ikut terbaca). 1 = cadangan aman.
fn jumlah_core() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

/// Bangun runtime tokio sesuai jumlah vCPU: 1 core → current-thread (tanpa
/// worker tambahan, hemat memori & context switch), >1 → multi-thread dengan
/// worker sebanyak core — pesan tersebar paralel.
///
/// Dipisah dari `main` supaya flavor-nya bisa diuji tanpa menjalankan bot.
fn bangun_runtime(cores: usize) -> std::io::Result<tokio::runtime::Runtime> {
    let mut b = if cores <= 1 {
        tokio::runtime::Builder::new_current_thread()
    } else {
        let mut b = tokio::runtime::Builder::new_multi_thread();
        b.worker_threads(cores)
            .thread_keep_alive(std::time::Duration::from_secs(5));
        b
    };
    b.enable_all();
    // Default 512; tiap thread reserve stack 2 MB. Handler plugin + slot
    // spawn_blocking jauh di bawah ini, dan 64 tetap longgar untuk 4 vCPU.
    b.max_blocking_threads(64);
    b.build()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Wajib dipanggil SEBELUM `bangun_runtime` & `atur_jemalloc` (ketika proses
    // masih benar-benar single-threaded): memodifikasi `std::env` setelah
    // thread worker Tokio / background_thread jemalloc aktif adalah UB di POSIX.
    oktz_core::env::Env::load_dotenv();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("__lyric-job") {
        let Some(path) = args.get(2) else {
            eprintln!("missing job path");
            std::process::exit(2);
        };
        if let Err(e) = oktz_lyric::run_job_file(std::path::Path::new(path)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("run") {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let creds = resolve_creds_arg(
            args.get(2).map(String::as_str),
            oktz_core::env::Env::get(oktz_wa::bot::CREDS_ENV).as_deref(),
            &base,
        );
        let settings = args
            .get(3)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        pasang_env_runtime(&creds, settings);
    }

    let cores = jumlah_core();
    let runtime = bangun_runtime(cores)?;
    tracing::debug!(cores, "runtime tokio dibangun");
    let hasil = runtime.block_on(async_main(args));
    drop(runtime);
    if hasil.is_err()
        && let Some(ms) = oktz_core::env::Env::get("OKTZ_EXIT_DELAY_MS")
            .and_then(|v| v.trim().parse::<u64>().ok())
        && ms > 0
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    hasil
}

async fn async_main(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    oktz_core::logging::init("info");
    atur_jemalloc();

    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("boot");

    // `oktz plugins` — inventaris registry tanpa membuka store/sesi. Dipakai
    // launcher sebagai preflight: kalau crate plugin tidak ter-link, count 0
    // dan bot akan diam untuk semua command.
    if mode == "plugins" {
        use_plugin_crates();
        let plugins = oktz_plugin_api::all_plugins();
        let daftar: Vec<serde_json::Value> = plugins
            .iter()
            .map(|p| {
                serde_json::json!({
                    "name": p.meta.name,
                    "commands": p.meta.commands,
                    "alias": p.meta.alias,
                    "category": p.meta.category,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"plugins": plugins.len(), "list": daftar})
        );
        return Ok(());
    }

    let cfg = Config::load()?;
    let db_dir_env = oktz_core::env::Env::get(DB_DIR_ENV);

    if mode == "verify-db" {
        let dir = args
            .get(2)
            .cloned()
            .unwrap_or_else(|| cfg.database.path.clone());
        return verify_db(&dir);
    }

    if mode == "migrate-db" {
        let mut source = cfg.database.path.clone();
        let mut target: Option<String> = None;
        let mut i = 2;
        while i < args.len() {
            match args[i].as_str() {
                "--source" if i + 1 < args.len() => {
                    source = args[i + 1].clone();
                    i += 2;
                }
                "--target" if i + 1 < args.len() => {
                    target = Some(args[i + 1].clone());
                    i += 2;
                }
                _ => i += 1,
            }
        }
        let settings_dir = PathBuf::from(&source);
        let database_root = settings_dir
            .ancestors()
            .find(|p| p.file_name().and_then(|s| s.to_str()) == Some("database"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                settings_dir
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        let target = target
            .map(PathBuf::from)
            .unwrap_or_else(|| settings_dir.join("oktz.db"));
        let remote = if cfg.turso.enabled && !cfg.turso.url.is_empty() {
            let t = oktz_store::turso::TursoStore::bare(
                cfg.turso.url.clone(),
                cfg.turso.auth_token.clone(),
            );
            match oktz_wa::load_remote_legacy(&t).await {
                Ok(r) => Some(r),
                Err(e) => {
                    tracing::warn!(error = %e, "gagal memuat legacy Turso; lanjut migrasi lokal");
                    None
                }
            }
        } else {
            None
        };
        match oktz_wa::migrate_legacy_db(&database_root, &settings_dir, &target, remote.as_ref()) {
            Ok(r) => {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "users": r.users,
                        "groups": r.groups,
                        "guilds": r.guilds,
                        "clans": r.clans,
                        "inventory_rows": r.inventory_rows,
                        "legacy_values": r.legacy_values,
                        "conflicts": r.conflicts,
                        "dropped_ephemeral": r.dropped_ephemeral,
                        "removed_files": r.removed_files,
                        "removed_dirs": r.removed_dirs,
                    })
                );
                return Ok(());
            }
            Err(e) => {
                eprintln!("{}", serde_json::json!({"ok": false, "error": e}));
                std::process::exit(1);
            }
        }
    }

    if mode == "boot" {
        let base = std::env::current_dir()?;
        let creds_path = oktz_wa::boot::resolve_creds_path(&base);
        let db_path = data_dir(db_dir_env.as_deref()).join("oktz-run.db");
        let opts = oktz_wa::boot::BootOptions {
            cfg: &cfg,
            creds_path: creds_path.clone(),
            db_path: db_path.clone(),
            pairing_hold_secs: 300,
        };
        let creds = oktz_wa::boot::ensure_session(&opts).await?;
        oktz_wa::bot::init_config(cfg.clone());
        let params = oktz_wa::bot::connection_params_for(
            creds.clone(),
            oktz_wa::bot::settings_path(
                &cfg.database.path,
                oktz_core::env::Env::get(oktz_wa::bot::SETTINGS_ENV).as_deref(),
            ),
            db_path,
        );
        return run_with_params(&creds.to_string_lossy(), 0, Some(params)).await;
    }

    if mode.starts_with("send-") {
        let creds = args.get(2).cloned().unwrap_or_else(default_creds_arg);
        let to = args.get(3).cloned().unwrap_or_default();
        let hold: u64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(60);
        let kind = mode.trim_start_matches("send-").to_string();
        // Pakai db bot asli bila ada: kirim butuh sesi ratchet + prekey yang
        // dikenal server. dev db baru per-proses menghapus semuanya — pesan
        // "SENT" ke WS tapi server membuangnya (tidak pernah sampai).
        let db = db_arg(
            if std::path::Path::new("database/wa/oktz-run.db").exists() {
                std::path::PathBuf::from("database/wa/oktz-run.db")
            } else {
                dev_db(&dev_dir(db_dir_env.as_deref()), "send", std::process::id())
            },
        )?;
        return send(&creds, &to, hold, &kind, &db).await;
    }

    if mode == "smoke" {
        let creds = args.get(2).cloned().unwrap_or_else(default_creds_arg);
        let hold: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(90);
        let db = db_arg(dev_db(
            &dev_dir(db_dir_env.as_deref()),
            "smoke",
            std::process::id(),
        ))?;
        return smoke(&creds, hold, &db).await;
    }

    // `oktz run [creds] [settings.json] [hold_secs]` — jalur produksi: connect
    // dengan pipeline router terpasang, jadi command masuk benar-benar mencapai
    // plugin. `hold_secs` 0 (default) = daemon sampai SIGINT/SIGTERM. smoke/send
    // sengaja lewat pairing_run langsung dan tidak memakai pipeline.
    if mode == "run" {
        let creds = args.get(2).cloned().unwrap_or_else(default_creds_arg);
        let settings = args.get(3).cloned();
        // 0 = tanpa batas (daemon). Default lama (3600) mematikan bot produksi
        // setelah satu jam.
        let hold: u64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
        return run(&creds, settings.as_deref(), hold).await;
    }

    // `oktz pair [db] [hold]` — pilih pairing code/QR dari `PAIRING_NUMBER` di .env
    // (`session.usePairingCode`). `oktz pair-code [nomor] [db] [hold]` /
    // `oktz pair-qr [db] [hold]` tetap ada untuk memaksa salah satu.
    if mode == "pair" || mode == "pair-code" || mode == "pair-qr" {
        // Device row di db pairing selalu dibuat baru, jadi path default-nya
        // tidak boleh menimpa db bot yang sedang dipakai — makanya nama file
        // terpisah dari db smoke/send.
        let pakai_kode = match mode {
            "pair-code" => true,
            "pair-qr" => false,
            _ => cfg.session.use_pairing_code,
        };
        let db = db_arg(resolve_db(
            args.get(if pakai_kode { 3 } else { 2 }).map(|s| s.as_str()),
            data_dir(db_dir_env.as_deref()).join("oktz-pair.db"),
        ))?;
        let hold: u64 = args
            .get(if pakai_kode { 4 } else { 3 })
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);

        let out = if pakai_kode {
            // Nomor dari argumen; kosong = pakai `session.pairingNumber`
            // supaya nomor tidak wajib di-hardcode di command panel.
            let nomor = args
                .get(2)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| cfg.session.pairing_number.clone());
            if nomor.is_empty() {
                eprintln!("{}", i18n::log_text(i18n_log::MAIN_USAGE_PAIR_CODE));
                eprintln!("{}", i18n::log_text(i18n_log::MAIN_NUMBER_EMPTY));
                std::process::exit(2);
            }
            oktz_wa::pairing_run::pair_code_flow(&db, &nomor, hold).await
        } else {
            oktz_wa::pairing_run::pair_qr_flow(&db, hold).await
        };

        // Hasil akhir dicetak sebagai satu baris JSON; kegagalan tidak pernah
        // keluar dengan exit 0 supaya tidak dipakai script sebagai "berhasil".
        return match out {
            Ok(v) => {
                println!("{v}");
                Ok(())
            }
            Err(e) => {
                let line = serde_json::json!({
                    "phase": "FAILED",
                    "mode": mode,
                    "db": db,
                    "error": format!("{e:#}"),
                });
                eprintln!("{line}");
                std::process::exit(1);
            }
        };
    }

    ui::aktifkan_log_console(true);

    let store_path = PathBuf::from(&cfg.database.path).join("settings.json");
    let mut store = JsonStore::open(&store_path)?;
    // Store baru langsung berisi default agar `selfMode`/`replyVariant` tidak
    // terbaca null sebelum mutasi pertama.
    if !store_path.exists() {
        store.set("settings", serde_json::json!({ "selfMode": false }))?;
        store.write()?;
        tracing::info!(
            path = %store_path.display(),
            "{}",
            i18n::log_text(i18n_log::MAIN_SETTINGS_DEFAULT)
        );
    }
    tracing::info!(
        path = %store.path().display(),
        keys = store.all().as_object().map(serde_json::Map::len).unwrap_or(0),
        turso = cfg.turso.enabled,
        owner = cfg.owner_numbers.len(),
        "{}",
        i18n::log_text(i18n_log::MAIN_STORE_OPENED)
    );

    // PENTING: crate plugin hanya ter-link kalau dirujuk di sini. Rust
    // membuang dependency yang tak terpakai, dan `linkme` mendaftarkan lewat
    // statik — kalau crate-nya hilang, `all_plugins()` melaporkan 0 tanpa error.
    // Setiap crate plugin baru wajib ditambah ke daftar ini.
    use_plugin_crates();

    let plugins = oktz_plugin_api::all_plugins();
    // ponytail: hitungan plugin tampil gaya UI baru (ui.rs), bukan tracing
    let kategori = plugins
        .iter()
        .map(|p| p.meta.category.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();
    ui::sistem(
        "plugin",
        ui::VIOLET,
        &format!(
            "{} {} · {} {}",
            plugins.len(),
            ui::f(ui::ABU, &i18n::log_text(i18n_log::MAIN_PLUGINS_LOADED)),
            kategori,
            ui::f(ui::ABU, &i18n::log_text(i18n_log::MAIN_CATEGORY))
        ),
    );
    for p in plugins {
        tracing::debug!(name = %p.meta.name, category = %p.meta.category, "plugin");
    }

    println!(
        "{}",
        serde_json::json!({
            "mode": mode,
            "database": store.path().display().to_string(),
            "plugins": plugins.len(),
            "owner": cfg.owner_numbers.len(),
            "turso": cfg.turso.enabled,
        })
    );
    Ok(())
}

/// Validasi tiap file JSON store di folder DB. File yang gagal diparse
/// dilaporkan dan membuat exit code non-zero.
fn verify_db(dir: &str) -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(dir);
    if !path.is_dir() {
        println!("{}", serde_json::json!({"db": dir, "exists": false}));
        return Ok(());
    }
    let mut results = Vec::new();
    fn walk(dir: &std::path::Path, out: &mut Vec<serde_json::Value>) -> std::io::Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out)?;
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&p) else {
                continue;
            };
            let (valid, detail) = match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(_) => (true, String::new()),
                Err(e) => (false, format!("parse gagal: {e}")),
            };
            out.push(serde_json::json!({
                "file": p.display().to_string(),
                "bytes": raw.len(),
                "valid": valid,
                "detail": detail,
            }));
        }
        Ok(())
    }
    walk(&path, &mut results)?;
    // Path yang bukan direktori menghasilkan vektor kosong, dan `all()` pada
    // vektor kosong = true (false-green). Pastikan ada filenya.
    let all_ok = !results.is_empty() && results.iter().all(|r| r["valid"] == true);
    println!(
        "{}",
        serde_json::json!({
            "db": dir,
            "files": results.len(),
            "all_valid": all_ok,
            "results": results,
        })
    );
    if !all_ok {
        std::process::exit(1);
    }
    Ok(())
}

/// Creds untuk `FalseLogoutGuard` — dipakai bersama oleh smoke dan send.
///
/// `load_guard_creds` sudah aman dipanggil dengan path eksplisit: file yang
/// tidak terbaca menghasilkan `Value::Null`, bukan error.
fn creds_for_guard(path: &str) -> serde_json::Value {
    oktz_wa::bot::load_guard_creds(Some(path))
}

/// Tunggu sinyal berhenti: Ctrl-C atau SIGTERM (panel mengirim yang terakhir).
async fn tunggu_sinyal() {
    #[cfg(unix)]
    {
        let mut term =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::MAIN_SIGTERM_FAILED)
                    );
                    let _ = tokio::signal::ctrl_c().await;
                    return;
                }
            };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Jalur produksi: connect lewat `connect_device` sehingga pipeline router
/// terpasang dan command masuk benar-benar mencapai plugin.
///
/// `settings.json` dibaca pipeline sebagai store. Kalau tidak ada, pipeline
/// jalan dengan default (semua mode public, semua group `all`) — bot tetap
/// merespons, hanya gating per-grup yang tidak berlaku. Lokasi db mengikuti
/// `OKTZ_DB_DIR` supaya run lokal tidak butuh `/var/lib/oktz`.
///
/// `hold_secs` = 0 berarti jalan sampai sinyal berhenti (daemon).
/// Pasang env runtime yang dibaca lapisan bawah saat connect: lokasi creds
/// (dipakai snapshot session Turso — `bot::CREDS_ENV`) dan settings (dipakai
/// pipeline). Argumen posisi launcher tidak diteruskan ke sana, jadi tanpa ini
/// snapshot session tidak pernah jalan di restart biasa.
///
/// Aman: dipanggil sebelum task/thread apa pun dibuat (startup single-thread).
fn pasang_env_runtime(creds: &str, settings: Option<&str>) {
    unsafe { std::env::set_var(oktz_wa::bot::CREDS_ENV, creds) };
    if let Some(p) = settings {
        unsafe { std::env::set_var(oktz_wa::bot::SETTINGS_ENV, p) };
    }
}

fn format_metrik(awal_kb: u64, rss_kb: u64, allocated_byte: usize) -> String {
    format!(
        "rss {rss_kb} kB (+{} kB) · allocated {} kB",
        rss_kb.saturating_sub(awal_kb),
        allocated_byte / 1024
    )
}

/// Baca `stats.allocated` jemalloc setelah memajukan `epoch` agar angka selalu
/// segar (tanpa `epoch::advance()`, jemalloc mengembalikan snapshot statis boot).
fn jemalloc_allocated_bytes() -> usize {
    let _ = tikv_jemalloc_ctl::epoch::advance();
    tikv_jemalloc_ctl::stats::allocated::read().unwrap_or(0)
}

/// Hasil dari loop tunggu `run`: berhenti karena sinyal/batas waktu,
/// permintaan `.restart`/`.stop`, atau karena task koneksi `BotHandle` berakhir
/// sendiri (mis. 401/409/ban).
enum AkhirRun {
    SinyalAtauBatas,
    ProsesDiminta(oktz_plugin_api::ProcessAction),
    BotBerhenti(oktz_wa::BotRunOutcome),
}

async fn tunggu_run<B, S>(bot: B, sinyal: S, hold_secs: u64) -> AkhirRun
where
    B: std::future::Future<Output = oktz_wa::BotRunOutcome>,
    S: std::future::Future<Output = ()>,
{
    tokio::pin!(bot, sinyal);
    if hold_secs == 0 {
        tokio::select! {
            outcome = &mut bot => AkhirRun::BotBerhenti(outcome),
            _ = &mut sinyal => AkhirRun::SinyalAtauBatas,
        }
    } else {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold_secs);
        tokio::select! {
            outcome = &mut bot => AkhirRun::BotBerhenti(outcome),
            _ = tokio::time::sleep_until(deadline) => AkhirRun::SinyalAtauBatas,
            _ = &mut sinyal => AkhirRun::SinyalAtauBatas,
        }
    }
}

fn restart_current_process() -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(exe).args(args).exec();
        Err(Box::new(err))
    }
    #[cfg(not(unix))]
    {
        std::process::Command::new(exe).args(args).spawn()?;
        Ok(())
    }
}

/// Evaluasi hasil keluar `BotHandle`: `Ok(())` bila shutdown normal,
/// `Err(pesan)` bila koneksi berakhir tak normal agar `oktz` keluar non-zero
/// dan `launcher.js`/panel bisa restart atau pairing ulang.
fn hasil_keluar_bot(outcome: &oktz_wa::BotRunOutcome) -> Result<(), String> {
    match outcome {
        oktz_wa::BotRunOutcome::Completed(oktz_wa::RunCompletionReason::ShutdownRequested) => {
            Ok(())
        }
        oktz_wa::BotRunOutcome::Completed(
            oktz_wa::RunCompletionReason::AutoReconnectDisabled {
                protocol_error,
                connect_error,
                connection,
            },
        ) => {
            let mut detail = Vec::new();
            if let Some(p) = protocol_error {
                detail.push(format!("protocol={p:?}"));
            }
            if let Some(e) = connect_error {
                detail.push(format!("connect={e}"));
            }
            if let Some(c) = connection {
                detail.push(format!("disconnect={c:?}"));
            }
            let sebab = if detail.is_empty() {
                i18n::log_text(i18n_log::MAIN_AUTO_RECONNECT_DISABLED).to_string()
            } else {
                detail.join(", ")
            };
            Err(i18n::log_fill(
                i18n_log::MAIN_WA_STOPPED_SEBAB,
                &[("sebab", &sebab)],
            ))
        }
        oktz_wa::BotRunOutcome::Completed(other) => Err(i18n::log_fill(
            i18n_log::MAIN_WA_STOPPED_OTHER,
            &[("other", &format!("{other:?}"))],
        )),
        other => Err(i18n::log_fill(
            i18n_log::MAIN_WA_STOPPED_UNEXPECTED,
            &[("other", &format!("{other:?}"))],
        )),
    }
}

async fn run(
    creds: &str,
    settings: Option<&str>,
    hold_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    run_inner(creds, settings, hold_secs, None).await
}

async fn run_with_params(
    creds: &str,
    hold_secs: u64,
    params: Option<oktz_wa::bot::ConnectionParams>,
) -> Result<(), Box<dyn std::error::Error>> {
    run_inner(creds, None, hold_secs, params).await
}

async fn run_inner(
    creds: &str,
    settings: Option<&str>,
    hold_secs: u64,
    params: Option<oktz_wa::bot::ConnectionParams>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Panel Docker/Pterodactyl sering berjalan non-TTY atau dengan NO_COLOR:
    // nyalakan log UI console eksplisit supaya log command & status sesi selalu tampil.
    ui::aktifkan_log_console(true);

    let db_path = params
        .as_ref()
        .map(|p| p.store_path.clone())
        .unwrap_or_else(|| {
            data_dir(oktz_core::env::Env::get(DB_DIR_ENV).as_deref()).join("oktz-run.db")
        });
    let db = db_arg(db_path)?;
    let store = oktz_wa::prepare_store(creds, &db).await?;
    ui::sistem(
        "sesi",
        ui::CYAN,
        &i18n::log_text(i18n_log::MAIN_SESSION_LOADED),
    );

    if let Some(p) = settings {
        tracing::info!(path = %p, "{}", i18n::log_text(i18n_log::MAIN_SETTINGS_ARG));
    }

    let awal_rss = oktz_wa::rss::current_kb();
    let metrik = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            ticker.tick().await;
            let allocated = jemalloc_allocated_bytes();
            tracing::info!(
                "{}",
                format_metrik(awal_rss, oktz_wa::rss::current_kb(), allocated)
            );
        }
    });

    // Tahan `ops` (`OpsPenutup`) sampai shutdown agar task prune sesi berkala
    // (`spawn_prune_task`) tetap hidup selama uptime bot dan ikut dibersihkan rapi.
    let on_ready = |client| async move {
        // ponytail: fase JSON diganti gaya UI baru; launcher tidak mem-parse
        // stdout (pairing selesai dideteksi dari creds.json, exit code saja)
        ui::sistem(
            "pairing",
            ui::CYAN_TERANG,
            &i18n::log_fill(
                i18n_log::MAIN_DEVICE_CONNECTED,
                &[(
                    "rss",
                    &ui::f("", &format!("{} kB", oktz_wa::rss::current_kb())),
                )],
            ),
        );
        // Baris POLOS tanpa warna/escape: deteksi "Running" panel Pterodactyl
        // cocokkan string ini apa adanya (lihat ui::PENANDA_ONLINE).
        println!("{}", ui::PENANDA_ONLINE);
        let _ = &client;
    };
    let (mut handle, ops) = match params {
        Some(p) => oktz_wa::bot::connect_device_with_params(&p, store, on_ready).await?,
        None => oktz_wa::connect_device_managed(store, on_ready).await?,
    };

    let proses = ops.permintaan_proses();
    let akhir = {
        let tunggu_proses = async {
            match proses {
                Some(p) => p.tunggu().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            akhir = tunggu_run(&mut handle, tunggu_sinyal(), hold_secs) => akhir,
            aksi = tunggu_proses => AkhirRun::ProsesDiminta(aksi),
        }
    };
    let allocated = jemalloc_allocated_bytes();
    let restart = matches!(
        akhir,
        AkhirRun::ProsesDiminta(oktz_plugin_api::ProcessAction::Restart)
    );
    match akhir {
        AkhirRun::BotBerhenti(outcome) => {
            // Pastikan purge sesi (karantina creds.json/db + hapus Turso +
            // penanda .loggedout) dari raw handler Event::LoggedOut selesai
            // sebelum proses keluar dan panel me-restart launcher.
            ops.tunggu_logout().await;
            metrik.abort();
            let _ = handle.shutdown().await;
            ops.hentikan().await;
            match hasil_keluar_bot(&outcome) {
                Ok(()) => {
                    ui::sistem(
                        "launcher",
                        ui::KUNING,
                        &i18n::log_fill(
                            i18n_log::MAIN_FINISHED,
                            &[(
                                "metrik",
                                &ui::f(
                                    "",
                                    &format_metrik(awal_rss, oktz_wa::rss::current_kb(), allocated),
                                ),
                            )],
                        ),
                    );
                    Ok(())
                }
                Err(pesan) => {
                    tracing::error!("{pesan}");
                    ui::sistem("sesi", ui::MERAH, &pesan);
                    Err(pesan.into())
                }
            }
        }
        AkhirRun::SinyalAtauBatas | AkhirRun::ProsesDiminta(_) => {
            ui::sistem(
                "launcher",
                ui::KUNING,
                &i18n::log_fill(
                    i18n_log::MAIN_FINISHED,
                    &[(
                        "metrik",
                        &ui::f(
                            "",
                            &format_metrik(awal_rss, oktz_wa::rss::current_kb(), allocated),
                        ),
                    )],
                ),
            );
            metrik.abort();
            let _ = handle.shutdown().await;
            ops.hentikan().await;
            if restart {
                restart_current_process()?;
            }
            Ok(())
        }
    }
}

/// Smoke produksi: import device, connect, print pesan masuk.
async fn smoke(creds: &str, hold_secs: u64, db: &str) -> Result<(), Box<dyn std::error::Error>> {
    let store = oktz_wa::prepare_store(creds, db).await?;

    let (handle, _guard) = oktz_wa::pairing_run::connect_device_guarded(
        store,
        creds_for_guard(creds),
        move |_client| async move {
            println!(
                "{}",
                serde_json::json!({"phase":"CONNECTED","rss_kb":oktz_wa::rss::current_kb()})
            );
        },
    )
    .await?;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold_secs);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
    println!(
        "{}",
        serde_json::json!({"phase":"done","rss_kb":oktz_wa::rss::current_kb()})
    );
    let _ = handle.shutdown().await;
    Ok(())
}

/// Kirim satu pesan sesuai jenis: text | card | list.
async fn send(
    creds: &str,
    to: &str,
    hold_secs: u64,
    kind: &str,
    db: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let store = oktz_wa::prepare_store(creds, db).await?;
    let to = to.to_string();
    let kind = kind.to_string();

    let (handle, _guard) = oktz_wa::pairing_run::connect_device_guarded(
        store,
        creds_for_guard(creds),
        move |client| {
            let to = to.clone();
            let kind = kind.clone();
            async move {
                let jid: oktz_wa::Jid = match to.parse() {
                    Ok(j) => j,
                    Err(e) => {
                        println!(
                            "{}",
                            serde_json::json!({"phase":"ERR","msg":format!("JID: {e}")})
                        );
                        return;
                    }
                };
                // Tabel/rich tidak memakai node biz; node biz hanya untuk kartu native-flow.
                let biz_untuk = matches!(kind.as_str(), "card" | "list");
                let opts = oktz_wa::SendOptions::default().with_extra_stanza_nodes(if biz_untuk {
                    vec![oktz_wa::biz_node()]
                } else {
                    Vec::new()
                });

                let msg = match kind.as_str() {
                    "card" => {
                        oktz_wa::build_card("Kartu dari produksi Rust", Some("footer produksi"))
                    }
                    "list" => oktz_wa::build_list(),
                    // replyVariant 9 — bentuk balasan yang aktif di produksi.
                    // Tanpa pemicu, jadi tidak ada kutipan/mention; yang
                    // diuji di sini adalah bubble orderMessage-nya.
                    "order9" => {
                        oktz_wa::reply_variant::render_variant_9(
                            "Balasan produksi Rust (replyVariant 9)",
                            &oktz_wa::ReplyTarget::default(),
                            oktz_wa::reply_variant::thumbnail_bytes(
                                &std::env::current_dir().unwrap_or_default(),
                            )
                            .as_deref(),
                        )
                        .message
                    }
                    // Tabel V2 (sendTableV2) — wire terbukti dirender WA.
                    "tabel2" => oktz_wa::rich::rich_v2_to_message(
                        &oktz_plugin_api::RichV2::baru("⚡ Test Tabel V2")
                            .header(["Metric", "Value"])
                            .baris(["Status", "Online"])
                            .baris(["Source", "Rust produksi"])
                            .heading("Tes tabel dari bot Rust 🧪")
                            .footer("🍃 Realtime Monitoring"),
                        None,
                    ),
                    // AIRich — submessage teks + tabel + unifiedResponse.
                    "richai" => oktz_wa::rich::rich_ai_to_message(
                        &oktz_plugin_api::RichAi {
                            submessages: vec![
                                oktz_plugin_api::AiSubMessage::Teks {
                                    teks: "🤖 *Test AIRich dari Rust*".into(),
                                },
                                oktz_plugin_api::AiSubMessage::Tabel {
                                    judul: "Tabel Uji".into(),
                                    baris: vec![
                                        vec!["A".into(), "B".into()],
                                        vec!["1".into(), "2".into()],
                                    ],
                                    heading: true,
                                },
                            ],
                            ..Default::default()
                        },
                        None,
                    ),
                    _ => oktz_wa::Message::text("Halo dari produksi Rust"),
                };

                let res = if kind == "text" {
                    client
                        .send(oktz_wa::SendRequest::new(&jid, msg))
                        .await
                        .map(|r| r.message_id)
                } else {
                    client
                        .send(oktz_wa::SendRequest::new(&jid, msg).with_options(opts))
                        .await
                        .map(|r| r.message_id)
                };

                println!(
                    "{}",
                    serde_json::json!({
                        "phase": if res.is_ok() { "SENT" } else { "ERR" },
                        "kind": kind,
                        "to": jid.to_string(),
                        "message_id": res.as_ref().ok().map(|s| s.to_string()),
                        "error": res.as_ref().err().map(|e| e.to_string()),
                        "rss_kb": oktz_wa::rss::current_kb(),
                    })
                );
            }
        },
    )
    .await?;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold_secs.max(20));
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    let _ = handle.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `run` diberi creds lewat argumen posisi, sedangkan snapshot session
    /// (bot::CREDS_ENV) dan pipeline (bot::SETTINGS_ENV) membacanya lewat env.
    /// Tanpa pemasangan ini, restart biasa tidak pernah menulis snapshot Turso
    /// dan restore selalu menemukan `session_state` kosong.
    #[test]
    fn play2_ditolak_untuk_user_biasa() {
        use oktz_router::permission::{Caller, DenyReason, PermissionInput, UserState, check};
        let p = oktz_plugin_api::find("play2").unwrap();
        let input = PermissionInput {
            meta: &p.meta,
            now_ms: 0,
            capprem: None,
            group: None,
        };
        let user = UserState::default();
        let biasa = Caller {
            command: "play2".into(),
            ..Default::default()
        };
        assert_eq!(check(&biasa, &user, &input), Err(DenyReason::PremiumOnly));

        for caller in [
            Caller {
                is_premium: true,
                ..biasa.clone()
            },
            Caller {
                is_owner: true,
                ..biasa
            },
        ] {
            assert!(check(&caller, &user, &input).is_ok());
        }
    }

    #[test]
    fn metrik_memori_menampilkan_tren_dan_allocated() {
        let s = format_metrik(90_000, 95_000, 42 * 1024);
        assert!(s.contains("rss 95000 kB"), "{s}");
        assert!(s.contains("+5000 kB"), "{s}");
        assert!(s.contains("allocated 42 kB"), "{s}");
    }

    #[test]
    fn pasang_env_runtime_meneruskan_creds_dan_settings() {
        let kunci = [oktz_wa::bot::CREDS_ENV, oktz_wa::bot::SETTINGS_ENV];
        let lama: Vec<Option<String>> = kunci.iter().map(|k| std::env::var(k).ok()).collect();

        pasang_env_runtime("/x/creds.json", Some("/y/settings.json"));
        assert_eq!(
            oktz_core::env::Env::get(oktz_wa::bot::CREDS_ENV).as_deref(),
            Some("/x/creds.json")
        );
        assert_eq!(
            oktz_core::env::Env::get(oktz_wa::bot::SETTINGS_ENV).as_deref(),
            Some("/y/settings.json")
        );

        // Tanpa settings: creds tetap dipasang, settings tidak diutak-atik.
        unsafe { std::env::remove_var(oktz_wa::bot::SETTINGS_ENV) };
        pasang_env_runtime("/z/creds.json", None);
        assert_eq!(
            oktz_core::env::Env::get(oktz_wa::bot::CREDS_ENV).as_deref(),
            Some("/z/creds.json")
        );
        assert!(oktz_core::env::Env::get(oktz_wa::bot::SETTINGS_ENV).is_none());

        for (k, v) in kunci.iter().zip(lama) {
            unsafe {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[test]
    fn runtime_satu_core_current_thread_banyak_core_multi() {
        use tokio::runtime::RuntimeFlavor;
        let rt = bangun_runtime(1).expect("bangun runtime 1 core");
        assert_eq!(
            rt.block_on(async { tokio::runtime::Handle::current().runtime_flavor() }),
            RuntimeFlavor::CurrentThread,
            "1 core harus current-thread"
        );
        drop(rt);
        let rt = bangun_runtime(4).expect("bangun runtime 4 core");
        assert_eq!(
            rt.block_on(async { tokio::runtime::Handle::current().runtime_flavor() }),
            RuntimeFlavor::MultiThread,
            "banyak core harus multi-thread"
        );
    }

    #[test]
    fn jumlah_core_minimal_satu() {
        assert!(jumlah_core() >= 1);
    }

    #[test]
    fn jemalloc_decay_diset_via_malloc_conf() {
        // Decay dibaca jemalloc saat init (sebelum main) — satu-satunya
        // cara menyetel decay global: mallctl `arenas.dirty_decay_ms` saat
        // runtime hanya berlaku untuk arena baru. 2000 ms + muzzy 0 = halaman
        // kotor langsung DONTNEED (~2 dtk) tanpa fase MADV_FREE yang masih
        // dihitung VmRSS; narenas 4 menekan fragmentasi 16 arena bawaan.
        let conf =
            unsafe { std::ffi::CStr::from_ptr(malloc_conf.expect("malloc_conf harus terpasang")) };
        let conf = conf.to_str().expect("malloc_conf harus utf-8");
        assert!(
            !conf.contains("background_thread"),
            "background_thread via malloc_conf bisa deadlock init (docs jemalloc)"
        );
        atur_jemalloc();
        let v = unsafe { tikv_jemalloc_ctl::raw::read::<i64>(b"arenas.dirty_decay_ms\0") }
            .expect("arenas.dirty_decay_ms harus terbaca");
        assert_eq!(v, 2000);
        let bg = unsafe { tikv_jemalloc_ctl::raw::read::<bool>(b"background_thread\0") }
            .expect("background_thread harus terbaca");
        assert!(bg, "purge otomatis jemalloc harus aktif");
    }

    #[test]
    fn creds_arg_prefers_explicit_then_env_then_storage_layout() {
        let base = std::env::temp_dir().join(format!("oktz-creds-arg-{}", std::process::id()));
        assert_eq!(
            resolve_creds_arg(Some("/a/creds.json"), Some("/b/creds.json"), &base),
            "/a/creds.json"
        );
        assert_eq!(
            resolve_creds_arg(None, Some("/b/creds.json"), &base),
            "/b/creds.json"
        );
        assert!(
            resolve_creds_arg(None, None, &base).ends_with("storage/session/creds.json"),
            "default harus mengikuti layout storage/session"
        );
    }

    #[test]
    fn pairing_db_default_is_a_persistent_dir_not_scratch() {
        // Regresi M7: default lama menunjuk `/tmp/opencode/oktz-pair.db`.
        // Path itu hilang begitu scratch dir di-reset, dan bot yang kehilangan
        // db kehilangan device row + sesi ratchet.
        let db = resolve_db(None, data_dir(None).join("oktz-pair.db"));
        assert_eq!(db, PathBuf::from("./database/wa/oktz-pair.db"));
        assert!(
            !db.to_string_lossy().contains("/tmp/opencode"),
            "default pairing db tidak boleh menunjuk scratch dir: {}",
            db.display()
        );
    }

    #[test]
    fn db_dir_env_moves_the_persistent_default() {
        assert_eq!(
            resolve_db(None, data_dir(Some("/var/lib/oktz")).join("oktz-pair.db")),
            PathBuf::from("/var/lib/oktz/oktz-pair.db")
        );
    }

    #[test]
    fn blank_env_falls_back_to_the_built_in_default() {
        // `OKTZ_DB_DIR=""` harus berarti "tidak di-override", bukan path ""
        // yang jadi db relatif bernama kosong.
        assert_eq!(data_dir(Some("")), PathBuf::from("./database/wa"));
        assert_eq!(data_dir(Some("   ")), PathBuf::from("./database/wa"));
        assert_eq!(data_dir(None), PathBuf::from("./database/wa"));
    }

    #[test]
    fn explicit_positional_path_still_wins() {
        // Kontrak CLI lama: `oktz pair-code <nomor> [db] [hold]` — argumen
        // posisi kalau ada harus menang atas default, apa pun isi env.
        assert_eq!(
            resolve_db(Some("/tmp/one-off.db"), data_dir(None).join("oktz-pair.db")),
            PathBuf::from("/tmp/one-off.db")
        );
        assert_eq!(
            resolve_db(
                Some("/tmp/one-off.db"),
                data_dir(Some("/var/lib/oktz")).join("oktz-pair.db")
            ),
            PathBuf::from("/tmp/one-off.db")
        );
        assert_eq!(
            resolve_db(Some("  "), data_dir(None).join("oktz-pair.db")),
            PathBuf::from("./database/wa/oktz-pair.db"),
            "argumen kosong harus jatuh ke default, bukan jadi path kosong"
        );
    }

    #[test]
    fn dev_db_is_disposable_and_unique_per_process() {
        let a = dev_db(&dev_dir(None), "smoke", 111);
        let b = dev_db(&dev_dir(None), "smoke", 222);
        assert_eq!(a.parent(), Some(std::env::temp_dir().as_path()));
        assert_ne!(
            a, b,
            "dua proses smoke paralel harus tidak berebut file db yang sama \
             — tiap proses memakai db sendiri"
        );
        assert_eq!(
            dev_db(&dev_dir(None), "send", 111).file_name().unwrap(),
            "oktz-send-111.db"
        );
        assert_eq!(a.file_name().unwrap(), "oktz-smoke-111.db");
    }

    #[test]
    fn dev_db_follows_db_dir_env_out_of_temp() {
        // smoke/send memang alat dev dan boleh temp, tapi CI atau lokal yang
        // ingin datanya bertahan bisa memindahkannya lewat env yang sama.
        let db = dev_db(&dev_dir(Some("/tmp/oktz-ci")), "smoke", 7);
        assert_eq!(db, PathBuf::from("/tmp/oktz-ci/oktz-smoke-7.db"));
    }

    #[tokio::test]
    async fn tunggu_run_keluar_ketika_bot_berhenti_sendiri() {
        let out = tunggu_run(
            async { oktz_wa::BotRunOutcome::Unobserved },
            std::future::pending(),
            0,
        )
        .await;
        assert!(
            matches!(
                out,
                AkhirRun::BotBerhenti(oktz_wa::BotRunOutcome::Unobserved)
            ),
            "bot berhenti sendiri tidak boleh membuat run menggantung di tunggu_sinyal"
        );
    }

    #[tokio::test]
    async fn tunggu_run_keluar_ketika_sinyal_tiba() {
        let out = tunggu_run(std::future::pending(), async {}, 0).await;
        assert!(matches!(out, AkhirRun::SinyalAtauBatas));
    }

    #[test]
    fn hasil_keluar_bot_bedakan_shutdown_normal_dan_berhenti_error() {
        assert!(
            hasil_keluar_bot(&oktz_wa::BotRunOutcome::Completed(
                oktz_wa::RunCompletionReason::ShutdownRequested
            ))
            .is_ok()
        );
        let err = hasil_keluar_bot(&oktz_wa::BotRunOutcome::Unobserved).unwrap_err();
        assert!(err.contains("berhenti"), "{err}");
    }
}
