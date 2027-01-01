use nu_ansi_term::{Color, Style};
use std::io::IsTerminal;
use std::sync::Once;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, format};
use tracing_subscriber::registry::LookupSpan;

static INIT: Once = Once::new();

/// Tag ringkas untuk log tracing: segmen terakhir target
/// (`oktz_core::config` → `config`; `Client/OfflineResume` apa adanya).
fn ringkas_target(target: &str) -> &str {
    target.rsplit("::").next().unwrap_or(target)
}

/// Cek warna ANSI mengikuti standar `NO_COLOR` (non-kosong = mati) dan
/// `FORCE_COLOR`/`CLICOLOR_FORCE` (non-kosong selain `"0"` = paksa nyala).
fn warna_tracing_aktif(is_tty: bool, no_color: Option<&str>, force_color: Option<&str>) -> bool {
    if no_color.is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if force_color.is_some_and(|v| !v.is_empty() && v != "0") {
        return true;
    }
    is_tty
}

/// Formatter ringkas `[jam] [tag] pesan` + field `key=value`. Tag diwarnai per
/// level (INFO cyan, WARN kuning, ERROR merah), jam redup.
struct FormatRingkas;

impl<S, N> FormatEvent<S, N> for FormatRingkas
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut w: format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let meta = event.metadata();
        let no_color = std::env::var("NO_COLOR").ok();
        let force_color = std::env::var("FORCE_COLOR")
            .ok()
            .or_else(|| std::env::var("CLICOLOR_FORCE").ok());
        let aktif = warna_tracing_aktif(
            std::io::stdout().is_terminal(),
            no_color.as_deref(),
            force_color.as_deref(),
        );
        let jam = format!("[{}]", chrono::Local::now().format("%H:%M:%S"));
        let tag = format!("[{}]", ringkas_target(meta.target()));
        let (jam, tag) = if aktif {
            let tag = match *meta.level() {
                tracing::Level::ERROR => Color::Red.bold().paint(&tag).to_string(),
                tracing::Level::WARN => Color::Yellow.bold().paint(&tag).to_string(),
                tracing::Level::INFO => Color::Cyan.paint(&tag).to_string(),
                _ => Style::new().dimmed().paint(&tag).to_string(),
            };
            (Color::DarkGray.paint(&jam).to_string(), tag)
        } else {
            (jam, tag)
        };
        write!(w, "{jam} {tag} ")?;
        ctx.field_format().format_fields(w.by_ref(), event)?;
        writeln!(w)
    }
}

/// Pilih level dari env. `None` = jangan pasang subscriber (OKTZ_LOG=off).
/// `RUST_LOG` menang atas `OKTZ_LOG` (escape hatch tetap hidup).
fn pilih_level(oktz: Option<&str>, rust: Option<&str>, def: &str) -> Option<String> {
    let bersih = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let rust = bersih(rust);
    if rust.is_some() {
        return rust;
    }
    match bersih(oktz) {
        Some(v) if v.eq_ignore_ascii_case("off") => None,
        Some(v) => Some(v),
        None => Some(def.to_string()),
    }
}

/// Pasang subscriber tracing. Level dari `OKTZ_LOG` (`off|error|warn|info|debug|trace`,
/// default argumen `level`); `RUST_LOG` menimpa keduanya. `OKTZ_LOG=off` =
/// tak ada log tracing sama sekali (kecuali `RUST_LOG` diisi).
pub fn init(level: &str) {
    INIT.call_once(|| {
        let Some(spec) = pilih_level(
            std::env::var("OKTZ_LOG").ok().as_deref(),
            std::env::var("RUST_LOG").ok().as_deref(),
            level,
        ) else {
            return;
        };
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&spec));
        let _ = tracing_subscriber::fmt()
            .event_format(FormatRingkas)
            .with_env_filter(filter)
            .try_init();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ringkas_target_ambil_segmen_terakhir() {
        assert_eq!(ringkas_target("oktz_core::config"), "config");
        assert_eq!(ringkas_target("whatsapp_rust::client::node_io"), "node_io");
        assert_eq!(
            ringkas_target("Client/OfflineResume"),
            "Client/OfflineResume"
        );
    }

    #[test]
    fn pilih_level_off_dan_prioritas_rust_log() {
        // off tanpa RUST_LOG → senyap total
        assert_eq!(pilih_level(Some("off"), None, "info"), None);
        // RUST_LOG menang: off diabaikan
        assert_eq!(
            pilih_level(Some("off"), Some("debug"), "info").as_deref(),
            Some("debug")
        );
        assert_eq!(
            pilih_level(Some("warn"), None, "info").as_deref(),
            Some("warn")
        );
        assert_eq!(pilih_level(Some(""), None, "info").as_deref(), Some("info"));
        assert_eq!(pilih_level(None, None, "info").as_deref(), Some("info"));
    }

    #[test]
    fn warna_hanya_mati_jika_no_color_non_kosong_dan_ikut_force_color() {
        assert!(warna_tracing_aktif(true, None, None));
        assert!(warna_tracing_aktif(true, Some(""), None));
        assert!(!warna_tracing_aktif(true, Some("1"), None));
        assert!(!warna_tracing_aktif(true, Some("1"), Some("1")));
        assert!(warna_tracing_aktif(false, None, Some("1")));
        assert!(!warna_tracing_aktif(false, None, Some("0")));
        assert!(!warna_tracing_aktif(false, None, None));
    }

    #[test]
    fn init_is_idempotent() {
        init("info");
        init("debug");
        init("trace");
    }
}
