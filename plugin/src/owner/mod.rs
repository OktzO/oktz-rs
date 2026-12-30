pub mod addenergi;
pub mod addexp;
pub mod addkoin;
pub mod addlevel;
pub mod addlimitall;
pub mod addpartner;
pub mod addpremall;
pub mod aktifaudiomenu;
pub mod anticall;
pub mod autobackup;
pub mod autobio;
pub mod autojoingc;
pub mod autoreactsw;
pub mod autoread;
pub mod autoreadsw;
pub mod autosambut;
pub mod autosholat;
pub mod autotyping;
pub mod backupdb;
pub mod ban;
pub mod bcpcjeda;
pub mod block;
pub mod botafk;
pub mod botmode;
pub mod capenergi;
pub mod capfree;
pub mod capprem;
pub mod checkban;
pub mod cmdvn;
pub mod cpuprofile;
pub mod custompayment;
pub mod delenergi;
pub mod delexp;
pub mod delkoin;
pub mod dellevel;
pub mod delpremall;
pub mod energitoggle;
pub mod goodbyeall;
pub mod heapsnap;
pub mod listban;
pub mod onlyadmin;
pub mod onlygc;
pub mod onlypc;
pub mod public;
pub mod q;
pub mod resetlimitdefault;
pub mod resetrules;
#[path = "self.rs"]
pub mod self_mode;
pub mod setaudioallmenu;
pub mod setlimitdefault;
pub mod setrules;
pub mod similarity;
pub mod sistemenergi;
pub mod stop;
pub mod stopbcpc;
pub mod templateplugin;
pub mod unban;
pub mod unblock;
pub mod welcomeall;

// Ditambahkan.

// Ditambahkan.
pub mod akses;

// Ditambahkan.
pub mod exec;
#[path = "ganti-asset.rs"]
pub mod ganti_asset;
pub mod ganti_demote;
pub mod ganti_foto;
pub mod ganti_goodbye;
pub mod ganti_levelup;
pub mod ganti_pp_kosong;
#[path = "ganti-rpg.rs"]
pub mod ganti_rpg;
pub mod ganti_rules;
pub mod ganti_store;
pub mod get;
pub mod hapussaluran;
pub mod listjadibotaktif;
pub mod onlythisgrup;
pub mod pinchat;
pub mod ptvch;
pub mod setjadibotlimit;
pub mod setmenu;
pub mod setmenucat;
pub mod setownertype;
pub mod star;
pub mod stopdandeletejadibot;
pub mod stopschedule;

// Ditambahkan.
pub mod hapusgrup;
pub mod mutechat;

// Ditambahkan.
pub mod renewsewa;

// Ditambahkan.
pub mod ganti_namadev;
pub mod leave;
pub mod payment;
pub mod prefix;
pub mod sampah;
pub mod setgoodbyetype;

// Ditambahkan.
pub mod listsewa;

// Ditambahkan.
#[path = "ganti-namaowner.rs"]
pub mod ganti_namaowner;
pub mod setreply;
pub mod setwelcometype;
pub mod sewabot;

// Ditambahkan.
pub mod savedb;

// Ditambahkan.
pub mod cleanuser;
// Ditambahkan.
pub mod clearsessiondb;
pub mod clearsessions;

// Ditambahkan.
pub mod ganti_large;

// Ditambahkan untuk perilaku 1:1 dengan bot plugin ini (kategori owner).
pub mod addplugin;
pub mod backupsc;
pub mod bcgc;
pub mod buatgrup;
pub mod chatclear;
pub mod colongpp;
pub mod delsewa;
pub mod eval;
pub mod ganti_foto3;
pub mod ganti_gambar;
#[path = "ganti-games.rs"]
pub mod ganti_games;
#[path = "ganti-mp4.rs"]
pub mod ganti_mp4;
#[path = "ganti-promote.rs"]
pub mod ganti_promote;
#[path = "ganti-v8.rs"]
pub mod ganti_v8;
#[path = "ganti-winner.rs"]
pub mod ganti_winner;
pub mod ganticode;
pub mod getplugin;
pub mod join;
pub mod listjadibot;
pub mod restart;
pub mod searchplugin;
pub mod setallmenu;
pub mod spr;
pub mod sprem;
pub mod startschedule;
pub mod swgcall;
pub mod swgcv2;
pub mod upch;

// Ditambahkan untuk perilaku 1:1 dengan bot plugin ini (kategori owner, bagian 2).
pub mod addsewa;
pub mod aset;
pub mod bcpc;
pub mod buatsaluran;
pub mod delplugin;
pub mod disableplugin;
pub mod enableplugin;
#[path = "ganti-foto2.rs"]
pub mod ganti_foto2;
#[path = "ganti-mp3.rs"]
pub mod ganti_mp3;
#[path = "ganti-namabot.rs"]
pub mod ganti_namabot;
#[path = "ganti-welcome.rs"]
pub mod ganti_welcome;
pub mod gantiscraper;
pub mod hapusdata;
pub mod resetdb;
pub mod savekontak;
pub mod sessionstats;
pub mod sistemdaftar;
pub mod srt;
pub mod swgc;
pub mod swgcv2all;

// Ditambahkan untuk perilaku 1:1 dengan bot plugin ini (kategori owner, bagian 3):
// file yang sudah ada di disk tapi belum dideklarasikan (orphan).
pub mod addowner;
pub mod addprem;
pub mod arsip;
pub mod baca;
pub mod cekschedule;
pub mod schedule;
pub mod stopalljadibot;

// Daftar grup & saluran yang diikuti bot (owner-only).
pub mod listch;
pub mod listgroup;

pub(crate) fn bernilai(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && f.is_finite()),
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub(crate) fn bernilai_ref(v: &serde_json::Value) -> bool {
    bernilai(Some(v))
}

pub(crate) fn tidak_bernilai(v: Option<&serde_json::Value>) -> bool {
    !bernilai(v)
}
