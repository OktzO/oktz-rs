use oktz_plugin_api::Mutation;
use oktz_wa::StoreContext;
use serde_json::json;
use std::path::PathBuf;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "oktz-reg-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn set_user_preserves_children_and_legacy_fields_across_reopen() {
    let dir = temp_dir("user-persist");
    let settings = dir.join("settings.json");
    let jid = "628111@s.whatsapp.net";
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: jid.into(),
                data: json!({
                    "access": [{"cmd": "addowner", "expired": null}],
                    "quest": {"hunt5": {"progress": 3, "claimed": false, "takenAt": 99}},
                    "fun": {"pasangan": "628222@s.whatsapp.net", "tembakCount": 2},
                    "fisch": {"money": 12.5, "fishCaught": 1}
                }),
            },
            Mutation::SetUserAfk {
                jid: jid.into(),
                reason: "makan".into(),
                since: 42,
            },
        ],
        1,
    )
    .unwrap();

    let u = ctx.user_entry(jid);
    assert_eq!(u["access"][0]["cmd"], json!("addowner"));
    assert_eq!(u["afk"]["reason"], json!("makan"));
    assert_eq!(u["quest"]["hunt5"]["progress"], json!(3));
    assert_eq!(u["fun"]["pasangan"], json!("628222@s.whatsapp.net"));
    assert_eq!(u["fisch"]["money"], json!(12.5));

    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"koin": 77}),
        }],
        2,
    )
    .unwrap();

    let assert_saved = |ctx: &StoreContext| {
        let u = ctx.user_entry(jid);
        assert_eq!(u["koin"], json!(77));
        assert_eq!(u["access"][0]["cmd"], json!("addowner"));
        assert_eq!(u["afk"]["reason"], json!("makan"));
        assert_eq!(u["quest"]["hunt5"]["progress"], json!(3));
        assert_eq!(u["quest"]["hunt5"]["takenAt"], json!(99));
        assert_eq!(u["fun"]["pasangan"], json!("628222@s.whatsapp.net"));
        assert_eq!(u["fun"]["tembakCount"], json!(2));
        assert_eq!(u["fisch"]["money"], json!(12.5));
    };
    assert_saved(&ctx);
    drop(ctx);

    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_saved(&reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn typed_user_children_roundtrip_and_survive_set_user() {
    let dir = temp_dir("typed-user");
    let settings = dir.join("settings.json");
    let jid = "628111@s.whatsapp.net";
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUserAfk {
                jid: jid.into(),
                reason: "tidur".into(),
                since: 9,
            },
            Mutation::SetUserSocial {
                jid: jid.into(),
                fun_partner_key: Some("628222@s.whatsapp.net".into()),
                fun_tembak_target: Some("628333@s.whatsapp.net".into()),
                fun_tembak_count: 2,
                fun_ditolak_count: 1,
                shooter: true,
                last_streamer: Some(77),
            },
            Mutation::SetUserStat {
                jid: jid.into(),
                stat_key: "kills".into(),
                value: 4,
            },
            Mutation::SetUserQuest {
                jid: jid.into(),
                quest_id: "hunt5".into(),
                progress: 2,
                claimed: false,
            },
            Mutation::SetUserRpgMisc {
                jid: jid.into(),
                key: "rage".into(),
                kind: "int".into(),
                value_text: Some("7".into()),
            },
        ],
        1,
    )
    .unwrap();
    let assert_saved = |ctx: &StoreContext| {
        let u = ctx.user_entry(jid);
        assert_eq!(u["afk"]["reason"], json!("tidur"));
        assert_eq!(u["fun"]["pasangan"], json!("628222@s.whatsapp.net"));
        assert_eq!(u["fun"]["tembakTarget"], json!("628333@s.whatsapp.net"));
        assert_eq!(u["fun"]["tembakCount"], json!(2));
        assert_eq!(u["fun"]["ditolakCount"], json!(1));
        assert_eq!(u["fun"]["shooter"], json!(true));
        assert_eq!(u["stats"]["kills"], json!(4));
        assert_eq!(u["quest"]["hunt5"]["progress"], json!(2));
        assert_eq!(u["rpg"]["rage"], json!(7));
    };
    assert_saved(&ctx);
    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"koin": 9}),
        }],
        2,
    )
    .unwrap();
    assert_saved(&ctx);
    drop(ctx);
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_saved(&reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn level_up_sets_health_mana_stamina_and_level_consistently() {
    let dir = temp_dir("level-up");
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let jid = "628111@s.whatsapp.net";
    ctx.apply(
        &[Mutation::AdjustExp {
            jid: jid.into(),
            delta: 10_000,
        }],
        10,
    )
    .unwrap();
    let u = ctx.user_entry(jid);
    assert_eq!(u["level"], json!(2));
    assert_eq!(u["rpg"]["level"], json!(2));
    assert_eq!(u["rpg"]["health"], json!(110));
    assert_eq!(u["rpg"]["maxHealth"], json!(110));
    assert_eq!(u["rpg"]["mana"], json!(105));
    assert_eq!(u["rpg"]["maxMana"], json!(105));
    assert_eq!(u["rpg"]["stamina"], json!(105));
    assert_eq!(u["rpg"]["maxStamina"], json!(105));

    let jid2 = "628222@s.whatsapp.net";
    ctx.apply(
        &[Mutation::SetUser {
            jid: jid2.into(),
            data: json!({
                "exp": 10_000,
                "rpg": {
                    "level": 2,
                    "health": 110,
                    "maxHealth": 110,
                    "mana": 105,
                    "maxMana": 105,
                    "stamina": 105,
                    "maxStamina": 105
                }
            }),
        }],
        11,
    )
    .unwrap();
    let u2 = ctx.user_entry(jid2);
    assert_eq!(u2["level"], json!(2));
    assert_eq!(u2["rpg"]["level"], json!(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn guild_clan_and_bot_group_settings_roundtrip_across_reopen() {
    let dir = temp_dir("settings-persist");
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetSetting {
                key: "guilds".into(),
                value: json!({
                    "g1": {
                        "id": "g1",
                        "name": "Guild",
                        "leader": "628111@s.whatsapp.net",
                        "members": ["628111@s.whatsapp.net"],
                        "treasury": 550,
                        "level": 3,
                        "exp": 120,
                        "createdAt": 9
                    }
                }),
            },
            Mutation::SetSetting {
                key: "clans".into(),
                value: json!({
                    "C1": {
                        "id": "C1",
                        "name": "Clan",
                        "emblem": "🐉",
                        "leader": "628111@s.whatsapp.net",
                        "members": ["628111@s.whatsapp.net"],
                        "exp": 5000,
                        "level": 2,
                        "wins": 1,
                        "losses": 0,
                        "createdAt": "x",
                        "description": "Elite",
                        "isOpen": true
                    }
                }),
            },
            Mutation::SetSetting {
                key: "botSelfGroups".into(),
                value: json!({
                    "628111": ["a@g.us"],
                    "628222": ["b@g.us"]
                }),
            },
            Mutation::SetSetting {
                key: "selfGroups".into(),
                value: json!(["s@g.us"]),
            },
            Mutation::SetSetting {
                key: "onlyThisGroup".into(),
                value: json!({"jid": "120@g.us", "name": "Utama", "link": "https://x"}),
            },
        ],
        10,
    )
    .unwrap();
    let assert_saved = |ctx: &StoreContext| {
        let s = ctx.settings_entry();
        assert_eq!(s["guilds"]["g1"]["treasury"], json!(550));
        assert_eq!(
            s["guilds"]["g1"]["members"][0],
            json!("628111@s.whatsapp.net")
        );
        assert_eq!(s["clans"]["C1"]["isOpen"], json!(true));
        assert_eq!(s["clans"]["C1"]["description"], json!("Elite"));
        assert_eq!(s["botSelfGroups"]["628111"][0], json!("a@g.us"));
        assert_eq!(s["botSelfGroups"]["628222"][0], json!("b@g.us"));
        assert_eq!(s["selfGroups"][0], json!("s@g.us"));
        assert_eq!(s["onlyThisGroup"]["jid"], json!("120@g.us"));
    };
    assert_saved(&ctx);
    drop(ctx);
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_saved(&reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn group_legacy_object_fields_roundtrip_across_reopen() {
    let dir = temp_dir("group-persist");
    let settings = dir.join("settings.json");
    let jid = "120363@g.us";
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetGroup {
            jid: jid.into(),
            data: json!({
                "name": "Grup",
                "slowmode": {"enabled": true, "delay": 45},
                "autoreply": true
            }),
        }],
        10,
    )
    .unwrap();
    let assert_saved = |ctx: &StoreContext| {
        let g = ctx.group_entry(jid);
        assert_eq!(g["slowmode"]["enabled"], json!(true));
        assert_eq!(g["slowmode"]["delay"], json!(45));
        assert_eq!(g["autoreply"], json!(true));
    };
    assert_saved(&ctx);
    drop(ctx);
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_saved(&reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clear_afk_removes_stale_legacy_and_set_user_null_clears() {
    let dir = temp_dir("afk-clear");
    let settings = dir.join("settings.json");
    let jid = "628111@s.whatsapp.net";
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"afk": {"reason": "makan", "since": 42}}),
        }],
        1,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid)["afk"]["reason"], json!("makan"));
    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"afk": null}),
        }],
        2,
    )
    .unwrap();
    assert!(ctx.user_entry(jid).get("afk").is_none());

    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"afk": {"reason": "tidur", "since": 43}}),
        }],
        3,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid)["afk"]["reason"], json!("tidur"));
    ctx.apply(&[Mutation::ClearUserAfk { jid: jid.into() }], 4)
        .unwrap();
    assert!(ctx.user_entry(jid).get("afk").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn typed_afk_set_and_clear_roundtrip() {
    let dir = temp_dir("typed-afk");
    let settings = dir.join("settings.json");
    let jid = "628111@s.whatsapp.net";
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetUserAfk {
            jid: jid.into(),
            reason: "makan".into(),
            since: 42,
        }],
        1,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid)["afk"]["reason"], json!("makan"));
    ctx.apply(&[Mutation::ClearUserAfk { jid: jid.into() }], 2)
        .unwrap();
    assert!(ctx.user_entry(jid).get("afk").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
