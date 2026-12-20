use std::sync::OnceLock;

use super::mini_regex::MiniRegex;
use super::scanners::{contains_any_link, is_regex_whitespace, is_word};

/// Leetspeak digit/symbol substitutions used by text normalization.
fn leet_char(c: char) -> Option<char> {
    match c {
        '0' => Some('o'),
        '1' => Some('i'),
        '2' => Some('z'),
        '3' => Some('e'),
        '4' => Some('a'),
        '5' => Some('s'),
        '6' => Some('g'),
        '7' => Some('t'),
        '8' => Some('b'),
        '9' => Some('g'),
        '@' => Some('a'),
        '$' => Some('s'),
        '!' => Some('i'),
        '+' => Some('t'),
        _ => None,
    }
}

/// Normalize text for detector matching: strip combining marks, lowercase,
/// map leetspeak, replace non-alphanumeric characters with spaces, collapse
/// whitespace, and compact single-letter fragments.
///
/// `ponytail:` full NFKD normalization is skipped until a Unicode
/// normalization dependency is already in the workspace; combining marks in
/// U+0300–U+036F are removed directly.
pub(super) fn normalize_protection_text(text: &str) -> String {
    let stripped: String = text
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect();
    let lower = stripped.to_lowercase();
    let mapped: String = lower
        .chars()
        .map(|c| leet_char(c).unwrap_or(c))
        // Non-alphanumeric characters become single spaces, then collapse.
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                ' '
            }
        })
        .collect();
    // Collapse whitespace and trim.
    let collapsed = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    compact_letter_fragments(&collapsed)
}

/// Collapse runs of at least three single-character tokens, turning
/// `"j u d i"` into `"judi"`.
fn compact_letter_fragments(text: &str) -> String {
    static RE: OnceLock<MiniRegex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        MiniRegex::new(r"\b(?:[a-z0-9]\s+){2,}[a-z0-9]\b", "")
            .expect("pola kompaksi bawaan harus valid")
    });
    re.replace_all(text, |frag: &str| {
        frag.chars().filter(|c| !c.is_whitespace()).collect()
    })
}

/// Build ordered detector variants `[raw, normalized, compact]`, omitting
/// duplicates and empty strings.
pub(super) fn build_protection_text_variants(text: &str) -> Vec<String> {
    let raw = text.to_lowercase().trim().to_string();
    let normalized = normalize_protection_text(text);
    // Compact variant keeps only ASCII lowercase letters and digits.
    let compact: String = normalized
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for v in [raw, normalized, compact] {
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// One regex pattern entry for a detector table.
struct TextPattern {
    /// Case-insensitive regex source.
    source: &'static str,
    score: u32,
    label: &'static str,
}

/// One compact-keyword entry matched as a substring.
struct TextKeyword {
    keyword: &'static str,
    score: u32,
    label: &'static str,
}

/// Anti-gambling regex patterns.
const JUDOL_PATTERNS: &[TextPattern] = &[
    TextPattern {
        source: r"\bjud[iol]{1,4}\b",
        score: 3,
        label: "judi",
    },
    TextPattern {
        source: r"\bslot\b",
        score: 3,
        label: "slot",
    },
    TextPattern {
        source: r"\bgacor\b",
        score: 3,
        label: "gacor",
    },
    TextPattern {
        source: r"\bslot\s+gacor\b",
        score: 4,
        label: "slot gacor",
    },
    TextPattern {
        source: r"\bmax\s?win\b",
        score: 3,
        label: "maxwin",
    },
    TextPattern {
        source: r"\bscatter\b",
        score: 2,
        label: "scatter",
    },
    TextPattern {
        source: r"\btogel\b",
        score: 3,
        label: "togel",
    },
    TextPattern {
        source: r"\bcasino\b",
        score: 3,
        label: "casino",
    },
    TextPattern {
        source: r"\brtp\b",
        score: 2,
        label: "rtp",
    },
    TextPattern {
        source: r"\bpragmatic\b",
        score: 2,
        label: "pragmatic",
    },
    TextPattern {
        source: r"\bpg\s?soft\b",
        score: 2,
        label: "pgsoft",
    },
    TextPattern {
        source: r"\b(habanero|joker|spadegaming|microgaming)\b",
        score: 2,
        label: "provider",
    },
    TextPattern {
        source: r"\bjackpot\b",
        score: 2,
        label: "jackpot",
    },
    TextPattern {
        source: r"\bfree\s?spin\b",
        score: 2,
        label: "free spin",
    },
    TextPattern {
        source: r"\bspin\s?gratis\b",
        score: 2,
        label: "spin gratis",
    },
    TextPattern {
        source: r"\bpola\s?slot\b",
        score: 2,
        label: "pola slot",
    },
    TextPattern {
        source: r"\bdeposit\b",
        score: 1,
        label: "deposit",
    },
    TextPattern {
        source: r"\bdepo\b",
        score: 1,
        label: "depo",
    },
    TextPattern {
        source: r"\bwithdraw\b",
        score: 1,
        label: "withdraw",
    },
    TextPattern {
        source: r"\bwd\b",
        score: 1,
        label: "wd",
    },
    TextPattern {
        source: r"bonus\s+new\s+member",
        score: 2,
        label: "bonus new member",
    },
    TextPattern {
        source: r"bonus\s+(member|new\s*member)",
        score: 2,
        label: "bonus member",
    },
    TextPattern {
        source: r"link\s+alternatif",
        score: 2,
        label: "link alternatif",
    },
    TextPattern {
        source: r"bandar\s+(slot|togel|judi)",
        score: 2,
        label: "bandar",
    },
    TextPattern {
        source: r"\bbet\s?(kecil|besar)?\b",
        score: 1,
        label: "bet",
    },
    TextPattern {
        source: r"\btaruhan\b",
        score: 2,
        label: "taruhan",
    },
];

/// Anti-gambling compact keywords.
const JUDOL_COMPACT_KEYWORDS: &[TextKeyword] = &[
    TextKeyword {
        keyword: "judi",
        score: 3,
        label: "judi",
    },
    TextKeyword {
        keyword: "judol",
        score: 3,
        label: "judol",
    },
    TextKeyword {
        keyword: "slot",
        score: 3,
        label: "slot",
    },
    TextKeyword {
        keyword: "gacor",
        score: 3,
        label: "gacor",
    },
    TextKeyword {
        keyword: "slotgacor",
        score: 4,
        label: "slot gacor",
    },
    TextKeyword {
        keyword: "maxwin",
        score: 3,
        label: "maxwin",
    },
    TextKeyword {
        keyword: "scatter",
        score: 2,
        label: "scatter",
    },
    TextKeyword {
        keyword: "togel",
        score: 3,
        label: "togel",
    },
    TextKeyword {
        keyword: "casino",
        score: 3,
        label: "casino",
    },
    TextKeyword {
        keyword: "rtp",
        score: 2,
        label: "rtp",
    },
    TextKeyword {
        keyword: "pragmatic",
        score: 2,
        label: "pragmatic",
    },
    TextKeyword {
        keyword: "pgsoft",
        score: 2,
        label: "pgsoft",
    },
    TextKeyword {
        keyword: "jackpot",
        score: 2,
        label: "jackpot",
    },
    TextKeyword {
        keyword: "freespin",
        score: 2,
        label: "free spin",
    },
    TextKeyword {
        keyword: "spingratis",
        score: 2,
        label: "spin gratis",
    },
    TextKeyword {
        keyword: "polaslot",
        score: 2,
        label: "pola slot",
    },
    TextKeyword {
        keyword: "bonusmember",
        score: 2,
        label: "bonus member",
    },
    TextKeyword {
        keyword: "bonusnewmember",
        score: 2,
        label: "bonus new member",
    },
    TextKeyword {
        keyword: "linkalternatif",
        score: 2,
        label: "link alternatif",
    },
    TextKeyword {
        keyword: "bandarslot",
        score: 2,
        label: "bandar slot",
    },
    TextKeyword {
        keyword: "bandartogel",
        score: 2,
        label: "bandar togel",
    },
    TextKeyword {
        keyword: "bandarjudi",
        score: 2,
        label: "bandar judi",
    },
];

/// Anti-phishing regex patterns.
const PHISHING_PATTERNS: &[TextPattern] = &[
    TextPattern {
        source: r"klik\s+(link|tautan)",
        score: 2,
        label: "klik link",
    },
    TextPattern {
        source: r"(tap|tekan)\s+(link|tautan)",
        score: 2,
        label: "tap link",
    },
    TextPattern {
        source: r"verifikasi\s+(akun|nomor|rekening|wallet|email|data)",
        score: 3,
        label: "verifikasi",
    },
    TextPattern {
        source: r"(login|log\s?in|signin|sign\s?in)\s+(disini|di\s+sini|sekarang|ulang)",
        score: 3,
        label: "login",
    },
    TextPattern {
        source: r"masuk\s+(disini|di\s+sini)",
        score: 2,
        label: "masuk",
    },
    TextPattern {
        source: r"\b(otp|pin|password|passcode|kode\s?otp|kode\s?verifikasi)\b",
        score: 2,
        label: "credential",
    },
    TextPattern {
        source: r"akun\s+(dibatasi|terblokir|bermasalah|expired|kedaluwarsa)",
        score: 2,
        label: "akun",
    },
    TextPattern {
        source: r"klaim\s+(hadiah|saldo|voucher|bonus)",
        score: 2,
        label: "klaim",
    },
    TextPattern {
        source: r"(saldo|dana|ovo|gopay|shopeepay)\s+(gratis|kaget|masuk)",
        score: 2,
        label: "saldo",
    },
    TextPattern {
        source: r"hadiah\s+(gratis|menarik|langsung)",
        score: 1,
        label: "hadiah",
    },
    TextPattern {
        source: r"cek\s+(resi|paket|rekening)",
        score: 1,
        label: "cek",
    },
    TextPattern {
        source: r"reset\s+(password|akun)",
        score: 3,
        label: "reset",
    },
    TextPattern {
        source: r"pulihkan\s+akun",
        score: 3,
        label: "pulihkan akun",
    },
    TextPattern {
        source: r"update\s+(akun|rekening|wallet|data)",
        score: 2,
        label: "update akun",
    },
    TextPattern {
        source: r"konfirmasi\s+(akun|identitas|rekening|data)",
        score: 2,
        label: "konfirmasi",
    },
    TextPattern {
        source: r"isi\s+form(ulir)?",
        score: 2,
        label: "form",
    },
    TextPattern {
        source: r"akses\s+(sekarang|link)",
        score: 1,
        label: "akses",
    },
    TextPattern {
        source: r"hadiah\s+menanti",
        score: 1,
        label: "hadiah menanti",
    },
];

/// Anti-phishing compact keywords.
const PHISHING_COMPACT_KEYWORDS: &[TextKeyword] = &[
    TextKeyword {
        keyword: "kliklink",
        score: 2,
        label: "klik link",
    },
    TextKeyword {
        keyword: "kliktautan",
        score: 2,
        label: "klik tautan",
    },
    TextKeyword {
        keyword: "taplink",
        score: 2,
        label: "tap link",
    },
    TextKeyword {
        keyword: "tekanlink",
        score: 2,
        label: "tekan link",
    },
    TextKeyword {
        keyword: "verifikasiakun",
        score: 3,
        label: "verifikasi akun",
    },
    TextKeyword {
        keyword: "verifikasinomor",
        score: 3,
        label: "verifikasi nomor",
    },
    TextKeyword {
        keyword: "verifikasirekening",
        score: 3,
        label: "verifikasi rekening",
    },
    TextKeyword {
        keyword: "verifikasiwallet",
        score: 3,
        label: "verifikasi wallet",
    },
    TextKeyword {
        keyword: "loginsekarang",
        score: 3,
        label: "login sekarang",
    },
    TextKeyword {
        keyword: "logindisini",
        score: 3,
        label: "login disini",
    },
    TextKeyword {
        keyword: "masukdisini",
        score: 2,
        label: "masuk disini",
    },
    TextKeyword {
        keyword: "kodeotp",
        score: 2,
        label: "kode otp",
    },
    TextKeyword {
        keyword: "kodeverifikasi",
        score: 2,
        label: "kode verifikasi",
    },
    TextKeyword {
        keyword: "resetpassword",
        score: 3,
        label: "reset password",
    },
    TextKeyword {
        keyword: "resetakun",
        score: 3,
        label: "reset akun",
    },
    TextKeyword {
        keyword: "pulihkanakun",
        score: 3,
        label: "pulihkan akun",
    },
    TextKeyword {
        keyword: "klaimhadiah",
        score: 2,
        label: "klaim hadiah",
    },
    TextKeyword {
        keyword: "klaimsaldo",
        score: 2,
        label: "klaim saldo",
    },
    TextKeyword {
        keyword: "klaimbonus",
        score: 2,
        label: "klaim bonus",
    },
    TextKeyword {
        keyword: "saldogratis",
        score: 2,
        label: "saldo gratis",
    },
    TextKeyword {
        keyword: "saldokaget",
        score: 2,
        label: "saldo kaget",
    },
    TextKeyword {
        keyword: "updateakun",
        score: 2,
        label: "update akun",
    },
    TextKeyword {
        keyword: "updaterekening",
        score: 2,
        label: "update rekening",
    },
    TextKeyword {
        keyword: "konfirmasiakun",
        score: 2,
        label: "konfirmasi akun",
    },
    TextKeyword {
        keyword: "konfirmasiidentitas",
        score: 2,
        label: "konfirmasi identitas",
    },
    TextKeyword {
        keyword: "isiform",
        score: 2,
        label: "isi form",
    },
];

/// URL shortener hosts.
const SHORTENER_HOSTS: &[&str] = &[
    "bit.ly",
    "tinyurl.com",
    "cutt.ly",
    "s.id",
    "t.co",
    "goo.gl",
    "is.gd",
    "rebrand.ly",
    "linktr.ee",
];

/// Detector result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectResult {
    pub matched: bool,
    pub has_link: bool,
    pub score: u32,
    pub matches: Vec<String>,
}

/// Deduplicate equal labels keeping the highest score, in first-seen order.
fn summarize_score_hits(hits: Vec<(String, u32)>) -> (u32, Vec<String>) {
    let mut kept: Vec<(String, u32)> = Vec::new();
    for (label, score) in hits {
        match kept.iter_mut().find(|(l, _)| *l == label) {
            Some((_, s)) => {
                if score > *s {
                    *s = score;
                }
            }
            None => kept.push((label, score)),
        }
    }
    let score = kept.iter().map(|(_, s)| s).sum();
    (score, kept.into_iter().map(|(l, _)| l).collect())
}

/// Compiled detector patterns, initialized once per process.
struct CompiledPattern {
    re: MiniRegex,
    score: u32,
    label: &'static str,
}

fn compile_patterns(specs: &[TextPattern]) -> Vec<CompiledPattern> {
    specs
        .iter()
        .map(|p| CompiledPattern {
            re: MiniRegex::new(p.source, "i").expect("pola bawaan harus bisa dikompilasi"),
            score: p.score,
            label: p.label,
        })
        .collect()
}

fn judol_compiled() -> &'static [CompiledPattern] {
    static CACHE: OnceLock<Vec<CompiledPattern>> = OnceLock::new();
    CACHE.get_or_init(|| compile_patterns(JUDOL_PATTERNS))
}

fn phishing_compiled() -> &'static [CompiledPattern] {
    static CACHE: OnceLock<Vec<CompiledPattern>> = OnceLock::new();
    CACHE.get_or_init(|| compile_patterns(PHISHING_PATTERNS))
}

/// Score each pattern once using the first matching text variant, then
/// merge duplicate labels.
fn score_patterns(variants: &[String], patterns: &[CompiledPattern]) -> (u32, Vec<String>) {
    let mut hits = Vec::new();
    for p in patterns {
        for variant in variants {
            if p.re.test(variant) {
                hits.push((p.label.to_string(), p.score));
                break;
            }
        }
    }
    summarize_score_hits(hits)
}

/// Score compact keywords by raw substring match on `source`.
fn score_keywords(source: &str, keywords: &[TextKeyword]) -> (u32, Vec<String>) {
    let hits = keywords
        .iter()
        .filter(|k| source.contains(k.keyword))
        .map(|k| (k.label.to_string(), k.score))
        .collect();
    summarize_score_hits(hits)
}

/// Detect gambling content.
///
/// Matched when score >= 3, or score >= 2 when the text contains a link.
/// Pattern and compact-keyword scores both contribute before label dedup.
pub fn detect_judol(text: &str) -> DetectResult {
    if text.is_empty() {
        return DetectResult {
            matched: false,
            has_link: false,
            score: 0,
            matches: vec![],
        };
    }
    let variants = build_protection_text_variants(text);
    let compact = variants.last().cloned().unwrap_or_default();
    let has_link = contains_any_link(text);
    let (pattern_score, pattern_labels) = score_patterns(&variants, judol_compiled());
    let (compact_score, compact_labels) = score_keywords(&compact, JUDOL_COMPACT_KEYWORDS);
    let merged = pattern_labels
        .iter()
        .chain(compact_labels.iter())
        .map(|l| (l.clone(), 0))
        .collect();
    let (_, matches) = summarize_score_hits(merged);
    let total = pattern_score + compact_score;
    let matched = total >= 3 || (has_link && total >= 2);
    DetectResult {
        matched,
        has_link,
        score: total,
        matches,
    }
}

/// Detect phishing content.
///
/// Matched when scrape score >= 3, or score >= 2 with a link. URL heuristics
/// (shortener, IP host, userinfo, punycode) run on the raw text and add 2
/// each.
pub fn detect_phishing(text: &str) -> DetectResult {
    if text.is_empty() {
        return DetectResult {
            matched: false,
            has_link: false,
            score: 0,
            matches: vec![],
        };
    }
    let variants = build_protection_text_variants(text);
    let compact = variants.last().cloned().unwrap_or_default();
    let has_link = contains_any_link(text);
    let (mut score, mut labels) = score_patterns(&variants, phishing_compiled());
    // Preserve insertion order while deduplicating labels.
    let mut seen: Vec<String> = Vec::new();
    for l in labels.drain(..) {
        if !seen.contains(&l) {
            seen.push(l);
        }
    }
    let (compact_score, compact_labels) = score_keywords(&compact, PHISHING_COMPACT_KEYWORDS);
    score += compact_score;
    for l in compact_labels {
        if !seen.contains(&l) {
            seen.push(l);
        }
    }
    if has_shortener_link(text) {
        score += 2;
        seen.push("shortener".to_string());
    }
    if is_ip_url(text) {
        score += 2;
        seen.push("ip-url".to_string());
    }
    if is_at_in_url(text) {
        score += 2;
        seen.push("url-userinfo".to_string());
    }
    if is_punycode(text) {
        score += 2;
        seen.push("punycode".to_string());
    }
    let matched = (has_link && score >= 2) || score >= 3;
    DetectResult {
        matched,
        has_link,
        score,
        matches: seen,
    }
}

/// Detect a known URL shortener host followed by `/`, case-insensitively.
fn has_shortener_link(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    SHORTENER_HOSTS
        .iter()
        .any(|h| lower.contains(&format!("{h}/")))
}

/// Detect an IPv4 URL with optional HTTP scheme and port, followed by `/` or
/// a word boundary.
fn is_ip_url(text: &str) -> bool {
    let chars: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let n = chars.len();
    // Panjang run digit di `i`, maksimal 3.
    let digits_at = |i: usize| -> usize {
        let mut j = i;
        while j < n && chars[j].is_ascii_digit() && j - i < 3 {
            j += 1;
        }
        j - i
    };
    for start in 0..n {
        let mut i = start;
        if chars[start..].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/']) {
            i = start + 8;
        } else if chars[start..].starts_with(&['h', 't', 't', 'p', ':', '/', '/']) {
            i = start + 7;
        }
        let mut ok = true;
        for _ in 0..3 {
            let d = digits_at(i);
            if d == 0 || chars.get(i + d) != Some(&'.') {
                ok = false;
                break;
            }
            i += d + 1;
        }
        if !ok {
            continue;
        }
        let d = digits_at(i);
        if d == 0 {
            continue;
        }
        let after_number = i + d;
        for with_port in [true, false] {
            let mut j = after_number;
            if with_port {
                if chars.get(j) != Some(&':') {
                    continue;
                }
                j += 1;
                let port_start = j;
                while j < n && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j == port_start {
                    continue;
                }
            }
            if chars.get(j) == Some(&'/') {
                return true;
            }
            // Previous char is a digit, so a boundary exists when the next
            // char is not a word character (including end of text).
            if !chars.get(j).copied().is_some_and(is_word) {
                return true;
            }
        }
    }
    false
}

/// Detect `userinfo@` in an HTTP(S) URL: `https?://[^\s/]+@[^\s]+`.
pub(super) fn is_at_in_url(text: &str) -> bool {
    let chars: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let n = chars.len();
    for i in 0..n {
        let scheme_len = if chars[i..].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/']) {
            8
        } else if chars[i..].starts_with(&['h', 't', 't', 'p', ':', '/', '/']) {
            7
        } else {
            continue;
        };
        // Userinfo cannot cross whitespace or `/`.
        let mut k = i + scheme_len;
        while k < n {
            let c = chars[k];
            if is_regex_whitespace(c) || c == '/' {
                break;
            }
            if c == '@' && k > i + scheme_len {
                // `[^\s]+` butuh minimal satu char non-spasi setelah '@'.
                if k + 1 < n && !is_regex_whitespace(chars[k + 1]) {
                    return true;
                }
            }
            k += 1;
        }
    }
    false
}

/// Detect a punycode label: `xn--[a-z0-9-]+`.
fn is_punycode(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let n = chars.len();
    for i in 0..n.saturating_sub(4) {
        if chars[i] == 'x'
            && chars[i + 1] == 'n'
            && chars[i + 2] == '-'
            && chars[i + 3] == '-'
            && chars[i + 4..]
                .iter()
                .any(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        {
            return true;
        }
    }
    false
}
