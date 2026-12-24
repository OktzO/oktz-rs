//! Kelola owner bot (mode-aware).

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value};

fn nomor_target(ctx: &Ctx) -> Option<(String, bool)> {
    if let Some(q) = ctx.quoted() {
        let n = crate::common::id_dari_target(&q.sender);
        if !n.is_empty() {
            return Some((n, false));
        }
    }
    if let Some(m) = ctx.mentioned.first() {
        let n = crate::common::id_dari_target(m);
        if !n.is_empty() {
            return Some((n, false));
        }
    }
    if let Some(a) = ctx.args.first() {
        let n = crate::common::id_dari_target(a);
        if !n.is_empty() {
            return Some((n, true));
        }
    }
    None
}

fn owner_number_list(ctx: &Ctx) -> Vec<String> {
    ctx.setting_list("ownerNumbers")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn config_owners(ctx: &Ctx) -> Vec<String> {
    ctx.config()
        .owner
        .number
        .iter()
        .map(|n| crate::common::id_dari_target(n))
        .filter(|n| !n.is_empty())
        .collect()
}

fn number_exists(list: &[String], number: &str) -> bool {
    list.iter().any(|n| n == number)
}

fn get_owner_name(ctx: &Ctx, number: &str) -> String {
    if let Some(name) = ctx
        .setting("ownerNames")
        .and_then(Value::as_object)
        .and_then(|m| m.get(number))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return name.to_string();
    }
    if number_exists(&config_owners(ctx), number) {
        let name = &ctx.config().owner.name;
        if !name.is_empty() {
            return name.clone();
        }
    }
    "Owner".to_string()
}

fn list_owner(ctx: &Ctx) -> Reply {
    let main = config_owners(ctx);
    let added = owner_number_list(ctx);
    let mut all: Vec<String> = Vec::new();
    for n in main.iter().chain(added.iter()) {
        if !number_exists(&all, n) {
            all.push(n.clone());
        }
    }
    if all.is_empty() {
        return Reply::text("📋 *ᴅᴀꜰᴛᴀʀ ᴏᴡɴᴇʀ*\n\n> Belum ada owner terdaftar.");
    }
    let mut txt = String::from("📋 *ᴅᴀꜰᴛᴀʀ ᴏᴡɴᴇʀ*\n\n");
    let mut mentions = Vec::new();
    for (i, number) in all.iter().enumerate() {
        let is_main = number_exists(&main, number);
        let is_added = number_exists(&added, number);
        let label = if is_main && is_added {
            "👑⭐"
        } else if is_main {
            "⭐"
        } else {
            "👑"
        };
        let name = get_owner_name(ctx, number);
        txt.push_str(&format!("{}. {label} @{number}", i + 1));
        if name != "Owner" {
            txt.push_str(&format!(" — *{name}*"));
        }
        txt.push('\n');
        mentions.push(format!("{number}@s.whatsapp.net"));
    }
    txt.push_str(&format!(
        "\nTotal: *{}* owner | ⭐ Main, 👑 Added",
        all.len()
    ));
    Reply::Text {
        text: txt,
        mentions,
    }
}

fn owner_names_map(ctx: &Ctx) -> Map<String, Value> {
    ctx.setting("ownerNames")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn help(ctx: &Ctx, cmd: &str, add: bool) -> Reply {
    Reply::text(format!(
        "👑 *{} OWNER*\n\n\
         Reply/tag/ketik nomor user\n\
         `Contoh: {}{cmd} 6281234567890`\n\
         `Dengan nama: {}{cmd} 6281234567890 NamaOwner`",
        if add { "ADD" } else { "DEL" },
        ctx.prefix,
        ctx.prefix
    ))
}

#[plugin(
    name = "addowner",
    alias = ["addown", "setowner", "delowner", "dedown", "ownerlist", "listowner"],
    category = "owner",
    description = "Kelola owner bot (mode-aware)",
    usage = ".addowner <nomor/@tag/reply>",
    example = ".addowner 6281234567890",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true
)]
pub fn addowner(ctx: Ctx) -> Reply {
    let cmd = ctx.command.to_lowercase();
    let is_add = ["addowner", "addown", "setowner"].contains(&cmd.as_str());
    let is_del = ["delowner", "dedown"].contains(&cmd.as_str());
    let is_list = ["ownerlist", "listowner"].contains(&cmd.as_str());

    if is_list {
        return list_owner(&ctx);
    }

    let Some((number, from_args)) = nomor_target(&ctx) else {
        return help(&ctx, &cmd, is_add);
    };
    if number.len() < 10 || number.len() > 15 {
        return Reply::text("❌ *ɢᴀɢᴀʟ*\n\n> Format nomor tidak valid");
    }

    let custom_name = if is_add && from_args {
        ctx.args[1..].join(" ").trim().to_string()
    } else {
        String::new()
    };
    let mut list = owner_number_list(&ctx);

    if is_add {
        if number_exists(&list, &number) || number_exists(&config_owners(&ctx), &number) {
            return Reply::text(format!("❌ `{number}` sudah menjadi full owner."));
        }
        list.push(number.clone());
        let mut mutations = vec![Mutation::SetSetting {
            key: "ownerNumbers".into(),
            value: Value::Array(list.iter().map(|n| Value::String(n.clone())).collect()),
        }];
        if !custom_name.is_empty() {
            let mut names = owner_names_map(&ctx);
            names.insert(number.clone(), Value::String(custom_name.clone()));
            mutations.push(Mutation::SetSetting {
                key: "ownerNames".into(),
                value: Value::Object(names),
            });
        }
        let suffix = if custom_name.is_empty() {
            String::new()
        } else {
            format!(" ({custom_name})")
        };
        return Reply::Text {
            text: format!("✅ Berhasil menambahkan *{number}* sebagai full owner{suffix}"),
            mentions: vec![format!("{number}@s.whatsapp.net")],
        }
        .with_reaction("👑")
        .mutating(mutations);
    }

    if is_del {
        let Some(pos) = list.iter().position(|n| n == &number) else {
            return Reply::text(format!("❌ `{number}` bukan full owner."));
        };
        list.remove(pos);
        let mut mutations = vec![Mutation::SetSetting {
            key: "ownerNumbers".into(),
            value: Value::Array(list.iter().map(|n| Value::String(n.clone())).collect()),
        }];
        let mut names = owner_names_map(&ctx);
        if names.remove(&number).is_some() {
            mutations.push(Mutation::SetSetting {
                key: "ownerNames".into(),
                value: Value::Object(names),
            });
        }
        return Reply::Text {
            text: format!("✅ Berhasil menghapus *{number}* dari full owner"),
            mentions: vec![format!("{number}@s.whatsapp.net")],
        }
        .with_reaction("✅")
        .mutating(mutations);
    }

    help(&ctx, &cmd, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn runtime(nomor: &[&str]) -> Arc<oktz_plugin_api::config::Runtime> {
        Arc::new(oktz_plugin_api::config::Runtime {
            owner: oktz_plugin_api::config::Owner {
                name: "Oktz".into(),
                number: nomor.iter().map(|s| s.to_string()).collect(),
            },
            ..oktz_plugin_api::config::Runtime::default()
        })
    }

    fn run(command: &str, args: &[&str], settings: Value) -> Reply {
        let text = args.join(" ");
        addowner(Ctx {
            text,
            args: args.iter().map(|s| s.to_string()).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: command.into(),
            settings,
            config: runtime(&["6285608953677"]),
            ..Default::default()
        })
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn meta_dan_alias() {
        let p = oktz_plugin_api::find("addowner").unwrap();
        assert_eq!(p.meta.name, "addowner");
        assert_eq!(
            p.meta.alias,
            [
                "addown",
                "setowner",
                "delowner",
                "dedown",
                "ownerlist",
                "listowner"
            ]
        );
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Kelola owner bot (mode-aware)");
        assert!(p.meta.is_owner);
    }

    #[test]
    fn addowner_menulis_owner_numbers() {
        let r = run("addowner", &["081234567890"], Value::Null);
        assert!(text_of(&r).contains("Berhasil menambahkan"));
        let mutations = r.mutations();
        assert_eq!(mutations.len(), 1);
        match &mutations[0] {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, "ownerNumbers");
                assert_eq!(value, &serde_json::json!(["6281234567890"]));
            }
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn addowner_dengan_nama_menulis_owner_names() {
        let r = run("addowner", &["6281234567890", "Budi"], Value::Null);
        let mutations = r.mutations();
        assert_eq!(mutations.len(), 2);
        assert!(matches!(
            &mutations[1],
            Mutation::SetSetting { key, .. } if key == "ownerNames"
        ));
    }

    #[test]
    fn addowner_duplikat_ditolak() {
        let r = run(
            "addowner",
            &["6281234567890"],
            serde_json::json!({"ownerNumbers": ["6281234567890"]}),
        );
        assert!(text_of(&r).contains("sudah menjadi full owner"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn addowner_nomor_tidak_valid() {
        let r = run("addowner", &["123"], Value::Null);
        assert!(text_of(&r).contains("Format nomor tidak valid"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn addowner_tanpa_target_menampilkan_bantuan() {
        let r = run("addowner", &[], Value::Null);
        assert!(text_of(&r).contains(".addowner 6281234567890"));
    }

    #[test]
    fn delowner_menghapus_dari_owner_numbers() {
        let r = run(
            "delowner",
            &["6281234567890"],
            serde_json::json!({"ownerNumbers": ["6281234567890", "6289999999999"]}),
        );
        assert!(text_of(&r).contains("Berhasil menghapus"));
        assert_eq!(
            r.mutations()[0],
            Mutation::SetSetting {
                key: "ownerNumbers".into(),
                value: serde_json::json!(["6289999999999"]),
            }
        );
    }

    #[test]
    fn delowner_bukan_owner_ditolak() {
        let r = run("delowner", &["6281234567890"], Value::Null);
        assert!(text_of(&r).contains("bukan full owner"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn ownerlist_menampilkan_main_dan_added() {
        let r = run(
            "ownerlist",
            &[],
            serde_json::json!({"ownerNumbers": ["6281234567890"]}),
        );
        let t = text_of(&r);
        assert!(t.contains("6285608953677"));
        assert!(t.contains("6281234567890"));
        assert!(t.contains("Total: *2* owner"));
    }

    #[test]
    fn ownerlist_kosong() {
        let r = addowner(Ctx {
            prefix: ".".into(),
            command: "ownerlist".into(),
            config: Arc::new(oktz_plugin_api::config::Runtime::default()),
            ..Default::default()
        });
        assert!(text_of(&r).contains("Belum ada owner terdaftar"));
    }
}
