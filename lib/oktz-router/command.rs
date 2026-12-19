//! Command body parsing for the router.
//!
//! Prefix matching follows the caller-provided order; an empty prefix is
//! ignored. Case-insensitive mode lowercases only the command token.

/// Parsed command body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedCommand {
    pub is_command: bool,
    pub command: String,
    pub prefix: String,
    pub args: Vec<String>,
    pub text: String,
    pub full_args: String,
}

/// Parsing options.
#[derive(Debug, Clone)]
pub struct ParseOptions {
    /// Prefixes tried in order. Order matters when prefixes overlap.
    pub prefixes: Vec<String>,
    /// Treat the first token as a command even without a configured prefix.
    pub no_prefix: bool,
    /// When false, the command token is lowercased.
    pub case_sensitive: bool,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            prefixes: vec![".".into()],
            no_prefix: false,
            case_sensitive: false,
        }
    }
}

fn usable_prefix(p: &str) -> bool {
    !p.is_empty()
}

fn split_ws(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

/// Parse a message body into command, args, and normalized/raw argument text.
///
/// Prefix matching stops at the first configured prefix that matches. If no
/// prefix matches and `no_prefix` is enabled, a bare word is accepted when it
/// is at most 20 ASCII characters of `[A-Za-z0-9_-]`.
pub fn parse_command(body: &str, opts: &ParseOptions) -> ParsedCommand {
    let mut result = ParsedCommand::default();
    if body.is_empty() {
        return result;
    }

    for p in &opts.prefixes {
        if !usable_prefix(p) || !body.starts_with(p.as_str()) {
            continue;
        }
        let without_prefix = body[p.len()..].trim();
        let parts = split_ws(without_prefix);
        let first = parts.first().cloned().unwrap_or_default();

        result.is_command = true;
        result.prefix = p.clone();
        result.command = if opts.case_sensitive {
            first.clone()
        } else {
            first.to_lowercase()
        };
        result.args = parts.into_iter().skip(1).collect();
        let rest = if first.is_empty() {
            ""
        } else {
            without_prefix.strip_prefix(first.as_str()).unwrap_or("")
        };
        result.text = rest.trim().to_string();
        result.full_args = result.text.clone();
        return result;
    }

    if opts.no_prefix {
        let trimmed = body.trim();
        let parts = split_ws(trimmed);
        if let Some(potential) = parts.first().cloned() {
            let candidate = if opts.case_sensitive {
                potential.clone()
            } else {
                potential.to_lowercase()
            };
            let valid_chars = !candidate.is_empty()
                && candidate.len() <= 20
                && candidate
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if valid_chars {
                result.is_command = true;
                result.prefix = String::new();
                result.command = candidate;
                result.text = parts[1..].join(" ");
                result.full_args = trimmed
                    .strip_prefix(potential.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                result.args = parts.into_iter().skip(1).collect();
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> ParseOptions {
        ParseOptions::default()
    }

    #[test]
    fn empty_body_is_not_a_command() {
        assert_eq!(parse_command("", &opts()), ParsedCommand::default());
    }

    #[test]
    fn plain_text_is_not_a_command() {
        let r = parse_command("halo dunia", &opts());
        assert!(!r.is_command);
        assert!(r.command.is_empty());
    }

    #[test]
    fn simple_command_with_arg() {
        let r = parse_command(".ping", &opts());
        assert!(r.is_command);
        assert_eq!(r.command, "ping");
        assert_eq!(r.prefix, ".");
        assert!(r.args.is_empty());
        assert_eq!(r.text, "");
    }

    #[test]
    fn command_with_args_splits_and_lowercases() {
        let r = parse_command(".menu PING Extra", &opts());
        assert!(r.is_command);
        assert_eq!(r.command, "menu");
        assert_eq!(r.args, vec!["PING", "Extra"]);
        assert_eq!(r.text, "PING Extra");
        assert_eq!(r.full_args, "PING Extra");
    }

    #[test]
    fn command_itself_lowercased_but_args_preserved() {
        let r = parse_command(".PiNg Foo", &opts());
        assert_eq!(r.command, "ping");
        assert_eq!(r.args, vec!["Foo"]);
    }

    #[test]
    fn case_sensitive_keeps_command_as_is() {
        let o = ParseOptions {
            case_sensitive: true,
            ..opts()
        };
        let r = parse_command(".PiNg", &o);
        assert_eq!(r.command, "PiNg");
    }

    #[test]
    fn whitespace_collapsed_so_args_never_empty() {
        let r = parse_command(".cmd    a     b", &opts());
        assert_eq!(r.args, vec!["a", "b"]);
    }

    #[test]
    fn secondary_prefix_supported() {
        let o = ParseOptions {
            prefixes: vec![".".into(), "!".into()],
            ..opts()
        };
        let r = parse_command("!ping", &o);
        assert!(r.is_command);
        assert_eq!(r.command, "ping");
        assert_eq!(r.prefix, "!");
    }

    #[test]
    fn empty_prefix_is_ignored() {
        let o = ParseOptions {
            prefixes: vec!["".into(), ".".into()],
            ..opts()
        };
        let r = parse_command("apapun", &o);
        assert!(!r.is_command, "empty prefix must not match every message");
    }

    #[test]
    fn noprefix_branch_accepts_bare_word() {
        let o = ParseOptions {
            no_prefix: true,
            ..opts()
        };
        let r = parse_command("ping arg1", &o);
        assert!(r.is_command);
        assert_eq!(r.command, "ping");
        assert!(r.prefix.is_empty());
        assert_eq!(r.args, vec!["arg1"]);
        assert_eq!(r.text, "arg1");
    }

    #[test]
    fn noprefix_rejects_long_or_invalid_words() {
        let o = ParseOptions {
            no_prefix: true,
            ..opts()
        };
        // Terlalu panjang (>20).
        assert!(!parse_command("abcdefghijklmnopqrstuvwxyz", &o).is_command);
        // Karakter tak valid.
        assert!(!parse_command("ping!x", &o).is_command);
    }

    #[test]
    fn noprefix_text_and_full_args_differ() {
        // `text` is whitespace-normalized; `full_args` keeps the raw tail.
        let o = ParseOptions {
            no_prefix: true,
            ..opts()
        };
        let r = parse_command("cmd   spaced   out", &o);
        assert_eq!(r.command, "cmd");
        assert_eq!(r.text, "spaced out");
        assert_eq!(r.full_args, "spaced   out");
    }

    #[test]
    fn body_equal_to_prefix_yields_empty_command() {
        let r = parse_command(".", &opts());
        assert!(r.is_command);
        assert_eq!(r.command, "");
    }

    #[test]
    fn unicode_command_lowercasing_preserves_text() {
        let r = parse_command(".İ x", &opts());
        assert!(r.is_command);
        assert_eq!(r.command, "i\u{307}");
        assert_eq!(r.text, "x");
        assert_eq!(r.args, vec!["x"]);
    }
}
