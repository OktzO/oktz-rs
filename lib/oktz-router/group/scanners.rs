// ---------------------------------------------------------------------------
// Link detection scanners
// ---------------------------------------------------------------------------

// `ponytail:` scanners avoid adding the `regex` crate; switch to `Regex`
// once it is already in the workspace.

/// TLD allowlist for [`contains_any_link`].
const TLDS: &[&str] = &[
    "com",
    "net",
    "org",
    "io",
    "id",
    "co",
    "cc",
    "me",
    "ly",
    "gg",
    "gl",
    "it",
    "tv",
    "ru",
    "de",
    "fr",
    "uk",
    "us",
    "info",
    "biz",
    "xyz",
    "top",
    "site",
    "online",
    "store",
    "app",
    "dev",
    "ai",
    "link",
    "click",
    "fun",
    "space",
    "live",
    "world",
    "tech",
    "digital",
    "cloud",
    "pro",
    "vip",
    "pw",
    "tk",
    "ml",
    "ga",
    "cf",
    "gq",
    "club",
    "mobi",
    "name",
    "asia",
    "tel",
    "wang",
    "win",
    "bid",
    "loan",
    "ren",
    "ink",
    "art",
    "shop",
    "life",
    "game",
    "news",
    "blog",
    "design",
    "studio",
    "photo",
    "press",
    "media",
    "social",
    "group",
    "team",
    "community",
    "domain",
];

/// Valid character before `.` in [`contains_link`].
fn is_link_lead(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '-' | '@' | ':' | '%' | '.' | '_' | '+' | '~' | '#' | '=')
}

/// Valid character in the TLD run for [`contains_link`].
fn is_link_tld(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '(' || c == ')'
}

/// Word character used for boundary checks.
pub(super) fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Detect a general link: a `.` preceded by a link character, followed by
/// 1–6 TLD characters and a word boundary.
pub(super) fn contains_link(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 1..chars.len() {
        if chars[i] != '.' || !is_link_lead(chars[i - 1]) {
            continue;
        }
        let mut run = 0;
        while run < 6 && i + 1 + run < chars.len() && is_link_tld(chars[i + 1 + run]) {
            run += 1;
        }
        // Try the longest TLD run first; a boundary requires exactly one side
        // to be a word character, with end-of-string treated as non-word.
        for take in (1..=run).rev() {
            let j = i + 1 + take;
            let before_is_word = is_word(chars[j - 1]);
            let after_is_word = chars.get(j).is_some_and(|c| is_word(*c));
            if before_is_word != after_is_word {
                return true;
            }
        }
    }
    false
}

/// Detect WhatsApp-specific invite/channel/contact links, case-insensitively.
pub(super) fn contains_wa_specific_link(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    // (prefix, tail_required, allow_plus_tail)
    const PREFIXES: &[(&str, bool, bool)] = &[
        ("chat.whatsapp.com/", true, false),
        ("wa.me/", true, true),
        ("whatsapp.com/channel/", true, false),
        ("whatsapp.com/c/", true, false),
        ("api.whatsapp.com/send", false, false),
    ];
    for (prefix, need_tail, allow_plus) in PREFIXES {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(prefix) {
            let tail = &lower[from + rel + prefix.len()..];
            if !need_tail
                || tail
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || (*allow_plus && c == '+'))
            {
                return true;
            }
            from += rel + 1;
        }
    }
    false
}

/// Detect any link whose TLD is in [`TLDS`]. The character before `.` must
/// exist and must not be whitespace or one of `<>"{}|\^`[]`.
pub(super) fn contains_any_link(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 1..chars.len() {
        if chars[i] != '.' {
            continue;
        }
        let prev = chars[i - 1];
        if is_regex_whitespace(prev)
            || matches!(
                prev,
                '<' | '>' | '"' | '{' | '}' | '|' | '\\' | '^' | '`' | '[' | ']'
            )
        {
            continue;
        }
        let rest: String = chars[i + 1..]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        if TLDS.iter().any(|tld| rest.starts_with(tld)) {
            return true;
        }
    }
    false
}

/// Unicode whitespace set used by the regex `\s` class.
pub(super) fn is_regex_whitespace(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}
