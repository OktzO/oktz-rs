//! Benchmark harness for the relational store (ignored by default).
//!
//! Run with:
//! `BENCH_USERS=10000 cargo test -p oktz-wa --test bench_store -- --ignored --nocapture`

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use diesel::RunQueryDsl;
use oktz_plugin_api::{Mutation, RpgStat};
use oktz_wa::StoreContext;
use serde_json::{Value, json};

fn rss_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn cpu_ms() -> u64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = s.rsplit_once(')').map(|(_, r)| r).unwrap_or("");
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let ticks: u64 = fields.get(11).and_then(|v| v.parse().ok()).unwrap_or(0)
        + fields.get(12).and_then(|v| v.parse().ok()).unwrap_or(0);
    ticks * 10
}

fn dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "oktz-bench-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn seed(path: &Path, users: usize, groups: usize) {
    drop(StoreContext::open_relational(path).unwrap());
    let db = path.with_file_name("oktz.db");
    let mut conn =
        <diesel::SqliteConnection as diesel::Connection>::establish(db.to_str().unwrap()).unwrap();
    diesel::sql_query("PRAGMA journal_mode = WAL")
        .execute(&mut conn)
        .unwrap();
    diesel::sql_query("PRAGMA foreign_keys = ON")
        .execute(&mut conn)
        .unwrap();
    diesel::sql_query("BEGIN IMMEDIATE")
        .execute(&mut conn)
        .unwrap();
    for i in 0..users {
        let key = format!("6288{i:08}");
        diesel::sql_query(
            "INSERT INTO users (user_key, jid, lid, number, name, koin, saldo, energi, exp, level, is_registered, last_seen, updated_at, revision, deleted, origin)
             VALUES (?1,?1,'',?1,?2,?3,0,?4,?5,?6,1,'2026-01-01T00:00:00.000Z',1,1,0,'seed')",
        )
        .bind::<diesel::sql_types::Text, _>(&key)
        .bind::<diesel::sql_types::Text, _>(format!("User {i}"))
        .bind::<diesel::sql_types::BigInt, _>((i as i64) * 137)
        .bind::<diesel::sql_types::BigInt, _>(50_000 + (i as i64) % 1000)
        .bind::<diesel::sql_types::BigInt, _>((i as i64) * 15)
        .bind::<diesel::sql_types::BigInt, _>(1 + (i as i64) / 700)
        .execute(&mut conn)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO user_rpg (user_key, stamina, max_stamina, health, max_health, mana, max_mana, attack, defense, luck, bank, garden_max_plots, updated_at, revision, deleted, origin)
             VALUES (?1,100,100,100,100,100,100,10,5,5,?2,3,1,1,0,'seed')",
        )
        .bind::<diesel::sql_types::Text, _>(&key)
        .bind::<diesel::sql_types::BigInt, _>((i as i64) * 29)
        .execute(&mut conn)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO user_inventory (user_key, item, qty, updated_at, revision, deleted, origin)
             VALUES (?1,'stone',?2,1,1,0,'seed')",
        )
        .bind::<diesel::sql_types::Text, _>(&key)
        .bind::<diesel::sql_types::BigInt, _>((i as i64) % 50)
        .execute(&mut conn)
        .unwrap();
    }
    for g in 0..groups {
        let jid = format!("12036{g:010}@g.us");
        diesel::sql_query(
            "INSERT INTO groups (chat_jid, jid, name, welcome, game, rpg, lang, updated_at, revision, deleted, origin)
             VALUES (?1,?1,?2,1,1,1,'id',1,1,0,'seed')",
        )
        .bind::<diesel::sql_types::Text, _>(&jid)
        .bind::<diesel::sql_types::Text, _>(format!("Grup {g}"))
        .execute(&mut conn)
        .unwrap();
    }
    for (k, v) in [
        ("selfMode", json!(false)),
        ("botMode", json!("public")),
        ("premiumUsers", json!([])),
        ("capenergi", json!({"bank": 0, "koin": 0})),
    ] {
        diesel::sql_query(
            "INSERT INTO settings_typed (\"key\", kind, text_value, bool_value, updated_at, revision, deleted, origin)
             VALUES (?1,'text',?2,NULL,1,1,0,'seed')
             ON CONFLICT(\"key\") DO NOTHING",
        )
        .bind::<diesel::sql_types::Text, _>(k)
        .bind::<diesel::sql_types::Text, _>(v.to_string())
        .execute(&mut conn)
        .unwrap();
    }
    diesel::sql_query("COMMIT").execute(&mut conn).unwrap();
    drop(conn);
}

fn measure<T>(name: &str, iters: u64, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let c = cpu_ms();
    let r = rss_kb();
    let out = f();
    let wall = t.elapsed();
    let cpu = cpu_ms().saturating_sub(c);
    let drss = rss_kb().saturating_sub(r);
    println!(
        "{name:32} wall={:>8.2}ms cpu={:>8}ms dRSS={:>7}KB per_op={:>8.3}ms",
        wall.as_secs_f64() * 1000.0,
        cpu,
        drss,
        wall.as_secs_f64() * 1000.0 / iters.max(1) as f64
    );
    out
}

#[test]
#[ignore]
fn bench_store_baseline() {
    let users: usize = std::env::var("BENCH_USERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000);
    let groups = 200usize;
    let d = dir("store");
    let path = d.join("settings.json");
    let t = Instant::now();
    seed(&path, users, groups);
    println!(
        "seeded users={users} groups={groups} in {:.2}s",
        t.elapsed().as_secs_f64()
    );

    let rss_before = rss_kb();
    let t = Instant::now();
    let c = cpu_ms();
    let ctx = StoreContext::open_relational(&path).unwrap();
    println!(
        "open_relational users={users} wall={:.2}ms cpu={}ms RSS_before={}KB RSS_after={}KB delta={}KB",
        t.elapsed().as_secs_f64() * 1000.0,
        cpu_ms().saturating_sub(c),
        rss_before,
        rss_kb(),
        rss_kb().saturating_sub(rss_before)
    );

    let sender = "628800000042@s.whatsapp.net";
    let chat = "120360000000000@g.us";
    black_box(ctx.user_entry(sender));
    black_box(ctx.group_entry(chat));
    black_box(ctx.settings_entry());

    measure("user_entry x20k", 20_000, || {
        for _ in 0..20_000 {
            black_box(ctx.user_entry(sender));
        }
    });
    measure("group_entry x20k", 20_000, || {
        for _ in 0..20_000 {
            black_box(ctx.group_entry(chat));
        }
    });
    measure("settings_entry x5k", 5_000, || {
        for _ in 0..5_000 {
            black_box(ctx.settings_entry());
        }
    });
    measure("store_totals x20k", 20_000, || {
        for _ in 0..20_000 {
            black_box(ctx.store_totals());
        }
    });
    measure("roster100_fill x100", 100, || {
        for _ in 0..100 {
            for i in 0..100usize {
                let jid = format!("6288{i:08}@s.whatsapp.net");
                black_box(ctx.user_entry(&jid));
            }
        }
    });

    let mut now = 2_000_000i64;
    let target = "628800000042";
    measure("cold_user_entry x1000", 1_000, || {
        for i in 1_000..2_000usize {
            let jid = format!("6288{i:08}@s.whatsapp.net");
            black_box(ctx.user_entry(&jid));
        }
    });
    measure("clear_caches x10", 10, || {
        for _ in 0..10 {
            ctx.clear_caches();
        }
    });
    measure("bank_typed x200", 200, || {
        for i in 0..200 {
            now += 1;
            ctx.apply(
                &[
                    Mutation::AdjustKoin {
                        jid: target.into(),
                        delta: -10,
                    },
                    Mutation::AdjustRpgStat {
                        jid: target.into(),
                        stat: RpgStat::Bank,
                        delta: 10,
                    },
                ],
                now,
            )
            .unwrap();
            black_box(i);
        }
    });
    measure("legacy_setuser x200", 200, || {
        for i in 0..200 {
            now += 1;
            let user = ctx.user_entry(target);
            let koin = user.get("koin").and_then(Value::as_i64).unwrap_or(0);
            let bank = user
                .get("rpg")
                .and_then(|r| r.get("bank"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            ctx.apply(
                &[Mutation::SetUser {
                    jid: target.into(),
                    data: json!({"koin": koin + 10, "rpg": {"bank": bank - 10}}),
                }],
                now,
            )
            .unwrap();
            black_box(i);
        }
    });

    measure("add_koin x500", 500, || {
        for _ in 0..500 {
            now += 1;
            ctx.apply(
                &[Mutation::AddKoin {
                    jid: target.into(),
                    amount: 5,
                }],
                now,
            )
            .unwrap();
        }
    });

    let mutations: Vec<Mutation> = (0..1000usize)
        .map(|i| Mutation::AddExp {
            jid: format!("6288{i:08}"),
            amount: 15,
        })
        .collect();
    let r0 = rss_kb();
    let c0 = cpu_ms();
    let t0 = Instant::now();
    ctx.apply(&mutations, now).unwrap();
    println!(
        "flush_1000_add_exp wall={:.2}ms cpu={}ms dRSS={}KB",
        t0.elapsed().as_secs_f64() * 1000.0,
        cpu_ms().saturating_sub(c0),
        rss_kb().saturating_sub(r0)
    );

    measure("leaderboard_sql x20", 20, || {
        for _ in 0..20 {
            let snap = ctx.leaderboard("koin", target, 10).expect("leaderboard");
            black_box((
                snap.rows.len(),
                snap.total_field,
                snap.total_users,
                snap.my_rank,
            ));
        }
    });

    let _ = Duration::from_secs(0);
    if std::env::var("BENCH_KEEP").is_err() {
        let _ = std::fs::remove_dir_all(&d);
    } else {
        println!("kept {}", d.display());
    }
}
